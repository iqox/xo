use bytes::{Bytes, BytesMut};
use xo_protocol::{
    BatchCodec, BatchLimits, BatchMode, BatchStage, CompressionAlgorithm, ENCRYPTION_KEY_LEN,
    PacketCipher, ProtocolError, RAKNET_BATCH_HEADER, derive_key_from_secret, derive_shared_key,
    derive_shared_key_from_scalar, public_key_spki_from_scalar,
};

#[test]
fn p384_ecdh_key_derivation_is_symmetric_and_rejects_invalid_keys() {
    let mut server_scalar = [0_u8; 48];
    server_scalar[47] = 7;
    let mut client_scalar = [0_u8; 48];
    client_scalar[47] = 11;
    let salt = b"0123456789abcdef";

    let server_spki = public_key_spki_from_scalar(&server_scalar).unwrap();
    let client_spki = public_key_spki_from_scalar(&client_scalar).unwrap();

    let server_key = derive_shared_key_from_scalar(&server_scalar, &client_spki, salt).unwrap();
    let client_key = derive_shared_key_from_scalar(&client_scalar, &server_spki, salt).unwrap();
    assert_eq!(server_key, client_key);

    assert_eq!(
        derive_shared_key_from_scalar(&[0_u8; 48], &client_spki, salt),
        Err(ProtocolError::InvalidPrivateKey)
    );
    assert_eq!(
        derive_shared_key_from_scalar(&server_scalar, &[1, 2, 3], salt),
        Err(ProtocolError::InvalidPublicKey)
    );
    assert_eq!(
        derive_shared_key(&[1, 2, 3], &client_spki, salt),
        Err(ProtocolError::InvalidPrivateKey)
    );

    let key_a = derive_key_from_secret(&[9; 48], b"salt-a");
    let key_b = derive_key_from_secret(&[9; 48], b"salt-b");
    assert_ne!(key_a, key_b);
}

#[test]
fn packet_cipher_roundtrip_across_multiple_messages_with_counters() {
    let key = [0x42_u8; ENCRYPTION_KEY_LEN];
    let mut sender = PacketCipher::new(key);
    let mut receiver = PacketCipher::new(key);

    let messages = [
        b"\x00first packet".as_slice(),
        b"\xffsecond packet with identical prefix".as_slice(),
        b"\x00third packet".as_slice(),
    ];

    let mut encrypted_frames = Vec::with_capacity(messages.len());
    for msg in messages {
        let mut buf = BytesMut::from(msg);
        sender.encrypt_in_place(&mut buf).unwrap();
        assert_eq!(buf.len(), msg.len() + 8);
        assert_ne!(&buf[..msg.len()], msg);
        encrypted_frames.push(buf.to_vec());
    }
    assert_ne!(encrypted_frames[0], encrypted_frames[2]);

    for (frame, expected) in encrypted_frames.into_iter().zip(messages) {
        let mut buf = frame;
        receiver.decrypt_in_place(&mut buf).unwrap();
        assert_eq!(buf.as_slice(), expected);
    }
}

#[test]
fn packet_cipher_rejects_tampered_ciphertext_tampered_trailer_and_short_input() {
    let key = [0xA5_u8; ENCRYPTION_KEY_LEN];
    let mut sender = PacketCipher::new(key);

    let mut short = vec![1, 2, 3, 4, 5, 6, 7];
    let mut receiver_short = PacketCipher::new(key);
    assert_eq!(
        receiver_short.decrypt_in_place(&mut short),
        Err(ProtocolError::EncryptedPayloadTooShort)
    );

    let mut wire = BytesMut::from(&b"hello bedrock"[..]);
    sender.encrypt_in_place(&mut wire).unwrap();

    let mut bad_ciphertext = wire.to_vec();
    bad_ciphertext[0] ^= 0x01;
    let mut receiver_ct = PacketCipher::new(key);
    assert_eq!(
        receiver_ct.decrypt_in_place(&mut bad_ciphertext),
        Err(ProtocolError::InvalidPacketChecksum)
    );

    let mut bad_trailer = wire.to_vec();
    let last = bad_trailer.len() - 1;
    bad_trailer[last] ^= 0x80;
    let mut receiver_tr = PacketCipher::new(key);
    assert_eq!(
        receiver_tr.decrypt_in_place(&mut bad_trailer),
        Err(ProtocolError::InvalidPacketChecksum)
    );
}

#[test]
fn batch_codec_raknet_encrypted_roundtrip_with_flate_and_raw_below_threshold() {
    let key = derive_key_from_secret(&[0x55; 48], b"handshake-salt");
    let mut server = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    let mut client = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());

    let stage = BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Flate,
        threshold: 64,
        level: 6,
    };
    server.set_stage(stage);
    client.set_stage(stage);
    server.enable_encryption(key).unwrap();
    client.enable_encryption(key).unwrap();
    assert!(server.is_encrypted());
    assert!(client.is_encrypted());

    let mut wire_small = BytesMut::new();
    server.encode(&[b"ping"], &mut wire_small).unwrap();
    assert_eq!(wire_small[0], RAKNET_BATCH_HEADER);
    assert_ne!(wire_small[1], CompressionAlgorithm::None.wire_id());

    let large = vec![b'Z'; 512];
    let mut wire_large = BytesMut::new();
    server.encode(&[&large], &mut wire_large).unwrap();
    assert_eq!(wire_large[0], RAKNET_BATCH_HEADER);

    let mut out = Vec::new();
    client.decode(&wire_small, &mut out).unwrap();
    client.decode(&wire_large, &mut out).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0], Bytes::from_static(b"ping"));
    assert_eq!(out[1].as_ref(), large.as_slice());
}

#[test]
fn batch_codec_rejects_encryption_on_nethernet() {
    let mut codec = BatchCodec::new(BatchMode::NetherNet, BatchLimits::default());
    assert_eq!(
        codec.enable_encryption([0x11; ENCRYPTION_KEY_LEN]),
        Err(ProtocolError::EncryptionUnsupportedOnNetherNet)
    );
    assert!(!codec.is_encrypted());
}

#[test]
fn batch_codec_raknet_encrypted_snappy_incompressible_near_limit_roundtrips() {
    let limits = BatchLimits {
        max_decompressed_bytes: 512,
        max_batch_packets: 4,
        max_packet_bytes: 512,
    };
    let key = derive_key_from_secret(&[0x77; 48], b"snappy-salt-0001");
    let mut server = BatchCodec::new(BatchMode::RakNet, limits);
    let mut client = BatchCodec::new(BatchMode::RakNet, limits);

    let stage = BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Snappy,
        threshold: 1,
        level: 0,
    };
    server.set_stage(stage);
    client.set_stage(stage);
    server.enable_encryption(key).unwrap();
    client.enable_encryption(key).unwrap();

    let mut incompressible = vec![0_u8; 508];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    for byte in &mut incompressible {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        *byte = (state >> 56) as u8;
    }

    let mut wire = BytesMut::new();
    server.encode(&[&incompressible], &mut wire).unwrap();
    assert!(wire.len() > limits.max_decompressed_bytes);

    let mut out = Vec::new();
    client.decode(&wire, &mut out).unwrap();
    assert_eq!(out, vec![Bytes::from(incompressible)]);
}
