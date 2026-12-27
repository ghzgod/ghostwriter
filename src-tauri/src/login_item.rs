//! The app's entry under "Open at Login" in macOS System Settings.
//!
//! `SMAppService` can answer "not found" while the app is listed: right after
//! an update has replaced it, or when the entry came from a copy signed with
//! another certificate. Registering then adds a second entry, and macOS shows
//! "Login Item Added" each time. So the list itself is read first, and an app
//! that is in it is never registered again.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSArray, NSBundle, NSString, NSURL};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

// Deprecated, but the only way to read the list without asking the user for
// permission to control System Events.
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    static kLSSharedFileListSessionLoginItems: *const c_void;
    fn LSSharedFileListCreate(
        allocator: *const c_void,
        list_type: *const c_void,
        options: *const c_void,
    ) -> *mut AnyObject;
    fn LSSharedFileListCopySnapshot(
        list: *const AnyObject,
        seed: *mut u32,
    ) -> *mut NSArray<AnyObject>;
    fn LSSharedFileListItemCopyResolvedURL(
        item: *const AnyObject,
        flags: u32,
        error: *mut *mut c_void,
    ) -> *mut NSURL;
    fn LSSharedFileListItemRemove(list: *const AnyObject, item: *const AnyObject) -> i32;
}

/// Neither ask the user anything nor mount a disk to find an entry's app.
const RESOLVE_QUIETLY: u32 = 0b11;

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Leave,
    Register,
    /// Listed already: keep the first entry and take out the rest.
    DropExtras,
    /// Only copies of the app elsewhere are listed: swap them for this one.
    Replace,
    Remove,
}

fn is_missing(status: SMAppServiceStatus) -> bool {
    status == SMAppServiceStatus::NotRegistered || status == SMAppServiceStatus::NotFound
}

/// What to do, given the setting, what macOS says about this copy of the app,
/// and how many entries open this copy (`here`) or another one (`elsewhere`).
/// `asked` is true when the user has just changed the setting.
fn next_step(
    enabled: bool,
    asked: bool,
    status: SMAppServiceStatus,
    here: usize,
    elsewhere: usize,
) -> Step {
    let listed = here + elsewhere > 0;
    if !enabled {
        // At launch, an entry the user added by hand stays, and so does one
        // still waiting to be allowed in System Settings.
        return if asked && (listed || !is_missing(status)) {
            Step::Remove
        } else {
            Step::Leave
        };
    }
    // Switched off in System Settings, which apps are not allowed to override.
    if status == SMAppServiceStatus::RequiresApproval {
        return Step::Leave;
    }
    match (here, elsewhere) {
        (1, 0) => Step::Leave,
        (1.., _) => Step::DropExtras,
        // Registered, but the list is late or couldn't be read.
        (0, _) if !is_missing(status) => Step::Leave,
        (0, 0) => Step::Register,
        (0, _) => Step::Replace,
    }
}

/// The system's side of a refused switch, in the shape of its own errors.
const NOT_ALLOWED: &str = "Login item is turned off in System Settings, General, Login Items";

/// `SMAppService` requires macOS 13. The ServiceManagement framework is linked
/// unconditionally (it has existed since 10.6), so looking up the class doubles
/// as the OS version check: present exactly when the API is usable.
pub fn api_available() -> bool {
    AnyClass::get(c"SMAppService").is_some()
}

/// Whether macOS itself says this app is allowed to open at login.
pub fn is_allowed() -> bool {
    (unsafe { SMAppService::mainAppService().status() }) == SMAppServiceStatus::Enabled
}

/// Whether the app is listed but switched off in System Settings.
pub fn is_turned_off() -> bool {
    (unsafe { SMAppService::mainAppService().status() }) == SMAppServiceStatus::RequiresApproval
}

/// Whether macOS opens the app at login now.
pub fn is_on() -> bool {
    let status = unsafe { SMAppService::mainAppService().status() };
    let own = OwnEntries::read().unwrap_or_default();
    opens_at_login(status, own.here.len() + own.elsewhere.len())
}

fn opens_at_login(status: SMAppServiceStatus, entries: usize) -> bool {
    status == SMAppServiceStatus::Enabled
        || (entries > 0 && status != SMAppServiceStatus::RequiresApproval)
}

