//! Behaviour pins for the model registry: catalog lookups, on-disk layouts,
//! discovery, deletion, language resolution, progress reporting and the
//! serialized shapes the frontend and settings rely on. Everything here goes
//! through the `seam` functions, so a refactor of the internals only has to
//! re-point those.

use super::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

mod seam {
    use super::super::hf_cache;
    use super::super::progress::{HubFeed, ProgressTarget};
    use super::super::registry;
    use super::super::retired;
    use super::super::scan;
    use super::super::*;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    pub fn seed(map: &mut HashMap<String, ModelInfo>) {
        scan::seed_catalog(map)
    }
    pub fn custom_scan(dir: &Path, map: &mut HashMap<String, ModelInfo>) -> anyhow::Result<()> {
        scan::scan_models_dir(dir, map)
    }
    pub fn cache_scan(root: &Path, map: &mut HashMap<String, ModelInfo>) {
        scan::scan_caches(&[root.to_path_buf()], map)
    }
    pub fn caches_scan(roots: &[PathBuf], map: &mut HashMap<String, ModelInfo>) {
        scan::scan_caches(roots, map)
    }
    pub fn cached_files(roots: &[PathBuf], repo: &str, rev: &str, file: &str) -> Vec<PathBuf> {
        hf_cache::pointers(roots, repo, rev, file)
    }
    pub fn cached_file(roots: &[PathBuf], repo: &str, rev: &str, file: &str) -> Option<PathBuf> {
        hf_cache::find(roots, repo, rev, file)
    }
    pub fn purge(roots: &[PathBuf], repo: &str, rev: &str, file: &str) -> std::io::Result<bool> {
        hf_cache::purge(roots, &hf_cache::pointers(roots, repo, rev, file))
    }
    pub fn repo_dir_of(file: &Path) -> Option<PathBuf> {
        hf_cache::repo_dir_of(file)
    }
    pub fn vanishes(info: &ModelInfo) -> bool {
        registry::vanishes_with_file(info)
    }
    pub fn selectable(map: &HashMap<String, ModelInfo>, id: &str) -> bool {
        map.get(id).is_some_and(|m| m.is_downloaded)
    }
    pub fn clean_languages(list: Vec<String>) -> Vec<String> {
        types::dedupe_languages(list)
    }
    pub type Retired = (
        &'static str,
        &'static str,
        Vec<&'static str>,
        u64,
        &'static str,
    );
    pub fn retired_table() -> Vec<Retired> {
        retired::rows()
    }
    pub fn bar(
        model: &str,
        offset: u64,
        total: Option<u64>,
        done: u64,
        size: u64,
        rate: Option<f64>,
    ) -> DownloadProgress {
        ProgressTarget {
            model_id: model.to_string(),
            offset,
            total,
        }
        .progress(done, size, rate)
    }
    pub fn own_bar(model: &str, done: u64, size: u64) -> DownloadProgress {
        ProgressTarget::own(model).progress(done, size, None)
    }
    pub type Snap = (u64, u64, Option<f64>);
    pub struct Hf(HubFeed);
    impl Hf {
        pub fn new(now: std::time::Instant) -> Self {
            Hf(HubFeed::at(now))
        }
        pub fn init(&mut self, size: u64, now: std::time::Instant) {
            self.0.begin(size, now)
        }
        pub fn update(&mut self, size: u64, now: std::time::Instant) -> Option<Snap> {
            self.0.advance(size, now)
        }
        pub fn tick(&mut self, now: std::time::Instant) -> Option<Snap> {
            self.0.lull(now)
        }
    }
}

