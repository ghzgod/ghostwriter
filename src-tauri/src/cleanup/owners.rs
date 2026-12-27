//! Which file in the models folder belongs to which added model. Two
//! repositories can name their file the same, so a model added now is stored
//! under its full id. A model installed before this record existed keeps the
//! plain file name it already owns, so nothing is downloaded again.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use sha2::{Digest, Sha256};

const RECORD: &str = "owners.json";

/// Model id to the file name that model owns.
pub type Owners = BTreeMap<String, String>;

/// What is known about an added model when giving it a file.
pub struct Added<'a> {
    pub id: &'a str,
    /// The name it was stored under before owners were recorded.
    pub plain: String,
    pub size: u64,
    /// Empty when none was saved.
    pub sha256: &'a str,
}

/// The file name no other model can have: the model's own, after a digest of
/// its id. The id alone, with its slashes replaced, can spell another's.
pub fn full_name(id: &str) -> String {
    marked_name(id, id)
}

/// The names only `id` can be given, in the order they are tried. The later
/// ones are for when a legacy file happens to be called like an earlier one.
fn own_names(id: &str) -> [String; 8] {
    std::array::from_fn(|n| marked_name(id, &format!("{id}{}", "\n".repeat(n))))
}

/// The file stored under one of `id`'s own names. A name in `taken`, or one
/// that is another model's legacy name, says nothing about this model.
fn own_file(
    id: &str,
    models: &[Added<'_>],
    length: impl Fn(&str) -> Option<u64>,
    taken: impl Fn(&str) -> bool,
) -> Option<String> {
    own_names(id).into_iter().find(|name| {
        length(name).is_some()
            && !taken(name)
            && !models
                .iter()
                .any(|m| m.id != id && m.plain.eq_ignore_ascii_case(name))
    })
}

/// Where a model without a record would be: in a folder that is never made, so
/// nothing is read, written or erased there. A shared name would let one model
/// overwrite the other.
pub fn nowhere(id: &str) -> String {
    format!("unowned/{}", full_name(id))
}

/// The first of `id`'s own names that nothing else is `used` for.
fn free_name(id: &str, used: impl Fn(&str) -> bool) -> Option<String> {
    own_names(id).into_iter().find(|name| !used(name))
}

/// Gives `id` a name no recorded model has, unless it has one. False when none
/// is free: a shared name would let one model overwrite the other.
pub fn register(owners: &mut Owners, id: &str) -> bool {
    if owners.contains_key(id) {
        return true;
    }
    let free = free_name(id, |name| {
        owners.values().any(|used| used.eq_ignore_ascii_case(name))
    });
    let Some(name) = free else { return false };
    owners.insert(id.to_string(), name);
    true
}

fn marked_name(id: &str, seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let mark: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    // A separator of any system would lead out of the models folder.
    let name = id.rsplit(['/', '\\']).next().unwrap_or(id);
    format!("{mark}-{}", name.replace(':', "_"))
}

/// Gives every model without a record its file. `reserved` are the built-in
/// models' names; `length` is the size of a file in the models folder. The
/// plain name goes to the model whose size the file has, else to the first in
/// the list, and everyone else gets the full name.
pub fn assign(
    owners: &mut Owners,
    models: &[Added<'_>],
    reserved: &[String],
    length: impl Fn(&str) -> Option<u64>,
    digest: impl Fn(&str) -> Option<String>,
) {
    let mut taken: HashSet<String> = reserved
        .iter()
        .chain(owners.values())
        .map(|name| name.to_lowercase())
        .collect();
    // A name that is another model's legacy one says nothing about this model.
    let legacy = |id: &str, name: &str| {
        models
            .iter()
            .any(|m| m.id != id && m.plain.eq_ignore_ascii_case(name))
    };
    // Entries of one size that claim one legacy file are told apart only by
    // their checksums.
    let claims: Vec<(String, u64)> = models
        .iter()
        .filter(|m| {
            let taken = |name: &str| taken.contains(&name.to_lowercase());
            !owners.contains_key(m.id) && own_file(m.id, models, &length, taken).is_none()
        })
        .map(|m| (m.plain.to_lowercase(), m.size))
        .collect();
    let contested = |model: &Added<'_>| {
        let claim = (model.plain.to_lowercase(), model.size);
        claims.iter().filter(|other| **other == claim).count() > 1
    };
    let mut hashed: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut unresolved = Vec::new();
    for model in models {
        if owners.contains_key(model.id) {
            continue;
        }
        let stored = own_file(model.id, models, &length, |name| {
            taken.contains(&name.to_lowercase())
        });
        let owned = if let Some(name) = stored {
            name
        } else if is_model_file(&model.plain)
            && length(&model.plain) == Some(model.size)
            && !taken.contains(&model.plain.to_lowercase())
        {
            if contested(model) {
                let found = hashed
                    .entry(model.plain.clone())
                    .or_insert_with(|| digest(&model.plain));
                let proven = !model.sha256.is_empty()
                    && found
                        .as_ref()
                        .is_some_and(|found| found.eq_ignore_ascii_case(model.sha256));
                if !proven {
                    unresolved.push(model.plain.to_lowercase());
                    continue;
                }
            }
            model.plain.clone()
        } else {
            continue;
        };
        taken.insert(owned.to_lowercase());
        owners.insert(model.id.to_string(), owned);
    }
    // Nobody is given a shared file that no checksum settled.
    taken.extend(unresolved);
    for model in models {
        if owners.contains_key(model.id) {
            continue;
        }
        let plain = is_model_file(&model.plain) && taken.insert(model.plain.to_lowercase());
        let free = || {
            free_name(model.id, |name| {
                legacy(model.id, name) || taken.contains(&name.to_lowercase())
            })
        };
        let Some(owned) = (if plain {
            Some(model.plain.clone())
        } else {
            free()
        }) else {
            continue;
        };
        taken.insert(owned.to_lowercase());
        owners.insert(model.id.to_string(), owned);
    }
}

pub fn load(dir: &Path) -> Owners {
    let mut owners: Owners = std::fs::read(dir.join(RECORD))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    owners.retain(|_, name| is_model_file(name));
    owners
}

/// Drops what the record can't be right about, for `assign` to settle again:
/// a name that is not one of the model's own, one that belongs to a
/// built-in model, and one written for two models. Deleting either of those
/// would take the other's file.
pub fn drop_wrong(owners: &mut Owners, models: &[Added<'_>], reserved: &[String]) {
    let reserved: HashSet<String> = reserved.iter().map(|name| name.to_lowercase()).collect();
    let known = |id: &str| models.iter().find(|m| m.id == id);
    owners.retain(|id, name| {
        !reserved.contains(&name.to_lowercase())
            && match known(id) {
                Some(m) => *name == m.plain || own_names(id).contains(name),
                // No model but its own can have a full name.
                None => models.iter().all(|m| {
                    own_names(m.id)
                        .iter()
                        .all(|own| !name.eq_ignore_ascii_case(own))
                }),
            }
    });
    let mut uses: BTreeMap<String, usize> = BTreeMap::new();
    for (_, name) in owners.iter().filter(|(id, _)| known(id).is_some()) {
        *uses.entry(name.to_lowercase()).or_default() += 1;
    }
    owners.retain(|id, name| {
        let uses = uses.get(&name.to_lowercase()).copied().unwrap_or(0);
        match known(id) {
            Some(_) => uses == 1,
            None => uses == 0,
        }
    });
}

/// Drops a record of a shared legacy file that its size or checksum does not
/// bear out. Run before `assign`. The file is read only while another model
/// that could own it has no record, which `assign` then gives it.
pub fn drop_unproven(
    owners: &mut Owners,
    models: &[Added<'_>],
    length: impl Fn(&str) -> Option<u64>,
    digest: impl Fn(&str) -> Option<String>,
) {
    let rivals = |model: &Added<'_>, size: u64| {
        models.iter().any(|other| {
            other.id != model.id
                && other.size == size
                && other.plain.eq_ignore_ascii_case(&model.plain)
                && !owners.contains_key(other.id)
                && own_file(other.id, models, &length, |name| {
                    owners.values().any(|used| used.eq_ignore_ascii_case(name))
                })
                .is_none()
        })
    };
    let wrong: Vec<&str> = models
        .iter()
        .filter(|m| owners.get(m.id) == Some(&m.plain))
        .filter(|m| {
            let Some(size) = length(&m.plain).filter(|size| rivals(m, *size)) else {
                return false;
            };
            size != m.size
                || m.sha256.is_empty()
                || !digest(&m.plain).is_some_and(|found| found.eq_ignore_ascii_case(m.sha256))
        })
        .map(|m| m.id)
        .collect();
    for id in wrong {
        owners.remove(id);
    }
}

/// Whether `name` is a file directly in the models folder. A deleted model's
/// file is erased by this name, so a path out of the folder is never followed.
fn is_model_file(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(std::path::Component::Normal(_)))
        && parts.next().is_none()
        && !name.contains(['/', '\\', ':'])
        && !name.eq_ignore_ascii_case(RECORD)
}

pub fn save(dir: &Path, owners: &Owners) {
    let next = dir.join(format!("{RECORD}.tmp"));
    let written = serde_json::to_vec(owners)
        .map_err(std::io::Error::from)
        .and_then(|bytes| std::fs::write(&next, bytes))
        .and_then(|()| std::fs::rename(&next, dir.join(RECORD)));
    if let Err(e) = written {
        log::warn!("Could not record which model owns which file: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn added(id: &str, size: u64) -> Added<'_> {
        Added {
            id,
            plain: "model.gguf".to_string(),
            size,
            sha256: "",
        }
    }

    #[test]
    fn two_repositories_with_one_file_name_never_share_a_path() {
        let models = [added("a/one/model.gguf", 10), added("b/two/model.gguf", 20)];
        // The file on disk has the second model's size, so it is the owner.
        let mut owners = Owners::new();
        assign(
            &mut owners,
            &models,
            &[],
            |name| (name == "model.gguf").then_some(20),
            |_| None,
        );
        assert_eq!(owners["b/two/model.gguf"], "model.gguf");
        assert_eq!(owners["a/one/model.gguf"], full_name("a/one/model.gguf"));
        // A record holds, whatever is added later.
        let later = [added("c/three/model.gguf", 20)];
        assign(&mut owners, &later, &[], |_| None, |_| None);
        assert_eq!(
            owners["c/three/model.gguf"],
            full_name("c/three/model.gguf")
        );
        assert_eq!(owners["b/two/model.gguf"], "model.gguf");
    }

    #[test]
    fn ids_that_differ_only_in_a_slash_get_two_names() {
        assert_ne!(full_name("a/b/q/m.gguf"), full_name("a/b__q/m.gguf"));
        assert!(full_name("a/b/q/m.gguf").ends_with("-m.gguf"));
    }

    #[test]
    fn a_claim_is_dropped_only_for_a_file_that_is_the_claimants_own() {
        // The third model's legacy name is the second's own name, so the file
        // there says nothing about the second, and the shared file goes by its
        // checksum.
        let (a, b, c) = ("a/one/model.gguf", "b/two/model.gguf", "c/three/x.gguf");
        let shared = |id, sha256| Added {
            sha256,
            ..added(id, 10)
        };
        let models = [
            shared(a, "aa"),
            shared(b, "bb"),
            Added {
                plain: full_name(b),
                ..added(c, 30)
            },
        ];
        let length = |name: &str| match name {
            "model.gguf" => Some(10),
            _ if name == full_name(b) => Some(30),
            _ => None,
        };
        let mut owners = Owners::new();
        assign(&mut owners, &models, &[], length, |_| Some("bb".into()));
        assert_eq!(owners[b], "model.gguf");
        assert_eq!(owners[a], full_name(a));
        assert_eq!(owners[c], full_name(b));

        // A record that says otherwise is dropped for the same reason.
        let mut wrong = Owners::from([(a.to_string(), "model.gguf".to_string())]);
        drop_unproven(&mut wrong, &models, length, |_| Some("bb".into()));
        assert!(wrong.is_empty());
    }

    #[test]
    fn a_model_without_a_record_is_nowhere_in_the_folder() {
        let id = "a/one/m.gguf";
        let name = nowhere(id);
        assert!(!is_model_file(&name));
        assert!(own_names(id).iter().all(|own| *own != name));
    }

    #[test]
    fn a_recorded_name_never_leaves_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let named = |id: &str, name: &str| (id.to_string(), name.to_string());
        let written = Owners::from([
            named("a", "model.gguf"),
            named("b", "../model.gguf"),
            named("c", "/tmp/model.gguf"),
            named("d", "..\\model.gguf"),
            named("e", "C:model.gguf"),
            named("f", ".."),
            named("g", ""),
            named("h", RECORD),
        ]);
        save(dir.path(), &written);
        assert_eq!(load(dir.path()), Owners::from([named("a", "model.gguf")]));
    }

    #[test]
    fn a_recorded_name_of_another_model_is_dropped() {
        let other = Added {
            plain: "other.gguf".to_string(),
            ..added("b/two/other.gguf", 10)
        };
        let models = [added("a/one/model.gguf", 10), other];
        let named = |id: &str, name: &str| (id.to_string(), name.to_string());
        let kept = |written: [(String, String); 2]| {
            let mut owners = Owners::from(written);
            drop_wrong(&mut owners, &models, &["builtin.gguf".to_string()]);
            owners
        };
        let right = [
            named("a/one/model.gguf", "model.gguf"),
            named("b/two/other.gguf", &full_name("b/two/other.gguf")),
        ];
        assert_eq!(kept(right.clone()), Owners::from(right.clone()));
        for wrong in ["model.gguf", "builtin.gguf"] {
            let written = [right[0].clone(), named("b/two/other.gguf", wrong)];
            assert_eq!(kept(written), Owners::from([right[0].clone()]));
        }

        let taken = [
            named("built-in", &full_name("a/one/model.gguf")),
            right[1].clone(),
        ];
        assert_eq!(kept(taken), Owners::from([right[1].clone()]));

        let twins = [added("a/one/model.gguf", 10), added("b/two/model.gguf", 10)];
        let mut owners = Owners::from([
            named("a/one/model.gguf", "model.gguf"),
            named("b/two/model.gguf", "model.gguf"),
        ]);
        drop_wrong(&mut owners, &twins, &[]);
        assert!(owners.is_empty(), "the checksum decides whose it is");
    }

    #[test]
    fn a_record_the_checksum_denies_is_settled_again() {
        let entry = |id, sha256| Added {
            sha256,
            ..added(id, 10)
        };
        let run = |first, second, recorded: &[(&str, String)]| {
            let models = [
                entry("a/one/model.gguf", first),
                entry("b/two/model.gguf", second),
            ];
            let mut owners: Owners = recorded
                .iter()
                .map(|(id, name)| (id.to_string(), name.clone()))
                .collect();
            let length = |name: &str| (name == "model.gguf").then_some(10);
            let reads = std::cell::Cell::new(0);
            let digest = |_: &str| {
                reads.set(reads.get() + 1);
                Some("bb".to_string())
            };
            drop_unproven(&mut owners, &models, length, digest);
            assign(&mut owners, &models, &[], length, digest);
            (owners, reads.get())
        };
        let plain = "model.gguf".to_string();
        let first_only = [("a/one/model.gguf", plain.clone())];
        // The file is the second model's, whatever the record says.
        let (owners, _) = run("aa", "bb", &first_only);
        assert_eq!(owners["b/two/model.gguf"], "model.gguf");
        assert_eq!(owners["a/one/model.gguf"], full_name("a/one/model.gguf"));
        // It is the first one's, as recorded.
        let (owners, _) = run("bb", "aa", &first_only);
        assert_eq!(owners["a/one/model.gguf"], "model.gguf");
        assert_eq!(owners["b/two/model.gguf"], full_name("b/two/model.gguf"));
        // Once both have a record, the file is not read again.
        let settled = [
            ("a/one/model.gguf", plain),
            ("b/two/model.gguf", full_name("b/two/model.gguf")),
        ];
        let (owners, reads) = run("bb", "aa", &settled);
        assert_eq!(owners["a/one/model.gguf"], "model.gguf");
        assert_eq!(reads, 0);
    }

    #[test]
    fn a_record_the_size_denies_is_settled_again() {
        let models = [added("a/one/model.gguf", 10), added("b/two/model.gguf", 20)];
        let mut owners = Owners::from([("a/one/model.gguf".into(), "model.gguf".into())]);
        let length = |name: &str| (name == "model.gguf").then_some(20);
        drop_unproven(&mut owners, &models, length, |_| None);
        assign(&mut owners, &models, &[], length, |_| None);
        assert_eq!(owners["b/two/model.gguf"], "model.gguf");
        assert_eq!(owners["a/one/model.gguf"], full_name("a/one/model.gguf"));
    }

    #[test]
    fn a_legacy_file_called_like_a_made_up_name_is_not_shared() {
        let id = "b/two/model.gguf";
        let clash = full_name(id);
        let first = || Added {
            plain: clash.clone(),
            ..added("a/one/clash", 10)
        };
        let length = |name: &str| (name == clash).then_some(10);
        // Added while the other one is there.
        let mut owners = Owners::new();
        assign(&mut owners, &[first()], &[], length, |_| None);
        assert!(register(&mut owners, id));
        assert_eq!(owners["a/one/clash"], clash);
        assert_ne!(owners[id], clash);
        // Both already there, in either order. The record then holds.
        for flip in [false, true] {
            let mut models = vec![first(), added(id, 10)];
            if flip {
                models.reverse();
            }
            let mut owners = Owners::new();
            assign(&mut owners, &models, &[], length, |_| None);
            assert_eq!(owners["a/one/clash"], clash);
            assert_ne!(owners[id], clash);
            let before = owners.clone();
            drop_wrong(&mut owners, &models, &[]);
            assert_eq!(owners, before);
        }
    }

    #[test]
    fn a_model_whose_names_are_all_taken_is_refused() {
        let id = "b/two/model.gguf";
        let names = own_names(id);
        let mut owners: Owners = names[..7]
            .iter()
            .enumerate()
            .map(|(n, name)| (format!("a/one/{n}"), name.clone()))
            .collect();
        let mut full = owners.clone();
        assert!(register(&mut owners, id));
        assert_eq!(owners[id], names[7]);
        full.insert("a/one/last".into(), names[7].clone());
        assert!(!register(&mut full, id));
        assert!(!full.contains_key(id));
    }

    #[test]
    fn a_made_up_name_never_leaves_the_folder() {
        for id in ["a/one/..\\..\\model.gguf", "a/one/C:model.gguf", "a/one/.."] {
            assert!(is_model_file(&full_name(id)), "{id}");
            let plain = id.rsplit('/').next().unwrap();
            let model = Added {
                plain: plain.to_string(),
                ..added(id, 10)
            };
            let mut owners = Owners::new();
            assign(&mut owners, &[model], &[], |_| Some(10), |_| None);
            assert_eq!(owners[id], full_name(id));
        }
    }

    #[test]
    fn a_built_in_model_keeps_its_name() {
        let mut owners = Owners::new();
        assign(
            &mut owners,
            &[added("a/one/model.gguf", 10)],
            &["Model.gguf".to_string()],
            |_| None,
            |_| None,
        );
        assert_eq!(owners["a/one/model.gguf"], full_name("a/one/model.gguf"));
    }

    #[test]
    fn one_shared_file_goes_to_the_entry_its_checksum_names() {
        let entry = |id, sha256| Added {
            sha256,
            ..added(id, 10)
        };
        let run = |first, second| {
            let mut owners = Owners::new();
            assign(
                &mut owners,
                &[
                    entry("a/one/model.gguf", first),
                    entry("b/two/model.gguf", second),
                ],
                &[],
                |name| (name == "model.gguf").then_some(10),
                |_| Some("bb".to_string()),
            );
            owners
        };
        let owners = run("aa", "bb");
        assert_eq!(owners["b/two/model.gguf"], "model.gguf");
        assert_eq!(owners["a/one/model.gguf"], full_name("a/one/model.gguf"));
        for owners in [run("", ""), run("aa", "")] {
            assert!(owners.values().all(|name| name != "model.gguf"));
        }
    }
}
