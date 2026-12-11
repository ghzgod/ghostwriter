//! Diagnostics for the in-app "Report a Bug" dialog.
//!
//! The text is shown to the user in full before anything leaves the app, and
//! only goes into the GitHub issue if they tick the box. It never holds what
//! was dictated: log lines pass through [`scrub`], and call sites that could
//! carry transcript text are dropped outright (see [`DROPPED_TARGETS`]).

use crate::managers::transcription::TranscriptionManager;
use crate::notices::{Notice, NoticeCode, NoticeSource};
use crate::settings::{get_settings, CleanupRunsOn};
use regex::{Captures, Regex};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Instant;
use tauri::{AppHandle, Manager};

const MAX_LOG_LINES: usize = 40;
/// A log line can only be this long before it is cut, so one runaway message
/// cannot fill the issue.
const MAX_LINE_CHARS: usize = 300;
const KEPT_URL_HOSTS: [&str; 2] = ["huggingface.co", "github.com"];

/// Log targets whose WARN/ERROR lines are never included: they can carry text
/// the user dictated or a script's own output that scrub cannot recognise.
/// `transcription_hook` logs the error of a user script that was handed the
/// transcript on stdin.
const DROPPED_TARGETS: [&str; 1] = ["transcription_hook"];

static NOTICE_TIMES: Mutex<Vec<(NoticeSource, NoticeCode, Instant)>> = Mutex::new(Vec::new());

/// Called when a notice is raised, so the diagnostics can say how long ago.
pub fn note_raised(notice: &Notice) {
    let mut times = NOTICE_TIMES.lock().unwrap_or_else(PoisonError::into_inner);
    times.retain(|(source, _, _)| *source != notice.source);
    times.push((notice.source, notice.code, Instant::now()));
}

macro_rules! rx {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).expect("valid regex"));
    };
}

rx!(
    URL,
    r"(?i)\b([a-z][a-z0-9+.\-]*)://([^\s/?#]*)([^\s?#]*)(?:[?#][^\s]*)?"
);
rx!(
    EMAIL,
    r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+"
);
rx!(IPV4, r"\b\d{1,3}(?:\.\d{1,3}){3}\b");
rx!(
    IPV6_CANDIDATE,
    r"[0-9A-Fa-f:.]*:[0-9A-Fa-f:.]*:[0-9A-Fa-f:.]*"
);
rx!(LONG_TOKEN, r"[A-Za-z0-9+/_=\-]{24,}");
rx!(QUOTED_DOUBLE, r#""[^"]{13,}""#);
rx!(QUOTED_SINGLE, r"'[^']{13,}'");
rx!(QUOTED_CURLY, "\u{201c}[^\u{201d}]{13,}\u{201d}");
rx!(
    LOG_HEADER,
    r"^\[[^\]]*\]\[[^\]]*\]\[([^\]]*)\]\[(WARN|ERROR)\]"
);

/// The user's home directory and username, for [`scrub`].
fn identity() -> (Option<String>, Option<String>) {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|h| h.len() > 1);
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .or_else(|| {
            home.as_deref()
                .and_then(|h| h.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next())
                .map(str::to_string)
        })
        .filter(|u| !u.is_empty());
    (home, user)
}

/// Removes anything that could identify the user or quote what they said.
pub fn scrub(line: &str) -> String {
    let (home, user) = identity();
    scrub_with(line, home.as_deref(), user.as_deref())
}