fn touch(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn cached(root: &Path, repo: &str, commit: &str, file: &str, with_ref: bool) -> PathBuf {
    let repo_dir = root.join(format!("models--{}", repo.replace('/', "--")));
    let path = repo_dir.join("snapshots").join(commit).join(file);
    touch(&path, b"model");
    if with_ref {
        touch(&repo_dir.join("refs").join(commit), commit.as_bytes());
    }
    path
}

fn synthetic_gguf(
    arch: &str,
    name: Option<&str>,
    langs: &[&str],
    streaming: Option<bool>,
) -> Vec<u8> {
    fn s(out: &mut Vec<u8>, t: &str) {
        out.extend((t.len() as u64).to_le_bytes());
        out.extend(t.as_bytes());
    }
    let mut body = Vec::new();
    let mut count = 0u64;
    s(&mut body, "general.architecture");
    body.extend(8u32.to_le_bytes());
    s(&mut body, arch);
    count += 1;
    if let Some(n) = name {
        s(&mut body, "general.name");
        body.extend(8u32.to_le_bytes());
        s(&mut body, n);
        count += 1;
    }
    if !langs.is_empty() {
        s(&mut body, "general.languages");
        body.extend(9u32.to_le_bytes());
        body.extend(8u32.to_le_bytes());
        body.extend((langs.len() as u64).to_le_bytes());
        langs.iter().for_each(|l| s(&mut body, l));
        count += 1;
    }
    if let Some(flag) = streaming {
        s(&mut body, "stt.capability.streaming");
        body.extend(7u32.to_le_bytes());
        body.push(flag as u8);
        count += 1;
    }
    let mut out = b"GGUF".to_vec();
    out.extend(3u32.to_le_bytes());
    out.extend(0u64.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(body);
    out
}

fn legacy_entry(id: &str, file: &str) -> ModelInfo {
    ModelInfo {
        supports_language_detection: true,
        supports_streaming: false,
        is_custom: false,
        supports_language_selection: false,
        supported_languages: vec!["en".into()],
        is_recommended: false,
        supports_translation: true,
        speed_score: 0.5,
        accuracy_score: 0.5,
        partial_size: 0,
        is_downloading: false,
        is_downloaded: false,
        size_mb: 10,
        source: ModelSource::Url {
            url: "https://example.org/x".into(),
            sha256: None,
        },
        filename: file.into(),
        description: "d".into(),
        name: "Legacy".into(),
        id: id.into(),
    }
}

fn catalog_by_prefix(prefix: &str) -> &'static ModelDescriptor {
    crate::catalog::CATALOG
        .iter()
        .find(|d| d.id.starts_with(prefix))
        .unwrap_or_else(|| panic!("catalog lacks {prefix}"))
}

fn hf_of(desc: &ModelDescriptor) -> (String, String) {
    match &desc.source {
        ModelSource::HuggingFace { repo_id, revision } => (repo_id.clone(), revision.clone()),
        other => panic!("not HF sourced: {other:?}"),
    }
}

// ---- catalog lookups ----------------------------------------------------

#[test]
fn seeding_registers_one_not_downloaded_entry_per_catalog_model() {
    let mut map = HashMap::new();
    seam::seed(&mut map);
    assert_eq!(map.len(), crate::catalog::CATALOG.len());
    for desc in crate::catalog::CATALOG.iter() {
        let info = map
            .get(&desc.id)
            .unwrap_or_else(|| panic!("{} missing", desc.id));
        let default = desc.default_file().unwrap();
        assert_eq!(info.filename, default.filename);
        assert_eq!(info.size_mb, default.size_bytes / (1024 * 1024));
        assert!(!info.is_downloaded && !info.is_downloading && info.partial_size == 0);
        assert!(!info.is_custom);
        assert!(matches!(info.source, ModelSource::HuggingFace { .. }));
        assert_eq!(info.is_recommended, desc.recommended);
    }
}

#[test]
fn seeding_keeps_existing_entries_untouched() {
    let desc = &crate::catalog::CATALOG[0];
    let mut map = HashMap::new();
    let mut mine = legacy_entry(&desc.id, "mine.bin");
    mine.name = "Kept".into();
    map.insert(desc.id.clone(), mine);
    seam::seed(&mut map);
    assert_eq!(map[&desc.id].name, "Kept");
    assert_eq!(map[&desc.id].filename, "mine.bin");
}

#[test]
fn catalog_file_lookup_honours_the_repo_filter() {
    let desc = catalog_by_prefix("ghostwriter-app/whisper-large-v3-gguf/");
    let (repo, _) = hf_of(desc);
    let file = &desc.files[0].filename;
    assert!(crate::catalog::file_in_catalog(file, None).is_some());
    assert!(crate::catalog::file_in_catalog(file, Some(&repo)).is_some());
    assert!(crate::catalog::file_in_catalog(file, Some("someone/else")).is_none());
    assert!(crate::catalog::file_in_catalog("nothing-like-it.gguf", None).is_none());
}

#[test]
fn default_quant_choice_prefers_the_named_quant_then_the_first() {
    let files: Vec<QuantFile> = ["Q4", "Q8", "F16"]
        .iter()
        .map(|q| QuantFile {
            filename: format!("m-{q}.gguf"),
            quant: q.to_string(),
            size_bytes: 1,
        })
        .collect();
    assert_eq!(default_quant_file(&files, Some("Q8")).unwrap().quant, "Q8");
    assert_eq!(
        default_quant_file(&files, Some("nope")).unwrap().quant,
        "Q4"
    );
    assert_eq!(default_quant_file(&files, None).unwrap().quant, "Q4");
    assert!(default_quant_file(&[], Some("Q8")).is_none());
}

#[test]
fn descriptor_rendering_covers_default_alternate_and_fileless_cases() {
    let mut desc = ModelDescriptor {
        id: "org/repo/m-Q8.gguf".into(),
        source: ModelSource::HuggingFace {
            repo_id: "org/repo".into(),
            revision: "main".into(),
        },
        name: "Model".into(),
        description: "desc".into(),
        caps: CapabilityProbe {
            languages: Some(vec![
                "en".into(),
                "zh-Hans".into(),
                "zh".into(),
                "fr".into(),
            ]),
            supports_translation: Some(true),
            supports_streaming: Some(true),
            supports_language_detect: Some(false),
            ..Default::default()
        },
        files: vec![
            QuantFile {
                filename: "m-Q4.gguf".into(),
                quant: "Q4".into(),
                size_bytes: 5 * 1024 * 1024 + 7,
            },
            QuantFile {
                filename: "m-Q8.gguf".into(),
                quant: "Q8".into(),
                size_bytes: 9 * 1024 * 1024,
            },
        ],
        default_quant: Some("Q8".into()),
        speed_score: 0.25,
        accuracy_score: 0.75,
        recommended_rank: Some(2),
        recommended: true,
    };
    let status = DiskStatus {
        is_downloaded: true,
        is_downloading: false,
        partial_size: 42,
    };
    let def = desc.to_model_info(&status);
    assert_eq!(
        (def.id.as_str(), def.name.as_str(), def.filename.as_str()),
        ("org/repo/m-Q8.gguf", "Model", "m-Q8.gguf")
    );
    assert_eq!(def.size_mb, 9);
    assert!(def.is_downloaded && !def.is_downloading && def.partial_size == 42);
    assert_eq!(def.supported_languages, vec!["en", "zh", "fr"]);
    assert!(def.supports_language_selection);
    assert!(def.supports_translation && def.supports_streaming && !def.supports_language_detection);
    assert!(def.is_recommended && !def.is_custom);
    assert_eq!((def.speed_score, def.accuracy_score), (0.25, 0.75));
    let alt = desc.to_model_info_for_file(&desc.files[0], &DiskStatus::default());
    assert_eq!(
        (alt.id.as_str(), alt.name.as_str(), alt.size_mb),
        ("org/repo/m-Q4.gguf", "Model (Q4)", 5)
    );
    assert!(!alt.is_recommended && !alt.is_downloaded);
    // A single language never offers a picker; a Url-sourced descriptor keeps its own id.
    desc.caps.languages = Some(vec!["en".into()]);
    desc.source = ModelSource::Url {
        url: "https://example.org".into(),
        sha256: Some("ab".into()),
    };
    let url_info = desc.to_model_info_for_file(&desc.files[0], &status);
    assert_eq!(url_info.id, "org/repo/m-Q8.gguf");
    assert!(!url_info.supports_language_selection);
    // No files at all: empty filename, zero size.
    desc.files.clear();
    let bare = desc.to_model_info(&status);
    assert_eq!((bare.filename.as_str(), bare.size_mb), ("", 0));
    assert!(bare.is_recommended);
}

#[test]
fn the_retired_table_is_pinned() {
    let table = seam::retired_table();
    let ids: Vec<&str> = table.iter().map(|r| r.0).collect();
    assert_eq!(
        ids,
        [
            "parakeet-tdt-0.6b-v2",
            "parakeet-tdt-0.6b-v3",
            "moonshine-base",
            "moonshine-tiny-streaming-en",
            "moonshine-small-streaming-en",
            "moonshine-medium-streaming-en",
            "sense-voice-int8",
            "gigaam-v3-e2e-ctc",
            "canary-180m-flash",
            "canary-1b-v2",
            "cohere-int8",
        ]
    );
    let giga = table.iter().find(|r| r.0 == "gigaam-v3-e2e-ctc").unwrap();
    assert_eq!(giga.1, "GigaAM v3");
    assert_eq!(giga.2, ["giga-am-v3-int8", "giga-am-v3.int8.onnx"]);
    assert_eq!(
        (giga.3, giga.4),
        (151, "ghostwriter-app/gigaam-v3-e2e-ctc-gguf")
    );
    let cohere = table.iter().find(|r| r.0 == "cohere-int8").unwrap();
    assert_eq!((cohere.1, cohere.3), ("Cohere", 1708));
    let mut seeded = HashMap::new();
    seam::seed(&mut seeded);
    for row in &table {
        assert!(
            seeded.values().any(|m| matches!(&m.source, ModelSource::HuggingFace { repo_id, .. } if repo_id == row.4)),
            "{} has no offered replacement",
            row.0
        );
    }
}

// ---- language resolution --------------------------------------------------

#[test]
fn language_code_canonicalization_table() {
    let rows = [
        ("en", "en"),
        ("en-US", "en"),
        ("zh-Hant", "zh"),
        ("pt_BR", "pt"),
        ("no", "nb"),
        ("nb", "nb"),
        ("tl", "fil"),
        ("fil", "fil"),
        ("iw", "he"),
        ("he", "he"),
        ("jw", "jv"),
        ("jv", "jv"),
        ("", ""),
    ];
    for (input, want) in rows {
        assert_eq!(canonical_language_code(input), want, "{input:?}");
    }
}

fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn supported_code_prefers_exact_base_over_alias() {
    let both = list(&["no", "nb"]);
    assert_eq!(supported_code("nb", &both).map(String::as_str), Some("nb"));
    assert_eq!(supported_code("no", &both).map(String::as_str), Some("no"));
    assert_eq!(
        supported_code("no", &list(&["nb"])).map(String::as_str),
        Some("nb")
    );
    assert_eq!(
        supported_code("en-GB", &list(&["de", "en-US"])).map(String::as_str),
        Some("en-US")
    );
    assert_eq!(supported_code("fr", &list(&["de"])), None);
    assert_eq!(supported_code("fr", &[]), None);
}

#[test]
fn effective_language_decision_table() {
    struct Row {
        intent: &'static str,
        spoken: &'static [&'static str],
        model: &'static [&'static str],
        detects: bool,
        want: &'static str,
    }
    let rows = [
        Row {
            intent: "xx",
            spoken: &[],
            model: &[],
            detects: false,
            want: "xx",
        },
        Row {
            intent: "auto",
            spoken: &[],
            model: &[],
            detects: true,
            want: "auto",
        },
        Row {
            intent: "auto",
            spoken: &[],
            model: &["zh-Hant"],
            detects: false,
            want: "zh",
        },
        Row {
            intent: "auto",
            spoken: &["es"],
            model: &["en", "es-ES", "de"],
            detects: false,
            want: "es-ES",
        },
        Row {
            intent: "auto",
            spoken: &["es", "de"],
            model: &["fr", "en-GB"],
            detects: false,
            want: "en-GB",
        },
        Row {
            intent: "auto",
            spoken: &["ja"],
            model: &["fr", "de"],
            detects: false,
            want: "fr",
        },
        Row {
            intent: "auto",
            spoken: &["es"],
            model: &["en", "es"],
            detects: true,
            want: "auto",
        },
        Row {
            intent: "de",
            spoken: &["es"],
            model: &["en", "es", "de"],
            detects: false,
            want: "de",
        },
        Row {
            intent: "fr",
            spoken: &[],
            model: &["en-US", "ja-JP"],
            detects: true,
            want: "auto",
        },
        Row {
            intent: "ja",
            spoken: &[],
            model: &["en-US", "ja-JP", "zh-CN"],
            detects: true,
            want: "ja-JP",
        },
        Row {
            intent: "no",
            spoken: &[],
            model: &["nb"],
            detects: true,
            want: "nb",
        },
        Row {
            intent: "he",
            spoken: &[],
            model: &["iw"],
            detects: false,
            want: "iw",
        },
        Row {
            intent: "zh-Hans",
            spoken: &[],
            model: &["zh-CN"],
            detects: true,
            want: "zh-CN",
        },
        Row {
            intent: "auto",
            spoken: &[],
            model: &["zh-Hans", "ko"],
            detects: false,
            want: "zh",
        },
    ];
    for r in rows {
        let got = effective_language(r.intent, &list(r.spoken), &list(r.model), r.detects);
        assert_eq!(
            got, r.want,
            "{} {:?} {:?} {}",
            r.intent, r.spoken, r.model, r.detects
        );
    }
}

