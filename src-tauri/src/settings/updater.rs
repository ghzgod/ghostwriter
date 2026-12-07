//! Whether this build may check for and install updates.

use super::schema::AppSettings;
use crate::utils;

/// Packaging of the running binary, as far as Linux updating cares. A binary
/// the bundler never stamped (source, AUR, distro builds) has no kind at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) enum BundleKind {
    AppImage,
    Deb,
    Rpm,
    Other,
}

/// Which helper program an in-place update needs, if any. `None` in the
/// outer option means the build can never update itself.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn required_tool(kind: Option<BundleKind>) -> Option<Option<&'static str>> {
    match kind? {
        BundleKind::AppImage => Some(None),
        BundleKind::Deb => Some(Some("dpkg")),
        BundleKind::Rpm => Some(Some("rpm")),
        BundleKind::Other => None,
    }
}

/// A deb is installed with `dpkg`, an rpm with `rpm`, an AppImage replaces
/// itself. Anything unstamped, or missing its tool, would fail only after a
/// password prompt. Pure, so it can be tested anywhere.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn linux_self_update_possible(
    kind: Option<BundleKind>,
    has_tool: impl Fn(&str) -> bool,
) -> bool {
    required_tool(kind).is_some_and(|tool| tool.is_none_or(&has_tool))
}

#[cfg(target_os = "linux")]
fn self_update_possible() -> bool {
    use std::os::unix::fs::PermissionsExt;

    use tauri::utils::config::BundleType as Stamp;
    let kind = tauri::utils::platform::bundle_type().map(|stamp| match stamp {
        Stamp::Deb => BundleKind::Deb,
        Stamp::Rpm => BundleKind::Rpm,
        Stamp::AppImage => BundleKind::AppImage,
        _ => BundleKind::Other,
    });
    let on_path = |tool: &str| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let fallbacks = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(std::path::PathBuf::from);
        std::env::split_paths(&path)
            .chain(fallbacks)
            .filter_map(|dir| std::fs::metadata(dir.join(tool)).ok())
            .any(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    linux_self_update_possible(kind, on_path)
}

#[cfg(not(target_os = "linux"))]
fn self_update_possible() -> bool {
    true
}

/// True when updating is switched off from outside the settings: the
/// `GHOSTWRITER_DISABLE_UPDATER` variable (set by the Nix package, whose
/// store is read-only) or a build that cannot install its own update. The
/// stored preference is never touched.
pub fn update_checks_forced_disabled() -> bool {
    use std::sync::LazyLock;
    static FORCED: LazyLock<bool> = LazyLock::new(|| {
        let by_env = utils::env_flag_enabled("GHOSTWRITER_DISABLE_UPDATER");
        by_env || !self_update_possible()
    });
    *FORCED
}

/// The updater state to act on: the stored preference unless forced off. Use
/// this instead of reading `update_checks_enabled`, so a forced-off state
/// never ends up in the saved file.
pub fn update_checks_effectively_enabled(settings: &AppSettings) -> bool {
    if update_checks_forced_disabled() {
        return false;
    }
    settings.update_checks_enabled
}