fn scrub_with(line: &str, home: Option<&str>, user: Option<&str>) -> String {
    let mut out = line.to_string();

    if let Some(home) = home {
        out = out.replace(home, "~");
        // Windows paths may use either slash.
        out = out.replace(&home.replace('\\', "/"), "~");
    }
    if let Some(user) = user {
        if let Ok(rx) = Regex::new(&format!(r"(?i)\b{}\b", regex::escape(user))) {
            out = rx.replace_all(&out, "<user>").into_owned();
        }
    }

    out = URL
        .replace_all(&out, |caps: &Captures| {
            let scheme = &caps[1];
            let authority = &caps[2];
            let host = authority
                .rsplit('@')
                .next()
                .unwrap_or("")
                .split(':')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let kept = KEPT_URL_HOSTS
                .iter()
                .any(|k| host == *k || host.ends_with(&format!(".{k}")));
            if kept && !authority.contains('@') {
                format!("{scheme}://{authority}{}", &caps[3])
            } else {
                format!("{scheme}://<url>")
            }
        })
        .into_owned();

    out = EMAIL.replace_all(&out, "<email>").into_owned();

    out = IPV4
        .replace_all(&out, |caps: &Captures| {
            let all_octets = caps[0].split('.').all(|o| o.parse::<u8>().is_ok());
            if all_octets {
                "<ip>".to_string()
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();

    out = IPV6_CANDIDATE
        .replace_all(&out, |caps: &Captures| {
            let whole = &caps[0];
            let core = whole.trim_end_matches([':', '.']);
            // A digit rules out Rust paths such as `de::Error`.
            if core.chars().any(|c| c.is_ascii_digit())
                && core.parse::<std::net::Ipv6Addr>().is_ok()
            {
                format!("<ip>{}", &whole[core.len()..])
            } else {
                whole.to_string()
            }
        })
        .into_owned();

    out = LONG_TOKEN
        .replace_all(&out, |caps: &Captures| {
            let token = &caps[0];
            let hex = token.chars().all(|c| c.is_ascii_hexdigit());
            let mixed = token.chars().any(|c| c.is_ascii_uppercase())
                && token.chars().any(|c| c.is_ascii_lowercase())
                && token.chars().any(|c| c.is_ascii_digit())
                && token.matches('/').count() <= 2;
            if hex || mixed {
                "<id>".to_string()
            } else {
                token.to_string()
            }
        })
        .into_owned();

    out = QUOTED_DOUBLE.replace_all(&out, "\"<text>\"").into_owned();
    out = QUOTED_SINGLE.replace_all(&out, "'<text>'").into_owned();
    out = QUOTED_CURLY
        .replace_all(&out, "\u{201c}<text>\u{201d}")
        .into_owned();
    out
}

/// The last WARN/ERROR lines of `log`, scrubbed. Multi-line messages lose
/// their continuation lines: those carry native output that scrub cannot vet.
fn recent_problem_lines(log: &str, limit: usize) -> Vec<String> {
    let mut kept: Vec<String> = log
        .lines()
        .filter_map(|line| {
            let caps = LOG_HEADER.captures(line)?;
            let target = &caps[1];
            if DROPPED_TARGETS.iter().any(|t| target.contains(t)) {
                return None;
            }
            let scrubbed = scrub(line);
            Some(scrubbed.chars().take(MAX_LINE_CHARS).collect::<String>())
        })
        .collect();
    let start = kept.len().saturating_sub(limit);
    kept.split_off(start)
}

/// Everything the report states, as plain strings.
struct Snapshot {
    app_version: String,
    os: String,
    arch: String,
    chip: String,
    accelerator_setting: String,
    backend_in_use: String,
    speech_model: String,
    ghost_edit: String,
    overlay_position: String,
    language: String,
    ui_locale: String,
    notices: Vec<String>,
}

fn file_name_only(id: &str) -> &str {
    id.rsplit(['/', '\\']).next().unwrap_or(id)
}

fn chip_family() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "Apple silicon",
        ("macos", "x86_64") => "Intel",
        (_, "aarch64") => "arm64",
        (_, arch) => arch,
    }
}

fn age(since: Option<Instant>) -> String {
    let Some(since) = since else {
        return "unknown".to_string();
    };
    let secs = since.elapsed().as_secs();
    match secs {
        0..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        _ => format!("{}h ago", secs / 3600),
    }
}

fn render(snap: &Snapshot, log_lines: &[String]) -> String {
    let field = |label: &str, value: &str| format!("{label}: {}\n", scrub(value));
    let mut out = String::new();
    out.push_str(&field("App version", &snap.app_version));
    out.push_str(&field("OS", &snap.os));
    out.push_str(&field("Architecture", &snap.arch));
    out.push_str(&field("Chip family", &snap.chip));
    out.push_str(&field("Accelerator setting", &snap.accelerator_setting));
    out.push_str(&field("Backend in use", &snap.backend_in_use));
    out.push_str(&field("Speech model", &snap.speech_model));
    out.push_str(&field("Proofreading", &snap.ghost_edit));
    out.push_str(&field("Overlay position", &snap.overlay_position));
    out.push_str(&field("Language", &snap.language));
    out.push_str(&field("App locale", &snap.ui_locale));
    if snap.notices.is_empty() {
        out.push_str("Active notices: none\n");
    } else {
        out.push_str(&field("Active notices", &snap.notices.join(", ")));
    }
    out.push_str(&format!(
        "\nRecent warnings and errors ({} of at most {MAX_LOG_LINES}):\n",
        log_lines.len()
    ));
    for line in log_lines {
        out.push_str(&scrub(line));
        out.push('\n');
    }
    out
}

fn snapshot(app: &AppHandle) -> Snapshot {
    let settings = get_settings(app);
    let backend_in_use = app
        .try_state::<Arc<TranscriptionManager>>()
        .and_then(|tm| tm.current_backend())
        .unwrap_or_else(|| "none loaded".to_string());
    let ghost_edit = if !settings.post_process_enabled {
        "off".to_string()
    } else {
        match settings.cleanup_runs_on {
            CleanupRunsOn::BuiltIn => format!(
                "on, model {}",
                settings
                    .cleanup_model_id
                    .as_deref()
                    .map(file_name_only)
                    .unwrap_or("none")
            ),
            CleanupRunsOn::OwnServer | CleanupRunsOn::Provider => "on, service".to_string(),
        }
    };
    let active = crate::notices::get_active_notices(app.state());
    let times = NOTICE_TIMES.lock().unwrap_or_else(PoisonError::into_inner);
    let notices = active
        .iter()
        .map(|n| {
            format!(
                "{:?} ({})",
                n.code,
                age(times
                    .iter()
                    .find(|(source, code, _)| *source == n.source && *code == n.code)
                    .map(|(_, _, at)| *at))
            )
        })
        .collect();
    let model = if settings.selected_model.is_empty() {
        "none".to_string()
    } else {
        file_name_only(&settings.selected_model).to_string()
    };
    Snapshot {
        app_version: app.package_info().version.to_string(),
        os: format!("{} {}", std::env::consts::OS, tauri_plugin_os::version()),
        arch: std::env::consts::ARCH.to_string(),
        chip: chip_family().to_string(),
        accelerator_setting: format!("{:?}", settings.transcribe_accelerator).to_lowercase(),
        backend_in_use,
        speech_model: model,
        ghost_edit,
        overlay_position: format!("{:?}", settings.overlay_position).to_lowercase(),
        language: settings.selected_language.clone(),
        ui_locale: settings.app_language.clone(),
        notices,
    }
}

/// The diagnostics text for the bug report dialog.
#[tauri::command]
#[specta::specta]
pub fn bug_report_diagnostics(app: AppHandle) -> String {
    let log = crate::portable::app_log_dir(&app)
        .ok()
        .and_then(|dir| std::fs::read(dir.join("ghostwriter.log")).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    render(&snapshot(&app), &recent_problem_lines(&log, MAX_LOG_LINES))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(line: &str) -> String {
        scrub_with(line, Some("/Users/sam"), Some("sam"))
    }

    #[test]
    fn home_and_username_are_replaced() {
        assert_eq!(
            s("open /Users/sam/Library/x failed for sam"),
            "open ~/Library/x failed for <user>"
        );
        assert_eq!(
            scrub_with(r"C:\Users\Bob\AppData", Some(r"C:\Users\Bob"), Some("Bob")),
            r"~\AppData"
        );
    }

    #[test]
    fn emails_are_replaced() {
        assert_eq!(s("sent to a.b+c@example.org ok"), "sent to <email> ok");
    }

    #[test]
    fn ipv4_and_ipv6_are_replaced_but_times_and_versions_are_not() {
        assert_eq!(s("peer 172.16.40.9:8080 gone"), "peer <ip>:8080 gone");
        assert_eq!(s("v 999.1.1.1 stays"), "v 999.1.1.1 stays");
        assert_eq!(s("peer fe80::1ff:fe23:4567:890a down"), "peer <ip> down");
        assert_eq!(s("at ::1: refused"), "at <ip>: refused");
        assert_eq!(
            s("[12:00:00][WARN] de::Error"),
            "[12:00:00][WARN] de::Error"
        );
    }

    #[test]
    fn urls_lose_host_and_path_except_two_hosts() {
        assert_eq!(
            s("GET https://api.example.com/v1/chat?key=abc failed"),
            "GET https://<url> failed"
        );
        assert_eq!(
            s("GET http://user:pw@huggingface.co/a/b.gguf failed"),
            "GET http://<url> failed"
        );
        assert_eq!(
            s("GET https://huggingface.co/org/m/resolve/main/f.gguf?download=true&t=1 x"),
            "GET https://huggingface.co/org/m/resolve/main/f.gguf x"
        );
        assert_eq!(
            s("see https://github.com/ghzgod/ghostwriter/issues#top"),
            "see https://github.com/ghzgod/ghostwriter/issues"
        );
        assert_eq!(
            s("https://cdn-lfs.huggingface.co/x?sig=1"),
            "https://cdn-lfs.huggingface.co/x"
        );
    }

    #[test]
    fn long_hex_and_base64_are_replaced() {
        assert_eq!(
            s("sha 0123456789abcdef0123456789abcdef end"),
            "sha <id> end"
        );
        assert_eq!(
            s("key aGVsbG8gd29ybGQgdGhpcyBpcyBhIHRva2Vu1A end"),
            "key <id> end"
        );
        assert_eq!(
            s("model ggml-large-v3-turbo-q5_0-quantized stays"),
            "model ggml-large-v3-turbo-q5_0-quantized stays"
        );
    }

    #[test]
    fn long_quoted_text_is_replaced_but_short_stays() {
        assert_eq!(
            s(r#"typed "hello there my friend how are you" ok"#),
            r#"typed "<text>" ok"#
        );
        assert_eq!(s("typed 'hello there my friend' ok"), "typed '<text>' ok");
        assert_eq!(
            s("typed \u{201c}hello there my friend\u{201d} ok"),
            "typed \u{201c}<text>\u{201d} ok"
        );
        assert_eq!(s(r#"mode "short" ok"#), r#"mode "short" ok"#);
    }

    #[test]
    fn log_filter_keeps_recent_problem_lines_only() {
        let log = "\
[2026-12-05][10:00:00][app::a][INFO] fine
[2026-12-05][10:00:01][app::a][WARN] first
[2026-12-05][10:00:02][app::transcription_hook][ERROR] hook said \"private words go here\"
[2026-12-05][10:00:03][app::b][ERROR] second
native output continuation line
[2026-12-05][10:00:04][app::b][ERROR] third";
        let lines = recent_problem_lines(log, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("second"));
        assert!(lines[1].ends_with("third"));
        let all = recent_problem_lines(log, 40);
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|l| !l.contains("hook said")));
        assert!(all.iter().all(|l| !l.contains("continuation")));
    }

    #[test]
    fn diagnostics_never_contain_the_home_path_or_username() {
        let (home, user) = identity();
        let home = home.unwrap_or_else(|| "/Users/testperson".to_string());
        let user = user.unwrap_or_else(|| "testperson".to_string());
        let snap = Snapshot {
            app_version: "2.0.0".into(),
            os: format!("macos 14 {home}"),
            arch: "aarch64".into(),
            chip: "Apple silicon".into(),
            accelerator_setting: "auto".into(),
            backend_in_use: "Metal".into(),
            speech_model: format!("{home}/models/{user}-model.gguf"),
            ghost_edit: "off".into(),
            overlay_position: "bottom".into(),
            language: "en".into(),
            ui_locale: "en".into(),
            notices: vec![],
        };
        let log = format!(
            "[2026-12-05][10:00:01][app::a][ERROR] cannot read {home}/Library/{user}/x.json"
        );
        let text = render(&snap, &recent_problem_lines(&log, 40));
        assert!(!text.contains(&home), "{text}");
        assert!(!text.contains(&user), "{text}");
        assert!(text.contains("Recent warnings and errors (1 of at most 40)"));
    }
}
