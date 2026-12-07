//! Turns platform errors into the library's error kinds.

use super::ledger::Ledger;
use crate::backend::{Backend, BackendError, BackendErrorKind};
use crate::{Error, ErrorKind, InputDevice, Permission};

fn where_to_grant() -> &'static str {
    if cfg!(target_os = "windows") {
        "microphone access is denied for desktop apps (Settings > Privacy & security > Microphone: \"Microphone access\", \"Let apps access your microphone\", and \"Let desktop apps access your microphone\" must all be on)"
    } else {
        "microphone access is denied for this app (macOS: System Settings > Privacy & Security > Microphone)"
    }
}

/// Prefixes a permission error's detail with where to grant access.
fn with_access_hint(error: Error) -> Error {
    let hint = where_to_grant();
    let detail = match error.detail() {
        Some(platform) => format!("{hint}: {platform}"),
        None => hint.to_owned(),
    };
    error.with_detail(detail)
}

/// The permission check for platforms that deliver silence when denied.
pub(crate) fn denied_silently(backend: &dyn Backend) -> bool {
    backend.denial_is_silent() && backend.permission_status() == Permission::Denied
}

pub(crate) fn access_denied(ledger: &Ledger) -> Error {
    with_access_hint(ledger.describe(ErrorKind::PermissionDenied))
}

/// How an error kind reads when it comes from opening or listing.
fn kind_at_open(from: BackendErrorKind) -> ErrorKind {
    match from {
        BackendErrorKind::DeviceBusy => ErrorKind::DeviceBusy,
        BackendErrorKind::PermissionDenied => ErrorKind::PermissionDenied,
        BackendErrorKind::DeviceNotAvailable => ErrorKind::DeviceUnavailable,
        _other => ErrorKind::Backend,
    }
}

/// How an error kind reads when it arrives on a running stream.
fn kind_at_runtime(from: BackendErrorKind) -> ErrorKind {
    match from {
        BackendErrorKind::StreamInvalidated | BackendErrorKind::DeviceChanged => {
            ErrorKind::StreamInvalidated
        }
        BackendErrorKind::DeviceNotAvailable => ErrorKind::DeviceLost,
        BackendErrorKind::PermissionDenied => ErrorKind::PermissionDenied,
        _other => ErrorKind::Backend,
    }
}

/// A platform error from enumerating or opening devices.
pub(crate) fn open_error(raw: BackendError, device: Option<&InputDevice>) -> Error {
    let kind = kind_at_open(raw.kind);
    let base = Error::new(kind).with_detail(raw.message.into_owned());
    let base = device.map_or(base.clone(), |d| base.with_device(d.clone()));
    if kind == ErrorKind::PermissionDenied {
        return with_access_hint(base);
    }
    base
}

/// A platform error reported while the stream runs.
pub(crate) fn runtime_error(backend: &dyn Backend, ledger: &Ledger, raw: BackendError) -> Error {
    // WASAPI reports a revoked stream as an unplug; only that is relabelled.
    let unplug_while_denied = |k: ErrorKind| {
        k == ErrorKind::DeviceLost
            && !backend.denial_is_silent()
            && backend.permission_status() == Permission::Denied
    };
    let mut kind = kind_at_runtime(raw.kind);
    if unplug_while_denied(kind) {
        kind = ErrorKind::PermissionDenied;
    }
    let described = ledger.describe(kind).with_detail(raw.message.into_owned());
    match kind {
        ErrorKind::PermissionDenied => with_access_hint(described),
        _ => described,
    }
}
