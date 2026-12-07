//! Data shapes of the model registry. `ModelInfo`, `ModelSource`,
//! `DownloadProgress` and `RetiredModel` cross the IPC boundary and are also
//! what settings and events carry, so their serialized form is fixed.

use super::lang::fold_chinese;
use crate::managers::model_capabilities::CapabilityProbe;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashSet;

/// Where a model's bytes come from, and so how it is fetched and located.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub enum ModelSource {
    /// Found on disk (dropped in by the user or present in a shared cache);
    /// there is nothing to download.
    Local,
    /// One file of a Hugging Face repo, fetched into the shared HF cache.
    /// The file is [`ModelInfo::filename`].
    HuggingFace { revision: String, repo_id: String },
    /// Plain HTTP download.
    Url {
        /// Expected SHA-256 of the file; `None` skips the check.
        sha256: Option<String>,
        url: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: ModelSource,
    pub filename: String,
    pub size_mb: u64,
    pub is_recommended: bool,
    pub is_custom: bool,
    pub is_downloaded: bool,
    pub is_downloading: bool,
    pub partial_size: u64,
    /// 0.0 to 1.0; both scores 0 means "unrated" and the UI hides the bars.
    pub accuracy_score: f32,
    pub speed_score: f32,
    pub supports_translation: bool,
    pub supports_streaming: bool,
    /// Gates the "Auto" language option.
    pub supports_language_detection: bool,
    pub supports_language_selection: bool,
    pub supported_languages: Vec<String>,
}

/// The language and feature fields a header probe contributes to a listing.
pub(super) struct Advertised {
    pub streaming: bool,
    pub translation: bool,
    pub detection: bool,
    pub languages: Vec<String>,
}

impl Advertised {
    /// Anything the probe could not establish counts as unsupported here; the
    /// engine reconciles the real values when the model loads.
    pub(super) fn from_probe(probe: &CapabilityProbe) -> Self {
        Advertised {
            streaming: probe.supports_streaming.unwrap_or(false),
            translation: probe.supports_translation.unwrap_or(false),
            detection: probe.supports_language_detect.unwrap_or(false),
            languages: dedupe_languages(probe.languages.clone().unwrap_or_default()),
        }
    }
}

/// Fold script-tagged Chinese to `zh` and drop repeats, keeping first-seen order.
pub(super) fn dedupe_languages(languages: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    languages
        .into_iter()
        .map(|code| fold_chinese(&code).to_owned())
        .filter(|code| seen.insert(code.clone()))
        .collect()
}

impl ModelInfo {
    /// An unrated, non-catalog entry (custom file, cache find, or a link the
    /// user picked), described by what its header advertised.
    pub(super) fn unrated(
        id: String,
        name: String,
        description: String,
        filename: String,
        source: ModelSource,
        size_bytes: u64,
        advertised: Advertised,
    ) -> Self {
        let Advertised {
            streaming,
            translation,
            detection,
            languages,
        } = advertised;
        ModelInfo {
            id,
            name,
            description,
            filename,
            source,
            size_mb: size_bytes >> 20,
            is_downloaded: false,
            is_downloading: false,
            partial_size: 0,
            accuracy_score: 0.0,
            speed_score: 0.0,
            supports_translation: translation,
            is_recommended: false,
            supports_language_selection: languages.len() > 1,
            supported_languages: languages,
            is_custom: false,
            supports_streaming: streaming,
            supports_language_detection: detection,
        }
    }
}

/// One quantization of a catalog model. Its checksum stays in the catalog,
/// where the mirror fallback reads it.
#[derive(Debug, Clone)]
pub struct QuantFile {
    pub size_bytes: u64,
    pub quant: String,
    pub filename: String,
}

/// The quant a catalog model surfaces by default: the one named by
/// `default_quant`, otherwise the first listed.
pub(crate) fn default_quant_file<'a>(
    list: &'a [QuantFile],
    named: Option<&str>,
) -> Option<&'a QuantFile> {
    named
        .and_then(|want| list.iter().find(|file| file.quant == want))
        .or(list.first())
}

/// The parts of a listing that come from the disk rather than the catalog.
#[derive(Debug, Clone, Default)]
pub struct DiskStatus {
    pub partial_size: u64,
    pub is_downloading: bool,
    pub is_downloaded: bool,
}

/// A bundled catalog model, before it is combined with a [`DiskStatus`] into
/// the [`ModelInfo`] the frontend sees.
#[derive(Debug, Clone)]
pub struct ModelDescriptor {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: ModelSource,
    pub files: Vec<QuantFile>,
    pub default_quant: Option<String>,
    pub caps: CapabilityProbe,
    /// Part of the short curated set shown to new users.
    pub recommended: bool,
    /// Editorial sort position over the whole catalog (lower sorts first),
    /// independent of `recommended`.
    pub recommended_rank: Option<u32>,
    pub accuracy_score: f32,
    pub speed_score: f32,
}

impl ModelDescriptor {
    pub(crate) fn default_file(&self) -> Option<&QuantFile> {
        let named = self.default_quant.as_deref();
        default_quant_file(&self.files, named)
    }

