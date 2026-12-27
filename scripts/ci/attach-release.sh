#!/usr/bin/env bash
# Puts every platform's checked packages on the draft release, writes the
# updater's latest.json for them, and records this run in the draft's notes so
# update-feed.yml can check the run that made these files.
#
#   attach-release.sh <folder with every platform's files>
#
# Needs GH_TOKEN, REPO, RELEASE_ID, VERSION and GITHUB_RUN_ID.
set -euo pipefail
built="$(cd "${1:?folder of built files}" 2>/dev/null && pwd -P)" ||
  { echo "::error::No built files"; exit 1; }
: "${REPO:?}" "${RELEASE_ID:?}" "${VERSION:?}" "${GITHUB_RUN_ID:?}"
here="$(cd "$(dirname "$0")" && pwd -P)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# A Mac job GitHub had no machine for runs again by itself (mac-retry.yml), and
# this job after it.
bash "$here/mac-jobs.sh" fetch "$GITHUB_RUN_ID" "$work/jobs.json"
if [ -n "$(bash "$here/mac-jobs.sh" retry "$work/jobs.json")" ]; then
  echo "::notice::The Mac build is waiting for a machine; files are attached after it"
  exit 0
fi

cd "$built"
# The Mac update archive is published under the name of its architecture.
for suffix in "" .sig; do
  if [ -f "Ghostwriter.app.tar.gz$suffix" ]; then
    mv "Ghostwriter.app.tar.gz$suffix" "Ghostwriter_universal.app.tar.gz$suffix"
  fi
done

mac=Ghostwriter_universal.app.tar.gz
signed=("$mac")
for name in amd64.AppImage aarch64.AppImage amd64.deb arm64.deb \
  x64-setup.exe arm64-setup.exe x64_en-US.msi arm64_en-US.msi; do
  signed+=("Ghostwriter_${VERSION}_$name")
done
for arch in x86_64 aarch64; do
  signed+=("Ghostwriter-${VERSION}-1.$arch.rpm")
done
files=("Ghostwriter_${VERSION}_universal.dmg")
for file in "${signed[@]}"; do
  files+=("$file" "$file.sig")
done

for file in "${files[@]}"; do
  [ -s "$file" ] || { echo "::error::Missing built file: $file"; exit 1; }
done
found=(*)
if [ "${#found[@]}" != "${#files[@]}" ]; then
  echo "::error::Unexpected built files: expected ${#files[@]}, found ${#found[@]}"
  printf '%s\n' "${found[@]}"
  exit 1
fi

# Every package fits its signature before any of them is downloadable: an
# installed app refuses one that doesn't.
for file in "${signed[@]}"; do
  (cd "$here/../.." && node scripts/ci/verify-update.mjs "$built/$file")
done

# Each platform, and each installer type, with the file it updates from. An
# installed app asks for its own installer type first.
url="https://github.com/$REPO/releases/download/v$VERSION"
while read -r platform file; do
  jq -n --arg platform "$platform" --arg url "$url/$file" --rawfile sig "$file.sig" \
    '{($platform): {signature: ($sig | gsub("[[:space:]]+$"; "")), url: $url}}'
done >"$work/platforms" <<LIST
darwin-aarch64 $mac
darwin-x86_64 $mac
darwin-aarch64-app $mac
darwin-x86_64-app $mac
linux-x86_64 Ghostwriter_${VERSION}_amd64.AppImage
linux-aarch64 Ghostwriter_${VERSION}_aarch64.AppImage
linux-x86_64-appimage Ghostwriter_${VERSION}_amd64.AppImage
linux-aarch64-appimage Ghostwriter_${VERSION}_aarch64.AppImage
linux-x86_64-deb Ghostwriter_${VERSION}_amd64.deb
linux-aarch64-deb Ghostwriter_${VERSION}_arm64.deb
linux-x86_64-rpm Ghostwriter-${VERSION}-1.x86_64.rpm
linux-aarch64-rpm Ghostwriter-${VERSION}-1.aarch64.rpm
windows-x86_64 Ghostwriter_${VERSION}_x64-setup.exe
windows-aarch64 Ghostwriter_${VERSION}_arm64-setup.exe
windows-x86_64-nsis Ghostwriter_${VERSION}_x64-setup.exe
windows-aarch64-nsis Ghostwriter_${VERSION}_arm64-setup.exe
windows-x86_64-msi Ghostwriter_${VERSION}_x64_en-US.msi
windows-aarch64-msi Ghostwriter_${VERSION}_arm64_en-US.msi
LIST
jq -s --arg version "$VERSION" \
  '{version: $version, notes: "", pub_date: (now | todate), platforms: add}' \
  "$work/platforms" >"$work/latest.json"

# A published release is never changed: people and the updater already rely on
# its files. Someone can publish it at any moment, so this runs before every
# change.
require_draft() {
  local state
  state="$(gh api "repos/$REPO/releases/$RELEASE_ID" --jq '"\(.draft) \(.tag_name)"')"
  if [ "$state" != "true v$VERSION" ]; then
    echo "::error::Release $RELEASE_ID is not the draft of v$VERSION (draft and tag: $state), so it is left as it is"
    exit 1
  fi
}

# By release id, since drafts can share a tag. A file left by an earlier
# attempt is replaced.
gh api --paginate "repos/$REPO/releases/$RELEASE_ID/assets?per_page=100" \
  --jq '.[] | "\(.id)\t\(.name)"' >"$work/assets"
for file in "${files[@]}" "$work/latest.json"; do
  name="${file##*/}"
  old="$(awk -F '\t' -v name="$name" '$2 == name { print $1 }' "$work/assets")"
  if [ -n "$old" ]; then
    require_draft
    gh api -X DELETE "repos/$REPO/releases/assets/$old"
  fi
  require_draft
  gh api -X POST -H "Content-Type: application/octet-stream" \
    "https://uploads.github.com/repos/$REPO/releases/$RELEASE_ID/assets?name=$name" \
    --input "$file" >/dev/null
  echo "Attached $name"
done

# Last, so only a draft that holds every file names a run.
gh api "repos/$REPO/releases/$RELEASE_ID" --jq '.body // ""' |
  sed '/<!-- build-run: [0-9]* -->/d' >"$work/body"
printf '\n<!-- build-run: %s -->\n' "$GITHUB_RUN_ID" >>"$work/body"
require_draft
gh api -X PATCH "repos/$REPO/releases/$RELEASE_ID" \
  -f tag_name="v$VERSION" -F body=@"$work/body" >/dev/null
