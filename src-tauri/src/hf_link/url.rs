//! Reading a Hugging Face link the user pasted. Accepts a repo page, a
//! `tree`, `blob` or `resolve` URL, or a bare `owner/repo`. Anything that is
//! not https://huggingface.co is refused before a request is made.

use super::LinkError;

/// What a pasted link names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLink {
    /// `owner/repo`.
    pub repo_id: String,
    /// A branch, tag or commit named by the link.
    pub revision: Option<String>,
    /// A file in the repo named by a `blob` or `resolve` link.
    pub file: Option<String>,
}

const MAX_NAME_LEN: usize = 96;
const MAX_PATH_LEN: usize = 300;
/// First path segments that are other Hub areas, not an owner.
const RESERVED_OWNERS: &[&str] = &[
    "datasets",
    "spaces",
    "api",
    "docs",
    "settings",
    "organizations",
    "papers",
    "collections",
    "blog",
];

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME_LEN
        && s != "."
        && s != ".."
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn valid_rel_path(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_PATH_LEN
        && !s.starts_with('/')
        && s.split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != ".." && !seg.contains('\\'))
        && !s.chars().any(|c| c.is_control())
}

/// Decode `%XX` escapes. `None` for a malformed escape or invalid UTF-8.
pub fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Encode one path segment (or a whole revision) for a URL.
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Encode a `/`-separated file path, keeping the slashes.
pub fn encode_path(path: &str) -> String {
    path.split('/')
        .map(percent_encode)
        .collect::<Vec<_>>()
        .join("/")
}

/// Parse the text the user entered.
pub fn parse_link(input: &str) -> Result<ParsedLink, LinkError> {
    let input = input.trim();
    if input.is_empty()
        || input.len() > 2000
        || input.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(LinkError::InvalidLink);
    }

    let path = if input.contains("://") {
        let url = reqwest::Url::parse(input).map_err(|_| LinkError::InvalidLink)?;
        if url.scheme() != "https" {
            return Err(LinkError::UnsupportedHost);
        }
        let host_ok = matches!(
            url.host_str(),
            Some("huggingface.co" | "www.huggingface.co")
        );
        if !host_ok
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return Err(LinkError::UnsupportedHost);
        }
        url.path().to_string()
    } else if let Some(rest) = input
        .strip_prefix("huggingface.co/")
        .or_else(|| input.strip_prefix("www.huggingface.co/"))
    {
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        format!("/{rest}")
    } else if input.contains([':', '\\', '?', '#', '@']) {
        return Err(LinkError::InvalidLink);
    } else {
        format!("/{input}")
    };

    let mut segments = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect::<Option<Vec<_>>>()
        .ok_or(LinkError::InvalidLink)?
        .into_iter();

    let owner = segments.next().ok_or(LinkError::InvalidLink)?;
    let repo = segments.next().ok_or(LinkError::InvalidLink)?;
    if RESERVED_OWNERS.contains(&owner.to_ascii_lowercase().as_str())
        || !valid_name(&owner)
        || !valid_name(&repo)
    {
        return Err(LinkError::InvalidLink);
    }

    let rest: Vec<String> = segments.collect();
    let mut link = ParsedLink {
        repo_id: format!("{owner}/{repo}"),
        revision: None,
        file: None,
    };
    if let Some(kind) = rest.first().map(String::as_str) {
        if matches!(kind, "tree" | "blob" | "resolve" | "raw") {
            if let Some(rev) = rest.get(1) {
                if !valid_rel_path(rev) || rev.contains("..") {
                    return Err(LinkError::InvalidLink);
                }
                link.revision = Some(rev.clone());
                if kind != "tree" && rest.len() > 2 {
                    let file = rest[2..].join("/");
                    if !valid_rel_path(&file) {
                        return Err(LinkError::InvalidLink);
                    }
                    link.file = Some(file);
                }
            }
        }
    }
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> ParsedLink {
        parse_link(s).unwrap_or_else(|e| panic!("{s}: {e:?}"))
    }

    #[test]
    fn bare_owner_repo() {
        let l = ok("owner/repo-GGUF");
        assert_eq!(l.repo_id, "owner/repo-GGUF");
        assert_eq!((l.revision, l.file), (None, None));
    }

    #[test]
    fn repo_page_and_trailing_noise() {
        assert_eq!(ok("https://huggingface.co/a/b").repo_id, "a/b");
        assert_eq!(ok("https://huggingface.co/a/b/").repo_id, "a/b");
        assert_eq!(
            ok("  https://huggingface.co/a/b?library=gguf#x ").repo_id,
            "a/b"
        );
        assert_eq!(ok("huggingface.co/a/b").repo_id, "a/b");
        assert_eq!(ok("https://www.huggingface.co/a/b").repo_id, "a/b");
    }

    #[test]
    fn tree_names_a_revision_only() {
        let l = ok("https://huggingface.co/a/b/tree/main");
        assert_eq!(l.revision.as_deref(), Some("main"));
        assert_eq!(l.file, None);
        let l = ok("https://huggingface.co/a/b/tree/main/sub/dir");
        assert_eq!(l.file, None);
    }

    #[test]
    fn blob_and_resolve_name_a_file() {
        for kind in ["blob", "resolve"] {
            let l = ok(&format!(
                "https://huggingface.co/a/b/{kind}/abc123/q/m%20x-Q4_K_M.gguf?download=true"
            ));
            assert_eq!(l.revision.as_deref(), Some("abc123"));
            assert_eq!(l.file.as_deref(), Some("q/m x-Q4_K_M.gguf"));
        }
    }

    #[test]
    fn encoded_revision_with_slash() {
        let l = ok("https://huggingface.co/a/b/blob/refs%2Fpr%2F1/f.gguf");
        assert_eq!(l.revision.as_deref(), Some("refs/pr/1"));
    }

    #[test]
    fn other_hosts_are_refused() {
        for s in [
            "https://example.org/a/b",
            "https://huggingface.co.evil.org/a/b",
            "https://evilhuggingface.co/a/b",
            "https://hf.co/a/b",
            "https://cdn-lfs.huggingface.co/a/b",
            "https://user:pw@huggingface.co/a/b",
            "https://huggingface.co:8443/a/b",
            "http://huggingface.co/a/b",
            "ftp://huggingface.co/a/b",
            "file:///etc/passwd",
        ] {
            assert_eq!(parse_link(s), Err(LinkError::UnsupportedHost), "{s}");
        }
    }

    #[test]
    fn malformed_links_are_refused() {
        for s in [
            "",
            "   ",
            "owner",
            "a/b c",
            "a/b%zz",
            "a/..",
            "../b",
            "a:b/c",
            "https://huggingface.co/",
            "https://huggingface.co/datasets/a/b",
            "https://huggingface.co/spaces/a/b",
            "a/b/c d",
            "a\\b",
            "own$er/repo",
        ] {
            assert_eq!(parse_link(s), Err(LinkError::InvalidLink), "{s}");
        }
    }

    #[test]
    fn encode_round_trips() {
        let p = "dir/a b+c.gguf";
        assert_eq!(encode_path(p), "dir/a%20b%2Bc.gguf");
        assert_eq!(
            percent_decode(&percent_encode("refs/pr/1")).unwrap(),
            "refs/pr/1"
        );
    }
}
