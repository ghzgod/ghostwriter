//! Smart power saving: how much of the work a dictation can skimp on, from
//! the user's setting and the computer's power state.
//!
//! Only work that spends energy without making the paste sooner is trimmed:
//! the overlay's repeated preview decodes, the cleanup engine's early warm-up,
//! an idle microphone stream, and AI cleanup of very short dictations.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use super::power::{self, PowerState};
use crate::settings::{CleanupPower, CleanupRunsOn, PowerSaving};

/// At or below this charge, on battery, the saver goes one level further.
const LOW_BATTERY_PERCENT: u8 = 20;

/// A dictation shorter than this many words skips AI cleanup in [`Tier::Low`].
pub const SHORT_DICTATION_WORDS: usize = 15;

/// How much a dictation saves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Nothing is trimmed.
    Full,
    /// Previews are slower and at low priority, the idle microphone closes.
    Battery,
    /// Also: previews slower still, no cleanup warm-up, no AI cleanup of
    /// short dictations.
    Low,
}

impl Tier {
    /// The word for logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Battery => "battery",
            Self::Low => "low",
        }
    }

    /// Any saving at all.
    pub fn saving(self) -> bool {
        self != Self::Full
    }

    fn to_u8(self) -> u8 {
        match self {
            Self::Full => 0,
            Self::Battery => 1,
            Self::Low => 2,
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Battery,
            2 => Self::Low,
            _ => Self::Full,
        }
    }
}

/// The tier for `setting` on a computer in `state`.
pub fn saver_tier(setting: PowerSaving, state: &PowerState) -> Tier {
    let low_battery = state
        .battery_percent
        .is_some_and(|percent| percent <= LOW_BATTERY_PERCENT);
    match setting {
        PowerSaving::Off => Tier::Full,
        PowerSaving::Auto if !state.on_battery => Tier::Full,
        PowerSaving::Auto if state.os_saver || low_battery => Tier::Low,
        PowerSaving::Auto => Tier::Battery,
        // The OS saver counts even when plugged in; a low charge only while
        // it is being used up.
        PowerSaving::Always if state.os_saver || (state.on_battery && low_battery) => Tier::Low,
        PowerSaving::Always => Tier::Battery,
    }
}

/// Whether AI cleanup is skipped for a dictation of `text`. Rule-based cleanup
/// has already run by then and is unaffected.
pub fn skip_ai_cleanup(tier: Tier, text: &str) -> bool {
    tier == Tier::Low && text.split_whitespace().count() < SHORT_DICTATION_WORDS
}

/// The tier of the dictation in flight (or the last one).
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Decides the tier of a dictation that is starting, from the cached power
/// state, and remembers it for the rest of that dictation.
pub fn begin_dictation(setting: PowerSaving) -> Tier {
    let tier = saver_tier(setting, &power::state());
    CURRENT.store(tier.to_u8(), Ordering::Release);
    tier
}

/// The tier the current dictation started with.
pub fn current() -> Tier {
    Tier::from_u8(CURRENT.load(Ordering::Acquire))
}

/// Whether Ghost Edit may run on the power source in `state`. A computer with
/// no battery has nothing to choose, so it always may.
pub fn cleanup_power_allows(setting: CleanupPower, state: &PowerState) -> bool {
    if !state.has_battery() {
        return true;
    }
    match setting {
        CleanupPower::Any => true,
        CleanupPower::PluggedIn => !state.on_battery,
        CleanupPower::Battery => state.on_battery,
    }
}

/// Whether the dictation in flight (or the last one) skips Ghost Edit for its
/// power source.
static CLEANUP_POWER_SKIP: AtomicBool = AtomicBool::new(false);

/// Decides once, from the cached power state, whether a dictation that is
/// starting skips Ghost Edit, and remembers it for the rest of that dictation.
/// Only the built-in engine is affected.
pub fn begin_cleanup_power(setting: CleanupPower, runs_on: CleanupRunsOn) -> bool {
    let skip = runs_on == CleanupRunsOn::BuiltIn
        && setting != CleanupPower::Any
        && !cleanup_power_allows(setting, &power::state());
    CLEANUP_POWER_SKIP.store(skip, Ordering::Release);
    skip
}

/// Whether the current dictation skips Ghost Edit for its power source.
pub fn cleanup_power_skipped() -> bool {
    CLEANUP_POWER_SKIP.load(Ordering::Acquire)
}

