//! Reading the quantization out of a model file name (`Q4_K_M`, `Q8_0`, `F16`).

/// The quantization named in `filename`, in its usual spelling, or `None`.
pub fn parse_quant(filename: &str) -> Option<String> {
    let upper = filename.to_ascii_uppercase();
    let stem = upper.strip_suffix(".GGUF").unwrap_or(&upper);
    // Runs of letters, digits and underscores, split at `-`, `.`, `/` and spaces.
    for run in stem.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if matches!(run, "F16" | "F32" | "BF16" | "MXFP4") {
            return Some(run.to_string());
        }
        if let Some(q) = normalize_q(run) {
            return Some(q);
        }
    }
    None
}

/// `Q4KM` or `Q4_K_M` becomes `Q4_K_M`; `IQ3_XS`, `Q8_0` keep their form.
fn normalize_q(run: &str) -> Option<String> {
    let (head, rest) = match run.strip_prefix("IQ") {
        Some(r) => ("IQ", r),
        None => ("Q", run.strip_prefix('Q')?),
    };
    let mut chars = rest.chars();
    let digit = chars.next().filter(char::is_ascii_digit)?;
    let tail: String = chars.filter(|c| *c != '_').collect();
    if tail.is_empty() {
        // A bare "Q4" is not a quantization name worth reporting.
        return None;
    }
    let mut out = format!("{head}{digit}");
    match tail.strip_prefix('K') {
        Some(after) => {
            out.push_str("_K");
            if !after.is_empty() {
                out.push('_');
                out.push_str(after);
            }
        }
        None => {
            out.push('_');
            out.push_str(&tail);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> Option<String> {
        parse_quant(s)
    }

    #[test]
    fn common_spellings() {
        assert_eq!(q("model-Q4_K_M.gguf").as_deref(), Some("Q4_K_M"));
        assert_eq!(q("qwen3-0.6b-cleanup-q8_0.gguf").as_deref(), Some("Q8_0"));
        assert_eq!(q("s1-mini-q4_k_m.gguf").as_deref(), Some("Q4_K_M"));
        assert_eq!(q("lfm25-350m-cleanup-q4km.gguf").as_deref(), Some("Q4_K_M"));
        assert_eq!(q("m.F16.gguf").as_deref(), Some("F16"));
        assert_eq!(q("m-bf16.gguf").as_deref(), Some("BF16"));
        assert_eq!(q("m-IQ4_XS.gguf").as_deref(), Some("IQ4_XS"));
        assert_eq!(q("m-Q5_K_S.gguf").as_deref(), Some("Q5_K_S"));
        assert_eq!(
            q("UD-Q4_K_XL/m-UD-Q4_K_XL.gguf").as_deref(),
            Some("Q4_K_XL")
        );
        assert_eq!(q("m-Q3_K.gguf").as_deref(), Some("Q3_K"));
    }

    #[test]
    fn names_without_a_quant() {
        assert_eq!(q("qwen3-0.6b.gguf"), None);
        assert_eq!(q("model.gguf"), None);
        assert_eq!(q("quill-base.gguf"), None);
        assert_eq!(q("ggml-base.bin"), None);
    }
}