/// Make the login items match the setting, with one entry at most. `asked` is
/// true when the user has just changed the setting, false at launch.
pub fn apply(enabled: bool, asked: bool) -> Result<(), String> {
    let service = unsafe { SMAppService::mainAppService() };
    let status = unsafe { service.status() };
    let own = OwnEntries::read().unwrap_or_default();
    let (here, elsewhere) = (own.here.len(), own.elsewhere.len());

    let step = next_step(enabled, asked, status, here, elsewhere);
    // An app listed while macOS says it isn't registered is worth a line too.
    if step != Step::Leave || (enabled && status != SMAppServiceStatus::Enabled) {
        log::info!(
            "Login item: {step:?} (status {}, entries {here} here, {elsewhere} elsewhere)",
            status.0
        );
    }

    let done = match step {
        Step::Leave => Ok(()),
        Step::Register => register(&service),
        Step::DropExtras => {
            own.remove(own.here.iter().skip(1).chain(&own.elsewhere));
            Ok(())
        }
        Step::Replace => {
            own.remove(&own.elsewhere);
            register(&service)
        }
        Step::Remove => {
            let mut result = Ok(());
            if !is_missing(status) {
                if let Err(e) = unsafe { service.unregisterAndReturnError() } {
                    log::warn!("Failed to unregister login item: {e}");
                    result = Err(e.localizedDescription().to_string());
                }
            }
            own.remove(own.here.iter().chain(&own.elsewhere));
            let left = || {
                // One that was listed and can't be looked for isn't known to be gone.
                let unknown = here + elsewhere;
                OwnEntries::read().map_or(unknown, |own| own.here.len() + own.elsewhere.len())
            };
            if result.is_ok() && !empties(left, Duration::from_millis(100)) {
                log::warn!("The login item is still listed after its removal");
                result = Err("The login item could not be removed".to_string());
            }
            result
        }
    };
    // Switched off in System Settings, where only the person can allow it.
    let blocked =
        enabled && asked && unsafe { service.status() } == SMAppServiceStatus::RequiresApproval;
    if done.is_ok() && blocked {
        unsafe { SMAppService::openSystemSettingsLoginItems() };
        return Err(NOT_ALLOWED.to_string());
    }
    done
}

/// Whether nothing is `left` in the list, which can take a moment to follow a
/// removal.
fn empties(mut left: impl FnMut() -> usize, wait: Duration) -> bool {
    for _ in 0..5 {
        if left() == 0 {
            return true;
        }
        std::thread::sleep(wait);
    }
    left() == 0
}

fn register(service: &SMAppService) -> Result<(), String> {
    // Fails in dev, where there is no signed app bundle.
    unsafe { service.registerAndReturnError() }.map_err(|e| {
        log::warn!("Failed to register login item: {e}");
        e.localizedDescription().to_string()
    })
}

/// The entries that open any copy of this app.
#[derive(Default)]
struct OwnEntries {
    list: Option<Retained<AnyObject>>,
    /// Open this very copy, in list order.
    here: Vec<Retained<AnyObject>>,
    /// Open a copy in another place, or one that is gone.
    elsewhere: Vec<Retained<AnyObject>>,
}

impl OwnEntries {
    fn read() -> Option<Self> {
        let main = NSBundle::mainBundle();
        let bundle_id = main.bundleIdentifier()?;
        let own_path = real_path(&main.bundleURL());
        // The copy and create calls hand over a reference, which `from_raw`
        // takes; it gives `None` for null.
        let list = unsafe {
            Retained::from_raw(LSSharedFileListCreate(
                null(),
                kLSSharedFileListSessionLoginItems,
                null(),
            ))
        }?;
        let mut seed = 0;
        let all = unsafe { Retained::from_raw(LSSharedFileListCopySnapshot(&*list, &mut seed)) }?;
        let (here, elsewhere) = all
            .to_vec()
            .into_iter()
            .filter(|item| opens_app(item, &bundle_id))
            .partition(|item| {
                own_path.is_some() && target(item).and_then(|url| real_path(&url)) == own_path
            });
        Some(Self {
            list: Some(list),
            here,
            elsewhere,
        })
    }

    fn remove<'a>(&self, items: impl IntoIterator<Item = &'a Retained<AnyObject>>) {
        let Some(list) = &self.list else { return };
        for item in items {
            let status = unsafe { LSSharedFileListItemRemove(&**list, &**item) };
            // Unregistering has already taken out one of them.
            if status != 0 {
                log::debug!("Login item not removed: {status}");
            }
        }
    }
}

fn real_path(url: &NSURL) -> Option<PathBuf> {
    std::fs::canonicalize(url.path()?.to_string()).ok()
}

/// The app an entry opens; `None` when it is gone.
fn target(item: &AnyObject) -> Option<Retained<NSURL>> {
    unsafe {
        Retained::from_raw(LSSharedFileListItemCopyResolvedURL(
            item,
            RESOLVE_QUIETLY,
            null_mut(),
        ))
    }
}

/// Only the bundle identifier or the path proves an entry is Ghostwriter's. A
/// display name never does: another app can carry the same one.
fn opens_app(item: &AnyObject, bundle_id: &NSString) -> bool {
    target(item)
        .and_then(|url| url.path())
        .is_some_and(|path| is_own_program(Path::new(&path.to_string()), &bundle_id.to_string()))
}

/// The identifier of the app bundle at `app`; `None` when it can't be read.
fn bundle_identifier(app: &Path) -> Option<String> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(app.to_str()?));
    Some(
        NSBundle::bundleWithURL(&url)?
            .bundleIdentifier()?
            .to_string(),
    )
}