#[test]
fn supported_language_lists_are_deduped_after_chinese_collapse() {
    let got = seam::clean_languages(list(&["en", "zh", "zh-Hans", "zh-Hant", "yue", "en"]));
    assert_eq!(got, ["en", "zh", "yue"]);
    assert!(seam::clean_languages(Vec::new()).is_empty());
}

// ---- HF cache layout, lookup and deletion --------------------------------

#[test]
fn cache_lookup_orders_pin_then_main_then_the_rest_and_active_cache_first() {
    let active = TempDir::new().unwrap();
    let legacy = TempDir::new().unwrap();
    let repo = "someone/model";
    let pin = "a".repeat(40);
    let stray = cached(active.path(), repo, "zzz-old", "m.gguf", false);
    let main = cached(active.path(), repo, "main", "m.gguf", true);
    let pinned = cached(active.path(), repo, &pin, "m.gguf", false);
    let legacy_main = cached(legacy.path(), repo, "main", "m.gguf", true);
    let roots = [active.path().to_path_buf(), legacy.path().to_path_buf()];
    assert_eq!(
        seam::cached_files(&roots, repo, &pin, "m.gguf"),
        vec![
            pinned.clone(),
            main.clone(),
            legacy_main.clone(),
            stray.clone()
        ]
    );
    assert_eq!(
        seam::cached_file(&roots, repo, &pin, "m.gguf"),
        Some(pinned.clone())
    );
    assert_eq!(
        seam::cached_file(&roots[1..], repo, "main", "m.gguf"),
        Some(legacy_main)
    );
    assert_eq!(seam::cached_file(&roots, repo, &pin, "absent.gguf"), None);
    assert_eq!(
        seam::cached_file(&roots, "other/repo", &pin, "m.gguf"),
        None
    );
}

#[test]
fn cache_lookup_resolves_a_named_ref_through_the_refs_directory() {
    let cache = TempDir::new().unwrap();
    let repo = "someone/model";
    let real = cached(cache.path(), repo, "c0ffee", "m.gguf", false);
    touch(
        &cache
            .path()
            .join("models--someone--model")
            .join("refs")
            .join("v1"),
        b"c0ffee\n",
    );
    let roots = [cache.path().to_path_buf()];
    assert_eq!(seam::cached_file(&roots, repo, "v1", "m.gguf"), Some(real));
}

#[test]
fn repo_dir_is_the_models_dash_dash_ancestor() {
    let p = Path::new("/c/models--org--name/snapshots/abc/sub/f.gguf");
    assert_eq!(
        seam::repo_dir_of(p),
        Some(PathBuf::from("/c/models--org--name"))
    );
    assert_eq!(seam::repo_dir_of(Path::new("/c/plain/f.gguf")), None);
}

#[test]
fn deleting_a_cached_file_leaves_siblings_and_reports_absence() {
    let cache = TempDir::new().unwrap();
    let repo = "someone/model";
    let target = cached(cache.path(), repo, "main", "a.gguf", true);
    let sibling = cached(cache.path(), repo, "main", "b.gguf", true);
    let roots = [cache.path().to_path_buf()];
    assert!(seam::purge(&roots, repo, "main", "a.gguf").unwrap());
    assert!(!target.exists() && sibling.exists());
    assert!(!seam::purge(&roots, repo, "main", "a.gguf").unwrap());
    assert!(!seam::purge(&roots, "nobody/nothing", "main", "a.gguf").unwrap());
}

#[test]
fn the_old_quant_is_found_and_outlives_deleting_every_default_copy() {
    let desc = catalog_by_prefix("ghostwriter-app/whisper-large-v3-gguf/");
    let (repo, revision) = hf_of(desc);
    let q5 = desc.files.iter().find(|f| f.quant == "Q5_K_M").unwrap();
    let q8 = desc.default_file().unwrap();
    let active = TempDir::new().unwrap();
    let legacy = TempDir::new().unwrap();
    let old = cached(active.path(), &repo, "unknown", &q5.filename, false);
    for root in [active.path(), legacy.path()] {
        for rev in [revision.as_str(), "main", "unknown"] {
            cached(root, &repo, rev, &q8.filename, false);
        }
    }
    let readme = old.parent().unwrap().join("README.md");
    touch(&readme, b"unrelated");
    let mut map = HashMap::new();
    seam::seed(&mut map);
    seam::cache_scan(active.path(), &mut map);
    let found = &map[&format!("{repo}/{}", q5.filename)];
    assert!(found.is_downloaded);
    assert_eq!(found.name, format!("{} (Q5_K_M)", desc.name));
    assert!(map.contains_key(&desc.id));
    let roots = [active.path().to_path_buf(), legacy.path().to_path_buf()];
    assert!(seam::purge(&roots, &repo, &revision, &q8.filename).unwrap());
    assert!(seam::cached_files(&roots, &repo, &revision, &q8.filename).is_empty());
    assert_eq!(
        seam::cached_file(&roots, &repo, &revision, &q5.filename),
        Some(old)
    );
    assert!(readme.exists());
}

#[cfg(unix)]
mod unix_cache {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn linked(root: &Path, repo: &str, commit: &str, file: &str) -> PathBuf {
        let repo_dir = root.join(format!("models--{}", repo.replace('/', "--")));
        let blob = repo_dir.join("blobs").join("b".repeat(64));
        touch(&blob, b"model");
        let pointer = repo_dir.join("snapshots").join(commit).join(file);
        std::fs::create_dir_all(pointer.parent().unwrap()).unwrap();
        symlink(&blob, &pointer).unwrap();
        pointer
    }

