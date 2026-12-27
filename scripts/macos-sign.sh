#!/usr/bin/env bash
# Signs a macOS app bundle with a code signing certificate file (.p12), so
# macOS keeps the app's permissions (Accessibility, Microphone, Input
# Monitoring) from one build to the next. Ad-hoc signed builds lose them,
# because macOS then knows the app only by that build's hash.
#
# Signs with rcodesign (https://github.com/indygreg/apple-platform-rs), which
# reads the .p12 directly: no keychain is read, created or changed, and no
# timestamp server is contacted. Install it with
#   cargo install apple-codesign --locked
#
#   GHOSTWRITER_MACOS_P12=/path/to/cert.p12 \
#   GHOSTWRITER_MACOS_CERT_PASSWORD=... \
#   bash scripts/macos-sign.sh path/to/Ghostwriter.app
set -eu
app="${1:?usage: macos-sign.sh App.app}"
p12="${GHOSTWRITER_MACOS_P12:?set GHOSTWRITER_MACOS_P12}"
: "${GHOSTWRITER_MACOS_CERT_PASSWORD:?set GHOSTWRITER_MACOS_CERT_PASSWORD}"
rcodesign="$(command -v rcodesign || echo "$HOME/.cargo/bin/rcodesign")"
[ -x "$rcodesign" ] || { echo "rcodesign not found: cargo install apple-codesign --locked" >&2; exit 1; }
here="$(cd "$(dirname "$0")" && pwd -P)"
entitlements="$here/../src-tauri/Entitlements.plist"

# The password goes through a private file so it never shows in the process
# list.
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
( umask 077; printf '%s' "$GHOSTWRITER_MACOS_CERT_PASSWORD" > "$work/password" )

"$rcodesign" sign --p12-file "$p12" --p12-password-file "$work/password" \
  --code-signature-flags runtime --entitlements-xml-path "$entitlements" \
  --timestamp-url none "$app" >/dev/null
bash "$here/macos-check-signature.sh" "$app"
codesign -d -r- "$app" 2>&1 | grep '^designated'
