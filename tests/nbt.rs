use std::collections::BTreeMap;

use bytes::BytesMut;
use xo_binary::{Reader, Writer};
use xo_nbt::{
    MAX_NBT_DEPTH, MAX_NBT_LIST_LEN, MAX_NBT_TOTAL_BYTES, MAX_NBT_TOTAL_TAGS, NbtEncoding,
    NbtError, NbtTag, decode, decode_optional, encode,
};

fn sample_compound() -> NbtTag {
    let mut nested = BTreeMap::new();
    nested.insert("flag".to_owned(), NbtTag::Byte(1));
    nested.insert("label".to_owned(), NbtTag::String("xo".to_owned()));

    let mut root = BTreeMap::new();
    root.insert("byte".to_owned(), NbtTag::Byte(-12));
    root.insert("short".to_owned(), NbtTag::Short(-1234));
    root.insert("int".to_owned(), NbtTag::Int(-123_456));
    root.insert("long".to_owned(), NbtTag::Long(-9_876_543_210));
    root.insert("float".to_owned(), NbtTag::Float(1.5));
    root.insert("double".to_owned(), NbtTag::Double(-2.25));
    root.insert("bytes".to_owned(), NbtTag::ByteArray(vec![1, 2, 3, 4]));
    root.insert("text".to_owned(), NbtTag::String("stone".to_owned()));
    root.insert(
        "list".to_owned(),
        NbtTag::List(vec![NbtTag::Int(10), NbtTag::Int(-20), NbtTag::Int(30)]),
    );
    root.insert("empty_list".to_owned(), NbtTag::List(Vec::new()));
    root.insert("nested".to_owned(), NbtTag::Compound(nested));
    root.insert("ints".to_owned(), NbtTag::IntArray(vec![-1, 0, 1, 2]));
    root.insert(
        "longs".to_owned(),
        NbtTag::LongArray(vec![i64::MIN, 0, i64::MAX]),
    );
    NbtTag::Compound(root)
}

#[test]
fn roundtrip_all_tags_little_endian() {
    let input = sample_compound();
    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    encode(&mut writer, NbtEncoding::LittleEndian, "root", &input).unwrap();

    let mut reader = Reader::new(&buf);
    let (name, output) = decode(&mut reader, NbtEncoding::LittleEndian).unwrap();
    assert_eq!(name, "root");
    assert_eq!(output, input);
    assert!(reader.is_empty());
}

#[test]
fn roundtrip_all_tags_network_little_endian() {
    let input = sample_compound();
    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    encode(&mut writer, NbtEncoding::NetworkLittleEndian, "net", &input).unwrap();

    let mut reader = Reader::new(&buf);
    let (name, output) = decode(&mut reader, NbtEncoding::NetworkLittleEndian).unwrap();
    assert_eq!(name, "net");
    assert_eq!(output, input);
    assert!(reader.is_empty());
}

#[test]
fn little_endian_air_block_compound_matches_exact_bytes() {
    let mut root = BTreeMap::new();
    root.insert("states".to_owned(), NbtTag::Compound(BTreeMap::new()));
    root.insert(
        "name".to_owned(),
        NbtTag::String("minecraft:air".to_owned()),
    );

    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    encode(
        &mut writer,
        NbtEncoding::LittleEndian,
        "",
        &NbtTag::Compound(root),
    )
    .unwrap();

    let expected: &[u8] = &[
        0x0a, 0x00, 0x00, 0x08, 0x04, 0x00, b'n', b'a', b'm', b'e', 0x0d, 0x00, b'm', b'i', b'n',
        b'e', b'c', b'r', b'a', b'f', b't', b':', b'a', b'i', b'r', 0x0a, 0x06, 0x00, b's', b't',
        b'a', b't', b'e', b's', 0x00, 0x00,
    ];
    assert_eq!(buf.as_ref(), expected);
}