    #[test]
    fn a_blob_shared_with_another_filename_survives() {
        let cache = TempDir::new().unwrap();
        let repo = "someone/model";
        let first = linked(cache.path(), repo, "first", "model.gguf");
        let second = linked(cache.path(), repo, "second", "model.gguf");
        let other = linked(cache.path(), repo, "second", "other.gguf");
        let blob = std::fs::canonicalize(&other).unwrap();
        let roots = [cache.path().to_path_buf()];
        assert!(seam::purge(&roots, repo, "main", "model.gguf").unwrap());
        assert!(std::fs::symlink_metadata(first).is_err());
        assert!(std::fs::symlink_metadata(second).is_err());
        assert!(other.is_file());
        assert!(seam::purge(&roots, repo, "main", "other.gguf").unwrap());
        assert!(!blob.exists());
    }

    #[test]
    fn a_symlink_leading_outside_blobs_is_never_deleted_with_the_pointer() {
        let cache = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let target = outside.path().join("precious.bin");
        touch(&target, b"keep");
        let repo = "someone/model";
        let pointer = cache
            .path()
            .join("models--someone--model/snapshots/main/m.gguf");
        std::fs::create_dir_all(pointer.parent().unwrap()).unwrap();
        std::fs::create_dir_all(cache.path().join("models--someone--model/blobs")).unwrap();
        symlink(&target, &pointer).unwrap();
        let roots = [cache.path().to_path_buf()];
        assert!(seam::purge(&roots, repo, "main", "m.gguf").unwrap());
        assert!(target.exists());
        assert!(std::fs::symlink_metadata(&pointer).is_err());
    }

    #[test]
    fn a_dangling_pointer_is_removed() {
        let cache = TempDir::new().unwrap();
        let pointer = cache.path().join("models--a--b/snapshots/main/m.gguf");
        std::fs::create_dir_all(pointer.parent().unwrap()).unwrap();
        symlink("/definitely/not/here", &pointer).unwrap();
        let roots = [cache.path().to_path_buf()];
        assert!(seam::purge(&roots, "a/b", "main", "m.gguf").unwrap());
        assert!(std::fs::symlink_metadata(&pointer).is_err());
    }

    #[test]
    fn a_file_that_cannot_be_removed_fails_the_delete() {
        let desc = catalog_by_prefix("ghostwriter-app/canary-180m-flash-gguf/");
        let (repo, revision) = hf_of(desc);
        let filename = desc.default_file().unwrap().filename.clone();
        let lock = |dir: &Path, mode| {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap()
        };

        let plain = TempDir::new().unwrap();
        let file = cached(plain.path(), &repo, &revision, &filename, true);
        lock(file.parent().unwrap(), 0o555);
        let res = seam::purge(&[plain.path().to_path_buf()], &repo, &revision, &filename);
        lock(file.parent().unwrap(), 0o755);
        assert!(res.is_err(), "{res:?}");
        assert!(file.exists());

        let linked_cache = TempDir::new().unwrap();
        let pointer = linked(linked_cache.path(), &repo, &revision, &filename);
        let blobs = seam::repo_dir_of(&pointer).unwrap().join("blobs");
        lock(&blobs, 0o555);
        let res = seam::purge(
            &[linked_cache.path().to_path_buf()],
            &repo,
            &revision,
            &filename,
        );
        lock(&blobs, 0o755);
        assert!(res.is_err(), "{res:?}");
        assert!(pointer.exists());
    }
}

// ---- discovery ----------------------------------------------------------

#[test]
fn custom_scan_names_filters_and_probes_dropped_in_files() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    touch(
        &root.join("my-custom-model.bin"),
        &vec![0u8; 3 * 1024 * 1024 + 5],
    );
    touch(&root.join("whisper_medical_v2.bin"), b"x");
    touch(
        &root.join("tuned.gguf"),
        &synthetic_gguf(
            "whisper",
            Some("  Tuned Name "),
            &["en", "de", "zh-Hans"],
            Some(true),
        ),
    );
    touch(
        &root.join("plain.gguf"),
        &synthetic_gguf("llama", None, &[], None),
    );
    for ignored in [
        ".hidden.bin",
        "notes.txt",
        "ggml-small.bin.partial",
        "x.GGUF",
    ] {
        touch(&root.join(ignored), b"x");
    }
    std::fs::create_dir(root.join("folder.bin")).unwrap();
    let mut map = HashMap::new();
    map.insert("small".into(), legacy_entry("small", "ggml-small.bin"));
    touch(&root.join("ggml-small.bin"), b"x");
    seam::custom_scan(root, &mut map).unwrap();

    let mut ids: Vec<_> = map.keys().cloned().collect();
    ids.sort();
    assert_eq!(
        ids,
        [
            "my-custom-model",
            "plain",
            "small",
            "tuned",
            "whisper_medical_v2"
        ]
    );
    let custom = &map["my-custom-model"];
    assert_eq!(custom.name, "My Custom Model");
    assert_eq!(custom.description, "Not officially supported");
    assert_eq!(
        (custom.filename.as_str(), custom.size_mb),
        ("my-custom-model.bin", 3)
    );
    assert!(matches!(custom.source, ModelSource::Local));
    assert!(custom.is_downloaded && custom.is_custom && !custom.is_downloading);
    assert_eq!(
        (
            custom.accuracy_score,
            custom.speed_score,
            custom.partial_size
        ),
        (0.0, 0.0, 0)
    );
    assert!(custom.supported_languages.is_empty() && !custom.supports_language_selection);
    assert!(
        !custom.supports_streaming
            && !custom.supports_translation
            && !custom.supports_language_detection
    );
    assert!(!custom.is_recommended);
    assert_eq!(map["whisper_medical_v2"].name, "Whisper Medical V2");
    let tuned = &map["tuned"];
    assert_eq!(tuned.name, "Tuned Name");
    assert_eq!(tuned.supported_languages, ["en", "de", "zh"]);
    assert!(tuned.supports_language_selection && tuned.supports_streaming);
    assert_eq!(map["plain"].name, "Plain");
    assert!(seam::vanishes(tuned));
    assert_eq!(map["small"].name, "Legacy");
}

#[test]
fn custom_scan_edge_cases() {
    let mut map = HashMap::new();
    assert!(seam::custom_scan(Path::new("/no/such/dir/at/all"), &mut map).is_ok());
    let empty = TempDir::new().unwrap();
    seam::custom_scan(empty.path(), &mut map).unwrap();
    assert!(map.is_empty());
    let detector = crate::catalog::LANGUAGE_DETECTOR.as_ref().unwrap();
    touch(&empty.path().join(&detector.filename), b"gguf");
    seam::custom_scan(empty.path(), &mut map).unwrap();
    assert!(map.is_empty(), "the language detector is not a model");
    // An id already registered is never replaced by a same-stem file.
    touch(&empty.path().join("dup.bin"), b"x");
    map.insert("dup".into(), legacy_entry("dup", "other.bin"));
    seam::custom_scan(empty.path(), &mut map).unwrap();
    assert_eq!(map["dup"].filename, "other.bin");
    // A path that is a file, not a directory, is an error.
    let file = empty.path().join("dup.bin");
    assert!(seam::custom_scan(&file, &mut HashMap::new()).is_err());
}

#[test]
fn catalog_files_in_the_models_dir_surface_as_catalog_entries() {
    let desc = crate::catalog::CATALOG
        .iter()
        .find(|d| d.files.len() > 1)
        .unwrap();
    let default = desc.default_file().unwrap().filename.clone();
    let alt = desc.files.iter().find(|f| f.filename != default).unwrap();
    let dir = TempDir::new().unwrap();
    touch(&dir.path().join(&alt.filename), b"");
    // The catalog recognises the file by its size, so give it the real one.
    std::fs::File::options()
        .write(true)
        .open(dir.path().join(&alt.filename))
        .unwrap()
        .set_len(alt.size_bytes)
        .unwrap();
    touch(&dir.path().join(&default), b"");
    let mut map = HashMap::new();
    seam::seed(&mut map);
    let before = map.len();
    seam::custom_scan(dir.path(), &mut map).unwrap();
    let (repo, _) = hf_of(desc);
    let info = &map[&format!("{repo}/{}", alt.filename)];
    assert_eq!(info.name, format!("{} ({})", desc.name, alt.quant));
    assert_eq!(info.description, desc.description);
    assert!(info.is_downloaded && !info.is_custom);
    assert!(seam::vanishes(info));
    assert_eq!(map.len(), before + 1);
    assert!(!seam::vanishes(&map[&desc.id]));
}