/// The tier right now, for work outside a dictation (such as an idle
/// microphone).
pub fn now(setting: PowerSaving) -> Tier {
    saver_tier(setting, &power::state())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(on_battery: bool, percent: Option<u8>, os_saver: bool) -> PowerState {
        PowerState {
            on_battery,
            battery_percent: percent,
            os_saver,
        }
    }

    #[test]
    fn cleanup_power_allows_every_setting_on_every_source() {
        let plugged = state(false, Some(80), false);
        let battery = state(true, Some(80), false);
        let desktop = state(false, None, false);
        let cases = [
            (CleanupPower::Any, true, true, true),
            (CleanupPower::PluggedIn, true, false, true),
            (CleanupPower::Battery, false, true, true),
        ];
        for (setting, on_plugged, on_battery, on_desktop) in cases {
            assert_eq!(cleanup_power_allows(setting, &plugged), on_plugged);
            assert_eq!(cleanup_power_allows(setting, &battery), on_battery);
            assert_eq!(cleanup_power_allows(setting, &desktop), on_desktop);
        }
    }

    #[test]
    fn cleanup_power_treats_a_battery_with_no_reading_as_a_battery() {
        let unplugged = state(true, None, false);
        assert!(!cleanup_power_allows(CleanupPower::PluggedIn, &unplugged));
        assert!(cleanup_power_allows(CleanupPower::Battery, &unplugged));
    }

    #[test]
    fn off_is_always_full() {
        for s in [
            state(false, None, false),
            state(true, Some(50), false),
            state(true, Some(5), true),
            state(false, Some(100), true),
        ] {
            assert_eq!(saver_tier(PowerSaving::Off, &s), Tier::Full);
        }
    }

    #[test]
    fn auto_is_full_when_plugged_in_or_on_a_desktop() {
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(false, None, false)),
            Tier::Full
        );
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(false, Some(10), false)),
            Tier::Full
        );
        // The OS saver alone does not make a plugged-in machine save.
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(false, Some(80), true)),
            Tier::Full
        );
    }

    #[test]
    fn auto_on_battery_is_battery() {
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(true, Some(21), false)),
            Tier::Battery
        );
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(true, None, false)),
            Tier::Battery
        );
    }

    #[test]
    fn auto_on_battery_is_low_at_twenty_percent_or_with_the_os_saver() {
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(true, Some(20), false)),
            Tier::Low
        );
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(true, Some(3), false)),
            Tier::Low
        );
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(true, Some(90), true)),
            Tier::Low
        );
        assert_eq!(
            saver_tier(PowerSaving::Auto, &state(true, None, true)),
            Tier::Low
        );
    }

    #[test]
    fn always_is_at_least_battery() {
        assert_eq!(
            saver_tier(PowerSaving::Always, &state(false, None, false)),
            Tier::Battery
        );
        assert_eq!(
            saver_tier(PowerSaving::Always, &state(false, Some(100), false)),
            Tier::Battery
        );
        assert_eq!(
            saver_tier(PowerSaving::Always, &state(true, Some(60), false)),
            Tier::Battery
        );
    }

    #[test]
    fn always_is_low_with_the_os_saver_even_plugged_in() {
        assert_eq!(
            saver_tier(PowerSaving::Always, &state(false, Some(90), true)),
            Tier::Low
        );
        assert_eq!(
            saver_tier(PowerSaving::Always, &state(false, None, true)),
            Tier::Low
        );
        assert_eq!(
            saver_tier(PowerSaving::Always, &state(true, Some(15), false)),
            Tier::Low
        );
    }

    #[test]
    fn always_plugged_in_with_a_low_charge_is_not_low() {
        assert_eq!(
            saver_tier(PowerSaving::Always, &state(false, Some(10), false)),
            Tier::Battery
        );
    }

    #[test]
    fn short_dictations_skip_ai_cleanup_only_in_the_low_tier() {
        let fourteen =
            "one two three four five six seven eight nine ten eleven twelve thirteen fourteen";
        let fifteen = format!("{fourteen} fifteen");
        assert!(skip_ai_cleanup(Tier::Low, fourteen));
        assert!(!skip_ai_cleanup(Tier::Low, &fifteen));
        assert!(skip_ai_cleanup(Tier::Low, ""));
        assert!(skip_ai_cleanup(Tier::Low, "  hello   there \n"));
        assert!(!skip_ai_cleanup(Tier::Battery, fourteen));
        assert!(!skip_ai_cleanup(Tier::Full, "hi"));
    }

    #[test]
    fn the_current_tier_round_trips() {
        for tier in [Tier::Full, Tier::Battery, Tier::Low] {
            assert_eq!(Tier::from_u8(tier.to_u8()), tier);
        }
        assert_eq!(Tier::from_u8(200), Tier::Full);
        assert!(!Tier::Full.saving());
        assert!(Tier::Battery.saving() && Tier::Low.saving());
    }
}
