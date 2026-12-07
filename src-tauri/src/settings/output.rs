//! How finished text leaves the app: pasting, typing, submitting, script.

use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteMethod {
    CtrlV,
    Direct,
    None,
    ShiftInsert,
    CtrlShiftV,
    ExternalScript,
}

impl Default for PasteMethod {
    /// Ctrl+V on macOS and Windows. Linux uses Shift+Insert, which works in
    /// terminals and GUI apps, reads the primary selection the app also fills,
    /// and does not depend on the keyboard layout the way typing does.
    fn default() -> Self {
        if cfg!(target_os = "linux") {
            Self::ShiftInsert
        } else {
            Self::CtrlV
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardHandling {
    #[default]
    DontModify,
    CopyToClipboard,
}

/// The key pressed after a paste when auto-submit is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoSubmitKey {
    #[default]
    Enter,
    CtrlEnter,
    CmdEnter,
}

/// The helper program used to type text on Linux.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypingTool {
    #[default]
    Auto,
    Wtype,
    Kwtype,
    Dotool,
    Ydotool,
    Xdotool,
}

/// Which Chinese script the output is converted to. Traditional names its
/// region (Taiwan or Hong Kong forms) instead of guessing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChineseScript {
    /// Leave the model's own script alone.
    #[default]
    AsTranscribed,
    Simplified,
    /// Taiwan forms. The older `traditional` value is read as this one, and
    /// the load step then settles which region it really meant.
    #[serde(alias = "traditional")]
    TraditionalTw,
    /// Hong Kong forms.
    TraditionalHk,
}
