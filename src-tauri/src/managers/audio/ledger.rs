//! Bookkeeping for the two things a recording does to the rest of the
//! system: muting output and pausing media. Both only ever undo what they
//! themselves did.

/// Our forced mute. `before` is the system's mute state captured just ahead
/// of it, so a system that was already muted stays muted afterwards.
#[derive(Debug, Default)]
pub struct MuteLedger {
    engaged: bool,
    before: Option<bool>,
}

impl MuteLedger {
    pub fn is_engaged(&self) -> bool {
        self.engaged
    }

    pub fn before(&self) -> Option<bool> {
        self.before
    }

    /// Snapshots the current state through `read`, then mutes through
    /// `apply`. Does nothing, and does not re-snapshot, when already engaged.
    pub fn engage(
        &mut self,
        read: impl FnOnce() -> Option<bool>,
        apply: impl FnOnce(bool),
    ) -> bool {
        if self.engaged {
            return false;
        }
        self.before = read();
        apply(true);
        self.engaged = true;
        true
    }

    /// Hands the remembered prior state to `undo` and disengages. Returns
    /// whether there was anything to undo.
    pub fn release(&mut self, undo: impl FnOnce(Option<bool>)) -> bool {
        if !std::mem::take(&mut self.engaged) {
            return false;
        }
        undo(self.before);
        true
    }
}

/// Our media pause. `session` numbers each request so a slow pause thread
/// that finishes after its recording ended can tell and resume at once.
#[derive(Debug, Default)]
pub struct MediaLedger {
    wanted: bool,
    paused: bool,
    session: u64,
}

impl MediaLedger {
    /// Opens a request; `None` while one is already open.
    pub fn begin(&mut self) -> Option<u64> {
        if self.wanted {
            return None;
        }
        self.wanted = true;
        self.paused = false;
        self.session += 1;
        Some(self.session)
    }

    pub fn is_open(&self) -> bool {
        self.wanted
    }

    /// The pause thread reports that it paused something. True when its
    /// request is still the live one; false means the caller must resume.
    pub fn confirm(&mut self, session: u64) -> bool {
        let live = self.wanted && self.session == session;
        self.paused |= live;
        live
    }

    /// Closes the request. True when something was actually paused and has
    /// to be resumed.
    pub fn close(&mut self) -> bool {
        self.wanted = false;
        std::mem::take(&mut self.paused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn mute_snapshots_once_and_restores_the_snapshot() {
        let log = RefCell::new(Vec::new());
        let mut ledger = MuteLedger::default();
        assert!(ledger.engage(
            || {
                log.borrow_mut().push("read");
                Some(false)
            },
            |m| log.borrow_mut().push(if m { "mute" } else { "unmute" })
        ));
        assert!(!ledger.engage(|| Some(true), |_| log.borrow_mut().push("again")));
        assert_eq!(ledger.before(), Some(false));
        let mut seen = None;
        assert!(ledger.release(|b| seen = Some(b)));
        assert_eq!(seen, Some(Some(false)));
        assert!(!ledger.release(|_| panic!("nothing left to undo")));
        assert_eq!(*log.borrow(), vec!["read", "mute"]);
    }

    #[test]
    fn mute_reads_before_it_mutes() {
        let order = RefCell::new(Vec::new());
        let mut ledger = MuteLedger::default();
        ledger.engage(
            || {
                order.borrow_mut().push("read");
                None
            },
            |_| order.borrow_mut().push("apply"),
        );
        assert_eq!(*order.borrow(), vec!["read", "apply"]);
        assert!(ledger.is_engaged());
    }

    #[test]
    fn media_requests_are_exclusive_and_numbered() {
        let mut media = MediaLedger::default();
        assert_eq!(media.begin(), Some(1));
        assert_eq!(media.begin(), None);
        assert!(media.is_open());
        assert!(!media.close());
        assert_eq!(media.begin(), Some(2));
    }

    #[test]
    fn a_late_pause_from_an_ended_session_is_not_confirmed() {
        let mut media = MediaLedger::default();
        let first = media.begin().unwrap();
        media.close();
        let second = media.begin().unwrap();
        assert!(!media.confirm(first));
        assert!(media.confirm(second));
        assert!(media.close(), "the live pause must be resumed on close");
        assert!(!media.close());
    }

    #[test]
    fn closing_before_the_pause_lands_resumes_nothing_here() {
        let mut media = MediaLedger::default();
        let s = media.begin().unwrap();
        assert!(!media.close());
        assert!(!media.confirm(s));
    }
}
