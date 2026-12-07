//! Credential wrappers. None of them print their contents.

use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::fmt;
use std::ops::{Deref, DerefMut};

const MASK: &str = "[REDACTED]";

/// Shows `""` for an empty secret and a mask otherwise.
fn write_masked(out: &mut fmt::Formatter<'_>, secret: &str) -> fmt::Result {
    match secret.len() {
        0 => out.write_str("\"\""),
        _ => out.write_str(MASK),
    }
}

macro_rules! secret_string {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Default, Type, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                self.0.as_str()
            }

            pub fn new(value: String) -> Self {
                Self(value)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write_masked(f, &self.0)
            }
        }
    };
}

secret_string! {
    /// Access token for downloading models from Hugging Face.
    HfToken
}

secret_string! {
    /// Key for the user's own cleanup server.
    ServerApiKey
}

/// Provider id to API key. Debug shows the ids and whether a key is set.
#[derive(Clone, Type, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SecretMap(HashMap<String, String>);

impl SecretMap {
    pub(super) fn with_empty_entries<I: IntoIterator<Item = String>>(ids: I) -> Self {
        Self(ids.into_iter().map(|id| (id, String::new())).collect())
    }
}

impl fmt::Debug for SecretMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_map();
        for (id, key) in &self.0 {
            shown.entry(id, &if key.is_empty() { "" } else { MASK });
        }
        shown.finish()
    }
}

impl Deref for SecretMap {
    type Target = HashMap<String, String>;

    fn deref(&self) -> &HashMap<String, String> {
        &self.0
    }
}

impl DerefMut for SecretMap {
    fn deref_mut(&mut self) -> &mut HashMap<String, String> {
        &mut self.0
    }
}
