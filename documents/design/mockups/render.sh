#!/usr/bin/env bash
# Renders each direction's two sheets (#app and #ext) to PNG with the installed Chrome,
# headless, on a throwaway profile. Usage: ./render.sh <out-dir> [name ...]
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
out="${1:?out dir}"; shift
mkdir -p "$out"
profile="$(mktemp -d)"
names=("$@"); [ ${#names[@]} -eq 0 ] && names=(1-lanes 2-night-shift 3-roll-call)
for name in "${names[@]}"; do
  for sheet in app ext; do
    height=1720; [ "$sheet" = ext ] && height=1640
    /opt/google/chrome/chrome --headless=new --no-first-run --disable-gpu --hide-scrollbars \
      --user-data-dir="$profile" --force-device-scale-factor=1.5 --window-size=1240,$height \
      --screenshot="$out/$name-$sheet.png" "file://$here/$name.html#$sheet" >/dev/null 2>&1
    echo "$out/$name-$sheet.png"
  done
done
rm -rf "$profile"
