//! Which microphone the persisted settings ask for, and how that choice
//! becomes a recorder device id.

use log::debug;
use std::fmt::Display;
use std::sync::Mutex;

/// What the settings ask for right now.
#[derive(Debug, PartialEq, Eq)]
pub enum Preference {
    /// Let the recorder pick the system default.
    SystemDefault,
    /// The microphone chosen in settings.
    Chosen(String),
    /// The microphone reserved for a closed laptop lid. Losing it must never
    /// erase the regular choice.
    LidClosed(String),
}

impl Preference {
    /// `probe_lid` only runs when a lid-closed microphone is configured,
    /// because the probe spawns a subprocess.
    pub fn from_settings(
        lid_closed: Option<&str>,
        chosen: Option<&str>,
        probe_lid: impl FnOnce() -> bool,
    ) -> Self {
        if let Some(name) = lid_closed {
            if probe_lid() {
                return Self::LidClosed(name.to_string());
            }
        }
        chosen.map_or(Self::SystemDefault, |n| Self::Chosen(n.to_string()))
    }

    /// The microphone picked for a closed lid, while the lid is closed.
    pub fn lid_choice(&self) -> Option<&str> {
        match self {
            Self::LidClosed(name) => Some(name),
            _ => None,
        }
    }
}

/// What the open stream was asked for, and whether another microphone stands in
/// for it.
#[derive(Debug, Default)]
pub struct StreamUse {
    /// The microphone picked for a closed lid.
    lid_choice: Option<String>,
    /// The microphone asked for that wasn't there, or couldn't be looked for.
    missing: Option<String>,
}

impl StreamUse {
    pub fn new(preference: &Preference) -> Self {
        Self {
            lid_choice: preference.lid_choice().map(str::to_string),
            missing: None,
        }
    }

    pub fn resolved(&mut self, resolution: &Resolution) {
        self.missing = if resolution.device.is_some() {
            None
        } else {
            self.lid_choice
                .clone()
                .or_else(|| resolution.unlisted_choice.clone())
        };
    }

    /// Whether the settings and the lid ask for another device `now`, or for
    /// one that was missing and is `connected` again.
    pub fn outdated(&self, now: &Preference, connected: impl FnOnce(&str) -> bool) -> bool {
        let wanted = match now {
            Preference::SystemDefault => None,
            Preference::Chosen(name) | Preference::LidClosed(name) => Some(name.as_str()),
        };
        now.lid_choice() != self.lid_choice.as_deref()
            || self
                .missing
                .as_deref()
                .is_some_and(|missing| wanted == Some(missing) && connected(missing))
    }
}

/// A named microphone's resolved device id, remembered so on-demand starts
/// skip an enumeration. Keyed by the name, so a settings change misses.
#[derive(Default)]
pub struct DeviceCache {
    slot: Mutex<Option<(String, String)>>,
}

impl DeviceCache {
    pub fn lookup(&self, name: &str) -> Option<String> {
        let slot = self.slot.lock().unwrap();
        slot.as_ref()
            .filter(|(cached, _)| cached == name)
            .map(|(_, id)| id.clone())
    }

    pub fn remember(&self, name: String, id: String) {
        *self.slot.lock().unwrap() = Some((name, id));
    }

