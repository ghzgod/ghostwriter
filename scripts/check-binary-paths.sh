#!/usr/bin/env bash
# Fails when a built app, binary or directory still contains the builder's
# home directory, user name as a path component, or the checkout path.
#   scripts/check-binary-paths.sh <path>...     (a .app, a binary, or a directory)
#   scripts/check-binary-paths.sh --built <target-dir>  (everything a build left there)
#   scripts/check-binary-paths.sh --self-test
# Matches are shown with the sensitive part replaced, so logs stay clean.
set -u

home="${HOME:-${USERPROFILE:-}}"
user="${USER:-${USERNAME:-$(id -un 2>/dev/null || true)}}"
here="$(cd "$(dirname "$0")" && pwd -P)"
repo="$(dirname "$here")"

needles="" # one "needle<TAB>label" per line
nl='
'
tab="$(printf '\t')"
addn() { [ -n "$1" ] && needles="$needles$1$tab$2$nl"; return 0; }
add_forms() { # <path> <label>: path plus its Windows spellings
  addn "${1%/}" "$2"
  if command -v cygpath >/dev/null 2>&1; then
    addn "$(cygpath -m "$1" 2>/dev/null)" "$2"
    addn "$(cygpath -w "$1" 2>/dev/null)" "$2"
  fi
}

build_needles() {
  needles=""
  case "$home" in "" | "/") ;; *) add_forms "$home" "<HOME>" ;; esac
  add_forms "$repo" "<REPO>"
  if [ -n "$user" ] && [ "${#user}" -ge 3 ] && [ "$user" != "root" ]; then
    addn "/Users/$user" "/Users/<USER>"
    addn "/home/$user" "/home/<USER>"
    addn "C:\\Users\\$user" "C:\\Users\\<USER>"
    addn "C:/Users/$user" "C:/Users/<USER>"
    addn "/$user/" "/<USER>/"
    addn "\\$user\\" "\\<USER>\\"
  fi
}

dump_strings() { # <file>
  if command -v strings >/dev/null 2>&1; then
    strings -a "$1" 2>/dev/null
  else
    LC_ALL=C grep -a -o '[[:print:]]\{6,\}' "$1" 2>/dev/null
  fi
}

# Replace every needle with its label, literally (no regex).
redact() {
  NEEDLES="$needles" awk '
    BEGIN { n = split(ENVIRON["NEEDLES"], rows, "\n"); m = 0
      for (i = 1; i <= n; i++) { if (rows[i] == "") continue
        split(rows[i], f, "\t"); m++; nd[m] = f[1]; lb[m] = f[2] } }
    { line = $0
      for (i = 1; i <= m; i++) { out = ""; s = line; L = length(nd[i])
        while ((p = index(s, nd[i])) > 0) { out = out substr(s, 1, p - 1) lb[i]; s = substr(s, p + L) }
        line = out s }
      print substr(line, 1, 200) }'
}

scan() { # <path>...; sets total, prints examples
  total=0
  examples=""
  tmp="$(mktemp -d)"
  pat="$tmp/pat"
  printf '%s' "$needles" | awk -F'\t' 'NF { print $1 }' >"$pat"
  for target in "$@"; do
    if [ ! -e "$target" ]; then echo "check-binary-paths: not found: $target" >&2; rm -rf "$tmp"; return 2; fi
    find "$target" -type f -size +0 2>/dev/null | while IFS= read -r f; do
      dump_strings "$f" | grep -F -f "$pat" | sed "s|^|$f\t|" || true
    done >>"$tmp/hits"
  done
  touch "$tmp/hits"
  total="$(wc -l <"$tmp/hits" | tr -d ' ')"
  if [ "$total" -gt 0 ]; then
    files="$(cut -f1 "$tmp/hits" | sort -u | wc -l | tr -d ' ')"
    echo "FAIL: $total string(s) with builder paths in $files file(s)"
    head -5 "$tmp/hits" | cut -f2- | redact | sed 's/^/  /'
  fi
  rm -rf "$tmp"
  [ "$total" -eq 0 ]
}

self_test() {
  build_needles
  d="$(mktemp -d)"
  printf 'clean /cargo/registry/foo/src/lib.rs\n' >"$d/clean.bin"
  if ! scan "$d" >/dev/null; then echo "self-test FAIL: clean file flagged"; rm -rf "$d"; exit 1; fi
  printf '\001\002%s/.cargo/registry/src/x/lib.rs\000' "$home" >"$d/dirty.bin"
  out="$(scan "$d")" && { echo "self-test FAIL: dirty file passed"; rm -rf "$d"; exit 1; }
  case "$out" in *"$home"*) echo "self-test FAIL: output leaks the home path"; rm -rf "$d"; exit 1 ;; esac
  rm -rf "$d"
  echo "self-test ok"
}

if [ "${1:-}" = "--self-test" ]; then self_test; exit $?; fi
if [ "${1:-}" = "--built" ]; then
  # Bundles, release binaries and the speech libraries linked into them.
  dir="${2:-src-tauri/target}"
  targets=()
  while IFS= read -r t; do targets+=("$t"); done < <(
    find "$dir" -maxdepth 5 -type d -name bundle
    find "$dir" -maxdepth 4 -type f \( -name ghostwriter -o -name ghostwriter.exe \) -path '*release*'
    find "$dir" -type f -path '*/release/build/*' \( -name 'libtranscribe*' -o -name 'libggml*' -o -name 'transcribe*.dll' -o -name 'ggml*.dll' \)
  )
  [ "${#targets[@]}" -gt 0 ] || { echo "check-binary-paths: no build output in $dir" >&2; exit 1; }
  set -- "${targets[@]}"
fi
if [ "$#" -lt 1 ]; then echo "usage: $0 <path>... | --built <target-dir> | --self-test" >&2; exit 2; fi

build_needles
if scan "$@"; then echo "OK: no builder paths in $*"; exit 0; fi
exit 1
