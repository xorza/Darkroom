#!/usr/bin/env bash
#
# fetch-test-data.sh — download the lumos test-data bundle (real RAW/FITS frames and other fixtures
# too large to commit) and unpack it into the gitignored test_data/ at the crate root.
#
# Source: https://cssodessa.com/lumos_data.7z (password-protected 7z archive)
#
# Requires a 7-Zip binary (7zz, 7z, or 7za) on PATH: brew install sevenzip
#
# Usage:
#   scripts/fetch-test-data.sh           # fetch + unpack (skips if already present)
#   scripts/fetch-test-data.sh --force   # re-download and replace test_data/lumos_data/
#
# Idempotent: an existing test_data/lumos_data/ is left untouched unless --force.

set -euo pipefail

URL="https://cssodessa.com/lumos_data.7z"
PASSWORD='mv4Vs4Q58{(1'
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/test_data"
DATASET="$DEST/lumos_data"
ARCHIVE="$ROOT/.tmp/lumos_data.7z"
UNPACK="$ROOT/.tmp/unpack.$$"

FORCE=0
case "${1:-}" in
  --force) FORCE=1 ;;
  "")      ;;
  *) echo "unknown option: $1" >&2; exit 2 ;;
esac

if [ -d "$DATASET" ] && [ "$FORCE" -eq 0 ]; then
  echo "test_data/lumos_data/ already present — nothing to do (use --force to refresh)."
  exit 0
fi

SEVENZIP=""
for bin in 7zz 7z 7za; do
  if command -v "$bin" >/dev/null 2>&1; then SEVENZIP="$bin"; break; fi
done
if [ -z "$SEVENZIP" ]; then
  echo "error: no 7-Zip binary found (looked for 7zz, 7z, 7za)." >&2
  echo "       install it with: brew install sevenzip" >&2
  exit 1
fi

mkdir -p "$(dirname "$ARCHIVE")" "$DEST"

echo "Downloading $URL"
curl -fL --progress-bar -o "$ARCHIVE.part" "$URL"
mv -f "$ARCHIVE.part" "$ARCHIVE"

echo "Unpacking"
trap 'rm -rf "$UNPACK"' EXIT
"$SEVENZIP" x -y -p"$PASSWORD" -o"$UNPACK" "$ARCHIVE"
if [ ! -d "$UNPACK/lumos_data" ]; then
  echo "error: the archive holds no lumos_data/." >&2
  exit 1
fi

# The old dataset goes only once the new one is whole.
rm -rf "$DATASET"
mv "$UNPACK/lumos_data" "$DATASET"

echo "Done. test_data/lumos_data/ populated from $(basename "$URL")."
