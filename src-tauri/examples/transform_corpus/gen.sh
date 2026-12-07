#!/bin/bash
# Renders clips.tsv into 16 kHz mono 16-bit WAVs plus reference texts.
# Generator only: audio goes to the output directory, never into the repo.
#   gen.sh [outdir]      default /tmp/gw_transform_corpus
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="${1:-/tmp/gw_transform_corpus}"
mkdir -p "$out"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
while IFS=$'\t' read -r name spoken ref; do
  [[ -z "$name" || "$name" == \#* ]] && continue
  say_text="${spoken//\~/[[slnc 900]]}"
  nice -n 15 say -o "$tmp/$name.aiff" "$say_text"
  afconvert -f WAVE -d LEI16@16000 -c 1 "$tmp/$name.aiff" "$out/$name.wav"
  printf '%s\n' "$ref" > "$out/$name.txt"
done < "$here/clips.tsv"
echo "wrote $(ls "$out"/*.wav | wc -l | tr -d ' ') clips to $out"
