//! Modifier flags, their spellings, and the matching rule.

use std::fmt;
use std::str::FromStr;

use bitflags::bitflags;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

bitflags! {
    /// Modifier state. Each physical key has its own bit; the `CMD`, `SHIFT`,
    /// `CTRL` and `OPT` aliases cover both sides of the pair.
    #[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
    #[serde(transparent)]
    pub struct Modifiers: u32 {
        const OPT_RIGHT   = 0x100;
        const CTRL_RIGHT  = 0x80;
        const SHIFT_RIGHT = 0x40;
        const CMD_RIGHT   = 0x20;
        const FN          = 0x10;
        const OPT_LEFT    = 0x08;
        const CTRL_LEFT   = 0x04;
        const SHIFT_LEFT  = 0x02;
        const CMD_LEFT    = 0x01;

        const OPT   = 0x108;
        const CTRL  = 0x84;
        const SHIFT = 0x42;
        const CMD   = 0x21;
    }
}

/// One left/right pair of keys plus the names used to print and parse it.
struct Family {
    left: Modifiers,
    right: Modifiers,
    shown: &'static str,
    /// Names that mean "either side", then names for the left key, then the right.
    both: &'static [&'static str],
    lefts: &'static [&'static str],
    rights: &'static [&'static str],
}

impl Family {
    fn both_sides(&self) -> Modifiers {
        self.left | self.right
    }
}

/// Display order is ctrl, opt, shift, cmd.
static FAMILIES: [Family; 4] = [
    Family {
        left: Modifiers::CTRL_LEFT,
        right: Modifiers::CTRL_RIGHT,
        shown: "Ctrl",
        both: &["ctrl", "control"],
        lefts: &[
            "ctrlleft",
            "ctrl_left",
            "lctrl",
            "controlleft",
            "control_left",
            "lcontrol",
        ],
        rights: &[
            "ctrlright",
            "ctrl_right",
            "rctrl",
            "controlright",
            "control_right",
            "rcontrol",
        ],
    },
    Family {
        left: Modifiers::OPT_LEFT,
        right: Modifiers::OPT_RIGHT,
        shown: "Opt",
        both: &["opt", "option", "alt"],
        lefts: &[
            "optleft",
            "opt_left",
            "lopt",
            "optionleft",
            "option_left",
            "loption",
            "altleft",
            "alt_left",
            "lalt",
        ],
        rights: &[
            "optright",
            "opt_right",
            "ropt",
            "optionright",
            "option_right",
            "roption",
            "altright",
            "alt_right",
            "ralt",
            "altgr",
        ],
    },
    Family {
        left: Modifiers::SHIFT_LEFT,
        right: Modifiers::SHIFT_RIGHT,
        shown: "Shift",
        both: &["shift"],
        lefts: &["shiftleft", "shift_left", "lshift"],
        rights: &["shiftright", "shift_right", "rshift"],
    },
    Family {
        left: Modifiers::CMD_LEFT,
        right: Modifiers::CMD_RIGHT,
        shown: "Cmd",
        both: &["cmd", "command", "meta", "super", "win", "windows"],
        lefts: &[
            "cmdleft",
            "cmd_left",
            "lcmd",
            "commandleft",
            "command_left",
            "lcommand",
            "superleft",
            "super_left",
            "winleft",
            "win_left",
            "windowsleft",
            "windows_left",
            "metaleft",
            "meta_left",
        ],
        rights: &[
            "cmdright",
            "cmd_right",
            "rcmd",
            "commandright",
            "command_right",
            "rcommand",
            "superright",
            "super_right",
            "winright",
            "win_right",
            "windowsright",
            "windows_right",
            "metaright",
            "meta_right",
        ],
    },
];

impl fmt::Display for Modifiers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut words: Vec<String> = FAMILIES
            .iter()
            .filter_map(|fam| {
                let held = *self & fam.both_sides();
                if held == fam.both_sides() {
                    Some(fam.shown.to_string())
                } else if held == fam.left {
                    Some(format!("{}Left", fam.shown))
                } else if held == fam.right {
                    Some(format!("{}Right", fam.shown))
                } else {
                    None
                }
            })
            .collect();
        if self.contains(Modifiers::FN) {
            words.push("Fn".to_string());
        }
        f.write_str(&words.join("+"))
    }
}

impl Modifiers {
    /// Look up one modifier word, ignoring case.
    pub(crate) fn parse_single(word: &str) -> Option<Modifiers> {
        let word = word.to_lowercase();
        if matches!(word.as_str(), "fn" | "function") {
            return Some(Modifiers::FN);
        }
        FAMILIES.iter().find_map(|fam| {
            let w = word.as_str();
            if fam.both.contains(&w) {
                Some(fam.both_sides())
            } else if fam.lefts.contains(&w) {
                Some(fam.left)
            } else if fam.rights.contains(&w) {
                Some(fam.right)
            } else {
                None
            }
        })
    }

    /// Whether `self`, used as a hotkey pattern, accepts the live state `live`.
    ///
    /// Per family: a pattern holding both sides needs either side live; one
    /// holding a single side needs that side live; one holding neither needs
    /// neither. Fn must agree exactly.
    pub fn matches(self, live: Modifiers) -> bool {
        let families_agree = FAMILIES.iter().all(|fam| {
            let wanted = self & fam.both_sides();
            let seen = live & fam.both_sides();
            if wanted.is_empty() {
                seen.is_empty()
            } else {
                seen.intersects(wanted)
            }
        });
        families_agree && self.contains(Modifiers::FN) == live.contains(Modifiers::FN)
    }
}

impl FromStr for Modifiers {
    type Err = Error;

    /// Parse `+`-separated modifier words; blank input is the empty set.
    fn from_str(s: &str) -> Result<Self> {
        s.split('+')
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .try_fold(Modifiers::empty(), |acc, w| {
                Modifiers::parse_single(w)
                    .map(|m| acc | m)
                    .ok_or_else(|| Error::UnknownModifier(w.to_string()))
            })
    }
}
