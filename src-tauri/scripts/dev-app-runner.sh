#!/usr/bin/env bash
# Cargo runner for macOS (see .cargo/config.toml).
#
# `cargo run` / `tauri dev` would exec the bare target/debug/ghostwriter, which
# macOS shows as a generic "exec" icon named "ghostwriter". This wraps the
# binary in target/debug/Ghostwriter.app (the executable is a hard link, so a
# rebuild is picked up) and execs it from inside the bundle. Anything that is
# not the main binary (test binaries, examples) is run unchanged.
set -euo pipefail

bin="$1"

if [[ "$(basename "$bin")" != "ghostwriter" || "$bin" == */deps/* ]]; then
  exec "$@"
fi

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
tauri_dir="$(cd "$script_dir/.." && pwd)"
bin_dir="$(cd "$(dirname "$bin")" && pwd)"
bin="$bin_dir/$(basename "$bin")"
app="$bin_dir/Ghostwriter.app"
contents="$app/Contents"

mkdir -p "$contents/MacOS" "$contents/Resources"

# Executable: hard link (same inode as the cargo output), copy as a fallback.
# Replaced atomically through a temp name so a running instance is never
# half-written.
tmp="$contents/MacOS/.Ghostwriter.$$"
rm -f "$tmp"
ln "$bin" "$tmp" 2>/dev/null || cp -p "$bin" "$tmp"
mv -f "$tmp" "$contents/MacOS/Ghostwriter"

cp -f "$tauri_dir/icons/icon.icns" "$contents/Resources/icon.icns"

# Tauri resolves bundled resources in a bundle at Contents/Resources, but next
# to the exe when it sits in target/<profile>. `tauri-build` stages them in
# target/<profile>/resources, so point the bundle at that directory.
ln -sfn "../../../resources" "$contents/Resources/resources"

python3 -I - "$tauri_dir" "$contents/Info.plist" <<'PY'
import json, plistlib, sys

tauri_dir, out = sys.argv[1], sys.argv[2]
with open(f"{tauri_dir}/tauri.conf.json") as f:
    conf = json.load(f)

plist = {
    "CFBundleName": "Ghostwriter",
    "CFBundleDisplayName": "Ghostwriter",
    "CFBundleExecutable": "Ghostwriter",
    "CFBundleIdentifier": conf["identifier"],
    "CFBundleIconFile": "icon",
    "CFBundlePackageType": "APPL",
    "CFBundleInfoDictionaryVersion": "6.0",
    "CFBundleShortVersionString": conf.get("version", "0.0.0"),
    "CFBundleVersion": conf.get("version", "0.0.0"),
    "NSHighResolutionCapable": True,
    "LSMinimumSystemVersion": conf.get("bundle", {}).get("macOS", {}).get("minimumSystemVersion", "10.15"),
}
# Usage descriptions and any other keys the release bundle gets from Info.plist.
with open(f"{tauri_dir}/Info.plist", "rb") as f:
    plist.update(plistlib.load(f))

tmp = out + ".tmp"
with open(tmp, "wb") as f:
    plistlib.dump(plist, f)
import os
os.replace(tmp, out)
PY

exec "$contents/MacOS/Ghostwriter" "${@:2}"