#[test]
fn a_custom_model_called_like_a_catalog_file_is_listed_by_itself() {
    let dir = TempDir::new().unwrap();
    let model = synthetic_gguf("whisper", None, &["en"], None);
    std::fs::write(dir.path().join(PARAKEET_Q8), model).unwrap();
    let mut map = HashMap::new();
    let listed = seeded_catalog_id(&mut map);
    // The scan runs again on every rescan, and lists it once.
    for _ in 0..2 {
        seam::custom_scan(dir.path(), &mut map).unwrap();
    }
    let stem = PARAKEET_Q8.strip_suffix(".gguf").unwrap();
    assert_ne!(stem, listed);
    let custom = &map[stem];
    assert_eq!(custom.filename, PARAKEET_Q8);
    assert!(matches!(custom.source, ModelSource::Local));
    assert!(map.contains_key(&listed));
}

#[test]
fn cache_scan_surfaces_only_recognised_architectures() {
    let cache = TempDir::new().unwrap();
    let asr = cached(
        cache.path(),
        "ghostwriter-app/whisper-test",
        "abc123",
        "whisper-q8.gguf",
        true,
    );
    std::fs::write(&asr, synthetic_gguf("whisper", None, &["en", "de"], None)).unwrap();
    let llm = cached(
        cache.path(),
        "someone/llama-7b",
        "def456",
        "llama-q8.gguf",
        true,
    );
    std::fs::write(&llm, synthetic_gguf("llama", None, &[], None)).unwrap();
    let junk = cached(cache.path(), "someone/junk", "111", "weights.bin", true);
    std::fs::write(&junk, b"x").unwrap();
    touch(&cache.path().join("not-a-model-dir/file.gguf"), b"x");
    let mut map = HashMap::new();
    seam::cache_scan(cache.path(), &mut map);
    assert_eq!(map.len(), 1);
    let m = &map["ghostwriter-app/whisper-test/whisper-q8.gguf"];
    assert_eq!(m.name, "whisper-q8");
    assert_eq!(
        m.description,
        "From Hugging Face cache: ghostwriter-app/whisper-test"
    );
    assert_eq!(m.filename, "whisper-q8.gguf");
    assert!(
        matches!(&m.source, ModelSource::HuggingFace { repo_id, revision }
        if repo_id == "ghostwriter-app/whisper-test" && revision == "abc123")
    );
    assert!(m.is_downloaded && !m.is_custom && !m.is_recommended);
    assert_eq!(m.supported_languages, ["en", "de"]);
    assert!(m.supports_language_selection);
    assert_eq!((m.accuracy_score, m.speed_score), (0.0, 0.0));
    seam::cache_scan(Path::new("/no/such/cache"), &mut map);
    assert_eq!(map.len(), 1);
}

#[test]
fn cache_scan_skips_what_is_already_known_and_keeps_folder_casing() {
    let filename = "SenseVoiceSmall-Q8_0.gguf";
    let folder_repo = "ghostwriter-app/sensevoicesmall-gguf";
    assert!(crate::catalog::file_in_catalog(
        filename,
        Some("ghostwriter-app/SenseVoiceSmall-gguf")
    )
    .is_some());
    let cache = TempDir::new().unwrap();
    let path = cached(cache.path(), folder_repo, "main", filename, true);
    std::fs::write(
        &path,
        synthetic_gguf("sensevoice", None, &["en", "zh"], None),
    )
    .unwrap();
    let mut map = HashMap::new();
    seam::cache_scan(cache.path(), &mut map);
    let info = map
        .values()
        .find(|m| m.filename == filename)
        .expect("listed");
    assert!(
        matches!(&info.source, ModelSource::HuggingFace { repo_id, .. } if repo_id == folder_repo)
    );

    let known_cache = TempDir::new().unwrap();
    let p = cached(known_cache.path(), "org/known", "main", "k.gguf", true);
    std::fs::write(&p, synthetic_gguf("whisper", None, &[], None)).unwrap();
    let mut registry = HashMap::new();
    let mut mine = legacy_entry("mine", "k.gguf");
    mine.source = ModelSource::HuggingFace {
        repo_id: "org/known".into(),
        revision: "r".into(),
    };
    registry.insert("mine".into(), mine);
    seam::cache_scan(known_cache.path(), &mut registry);
    assert_eq!(registry.len(), 1);
}

#[test]
fn vanishing_rules_and_selection_availability() {
    let desc = catalog_by_prefix("ghostwriter-app/whisper-large-v3-gguf/");
    let default = desc.to_model_info(&DiskStatus::default());
    let alt_file = desc
        .files
        .iter()
        .find(|f| f.filename != default.filename)
        .unwrap();
    let alternate = desc.to_model_info_for_file(alt_file, &DiskStatus::default());
    let mut custom = legacy_entry("c", "c.bin");
    custom.is_custom = true;
    let legacy = legacy_entry("l", "l.bin");
    assert!(!seam::vanishes(&default));
    assert!(seam::vanishes(&alternate));
    assert!(seam::vanishes(&custom));
    assert!(!seam::vanishes(&legacy));
    let mut map = HashMap::new();
    map.insert(default.id.clone(), default.clone());
    assert!(!seam::selectable(&map, &default.id));
    assert!(!seam::selectable(&map, "unknown"));
    map.get_mut(&default.id).unwrap().is_downloaded = true;
    assert!(seam::selectable(&map, &default.id));
}

// ---- progress and serialized shapes ----------------------------------------

#[test]
fn progress_target_arithmetic() {
    let own = seam::own_bar("m", 25, 100);
    assert_eq!((own.downloaded, own.total, own.percentage), (25, 100, 25.0));
    assert_eq!(own.model_id, "m");
    assert_eq!(own.bytes_per_sec, None);
    let zero = seam::own_bar("m", 0, 0);
    assert_eq!((zero.total, zero.percentage), (0, 0.0));
    let shifted = seam::bar("m", 45, None, 350, 700, Some(2.5));
    assert_eq!(
        (shifted.downloaded, shifted.total, shifted.bytes_per_sec),
        (395, 745, Some(2.5))
    );
    let pinned = seam::bar("m", 0, Some(745), 45, 45, None);
    assert_eq!((pinned.downloaded, pinned.total), (45, 745));
    assert!((pinned.percentage - 45.0 / 745.0 * 100.0).abs() < 1e-9);
    // The total never drops below what has already arrived.
    let over = seam::bar("m", 10, Some(20), 30, 30, None);
    assert_eq!(
        (over.downloaded, over.total, over.percentage),
        (40, 40, 100.0)
    );
}

#[test]
fn hf_progress_state_machine() {
    use std::time::{Duration, Instant};
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut st = seam::Hf::new(t0);
    assert_eq!(st.tick(at(5_000)), None, "no ticks before the baseline");
    st.init(1000, at(0));
    // The first update after init is the resume offset: emitted at once, no rate.
    assert_eq!(st.update(100, at(1)), Some((100, 1000, None)));
    // Inside the throttle window nothing is emitted.
    assert_eq!(st.update(50, at(50)), None);
    assert_eq!(st.update(50, at(2_500)), Some((200, 1000, None)));
    let (done, total, rate) = st.update(100, at(3_600)).unwrap();
    assert_eq!((done, total), (300, 1000));
    assert!(rate.is_some_and(|r| r > 0.0));
    // The last byte always goes out even inside the throttle window.
    let last = st.update(700, at(3_610)).unwrap();
    assert_eq!((last.0, last.1), (1000, 1000));
    assert_eq!(st.tick(at(3_700)), None);
    assert!(st.tick(at(4_700)).is_some());
    // A fresh init clears progress and the baseline.
    st.init(10, at(6_000));
    assert_eq!(st.update(0, at(6_001)), Some((0, 10, None)));
}

