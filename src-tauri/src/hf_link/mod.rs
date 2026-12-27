//! Custom Hugging Face links: the user pastes a repo or file link and
//! Ghostwriter checks it before anything is downloaded. Is it reachable, does it
//! need a token or accepted terms, which files are in it, can this app load
//! them (read from the GGUF header with a Range request), will they fit in this
//! computer's memory, and is there room on the disk.
//!
//! One module serves both kinds of model: speech models and Ghost Edit models.

mod arch;
mod fit;
mod http;
mod quant;
mod url;

pub use fit::Fit;
pub use url::{encode_path, parse_link, ParsedLink};

use crate::managers::gguf_meta::{self, GgufError, GgufMetadata};
use crate::managers::model::ModelManager;
use crate::managers::model_capabilities::{CapabilityProbe, Compatibility, PROBE_KEYS};
use fit::Load;
use http::{HfHttp, ReqwestHttp};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

/// Which list the model is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Speech,
    Cleanup,
}

/// Why a link could not be checked or added. The frontend maps each to text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LinkError {
    /// Not a Hugging Face repo or file link.
    InvalidLink,
    /// A host other than https://huggingface.co.
    UnsupportedHost,
    Network,
    Timeout,
    /// Hugging Face answered with something unexpected.
    BadResponse,
    /// Adding: the repo needs a token or accepted terms first.
    NotAccessible,
    /// Adding: the file is not in the repo.
    NoSuchFile,
    /// Adding: this app cannot load the file.
    Unsupported,
    /// Adding: the model needs more memory than this computer has.
    TooBigForMemory,
    /// Adding: not enough free disk space.
    NotEnoughDisk,
    /// Adding: could not save the model.
    SaveFailed,
    /// Adding: another version of the file is in the list.
    OtherVersionAdded,
}

/// What stands between the user and the download.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LinkStatus {
    /// Reachable; the files are listed.
    Ok,
    NotFound,
    /// A token is needed (none is set).
    NeedsToken,
    /// Gated: the terms must be accepted on Hugging Face with this token's account.
    NeedsTermsAccepted,
    /// Gated with manual approval: access has to be granted by the repo owner.
    AccessPending,
    /// Reachable but holds no model file this app can use.
    NoModels,
}

/// Why a file cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum UnsupportedReason {
    NotGguf,
    /// The model architecture is not one this app can run.
    UnknownArchitecture,
    /// Ghost Edit needs a model with a chat template.
    NoChatTemplate,
    /// One piece of a model split over several files.
    Sharded,
    /// An older file format.
    LegacyFormat,
    /// The file's header could not be read.
    Unreadable,
}

/// One downloadable file in the repo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct LinkCandidate {
    pub filename: String,
    pub size_bytes: u64,
    /// `Q4_K_M`, `Q8_0`, `F16`, read from the file name.
    pub quant: Option<String>,
    pub sha256: Option<String>,
    pub supported: bool,
    pub unsupported_reason: Option<UnsupportedReason>,
    /// `general.architecture`, when the header was read.
    pub architecture: Option<String>,
    /// `general.name`, when the header was read.
    pub model_name: Option<String>,
    pub fit: Fit,
    pub memory_needed: u64,
    pub disk_needed: u64,
    pub disk_ok: bool,
    pub recommended: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct LinkInspection {
    pub status: LinkStatus,
    pub repo_id: String,
    /// The repo page, for opening in the browser.
    pub repo_url: String,
    /// The commit the files were read at.
    pub revision: Option<String>,
    pub gated: bool,
    pub token_set: bool,
    pub candidates: Vec<LinkCandidate>,
    /// The file to preselect: the one the link named, else the recommended one.
    pub selected: Option<String>,
    pub memory_total: u64,
    pub disk_free: u64,
}

/// A model added to its list; its download is started with the id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AddedModel {
    pub kind: LinkKind,
    pub id: String,
}

/// What the check needs to know about this computer.
#[derive(Clone, Copy, Debug)]
pub struct Env {
    pub total_memory: u64,
    pub disk_free: u64,
    pub token_set: bool,
}

const API: &str = "https://huggingface.co/api/models";
const SITE: &str = "https://huggingface.co";
const API_MAX_BYTES: usize = 8 * 1024 * 1024;
const HEADER_START: usize = 2 * 1024 * 1024;
const HEADER_MAX: usize = 32 * 1024 * 1024;
const PROBE_CONCURRENCY: usize = 4;
const MAX_CANDIDATES: usize = 40;
const CHAT_TEMPLATE_KEY: &str = "tokenizer.chat_template";
const CLEANUP_KEYS: &[&str] = &["general.architecture", "general.name", CHAT_TEMPLATE_KEY];

/// A file in the repo as the API lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RawFile {
    filename: String,
    size: u64,
    sha256: Option<String>,
}

/// What the API said about the repo.
#[derive(Debug)]
struct RepoInfo {
    sha: Option<String>,
    gated: bool,
    /// `gated` is `"manual"`.
    manual: bool,
    files: Vec<RawFile>,
}

