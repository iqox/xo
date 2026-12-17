use bytes::{Bytes, BytesMut};
use xo_binary::{Reader, Writer};
use xo_protocol::{
    BatchCodec, BatchLimits, BatchMode, BatchStage, CompressionAlgorithm, MAX_PACKET_ID,
    MAX_SUBCLIENT_ID, PacketHeader, ProtocolError, RAKNET_BATCH_HEADER,
};

#[test]
fn packet_header_roundtrip_and_rejects_out_of_range_values_and_high_bits() {
    let header = PacketHeader {
        packet_id: 193,
        sender_subclient: 2,
        target_subclient: 3,
    };
    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    header.encode(&mut writer).unwrap();

    let mut reader = Reader::new(&buf);
    let decoded = PacketHeader::decode(&mut reader).unwrap();
    assert_eq!(decoded, header);
    assert!(reader.is_empty());

    let mut bad_buf = BytesMut::new();
    let mut bad_writer = Writer::new(&mut bad_buf);
    assert_eq!(
        PacketHeader {
            packet_id: MAX_PACKET_ID + 1,
            sender_subclient: 0,
            target_subclient: 0,
        }
        .encode(&mut bad_writer),
        Err(ProtocolError::InvalidPacketId(MAX_PACKET_ID + 1))
    );
    assert_eq!(
        PacketHeader {
            packet_id: 1,
            sender_subclient: MAX_SUBCLIENT_ID + 1,
            target_subclient: 0,
        }
        .encode(&mut bad_writer),
        Err(ProtocolError::InvalidSubclientId(MAX_SUBCLIENT_ID + 1))
    );
    assert_eq!(
        PacketHeader {
            packet_id: 1,
            sender_subclient: 0,
            target_subclient: MAX_SUBCLIENT_ID + 1,
        }
        .encode(&mut bad_writer),
        Err(ProtocolError::InvalidSubclientId(MAX_SUBCLIENT_ID + 1))
    );

    bad_buf.clear();
    Writer::new(&mut bad_buf).write_var_u32(1 << 14);
    let mut bad_reader = Reader::new(&bad_buf);
    assert_eq!(
        PacketHeader::decode(&mut bad_reader),
        Err(ProtocolError::InvalidPacketHeader(1 << 14))
    );
}

#[test]
fn raknet_pre_settings_roundtrip_and_rejects_missing_header() {
    let mut codec = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    let mut encoded = BytesMut::new();
    let p1 = b"\x01\x02\x03";
    let p2 = b"\x04\x05";
    codec.encode(&[p1, p2], &mut encoded).unwrap();

    assert_eq!(encoded[0], RAKNET_BATCH_HEADER);

    let mut packets = Vec::new();
    codec.decode(&encoded, &mut packets).unwrap();
    assert_eq!(packets.len(), 2);
    assert_eq!(packets[0].as_ref(), p1);
    assert_eq!(packets[1].as_ref(), p2);

    assert_eq!(
        codec.decode(&[], &mut packets),
        Err(ProtocolError::InvalidBatchHeader(None))
    );
    assert_eq!(
        codec.decode(&[0x00, 0x01, 0x02], &mut packets),
        Err(ProtocolError::InvalidBatchHeader(Some(0x00)))
    );
}

#[test]
fn nethernet_omits_0xfe_header_in_pre_and_post_settings() {
    let mut codec = BatchCodec::new(BatchMode::NetherNet, BatchLimits::default());
    let mut encoded = BytesMut::new();
    codec.encode(&[b"hello"], &mut encoded).unwrap();
    assert_eq!(encoded[0], 5);

    let mut out = Vec::new();
    codec.decode(&encoded, &mut out).unwrap();
    assert_eq!(out, vec![Bytes::from_static(b"hello")]);

    codec.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Flate,
        threshold: 256,
        level: 6,
    });
    encoded.clear();
    out.clear();
    codec.encode(&[b"world"], &mut encoded).unwrap();
    assert_eq!(encoded[0], CompressionAlgorithm::None.wire_id());

    codec.decode(&encoded, &mut out).unwrap();
    assert_eq!(out, vec![Bytes::from_static(b"world")]);
}

