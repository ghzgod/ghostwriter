/** The one place the public repository's address is written. */
export const REPO_URL = "https://github.com/ghzgod/ghostwriter";

/** GitHub rejects very long addresses; stay well under its limit. */
export const MAX_URL_LENGTH = 7000;

const LOG_HEADING = "\nRecent warnings and errors";

interface IssueInput {
  title: string;
  description: string;
  /** The diagnostics text, or null when the user did not opt in. */
  diagnostics: string | null;
}

const trimmedDescription = (description: string) => description.trim();

const bodyFor = (description: string, diagnostics: string | null) => {
  const parts = [`## What happened\n\n${description || "(no description)"}`];
  if (diagnostics !== null) {
    parts.push(`## Diagnostics\n\n\`\`\`\n${diagnostics.trimEnd()}\n\`\`\``);
  }
  return parts.join("\n\n");
};

const urlFor = (
  title: string,
  description: string,
  diagnostics: string | null,
) => {
  const params = new URLSearchParams({
    template: "bug_report.yml",
    title,
    body: bodyFor(description, diagnostics),
    // The issue form ignores `body`, so its fields are filled by id too.
    what_happened: description || "(no description)",
  });
  if (diagnostics !== null) params.set("diagnostics", diagnostics.trimEnd());
  // URLSearchParams writes spaces as "+", which GitHub shows literally in a
  // title; "%20" is read as a space everywhere.
  return `${REPO_URL}/issues/new?${params.toString().replace(/\+/g, "%20")}`;
};

/**
 * Builds the prefilled issue address. Diagnostics are included only when
 * `diagnostics` is not null, and the log section is trimmed first (oldest
 * lines, then all of it) to keep the address under {@link MAX_URL_LENGTH}.
 */
export function buildIssueUrl({
  title,
  description,
  diagnostics,
}: IssueInput): string {
  const cleanTitle = title.trim();
  let text = trimmedDescription(description);
  let diag = diagnostics;
  let url = urlFor(cleanTitle, text, diag);

  if (diag !== null) {
    const at = diag.indexOf(LOG_HEADING);
    if (at !== -1 && url.length > MAX_URL_LENGTH) {
      const head = diag.slice(0, at);
      const lines = diag
        .slice(at + 1)
        .split("\n")
        .filter(Boolean);
      const heading = lines.shift() ?? "";
      while (lines.length > 0 && url.length > MAX_URL_LENGTH) {
        lines.shift();
        diag = `${head}\n${heading}\n${lines.join("\n")}`;
        url = urlFor(cleanTitle, text, diag);
      }
      if (url.length > MAX_URL_LENGTH) {
        diag = head;
        url = urlFor(cleanTitle, text, diag);
      }
    }
  }
  while (url.length > MAX_URL_LENGTH && text.length > 0) {
    text = text.slice(0, Math.max(0, text.length - 200));
    url = urlFor(cleanTitle, text, diag);
  }
  return url;
}
