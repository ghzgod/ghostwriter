//! Capability probing pinned against the recorded GGUF headers in
//! `fixtures/models/` and against hand-built metadata.

use super::*;
use crate::managers::gguf_meta::GgufValue;
use std::collections::HashMap;
use std::path::PathBuf;
use tempfile::TempDir;

fn fixture_path(name: &str) -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "fixtures", "models", name]
        .iter()
        .collect()
}

struct Expect {
    file: &'static str,
    verdict: Compatibility,
    name: Option<&'static str>,
    arch: Option<&'static str>,
    variant: Option<&'static str>,
    languages: Option<&'static [&'static str]>,
    streaming: Option<bool>,
    translate: Option<bool>,
    detect: Option<bool>,
}

const NONE: Expect = Expect {
    file: "",
    verdict: Compatibility::Unsupported,
    name: None,
    arch: None,
    variant: None,
    languages: None,
    streaming: None,
    translate: None,
    detect: None,
};

#[test]
fn recorded_headers_probe_to_the_expected_capabilities() {
    let table = [
        Expect {
            file: "whisper_multi.gguf",
            verdict: Compatibility::Compatible,
            name: Some("Whisper Multi"),
            arch: Some("whisper"),
            variant: Some("large"),
            languages: Some(&["en", "de", "zh-Hans", "zh-Hant", "zh"]),
            streaming: Some(false),
            translate: Some(true),
            detect: Some(true),
        },
        Expect {
            file: "parakeet_stream.gguf",
            verdict: Compatibility::Compatible,
            name: Some("  "),
            arch: Some("parakeet"),
            languages: Some(&["en"]),
            streaming: Some(true),
            ..NONE
        },
        Expect {
            file: "unknown_arch.gguf",
            verdict: Compatibility::MaybeIncompatible,
            name: Some("Tiny Llama"),
            arch: Some("llama"),
            ..NONE
        },
        Expect {
            file: "no_arch.gguf",
            verdict: Compatibility::MaybeIncompatible,
            name: Some("Nameless"),
            ..NONE
        },
        Expect {
            file: "padded_header.gguf",
            verdict: Compatibility::Compatible,
            name: Some("Padded Moonshine"),
            arch: Some("moonshine"),
            ..NONE
        },
        Expect {
            file: "mixed_bools.gguf",
            verdict: Compatibility::Compatible,
            arch: Some("sensevoice"),
            streaming: Some(true),
            translate: Some(false),
            ..NONE
        },
        Expect {
            file: "version_one.gguf",
            ..NONE
        },
        Expect {
            file: "not_gguf.gguf",
            ..NONE
        },
        Expect {
            file: "truncated.gguf",
            ..NONE
        },
    ];
    for want in table {
        let got = GgufHeaderProber.probe_file(&fixture_path(want.file));
        let label = want.file;
        assert_eq!(got.verdict, want.verdict, "{label} verdict");
        assert_eq!(got.display_name.as_deref(), want.name, "{label} name");
        assert_eq!(got.architecture.as_deref(), want.arch, "{label} arch");
        assert_eq!(got.variant.as_deref(), want.variant, "{label} variant");
        let langs: Option<Vec<&str>> = got
            .languages
            .as_ref()
            .map(|l| l.iter().map(String::as_str).collect());
        assert_eq!(langs.as_deref(), want.languages, "{label} languages");
        assert_eq!(got.supports_streaming, want.streaming, "{label} streaming");
        assert_eq!(
            got.supports_translation, want.translate,
            "{label} translate"
        );
        assert_eq!(got.supports_language_detect, want.detect, "{label} detect");
    }
}

#[test]
fn unreadable_or_missing_files_are_unsupported() {
    let dir = TempDir::new().unwrap();
    for path in [dir.path().join("absent.gguf"), dir.path().to_path_buf()] {
        let got = GgufHeaderProber.probe_file(&path);
        assert_eq!(got.verdict, Compatibility::Unsupported);
        assert!(got.architecture.is_none());
    }
    let empty = dir.path().join("empty.gguf");
    std::fs::write(&empty, b"").unwrap();
    assert_eq!(
        GgufHeaderProber.probe_file(&empty).verdict,
        Compatibility::Unsupported
    );
}

#[test]
fn a_header_deeper_than_the_first_read_is_still_found() {
    let probe = GgufHeaderProber.probe_file(&fixture_path("padded_header.gguf"));
    assert_eq!(probe.architecture.as_deref(), Some("moonshine"));
}

#[test]
fn a_header_claiming_more_than_the_prefix_cap_gives_up() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("huge.gguf");
    let mut bytes = b"GGUF".to_vec();
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.extend(1u64.to_le_bytes());
    bytes.extend(8u64.to_le_bytes());
    bytes.extend(b"filler.k");
    bytes.extend(8u32.to_le_bytes());
    bytes.extend((60u64 * 1024 * 1024).to_le_bytes());
    bytes.extend(vec![b'x'; 70 * 1024]);
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(
        GgufHeaderProber.probe_file(&path).verdict,
        Compatibility::Unsupported
    );
}

#[test]
fn every_known_architecture_is_compatible_and_others_are_not() {
    for arch in KNOWN_ARCHES {
        let mut kv = HashMap::new();
        kv.insert(
            "general.architecture".to_string(),
            GgufValue::String(arch.to_string()),
        );
        assert_eq!(
            CapabilityProbe::from_metadata(&GgufMetadata { kv }).verdict,
            Compatibility::Compatible,
            "{arch}"
        );
    }
    assert_eq!(KNOWN_ARCHES.len(), 22);
    assert!(!KNOWN_ARCHES.contains(&"llama"));
}

#[test]
fn probe_keys_list_is_stable() {
    assert_eq!(
        PROBE_KEYS,
        [
            "general.architecture",
            "general.name",
            "stt.variant",
            "general.languages",
            "stt.capability.streaming",
            "stt.capability.translate",
            "stt.capability.lang_detect",
        ]
    );
}

#[test]
fn a_language_list_with_a_non_string_is_unknown_not_partial() {
    let mut kv = HashMap::new();
    kv.insert(
        "general.languages".to_string(),
        GgufValue::Array(vec![GgufValue::String("en".into()), GgufValue::U8(1)]),
    );
    assert_eq!(
        CapabilityProbe::from_metadata(&GgufMetadata { kv }).languages,
        None
    );
}

#[test]
fn defaults_and_serde_shape_are_stable() {
    let blank = CapabilityProbe::default();
    assert_eq!(blank.verdict, Compatibility::Unknown);
    assert_eq!(
        CapabilityProbe::unsupported().verdict,
        Compatibility::Unsupported
    );
    let shape = serde_json::to_value(CapabilityProbe {
        verdict: Compatibility::MaybeIncompatible,
        languages: Some(vec!["en".into()]),
        supports_streaming: Some(true),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        shape,
        serde_json::json!({
            "verdict": "maybe_incompatible",
            "display_name": null,
            "architecture": null,
            "variant": null,
            "languages": ["en"],
            "supports_streaming": true,
            "supports_translation": null,
            "supports_language_detect": null,
        })
    );
    for (v, s) in [
        (Compatibility::Compatible, "compatible"),
        (Compatibility::Unsupported, "unsupported"),
        (Compatibility::Unknown, "unknown"),
    ] {
        assert_eq!(serde_json::to_value(v).unwrap(), serde_json::json!(s));
    }
}
