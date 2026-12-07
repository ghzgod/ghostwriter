#!/usr/bin/env bash
# Release build that keeps the builder's home path, user name and checkout
# path out of the binary (panic locations, __FILE__, asserts). Extra
# arguments go to `tauri build`:
#   bun run build:release -- --bundles app
set -eu
here="$(cd "$(dirname "$0")" && pwd -P)"
eval "$("$here/path-remap-env.sh" --shell)"
cd "$here/.."
exec bun run tauri build "$@"
