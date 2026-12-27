#!/usr/bin/env bash
# Release build that keeps the builder's home path, user name and checkout
# path out of the binary (panic locations, __FILE__, asserts). Extra
# arguments go to `tauri build`:
#   bun run build:release -- --bundles app
#
# On macOS, when GHOSTWRITER_MACOS_P12 and GHOSTWRITER_MACOS_CERT_PASSWORD are
# set, each built app is then signed with that certificate (see
# macos-sign.sh), so it keeps its permissions across updates. Only the app is
# built then, unless --bundles says otherwise: signing comes after bundling, so
# a DMG would hold the unsigned app.
# Asking for one is refused, and so is any --config: the release config makes
# updater files, which would hold the app as it was before it was signed.
set -eu
here="$(cd "$(dirname "$0")" && pwd -P)"
eval "$("$here/path-remap-env.sh" --shell)"
cd "$here/.."
unbundled=''
if [ "$(uname)" = Darwin ] && [ -n "${GHOSTWRITER_MACOS_P12:-}" ]; then
  bundles='' list=''
  for arg in "$@"; do
    case "$arg" in
      --bundles | -b) bundles=1 list=1; continue ;;
      --bundles=*) value="${arg#*=}" ;;
      -b?*) value="${arg#-b}" ;;
      --config | --config=* | -c*)
        echo "A config can ask for updater files, which would hold the app before it is signed: leave out --config, or unset GHOSTWRITER_MACOS_P12." >&2
        exit 1
        ;;
      --no-bundle) unbundled=1 bundles=1 list=; continue ;;
      -*) list=; continue ;;
      *) [ -n "$list" ] || continue; value="$arg" ;;
    esac
    bundles=1
    case "$value" in
      *dmg* | *all*)
        echo "A DMG would hold the unsigned app: use --bundles app, or unset GHOSTWRITER_MACOS_P12 to build an unsigned DMG." >&2
        exit 1
        ;;
    esac
  done
  # First, as what stands after "--" goes to cargo.
  [ -n "$bundles" ] || set -- --bundles=app "$@"
fi
if [ "$(uname)" != Darwin ] || [ -z "${GHOSTWRITER_MACOS_P12:-}" ] || [ -n "$unbundled" ]; then
  exec bun run tauri build "$@"
fi

# Where this build puts the app.
triple='' profile=release next='' cargo_args=''
for arg in "$@"; do
  case "$next" in
    triple) triple="$arg" next='' && continue ;;
    profile) profile="$arg" next='' && continue ;;
  esac
  case "$arg" in
    --) cargo_args=1 ;;
    --target | -t) next=triple ;;
    --target=*) triple="${arg#*=}" ;;
    -t?*) triple="${arg#-t}" ;;
    --debug | -d) [ -n "$cargo_args" ] || profile=debug ;;
    --profile) next=profile ;;
    --profile=*) profile="${arg#*=}" ;;
    --target-dir | --target-dir=*)
      echo "Set CARGO_TARGET_DIR instead of $arg, so the app this build made can be found and signed." >&2
      exit 1
      ;;
  esac
done
[ "$profile" != dev ] || profile=debug
target="$(cargo metadata --manifest-path src-tauri/Cargo.toml --offline --no-deps --format-version 1 |
  bun -e 'console.log(JSON.parse(await Bun.stdin.text()).target_directory)')"
name="$(bun -e 'console.log((await Bun.file("src-tauri/tauri.conf.json").json()).productName)')"
[ -n "$target" ] && [ -n "$name" ]
app="$target/${triple:+$triple/}$profile/bundle/macos/$name.app"

# One signed build at a time: a second would replace the app this one signs.
mkdir -p "$target"
lock="$target/.signed-build.lock"
if ! shlock -f "$lock" -p $$; then
  echo "Another signed build is running in $target." >&2
  exit 1
fi
started="$(mktemp)"
trap 'rm -f "$started" "$lock"' EXIT
bun run tauri build "$@"

# An app left by an earlier build is older than the start of this one.
fresh=''
[ ! -d "$app" ] || fresh="$(find "$app" -type f -newer "$started")"
if [ -z "$fresh" ]; then
  echo "This build left no app at $app, so none was signed." >&2
  exit 1
fi
bash "$here/macos-sign.sh" "$app"
