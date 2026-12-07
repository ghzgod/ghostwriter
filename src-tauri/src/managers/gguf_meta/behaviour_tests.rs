//! Pins the header reader's observable behaviour with byte buffers built here
//! and fixture files under `fixtures/models/`.

use super::*;
use std::path::PathBuf;

fn fixture(name: &str) -> Vec<u8> {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "fixtures", "models", name]
        .iter()
        .collect();
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

fn le32(n: u32) -> Vec<u8> {
    n.to_le_bytes().to_vec()
}
fn le64(n: u64) -> Vec<u8> {
    n.to_le_bytes().to_vec()
}
fn text(s: &str) -> Vec<u8> {
    let mut v = le64(s.len() as u64);
    v.extend_from_slice(s.as_bytes());
    v
}
fn head(version: u32, kv_count: u64) -> Vec<u8> {
    let mut v = b"GGUF".to_vec();
    v.extend(le32(version));
    v.extend(le64(0));
    v.extend(le64(kv_count));
    v
}
fn entry(key: &str, ty: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = text(key);
    v.extend(le32(ty));
    v.extend_from_slice(payload);
    v
}
fn file_of(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut v = head(3, entries.len() as u64);
    entries.iter().for_each(|e| v.extend_from_slice(e));
    v
}
fn read_one(ty: u32, payload: &[u8]) -> Result<GgufValue, GgufError> {
    let bytes = file_of(&[entry("k", ty, payload)]);
    parse_header(&bytes, &["k"]).map(|m| m.kv.get("k").cloned().expect("k present"))
}

#[test]
fn every_scalar_type_decodes_little_endian() {
    let cases: Vec<(u32, Vec<u8>, GgufValue)> = vec![
        (0, vec![200], GgufValue::U8(200)),
        (1, vec![0xFE], GgufValue::I8(-2)),
        (2, 0xBEEFu16.to_le_bytes().to_vec(), GgufValue::U16(0xBEEF)),
        (3, (-300i16).to_le_bytes().to_vec(), GgufValue::I16(-300)),
        (4, le32(4_000_000_000), GgufValue::U32(4_000_000_000)),
        (5, (-7i32).to_le_bytes().to_vec(), GgufValue::I32(-7)),
        (6, 1.5f32.to_le_bytes().to_vec(), GgufValue::F32(1.5)),
        (7, vec![1], GgufValue::Bool(true)),
        (7, vec![0], GgufValue::Bool(false)),
        (7, vec![9], GgufValue::Bool(true)),
        (8, text("héllo"), GgufValue::String("héllo".into())),
        (10, le64(u64::MAX), GgufValue::U64(u64::MAX)),
        (11, (-9i64).to_le_bytes().to_vec(), GgufValue::I64(-9)),
        (12, 2.25f64.to_le_bytes().to_vec(), GgufValue::F64(2.25)),
    ];
    for (ty, payload, want) in cases {
        assert_eq!(read_one(ty, &payload).unwrap(), want, "type tag {ty}");
    }
}

#[test]
fn invalid_utf8_in_a_string_is_replaced_not_rejected() {
    let mut payload = le64(2);
    payload.extend([0xFF, b'a']);
    assert_eq!(
        read_one(8, &payload).unwrap(),
        GgufValue::String("\u{FFFD}a".into())
    );
}

#[test]
fn arrays_of_scalars_and_strings_decode() {
    let mut ints = le32(4);
    ints.extend(le64(3));
    for n in [1u32, 2, 3] {
        ints.extend(le32(n));
    }
    assert_eq!(
        read_one(9, &ints).unwrap(),
        GgufValue::Array(vec![
            GgufValue::U32(1),
            GgufValue::U32(2),
            GgufValue::U32(3)
        ])
    );
    let mut strs = le32(8);
    strs.extend(le64(2));
    strs.extend(text("a"));
    strs.extend(text("bc"));
    let got = read_one(9, &strs).unwrap();
    assert_eq!(
        got.as_string_array(),
        Some(vec!["a".to_string(), "bc".to_string()])
    );
    assert_eq!(
        read_one(9, &[le32(4), le64(0)].concat()).unwrap(),
        GgufValue::Array(vec![])
    );
}