#[test]
fn post_settings_threshold_sends_0xff_raw_below_threshold_and_compresses_above() {
    let mut codec = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    codec.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Flate,
        threshold: 64,
        level: 6,
    });

    let mut small = BytesMut::new();
    codec.encode(&[b"small"], &mut small).unwrap();
    assert_eq!(small[0], RAKNET_BATCH_HEADER);
    assert_eq!(small[1], CompressionAlgorithm::None.wire_id());

    let large_payload = vec![b'A'; 512];
    let mut large = BytesMut::new();
    codec.encode(&[&large_payload], &mut large).unwrap();
    assert_eq!(large[0], RAKNET_BATCH_HEADER);
    assert_eq!(large[1], CompressionAlgorithm::Flate.wire_id());
    assert!(large.len() < large_payload.len());

    let mut out = Vec::new();
    codec.decode(&small, &mut out).unwrap();
    codec.decode(&large, &mut out).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].as_ref(), b"small");
    assert_eq!(out[1].as_ref(), large_payload.as_slice());
}

#[test]
fn flate_and_snappy_roundtrip_across_multiple_batches_reusing_codec_state() {
    for algorithm in [CompressionAlgorithm::Flate, CompressionAlgorithm::Snappy] {
        let mut encoder = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
        let mut decoder = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
        let stage = BatchStage::PostSettings {
            algorithm,
            threshold: 16,
            level: 6,
        };
        encoder.set_stage(stage);
        decoder.set_stage(stage);

        for round in 0..4u8 {
            let p1 = vec![round + 1; 128];
            let p2 = vec![round + 2; 200];
            let mut wire = BytesMut::new();
            encoder.encode(&[&p1, &p2], &mut wire).unwrap();
            assert_eq!(wire[1], algorithm.wire_id());

            let mut out = Vec::new();
            decoder.decode(&wire, &mut out).unwrap();
            assert_eq!(out.len(), 2);
            assert_eq!(out[0].as_ref(), p1.as_slice());
            assert_eq!(out[1].as_ref(), p2.as_slice());
        }
    }
}

#[test]
fn rejects_unexpected_compression_algorithm_and_unknown_algorithm_byte() {
    let mut encoder = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    encoder.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Snappy,
        threshold: 1,
        level: 6,
    });
    let mut wire = BytesMut::new();
    encoder
        .encode(&[b"compressible_payload"], &mut wire)
        .unwrap();

    let mut flate_decoder = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    flate_decoder.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Flate,
        threshold: 1,
        level: 6,
    });

    let mut out = Vec::new();
    assert_eq!(
        flate_decoder.decode(&wire, &mut out),
        Err(ProtocolError::UnexpectedCompressionAlgorithm {
            expected: CompressionAlgorithm::Flate,
            actual: CompressionAlgorithm::Snappy,
        })
    );

    assert_eq!(
        flate_decoder.decode(&[RAKNET_BATCH_HEADER, 0x42, 0x01, 0x02], &mut out),
        Err(ProtocolError::UnknownCompressionAlgorithm(0x42))
    );
    assert_eq!(
        flate_decoder.decode(&[RAKNET_BATCH_HEADER], &mut out),
        Err(ProtocolError::MissingCompressionAlgorithm)
    );
}

#[test]
fn rejects_flate_and_snappy_zip_bombs_and_oversized_uncompressed_batches() {
    let bomb_raw = vec![0x7Au8; 4096];

    let mut flate_encoder = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    flate_encoder.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Flate,
        threshold: 1,
        level: 9,
    });
    let mut flate_frame = BytesMut::new();
    flate_encoder
        .encode(&[&bomb_raw], &mut flate_frame)
        .unwrap();

    let mut snappy_encoder = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    snappy_encoder.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Snappy,
        threshold: 1,
        level: 6,
    });
    let mut snappy_frame = BytesMut::new();
    snappy_encoder
        .encode(&[&bomb_raw], &mut snappy_frame)
        .unwrap();

    let mut raw_encoder = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    raw_encoder.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::None,
        threshold: 1,
        level: 0,
    });
    let mut raw_frame = BytesMut::new();
    raw_encoder.encode(&[&bomb_raw], &mut raw_frame).unwrap();

    let limits = BatchLimits {
        max_decompressed_bytes: 512,
        max_batch_packets: 16,
        max_packet_bytes: 4096,
    };

    let mut flate_decoder = BatchCodec::new(BatchMode::RakNet, limits);
    flate_decoder.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Flate,
        threshold: 1,
        level: 6,
    });
    let mut out = Vec::new();
    assert_eq!(
        flate_decoder.decode(&flate_frame, &mut out),
        Err(ProtocolError::DecompressedTooLarge { limit: 512 })
    );
    assert_eq!(
        flate_decoder.decode(&raw_frame, &mut out),
        Err(ProtocolError::DecompressedTooLarge { limit: 512 })
    );

    let mut snappy_decoder = BatchCodec::new(BatchMode::RakNet, limits);
    snappy_decoder.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Snappy,
        threshold: 1,
        level: 6,
    });
    assert_eq!(
        snappy_decoder.decode(&snappy_frame, &mut out),
        Err(ProtocolError::DecompressedTooLarge { limit: 512 })
    );
}