#[test]
fn wire_shapes_are_stable() {
    let mut info = legacy_entry("id", "f.bin");
    info.source = ModelSource::HuggingFace {
        repo_id: "o/r".into(),
        revision: "main".into(),
    };
    let json = serde_json::to_value(&info).unwrap();
    let keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        [
            "accuracy_score",
            "description",
            "filename",
            "id",
            "is_custom",
            "is_downloaded",
            "is_downloading",
            "is_recommended",
            "name",
            "partial_size",
            "size_mb",
            "source",
            "speed_score",
            "supported_languages",
            "supports_language_detection",
            "supports_language_selection",
            "supports_streaming",
            "supports_translation",
        ]
    );
    assert_eq!(
        json["source"],
        serde_json::json!({"HuggingFace": {"repo_id": "o/r", "revision": "main"}})
    );
    assert_eq!(
        serde_json::to_value(ModelSource::Local).unwrap(),
        serde_json::json!("Local")
    );
    assert_eq!(
        serde_json::to_value(ModelSource::Url {
            url: "u".into(),
            sha256: None
        })
        .unwrap(),
        serde_json::json!({"Url": {"url": "u", "sha256": null}})
    );
    let back: ModelInfo = serde_json::from_value(json).unwrap();
    assert_eq!(back.id, "id");
    let progress = serde_json::to_value(seam::own_bar("m", 1, 4)).unwrap();
    assert_eq!(
        progress,
        serde_json::json!({"model_id": "m", "downloaded": 1, "total": 4, "percentage": 25.0, "bytes_per_sec": null})
    );
    assert_eq!(LANGUAGE_DETECTOR_ID, "language-detector");
    let retired = serde_json::to_value(RetiredModel {
        id: "a".into(),
        name: "b".into(),
        size_mb: 3,
        replacement_repo: "c/d".into(),
    })
    .unwrap();
    assert_eq!(
        retired,
        serde_json::json!({"id": "a", "name": "b", "size_mb": 3, "replacement_repo": "c/d"})
    );
}

// ---- the same catalog file under another repo owner ----

const PARAKEET_Q8: &str = "parakeet-tdt-0.6b-v2-Q8_0.gguf";

/// A cached file as hf-hub lays it out: a snapshot symlink onto a blob named
/// by `blob_name`.
#[cfg(unix)]
fn cached_blob(root: &Path, repo: &str, file: &str, blob_name: &str, len: u64) -> PathBuf {
    let repo_dir = root.join(format!("models--{}", repo.replace('/', "--")));
    let blob = repo_dir.join("blobs").join(blob_name);
    touch(&blob, b"");
    std::fs::File::options()
        .write(true)
        .open(&blob)
        .unwrap()
        .set_len(len)
        .unwrap();
    let link = repo_dir.join("snapshots").join("abc123").join(file);
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&blob, &link).unwrap();
    touch(&repo_dir.join("refs").join("main"), b"abc123");
    link
}

fn seeded_catalog_id(map: &mut HashMap<String, ModelInfo>) -> String {
    seam::seed(map);
    let (desc, _) = crate::catalog::file_in_catalog(PARAKEET_Q8, None).unwrap();
    desc.to_model_info_for_file(
        crate::catalog::file_in_catalog(PARAKEET_Q8, None)
            .unwrap()
            .1,
        &DiskStatus::default(),
    )
    .id
}

#[cfg(unix)]
#[test]
fn same_file_under_another_owner_is_the_catalog_model() {
    let (sha, size) = crate::catalog::recorded_file(PARAKEET_Q8).unwrap();
    let cache = TempDir::new().unwrap();
    cached_blob(
        cache.path(),
        "someone-else/parakeet-copy",
        PARAKEET_Q8,
        &sha,
        1,
    );
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    assert!(!map[&id].is_downloaded);
    let before = map.len();
    seam::cache_scan(cache.path(), &mut map);
    assert_eq!(map.len(), before, "no second entry for the same file");
    assert!(map[&id].is_downloaded);
    assert!(map[&id].accuracy_score > 0.0 && map[&id].speed_score > 0.0);
    assert!(!map.contains_key(&format!("someone-else/parakeet-copy/{PARAKEET_Q8}")));
    // The layout finds the file for the catalog entry too.
    let layout = layout::Layout::over(
        TempDir::new().unwrap().path().to_path_buf(),
        vec![cache.path().to_path_buf()],
    );
    assert!(layout.holds_complete(&map[&id]));
    assert!(size > 1);
}

#[cfg(unix)]
#[test]
fn same_name_with_a_different_sha_is_not_the_catalog_model() {
    let cache = TempDir::new().unwrap();
    let other = "0".repeat(64);
    cached_blob(
        cache.path(),
        "someone-else/parakeet-copy",
        PARAKEET_Q8,
        &other,
        1,
    );
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    seam::cache_scan(cache.path(), &mut map);
    assert!(!map[&id].is_downloaded);
    let layout = layout::Layout::over(
        TempDir::new().unwrap().path().to_path_buf(),
        vec![cache.path().to_path_buf()],
    );
    assert!(!layout.holds_complete(&map[&id]));
}

#[cfg(unix)]
#[test]
fn another_repos_file_needs_the_catalog_content_not_only_its_size() {
    let (_, size) = crate::catalog::recorded_file(PARAKEET_Q8).unwrap();
    assert!(crate::catalog::file_matching(PARAKEET_Q8, size, None).is_some());
    assert!(crate::catalog::file_matching(PARAKEET_Q8, size + 1, None).is_none());
    assert!(crate::catalog::file_matching("unlisted.gguf", size, None).is_none());
    // A plain (non-blob) file has no recorded hash, so its bytes are read.
    let cache = TempDir::new().unwrap();
    let path = cached(
        cache.path(),
        "someone-else/plain",
        "abc123",
        PARAKEET_Q8,
        true,
    );
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(size)
        .unwrap();
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    seam::cache_scan(cache.path(), &mut map);
    assert!(!map[&id].is_downloaded);
}

#[cfg(unix)]
#[test]
fn deleting_removes_the_copy_held_under_another_owner() {
    let (sha, _) = crate::catalog::recorded_file(PARAKEET_Q8).unwrap();
    let cache = TempDir::new().unwrap();
    let link = cached_blob(cache.path(), "someone-else/solo", PARAKEET_Q8, &sha, 1);
    let repo_dir = seam::repo_dir_of(&link).unwrap();
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    seam::cache_scan(cache.path(), &mut map);
    let models = TempDir::new().unwrap();
    let layout = layout::Layout::over(
        models.path().to_path_buf(),
        vec![cache.path().to_path_buf()],
    );
    assert!(layout.holds_complete(&map[&id]));
    assert!(layout.erase(&map[&id]).unwrap());
    assert!(!link.is_symlink());
    assert!(!repo_dir.exists(), "an emptied repo folder goes too");
    assert!(!layout.holds_complete(&map[&id]));
}

