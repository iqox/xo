use bytes::BytesMut;
use xo_binary::{DecodeError, EncodeError, Reader, Writer};

#[test]
fn roundtrip_fixed_primitives() {
    let mut buf = BytesMut::new();
    let mut w = Writer::new(&mut buf);
    w.write_u8(0x7f);
    w.write_i8(-42);
    w.write_bool(true);
    w.write_bool(false);
    w.write_u16_le(0x1234);
    w.write_u16_be(0x5678);
    w.write_i16_le(-32000);
    w.write_u24_le(0x12_3456);
    w.write_u32_le(0xdead_beef);
    w.write_u32_be(0xcafe_babe);
    w.write_i32_le(-987_654_321);
    w.write_u64_le(0x0102_0304_0506_0708);
    w.write_u64_be(0x1122_3344_5566_7788);
    w.write_i64_le(-1_234_567_890_123);
    w.write_i64_be(-9_876_543_210_987);
    w.write_f32_le(3.25);
    w.write_f64_le(-42.5);
    w.write_slice(&[0x00, 0x00, 0xaa, 0xbb]);

    let mut r = Reader::new(&buf);
    assert_eq!(r.peek_u8().unwrap(), 0x7f);
    assert_eq!(r.read_u8().unwrap(), 0x7f);
    assert_eq!(r.read_i8().unwrap(), -42);
    assert!(r.read_bool().unwrap());
    assert!(!r.read_bool().unwrap());
    assert_eq!(r.read_u16_le().unwrap(), 0x1234);
    assert_eq!(r.read_u16_be().unwrap(), 0x5678);
    assert_eq!(r.read_i16_le().unwrap(), -32000);
    assert_eq!(r.read_u24_le().unwrap(), 0x12_3456);
    assert_eq!(r.read_u32_le().unwrap(), 0xdead_beef);
    assert_eq!(r.read_u32_be().unwrap(), 0xcafe_babe);
    assert_eq!(r.read_i32_le().unwrap(), -987_654_321);
    assert_eq!(r.read_u64_le().unwrap(), 0x0102_0304_0506_0708);
    assert_eq!(r.read_u64_be().unwrap(), 0x1122_3344_5566_7788);
    assert_eq!(r.read_i64_le().unwrap(), -1_234_567_890_123);
    assert_eq!(r.read_i64_be().unwrap(), -9_876_543_210_987);
    assert!((r.read_f32_le().unwrap() - 3.25).abs() < f32::EPSILON);
    assert!((r.read_f64_le().unwrap() + 42.5).abs() < f64::EPSILON);
    r.skip(2).unwrap();
    assert_eq!(r.remaining(), 2);
    assert_eq!(r.read_remaining(), &[0xaa, 0xbb]);
    assert!(r.is_empty());
}

#[test]
fn roundtrip_varints_and_zigzag_boundaries() {
    let mut buf = BytesMut::new();
    let u32_values = [0, 1, 127, 128, 300, 16_384, u32::MAX];
    let i32_values = [0, 1, -1, 127, -128, 300, -300, i32::MIN, i32::MAX];
    let u64_values = [0, 1, 127, 16_384, u64::from(u32::MAX) + 1, u64::MAX];
    let i64_values = [0, 1, -1, 127, -128, i64::MIN, i64::MAX];

    let mut w = Writer::new(&mut buf);
    for &v in &u32_values {
        w.write_var_u32(v);
    }
    for &v in &i32_values {
        w.write_var_i32(v);
    }
    for &v in &u64_values {
        w.write_var_u64(v);
    }
    for &v in &i64_values {
        w.write_var_i64(v);
    }

    let mut r = Reader::new(&buf);
    for &expected in &u32_values {
        assert_eq!(r.read_var_u32().unwrap(), expected);
    }
    for &expected in &i32_values {
        assert_eq!(r.read_var_i32().unwrap(), expected);
    }
    for &expected in &u64_values {
        assert_eq!(r.read_var_u64().unwrap(), expected);
    }
    for &expected in &i64_values {
        assert_eq!(r.read_var_i64().unwrap(), expected);
    }
    assert!(r.is_empty());
}

