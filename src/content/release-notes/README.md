# Release Notes

Add user-facing release notes as Markdown files named by app version:

```text
src/content/release-notes/0.8.4.md
src/content/release-notes/2.0.0-beta.7.md
```

Prereleases use the full version, and order follows semver: `2.0.0-beta.2`,
`2.0.0-beta.10`, then `2.0.0`.

To show a note on one platform only, add the platform after the version, for
example `0.8.4.linux.md` (also `macos` or `windows`). On that platform it is
shown after the shared `0.8.4.md`, if there is one.

The update modal shows the highest bundled release note newer than the
persisted `whats_new_last_seen_version` and not newer than the running app
version.

Keep these files to major new features, at most a few lines. Bug fixes and small
changes stay out; a version with nothing major gets no file. Release notes support
paragraphs, headings, lists, links, code, quotes, separators, hard line breaks,
and local images under `/release-notes/...`. Raw HTML is ignored before
rendering.

Place image assets in `public/release-notes/{version}/` and reference them from
Markdown with absolute paths:

```md
![Streaming transcription preview](/release-notes/0.9.0/streaming-transcription.webp)
```

The About page lists every bundled note for the platform, newest first and not
newer than the running version, under Version History.

Publishing a release also puts every note into the update feed
(`scripts/ci/add-release-notes.sh`). When an update is offered, the About page
lists the versions it brings under Software Update, marked Not Installed.