    pub fn forget(&self) {
        self.slot.lock().unwrap().take();
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Resolution {
    /// `None` opens the system default.
    pub device: Option<String>,
    /// The id came from the cache and may be stale.
    pub from_cache: bool,
    /// The chosen microphone, but only when enumeration succeeded and it was
    /// not there. A failed enumeration proves nothing.
    pub missing_choice: Option<String>,
    /// The chosen microphone when the list couldn't be read, so whether it is
    /// connected isn't known.
    pub unlisted_choice: Option<String>,
}

impl Resolution {
    fn system_default() -> Self {
        Self {
            device: None,
            from_cache: false,
            missing_choice: None,
            unlisted_choice: None,
        }
    }
}

/// `enumerate` yields `(name, id)` pairs and is only called on a cache miss.
pub fn resolve<E: Display>(
    preference: Preference,
    cache: &DeviceCache,
    enumerate: impl FnOnce() -> Result<Vec<(String, String)>, E>,
) -> Resolution {
    let (name, is_choice) = match preference {
        Preference::SystemDefault => {
            debug!("device resolve: no mic configured -> system default");
            return Resolution::system_default();
        }
        Preference::Chosen(name) => (name, true),
        Preference::LidClosed(name) => (name, false),
    };

    if let Some(id) = cache.lookup(&name) {
        debug!("device resolve: cache hit for '{}'", name);
        return Resolution {
            device: Some(id),
            from_cache: true,
            missing_choice: None,
            unlisted_choice: None,
        };
    }

    let (found, listed) = match enumerate() {
        Ok(devices) => (
            devices
                .into_iter()
                .find(|(listed_name, _)| *listed_name == name)
                .map(|(_, id)| id),
            true,
        ),
        Err(e) => {
            debug!("Failed to list devices, using default: {}", e);
            (None, false)
        }
    };
    if let Some(id) = &found {
        cache.remember(name.clone(), id.clone());
    }
    let lost = (found.is_none() && is_choice).then_some(name);
    let (missing_choice, unlisted_choice) = if listed { (lost, None) } else { (None, lost) };
    Resolution {
        device: found,
        from_cache: false,
        missing_choice,
        unlisted_choice,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    type Listing = Result<Vec<(String, String)>, String>;

    fn devices() -> Listing {
        Ok(vec![
            ("Built-in".into(), "id-1".into()),
            ("USB Mic".into(), "id-2".into()),
        ])
    }

    #[test]
    fn the_lid_probe_only_runs_when_a_lid_microphone_exists() {
        let probed = Cell::new(false);
        let p = Preference::from_settings(None, Some("USB Mic"), || {
            probed.set(true);
            true
        });
        assert_eq!(p, Preference::Chosen("USB Mic".into()));
        assert!(!probed.get());
    }

    #[test]
    fn a_closed_lid_prefers_the_lid_microphone() {
        let p = Preference::from_settings(Some("Dock"), Some("USB Mic"), || true);
        assert_eq!(p, Preference::LidClosed("Dock".into()));
        let open = Preference::from_settings(Some("Dock"), Some("USB Mic"), || false);
        assert_eq!(open, Preference::Chosen("USB Mic".into()));
        assert_eq!((p.lid_choice(), open.lid_choice()), (Some("Dock"), None));
        let none = Preference::from_settings(Some("Dock"), None, || false);
        assert_eq!(none, Preference::SystemDefault);
    }

    #[test]
    fn a_missing_lid_microphone_is_taken_up_once_it_is_back() {
        let lid = |name: &str| Preference::LidClosed(name.into());
        let open = |wanted: Preference| {
            let mut used = StreamUse::new(&wanted);
            used.resolved(&resolve(wanted, &DeviceCache::default(), devices));
            used
        };
        let unasked = |_: &str| -> bool { panic!("nothing to look for") };
        let gone = open(lid("Dock"));
        assert!(!gone.outdated(&lid("Dock"), |_| false));
        assert!(gone.outdated(&lid("Dock"), |name| name == "Dock"));
        assert!(gone.outdated(&Preference::SystemDefault, unasked));
        let found = open(lid("USB Mic"));
        assert!(!found.outdated(&lid("USB Mic"), unasked));
        assert!(found.outdated(&lid("Dock"), unasked));
        let regular = open(Preference::Chosen("Gone".into()));
        assert!(!regular.outdated(&Preference::SystemDefault, unasked));
        assert!(regular.outdated(&lid("Dock"), unasked));
    }

    #[test]
    fn a_chosen_microphone_that_could_not_be_looked_for_is_taken_up_later() {
        let chosen = |name: &str| Preference::Chosen(name.into());
        let mut used = StreamUse::new(&chosen("USB Mic"));
        used.resolved(&resolve(
            chosen("USB Mic"),
            &DeviceCache::default(),
            || -> Listing { Err("busy".into()) },
        ));
        assert!(!used.outdated(&chosen("USB Mic"), |_| false));
        assert!(used.outdated(&chosen("USB Mic"), |name| name == "USB Mic"));
        // Another choice opens its own stream.
        let unasked = |_: &str| -> bool { panic!("nothing to look for") };
        assert!(!used.outdated(&Preference::SystemDefault, unasked));
        used.resolved(&resolve(
            chosen("USB Mic"),
            &DeviceCache::default(),
            devices,
        ));
        assert!(!used.outdated(&chosen("USB Mic"), unasked));
    }

    #[test]
    fn the_system_default_never_enumerates_or_caches() {
        let cache = DeviceCache::default();
        let r = resolve(Preference::SystemDefault, &cache, || -> Listing {
            panic!("no enumeration expected")
        });
        assert_eq!(r, Resolution::system_default());
    }

    #[test]
    fn a_found_device_is_cached_and_reused_without_enumerating() {
        let cache = DeviceCache::default();
        let first = resolve(Preference::Chosen("USB Mic".into()), &cache, devices);
        assert_eq!(first.device.as_deref(), Some("id-2"));
        assert!(!first.from_cache);
        let second = resolve(
            Preference::Chosen("USB Mic".into()),
            &cache,
            || -> Listing { panic!("cache should answer") },
        );
        assert_eq!(
            (second.device.as_deref(), second.from_cache),
            (Some("id-2"), true)
        );
        cache.forget();
        assert_eq!(cache.lookup("USB Mic"), None);
    }

    #[test]
    fn a_missing_chosen_microphone_is_reported_only_after_a_good_listing() {
        let cache = DeviceCache::default();
        let gone = resolve(Preference::Chosen("Gone".into()), &cache, devices);
        assert_eq!(gone.device, None);
        assert_eq!(gone.missing_choice.as_deref(), Some("Gone"));
        assert_eq!(gone.unlisted_choice, None);

        let flaky = resolve(Preference::Chosen("Gone".into()), &cache, || -> Listing {
            Err("backend hiccup".into())
        });
        assert_eq!((flaky.device, flaky.missing_choice), (None, None));
        assert_eq!(flaky.unlisted_choice.as_deref(), Some("Gone"));
    }

    #[test]
    fn a_missing_lid_microphone_never_counts_as_a_lost_choice() {
        let cache = DeviceCache::default();
        let r = resolve(Preference::LidClosed("Gone".into()), &cache, devices);
        assert_eq!((r.device, r.missing_choice), (None, None));
        let flaky = resolve(
            Preference::LidClosed("Gone".into()),
            &cache,
            || -> Listing { Err("backend hiccup".into()) },
        );
        assert_eq!(flaky.unlisted_choice, None);
    }

    #[test]
    fn the_cache_is_keyed_by_name() {
        let cache = DeviceCache::default();
        cache.remember("A".into(), "id-a".into());
        assert_eq!(cache.lookup("A").as_deref(), Some("id-a"));
        assert_eq!(cache.lookup("B"), None);
    }
}