#[test]
fn roundtrip_strings_and_byte_arrays() {
    let mut buf = BytesMut::new();
    let mut w = Writer::new(&mut buf);
    w.write_str("").unwrap();
    w.write_str("xo server").unwrap();
    w.write_str_u16_le("piedra").unwrap();
    w.write_byte_array(&[1, 2, 3, 4]).unwrap();
    assert_eq!(w.as_slice().len(), w.len());
    assert!(!w.is_empty());

    let mut r = Reader::new(&buf);
    assert_eq!(r.read_str(16).unwrap(), "");
    assert_eq!(r.read_str(16).unwrap(), "xo server");
    assert_eq!(r.read_str_u16_le(16).unwrap(), "piedra");
    assert_eq!(r.read_byte_array(16).unwrap(), &[1, 2, 3, 4]);
    assert!(r.is_empty());
}

#[test]
fn roundtrip_bedrock_uuid_reverses_both_halves() {
    let uuid = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut buf = BytesMut::new();
    let mut w = Writer::new(&mut buf);
    w.write_uuid(uuid);

    assert_eq!(
        buf.as_ref(),
        &[7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8]
    );

    let mut r = Reader::new(&buf);
    assert_eq!(r.read_uuid().unwrap(), uuid);
    assert!(r.is_empty());
}

#[test]
fn rejects_unexpected_eof() {
    let mut r = Reader::new(&[0x01, 0x02]);
    assert_eq!(r.read_u32_le(), Err(DecodeError::UnexpectedEof));
    assert_eq!(r.read_u24_le(), Err(DecodeError::UnexpectedEof));
    assert_eq!(r.read_u16_le(), Ok(0x0201));
    assert_eq!(r.read_u8(), Err(DecodeError::UnexpectedEof));
}

#[test]
fn rejects_varint_and_varlong_exceeding_max_bytes() {
    let oversized_u32 = [0x80, 0x80, 0x80, 0x80, 0x80, 0x01];
    let mut r32 = Reader::new(&oversized_u32);
    assert_eq!(r32.read_var_u32(), Err(DecodeError::VarIntTooLong));

    let oversized_u64 = [0x80; 11];
    let mut r64 = Reader::new(&oversized_u64);
    assert_eq!(r64.read_var_u64(), Err(DecodeError::VarIntTooLong));
}

#[test]
fn rejects_varint_and_varlong_with_overflow_bits_in_final_byte() {
    let overflow_u32 = [0x80, 0x80, 0x80, 0x80, 0x10];
    let mut r32 = Reader::new(&overflow_u32);
    assert_eq!(r32.read_var_u32(), Err(DecodeError::VarIntTooLong));

    let overflow_u64 = [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02];
    let mut r64 = Reader::new(&overflow_u64);
    assert_eq!(r64.read_var_u64(), Err(DecodeError::VarIntTooLong));
}

#[test]
fn rejects_length_limit_exceeded() {
    let mut buf = BytesMut::new();
    let mut w = Writer::new(&mut buf);
    w.write_var_u32(100);
    w.write_var_u32(50);
    w.write_u16_le(32);

    let mut r = Reader::new(&buf);
    assert_eq!(
        r.read_byte_array(10),
        Err(DecodeError::LengthLimitExceeded { max: 10, got: 100 })
    );
    assert_eq!(
        r.read_str(10),
        Err(DecodeError::LengthLimitExceeded { max: 10, got: 50 })
    );
    assert_eq!(
        r.read_str_u16_le(10),
        Err(DecodeError::LengthLimitExceeded { max: 10, got: 32 })
    );
}

#[test]
fn rejects_invalid_utf8() {
    let mut buf = BytesMut::new();
    let mut w = Writer::new(&mut buf);
    w.write_byte_array(&[0xff, 0xfe, 0xfd]).unwrap();

    let mut r = Reader::new(&buf);
    assert_eq!(r.read_str(16), Err(DecodeError::InvalidUtf8));
}

#[test]
fn rejects_u16_string_exceeding_max_length() {
    let oversized = "a".repeat(usize::from(u16::MAX) + 1);
    let mut buf = BytesMut::new();
    let mut w = Writer::new(&mut buf);
    assert_eq!(
        w.write_str_u16_le(&oversized),
        Err(EncodeError::LengthLimitExceeded {
            max: usize::from(u16::MAX),
            got: oversized.len(),
        })
    );
}
