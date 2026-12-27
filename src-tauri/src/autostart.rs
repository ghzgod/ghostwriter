//! Launch-at-login (autostart) handling.
//!
//! All platforms apply the setting through tauri-plugin-autostart, except
//! Windows (see `entry::set`) and macOS 13+, where the app registers itself as
//! a login item via `SMAppService`. The plugin's launch agent plist carries no app
//! association, so the System Settings Login Items pane attributes it to the
//! code-signing certificate's developer name instead of the app.
//! `SMAppService` login items are attributed to the app bundle itself and
//! appear under "Open at Login" with the app's name and icon (`login_item.rs`).

use tauri::{AppHandle, Emitter};
#[cfg(not(windows))]
use tauri_plugin_autostart::ManagerExt;

/// Apply the user's autostart preference using the best mechanism for the
/// current platform.
///
/// `asked` is true when the user has just changed the setting, false at launch.
///
/// The system's error comes back so a switch can say it failed. At launch the
/// caller only logs it: the preference is applied again next time.
pub fn apply_autostart(app: &AppHandle, enabled: bool, asked: bool) -> Result<(), String> {
    // Debug builds never touch login items. `tauri dev` runs from a dev app
    // bundle (see scripts/dev-app-runner.sh) whose ad-hoc signature changes on
    // every rebuild, so each launch would register another login item.
    if cfg!(debug_assertions) {
        log::debug!("Debug build, leaving login items alone");
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if crate::login_item::api_available() {
        macos::remove_plugin_launch_agent(app);
        return crate::login_item::apply(enabled, asked);
    }

    #[cfg(not(target_os = "macos"))]
    if !asked && entry::turned_off(app) {
        log::info!("The login entry is turned off in the system, so it stays off");
        return Ok(());
    }

    #[cfg(windows)]
    let result = entry::set(app, enabled);
    #[cfg(not(windows))]
    let result = {
        let manager = app.autolaunch();
        if enabled {
            #[cfg(target_os = "linux")]
            let done = manager
                .enable()
                .map_err(|e| e.to_string())
                .and_then(|()| entry::quote_program(app).map_err(|e| e.to_string()));
            #[cfg(not(target_os = "linux"))]
            let done = manager.enable().map_err(|e| e.to_string());
            done
        } else if matches!(manager.is_enabled(), Ok(false)) {
            // Removing an entry that isn't there fails on some systems.
            Ok(())
        } else {
            manager.disable().map_err(|e| e.to_string())
        }
    };
    result.map_err(|e| {
        log::warn!("Failed to apply autostart setting (enabled={enabled}): {e}");
        e.to_string()
    })
}

/// Saves the switch. Opening at login also opens without a window: one switch,
/// both settings.
pub fn save_choice(app: &AppHandle, on: bool) {
    let changed = crate::settings::update_settings(app, |settings| {
        let changed = settings.autostart_enabled != on || settings.start_hidden != on;
        settings.autostart_enabled = on;
        settings.start_hidden = on;
        changed
    });
    if changed {
        for setting in ["autostart_enabled", "start_hidden"] {
            let _ = app.emit(
                "settings-changed",
                serde_json::json!({ "setting": setting, "value": on }),
            );
        }
    }
}

/// Lets the system settle the switch at launch, and returns whether it did.
/// After the settings were lost, the default is not a choice: the login item
/// stays as it is and the switch follows it.
pub fn adopt_system(app: &AppHandle) -> bool {
    if !crate::settings::file_was_lost(app) {
        return follow_system(app);
    }
    if let Some(on) = current(app) {
        save_choice(app, on);
    }
    true
}

/// Sets the switch to what the system says when the entry was allowed or turned
/// off outside the app, on its startup settings page. Switching it off in the
/// app takes the entry out, so one that is there was allowed since. Returns
/// whether the switch changed.
pub fn follow_system(app: &AppHandle) -> bool {
    let on = crate::settings::get_settings(app).autostart_enabled;
    let other = match on {
        true => turned_off_in_system(app),
        false => allowed_by_system(app),
    };
    if other {
        log::info!(
            "The system's startup settings decide: open at login is now {}",
            !on
        );
        save_choice(app, !on);
    }
    other
}

/// Whether the entry is there but turned off on the system's own page.
fn turned_off_in_system(app: &AppHandle) -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    #[cfg(target_os = "macos")]
    let off = crate::login_item::api_available() && crate::login_item::is_turned_off();
    #[cfg(not(target_os = "macos"))]
    let off = entry::turned_off(app);
    #[cfg(target_os = "macos")]
    let _ = app;
    off
}

