//! The app's entry under "Open at Login" in macOS System Settings.
//!
//! `SMAppService` only knows the entry that belongs to this exact copy of the
//! app. It reports "not found" for an entry left by a copy signed with another
//! certificate, and registering then adds a second one beside it. So the list
//! itself is read first, and what's in it decides whether to register.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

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
    fn LSSharedFileListItemCopyDisplayName(item: *const AnyObject) -> *mut NSString;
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
    /// Take out every entry the app has, then register once.
    Replace,
    Unregister,
}

/// What to do, given the setting, what macOS says about this copy of the app,
/// and how many entries any copy of it has.
fn next_step(enabled: bool, status: SMAppServiceStatus, entries: usize) -> Step {
    let missing =
        status == SMAppServiceStatus::NotRegistered || status == SMAppServiceStatus::NotFound;
    match (enabled, missing) {
        (true, true) if entries == 0 => Step::Register,
        (true, true) => Step::Replace,
        (true, false) if status == SMAppServiceStatus::Enabled && entries > 1 => Step::Replace,
        // Registered once, or switched off in System Settings, which apps are
        // not allowed to override.
        (true, false) => Step::Leave,
        // An entry the user added by hand stays.
        (false, true) => Step::Leave,
        (false, false) => Step::Unregister,
    }
}

/// `SMAppService` requires macOS 13. The ServiceManagement framework is linked
/// unconditionally (it has existed since 10.6), so looking up the class doubles
/// as the OS version check: present exactly when the API is usable.
pub fn api_available() -> bool {
    AnyClass::get(c"SMAppService").is_some()
}

/// Make the login items match the setting, with one entry at most.
pub fn apply(enabled: bool) {
    let service = unsafe { SMAppService::mainAppService() };
    let status = unsafe { service.status() };
    let entries = OwnEntries::read();
    let count = entries.as_ref().map_or(0, |own| own.items.len());

    let step = next_step(enabled, status, count);
    if step == Step::Leave {
        return;
    }
    log::info!(
        "Login item: {step:?} (status {}, entries {count})",
        status.0
    );

    let registered =
        status != SMAppServiceStatus::NotRegistered && status != SMAppServiceStatus::NotFound;
    if registered {
        if let Err(e) = unsafe { service.unregisterAndReturnError() } {
            log::warn!("Failed to unregister login item: {e}");
        }
    }
    if step == Step::Replace || step == Step::Unregister {
        if let Some(own) = &entries {
            own.remove();
        }
    }
    if step == Step::Replace || step == Step::Register {
        // Fails in dev, where there is no signed app bundle.
        if let Err(e) = unsafe { service.registerAndReturnError() } {
            log::warn!("Failed to register login item: {e}");
        }
    }
}

/// The entries that open any copy of this app.
struct OwnEntries {
    list: Retained<AnyObject>,
    items: Vec<Retained<AnyObject>>,
}

impl OwnEntries {
    fn read() -> Option<Self> {
        let bundle_id = NSBundle::mainBundle().bundleIdentifier()?;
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
        let items = all
            .to_vec()
            .into_iter()
            .filter(|item| opens_app(item, &bundle_id))
            .collect();
        Some(Self { list, items })
    }

    fn remove(&self) {
        for item in &self.items {
            let status = unsafe { LSSharedFileListItemRemove(&*self.list, &**item) };
            // Unregistering has already taken out one of them.
            if status != 0 {
                log::debug!("Login item not removed: {status}");
            }
        }
    }
}

fn opens_app(item: &AnyObject, bundle_id: &NSString) -> bool {
    let url = unsafe {
        Retained::from_raw(LSSharedFileListItemCopyResolvedURL(
            item,
            RESOLVE_QUIETLY,
            null_mut(),
        ))
    };
    if let Some(bundle) = url.and_then(|url| NSBundle::bundleWithURL(&url)) {
        return bundle
            .bundleIdentifier()
            .is_some_and(|id| *id == *bundle_id);
    }
    // Its app is gone, such as a copy opened from a disk image: go by name.
    let name = unsafe { Retained::from_raw(LSSharedFileListItemCopyDisplayName(item)) };
    let own = NSBundle::mainBundle()
        .bundleURL()
        .lastPathComponent()
        .map(|file| file.to_string());
    match (name, own) {
        (Some(name), Some(own)) => {
            name.to_string().trim_end_matches(".app") == own.trim_end_matches(".app")
        }
        _ => false,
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
    fn sm_app_service_class_resolves() {
        assert!(api_available());
    }

    #[test]
    fn an_app_already_listed_never_gets_a_second_entry() {
        use SMAppServiceStatus as S;
        // The normal launch: registered once, nothing to do.
        assert_eq!(next_step(true, S::Enabled, 1), Step::Leave);
        // First time on.
        assert_eq!(next_step(true, S::NotFound, 0), Step::Register);
        assert_eq!(next_step(true, S::NotRegistered, 0), Step::Register);
        // Listed, but macOS doesn't tie the entry to this copy.
        assert_eq!(next_step(true, S::NotFound, 1), Step::Replace);
        assert_eq!(next_step(true, S::NotRegistered, 3), Step::Replace);
        // Duplicates from earlier versions.
        assert_eq!(next_step(true, S::Enabled, 2), Step::Replace);
        // The list couldn't be read: trust the service.
        assert_eq!(next_step(true, S::Enabled, 0), Step::Leave);
        // Switched off in System Settings.
        assert_eq!(next_step(true, S::RequiresApproval, 2), Step::Leave);
    }

    #[test]
    fn switching_it_off_removes_the_entry() {
        use SMAppServiceStatus as S;
        assert_eq!(next_step(false, S::Enabled, 1), Step::Unregister);
        assert_eq!(next_step(false, S::RequiresApproval, 1), Step::Unregister);
        assert_eq!(next_step(false, S::NotFound, 0), Step::Leave);
        assert_eq!(next_step(false, S::NotRegistered, 1), Step::Leave);
    }
}