    /// The listing entry for the default quant.
    pub fn to_model_info(&self, status: &DiskStatus) -> ModelInfo {
        self.listing(self.default_file(), status)
    }

    /// The listing entry for one specific quant. Non-default quants get their
    /// quant name appended and never carry the Recommended badge; their id is
    /// `"{repo_id}/{filename}"`, which for the default quant equals the
    /// descriptor id.
    pub fn to_model_info_for_file(&self, file: &QuantFile, status: &DiskStatus) -> ModelInfo {
        self.listing(Some(file), status)
    }

    fn listing(&self, file: Option<&QuantFile>, status: &DiskStatus) -> ModelInfo {
        let is_default = match (file, self.default_file()) {
            (Some(chosen), Some(standard)) => chosen.filename == standard.filename,
            _ => true,
        };
        let id = match (&self.source, file) {
            (ModelSource::HuggingFace { repo_id, .. }, Some(f)) => {
                format!("{repo_id}/{}", f.filename)
            }
            _ => self.id.clone(),
        };
        let name = match file {
            Some(f) if !is_default => format!("{} ({})", self.name, f.quant),
            _ => self.name.clone(),
        };
        let mut info = ModelInfo::unrated(
            id,
            name,
            self.description.clone(),
            file.map(|f| f.filename.clone()).unwrap_or_default(),
            self.source.clone(),
            file.map_or(0, |f| f.size_bytes),
            Advertised::from_probe(&self.caps),
        );
        info.is_downloaded = status.is_downloaded;
        info.is_downloading = status.is_downloading;
        info.partial_size = status.partial_size;
        info.accuracy_score = self.accuracy_score;
        info.speed_score = self.speed_score;
        info.is_recommended = self.recommended && is_default;
        info
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct DownloadProgress {
    pub percentage: f64,
    /// Over a trailing window of this transfer alone (resumed bytes excluded);
    /// `None` until there is enough to measure.
    pub bytes_per_sec: Option<f64>,
    pub total: u64,
    pub downloaded: u64,
    pub model_id: String,
}

impl DownloadProgress {
    /// A reading of `done` of `total` bytes. The percentage is 0 while the
    /// total is unknown and never passes 100.
    pub fn new(model_id: impl Into<String>, done: u64, total: u64, rate: Option<f64>) -> Self {
        let percentage = if total == 0 {
            0.0
        } else {
            done.min(total) as f64 / total as f64 * 100.0
        };
        DownloadProgress {
            percentage,
            bytes_per_sec: rate,
            total,
            downloaded: done,
            model_id: model_id.into(),
        }
    }
}

/// A retired ONNX model found on disk.
#[derive(Serialize, Clone, Debug, Type)]
pub struct RetiredModel {
    pub replacement_repo: String,
    pub size_mb: u64,
    pub name: String,
    pub id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quant(name: &str, mb: u64) -> QuantFile {
        QuantFile {
            size_bytes: mb << 20,
            quant: name.to_owned(),
            filename: format!("m-{name}.gguf"),
        }
    }

    #[test]
    fn dedupe_folds_script_tags_and_keeps_first_seen_order() {
        let tidy = dedupe_languages(
            ["fr", "zh-Hant", "en", "zh-Hans", "fr", "zh"]
                .map(String::from)
                .to_vec(),
        );
        assert_eq!(tidy, ["fr", "zh", "en"]);
    }

    #[test]
    fn default_quant_is_the_named_one_else_the_first() {
        let list = [quant("Q4", 5), quant("Q8", 9)];
        assert_eq!(default_quant_file(&list, Some("Q8")).unwrap().quant, "Q8");
        assert_eq!(default_quant_file(&list, Some("F16")).unwrap().quant, "Q4");
        assert_eq!(default_quant_file(&list, None).unwrap().quant, "Q4");
        assert!(default_quant_file(&[], Some("Q8")).is_none());
    }

    #[test]
    fn unrated_entries_start_unrated_and_not_on_disk() {
        let advertised = Advertised {
            streaming: true,
            translation: false,
            detection: true,
            languages: vec!["en".into(), "de".into()],
        };
        let made = ModelInfo::unrated(
            "a/b.gguf".into(),
            "B".into(),
            "d".into(),
            "b.gguf".into(),
            ModelSource::Local,
            (7 << 20) + 5,
            advertised,
        );
        assert_eq!(made.size_mb, 7);
        assert!(made.supports_language_selection && made.supports_streaming);
        assert!(!made.is_downloaded && !made.is_downloading && !made.is_custom);
        assert_eq!((made.accuracy_score, made.speed_score), (0.0, 0.0));
    }

    #[test]
    fn a_single_language_offers_no_picker() {
        let one = Advertised {
            streaming: false,
            translation: false,
            detection: false,
            languages: vec!["en".into()],
        };
        let made = ModelInfo::unrated(
            "x".into(),
            "x".into(),
            String::new(),
            "x.bin".into(),
            ModelSource::Local,
            0,
            one,
        );
        assert!(!made.supports_language_selection);
    }
}