fn allowed_by_system(app: &AppHandle) -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    #[cfg(target_os = "macos")]
    if crate::login_item::api_available() {
        return crate::login_item::is_allowed();
    }
    #[cfg(windows)]
    return entry::is_on(app);
    #[cfg(target_os = "linux")]
    if entry::turned_off(app) || entry::is_broken(app) {
        return false;
    }
    #[cfg(not(windows))]
    matches!(app.autolaunch().is_enabled(), Ok(true))
}

/// Whether the app opens at login now, whatever the setting says. `None` where
/// that is unknown, and in debug builds, which never touch login items.
pub fn current(app: &AppHandle) -> Option<bool> {
    if cfg!(debug_assertions) {
        return None;
    }
    #[cfg(target_os = "macos")]
    if crate::login_item::api_available() {
        return Some(crate::login_item::is_on());
    }
    #[cfg(windows)]
    return Some(entry::is_on(app));
    #[cfg(target_os = "linux")]
    if entry::turned_off(app) || entry::is_broken(app) {
        return Some(false);
    }
    #[cfg(not(windows))]
    app.autolaunch()
        .is_enabled()
        .map_err(|e| log::warn!("Could not read the autostart state: {e}"))
        .ok()
}

/// The login entry, where the system can turn it off without removing it.
#[cfg(any(not(target_os = "macos"), test))]
mod entry {
    /// Whether the entry is there but turned off, as a startup settings page
    /// does. The plugin only looks for the file.
    #[cfg(target_os = "linux")]
    pub fn turned_off(app: &tauri::AppHandle) -> bool {
        text(app).is_some_and(|text| is_off(&text))
    }

    /// Whether the entry is there but starts nothing: a full disk leaves an
    /// empty one when it can't be written.
    #[cfg(target_os = "linux")]
    pub fn is_broken(app: &tauri::AppHandle) -> bool {
        let exists = |program: &str| std::path::Path::new(program).exists();
        text(app).is_some_and(|text| !starts_program(&text, exists))
    }

    #[cfg(target_os = "linux")]
    fn file(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
        use tauri::Manager;
        let home = app.path().home_dir().ok()?;
        let name = format!("{}.desktop", app.package_info().name);
        Some(home.join(".config/autostart").join(name))
    }

    #[cfg(target_os = "linux")]
    fn text(app: &tauri::AppHandle) -> Option<String> {
        std::fs::read_to_string(file(app)?).ok()
    }

    /// Writes the program in the entry so that it starts from any folder: the
    /// plugin writes the path as it is, which ends at its first space.
    #[cfg(target_os = "linux")]
    pub fn quote_program(app: &tauri::AppHandle) -> std::io::Result<()> {
        use tauri::Manager;
        let program = match app.env().appimage {
            Some(image) => image.into(),
            None => std::env::current_exe()?,
        };
        let (Some(file), Some(program)) = (file(app), program.to_str().and_then(quoted)) else {
            return Ok(());
        };
        let text = std::fs::read_to_string(&file)?;
        std::fs::write(&file, with_program(&text, &program))
    }

    /// `program` as an `Exec` line needs it, or `None` when it can stand there
    /// as it is.
    #[cfg(any(target_os = "linux", test))]
    fn quoted(program: &str) -> Option<String> {
        let plain = |c: char| c.is_alphanumeric() || "/._-+,:@".contains(c);
        if program.chars().all(plain) {
            return None;
        }
        let mut out = String::from("\"");
        for c in program.chars() {
            match c {
                // Escaped for the command, and that backslash for the file.
                '\\' => out.push_str(r"\\\\"),
                '"' | '`' | '$' => {
                    out.push_str(r"\\");
                    out.push(c);
                }
                '%' => out.push_str("%%"),
                _ => out.push(c),
            }
        }
        out.push('"');
        Some(out)
    }

    /// The entry `text` with `program` as what it starts.
    #[cfg(any(target_os = "linux", test))]
    fn with_program(text: &str, program: &str) -> String {
        text.lines()
            .map(|line| match line.starts_with("Exec=") {
                true => format!("Exec={program}\n"),
                false => format!("{line}\n"),
            })
            .collect()
    }