#[cfg(unix)]
#[test]
fn the_catalog_file_is_found_behind_another_revision_of_the_same_name() {
    let (sha, _) = crate::catalog::recorded_file(PARAKEET_Q8).unwrap();
    let cache = TempDir::new().unwrap();
    let old = cached_blob(
        cache.path(),
        "someone-else/copy",
        PARAKEET_Q8,
        &"1".repeat(64),
        1,
    );
    std::fs::write(
        old.canonicalize().unwrap(),
        synthetic_gguf("whisper", None, &["en"], None),
    )
    .unwrap();
    let repo_dir = seam::repo_dir_of(&old).unwrap();
    let blob = repo_dir.join("blobs").join(&sha);
    touch(&blob, b"m");
    let genuine = repo_dir.join("snapshots").join("def456").join(PARAKEET_Q8);
    std::fs::create_dir_all(genuine.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&blob, &genuine).unwrap();

    let id = seeded_catalog_id(&mut HashMap::new());
    let mut map = HashMap::new();
    seam::cache_scan(cache.path(), &mut map);
    assert!(map.contains_key(&format!("someone-else/copy/{PARAKEET_Q8}")));
    assert!(map.get(&id).is_some_and(|model| model.is_downloaded));

    // The same with the two in separate caches, in either order.
    let second = TempDir::new().unwrap();
    let genuine = cached_blob(second.path(), "someone-else/copy", PARAKEET_Q8, &sha, 1);
    assert!(genuine.exists());
    let first = TempDir::new().unwrap();
    let old = cached_blob(
        first.path(),
        "someone-else/copy",
        PARAKEET_Q8,
        &"1".repeat(64),
        1,
    );
    std::fs::write(
        old.canonicalize().unwrap(),
        synthetic_gguf("whisper", None, &["en"], None),
    )
    .unwrap();
    let roots = [first.path().to_path_buf(), second.path().to_path_buf()];
    for roots in [roots.to_vec(), roots.iter().rev().cloned().collect()] {
        let mut map = HashMap::new();
        seam::caches_scan(&roots, &mut map);
        assert!(map.contains_key(&format!("someone-else/copy/{PARAKEET_Q8}")));
        assert!(map.get(&id).is_some_and(|model| model.is_downloaded));
    }
}

#[cfg(unix)]
#[test]
fn a_different_revision_in_the_cache_is_a_model_of_its_own() {
    let (sha, _) = crate::catalog::recorded_file(PARAKEET_Q8).unwrap();
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    let catalogs = map[&id].clone();
    let ModelSource::HuggingFace { repo_id, revision } = &catalogs.source else {
        panic!("not HF sourced");
    };
    let fetched = crate::catalog::download_repository(repo_id).to_string();
    let mut other = catalogs.clone();
    other.id = format!("{fetched}/{PARAKEET_Q8}");
    other.source = ModelSource::HuggingFace {
        repo_id: fetched.clone(),
        revision: revision.clone(),
    };

    for (deleted, kept) in [(&catalogs, &other), (&other, &catalogs)] {
        let cache = TempDir::new().unwrap();
        // The older revision's blob, then the catalog's under another snapshot.
        let old = cached_blob(cache.path(), &fetched, PARAKEET_Q8, &"1".repeat(64), 1);
        let repo_dir = seam::repo_dir_of(&old).unwrap();
        let blob = repo_dir.join("blobs").join(&sha);
        touch(&blob, b"m");
        let new = repo_dir.join("snapshots").join("def456").join(PARAKEET_Q8);
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&blob, &new).unwrap();
        let models = TempDir::new().unwrap();
        let layout = layout::Layout::over(
            models.path().to_path_buf(),
            vec![cache.path().to_path_buf()],
        );
        let file_of = |info: &ModelInfo| match layout.resolve(info) {
            layout::Resolved::Ready(path) => path,
            _ => panic!("{} has no file", info.id),
        };
        assert_eq!(file_of(&catalogs), new);
        assert_eq!(file_of(&other), old);
        let survivor = file_of(kept);
        assert!(layout.erase(deleted).unwrap());
        assert!(survivor.is_file(), "{} lost its file", kept.id);
        assert!(!if deleted.id == id { &new } else { &old }.exists());
    }
}

#[cfg(unix)]
#[test]
fn one_different_copy_is_never_taken_for_the_catalogs() {
    let (sha, _) = crate::catalog::recorded_file(PARAKEET_Q8).unwrap();
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    let catalogs = map[&id].clone();
    let ModelSource::HuggingFace { repo_id, revision } = &catalogs.source else {
        panic!("not HF sourced");
    };
    let fetched = crate::catalog::download_repository(repo_id).to_string();
    // The repository it is downloaded from, and somebody else's.
    for repo in [fetched.as_str(), "someone-else/both"] {
        let mut other = catalogs.clone();
        other.id = format!("{repo}/{PARAKEET_Q8}");
        other.source = ModelSource::HuggingFace {
            repo_id: repo.to_string(),
            revision: revision.clone(),
        };
        let cache = TempDir::new().unwrap();
        let models = TempDir::new().unwrap();
        let layout = layout::Layout::over(
            models.path().to_path_buf(),
            vec![cache.path().to_path_buf()],
        );
        let old = cached_blob(cache.path(), repo, PARAKEET_Q8, &"1".repeat(64), 1);
        // Only the different file is there.
        assert!(!layout.holds_complete(&catalogs));
        assert!(layout.holds_complete(&other));
        layout.erase(&catalogs).unwrap();
        assert!(old.is_file());

        // Both are: deleting the different one, twice, leaves the catalog's.
        let repo_dir = seam::repo_dir_of(&old).unwrap();
        let blob = repo_dir.join("blobs").join(&sha);
        touch(&blob, b"m");
        let new = repo_dir.join("snapshots").join("def456").join(PARAKEET_Q8);
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&blob, &new).unwrap();
        assert!(layout.erase(&other).unwrap());
        assert!(!old.exists());
        assert!(!layout.holds_complete(&other), "it stays deleted");
        assert!(!layout.erase(&other).unwrap());
        assert!(new.is_file());
        assert!(layout.holds_complete(&catalogs));
    }
}

#[cfg(unix)]
#[test]
fn a_catalog_file_in_the_models_folder_beats_a_different_cached_one() {
    let (_, size) = crate::catalog::recorded_file(PARAKEET_Q8).unwrap();
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    let ModelSource::HuggingFace { repo_id, .. } = &map[&id].source else {
        panic!("not HF sourced");
    };
    let cache = TempDir::new().unwrap();
    let models = TempDir::new().unwrap();
    let layout = layout::Layout::over(
        models.path().to_path_buf(),
        vec![cache.path().to_path_buf()],
    );
    let old = cached_blob(cache.path(), repo_id, PARAKEET_Q8, &"1".repeat(64), 1);
    let file = || match layout.resolve(&map[&id]) {
        layout::Resolved::Ready(path) => path,
        _ => panic!("no file"),
    };
    assert_eq!(file(), old, "nothing better is there");
    let local = models.path().join(PARAKEET_Q8);
    touch(&local, b"");
    std::fs::File::options()
        .write(true)
        .open(&local)
        .unwrap()
        .set_len(size)
        .unwrap();
    assert_eq!(file(), local);
}

#[cfg(unix)]
#[test]
fn deleting_keeps_other_files_the_foreign_repo_holds() {
    let (sha, _) = crate::catalog::recorded_file(PARAKEET_Q8).unwrap();
    let cache = TempDir::new().unwrap();
    let link = cached_blob(cache.path(), "someone-else/mixed", PARAKEET_Q8, &sha, 1);
    let sibling = cached_blob(
        cache.path(),
        "someone-else/mixed",
        "other.gguf",
        &"1".repeat(64),
        1,
    );
    let repo_dir = seam::repo_dir_of(&link).unwrap();
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    let models = TempDir::new().unwrap();
    let layout = layout::Layout::over(
        models.path().to_path_buf(),
        vec![cache.path().to_path_buf()],
    );
    assert!(layout.erase(&map[&id]).unwrap());
    assert!(!link.is_symlink());
    assert!(!repo_dir.join("blobs").join(&sha).exists());
    assert!(sibling.is_file(), "the other file survives");
    assert!(repo_dir.exists());
    assert!(!layout.holds_complete(&map[&id]));
}