fn is_gated_value(v: &serde_json::Value) -> (bool, bool) {
    match v {
        serde_json::Value::Bool(b) => (*b, false),
        serde_json::Value::String(s) => (true, s == "manual"),
        _ => (false, false),
    }
}

fn parse_repo_info(body: &[u8]) -> Result<RepoInfo, LinkError> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|_| LinkError::BadResponse)?;
    let (gated, manual) = v.get("gated").map(is_gated_value).unwrap_or((false, false));
    let files = v
        .get("siblings")
        .and_then(|s| s.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|f| {
                    let filename = f.get("rfilename")?.as_str()?.to_string();
                    let lfs = f.get("lfs");
                    let size = f
                        .get("size")
                        .and_then(|s| s.as_u64())
                        .or_else(|| lfs.and_then(|l| l.get("size")).and_then(|s| s.as_u64()))
                        .unwrap_or(0);
                    let sha256 = lfs
                        .and_then(|l| l.get("sha256"))
                        .and_then(|s| s.as_str())
                        .filter(|s| s.len() == 64)
                        .map(str::to_string);
                    Some(RawFile {
                        filename,
                        size,
                        sha256,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(RepoInfo {
        sha: v.get("sha").and_then(|s| s.as_str()).map(str::to_string),
        gated,
        manual,
        files,
    })
}

/// Status for the repo-metadata request when it did not return the repo.
fn api_failure_status(http_status: u16, token_set: bool) -> Result<LinkStatus, LinkError> {
    match http_status {
        // The Hub answers 401 for a repo that is private or does not exist.
        401 if !token_set => Ok(LinkStatus::NeedsToken),
        401 | 404 => Ok(LinkStatus::NotFound),
        403 => Ok(LinkStatus::NeedsTermsAccepted),
        _ => Err(LinkError::BadResponse),
    }
}

/// Status for the file request (HEAD on the file's resolve URL).
fn access_status(
    http_status: u16,
    gated: bool,
    manual: bool,
    token_set: bool,
) -> Result<LinkStatus, LinkError> {
    match http_status {
        200..=399 => Ok(LinkStatus::Ok),
        401 if !token_set => Ok(LinkStatus::NeedsToken),
        401 | 403 if gated && !token_set => Ok(LinkStatus::NeedsToken),
        401 | 403 if gated && manual => Ok(LinkStatus::AccessPending),
        401 | 403 if gated => Ok(LinkStatus::NeedsTermsAccepted),
        401 | 403 | 404 => Ok(LinkStatus::NotFound),
        _ => Err(LinkError::BadResponse),
    }
}

/// Model files in the repo for `kind`, smallest first.
fn list_candidates(files: &[RawFile], kind: LinkKind) -> Vec<RawFile> {
    let mut out: Vec<RawFile> = files
        .iter()
        .filter(|f| {
            let lower = f.filename.to_ascii_lowercase();
            let ext_ok =
                lower.ends_with(".gguf") || (kind == LinkKind::Speech && lower.ends_with(".bin"));
            ext_ok && !lower.contains("mmproj")
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        a.size
            .cmp(&b.size)
            .then_with(|| a.filename.cmp(&b.filename))
    });
    out.truncate(MAX_CANDIDATES);
    out
}

/// `-00001-of-00003` in the name: one piece of a split model.
fn is_sharded(filename: &str) -> bool {
    let Some(at) = filename.find("-of-") else {
        return false;
    };
    let digits = |s: &str| s.len() >= 5 && s.bytes().all(|b| b.is_ascii_digit());
    let before = &filename[..at];
    let after = filename[at + 4..].split('.').next().unwrap_or("");
    before.len() >= 6
        && before.is_char_boundary(before.len() - 6)
        && before[before.len() - 6..].starts_with('-')
        && digits(&before[before.len() - 5..])
        && digits(after)
}

/// What reading a file's header gave.
enum Header {
    Meta(GgufMetadata),
    NotGguf,
    Unreadable,
}

async fn read_header<H: HfHttp>(http: &H, url: &str, keys: &[&str]) -> Header {
    let mut len = HEADER_START;
    loop {
        let reply = match http.get_prefix(url, len).await {
            Ok(r) if (200..300).contains(&r.status) => r,
            _ => return Header::Unreadable,
        };
        match gguf_meta::parse_header(&reply.body, keys) {
            Ok(meta) => return Header::Meta(meta),
            Err(GgufError::NotGguf) => return Header::NotGguf,
            Err(GgufError::Truncated { needed }) => {
                // A short body means the file itself ended inside its header.
                if reply.body.len() < len || len >= HEADER_MAX {
                    return Header::Unreadable;
                }
                len = needed.max(len * 2).min(HEADER_MAX);
            }
            Err(_) => return Header::Unreadable,
        }
    }
}

/// Compatibility of one file, judged from its header.
struct Verdict {
    supported: bool,
    reason: Option<UnsupportedReason>,
    architecture: Option<String>,
    model_name: Option<String>,
    caps: Option<CapabilityProbe>,
}

impl Verdict {
    fn no(reason: UnsupportedReason) -> Self {
        Self {
            supported: false,
            reason: Some(reason),
            architecture: None,
            model_name: None,
            caps: None,
        }
    }
}

fn judge_header(kind: LinkKind, header: Header) -> Verdict {
    let meta = match header {
        Header::Meta(m) => m,
        Header::NotGguf => return Verdict::no(UnsupportedReason::NotGguf),
        Header::Unreadable => return Verdict::no(UnsupportedReason::Unreadable),
    };
    let architecture = meta.get_str("general.architecture").map(str::to_string);
    let model_name = meta.get_str("general.name").map(str::to_string);
    match kind {
        LinkKind::Speech => {
            let caps = CapabilityProbe::from_metadata(&meta);
            let ok = caps.verdict == Compatibility::Compatible;
            Verdict {
                supported: ok,
                reason: (!ok).then_some(UnsupportedReason::UnknownArchitecture),
                architecture,
                model_name,
                caps: ok.then_some(caps),
            }
        }
        LinkKind::Cleanup => {
            let known = architecture
                .as_deref()
                .is_some_and(|a| arch::CLEANUP_ARCHES.contains(&a));
            let template = meta
                .get_str(CHAT_TEMPLATE_KEY)
                .is_some_and(|t| !t.trim().is_empty());
            let reason = if !known {
                Some(UnsupportedReason::UnknownArchitecture)
            } else if !template {
                Some(UnsupportedReason::NoChatTemplate)
            } else {
                None
            };
            Verdict {
                supported: reason.is_none(),
                reason,
                architecture,
                model_name,
                caps: None,
            }
        }
    }
}

/// The file to recommend: for speech Q8_0, then F16; for Ghost Edit Q4_K_M,
/// then Q8_0; else the smallest. Only files that can run here are considered,
/// falling back to the smallest supported one.
fn pick_recommended(cands: &[LinkCandidate], kind: LinkKind) -> Option<usize> {
    let prefs: &[&str] = match kind {
        LinkKind::Speech => &["Q8_0", "F16"],
        LinkKind::Cleanup => &["Q4_K_M", "Q8_0"],
    };
    let usable = |c: &LinkCandidate| {
        c.supported && c.fit != Fit::TooBig && c.disk_ok && !c.filename.is_empty()
    };
    let by_size = |idxs: Vec<usize>| {
        idxs.into_iter()
            .min_by_key(|&i| (cands[i].size_bytes, cands[i].filename.clone()))
    };
    for pref in prefs {
        let hit = by_size(
            (0..cands.len())
                .filter(|&i| usable(&cands[i]) && cands[i].quant.as_deref() == Some(pref))
                .collect(),
        );
        if hit.is_some() {
            return hit;
        }
    }
    by_size((0..cands.len()).filter(|&i| usable(&cands[i])).collect())
        .or_else(|| by_size((0..cands.len()).filter(|&i| cands[i].supported).collect()))
}

/// The internals the add step needs on top of what the UI sees.
struct Inspected {
    out: LinkInspection,
    caps: HashMap<String, CapabilityProbe>,
}

fn api_url(link: &ParsedLink) -> String {
    match &link.revision {
        Some(rev) => format!(
            "{API}/{}/revision/{}?blobs=true",
            link.repo_id,
            url::percent_encode(rev)
        ),
        None => format!("{API}/{}?blobs=true", link.repo_id),
    }
}

fn resolve_url(repo_id: &str, revision: &str, file: &str) -> String {
    format!(
        "{SITE}/{repo_id}/resolve/{}/{}",
        url::percent_encode(revision),
        url::encode_path(file)
    )
}

fn base_inspection(link: &ParsedLink, status: LinkStatus, env: &Env) -> LinkInspection {
    LinkInspection {
        status,
        repo_id: link.repo_id.clone(),
        repo_url: format!("{SITE}/{}", link.repo_id),
        revision: None,
        gated: false,
        token_set: env.token_set,
        candidates: Vec::new(),
        selected: None,
        memory_total: env.total_memory,
        disk_free: env.disk_free,
    }
}

/// Check a link. `only` limits the header reads to one file (the add step).
async fn inspect_inner<H: HfHttp>(
    http: &H,
    link: &ParsedLink,
    kind: LinkKind,
    env: &Env,
    only: Option<&str>,
) -> Result<Inspected, LinkError> {
    let mut out = base_inspection(link, LinkStatus::Ok, env);
    let none = |out: LinkInspection| Inspected {
        out,
        caps: HashMap::new(),
    };

    let reply = http.get(&api_url(link), API_MAX_BYTES).await?;
    if !(200..300).contains(&reply.status) {
        out.status = api_failure_status(reply.status, env.token_set)?;
        return Ok(none(out));
    }
    let info = parse_repo_info(&reply.body)?;
    out.gated = info.gated;
    out.revision = info.sha.clone();

    let mut raw = list_candidates(&info.files, kind);
    if let Some(only) = only {
        raw.retain(|f| f.filename == only);
    }
    if raw.is_empty() {
        out.status = LinkStatus::NoModels;
        return Ok(none(out));
    }
    let Some(revision) = info.sha.clone().or_else(|| link.revision.clone()) else {
        return Err(LinkError::BadResponse);
    };

    // Reachability: HEAD the file the link names, else the smallest one.
    let check = link
        .file
        .as_ref()
        .and_then(|f| raw.iter().find(|r| &r.filename == f))
        .unwrap_or(&raw[0]);
    let head = http
        .head(&resolve_url(&link.repo_id, &revision, &check.filename))
        .await?;
    out.status = access_status(head.status, info.gated, info.manual, env.token_set)?;
    if out.status != LinkStatus::Ok {
        return Ok(none(out));
    }

    let keys: &[&str] = match kind {
        LinkKind::Speech => PROBE_KEYS,
        LinkKind::Cleanup => CLEANUP_KEYS,
    };
    let load = match kind {
        LinkKind::Speech => Load::Speech,
        LinkKind::Cleanup => Load::Cleanup,
    };
    let mut verdicts: Vec<Verdict> = Vec::with_capacity(raw.len());
    for chunk in raw.chunks(PROBE_CONCURRENCY) {
        let mut probes = Vec::with_capacity(chunk.len());
        for f in chunk {
            let url = resolve_url(&link.repo_id, &revision, &f.filename);
            let lower = f.filename.to_ascii_lowercase();
            let sharded = is_sharded(&f.filename);
            probes.push(async move {
                if lower.ends_with(".bin") {
                    Verdict::no(UnsupportedReason::LegacyFormat)
                } else if sharded {
                    Verdict::no(UnsupportedReason::Sharded)
                } else {
                    judge_header(kind, read_header(http, &url, keys).await)
                }
            });
        }
        verdicts.extend(futures_util::future::join_all(probes).await);
    }

    let mut caps = HashMap::new();
    let mut candidates = Vec::with_capacity(raw.len());
    for (file, verdict) in raw.iter().zip(verdicts) {
        let needed = fit::memory_needed(load, file.size);
        if let Some(c) = verdict.caps {
            caps.insert(file.filename.clone(), c);
        }
        candidates.push(LinkCandidate {
            filename: file.filename.clone(),
            size_bytes: file.size,
            quant: quant::parse_quant(&file.filename),
            sha256: file.sha256.clone(),
            supported: verdict.supported,
            unsupported_reason: verdict.reason,
            architecture: verdict.architecture,
            model_name: verdict.model_name,
            fit: fit::judge_fit(needed, env.total_memory),
            memory_needed: needed,
            disk_needed: fit::disk_needed(file.size),
            disk_ok: env.disk_free == 0 || fit::disk_enough(file.size, env.disk_free),
            recommended: false,
        });
    }
    let recommended = pick_recommended(&candidates, kind);
    if let Some(i) = recommended {
        candidates[i].recommended = true;
    }
    out.selected = link
        .file
        .as_ref()
        .filter(|f| candidates.iter().any(|c| &c.filename == *f))
        .cloned()
        .or_else(|| recommended.map(|i| candidates[i].filename.clone()));
    out.revision = Some(revision);
    out.candidates = candidates;
    Ok(Inspected { out, caps })
}

fn env_for(app: &AppHandle, kind: LinkKind) -> Env {
    let target = target_dir(app, kind);
    Env {
        total_memory: fit::total_memory(),
        disk_free: fit::free_disk_space(&target),
        token_set: crate::hf_auth::saved_token(app).is_some(),
    }
}

/// The folder a download of this kind is written to.
fn target_dir(app: &AppHandle, kind: LinkKind) -> PathBuf {
    match kind {
        LinkKind::Speech => crate::managers::model::active_hf_cache_dir(),
        LinkKind::Cleanup => app
            .state::<Arc<crate::cleanup::CleanupManager>>()
            .models_dir()
            .to_path_buf(),
    }
}

/// Check a pasted Hugging Face link for a speech or Ghost Edit model.
#[tauri::command]
#[specta::specta]
pub async fn inspect_hf_link(
    app: AppHandle,
    url: String,
    kind: LinkKind,
) -> Result<LinkInspection, LinkError> {
    let link = parse_link(&url)?;
    let env = env_for(&app, kind);
    let http = ReqwestHttp::new(crate::hf_auth::saved_token(&app))?;
    Ok(inspect_inner(&http, &link, kind, &env, None).await?.out)
}

/// Check the link again, then add the chosen file to its list. The caller
/// starts the download with the returned id.
#[tauri::command]
#[specta::specta]
pub async fn add_hf_link_model(
    app: AppHandle,
    models: State<'_, Arc<ModelManager>>,
    url: String,
    file: String,
    revision: Option<String>,
    kind: LinkKind,
) -> Result<AddedModel, LinkError> {
    let mut link = parse_link(&url)?;
    link.file = Some(file.clone());
    if revision.is_some() {
        link.revision = revision;
    }
    let env = env_for(&app, kind);
    let http = ReqwestHttp::new(crate::hf_auth::saved_token(&app))?;
    let inspected = inspect_inner(&http, &link, kind, &env, Some(&file)).await?;
    let out = &inspected.out;
    if out.status != LinkStatus::Ok {
        return Err(LinkError::NotAccessible);
    }
    let cand = out
        .candidates
        .iter()
        .find(|c| c.filename == file)
        .ok_or(LinkError::NoSuchFile)?;
    if !cand.supported {
        return Err(LinkError::Unsupported);
    }
    if cand.fit == Fit::TooBig {
        return Err(LinkError::TooBigForMemory);
    }
    if !cand.disk_ok {
        return Err(LinkError::NotEnoughDisk);
    }
    let commit = out.revision.clone().ok_or(LinkError::BadResponse)?;

    let id = match kind {
        LinkKind::Speech => {
            let caps = inspected
                .caps
                .get(&file)
                .cloned()
                .ok_or(LinkError::Unsupported)?;
            let models = Arc::clone(&models);
            let (repo, size, sha256) = (out.repo_id.clone(), cand.size_bytes, cand.sha256.clone());
            tauri::async_runtime::spawn_blocking(move || {
                models.register_hf_link_model(&repo, &commit, &file, size, sha256.as_deref(), &caps)
            })
            .await
            .map_err(|_| LinkError::SaveFailed)?
            .map_err(|_| LinkError::OtherVersionAdded)?
        }
        LinkKind::Cleanup => {
            let custom = crate::cleanup::catalog::CustomCleanupModel::from_link(
                &out.repo_id,
                &commit,
                &file,
                cand.size_bytes,
                cand.sha256.clone(),
                cand.quant.as_deref(),
            );
            let id = custom.id.clone();
            app.state::<Arc<crate::cleanup::CleanupManager>>()
                .add_custom_model(custom)?;
            id
        }
    };
    Ok(AddedModel { kind, id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::Reply;
    use std::future::Future;

    fn raw(name: &str, size: u64) -> RawFile {
        RawFile {
            filename: name.to_string(),
            size,
            sha256: None,
        }
    }

    /// A GGUF header with string-valued metadata (type tag 8).
    fn gguf(kvs: &[(&str, &str)]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&0x4655_4747u32.to_le_bytes());
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&(kvs.len() as u64).to_le_bytes());
        for (k, v) in kvs {
            b.extend_from_slice(&(k.len() as u64).to_le_bytes());
            b.extend_from_slice(k.as_bytes());
            b.extend_from_slice(&8u32.to_le_bytes());
            b.extend_from_slice(&(v.len() as u64).to_le_bytes());
            b.extend_from_slice(v.as_bytes());
        }
        b
    }

    /// Answers by URL substring, like a tiny Hub.
    struct Fake {
        routes: Vec<(&'static str, u16, Vec<u8>)>,
    }

    impl Fake {
        fn find(&self, url: &str) -> Reply {
            self.routes
                .iter()
                .find(|(needle, _, _)| url.contains(needle))
                .map(|(_, status, body)| Reply {
                    status: *status,
                    body: body.clone(),
                })
                .unwrap_or(Reply {
                    status: 404,
                    body: Vec::new(),
                })
        }
    }

    impl HfHttp for Fake {
        fn get(
            &self,
            url: &str,
            _max: usize,
        ) -> impl Future<Output = Result<Reply, LinkError>> + Send {
            let r = self.find(url);
            async move { Ok(r) }
        }
        fn get_prefix(
            &self,
            url: &str,
            len: usize,
        ) -> impl Future<Output = Result<Reply, LinkError>> + Send {
            let mut r = self.find(url);
            // A ranged read of a reachable file answers 206 whatever the HEAD says.
            if r.status == 302 {
                r.status = 206;
            }
            r.body.truncate(len);
            async move { Ok(r) }
        }
        fn head(&self, url: &str) -> impl Future<Output = Result<Reply, LinkError>> + Send {
            let mut r = self.find(url);
            r.body.clear();
            async move { Ok(r) }
        }
    }

    const ENV: Env = Env {
        total_memory: 16 * 1024 * 1024 * 1024,
        disk_free: 100 * 1024 * 1024 * 1024,
        token_set: true,
    };

    fn link(s: &str) -> ParsedLink {
        parse_link(s).unwrap()
    }

    fn repo_json(gated: &str) -> Vec<u8> {
        format!(
            r#"{{"id":"o/r","sha":"abc123","gated":{gated},"siblings":[
            {{"rfilename":"README.md","size":10}},
            {{"rfilename":"m-Q8_0.gguf","size":800000000,"lfs":{{"sha256":"{}","size":800000000}}}},
            {{"rfilename":"m-Q4_K_M.gguf","size":500000000}},
            {{"rfilename":"m-F16.gguf","size":1600000000}},
            {{"rfilename":"mmproj-F16.gguf","size":99}}]}}"#,
            "a".repeat(64)
        )
        .into_bytes()
    }

    // ---------- status mapping ----------

    #[test]
    fn api_failures_map_to_statuses() {
        assert_eq!(api_failure_status(404, true), Ok(LinkStatus::NotFound));
        assert_eq!(api_failure_status(401, false), Ok(LinkStatus::NeedsToken));
        assert_eq!(api_failure_status(401, true), Ok(LinkStatus::NotFound));
        assert_eq!(
            api_failure_status(403, true),
            Ok(LinkStatus::NeedsTermsAccepted)
        );
        assert_eq!(api_failure_status(500, true), Err(LinkError::BadResponse));
        assert_eq!(api_failure_status(429, false), Err(LinkError::BadResponse));
    }

    #[test]
    fn access_maps_to_statuses() {
        for ok in [200, 302, 307] {
            assert_eq!(access_status(ok, true, false, true), Ok(LinkStatus::Ok));
        }
        assert_eq!(
            access_status(401, false, false, false),
            Ok(LinkStatus::NeedsToken)
        );
        assert_eq!(
            access_status(403, true, false, false),
            Ok(LinkStatus::NeedsToken)
        );
        assert_eq!(
            access_status(403, true, false, true),
            Ok(LinkStatus::NeedsTermsAccepted)
        );
        assert_eq!(
            access_status(403, true, true, true),
            Ok(LinkStatus::AccessPending)
        );
        assert_eq!(
            access_status(403, false, false, true),
            Ok(LinkStatus::NotFound)
        );
        assert_eq!(
            access_status(404, false, false, true),
            Ok(LinkStatus::NotFound)
        );
        assert_eq!(
            access_status(502, false, false, true),
            Err(LinkError::BadResponse)
        );
    }

    // ---------- files, shards, gating ----------

    #[test]
    fn candidates_are_ggufs_smallest_first_without_mmproj() {
        let info = parse_repo_info(&repo_json("false")).unwrap();
        let names: Vec<_> = list_candidates(&info.files, LinkKind::Cleanup)
            .into_iter()
            .map(|f| f.filename)
            .collect();
        assert_eq!(names, ["m-Q4_K_M.gguf", "m-Q8_0.gguf", "m-F16.gguf"]);
        assert!(info.files.iter().any(|f| f.sha256.is_some()));
    }

    #[test]
    fn bin_files_only_count_for_speech() {
        let files = [raw("ggml-base.bin", 5), raw("x.gguf", 9)];
        assert_eq!(list_candidates(&files, LinkKind::Speech).len(), 2);
        assert_eq!(list_candidates(&files, LinkKind::Cleanup).len(), 1);
    }

    #[test]
    fn gated_values() {
        assert!(!parse_repo_info(&repo_json("false")).unwrap().gated);
        let auto = parse_repo_info(&repo_json("\"auto\"")).unwrap();
        assert!(auto.gated && !auto.manual);
        let manual = parse_repo_info(&repo_json("\"manual\"")).unwrap();
        assert!(manual.gated && manual.manual);
        assert_eq!(
            parse_repo_info(b"nope").unwrap_err(),
            LinkError::BadResponse
        );
    }

    #[test]
    fn shards_are_detected() {
        assert!(is_sharded("m-00001-of-00003.gguf"));
        assert!(is_sharded("dir/m-Q4_K_M-00002-of-00010.gguf"));
        assert!(!is_sharded("m-Q4_K_M.gguf"));
        assert!(!is_sharded("a-of-b.gguf"));
    }

    // ---------- header judging ----------

    #[test]
    fn speech_header_with_known_architecture_is_supported() {
        let bytes = gguf(&[("general.architecture", "whisper"), ("general.name", "W")]);
        let v = judge_header(
            LinkKind::Speech,
            Header::Meta(gguf_meta::parse_header(&bytes, PROBE_KEYS).unwrap()),
        );
        assert!(v.supported && v.caps.is_some());
        assert_eq!(v.architecture.as_deref(), Some("whisper"));
        assert_eq!(v.model_name.as_deref(), Some("W"));
    }

    #[test]
    fn speech_header_with_an_llm_architecture_is_not() {
        let bytes = gguf(&[("general.architecture", "llama")]);
        let v = judge_header(
            LinkKind::Speech,
            Header::Meta(gguf_meta::parse_header(&bytes, PROBE_KEYS).unwrap()),
        );
        assert!(!v.supported);
        assert_eq!(v.reason, Some(UnsupportedReason::UnknownArchitecture));
    }

    #[test]
    fn cleanup_needs_a_known_architecture_and_a_chat_template() {
        let judge = |kvs: &[(&str, &str)]| {
            let bytes = gguf(kvs);
            judge_header(
                LinkKind::Cleanup,
                Header::Meta(gguf_meta::parse_header(&bytes, CLEANUP_KEYS).unwrap()),
            )
        };
        let ok = judge(&[
            ("general.architecture", "qwen3"),
            ("tokenizer.chat_template", "{{ x }}"),
        ]);
        assert!(ok.supported);
        let bare = judge(&[("general.architecture", "qwen3")]);
        assert_eq!(bare.reason, Some(UnsupportedReason::NoChatTemplate));
        let odd = judge(&[
            ("general.architecture", "whisper"),
            ("tokenizer.chat_template", "x"),
        ]);
        assert_eq!(odd.reason, Some(UnsupportedReason::UnknownArchitecture));
    }

    #[test]
    fn unreadable_and_non_gguf_headers() {
        assert_eq!(
            judge_header(LinkKind::Speech, Header::NotGguf).reason,
            Some(UnsupportedReason::NotGguf)
        );
        assert_eq!(
            judge_header(LinkKind::Cleanup, Header::Unreadable).reason,
            Some(UnsupportedReason::Unreadable)
        );
    }

    // ---------- recommendation ----------

    fn cand(name: &str, size: u64, ok: bool, fit: Fit) -> LinkCandidate {
        LinkCandidate {
            filename: name.to_string(),
            size_bytes: size,
            quant: quant::parse_quant(name),
            sha256: None,
            supported: ok,
            unsupported_reason: None,
            architecture: None,
            model_name: None,
            fit,
            memory_needed: 0,
            disk_needed: 0,
            disk_ok: true,
            recommended: false,
        }
    }

    #[test]
    fn recommends_by_kind_preference() {
        let list = [
            cand("m-Q4_K_M.gguf", 5, true, Fit::Fits),
            cand("m-Q8_0.gguf", 8, true, Fit::Fits),
            cand("m-F16.gguf", 16, true, Fit::Fits),
        ];
        assert_eq!(pick_recommended(&list, LinkKind::Speech), Some(1));
        assert_eq!(pick_recommended(&list, LinkKind::Cleanup), Some(0));
    }

    #[test]
    fn recommendation_skips_unusable_files() {
        let list = [
            cand("m-Q8_0.gguf", 8, true, Fit::TooBig),
            cand("m-F16.gguf", 16, false, Fit::Fits),
            cand("m-Q5_K_M.gguf", 6, true, Fit::Fits),
            cand("m-Q3_K_M.gguf", 4, true, Fit::Tight),
        ];
        // Q8_0 does not fit, F16 is unsupported: the smallest usable one.
        assert_eq!(pick_recommended(&list, LinkKind::Speech), Some(3));
        assert_eq!(pick_recommended(&[], LinkKind::Speech), None);
    }

    // ---------- the whole check, against a fake Hub ----------

    fn hub(gated: &str, head: u16) -> Fake {
        let whisper = gguf(&[("general.architecture", "whisper")]);
        let llm = gguf(&[("general.architecture", "llama")]);
        Fake {
            routes: vec![
                ("/api/models/o/r", 200, repo_json(gated)),
                ("m-Q8_0.gguf", head, whisper.clone()),
                ("m-F16.gguf", head, llm),
                ("m-Q4_K_M.gguf", head, whisper),
            ],
        }
    }

    fn run<F: Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(f)
    }

    #[test]
    fn inspection_lists_candidates_and_preselects_the_recommended_one() {
        let out = run(inspect_inner(
            &hub("false", 302),
            &link("o/r"),
            LinkKind::Speech,
            &ENV,
            None,
        ))
        .unwrap()
        .out;
        assert_eq!(out.status, LinkStatus::Ok);
        assert_eq!(out.revision.as_deref(), Some("abc123"));
        assert_eq!(out.candidates.len(), 3);
        assert_eq!(out.selected.as_deref(), Some("m-Q8_0.gguf"));
        let f16 = out
            .candidates
            .iter()
            .find(|c| c.quant.as_deref() == Some("F16"))
            .unwrap();
        assert!(!f16.supported);
        assert_eq!(
            f16.unsupported_reason,
            Some(UnsupportedReason::UnknownArchitecture)
        );
        let q8 = out.candidates.iter().find(|c| c.recommended).unwrap();
        assert_eq!(q8.filename, "m-Q8_0.gguf");
        assert_eq!(q8.sha256.as_deref(), Some("a".repeat(64).as_str()));
        assert_eq!(q8.fit, Fit::Fits);
        assert!(q8.disk_ok);
    }

    #[test]
    fn a_named_file_is_preselected_even_when_unsupported() {
        let out = run(inspect_inner(
            &hub("false", 302),
            &link("https://huggingface.co/o/r/blob/main/m-F16.gguf"),
            LinkKind::Speech,
            &ENV,
            None,
        ))
        .unwrap()
        .out;
        assert_eq!(out.selected.as_deref(), Some("m-F16.gguf"));
    }

    #[test]
    fn gated_repo_without_accepted_terms_needs_terms() {
        let out = run(inspect_inner(
            &hub("\"auto\"", 403),
            &link("o/r"),
            LinkKind::Speech,
            &ENV,
            None,
        ))
        .unwrap()
        .out;
        assert_eq!(out.status, LinkStatus::NeedsTermsAccepted);
        assert!(out.gated);
        assert_eq!(out.repo_url, "https://huggingface.co/o/r");
        assert!(out.candidates.is_empty());
    }

    #[test]
    fn gated_repo_without_a_token_needs_a_token() {
        let env = Env {
            token_set: false,
            ..ENV
        };
        let out = run(inspect_inner(
            &hub("\"auto\"", 401),
            &link("o/r"),
            LinkKind::Speech,
            &env,
            None,
        ))
        .unwrap()
        .out;
        assert_eq!(out.status, LinkStatus::NeedsToken);
    }

    #[test]
    fn missing_repo_is_not_found() {
        let fake = Fake {
            routes: vec![("/api/models/o/r", 404, Vec::new())],
        };
        let out = run(inspect_inner(
            &fake,
            &link("o/r"),
            LinkKind::Speech,
            &ENV,
            None,
        ))
        .unwrap()
        .out;
        assert_eq!(out.status, LinkStatus::NotFound);
    }

    #[test]
    fn small_memory_and_disk_are_reported_per_file() {
        let env = Env {
            total_memory: 1024 * 1024 * 1024,
            disk_free: 700_000_000,
            token_set: true,
        };
        let out = run(inspect_inner(
            &hub("false", 302),
            &link("o/r"),
            LinkKind::Speech,
            &env,
            None,
        ))
        .unwrap()
        .out;
        let q8 = out
            .candidates
            .iter()
            .find(|c| c.filename == "m-Q8_0.gguf")
            .unwrap();
        // 800 MB * 1.2 + 300 MB is over 90% of 1 GiB; and 880 MB of disk is more than 700 MB.
        assert_eq!(q8.fit, Fit::TooBig);
        assert!(!q8.disk_ok);
        assert_eq!(q8.disk_needed, 880_000_000);
        let q4 = out
            .candidates
            .iter()
            .find(|c| c.filename == "m-Q4_K_M.gguf")
            .unwrap();
        assert!(q4.disk_ok);
        assert_eq!(out.selected.as_deref(), Some("m-Q4_K_M.gguf"));
    }

    #[test]
    fn only_limits_the_header_reads_to_one_file() {
        let out = run(inspect_inner(
            &hub("false", 302),
            &link("o/r"),
            LinkKind::Speech,
            &ENV,
            Some("m-Q4_K_M.gguf"),
        ))
        .unwrap();
        assert_eq!(out.out.candidates.len(), 1);
        assert!(out.caps.contains_key("m-Q4_K_M.gguf"));
    }

    #[test]
    fn a_header_longer_than_the_first_read_is_fetched_again() {
        struct Big(Vec<u8>);
        #[allow(clippy::manual_async_fn)]
        impl HfHttp for Big {
            fn get(
                &self,
                _: &str,
                _: usize,
            ) -> impl Future<Output = Result<Reply, LinkError>> + Send {
                async { Err(LinkError::Network) }
            }
            fn get_prefix(
                &self,
                _: &str,
                len: usize,
            ) -> impl Future<Output = Result<Reply, LinkError>> + Send {
                let body = self.0[..len.min(self.0.len())].to_vec();
                async move { Ok(Reply { status: 206, body }) }
            }
            fn head(&self, _: &str) -> impl Future<Output = Result<Reply, LinkError>> + Send {
                async { Err(LinkError::Network) }
            }
        }
        // Metadata longer than the first read, then the architecture key after it.
        let filler = "x".repeat(HEADER_START + 10);
        let mut bytes = gguf(&[("a.filler", &filler), ("general.architecture", "whisper")]);
        bytes.extend_from_slice(&[0u8; 64]);
        let header = run(read_header(
            &Big(bytes),
            "https://huggingface.co/o/r/f.gguf",
            &["general.architecture"],
        ));
        match header {
            Header::Meta(m) => assert_eq!(m.get_str("general.architecture"), Some("whisper")),
            _ => panic!("header not read"),
        }
    }

    #[test]
    fn a_file_that_is_not_gguf_is_flagged() {
        let fake = Fake {
            routes: vec![("f.gguf", 206, b"<html>not a model</html>".to_vec())],
        };
        let h = run(read_header(&fake, "https://huggingface.co/o/r/f.gguf", &[]));
        assert!(matches!(h, Header::NotGguf));
    }

    #[test]
    fn urls_are_pinned_and_encoded() {
        assert_eq!(
            resolve_url("o/r", "abc", "d/a b.gguf"),
            "https://huggingface.co/o/r/resolve/abc/d/a%20b.gguf"
        );
        assert_eq!(
            api_url(&link("https://huggingface.co/o/r/tree/refs%2Fpr%2F1")),
            "https://huggingface.co/api/models/o/r/revision/refs%2Fpr%2F1?blobs=true"
        );
        assert_eq!(
            api_url(&link("o/r")),
            "https://huggingface.co/api/models/o/r?blobs=true"
        );
    }
}
