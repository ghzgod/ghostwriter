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
}

impl Resolution {
    fn system_default() -> Self {
        Self {
            device: None,
            from_cache: false,
            missing_choice: None,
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
    let missing_choice = (listed && found.is_none() && is_choice).then_some(name);
    Resolution {
        device: found,
        from_cache: false,
        missing_choice,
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
        let none = Preference::from_settings(Some("Dock"), None, || false);
        assert_eq!(none, Preference::SystemDefault);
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

        let flaky = resolve(Preference::Chosen("Gone".into()), &cache, || -> Listing {
            Err("backend hiccup".into())
        });
        assert_eq!((flaky.device, flaky.missing_choice), (None, None));
    }

    #[test]
    fn a_missing_lid_microphone_never_counts_as_a_lost_choice() {
        let cache = DeviceCache::default();
        let r = resolve(Preference::LidClosed("Gone".into()), &cache, devices);
        assert_eq!((r.device, r.missing_choice), (None, None));
    }

    #[test]
    fn the_cache_is_keyed_by_name() {
        let cache = DeviceCache::default();
        cache.remember("A".into(), "id-a".into());
        assert_eq!(cache.lookup("A").as_deref(), Some("id-a"));
        assert_eq!(cache.lookup("B"), None);
    }
}