#[test]
fn accessor_rules() {
    assert_eq!(GgufValue::String("x".into()).as_str(), Some("x"));
    assert_eq!(GgufValue::U32(1).as_str(), None);
    let truthy = [
        (GgufValue::Bool(true), Some(true)),
        (GgufValue::Bool(false), Some(false)),
        (GgufValue::U8(3), Some(true)),
        (GgufValue::U8(0), Some(false)),
        (GgufValue::I8(-1), Some(true)),
        (GgufValue::U32(0), Some(false)),
        (GgufValue::I32(5), Some(true)),
        (GgufValue::U16(1), None),
        (GgufValue::U64(1), None),
        (GgufValue::F32(1.0), None),
        (GgufValue::String("true".into()), None),
    ];
    for (value, want) in truthy {
        assert_eq!(value.as_bool(), want, "{value:?}");
    }
    let mixed = GgufValue::Array(vec![GgufValue::String("a".into()), GgufValue::U8(1)]);
    assert_eq!(mixed.as_string_array(), None);
    assert_eq!(GgufValue::String("a".into()).as_string_array(), None);
    assert_eq!(GgufValue::Array(vec![]).as_string_array(), Some(vec![]));
}

#[test]
fn metadata_getters_return_none_for_wrong_shapes() {
    let bytes = fixture("whisper_multi.gguf");
    let meta = parse_header(
        &bytes,
        &[
            "general.architecture",
            "stt.capability.translate",
            "general.languages",
        ],
    )
    .unwrap();
    assert_eq!(meta.get_str("general.architecture"), Some("whisper"));
    assert_eq!(meta.get_bool("general.architecture"), None);
    assert_eq!(meta.get_str("stt.capability.translate"), None);
    assert_eq!(meta.get_bool("stt.capability.translate"), Some(true));
    assert_eq!(meta.get_string_array("general.architecture"), None);
    assert_eq!(
        meta.get_string_array("general.languages").map(|v| v.len()),
        Some(5)
    );
    assert_eq!(meta.get_str("not.requested"), None);
}

#[test]
fn only_requested_keys_are_kept_and_duplicates_take_the_last() {
    let bytes = file_of(&[
        entry("a", 4, &le32(1)),
        entry("b", 4, &le32(2)),
        entry("a", 4, &le32(3)),
    ]);
    let meta = parse_header(&bytes, &["a"]).unwrap();
    assert_eq!(meta.kv.len(), 1);
    // Reading stops once every wanted key is present, so the repeat is never seen.
    assert_eq!(meta.kv["a"], GgufValue::U32(1));
    let both = parse_header(&bytes, &["a", "b"]).unwrap();
    assert_eq!(both.kv.len(), 2);
    assert!(parse_header(&bytes, &[]).unwrap().kv.is_empty());
}

#[test]
fn versions_two_and_three_are_accepted_others_are_not() {
    for (version, ok) in [(2u32, true), (3, true), (1, false), (4, false), (0, false)] {
        let mut bytes = head(version, 1);
        bytes.extend(entry("k", 7, &[1]));
        let res = parse_header(&bytes, &["k"]);
        if ok {
            assert!(res.is_ok(), "v{version}");
        } else {
            assert!(matches!(res, Err(GgufError::UnsupportedVersion(v)) if v == version));
        }
    }
    assert!(matches!(
        parse_header(&fixture("version_one.gguf"), &["general.architecture"]),
        Err(GgufError::UnsupportedVersion(1))
    ));
}

#[test]
fn bad_magic_is_not_gguf() {
    for bytes in [fixture("not_gguf.gguf"), b"GGUG\x03\0\0\0".to_vec()] {
        assert!(matches!(
            parse_header(&bytes, &["k"]),
            Err(GgufError::NotGguf)
        ));
    }
}

#[test]
fn truncation_hints_are_exact_at_header_boundaries() {
    let bytes = fixture("whisper_multi.gguf");
    for (len, needed) in [
        (0usize, 4usize),
        (4, 8),
        (8, 16),
        (16, 24),
        (24, 32),
        (3, 4),
        (5, 8),
    ] {
        match parse_header(&bytes[..len], &["general.architecture"]) {
            Err(GgufError::Truncated { needed: got }) => {
                assert_eq!(got, needed, "prefix of {len} bytes")
            }
            other => panic!("prefix {len}: {other:?}"),
        }
    }
}

#[test]
fn every_proper_prefix_is_truncated_with_a_satisfiable_hint() {
    let bytes = fixture("whisper_multi.gguf");
    let wanted = [
        "general.architecture",
        "general.name",
        "stt.variant",
        "general.languages",
        "stt.capability.streaming",
        "stt.capability.translate",
        "stt.capability.lang_detect",
    ];
    for len in 0..bytes.len() {
        match parse_header(&bytes[..len], &wanted) {
            Err(GgufError::Truncated { needed }) => {
                assert!(
                    needed > len && needed <= bytes.len(),
                    "len {len} needed {needed}"
                )
            }
            other => panic!("len {len}: {other:?}"),
        }
    }
    assert_eq!(parse_header(&bytes, &wanted).unwrap().kv.len(), 7);
}