    /// The program an `Exec` value starts: what is in the quotes, or everything
    /// up to a space.
    #[cfg(any(target_os = "linux", test))]
    fn program(exec: &str) -> String {
        let exec = exec.replace(r"\\", r"\");
        let Some(rest) = exec.strip_prefix('"') else {
            let first = exec.split_whitespace().next();
            return first.unwrap_or_default().replace("%%", "%");
        };
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => out.extend(chars.next()),
                _ => out.push(c),
            }
        }
        out.replace("%%", "%")
    }

    /// The entry in the registry: this user's, or the one for all users that
    /// the plugin wrote when the app ran as an administrator. It leaves that
    /// one in place, without an error, when it may not remove it, so the app
    /// reads and writes the entries itself.
    #[cfg(windows)]
    mod registry {
        use std::io;
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, REG_BINARY};
        use winreg::{RegKey, RegValue};

        const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
        /// Where Task Manager and Settings keep whether an entry is on.
        const APPROVED: &str =
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

        fn roots() -> [RegKey; 2] {
            [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].map(RegKey::predef)
        }

        fn listed(root: &RegKey, name: &str) -> bool {
            root.open_subkey(RUN)
                .and_then(|key| key.get_raw_value(name))
                .is_ok()
        }

        fn on(root: &RegKey, name: &str) -> bool {
            let approved = root
                .open_subkey(APPROVED)
                .and_then(|key| key.get_raw_value(name))
                .map_or(true, |value| super::approved(&value.bytes));
            approved && listed(root, name)
        }

        fn remove(root: &RegKey, name: &str) -> io::Result<()> {
            if !listed(root, name) {
                return Ok(());
            }
            root.open_subkey_with_flags(RUN, KEY_SET_VALUE)?
                .delete_value(name)
        }

        pub fn is_on(name: &str) -> bool {
            roots().iter().any(|root| on(root, name))
        }

        pub fn is_listed(name: &str) -> bool {
            roots().iter().any(|root| listed(root, name))
        }

        pub fn disable(name: &str) -> io::Result<()> {
            roots().iter().try_for_each(|root| remove(root, name))
        }

        pub fn enable(name: &str) -> io::Result<()> {
            let [machine, user] = roots();
            if let Err(e) = remove(&machine, name) {
                log::info!("The login entry for all users stays: {e}");
                // A second one would open the app twice.
                if on(&machine, name) {
                    return remove(&user, name);
                }
            }
            let program = std::env::current_exe()?;
            let (run, _) = user.create_subkey(RUN)?;
            run.set_value(name, &format!("\"{}\"", program.display()))?;
            let approved = RegValue {
                bytes: super::ALLOWED.to_vec(),
                vtype: REG_BINARY,
            };
            match user.open_subkey_with_flags(APPROVED, KEY_SET_VALUE) {
                Ok(key) => key.set_raw_value(name, &approved),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        }
    }

    /// Whether the entry is there but turned off, as Task Manager does.
    #[cfg(windows)]
    pub fn turned_off(app: &tauri::AppHandle) -> bool {
        let name = &app.package_info().name;
        registry::is_listed(name) && !registry::is_on(name)
    }

    #[cfg(windows)]
    pub fn is_on(app: &tauri::AppHandle) -> bool {
        registry::is_on(&app.package_info().name)
    }

    /// Writes the entry or takes it out, for this user and for all users. An
    /// entry that can't be taken out is an error: the app would still open.
    #[cfg(windows)]
    pub fn set(app: &tauri::AppHandle, enabled: bool) -> std::io::Result<()> {
        let name = &app.package_info().name;
        if enabled {
            registry::enable(name)
        } else {
            registry::disable(name)
        }
    }

    /// What Task Manager stores for an entry that is on.
    #[cfg(any(windows, test))]
    const ALLOWED: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    /// Whether such a value says on. Off is an odd first byte, with the time it
    /// was turned off in the last eight.
    #[cfg(any(windows, test))]
    fn approved(value: &[u8]) -> bool {
        value.first().is_none_or(|first| first % 2 == 0)
    }

    /// Whether a desktop entry says not to start at login.
    #[cfg(any(target_os = "linux", test))]
    fn is_off(text: &str) -> bool {
        has(text, |key, value| {
            matches!(
                (key, value),
                ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false")
            )
        })
    }

    /// Whether a desktop entry names a program to start, one that `exists` when
    /// it is given with its path.
    #[cfg(any(target_os = "linux", test))]
    fn starts_program(text: &str, exists: impl Fn(&str) -> bool) -> bool {
        has(text, |key, value| {
            let program = program(value);
            key == "Exec" && !program.is_empty() && (!program.starts_with('/') || exists(&program))
        })
    }

    /// Whether a line of the entry itself, not of one of its actions, is
    /// `wanted`.
    #[cfg(any(target_os = "linux", test))]
    fn has(text: &str, wanted: impl Fn(&str, &str) -> bool) -> bool {
        let mut own_group = false;
        text.lines().map(str::trim).any(|line| {
            if line.starts_with('[') {
                own_group = line == "[Desktop Entry]";
            }
            line.split_once('=')
                .filter(|_| own_group)
                .is_some_and(|(key, value)| wanted(key.trim(), value.trim()))
        })
    }

    #[cfg(test)]
    mod tests {
        use super::{approved, is_off, program, quoted, starts_program, with_program, ALLOWED};

        #[test]
        fn an_entry_that_was_not_written_whole_starts_nothing() {
            let entry = "[Desktop Entry]\nType=Application\nExec=/opt/ghostwriter\n";
            let starts_program = |text: &str| starts_program(text, |_| true);
            assert!(starts_program(entry));
            assert!(!starts_program(""));
            assert!(!starts_program("[Desktop Entry]\nType=Application\nExec="));
            assert!(!starts_program("[Desktop Action x]\nExec=/opt/other\n"));
        }

        #[test]
        fn a_program_in_a_folder_with_spaces_is_quoted_in_the_entry() {
            let path = "/home/user/My Apps/Ghostwriter.AppImage";
            let exists = |program: &str| program == path;
            let entry = format!("[Desktop Entry]\nExec={path} \nTerminal=false");
            // As the plugin writes it.
            assert!(!starts_program(&entry, exists));
            let fixed = with_program(&entry, &quoted(path).unwrap());
            assert_eq!(
                fixed,
                format!("[Desktop Entry]\nExec=\"{path}\"\nTerminal=false\n")
            );
            assert!(starts_program(&fixed, exists));
            assert_eq!(quoted("/usr/bin/ghostwriter"), None);
            assert_eq!(
                program("/usr/bin/ghostwriter --hidden"),
                "/usr/bin/ghostwriter"
            );
            for odd in ["/a $b/c", "/a\"b", "/a`b", "/50% off", r"/a\b", "/café bar"] {
                assert_eq!(program(&quoted(odd).unwrap()), odd);
            }
            assert_eq!(quoted("/a $b").unwrap(), r#""/a \\$b""#);
            assert_eq!(quoted(r"/a\b").unwrap(), r#""/a\\\\b""#);
        }

        #[test]
        fn a_startup_value_says_whether_the_entry_is_on() {
            assert!(approved(&ALLOWED));
            assert!(approved(&[6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
            assert!(!approved(&[3, 0, 0, 0, 9, 8, 7, 6, 5, 4, 3, 1]));
            assert!(!approved(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
            assert!(approved(&[]));
        }

        #[test]
        fn a_desktop_entry_can_be_there_and_off() {
            let entry = "[Desktop Entry]\nType=Application\nName=Ghostwriter\n";
            assert!(!is_off(entry));
            assert!(is_off(&format!("{entry}Hidden=true\n")));
            assert!(is_off(&format!("{entry}X-GNOME-Autostart-enabled = false")));
            assert!(!is_off(&format!("{entry}Hidden=false\n")));
            assert!(!is_off(&format!(
                "{entry}[Desktop Action x]\nHidden=true\n"
            )));
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::{Path, PathBuf};

    use tauri::{AppHandle, Manager};

    /// Remove the launch agent plist that tauri-plugin-autostart (via the
    /// auto-launch crate) wrote on older versions, so login doesn't start the
    /// app twice after migrating to `SMAppService`. Runs on every launch;
    /// missing file is the normal case. A plist of that name that starts
    /// something else stays.
    pub fn remove_plugin_launch_agent(app: &AppHandle) {
        let Ok(home) = app.path().home_dir() else {
            return;
        };
        let own_id = &app.config().identifier;
        let current = std::env::current_exe().ok();
        remove_launch_agent_file(
            &plugin_launch_agent_path(&home, &app.package_info().name),
            |program| {
                Some(program) == current.as_deref()
                    || crate::login_item::is_own_program(program, own_id)
            },
        );
    }

    /// Path of the plist the auto-launch crate writes:
    /// `~/Library/LaunchAgents/{app name}.plist`.
    fn plugin_launch_agent_path(home: &Path, app_name: &str) -> PathBuf {
        home.join("Library")
            .join("LaunchAgents")
            .join(format!("{}.plist", app_name))
    }

    /// The program a launch agent plist starts: `Program`, or the first of
    /// `ProgramArguments`.
    fn launch_agent_program(plist: &[u8]) -> Option<PathBuf> {
        let agent = plist::from_bytes::<plist::Dictionary>(plist).ok()?;
        let program = agent.get("Program").or_else(|| {
            let arguments = agent.get("ProgramArguments")?;
            arguments.as_array()?.first()
        })?;
        program.as_string().map(PathBuf::from)
    }

    fn remove_launch_agent_file(path: &Path, is_own: impl Fn(&Path) -> bool) {
        let ours = std::fs::read(path)
            .ok()
            .and_then(|plist| launch_agent_program(&plist))
            .is_some_and(|program| is_own(&program));
        if !ours {
            if path.exists() {
                log::warn!("Left {path:?}: it can't be shown to start Ghostwriter");
            }
            return;
        }
        match std::fs::remove_file(path) {
            Ok(()) => log::info!("Removed legacy autostart launch agent {:?}", path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log::warn!("Failed to remove legacy launch agent {:?}: {}", path, e),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn launch_agent_path_matches_auto_launch_crate() {
            let path = plugin_launch_agent_path(Path::new("/Users/someone"), "Ghostwriter");
            assert_eq!(
                path,
                Path::new("/Users/someone/Library/LaunchAgents/Ghostwriter.plist")
            );
        }

        fn agent(program: &str) -> String {
            format!(
                "<plist><dict><key>ProgramArguments</key><array><string>{program}</string></array></dict></plist>"
            )
        }

        fn is_own(program: &Path) -> bool {
            crate::login_item::is_own_program(program, "app.ghostwriter.desktop")
        }

        #[test]
        fn removes_our_launch_agent() {
            let dir = tempfile::tempdir().unwrap();
            let plist = dir.path().join("Ghostwriter.plist");
            let program = "/Volumes/x/Ghostwriter.app/Contents/MacOS/ghostwriter";
            std::fs::write(&plist, agent(program)).unwrap();

            remove_launch_agent_file(&plist, |found| found == Path::new(program));
            assert!(!plist.exists());
        }

        #[test]
        fn a_commented_out_program_says_nothing() {
            let program = "/Applications/Ghostwriter.app/Contents/MacOS/ghostwriter";
            let plist = format!("<!-- {} -->{}", agent(program), agent("/opt/other/tool"));
            assert_eq!(
                launch_agent_program(plist.as_bytes()),
                Some(PathBuf::from("/opt/other/tool"))
            );
            assert_eq!(
                launch_agent_program(format!("<!-- {}", agent(program)).as_bytes()),
                None
            );
        }

        #[test]
        fn only_the_agents_own_program_counts() {
            let ours = "/Applications/Ghostwriter.app/Contents/MacOS/ghostwriter";
            let nested = agent("/opt/other/tool").replace(
                "<dict>",
                &format!(
                    "<dict><key>EnvironmentVariables</key><dict>\
                     <key>Program</key><string>{ours}</string></dict>"
                ),
            );
            assert_eq!(
                launch_agent_program(nested.as_bytes()),
                Some(PathBuf::from("/opt/other/tool"))
            );
        }

        #[test]
        fn keeps_a_launch_agent_that_starts_something_else() {
            let dir = tempfile::tempdir().unwrap();
            let plist = dir.path().join("Ghostwriter.plist");
            std::fs::write(&plist, agent("/opt/other/ghostwriter")).unwrap();

            remove_launch_agent_file(&plist, is_own);
            assert!(plist.exists());
        }

        #[test]
        fn missing_launch_agent_is_a_no_op() {
            let dir = tempfile::tempdir().unwrap();
            remove_launch_agent_file(&dir.path().join("Ghostwriter.plist"), is_own);
        }
    }
}
