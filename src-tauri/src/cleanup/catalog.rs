//! The AI cleanup models Ghostwriter can download. Separate from the speech
//! models. Every entry is pinned to a Hugging Face commit and a sha256, so a
//! download is the exact file that was evaluated.

/// How the model is asked to clean text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptFormat {
    /// `text: <raw>\nout:` against llama-server's `/completion` route.
    Native,
    /// A system prompt and the raw text through `/v1/chat/completions`.
    Chat,
}

#[derive(Debug)]
pub struct CatalogModel {
    pub id: &'static str,
    pub name: &'static str,
    pub repo: &'static str,
    /// The repository commit the file is fetched from.
    pub commit: &'static str,
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub format: PromptFormat,
    /// The system prompt this model was trained and evaluated on. `None`
    /// uses the app's default cleanup prompt. Chat format only.
    pub system_prompt: Option<&'static str>,
    /// Text put before the transcript in the user message (a control line the
    /// model expects). Chat format only.
    pub user_prefix: &'static str,
    /// Percent error on the evaluation set (lower is better).
    pub error_pct: f64,
    /// Evaluation cases the model failed outright, out of 40.
    pub hard_failures: u32,
    /// Milliseconds to clean 30 words in the evaluation.
    pub ms_30_words: u32,
    pub license: &'static str,
    pub is_default: bool,
}

/// S1-mini only works with exactly this system prompt and a control line.
pub const S1_MINI_SYSTEM_PROMPT: &str = "You are a text normalizer for speech-to-text transcripts. The input begins with a control line specifying the styling, structure, and context settings; clean the transcript to match those settings and output only the cleaned text.";
/// The control line the evaluation used, followed by a newline.
pub const S1_MINI_CONTROL_LINE: &str =
    "[Styling: semi-formal] [Structure: lists] [Context: general]\n";

pub const CATALOG: [CatalogModel; 4] = [
    CatalogModel {
        id: "s1-mini",
        name: "S1-mini",
        repo: "superwhisper/s1-mini-GGUF",
        commit: "34add00a48a2e5d24e5a4ee5405a99620a3a240c",
        file: "s1-mini-q4_k_m.gguf",
        size: 484_219_808,
        sha256: "3b41ebe2502cbd03e811d5d16b022f5ab551eda58d62597d152f89535003c634",
        format: PromptFormat::Chat,
        system_prompt: Some(S1_MINI_SYSTEM_PROMPT),
        user_prefix: S1_MINI_CONTROL_LINE,
        error_pct: 1.9,
        hard_failures: 1,
        ms_30_words: 622,
        license: "Apache-2.0",
        is_default: true,
    },
    CatalogModel {
        id: "spokenly-cleanup-1",
        name: "Cleanup 1",
        repo: "spokenly/cleanup-1-gguf",
        commit: "79936c95e5c0ea9162ae7a435e64cb3127020e36",
        file: "cleanup-1-q8_0.gguf",
        size: 639_442_784,
        sha256: "66509e0fe1578d2ac4b0773c79a6c83e8d6f218618dfe11e4532beacd999b6e8",
        format: PromptFormat::Native,
        system_prompt: None,
        user_prefix: "",
        error_pct: 4.8,
        hard_failures: 2,
        ms_30_words: 2196,
        license: "Apache-2.0",
        is_default: false,
    },
    CatalogModel {
        id: "openvoice-cleanup",
        name: "OpenVoice Cleanup",
        repo: "cjitendr/openvoice-cleanup",
        commit: "705eda5f229e639786891a8aff0266215ac4ec96",
        file: "qwen3-0.6b-cleanup-q8_0.gguf",
        size: 639_447_424,
        sha256: "504ce613a032aa46bfb8bcad9db216c985212cebab942a8010b303d41d0d559a",
        format: PromptFormat::Chat,
        system_prompt: None,
        user_prefix: "",
        error_pct: 10.4,
        hard_failures: 7,
        ms_30_words: 2451,
        license: "Apache-2.0",
        is_default: false,
    },
    CatalogModel {
        id: "lfm25-350m-cleanup",
        name: "LFM2.5 350M Cleanup",
        repo: "amitashwini/lfm25-350m-cleanup",
        commit: "5860eda65839ba5ea6c88f7749c554eebb85d542",
        file: "lfm25-350m-cleanup-q4km.gguf",
        size: 229_314_496,
        sha256: "0b3a1c279b41cfd71582fec67478cf790b0b35245a373fac817443cfce692600",
        format: PromptFormat::Chat,
        system_prompt: None,
        user_prefix: "",
        error_pct: 17.3,
        hard_failures: 6,
        ms_30_words: 1077,
        license: "LFM Open License (revenue cap applies)",
        is_default: false,
    },
];

pub fn find(id: &str) -> Option<&'static CatalogModel> {
    CATALOG
        .iter()
        .find(|m| m.id == id)
        .or_else(|| custom::find(id))
}

/// The built-in models, then the ones the user added from a Hugging Face link.
pub fn all() -> Vec<&'static CatalogModel> {
    let mut models: Vec<&'static CatalogModel> = CATALOG.iter().collect();
    models.extend(custom::all());
    models
}

/// Whether `id` is a model the user added.
pub fn is_custom(id: &str) -> bool {
    custom::find(id).is_some()
}

pub use custom::CustomCleanupModel;

