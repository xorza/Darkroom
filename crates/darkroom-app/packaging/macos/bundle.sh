#!/usr/bin/env bash
# Build darkroom with the `release` profile and assemble a self-contained Darkroom.app. Unlike
# install.sh, which symlinks a dev build, this copies the binary in, so the bundle is movable.
# Re-runnable.
#
#   crates/darkroom-app/packaging/macos/bundle.sh
#
# Environment:
#   BUNDLE_DIR   where Darkroom.app is written (default target/<profile>/bundle/macos)
#   PROFILE      cargo profile to build and bundle (default release)
#   CODESIGN_ID  signing identity; `-` is ad-hoc (default), empty skips signing
#   SKIP_BUILD   non-empty reuses the existing binary instead of invoking cargo
#
# The icon is made by crates/darkroom/scripts/generate-icons.sh.
#
# The thin-LTO, one-codegen-unit release link is long and memory-hungry.
#
# The debug info goes to darkroom.dSYM beside the binary and stays out of the bundle: keep it to
# symbolicate a crash report from this build.
set -euo pipefail
# Read against the caller's folder, which the `cd` leaves.
case "${BUNDLE_DIR:-/}" in /*) ;; *) BUNDLE_DIR=$PWD/$BUNDLE_DIR ;; esac
cd "$(dirname "$0")"
ROOT=$(cd ../../../.. && pwd)

[ "$(uname -s)" = Darwin ] || { echo "error: this is a macOS script" >&2; exit 1; }

# Must match Info.plist's CFBundleIdentifier; the check below guards `rm -rf` on a stray BUNDLE_DIR.
APP_ID=com.cssodessa.darkroom
PROFILE="${PROFILE:-release}"
# `--profile dev`/`test` build into target/debug; other profiles into a directory of their name.
case "$PROFILE" in
  dev | test) TARGET_DIR="$ROOT/target/debug" ;;
  *) TARGET_DIR="$ROOT/target/$PROFILE" ;;
esac
APP="${BUNDLE_DIR:-$TARGET_DIR/bundle/macos}/Darkroom.app"

if [ -z "${SKIP_BUILD:-}" ]; then
  echo "building darkroom (--profile $PROFILE)"
  # `packed` runs dsymutil, moving the debug info to darkroom.dSYM; the profile's own `off` would
  # leave it in object files, which LTO does not keep.
  (cd "$ROOT" && CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=packed \
    cargo build --profile "$PROFILE" -p darkroom-app)
fi

BIN="$TARGET_DIR/darkroom"
[ -x "$BIN" ] || { echo "error: no binary at $BIN" >&2; exit 1; }

if [ -e "$APP" ]; then
  found=$(plutil -extract CFBundleIdentifier raw -o - "$APP/Contents/Info.plist" 2>/dev/null || true)
  [ "$found" = "$APP_ID" ] || { echo "error: $APP exists and is '${found:-unknown}', not $APP_ID" >&2; exit 1; }
  rm -rf "$APP"
fi

echo "assembling $APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp Info.plist "$APP/Contents/Info.plist"
cp ../../../darkroom/assets/icons/darkroom.icns "$APP/Contents/Resources/darkroom.icns"
printf 'APPL????' >"$APP/Contents/PkgInfo" # type code + unset creator code
cp "$BIN" "$APP/Contents/MacOS/darkroom"
# The debug map's symbols are the last debug data in the binary.
strip -S "$APP/Contents/MacOS/darkroom"

# The oldest system the plist states is the one the binary was linked for: on an older one than
# that, dyld refuses it with a missing symbol where Finder would have said why.
PLIST_MIN=$(plutil -extract LSMinimumSystemVersion raw -o - Info.plist)
BIN_MIN=$(otool -l "$APP/Contents/MacOS/darkroom" |
  awk '$2 == "LC_BUILD_VERSION" { build = 1 } build && $1 == "minos" { print $2; build = 0 }')
[ "$BIN_MIN" = "$PLIST_MIN" ] || {
  echo "error: the binary needs macOS ${BIN_MIN:-unknown} and Info.plist states $PLIST_MIN" >&2
  exit 1
}

# Stamp the version Info.plist omits, from the binary, which also proves the copy runs: a bundle
# that does not is no result.
VERSION=$("$APP/Contents/MacOS/darkroom" --version | awk 'NR==1{print $NF}') || VERSION=
[ -n "$VERSION" ] || { echo "error: the bundled binary does not run" >&2; exit 1; }
plutil -replace CFBundleShortVersionString -string "$VERSION" "$APP/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$VERSION" "$APP/Contents/Info.plist"

# The signature covers Info.plist, so it follows the stamping. The linker's ad-hoc signature on
# arm64 covers the executable alone; signing the bundle makes the plist and icon tamper-evident.
ID="${CODESIGN_ID--}"
if [ -z "$ID" ]; then
  NOTE="note: signing was skipped, so this bundle carries only the linker's
      ad-hoc signature on the executable — Gatekeeper blocks it elsewhere."
elif [ "$ID" = "-" ]; then
  echo "signing ad-hoc"
  codesign --force --sign - "$APP"
  NOTE="note: an ad-hoc signature is fine locally, but Gatekeeper blocks the
      bundle on another Mac — set CODESIGN_ID to a Developer ID to ship it."
else
  echo "signing with identity '$ID'"
  # Notarisation requires the hardened runtime and a trusted timestamp.
  codesign --force --options runtime --timestamp --sign "$ID" "$APP"
  NOTE="note: signed for notarisation — submit with \`xcrun notarytool\`, then
      \`xcrun stapler staple\`, before handing the bundle to anyone."
fi
[ -z "$ID" ] || codesign --verify --strict "$APP"

# Catches a plist that parses but says nothing usable, which Launch Services would reject.
plutil -lint -s "$APP/Contents/Info.plist"

echo "done: $APP ($(du -sh "$APP" | awk '{print $1}'), version $VERSION)"
[ -d "$BIN.dSYM" ] && echo "debug info: $BIN.dSYM"
echo "$NOTE"
