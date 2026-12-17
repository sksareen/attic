#!/bin/sh
# Usage: update-formula.sh <version> [output-file]
# Fills version and sha256s from the release's .sha256 files.
# <version> may be given with or without the leading "v".
set -eu
[ $# -ge 1 ] || { echo "usage: $0 <version> [output-file]" >&2; exit 2; }
ver="${1#v}"
here=$(cd "$(dirname "$0")" && pwd)
out="${2:-$here/attic.rb}"
base="${ATTIC_DOWNLOAD_BASE:-https://github.com/sksareen/attic/releases/download/v${ver}}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Template is read from attic.rb next to this script; placeholders are
# replaced in a copy, so rerunning on an already-filled file needs the
# original template (use git checkout to restore it).
cp "$here/attic.rb" "$tmp/attic.rb"
if ! grep -q VERSION_PLACEHOLDER "$tmp/attic.rb"; then
  echo "attic.rb has no placeholders left; restore the template first." >&2
  exit 1
fi
sed "s/VERSION_PLACEHOLDER/${ver}/" "$tmp/attic.rb" > "$tmp/a1"

for t in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu; do
  key=$(printf '%s' "$t" | tr 'a-z-' 'A-Z_')
  curl -fsSL "$base/attic-$t.tar.gz.sha256" -o "$tmp/$t.sha256"
  sum=$(cut -d ' ' -f 1 "$tmp/$t.sha256" | head -n 1)
  [ ${#sum} -eq 64 ] || { echo "bad checksum for $t" >&2; exit 1; }
  sed "s/SHA256_${key}/${sum}/" "$tmp/a1" > "$tmp/a2"
  mv "$tmp/a2" "$tmp/a1"
done
cp "$tmp/a1" "$out"
echo "wrote $out for v${ver}"
