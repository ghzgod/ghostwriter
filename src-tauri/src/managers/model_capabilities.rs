//! What a model can do, as far as its GGUF header says before any download.
//!
//! The authoritative values live in the GGUF metadata and are reconciled
//! against the loaded engine later
//! ([`crate::managers::model::ModelManager::set_runtime_capabilities`]). This
//! module gives listings an honest early guess by reading the same header
//! fields straight from disk through [`CapabilityProber`], currently backed by
//! [`GgufHeaderProber`] and [`crate::managers::gguf_meta`].

use serde::{Deserialize, Serialize};
use specta::Type;
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

use super::gguf_meta::{self, GgufError, GgufMetadata};

macro_rules! arch_names {
    ($($name:ident),+ $(,)?) => {
        &[$(stringify!($name)),+]
    };
}

/// Values of `general.architecture` the bundled engine can load. An
/// architecture outside this list still parses; it is reported as
/// [`Compatibility::MaybeIncompatible`] instead of being promised.
pub const KNOWN_ARCHES: &[&str] = arch_names![
    canary,
    canary_qwen,
    cohere,
    cohere_asr,
    cohere_v2,
    funasr_nano,
    gigaam,
    granite,
    granite5_ctc,
    granite_nar,
    granite_speech,
    granite_speech5_ctc,
    granite_speech_nar,
    medasr,
    moonshine,
    moonshine_streaming,
    moss,
    parakeet,
    qwen3_asr,
    sensevoice,
    sortformer,
    voxtral,
    voxtral_realtime,
    whisper,
];

const KEY_ARCH: &str = "general.architecture";
const KEY_NAME: &str = "general.name";
const KEY_VARIANT: &str = "stt.variant";
const KEY_LANGUAGES: &str = "general.languages";
const KEY_STREAMING: &str = "stt.capability.streaming";
const KEY_TRANSLATE: &str = "stt.capability.translate";
const KEY_DETECT: &str = "stt.capability.lang_detect";

/// Every header key a probe consumes, in the order they are documented.
pub const PROBE_KEYS: &[&str] = &[
    KEY_ARCH,
    KEY_NAME,
    KEY_VARIANT,
    KEY_LANGUAGES,
    KEY_STREAMING,
    KEY_TRANSLATE,
    KEY_DETECT,
];

/// Header-only verdict on whether a model will run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Compatibility {
    /// Nothing has looked yet.
    #[default]
    Unknown,
    /// Not a GGUF we can use: bad magic, unsupported version, or damaged.
    Unsupported,
    /// A readable GGUF of an architecture we do not recognise.
    MaybeIncompatible,
    /// A readable GGUF of an architecture the engine ships.
    Compatible,
}

/// Capabilities shown in the model UI. `None` always means "not known yet",
/// never "no": the runtime settles the remaining fields once the model loads.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct CapabilityProbe {
    pub display_name: Option<String>,
    pub variant: Option<String>,
    pub architecture: Option<String>,
    pub languages: Option<Vec<String>>,
    pub supports_language_detect: Option<bool>,
    pub supports_translation: Option<bool>,
    pub supports_streaming: Option<bool>,
    pub verdict: Compatibility,
}

impl CapabilityProbe {
    /// The probe for a file that could not be read as a usable GGUF.
    pub fn unsupported() -> Self {
        Self {
            verdict: Compatibility::Unsupported,
            ..Self::default()
        }
    }

    /// Lift parsed metadata into a probe. A missing streaming key stays
    /// unknown: some families infer streaming from encoder parameters at load
    /// time, so a guess here could be wrong.
    pub fn from_metadata(meta: &GgufMetadata) -> Self {
        let text = |key: &str| meta.get_str(key).map(String::from);
        let architecture = text(KEY_ARCH);
        let verdict = match &architecture {
            Some(name) if KNOWN_ARCHES.contains(&name.as_str()) => Compatibility::Compatible,
            _ => Compatibility::MaybeIncompatible,
        };
        CapabilityProbe {
            verdict,
            architecture,
            display_name: text(KEY_NAME),
            variant: text(KEY_VARIANT),
            languages: meta.get_string_array(KEY_LANGUAGES),
            supports_streaming: meta.get_bool(KEY_STREAMING),
            supports_translation: meta.get_bool(KEY_TRANSLATE),
            supports_language_detect: meta.get_bool(KEY_DETECT),
        }
    }
}

/// Source of capability probes for models already on disk.
pub trait CapabilityProber: Send + Sync {
    fn probe_file(&self, path: &Path) -> CapabilityProbe;
}

/// Prober that parses the GGUF header itself.
pub struct GgufHeaderProber;

impl CapabilityProber for GgufHeaderProber {
    fn probe_file(&self, path: &Path) -> CapabilityProbe {
        load_header(path).map_or_else(
            |_| CapabilityProbe::unsupported(),
            |meta| CapabilityProbe::from_metadata(&meta),
        )
    }
}

const FIRST_READ: u64 = 64 << 10;
const READ_CEILING: u64 = 16 << 20;

/// Parse the header of `path` from a leading slice of the file, widening the
/// slice (never past [`READ_CEILING`]) until the metadata block fits. Tensor
/// data is never read.
fn load_header(path: &Path) -> Result<GgufMetadata, GgufError> {
    let mut file = File::open(path).map_err(|_| GgufError::Malformed("cannot read file"))?;
    let mut window = FIRST_READ;
    loop {
        let mut prefix = Vec::new();
        file.rewind()
            .and_then(|_| (&mut file).take(window).read_to_end(&mut prefix))
            .map_err(|_| GgufError::Malformed("cannot read file"))?;

        let needed = match gguf_meta::parse_header(&prefix, PROBE_KEYS) {
            Err(GgufError::Truncated { needed }) => needed,
            settled => return settled,
        };
        if (prefix.len() as u64) < window {
            return Err(GgufError::Malformed("file shorter than its header"));
        }
        let wider = (needed as u64)
            .max(window.saturating_mul(2))
            .min(READ_CEILING);
        if wider <= window {
            return Err(GgufError::Truncated { needed });
        }
        window = wider;
    }
}

#[cfg(test)]
mod behaviour_tests;