// ---- ownership, attempts and held entries ------------------------------

#[cfg(unix)]
#[test]
fn a_local_file_is_deleted_only_when_it_is_proven_to_be_the_model() {
    let cache = TempDir::new().unwrap();
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    let (repo, revision) = match &map[&id].source {
        ModelSource::HuggingFace { repo_id, revision } => (repo_id.clone(), revision.clone()),
        other => panic!("not HF sourced: {other:?}"),
    };
    let filename = map[&id].filename.clone();
    cached(cache.path(), &repo, &revision, &filename, true);
    let models = TempDir::new().unwrap();
    let layout = layout::Layout::over(
        models.path().to_path_buf(),
        vec![cache.path().to_path_buf()],
    );
    let local = models.path().join(&filename);

    touch(&local, b"other");
    layout.erase(&map[&id]).unwrap();
    assert!(local.exists(), "a different file with the same name stays");
    assert!(!layout.holds_complete(&map[&id]), "and is not the model");
    assert!(matches!(
        layout.resolve(&map[&id]),
        layout::Resolved::Missing(_)
    ));

    cached(cache.path(), &repo, &revision, &filename, true);
    touch(&local, b"model");
    assert!(layout.erase(&map[&id]).unwrap());
    assert!(!local.exists(), "an identical copy goes with the model");
}

#[test]
fn a_finishing_old_attempt_leaves_the_newer_token() {
    let registry = registry::Registry::holding(HashMap::new());
    let tokens = CancelTable::default();
    let (stopped, older) = claim_transfer(&registry, &tokens, "a/b/c.gguf").unwrap();
    // Stop reaches one attempt, so a second one waits for it to be stopped.
    assert!(claim_transfer(&registry, &tokens, "a/b/c.gguf").is_none());
    assert!(!stopped.is_cancelled());
    stopped.cancel();
    let (token, newer) = claim_transfer(&registry, &tokens, "a/b/c.gguf").unwrap();
    drop(older);
    assert!(tokens.lock().unwrap().contains_key("a/b/c.gguf"));
    assert!(!token.is_cancelled());
    drop(newer);
    assert!(tokens.lock().unwrap().is_empty());
}

#[test]
fn the_cache_scan_looks_in_snapshot_subfolders() {
    let cache = TempDir::new().unwrap();
    let file = cached(
        cache.path(),
        "ghostwriter-app/whisper-test",
        "abc123",
        "quants/whisper-q8.gguf",
        true,
    );
    std::fs::write(&file, synthetic_gguf("whisper", None, &["en"], None)).unwrap();
    let mut map = HashMap::new();
    seam::cache_scan(cache.path(), &mut map);
    let found = &map["ghostwriter-app/whisper-test/quants/whisper-q8.gguf"];
    assert_eq!(found.filename, "quants/whisper-q8.gguf");
}

#[test]
fn a_link_to_another_version_of_a_listed_file_is_refused() {
    let entry = |revision: &str| {
        linked_entry(
            "someone/added",
            revision,
            "model.gguf",
            4,
            None,
            &CapabilityProbe::default(),
        )
    };
    let revision_of = |registry: &registry::Registry| {
        let listed = registry.get("someone/added/model.gguf").unwrap();
        match listed.source {
            ModelSource::HuggingFace { revision, .. } => revision,
            _ => panic!("a linked model comes from Hugging Face"),
        }
    };
    let cache = TempDir::new().unwrap();
    let models = TempDir::new().unwrap();
    let roots = vec![cache.path().to_path_buf()];
    let layout = layout::Layout::over(models.path().to_path_buf(), roots);
    let registry = registry::Registry::holding(HashMap::new());
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let add = |revision: &str, size: u64, sha: Option<&str>, in_flight: bool| {
        admit(&registry, &layout, entry(revision), size, sha, in_flight)
    };

    assert_eq!(add("one", 4, Some(&a), false), Ok(()));
    // Its download is running.
    assert_eq!(add("one", 4, Some(&a), true), Ok(()));
    assert_eq!(add("two", 4, Some(&b), true), Err(OtherVersion));
    assert_eq!(revision_of(&registry), "one");
    // It failed, so the newer link takes its place.
    assert_eq!(add("two", 4, Some(&b), false), Ok(()));
    assert_eq!(revision_of(&registry), "two");

    let file = cached(cache.path(), "someone/added", "two", "model.gguf", true);
    std::fs::write(&file, b"gguf").unwrap();
    let digest = crate::utils::file_sha256(&file).unwrap();
    assert_eq!(add("three", 4, Some(&digest), false), Ok(()));
    assert_eq!(add("three", 4, Some(&b), false), Err(OtherVersion));
    assert_eq!(add("three", 5, None, false), Err(OtherVersion));
    assert_eq!(revision_of(&registry), "two");

    // Put there by another app, and not listed yet.
    registry.remove("someone/added/model.gguf");
    assert_eq!(add("three", 4, Some(&b), false), Err(OtherVersion));
    assert!(registry.get("someone/added/model.gguf").is_none());
    assert_eq!(add("three", 4, Some(&digest), false), Ok(()));
}

#[cfg(unix)]
#[test]
fn deleting_a_linked_model_keeps_another_version_of_its_file() {
    let entry = linked_entry(
        "someone/added",
        "main",
        "model.gguf",
        4,
        None,
        &CapabilityProbe::default(),
    );
    let cache = TempDir::new().unwrap();
    let models = TempDir::new().unwrap();
    let roots = vec![cache.path().to_path_buf()];
    let layout = layout::Layout::over(models.path().to_path_buf(), roots);
    let one = cached_blob(
        cache.path(),
        "someone/added",
        "model.gguf",
        &"1".repeat(64),
        4,
    );
    let snapshots = one.parent().unwrap().parent().unwrap().to_path_buf();
    let blobs = snapshots.parent().unwrap().join("blobs");
    let link = |revision: &str, digest: &str| {
        let pointer = snapshots.join(revision).join("model.gguf");
        std::fs::create_dir_all(pointer.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(blobs.join(digest), &pointer).unwrap();
        pointer
    };
    touch(&blobs.join("2".repeat(64)), b"gguf");
    let two = link("two", &"2".repeat(64));
    // One revision more with the first file.
    let same = link("three", &"1".repeat(64));

    let layout::Resolved::Ready(used) = layout.resolve(&entry) else {
        panic!("a version is there");
    };
    assert!(layout.erase(&entry).unwrap());
    assert!(!used.exists());
    assert_eq!(one.exists(), same.exists(), "both are one version");
    assert_ne!(one.exists(), two.exists(), "one version is left");
    assert!(layout.holds_complete(&entry));
    assert!(layout.erase(&entry).unwrap());
    assert!(!layout.holds_complete(&entry));
}

#[test]
fn an_entry_waiting_for_its_first_download_survives_a_rescan() {
    let mut map = HashMap::new();
    let id = seeded_catalog_id(&mut map);
    let mut added = map[&id].clone();
    added.id = "someone/added/model.gguf".into();
    added.filename = "model.gguf".into();
    added.is_custom = true;
    let registry = registry::Registry::holding(HashMap::new());
    let dir = TempDir::new().unwrap();
    let layout = layout::Layout::over(dir.path().to_path_buf(), Vec::new());
    registry.hold(&added.id);
    registry.add_if_absent(added.clone());
    registry.refresh(&layout, &Default::default());
    assert!(registry.get(&added.id).is_some());
    registry.release(&added.id);
    registry.refresh(&layout, &Default::default());
    assert!(registry.get(&added.id).is_none());
}
