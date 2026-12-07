#!/usr/bin/env bash
# Release build that keeps the builder's home path, user name and checkout
# path out of the binary (panic locations, __FILE__, asserts). Extra
# arguments go to `tauri build`:
#   bun run build:release -- --bundles app
#
# On macOS, when GHOSTWRITER_MACOS_P12 and GHOSTWRITER_MACOS_CERT_PASSWORD are
# set, each built app is then signed with that certificate (see
# macos-sign.sh), so it keeps its permissions across updates.
set -eu
here="$(cd "$(dirname "$0")" && pwd -P)"
eval "$("$here/path-remap-env.sh" --shell)"
cd "$here/.."
bun run tauri build "$@"

if [ "$(uname)" = Darwin ] && [ -n "${GHOSTWRITER_MACOS_P12:-}" ]; then
  find src-tauri/target -maxdepth 5 -type d -path '*/bundle/macos/*.app' -prune |
    while IFS= read -r app; do bash "$here/macos-sign.sh" "$app"; done
fi
