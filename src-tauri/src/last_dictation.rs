//! What became of the latest dictation, so Paste Last and Copy Last give that
//! dictation or nothing, never an older phrase.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long Paste Last and Copy Last wait for a save that is still running.
pub(crate) const SAVE_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, PartialEq, Eq)]
enum Latest {
    Pending,
    Saved(i64, String),
    NotSaved,
}

struct Dictations {
    next: u64,
    /// In the order they were spoken: the newest settled one and any pending
    /// after it, so a cancelled dictation hands "latest" back.
    by_order: BTreeMap<u64, Latest>,
    /// Corrections of entries whose dictation has not reported its save yet:
    /// History shows an entry a moment before that.
    early: Vec<(i64, String)>,
}

pub(crate) struct Store {
    dictations: Mutex<Dictations>,
    changed: Condvar,
}

pub(crate) static LAST: Store = Store::new();

/// What a replay may use.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Replay {
    Text(String),
    Unavailable,
    StillSaving,
}

impl Store {
    const fn new() -> Self {
        Self {
            dictations: Mutex::new(Dictations {
                next: 0,
                by_order: BTreeMap::new(),
                early: Vec::new(),
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Dictations> {
        self.dictations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// A dictation was spoken and is now the latest.
    pub fn begin(&self, cancelled: impl Fn() -> bool + Send + Sync + 'static) -> Ticket<'_> {
        let mut dictations = self.lock();
        dictations.next += 1;
        let order = dictations.next;
        dictations.by_order.insert(order, Latest::Pending);
        Ticket {
            store: self,
            order,
            cancelled: Box::new(cancelled),
            dispatched: AtomicBool::new(false),
            settled: AtomicBool::new(false),
        }
    }

    /// Where the dictations stand, for [`Store::withdraw_after`].
    pub fn mark(&self) -> u64 {
        self.lock().next
    }

    /// Forgets every dictation begun after `mark`: it was the first half of a
    /// double tap, not something the user dictated.
    pub fn withdraw_after(&self, mark: u64) {
        let mut dictations = self.lock();
        dictations.by_order.retain(|order, _| *order <= mark);
        self.changed.notify_all();
    }

    /// Records how `order` ended; `None` withdraws it.
    fn set(&self, order: u64, state: Option<Latest>) {
        let mut dictations = self.lock();
        match state {
            Some(mut state) => {
                if let Latest::Saved(id, text) = &mut state {
                    if let Some((_, corrected)) =
                        dictations.early.iter().rev().find(|(early, _)| early == id)
                    {
                        text.clone_from(corrected);
                    }
                }
                if let Some(slot) = dictations.by_order.get_mut(&order) {
                    if *slot == Latest::Pending {
                        *slot = state;
                    }
                }
            }
            None => {
                dictations.by_order.remove(&order);
            }
        }
        if !dictations.by_order.values().any(|s| *s == Latest::Pending) {
            dictations.early.clear();
        }
        // Two settled ones are kept: a double tap can still withdraw the newer.
        let oldest_kept = dictations
            .by_order
            .iter()
            .rev()
            .filter(|(_, state)| **state != Latest::Pending)
            .nth(1)
            .map(|(order, _)| *order);
        if let Some(oldest) = oldest_kept {
            dictations.by_order.retain(|order, _| *order >= oldest);
        }
        self.changed.notify_all();
    }

    /// Forget the outgoing text when its row goes away, or all replay
    /// data when saving is turned off, including saves still in flight.
    pub fn invalidate(&self, deleted: Option<i64>) {
        let mut dictations = self.lock();
        for latest in dictations.by_order.values_mut() {
            if deleted.is_none() || matches!(latest, Latest::Saved(id, _) if Some(*id) == deleted) {
                *latest = Latest::NotSaved;
            }
        }
        self.changed.notify_all();
    }

    /// The saved text of `id` changed: a retry or an undone replacement.
    /// Other dictations keep theirs.
    pub fn correct(&self, id: i64, text: &str) {
        let mut dictations = self.lock();
        if dictations.by_order.values().any(|s| *s == Latest::Pending) {
            dictations.early.push((id, text.to_string()));
        }
        for latest in dictations.by_order.values_mut() {
            if let Latest::Saved(saved, cached) = latest {
                if *saved == id {
                    *cached = text.to_string();
                }
            }
        }
    }

    /// The text to replay. `entry` checks the saved row still exists; `newest` the
    /// newest stored one, for a run with no dictation yet.
    pub fn replay(
        &self,
        keeps_dictations: bool,
        wait: Duration,
        entry: impl FnOnce(i64) -> Option<String>,
        newest: impl FnOnce() -> Option<String>,
    ) -> Replay {
        if !keeps_dictations {
            return Replay::Unavailable;
        }
        let latest = {
            let (dictations, _) = self
                .changed
                .wait_timeout_while(self.lock(), wait, |dictations| {
                    dictations.by_order.values().next_back() == Some(&Latest::Pending)
                })
                .unwrap_or_else(PoisonError::into_inner);
            dictations.by_order.values().next_back().cloned()
        };
        let text = match latest {
            Some(Latest::Pending) => return Replay::StillSaving,
            Some(Latest::NotSaved) => None,
            Some(Latest::Saved(id, text)) => entry(id).map(|_| text),
            None => newest(),
        };
        match text {
            Some(text) if !text.trim().is_empty() => Replay::Text(text),
            _ => Replay::Unavailable,
        }
    }
}

/// One dictation's claim to be the latest. Dropped unsettled, it counts as not
/// saved, or is withdrawn if it was cancelled before any text went out.
pub(crate) struct Ticket<'a> {
    store: &'a Store,
    order: u64,
    cancelled: Box<dyn Fn() -> bool + Send + Sync>,
    dispatched: AtomicBool,
    settled: AtomicBool,
}

impl Ticket<'_> {
    pub fn saved(&self, id: i64, text: String) {
        self.settled.store(true, Ordering::SeqCst);
        self.store.set(self.order, Some(Latest::Saved(id, text)));
    }

    /// The text is on its way to the target.
    pub fn dispatched(&self) {
        self.dispatched.store(true, Ordering::SeqCst);
    }

    /// Nothing was dictated after all.
    pub fn withdraw(&self) {
        self.settled.store(true, Ordering::SeqCst);
        self.store.set(self.order, None);
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if self.settled.load(Ordering::SeqCst) {
            return;
        }
        let withdrawn = !self.dispatched.load(Ordering::SeqCst) && (self.cancelled)();
        self.store
            .set(self.order, (!withdrawn).then_some(Latest::NotSaved));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Duration = Duration::from_millis(10);

    fn replay(store: &Store, keeps: bool) -> Replay {
        store.replay(
            keeps,
            NOW,
            |id| (id != 404).then(|| format!("entry {id}")),
            || Some("stored".to_string()),
        )
    }

    fn text(value: &str) -> Replay {
        Replay::Text(value.to_string())
    }

    #[test]
    fn with_no_dictation_yet_the_newest_stored_entry_is_used() {
        let store = Store::new();
        assert_eq!(replay(&store, true), text("stored"));
        assert_eq!(replay(&store, false), Replay::Unavailable);
    }

    #[test]
    fn saved_means_that_entry_and_saving_off_means_nothing() {
        let store = Store::new();
        store.begin(|| false).saved(7, "entry 7".into());
        assert_eq!(replay(&store, true), text("entry 7"));
        assert_eq!(replay(&store, false), Replay::Unavailable);
    }

    #[test]
    fn a_corrected_entry_replays_its_new_text_without_touching_a_newer_one() {
        let store = Store::new();
        store.begin(|| false).saved(1, String::new());
        assert_eq!(replay(&store, true), Replay::Unavailable);
        store.correct(1, "retried");
        assert_eq!(replay(&store, true), text("retried"));
        store.begin(|| false).saved(2, "newer".into());
        store.correct(1, "retried again");
        assert_eq!(replay(&store, true), text("newer"));
    }

    #[test]
    fn a_correction_made_before_the_save_is_reported_still_counts() {
        let store = Store::new();
        let pending = store.begin(|| false);
        store.correct(3, "an older entry");
        store.correct(4, "corrected");
        pending.saved(4, "as heard".into());
        assert_eq!(replay(&store, true), text("corrected"));
        store.begin(|| false).saved(4, "again".into());
        assert_eq!(replay(&store, true), text("again"));
    }

    #[test]
    fn replay_uses_the_outgoing_text_only_while_saving_is_allowed() {
        let store = Store::new();
        store.begin(|| false).saved(7, "edited by hook".into());
        assert_eq!(replay(&store, true), text("edited by hook"));
        store.invalidate(Some(7));
        assert_eq!(replay(&store, true), Replay::Unavailable);
        let pending = store.begin(|| false);
        store.invalidate(None);
        pending.saved(8, "late".into());
        assert_eq!(replay(&store, true), Replay::Unavailable);
    }

    #[test]
    fn a_failed_or_deleted_latest_never_falls_back() {
        let store = Store::new();
        store.begin(|| false).saved(7, "entry 7".into());
        drop(store.begin(|| false));
        assert_eq!(replay(&store, true), Replay::Unavailable);
        store.begin(|| false).saved(404, "entry 404".into());
        assert_eq!(replay(&store, true), Replay::Unavailable);
    }

    #[test]
    fn a_delayed_save_is_waited_for_then_given_up_on() {
        let store = Store::new();
        store.begin(|| false).saved(7, "entry 7".into());
        let pending = store.begin(|| false);
        assert_eq!(replay(&store, true), Replay::StillSaving);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(NOW);
                pending.saved(8, "entry 8".into());
            });
            let got = store.replay(
                true,
                Duration::from_secs(5),
                |id| Some(format!("entry {id}")),
                || None,
            );
            assert_eq!(got, text("entry 8"));
        });
    }

    #[test]
    fn a_cancelled_dictation_hands_latest_back() {
        let store = Store::new();
        store.begin(|| false).saved(7, "entry 7".into());
        drop(store.begin(|| true));
        assert_eq!(replay(&store, true), text("entry 7"));

        // Once its text went out, a cancel no longer takes it back.
        let pasted = store.begin(|| true);
        pasted.dispatched();
        drop(pasted);
        assert_eq!(replay(&store, true), Replay::Unavailable);
    }

    #[test]
    fn the_first_tap_of_a_double_tap_is_forgotten() {
        let store = Store::new();
        store.begin(|| false).saved(7, "entry 7".into());
        let mark = store.mark();
        // It can finish before the second press arrives.
        store.begin(|| false).saved(8, "entry 8".into());
        store.withdraw_after(mark);
        assert_eq!(replay(&store, true), text("entry 7"));
    }

    #[test]
    fn spoken_order_wins_over_save_order_and_the_clock() {
        let store = Store::new();
        let first = store.begin(|| false);
        let second = store.begin(|| false);
        second.saved(2, "entry 2".into());
        first.saved(1, "entry 1".into());
        assert_eq!(replay(&store, true), text("entry 2"));
    }
}
