//! Every window needs a capability file that names it, or its page gets no IPC:
//! it never receives its events, so it never draws. The Ask When Unsure card
//! shipped that way, and each question it asked stalled a dictation for 30 s.
//! The labels are read from the source, so a window added later is checked too.

use regex::Regex;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// The label of every window built in code, plus any declared in
/// tauri.conf.json. A label held in a constant is read from the constant.
fn window_labels(root: &Path) -> BTreeSet<String> {
    let builder = Regex::new(
        r#"(?:WebviewWindowBuilder|PanelBuilder::<[^>]*>)::new\(\s*[^,]+,\s*("[^"]+"|[A-Za-z_][A-Za-z0-9_:]*)"#,
    )
    .unwrap();
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);

    let mut labels = BTreeSet::new();
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        for found in builder.captures_iter(&text) {
            let arg = &found[1];
            let label = match arg.strip_prefix('"') {
                Some(literal) => literal.trim_end_matches('"').to_string(),
                None => {
                    let name = arg.rsplit("::").next().unwrap();
                    let constant =
                        Regex::new(&format!(r#"const {name}: &str = "([^"]+)""#)).unwrap();
                    match constant.captures(&text) {
                        Some(value) => value[1].to_string(),
                        None => panic!(
                            "{}: window label {arg} is not a literal or a constant in this file",
                            file.display()
                        ),
                    }
                }
            };
            labels.insert(label);
        }
    }

    let conf: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("tauri.conf.json")).unwrap()).unwrap();
    for window in conf["app"]["windows"].as_array().into_iter().flatten() {
        labels.insert(window["label"].as_str().unwrap_or("main").to_string());
    }
    labels
}

fn windows_with_a_capability(root: &Path) -> BTreeSet<String> {
    let mut covered = BTreeSet::new();
    for entry in fs::read_dir(root.join("capabilities")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for window in json["windows"].as_array().into_iter().flatten() {
            covered.insert(window.as_str().unwrap().to_string());
        }
    }
    covered
}

#[test]
fn every_window_has_a_capability() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let labels = window_labels(root);
    // Guards the scan itself: if the builder pattern stops matching, the test
    // would otherwise pass while checking nothing.
    for known in ["main", "recording_overlay", "unsure_question"] {
        assert!(labels.contains(known), "scan missed the {known} window");
    }

    let covered = windows_with_a_capability(root);
    let missing: Vec<_> = labels.difference(&covered).collect();
    assert!(
        missing.is_empty(),
        "no file in src-tauri/capabilities/ lists these windows, so their pages get no IPC: {missing:?}"
    );
}

/// The permissions each window's capability files grant it.
fn permissions_of(root: &Path, window: &str) -> BTreeSet<String> {
    let mut granted = BTreeSet::new();
    for entry in fs::read_dir(root.join("capabilities")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let windows = json["windows"].as_array().into_iter().flatten();
        if !windows.into_iter().any(|name| name == window) {
            continue;
        }
        for permission in json["permissions"].as_array().into_iter().flatten() {
            let id = permission.as_str().or(permission["identifier"].as_str());
            granted.insert(id.unwrap().to_string());
        }
    }
    granted
}

/// No page reads files, the settings store or the global shortcuts itself:
/// the app's own commands do that. Only the main window updates the app,
/// restarts it, opens links or shows file pickers.
#[test]
fn windows_get_only_the_permissions_they_use() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let main_only = ["updater:", "process:", "opener:", "dialog:"];
    for window in window_labels(root) {
        let granted = permissions_of(root, &window);
        assert!(!granted.is_empty(), "found no permissions for {window}");
        for id in granted {
            let nowhere = ["fs:", "store:", "global-shortcut:"];
            assert!(
                !nowhere.iter().any(|plugin| id.starts_with(plugin)),
                "{window} is granted {id}, which no page uses"
            );
            assert!(
                window == "main" || !main_only.iter().any(|plugin| id.starts_with(plugin)),
                "{window} is granted {id}, which only the main window uses"
            );
        }
    }

    let conf: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("tauri.conf.json")).unwrap()).unwrap();
    let security = &conf["app"]["security"];
    assert!(security["csp"].is_string(), "the pages have no CSP");
    assert!(
        security["assetProtocol"].is_null(),
        "pages could read files off the disk through the asset protocol"
    );
}

/// `PanelBuilder` builds an ordinary window, shows it unless told otherwise,
/// and only then turns it into a panel. A window shown once before that is
/// kept off other apps' full-screen Spaces whenever Ghostwriter has a Dock
/// icon, so the Ghost Bar and the Ask When Unsure card went missing there.
/// Every panel has to pass `visible(false)` to its window builder.
#[test]
fn every_panel_is_built_hidden() {
    let builder = Regex::new(r"PanelBuilder::<[^>]*>::new\(").unwrap();
    let hidden = Regex::new(r"\.with_window\(\s*\|(\w+)\|[^;]*?\b\w+\.visible\(false\)").unwrap();
    let mut files = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );

    let mut panels = 0;
    let mut shown = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        for start in builder.find_iter(&text) {
            panels += 1;
            // The builder chain runs to its `.build()`.
            let rest = &text[start.start()..];
            let chain = &rest[..rest.find(".build()").unwrap_or(rest.len())];
            if !hidden.is_match(chain) {
                let line = text[..start.start()].lines().count() + 1;
                shown.push(format!("{}:{line}", file.display()));
            }
        }
    }
    // Guards the scan: the Ghost Bar and the unsure card are both panels.
    assert!(panels >= 2, "scan found {panels} PanelBuilder calls");
    assert!(
        shown.is_empty(),
        "these panels are shown before they are panels; add .visible(false) in .with_window: {shown:?}"
    );
}

/// These pages have a drag region (`data-tauri-drag-region`), which moves the
/// window through a command `core:default` does not include.
#[test]
fn windows_that_can_be_dragged_may_start_a_drag() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for window in ["main", "recording_overlay", "unsure_question"] {
        assert!(
            permissions_of(root, window).contains("core:window:allow-start-dragging"),
            "{window} has a drag region but may not start a drag"
        );
    }
}
