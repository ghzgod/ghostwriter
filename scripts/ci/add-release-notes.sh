#!/usr/bin/env bash
# Adds the release notes to the updater's latest.json as `releaseNotes`, one
# entry per file: {"2.0.0-beta.7.md": "...", "2.0.0-beta.7.linux.md": "..."}.
set -euo pipefail
feed="${1:?usage: add-release-notes.sh latest.json}"
notes="$(cd "$(dirname "$0")/../../src/content/release-notes" && pwd -P)"

for file in "$notes"/[0-9]*.md; do
  jq -n --arg name "$(basename "$file")" --rawfile text "$file" '{($name): $text}'
done | jq -s 'add' > "$feed.notes"
jq --slurpfile notes "$feed.notes" '. + {releaseNotes: $notes[0]}' "$feed" > "$feed.new"
mv "$feed.new" "$feed"
rm "$feed.notes"
