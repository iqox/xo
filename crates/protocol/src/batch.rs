use bytes::{BufMut, Bytes, BytesMut};
use xo_binary::{Reader, Writer};

use crate::compression::{CompressionAlgorithm, Compressor};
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
    raw_buf: BytesMut,
    work_buf: Vec<u8>,
}

impl BatchCodec {
    #[must_use]
    pub fn new(mode: BatchMode, limits: BatchLimits) -> Self {
        Self {
            mode,
            stage: BatchStage::PreSettings,
            limits,
            compressor: Compressor::new(),
            raw_buf: BytesMut::new(),
            work_buf: Vec::new(),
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

    pub fn encode(&mut self, packets: &[&[u8]], out: &mut BytesMut) -> Result<(), ProtocolError> {
        if packets.len() > self.limits.max_batch_packets {
            return Err(ProtocolError::TooManyPackets {
                limit: self.limits.max_batch_packets,
            });
        }

        self.raw_buf.clear();
        let mut writer = Writer::new(&mut self.raw_buf);
        for packet in packets {
            if packet.is_empty() {
                return Err(ProtocolError::EmptyPacket);
            }
            if packet.len() > self.limits.max_packet_bytes {
                return Err(ProtocolError::PacketTooLarge {
                    length: packet.len(),
                    limit: self.limits.max_packet_bytes,
                });
            }
            writer.write_byte_array(packet)?;
        }

        if self.raw_buf.len() > self.limits.max_decompressed_bytes {
            self.trim_buffers();
            return Err(ProtocolError::DecompressedTooLarge {
                limit: self.limits.max_decompressed_bytes,
            });
        }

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
                if algorithm == CompressionAlgorithm::None || self.raw_buf.len() < threshold {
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

        let result = match self.stage {
            BatchStage::PreSettings => self.decode_uncompressed(payload, out),
            BatchStage::PostSettings {
                algorithm: negotiated,
                ..
            } => {
                let Some((&algo_byte, body)) = payload.split_first() else {
                    return Err(ProtocolError::MissingCompressionAlgorithm);
                };
                let wire_algo = CompressionAlgorithm::from_wire_id(algo_byte)?;
                if wire_algo == CompressionAlgorithm::None {
                    self.decode_uncompressed(body, out)
                } else if wire_algo != negotiated {
                    Err(ProtocolError::UnexpectedCompressionAlgorithm {
                        expected: negotiated,
                        actual: wire_algo,
                    })
                } else {
                    self.compressor.decompress(
                        wire_algo,
                        body,
                        self.limits.max_decompressed_bytes,
                        &mut self.work_buf,
                    )?;
                    let count = validate_batch(&self.work_buf, self.limits)?;
                    let frozen = Bytes::copy_from_slice(&self.work_buf);
                    split_validated_batch(frozen, count, out)
                }
            }
        };

        self.trim_buffers();
        result
    }

    fn decode_uncompressed(&self, raw: &[u8], out: &mut Vec<Bytes>) -> Result<(), ProtocolError> {
        if raw.len() > self.limits.max_decompressed_bytes {
            return Err(ProtocolError::DecompressedTooLarge {
                limit: self.limits.max_decompressed_bytes,
            });
        }
        let count = validate_batch(raw, self.limits)?;
        let frozen = Bytes::copy_from_slice(raw);
        split_validated_batch(frozen, count, out)
    }

    fn trim_buffers(&mut self) {
        self.raw_buf.clear();
        if self.raw_buf.capacity() > MAX_RETAINED_BUFFER_CAP {
            self.raw_buf = BytesMut::new();
        }
        self.work_buf.clear();
        if self.work_buf.capacity() > MAX_RETAINED_BUFFER_CAP {
            self.work_buf = Vec::new();
        }
    }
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
