import { compareVersions, parseVersion } from "./versionOrder";
import { desktopOs, osType } from "@/lib/utils/os";

export interface ReleaseNote {
  version: string;
  markdown: string;
}

interface ReleaseNoteRecord {
  version: string;
  markdown: string;
}

interface FindReleaseNoteOptions {
  currentVersion: string;
  lastSeenVersion: string;
}

const releaseNoteModules = import.meta.glob<string>(
  "../../content/release-notes/*.md",
  {
    eager: true,
    import: "default",
    query: "?raw",
  },
);

type Platform = "linux" | "macos" | "windows";

interface ReleaseNoteParts {
  shared?: string;
  platforms: Partial<Record<Platform, string>>;
}

// `0.10.1.md` shows on every platform; `0.10.1.linux.md` only on Linux,
// after the shared note when there is one.
const releaseNotePartsByVersion = new Map<string, ReleaseNoteParts>();

for (const [path, markdown] of Object.entries(releaseNoteModules)) {
  const match = path.match(
    /release-notes\/(\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*?)?)(?:\.(linux|macos|windows))?\.md$/,
  );
  if (!match) continue;

  const version = match[1];
  const platform = match[2] as Platform | undefined;
  const parts = releaseNotePartsByVersion.get(version) ?? { platforms: {} };

  if (platform) {
    parts.platforms[platform] = markdown;
  } else {
    parts.shared = markdown;
  }

  releaseNotePartsByVersion.set(version, parts);
}

const currentPlatform = (): Platform | null => {
  try {
    return desktopOs(osType());
  } catch {
    return null;
  }
};

/** The notes this platform shows, by version. */
const releaseNotesForPlatform = (): ReleaseNoteRecord[] => {
  const platform = currentPlatform();
  const notes: ReleaseNoteRecord[] = [];

  for (const [version, parts] of releaseNotePartsByVersion) {
    const sections = [
      parts.shared,
      platform ? parts.platforms[platform] : undefined,
    ].filter((section): section is string => Boolean(section?.trim()));

    if (sections.length > 0) {
      notes.push({ version, markdown: sections.join("\n\n") });
    }
  }

  return notes;
};

export const findReleaseNoteToShow = ({
  currentVersion,
  lastSeenVersion,
}: FindReleaseNoteOptions): ReleaseNote | null => {
  if (!parseVersion(currentVersion)) return null;

  const hasValidLastSeenVersion = parseVersion(lastSeenVersion) !== null;
  const candidate = releaseNotesForPlatform()
    .filter((note) => compareVersions(note.version, currentVersion) <= 0)
    .filter(
      (note) =>
        !hasValidLastSeenVersion ||
        compareVersions(note.version, lastSeenVersion) > 0,
    )
    .sort((a, b) => compareVersions(b.version, a.version))[0];

  if (!candidate) return null;

  return candidate;
};

export const findLatestReleaseNote = (): ReleaseNote | null => {
  const candidate = releaseNotesForPlatform().sort((a, b) =>
    compareVersions(b.version, a.version),
  )[0];

  if (!candidate) return null;

  return candidate;
};

/** Every note for this platform, newest first, none newer than `currentVersion`. */
export const findReleaseNotesUpTo = (currentVersion: string): ReleaseNote[] => {
  if (!parseVersion(currentVersion)) return [];

  return releaseNotesForPlatform()
    .filter((note) => compareVersions(note.version, currentVersion) <= 0)
    .sort((a, b) => compareVersions(b.version, a.version));
};