#[test]
fn decode_optional_handles_end_tag_and_compound() {
    let mut empty_reader = Reader::new(&[0x00, 0xaa]);
    assert_eq!(
        decode_optional(&mut empty_reader, NbtEncoding::NetworkLittleEndian),
        Ok(None)
    );
    assert_eq!(empty_reader.remaining(), 1);

    let mut root = BTreeMap::new();
    root.insert("Damage".to_owned(), NbtTag::Int(12));
    let expected = NbtTag::Compound(root);
    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    encode(
        &mut writer,
        NbtEncoding::NetworkLittleEndian,
        "item",
        &expected,
    )
    .unwrap();

    let mut reader = Reader::new(&buf);
    assert_eq!(
        decode_optional(&mut reader, NbtEncoding::NetworkLittleEndian),
        Ok(Some(("item".to_owned(), expected)))
    );

    let mut bad_reader = Reader::new(&[0x03, 0x00, 0x00]);
    assert_eq!(
        decode_optional(&mut bad_reader, NbtEncoding::LittleEndian),
        Err(NbtError::RootNotCompound(3))
    );
}

#[test]
fn typed_accessors_read_nested_values() {
    let root = sample_compound();
    assert_eq!(root.get("byte").and_then(NbtTag::as_i8), Some(-12));
    assert_eq!(root.get("short").and_then(NbtTag::as_i16), Some(-1234));
    assert_eq!(root.get("int").and_then(NbtTag::as_i32), Some(-123_456));
    assert_eq!(
        root.get("long").and_then(NbtTag::as_i64),
        Some(-9_876_543_210)
    );
    assert_eq!(root.get("float").and_then(NbtTag::as_f32), Some(1.5));
    assert_eq!(root.get("double").and_then(NbtTag::as_f64), Some(-2.25));
    assert_eq!(
        root.get("bytes").and_then(NbtTag::as_byte_array),
        Some(&[1, 2, 3, 4][..])
    );
    assert_eq!(root.get("text").and_then(NbtTag::as_str), Some("stone"));
    assert_eq!(
        root.get("list")
            .and_then(NbtTag::as_list)
            .map(<[NbtTag]>::len),
        Some(3)
    );
    assert_eq!(
        root.get("nested")
            .and_then(|t| t.get("label"))
            .and_then(NbtTag::as_str),
        Some("xo")
    );
    assert_eq!(
        root.get("nested")
            .and_then(NbtTag::as_compound)
            .map(BTreeMap::len),
        Some(2)
    );
    assert_eq!(
        root.get("ints").and_then(NbtTag::as_int_array),
        Some(&[-1, 0, 1, 2][..])
    );
    assert_eq!(
        root.get("longs").and_then(NbtTag::as_long_array),
        Some(&[i64::MIN, 0, i64::MAX][..])
    );
    assert_eq!(root.get("text").and_then(NbtTag::as_i32), None);
    assert_eq!(root.get("missing"), None);
}

#[test]
fn rejects_non_compound_root() {
    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    assert_eq!(
        encode(&mut writer, NbtEncoding::LittleEndian, "", &NbtTag::Int(1)),
        Err(NbtError::RootNotCompound(3))
    );

    let mut reader = Reader::new(&[0x03, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00]);
    assert_eq!(
        decode(&mut reader, NbtEncoding::LittleEndian),
        Err(NbtError::RootNotCompound(3))
    );
}

#[test]
fn rejects_unknown_tag_id() {
    let raw = [0x0a, 0x00, 0x00, 99];
    let mut reader = Reader::new(&raw);
    assert_eq!(
        decode(&mut reader, NbtEncoding::LittleEndian),
        Err(NbtError::UnknownTag(99))
    );
}

#[test]
fn rejects_nesting_deeper_than_limit() {
    let mut tag = NbtTag::Compound(BTreeMap::new());
    for _ in 0..=MAX_NBT_DEPTH {
        let mut outer = BTreeMap::new();
        outer.insert("x".to_owned(), tag);
        tag = NbtTag::Compound(outer);
    }

    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    assert_eq!(
        encode(&mut writer, NbtEncoding::LittleEndian, "", &tag),
        Err(NbtError::DepthLimitExceeded { max: MAX_NBT_DEPTH })
    );

    let mut raw = BytesMut::new();
    let mut w = Writer::new(&mut raw);
    w.write_u8(0x0a);
    w.write_str_u16_le("").unwrap();
    for _ in 0..=MAX_NBT_DEPTH {
        w.write_u8(0x0a);
        w.write_str_u16_le("x").unwrap();
    }
    w.write_u8(0x00);

    let mut reader = Reader::new(&raw);
    assert_eq!(
        decode(&mut reader, NbtEncoding::LittleEndian),
        Err(NbtError::DepthLimitExceeded { max: MAX_NBT_DEPTH })
    );
}