#[test]
fn rejects_malformed_batch_atomically_without_mutating_output_vec() {
    let limits = BatchLimits {
        max_decompressed_bytes: 4096,
        max_batch_packets: 2,
        max_packet_bytes: 16,
    };
    let mut codec = BatchCodec::new(BatchMode::NetherNet, limits);

    let mut out = vec![Bytes::from_static(b"existing")];

    let empty_second = [1, 0xAA, 0];
    assert_eq!(
        codec.decode(&empty_second, &mut out),
        Err(ProtocolError::EmptyPacket)
    );
    assert_eq!(out, vec![Bytes::from_static(b"existing")]);

    let truncated_second = [1, 0xAA, 5, 0xBB, 0xCC];
    assert_eq!(
        codec.decode(&truncated_second, &mut out),
        Err(ProtocolError::TruncatedPacket {
            declared: 5,
            remaining: 2,
        })
    );
    assert_eq!(out, vec![Bytes::from_static(b"existing")]);

    let too_many = [1, 0x01, 1, 0x02, 1, 0x03];
    assert_eq!(
        codec.decode(&too_many, &mut out),
        Err(ProtocolError::TooManyPackets { limit: 2 })
    );
    assert_eq!(out, vec![Bytes::from_static(b"existing")]);

    let mut packet_too_large = vec![1, 0x01, 17];
    packet_too_large.extend_from_slice(&[0xEE; 17]);
    assert_eq!(
        codec.decode(&packet_too_large, &mut out),
        Err(ProtocolError::PacketTooLarge {
            length: 17,
            limit: 16,
        })
    );
    assert_eq!(out, vec![Bytes::from_static(b"existing")]);
}

#[test]
fn threshold_zero_disables_compression_and_sends_0xff_raw() {
    let mut codec = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    codec.set_stage(BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Flate,
        threshold: 0,
        level: 6,
    });

    let large = vec![b'X'; 2048];
    let mut wire = BytesMut::new();
    codec.encode(&[&large], &mut wire).unwrap();
    assert_eq!(wire[0], RAKNET_BATCH_HEADER);
    assert_eq!(wire[1], CompressionAlgorithm::None.wire_id());

    let mut out = Vec::new();
    codec.decode(&wire, &mut out).unwrap();
    assert_eq!(out, vec![Bytes::from(large)]);
}

#[test]
fn encode_leaves_output_buffer_untouched_on_error() {
    let limits = BatchLimits {
        max_decompressed_bytes: 32,
        max_batch_packets: 2,
        max_packet_bytes: 16,
    };
    let mut codec = BatchCodec::new(BatchMode::RakNet, limits);
    let mut out = BytesMut::from(&b"prefix"[..]);

    assert_eq!(
        codec.encode(&[&[]], &mut out),
        Err(ProtocolError::EmptyPacket)
    );
    assert_eq!(out.as_ref(), b"prefix");

    assert_eq!(
        codec.encode(&[&[1; 17]], &mut out),
        Err(ProtocolError::PacketTooLarge {
            length: 17,
            limit: 16,
        })
    );
    assert_eq!(out.as_ref(), b"prefix");

    assert_eq!(
        codec.encode(&[&[1; 16], &[2; 16]], &mut out),
        Err(ProtocolError::DecompressedTooLarge { limit: 32 })
    );
    assert_eq!(out.as_ref(), b"prefix");
}
