#!/usr/bin/env bash
# Prints the environment that keeps the builder's home directory, user name and
# checkout path out of release binaries. Everything is computed from the
# environment and this script's location; nothing is hardcoded.
#
#   scripts/path-remap-env.sh --shell        export lines for `eval`
#   scripts/path-remap-env.sh --github-env   NAME=value lines for $GITHUB_ENV
#
# Rust:  --remap-path-prefix, appended to any flags already set.
# C/C++/ObjC (transcribe-cpp-sys via cmake): -ffile-prefix-map in
#        CFLAGS, CXXFLAGS and OBJCFLAGS.
# clang-cl: /clang:-ffile-prefix-map in CL, which only cl and clang-cl read.
# Later maps win, so the broad one ($HOME) comes first.
set -eu

mode="${1:---shell}"
case "$mode" in --shell | --github-env) ;; *)
  echo "usage: $0 [--shell|--github-env]" >&2
  exit 2
  ;; esac

here="$(cd "$(dirname "$0")" && pwd -P)"
repo="$(dirname "$here")"
repo_logical="$(cd "$(dirname "$0")/.." && pwd)"

home="${HOME:-${USERPROFILE:-}}"
cargo_home="${CARGO_HOME:-$home/.cargo}"
rustup_home="${RUSTUP_HOME:-$home/.rustup}"

pairs=""
add() {
  # add <old> <new>: also adds the Windows spellings when cygpath exists.
  [ -n "$1" ] || return 0
  old="$1"
  old="${old%/}"
  [ -n "$old" ] || return 0
  pairs="$pairs$old=$2
"
  if command -v cygpath >/dev/null 2>&1; then
    for form in -m -w; do
      alt="$(cygpath "$form" "$old" 2>/dev/null || true)"
      [ -n "$alt" ] && [ "$alt" != "$old" ] && pairs="$pairs$alt=$2
"
    done
  fi
  return 0
}

add "$home" /home
if [ -n "${USERPROFILE:-}" ] && [ "${USERPROFILE:-}" != "$home" ]; then
  add "$USERPROFILE" /home
fi
add "$cargo_home/registry/src" /cargo/registry
add "$cargo_home/git/checkouts" /cargo/git
add "$rustup_home" /rustup
add "$repo" /ghostwriter
if [ "$repo_logical" != "$repo" ]; then add "$repo_logical" /ghostwriter; fi

# Drop duplicates, keep order.
pairs="$(printf '%s' "$pairs" | awk 'NF && !seen[$0]++')"

nl='
'
rust_list=""
c_list=""
OLDIFS="$IFS"
IFS="$nl"
for p in $pairs; do
  rust_list="$rust_list--remap-path-prefix=$p$nl"
  case "$p" in
  *[[:space:]]*) echo "path-remap: skipping C flag for a prefix containing whitespace" >&2 ;;
  *) c_list="$c_list$p$nl" ;;
  esac
done
IFS="$OLDIFS"

# C-side flag style: MSVC cl uses /d1trimfile, clang and gcc use -ffile-prefix-map.
os="$(uname -s 2>/dev/null || echo unknown)"
cflag() {
  case "$os" in
  MINGW* | MSYS* | CYGWIN*)
    # Native compilers only see Windows spellings, so the MSYS ones (/c/...)
    # are skipped. Flags start with "-", not "/": Git Bash rewrites values
    # that look like POSIX paths when it starts a Windows program.
    case "${1%%=*}" in /*) return 0 ;; esac
    case "${CC:-}" in
    # For crates built with the plain clang driver (ring); clang-cl ignores
    # it and gets its maps from CL below.
    *clang*) printf '%s' "-fmacro-prefix-map=$1" ;;
    *) printf '%s' "-d1trimfile:${1%%=*}" ;;
    esac
    ;;
  *) printf '%s' "-ffile-prefix-map=$1" ;;
  esac
}
cflags=""
IFS="$nl"
for p in $c_list; do f="$(cflag "$p")"; [ -n "$f" ] && cflags="$cflags $f"; done
IFS="$OLDIFS"
cflags="${cflags# }"

# clang-cl takes -f flags only behind /clang:, which plain clang rejects, so
# its maps go in CL instead of CFLAGS. CL is put at the front of every
# clang-cl command line (_CL_ goes at the end, after cc's "--", where it
# would be read as file names). Git Bash must not rewrite CL as a path.
cl_flags=""
case "$os" in
MINGW* | MSYS* | CYGWIN*)
  case "${CC:-}" in
  *clang*)
    IFS="$nl"
    for p in $c_list; do
      case "$p" in /*) ;; *) cl_flags="$cl_flags /clang:-ffile-prefix-map=$p" ;; esac
    done
    IFS="$OLDIFS"
    ;;
  esac
  ;;
esac
cl_flags="${cl_flags# }"

join_flags() { # existing + new, space separated
  if [ -n "$1" ]; then printf '%s %s' "$1" "$2"; else printf '%s' "$2"; fi
}

q() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
emit() {
  if [ "$mode" = "--shell" ]; then
    printf 'export %s=%s\n' "$1" "$(q "$2")"
  else
    printf '%s=%s\n' "$1" "$2"
  fi
}

if [ "$mode" = "--shell" ]; then
  us="$(printf '\037')"
  if [ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]; then
    base="$CARGO_ENCODED_RUSTFLAGS"
  else
    base="$(printf '%s' "${RUSTFLAGS:-}" | tr -s ' \t' "$us$us" | sed "s/^$us//;s/$us\$//")"
  fi
  add_enc="$(printf '%s' "$rust_list" | awk 'NF' | paste -sd "$us" -)"
  if [ -n "$base" ]; then new="$base$us$add_enc"; else new="$add_enc"; fi
  emit CARGO_ENCODED_RUSTFLAGS "$new"
else
  flat="$(printf '%s' "$rust_list" | awk 'NF' | paste -sd ' ' -)"
  if [ "$(printf '%s' "$flat" | wc -w | tr -d ' ')" != "$(printf '%s' "$rust_list" | awk 'NF' | wc -l | tr -d ' ')" ]; then
    echo "path-remap: a prefix contains whitespace; use release-build.sh instead" >&2
    exit 1
  fi
  emit RUSTFLAGS "$(join_flags "${RUSTFLAGS:-}" "$flat")"
fi
for v in CFLAGS CXXFLAGS OBJCFLAGS; do
  eval "cur=\${$v:-}"
  emit "$v" "$(join_flags "$cur" "$cflags")"
done
if [ -n "$cl_flags" ]; then
  emit CL "$(join_flags "${CL:-}" "$cl_flags")"
  case ";${MSYS2_ENV_CONV_EXCL:-};" in *";CL;"*) ;; *)
    emit MSYS2_ENV_CONV_EXCL "$(printf '%s' "${MSYS2_ENV_CONV_EXCL:+$MSYS2_ENV_CONV_EXCL;}CL")"
    ;; esac
fi