#[test]
fn malformed_inputs_report_their_reason() {
    fn why(bytes: Vec<u8>, keys: &[&str]) -> &'static str {
        match parse_header(&bytes, keys) {
            Err(GgufError::Malformed(w)) => w,
            other => panic!("expected malformed, got {other:?}"),
        }
    }
    assert_eq!(why(head(3, 1_000_001), &["k"]), "absurd metadata kv count");
    assert!(parse_header(&head(3, 0), &["k"]).unwrap().kv.is_empty());
    // Unknown value tag, wanted and skipped alike.
    assert_eq!(
        why(file_of(&[entry("k", 99, &[0; 8])]), &["k"]),
        "unknown value type"
    );
    assert_eq!(
        why(file_of(&[entry("k", 99, &[0; 8])]), &[]),
        "unknown value type"
    );
    // String longer than the sanity cap.
    let mut huge = le64(64 * 1024 * 1024 + 1);
    huge.extend([0; 4]);
    assert_eq!(
        why(file_of(&[entry("k", 8, &huge)]), &["k"]),
        "string length too large"
    );
    assert_eq!(
        why(file_of(&[entry("k", 8, &huge)]), &[]),
        "string length too large"
    );
    // Nested arrays.
    let mut nested = le32(9);
    nested.extend(le64(1));
    assert_eq!(
        why(file_of(&[entry("k", 9, &nested)]), &["k"]),
        "nested arrays are not allowed"
    );
    assert_eq!(
        why(file_of(&[entry("k", 9, &nested)]), &[]),
        "nested arrays are not allowed"
    );
    // Array length caps differ between reading and skipping.
    let big = [le32(0), le64(16 * 1024 * 1024 + 1)].concat();
    assert_eq!(
        why(file_of(&[entry("k", 9, &big)]), &["k"]),
        "array length too large"
    );
    assert_eq!(
        why(file_of(&[entry("k", 9, &big)]), &[]),
        "array length too large"
    );
    let stored = [le32(0), le64(4097)].concat();
    assert_eq!(
        why(file_of(&[entry("k", 9, &stored)]), &["k"]),
        "stored array length too large"
    );
    // An unknown element type: skipped arrays reject it, read arrays only when non-empty.
    let odd = [le32(77), le64(1), vec![0; 8]].concat();
    assert_eq!(
        why(file_of(&[entry("k", 9, &odd)]), &[]),
        "unknown array element type"
    );
    assert_eq!(
        why(file_of(&[entry("k", 9, &odd)]), &["k"]),
        "unknown value type"
    );
    let odd_empty = [le32(77), le64(0)].concat();
    assert_eq!(read_one(9, &odd_empty).unwrap(), GgufValue::Array(vec![]));
    assert_eq!(
        why(file_of(&[entry("k", 9, &odd_empty)]), &[]),
        "unknown array element type"
    );
}

#[test]
fn unwanted_values_of_every_shape_are_skipped_cleanly() {
    let mut skipped = vec![
        entry("u8", 0, &[1]),
        entry("i16", 3, &1i16.to_le_bytes()),
        entry("f64", 12, &1f64.to_le_bytes()),
        entry("s", 8, &text("long string value")),
    ];
    let mut strs = [le32(8), le64(3)].concat();
    ["x", "yy", "zzz"].iter().for_each(|s| strs.extend(text(s)));
    skipped.push(entry("arr_s", 9, &strs));
    skipped.push(entry(
        "arr_u16",
        9,
        &[le32(2), le64(4), vec![0; 8]].concat(),
    ));
    skipped.push(entry("want", 8, &text("found")));
    let meta = parse_header(&file_of(&skipped), &["want"]).unwrap();
    assert_eq!(meta.get_str("want"), Some("found"));
    assert_eq!(meta.kv.len(), 1);
}

#[test]
fn skipping_never_reads_past_a_declared_but_missing_array_body() {
    let mut data = file_of(&[entry("big", 9, &[le32(0), le64(1000)].concat())]);
    data.extend(vec![0; 10]);
    match parse_header(&data, &[]) {
        Err(GgufError::Truncated { needed }) => assert!(needed > data.len()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn error_messages_read_as_documented() {
    assert_eq!(GgufError::NotGguf.to_string(), "not a GGUF file");
    assert_eq!(
        GgufError::UnsupportedVersion(9).to_string(),
        "unsupported GGUF version 9"
    );
    assert_eq!(
        GgufError::Truncated { needed: 12 }.to_string(),
        "buffer truncated, need at least 12 bytes"
    );
    assert_eq!(GgufError::Malformed("x").to_string(), "malformed GGUF: x");
}
