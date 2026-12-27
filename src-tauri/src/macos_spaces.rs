//! Keeps a floating panel in every Space, full-screen ones included.
//!
//! The panel's collection behavior already asks for that, but the window
//! server can drop it to a single Space while AppKit still reports the
//! setting. Sending the setting again does not bring it back; adding the
//! window to the missing Spaces does. The calls are private, so they are
//! looked up by name and skipped when macOS lacks them.

use std::ffi::{c_void, CString};
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2_app_kit::NSWindow;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

type ConnectionFn = unsafe extern "C" fn() -> i32;
type DisplaySpacesFn = unsafe extern "C" fn(i32) -> *mut NSArray;
type WindowSpacesFn = unsafe extern "C" fn(i32, i32, *const NSArray<NSNumber>) -> *mut NSArray;
type AddFn = unsafe extern "C" fn(i32, *const NSArray<NSNumber>, *const NSArray<NSNumber>);

struct Api {
    connection: ConnectionFn,
    display_spaces: DisplaySpacesFn,
    window_spaces: WindowSpacesFn,
    add: AddFn,
}

/// Every kind of Space, for `CGSCopySpacesForWindows`.
const ALL_SPACES_MASK: i32 = 7;

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        let api = load();
        if api.is_none() {
            log::warn!("Spaces: this macOS lacks the window-server calls");
        }
        api
    })
    .as_ref()
}

fn load() -> Option<Api> {
    let sym = |name: &str| -> Option<*mut c_void> {
        let name = CString::new(name).ok()?;
        // SAFETY: `name` is a valid NUL-terminated string. Null means the
        // symbol is missing.
        let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        (!p.is_null()).then_some(p)
    };
    let connection = sym("CGSMainConnectionID")?;
    let display_spaces = sym("CGSCopyManagedDisplaySpaces")?;
    let window_spaces = sym("CGSCopySpacesForWindows")?;
    let add = sym("CGSAddWindowsToSpaces")?;
    // SAFETY: each symbol was resolved by name and its Rust signature matches
    // the C one: () -> int; (int) -> CFArrayRef; (int, int, CFArrayRef) ->
    // CFArrayRef; (int, CFArrayRef, CFArrayRef) -> void. NSArray is toll-free
    // bridged with CFArray.
    unsafe {
        Some(Api {
            connection: std::mem::transmute::<*mut c_void, ConnectionFn>(connection),
            display_spaces: std::mem::transmute::<*mut c_void, DisplaySpacesFn>(display_spaces),
            window_spaces: std::mem::transmute::<*mut c_void, WindowSpacesFn>(window_spaces),
            add: std::mem::transmute::<*mut c_void, AddFn>(add),
        })
    }
}

/// Adds `window` to the Spaces of its display that it is missing from, and
/// returns how many that was. It never puts a hidden window on screen. Call it
/// on the main thread.
pub(crate) fn join_every_space(window: &NSWindow) -> usize {
    let Some(api) = api() else { return 0 };
    let number = window.windowNumber();
    if number <= 0 {
        return 0;
    }
    let windows = NSArray::from_retained_slice(&[NSNumber::new_isize(number)]);
    // SAFETY: the signatures are checked in `load`, the arrays outlive the
    // calls, and both copy functions return an array the caller owns, or null.
    unsafe {
        let connection = (api.connection)();
        let Some(displays) = Retained::from_raw((api.display_spaces)(connection)) else {
            return 0;
        };
        let Some(joined) = Retained::from_raw((api.window_spaces)(
            connection,
            ALL_SPACES_MASK,
            Retained::as_ptr(&windows),
        )) else {
            return 0;
        };
        let missing = missing_spaces(&spaces_by_display(&displays), &numbers(&joined));
        if missing.is_empty() {
            return 0;
        }
        let ids: Vec<_> = missing.iter().map(|id| NSNumber::new_u64(*id)).collect();
        let spaces = NSArray::from_retained_slice(&ids);
        (api.add)(
            connection,
            Retained::as_ptr(&windows),
            Retained::as_ptr(&spaces),
        );
        missing.len()
    }
}

/// The Spaces a window should be added to: the rest of each display it already
/// has a Space on. Another display's Spaces are left alone, since the window is
/// not on that screen.
fn missing_spaces(displays: &[Vec<u64>], joined: &[u64]) -> Vec<u64> {
    displays
        .iter()
        .filter(|spaces| spaces.iter().any(|id| joined.contains(id)))
        .flatten()
        .filter(|id| !joined.contains(id))
        .copied()
        .collect()
}

fn numbers(array: &NSArray) -> Vec<u64> {
    array
        .iter()
        .filter_map(|n| n.downcast_ref::<NSNumber>().map(|n| n.as_u64()))
        .collect()
}

/// The Space ids of each display, from `CGSCopyManagedDisplaySpaces`.
fn spaces_by_display(displays: &NSArray) -> Vec<Vec<u64>> {
    let (spaces_key, id_key) = (NSString::from_str("Spaces"), NSString::from_str("id64"));
    displays
        .iter()
        .filter_map(|display| {
            let spaces = display
                .downcast_ref::<NSDictionary>()?
                .objectForKey(&spaces_key)?;
            let ids = spaces
                .downcast_ref::<NSArray>()?
                .iter()
                .filter_map(|space| {
                    let id = space
                        .downcast_ref::<NSDictionary>()?
                        .objectForKey(&id_key)?;
                    Some(id.downcast_ref::<NSNumber>()?.as_u64())
                })
                .collect();
            Some(ids)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_left_on_the_desktop_gets_the_full_screen_spaces() {
        assert_eq!(missing_spaces(&[vec![1, 203, 210]], &[1]), vec![203, 210]);
    }

    #[test]
    fn a_window_in_every_space_is_left_alone() {
        assert!(missing_spaces(&[vec![1, 203]], &[203, 1]).is_empty());
    }

    #[test]
    fn spaces_of_another_display_are_left_alone() {
        assert_eq!(missing_spaces(&[vec![1, 203], vec![7, 8]], &[7]), vec![8]);
        assert!(missing_spaces(&[vec![1, 203]], &[]).is_empty());
    }

    #[test]
    fn this_macos_has_the_calls() {
        assert!(load().is_some());
    }

    #[test]
    fn reads_the_window_servers_list() {
        let id = |n: u64| {
            NSDictionary::from_retained_objects(
                &[&*NSString::from_str("id64")],
                &[NSNumber::new_u64(n)],
            )
        };
        let display = NSDictionary::from_retained_objects(
            &[&*NSString::from_str("Spaces")],
            &[NSArray::from_retained_slice(&[id(1), id(203)])],
        );
        let displays = NSArray::from_retained_slice(&[display]);
        // SAFETY: only the element type is forgotten; the array is read alone.
        let displays: Retained<NSArray> = unsafe { Retained::cast_unchecked(displays) };
        assert_eq!(spaces_by_display(&displays), vec![vec![1, 203]]);
    }
}
