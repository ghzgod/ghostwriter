#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

/// Whether this process has been granted accessibility access.
pub fn check_accessibility() -> bool {
    // Safety: takes no arguments and only reads the process's trust state.
    unsafe { AXIsProcessTrusted() }
}