#[test]
fn rejects_wide_nbt_bomb_exceeding_total_tag_budget() {
    let mut buf = BytesMut::new();
    let mut w = Writer::new(&mut buf);
    w.write_u8(0x0a);
    w.write_str("").unwrap();
    for outer in 0..17_u16 {
        w.write_u8(0x0a);
        w.write_str(&format!("b{outer}")).unwrap();
        for inner in 0..4_000_u16 {
            w.write_u8(0x01);
            w.write_str(&format!("{inner}")).unwrap();
            w.write_u8(1);
        }
        w.write_u8(0x00);
    }
    w.write_u8(0x00);

    let mut reader = Reader::new(&buf);
    assert_eq!(
        decode(&mut reader, NbtEncoding::NetworkLittleEndian),
        Err(NbtError::TotalTagsLimitExceeded {
            max: MAX_NBT_TOTAL_TAGS,
        })
    );
}

#[test]
fn rejects_payload_exceeding_total_byte_budget() {
    let chunk = vec![0xab; MAX_NBT_LIST_LEN];
    let mut buf = BytesMut::new();
    let mut w = Writer::new(&mut buf);
    w.write_u8(0x0a);
    w.write_str_u16_le("").unwrap();
    for idx in 0..65_u8 {
        w.write_u8(0x07);
        w.write_str_u16_le(&format!("c{idx}")).unwrap();
        w.write_i32_le(MAX_NBT_LIST_LEN as i32);
        w.write_slice(&chunk);
    }
    w.write_u8(0x00);

    let mut reader = Reader::new(&buf);
    assert_eq!(
        decode(&mut reader, NbtEncoding::LittleEndian),
        Err(NbtError::TotalBytesLimitExceeded {
            max: MAX_NBT_TOTAL_BYTES,
        })
    );
}

#[test]
fn rejects_mixed_list_on_encode() {
    let mut root = BTreeMap::new();
    root.insert(
        "bad".to_owned(),
        NbtTag::List(vec![NbtTag::Int(1), NbtTag::String("x".to_owned())]),
    );

    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    assert_eq!(
        encode(
            &mut writer,
            NbtEncoding::LittleEndian,
            "",
            &NbtTag::Compound(root)
        ),
        Err(NbtError::ListTypeMismatch {
            expected: 3,
            got: 8,
        })
    );
}

#[test]
fn rejects_negative_and_oversized_lengths() {
    let mut neg_buf = BytesMut::new();
    let mut w = Writer::new(&mut neg_buf);
    w.write_u8(0x0a);
    w.write_str_u16_le("").unwrap();
    w.write_u8(0x07);
    w.write_str_u16_le("b").unwrap();
    w.write_i32_le(-5);

    let mut reader = Reader::new(&neg_buf);
    assert_eq!(
        decode(&mut reader, NbtEncoding::LittleEndian),
        Err(NbtError::NegativeLength(-5))
    );

    let mut big_buf = BytesMut::new();
    let mut w = Writer::new(&mut big_buf);
    w.write_u8(0x0a);
    w.write_str_u16_le("").unwrap();
    w.write_u8(0x09);
    w.write_str_u16_le("l").unwrap();
    w.write_u8(0x01);
    w.write_i32_le((MAX_NBT_LIST_LEN + 1) as i32);

    let mut reader = Reader::new(&big_buf);
    assert_eq!(
        decode(&mut reader, NbtEncoding::LittleEndian),
        Err(NbtError::CollectionLimitExceeded {
            max: MAX_NBT_LIST_LEN,
            got: MAX_NBT_LIST_LEN + 1,
        })
    );
}