/// Whether `path` is this app, or a program inside a copy of it: by the
/// identifier of the bundle around it, or, once that is gone, by the path the
/// app is installed at.
pub fn is_own_program(path: &Path, own_id: &str) -> bool {
    let app = path
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"));
    match app.and_then(bundle_identifier) {
        Some(id) => id == own_id,
        None => {
            let program = "Applications/Ghostwriter.app/Contents/MacOS/ghostwriter";
            path == Path::new("/").join(program)
                || std::env::home_dir().is_some_and(|home| path == home.join(program))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Validates the assumption `api_available` rests on: the
    /// ServiceManagement framework is linked into the binary, so the class
    /// lookup finds `SMAppService` whenever the host is macOS 13+ (which
    /// anything able to build this crate is).
    #[test]
    fn an_entry_that_stays_is_not_taken_for_removed() {
        let mut looks = 0;
        let late = || {
            looks += 1;
            usize::from(looks < 3)
        };
        assert!(empties(late, Duration::ZERO));
        assert!(!empties(|| 1, Duration::ZERO));
    }

    #[test]
    fn sm_app_service_class_resolves() {
        assert!(api_available());
    }

    use SMAppServiceStatus as S;

    /// The setting is on, at launch.
    fn on(status: S, here: usize, elsewhere: usize) -> Step {
        next_step(true, false, status, here, elsewhere)
    }

    #[test]
    fn an_app_already_listed_is_never_registered_again() {
        // Right after an update macOS can say the app isn't registered.
        for status in [S::Enabled, S::NotFound, S::NotRegistered] {
            assert_eq!(on(status, 1, 0), Step::Leave);
            // Duplicates from earlier versions.
            assert_eq!(on(status, 2, 0), Step::DropExtras);
            assert_eq!(on(status, 1, 1), Step::DropExtras);
        }
        // Switching it on by hand changes nothing about that.
        assert_eq!(next_step(true, true, S::NotFound, 1, 0), Step::Leave);
    }

    #[test]
    fn an_unlisted_app_is_registered_once() {
        assert_eq!(on(S::NotFound, 0, 0), Step::Register);
        assert_eq!(on(S::NotRegistered, 0, 0), Step::Register);
        assert_eq!(on(S::NotFound, 0, 1), Step::Replace);
        // The list couldn't be read: trust the service.
        assert_eq!(on(S::Enabled, 0, 0), Step::Leave);
        // Switched off in System Settings.
        assert_eq!(on(S::RequiresApproval, 0, 0), Step::Leave);
        assert_eq!(on(S::RequiresApproval, 2, 0), Step::Leave);
    }

    #[test]
    fn switching_it_off_removes_every_entry() {
        assert_eq!(next_step(false, true, S::Enabled, 1, 0), Step::Remove);
        assert_eq!(next_step(false, true, S::NotFound, 1, 0), Step::Remove);
        assert_eq!(next_step(false, true, S::NotFound, 0, 0), Step::Leave);
        // At launch, one the user added by hand stays.
        assert_eq!(next_step(false, false, S::NotFound, 1, 0), Step::Leave);
        // One that waits to be allowed in System Settings can still be.
        let waiting = next_step(false, false, S::RequiresApproval, 1, 0);
        assert_eq!(waiting, Step::Leave);
        assert_eq!(
            next_step(false, true, S::RequiresApproval, 1, 0),
            Step::Remove
        );
    }

    /// A bundle folder with `id` in its Info.plist, under a fresh directory.
    fn bundle(dir: &Path, name: &str, id: &str) -> PathBuf {
        let app = dir.join(name);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                 <key>CFBundleIdentifier</key><string>{id}</string></dict></plist>"
            ),
        )
        .unwrap();
        app
    }

    #[test]
    fn an_entry_opens_the_app_unless_it_is_switched_off() {
        use SMAppServiceStatus as Status;
        assert!(opens_at_login(Status::Enabled, 0));
        assert!(opens_at_login(Status::NotFound, 1));
        assert!(!opens_at_login(Status::NotRegistered, 0));
        assert!(!opens_at_login(Status::RequiresApproval, 1));
    }

    #[test]
    fn only_the_identifier_or_path_proves_an_entry_is_ours() {
        let dir = tempfile::tempdir().unwrap();
        let own = "app.ghostwriter.desktop";
        let copy = bundle(dir.path(), "Copy.app", own);
        let other = bundle(dir.path(), "Ghostwriter.app", "com.example.other");

        assert!(is_own_program(&copy, own));
        assert!(is_own_program(
            &copy.join("Contents/MacOS/ghostwriter"),
            own
        ));
        // Same name, another app.
        assert!(!is_own_program(&other, own));
        assert!(!is_own_program(
            &other.join("Contents/MacOS/ghostwriter"),
            own
        ));
        // Gone: only the place it was installed at still says so.
        for gone in [
            "/Volumes/x/Ghostwriter.app/Contents/MacOS/ghostwriter",
            "/Volumes/x/Ghostwriter.app",
        ] {
            assert!(!is_own_program(Path::new(gone), own));
        }
        assert!(!is_own_program(
            Path::new("/usr/local/bin/ghostwriter"),
            own
        ));
    }
}
