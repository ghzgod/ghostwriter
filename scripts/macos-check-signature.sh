#!/usr/bin/env bash
# Checks that a macOS app is signed with Ghostwriter's own certificate. macOS
# ties the app's permissions (Accessibility, Microphone, Input Monitoring) to
# it, so an app signed any other way asks for them all again.
#
#   bash scripts/macos-check-signature.sh path/to/Ghostwriter.app
set -eu
app="${1:?usage: macos-check-signature.sh App.app}"
# The SHA-1 of the signing certificate, which every signed copy carries.
certificate=e765d3896f3ef8ce840e2c2db66d6ff27d7eee74
codesign --verify --strict --deep \
  -R="identifier \"app.ghostwriter.desktop\" and certificate leaf = H\"$certificate\"" "$app"
echo "$app is signed with Ghostwriter's certificate"