/// Models the user added from a Hugging Face link. Each is a chat-format model
/// pinned to the commit it was checked at.
pub mod custom {
    use super::{CatalogModel, PromptFormat};
    use serde::{Deserialize, Serialize};
    use specta::Type;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
    pub struct CustomCleanupModel {
        pub id: String,
        pub name: String,
        pub repo: String,
        pub commit: String,
        pub file: String,
        pub size: u64,
        /// Empty when Hugging Face listed no checksum.
        pub sha256: String,
    }

    impl CustomCleanupModel {
        pub fn from_link(
            repo: &str,
            commit: &str,
            file: &str,
            size: u64,
            sha256: Option<String>,
            quant: Option<&str>,
        ) -> Self {
            let base = repo.rsplit('/').next().unwrap_or(repo);
            let base = base
                .strip_suffix("-GGUF")
                .or_else(|| base.strip_suffix("-gguf"))
                .unwrap_or(base);
            let name = match quant {
                Some(q) => format!("{base} ({q})"),
                None => base.to_string(),
            };
            Self {
                id: format!("{repo}/{file}"),
                name,
                repo: repo.to_string(),
                commit: commit.to_string(),
                file: file.to_string(),
                size,
                sha256: sha256.unwrap_or_default(),
            }
        }

        /// Whether both are one version of a file: from one commit, or with
        /// one checksum.
        pub fn same_file(&self, other: &Self) -> bool {
            self.commit == other.commit
                || (!self.sha256.is_empty() && self.sha256.eq_ignore_ascii_case(&other.sha256))
        }
    }

    /// Entries are leaked once so the rest of the app can keep handing out
    /// `&'static CatalogModel`. A user adds a handful, so this stays small.
    static REGISTRY: Mutex<Vec<(CustomCleanupModel, &'static CatalogModel)>> =
        Mutex::new(Vec::new());
    static LEAKED: Mutex<Option<HashMap<CustomKey, &'static CatalogModel>>> = Mutex::new(None);

    type CustomKey = (String, String, String, u64, String, String);

    fn key(m: &CustomCleanupModel) -> CustomKey {
        (
            m.id.clone(),
            m.commit.clone(),
            m.file.clone(),
            m.size,
            m.sha256.clone(),
            m.name.clone(),
        )
    }

    fn leak(m: &CustomCleanupModel) -> &'static CatalogModel {
        let mut guard = LEAKED.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        map.entry(key(m)).or_insert_with(|| {
            let s = |v: &str| -> &'static str { Box::leak(v.to_string().into_boxed_str()) };
            Box::leak(Box::new(CatalogModel {
                id: s(&m.id),
                name: s(&m.name),
                repo: s(&m.repo),
                commit: s(&m.commit),
                file: s(&m.file),
                size: m.size,
                sha256: s(&m.sha256),
                format: PromptFormat::Chat,
                system_prompt: None,
                user_prefix: "",
                error_pct: 0.0,
                hard_failures: 0,
                ms_30_words: 0,
                license: "",
                is_default: false,
            }))
        })
    }

    /// Replace the registered models with `models`.
    pub fn set(models: &[CustomCleanupModel]) {
        let entries: Vec<_> = models.iter().map(|m| (m.clone(), leak(m))).collect();
        *REGISTRY.lock().unwrap_or_else(|e| e.into_inner()) = entries;
    }

    pub fn find(id: &str) -> Option<&'static CatalogModel> {
        REGISTRY
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(m, _)| m.id == id)
            .map(|(_, c)| *c)
    }

    pub fn all() -> Vec<&'static CatalogModel> {
        REGISTRY
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(_, c)| *c)
            .collect()
    }
}

impl CatalogModel {
    /// The file name on this computer: a file in a repo subfolder is stored flat.
    pub fn local_name(&self) -> String {
        self.file.replace('/', "__")
    }

    /// The download URL, pinned to the commit.
    pub fn download_url(&self) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo,
            self.commit,
            crate::hf_link::encode_path(self.file)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_changed_in_a_later_commit_is_another_one() {
        let model = |commit: &str, sha256: Option<&str>| {
            let sha256 = sha256.map(str::to_string);
            custom::CustomCleanupModel::from_link(
                "someone/added",
                commit,
                "m.gguf",
                4,
                sha256,
                None,
            )
        };
        assert!(model("one", None).same_file(&model("one", Some("aa"))));
        assert!(model("one", Some("aa")).same_file(&model("two", Some("AA"))));
        assert!(!model("one", Some("aa")).same_file(&model("two", Some("bb"))));
        assert!(!model("one", None).same_file(&model("two", None)));
    }

    #[test]
    fn every_entry_is_pinned_and_unique() {
        let mut ids: Vec<_> = CATALOG.iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), CATALOG.len());
        for m in &CATALOG {
            assert_eq!(m.commit.len(), 40, "{}", m.id);
            assert_eq!(m.sha256.len(), 64, "{}", m.id);
            assert!(m.size > 0);
            assert!(m
                .download_url()
                .contains(&format!("/resolve/{}/", m.commit)));
        }
        assert_eq!(CATALOG.iter().filter(|m| m.is_default).count(), 1);
    }

    #[test]
    fn s1_mini_is_the_default_and_first() {
        assert_eq!(CATALOG[0].id, "s1-mini");
        assert!(CATALOG[0].is_default);
        assert_eq!(CATALOG[0].name, "S1-mini");
        assert!(CATALOG[0].user_prefix.ends_with('\n'));
    }

    #[test]
    fn only_cleanup_1_uses_the_native_format() {
        assert_eq!(
            find("spokenly-cleanup-1").unwrap().format,
            PromptFormat::Native
        );
        assert_eq!(
            find("openvoice-cleanup").unwrap().format,
            PromptFormat::Chat
        );
        assert!(find("nope").is_none());
    }
}
