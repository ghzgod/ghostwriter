//! Keeps new work from starting while an update restarts the app, and the
//! restart from starting while work begins.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static HOLD: Hold = Hold::new();

struct Hold {
    held: AtomicBool,
    starting: AtomicUsize,
}

/// Work a restart would lose that does not show as busy elsewhere: a dictation
/// about to record or still being saved, a file being read, a clipboard not
/// yet put back.
pub struct Starting(&'static Hold);

impl Drop for Starting {
    fn drop(&mut self) {
        self.0.starting.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Hold {
    const fn new() -> Self {
        Self {
            held: AtomicBool::new(false),
            starting: AtomicUsize::new(0),
        }
    }

    // Counted before the check, and held before the count is read, so one of
    // the two always sees the other.
    fn start(&'static self) -> Option<Starting> {
        self.starting.fetch_add(1, Ordering::SeqCst);
        let starting = Starting(self);
        (!self.held.load(Ordering::SeqCst)).then_some(starting)
    }

    fn take(&self, busy: impl FnOnce() -> bool) -> bool {
        self.held.store(true, Ordering::SeqCst);
        let free = self.starting.load(Ordering::SeqCst) == 0 && !busy();
        if !free {
            self.held.store(false, Ordering::SeqCst);
        }
        free
    }
}

/// Marks work as starting; `None` while the app is about to restart.
pub fn start() -> Option<Starting> {
    HOLD.start()
}

/// Marks work that is already under way, which no hold turns away.
pub fn work() -> Starting {
    HOLD.starting.fetch_add(1, Ordering::SeqCst);
    Starting(&HOLD)
}

/// Whether such work is going on.
pub fn is_starting() -> bool {
    HOLD.starting.load(Ordering::SeqCst) > 0
}

/// Holds new work back for a restart, unless `busy` or work is starting.
pub fn take(busy: impl FnOnce() -> bool) -> bool {
    HOLD.take(busy)
}

/// Whether the app is about to restart.
pub fn is_held() -> bool {
    HOLD.held.load(Ordering::SeqCst)
}

/// The restart did not happen.
pub fn release() {
    HOLD.held.store(false, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_and_a_restart_never_both_start() {
        static HOLD: Hold = Hold::new();
        let file = HOLD.start().unwrap();
        assert!(!HOLD.take(|| false));
        drop(file);
        assert!(!HOLD.take(|| true));
        assert!(HOLD.take(|| false));
        assert!(HOLD.start().is_none());
        assert_eq!(HOLD.starting.load(Ordering::SeqCst), 0);
    }
}
