use bytes::{BufMut, Bytes, BytesMut};
use xo_binary::{Reader, Writer};

use crate::compression::{CompressionAlgorithm, Compressor, max_compressed_payload_len};
use crate::crypto::{ENCRYPTION_KEY_LEN, ENCRYPTION_TRAILER_LEN, PacketCipher};
use crate::error::ProtocolError;

pub const RAKNET_BATCH_HEADER: u8 = 0xFE;
pub const DEFAULT_MAX_DECOMPRESSED_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_MAX_BATCH_PACKETS: usize = 812;
pub const DEFAULT_MAX_PACKET_BYTES: usize = 2 * 1024 * 1024;
pub const DEFAULT_COMPRESSION_THRESHOLD: usize = 256;
pub const DEFAULT_COMPRESSION_LEVEL: u32 = 6;

const MAX_RETAINED_BUFFER_CAP: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BatchMode {
    RakNet,
    NetherNet,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BatchStage {
    PreSettings,
    PostSettings {
        algorithm: CompressionAlgorithm,
        threshold: usize,
        level: u32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BatchLimits {
    pub max_decompressed_bytes: usize,
    pub max_batch_packets: usize,
    pub max_packet_bytes: usize,
}

impl Default for BatchLimits {
    fn default() -> Self {
        Self {
            max_decompressed_bytes: DEFAULT_MAX_DECOMPRESSED_BYTES,
            max_batch_packets: DEFAULT_MAX_BATCH_PACKETS,
            max_packet_bytes: DEFAULT_MAX_PACKET_BYTES,
        }
    }
}

pub struct BatchCodec {
    mode: BatchMode,
    stage: BatchStage,
    limits: BatchLimits,
    compressor: Compressor,
    cipher: Option<PacketCipher>,
    raw_buf: BytesMut,
    work_buf: Vec<u8>,
    decrypt_buf: Vec<u8>,
}

impl BatchCodec {
    #[must_use]
    pub fn new(mode: BatchMode, limits: BatchLimits) -> Self {
        Self {
            mode,
            stage: BatchStage::PreSettings,
            limits,
            compressor: Compressor::new(),
            cipher: None,
            raw_buf: BytesMut::new(),
            work_buf: Vec::new(),
            decrypt_buf: Vec::new(),
        }
    }

    #[must_use]
    pub const fn mode(&self) -> BatchMode {
        self.mode
    }

    #[must_use]
    pub const fn stage(&self) -> BatchStage {
        self.stage
    }

    #[must_use]
    pub const fn limits(&self) -> BatchLimits {
        self.limits
    }

    pub fn set_stage(&mut self, stage: BatchStage) {
        self.stage = stage;
    }

    pub fn enable_encryption(
        &mut self,
        key: [u8; ENCRYPTION_KEY_LEN],
    ) -> Result<(), ProtocolError> {
        if self.mode == BatchMode::NetherNet {
            return Err(ProtocolError::EncryptionUnsupportedOnNetherNet);
        }
        self.cipher = Some(PacketCipher::new(key));
        Ok(())
    }

    #[must_use]
    pub const fn is_encrypted(&self) -> bool {
        self.cipher.is_some()
    }

    pub fn encode(&mut self, packets: &[&[u8]], out: &mut BytesMut) -> Result<(), ProtocolError> {
        let start_len = out.len();
        if packets.len() > self.limits.max_batch_packets {
            return Err(ProtocolError::TooManyPackets {
                limit: self.limits.max_batch_packets,
            });
        }

        self.raw_buf.clear();
        let mut writer = Writer::new(&mut self.raw_buf);
        for packet in packets {
            if packet.is_empty() {
                self.trim_buffers();
                return Err(ProtocolError::EmptyPacket);
            }
            if packet.len() > self.limits.max_packet_bytes {
                self.trim_buffers();
                return Err(ProtocolError::PacketTooLarge {
                    length: packet.len(),
                    limit: self.limits.max_packet_bytes,
                });
            }
            if let Err(err) = writer.write_byte_array(packet) {
                self.trim_buffers();
                return Err(err.into());
            }
        }

        if self.raw_buf.len() > self.limits.max_decompressed_bytes {
            self.trim_buffers();
            return Err(ProtocolError::DecompressedTooLarge {
                limit: self.limits.max_decompressed_bytes,
            });
        }

        let body_start = start_len + usize::from(self.mode == BatchMode::RakNet);

        if self.mode == BatchMode::RakNet {
            out.put_u8(RAKNET_BATCH_HEADER);
        }

        let result = match self.stage {
            BatchStage::PreSettings => {
                out.extend_from_slice(&self.raw_buf);
                Ok(())
            }
            BatchStage::PostSettings {
                algorithm,
                threshold,
                level,
            } => {
                if algorithm == CompressionAlgorithm::None
                    || threshold == 0
                    || self.raw_buf.len() < threshold
                {
                    out.put_u8(CompressionAlgorithm::None.wire_id());
                    out.extend_from_slice(&self.raw_buf);
                    Ok(())
                } else {
                    out.put_u8(algorithm.wire_id());
                    match self.compressor.compress(
                        algorithm,
                        level,
                        &self.raw_buf,
                        &mut self.work_buf,
                    ) {
                        Ok(()) => {
                            out.extend_from_slice(&self.work_buf);
                            Ok(())
                        }
                        Err(err) => Err(err),
                    }
                }
            }
        };

        let result = result.and_then(|()| match &mut self.cipher {
            Some(cipher) => cipher.encrypt_suffix_in_place(out, body_start),
            None => Ok(()),
        });
        if result.is_err() {
            out.truncate(start_len);
        }

        self.trim_buffers();
        result
    }

    pub fn decode(&mut self, frame: &[u8], out: &mut Vec<Bytes>) -> Result<(), ProtocolError> {
        let payload = match self.mode {
            BatchMode::RakNet => match frame.split_first() {
                Some((&RAKNET_BATCH_HEADER, rest)) => rest,
                Some((&first, _)) => return Err(ProtocolError::InvalidBatchHeader(Some(first))),
                None => return Err(ProtocolError::InvalidBatchHeader(None)),
            },
            BatchMode::NetherNet => frame,
        };

        let max_cipher_len = max_compressed_payload_len(self.limits.max_decompressed_bytes)
            .saturating_add(1 + ENCRYPTION_TRAILER_LEN);
        let plain = if let Some(cipher) = &mut self.cipher {
            if payload.len() < ENCRYPTION_TRAILER_LEN {
                return Err(ProtocolError::EncryptedPayloadTooShort);
            }
            if payload.len() > max_cipher_len {
                return Err(ProtocolError::DecompressedTooLarge {
                    limit: self.limits.max_decompressed_bytes,
                });
            }
            self.decrypt_buf.clear();
            self.decrypt_buf.extend_from_slice(payload);
            if let Err(err) = cipher.decrypt_in_place(&mut self.decrypt_buf) {
                self.trim_buffers();
                return Err(err);
            }
            self.decrypt_buf.as_slice()
        } else {
            payload
        };

        let result = decode_stage(
            self.stage,
            self.limits,
            &mut self.compressor,
            &mut self.work_buf,
            plain,
            out,
        );

        self.trim_buffers();
        result
    }

    fn trim_buffers(&mut self) {
        self.raw_buf.clear();
        if self.raw_buf.capacity() > MAX_RETAINED_BUFFER_CAP {
            self.raw_buf = BytesMut::new();
        }
        let max_work_cap =
            MAX_RETAINED_BUFFER_CAP.min(self.limits.max_decompressed_bytes.saturating_add(1));
        self.work_buf.clear();
        if self.work_buf.capacity() > max_work_cap {
            self.work_buf = Vec::new();
        }
        self.decrypt_buf.clear();
        if self.decrypt_buf.capacity() > MAX_RETAINED_BUFFER_CAP {
            self.decrypt_buf = Vec::new();
        }
    }
}

fn decode_stage(
    stage: BatchStage,
    limits: BatchLimits,
    compressor: &mut Compressor,
    work_buf: &mut Vec<u8>,
    payload: &[u8],
    out: &mut Vec<Bytes>,
) -> Result<(), ProtocolError> {
    match stage {
        BatchStage::PreSettings => decode_uncompressed(payload, limits, out),
        BatchStage::PostSettings {
            algorithm: negotiated,
            ..
        } => {
            let Some((&algo_byte, body)) = payload.split_first() else {
                return Err(ProtocolError::MissingCompressionAlgorithm);
            };
            let wire_algo = CompressionAlgorithm::from_wire_id(algo_byte)?;
            if wire_algo == CompressionAlgorithm::None {
                decode_uncompressed(body, limits, out)
            } else if wire_algo != negotiated {
                Err(ProtocolError::UnexpectedCompressionAlgorithm {
                    expected: negotiated,
                    actual: wire_algo,
                })
            } else {
                compressor.decompress(wire_algo, body, limits.max_decompressed_bytes, work_buf)?;
                let count = validate_batch(work_buf, limits)?;
                let frozen = Bytes::copy_from_slice(work_buf);
                split_validated_batch(frozen, count, out)
            }
        }
    }
}

fn decode_uncompressed(
    raw: &[u8],
    limits: BatchLimits,
    out: &mut Vec<Bytes>,
) -> Result<(), ProtocolError> {
    if raw.len() > limits.max_decompressed_bytes {
        return Err(ProtocolError::DecompressedTooLarge {
            limit: limits.max_decompressed_bytes,
        });
    }
    let count = validate_batch(raw, limits)?;
    let frozen = Bytes::copy_from_slice(raw);
    split_validated_batch(frozen, count, out)
}

fn validate_batch(data: &[u8], limits: BatchLimits) -> Result<usize, ProtocolError> {
    let mut reader = Reader::new(data);
    let mut count = 0usize;

    while !reader.is_empty() {
        if count >= limits.max_batch_packets {
            return Err(ProtocolError::TooManyPackets {
                limit: limits.max_batch_packets,
            });
        }
        let length = reader.read_var_u32()? as usize;
        if length == 0 {
            return Err(ProtocolError::EmptyPacket);
        }
        if length > limits.max_packet_bytes {
            return Err(ProtocolError::PacketTooLarge {
                length,
                limit: limits.max_packet_bytes,
            });
        }
        let remaining = reader.remaining();
        if length > remaining {
            return Err(ProtocolError::TruncatedPacket {
                declared: length,
                remaining,
            });
        }
        reader.skip(length)?;
        count += 1;
    }

    Ok(count)
}

fn split_validated_batch(
    frozen: Bytes,
    count: usize,
    out: &mut Vec<Bytes>,
) -> Result<(), ProtocolError> {
    let total = frozen.len();
    out.reserve(count);
    let mut reader = Reader::new(&frozen);
    while !reader.is_empty() {
        let length = reader.read_var_u32()? as usize;
        let start = total.saturating_sub(reader.remaining());
        reader.skip(length)?;
        let end = start + length;
        out.push(frozen.slice(start..end));
    }
    Ok(())
}
