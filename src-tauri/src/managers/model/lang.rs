//! Language-code matching between a user's intent and what a model hears.

/// Codes the language package treats as one language: `(alias, canonical)`.
const ALIASES: [(&str, &str); 4] = [("no", "nb"), ("tl", "fil"), ("iw", "he"), ("jw", "jv")];

/// The engine knows Chinese as `zh`, whatever script a header spells out.
pub(super) fn fold_chinese(code: &str) -> &str {
    match code {
        "zh-Hans" | "zh-Hant" => "zh",
        other => other,
    }
}

use crate::languages::primary_subtag;

/// A code's identity for matching purposes only; hand the model its own code,
/// never this one.
pub(crate) fn canonical_language_code(language: &str) -> &str {
    let base = primary_subtag(language);
    ALIASES
        .iter()
        .find_map(|&(alias, canonical)| (alias == base).then_some(canonical))
        .unwrap_or(base)
}

/// The code from `supported` that stands for `language`: a code sharing its
/// primary subtag wins, and only then an alias of it (so with both `no` and
/// `nb` listed, asking for `nb` returns `nb`).
pub(crate) fn supported_code<'a>(language: &str, supported: &'a [String]) -> Option<&'a String> {
    let wanted = primary_subtag(language);
    let identity = canonical_language_code(language);
    supported
        .iter()
        .find(|code| primary_subtag(code) == wanted)
        .or_else(|| {
            supported
                .iter()
                .find(|code| canonical_language_code(code) == identity)
        })
}

/// The language a model should actually be given for the user's saved intent
/// (`"auto"` or a code).
///
/// Computed at the point of use and never stored, so a switch to a model that
/// cannot honour the intent does not overwrite it. A usable intent resolves to
/// the model's own spelling (`en` becomes `en-US` for a locale-tagged model).
/// Otherwise: `auto` if the model can detect; failing that the single language
/// the user said they speak, then English, then the model's first language.
pub fn effective_language(
    saved: &str,
    spoken: &[String],
    offered: &[String],
    can_detect: bool,
) -> String {
    let Some(first) = offered.first() else {
        return saved.to_string();
    };
    if saved != "auto" {
        if let Some(code) = supported_code(saved, offered) {
            return code.clone();
        }
    }
    if can_detect {
        return String::from("auto");
    }
    let only_spoken = match spoken {
        [one] => supported_code(one, offered),
        _ => None,
    };
    only_spoken
        .or_else(|| offered.iter().find(|code| primary_subtag(code) == "en"))
        .map_or_else(|| fold_chinese(first).to_string(), String::clone)
}
