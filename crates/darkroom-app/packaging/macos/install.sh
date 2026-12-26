#!/usr/bin/env bash
# Assemble Darkroom.app around the built binary and register the `.darkroom`
# and `.darkroomz` associations. Run after `cargo build --release`; the bundle's executable is a
# symlink onto the build output, so no binary is installed. Re-runnable.
#
# All users:  sudo APP_DIR=/Applications crates/darkroom-app/packaging/macos/install.sh
# DARKROOM_BIN names another binary, by a path or by its name on PATH.
# Undo:       lsregister -u <bundle> && rm -rf <bundle>
set -euo pipefail

# The absolute path of the program $1 names, a path relative to the caller or a name on PATH; a link
# stays one, which outlives an upgrade of what it names.
resolve() {
  local bin dir
  bin=$(command -v -- "$1") && dir=$(cd "$(dirname "$bin")" && pwd) &&
    printf '%s/%s\n' "$dir" "$(basename "$bin")"
}

# Absolute, as a bundle names its executable by a file, and before the `cd`, which a relative path
# would not survive.
BIN=
if [ -n "${DARKROOM_BIN:-}" ]; then
  BIN=$(resolve "$DARKROOM_BIN") || { echo "error: DARKROOM_BIN is no program: $DARKROOM_BIN" >&2; exit 1; }
else
  BIN=$(resolve darkroom || true)
fi
# Read against the caller's folder, which the `cd` leaves.
case "${APP_DIR:-/}" in /*) ;; *) APP_DIR=$PWD/$APP_DIR ;; esac
cd "$(dirname "$0")"

# APP_ID and UTIS must match Info.plist — nothing else ties the two together.
APP_ID=com.cssodessa.darkroom
UTIS=(com.cssodessa.darkroom.project com.cssodessa.darkroom.compressed-project)
APP="${APP_DIR:-$HOME/Applications}/Darkroom.app"
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

[ -x "$LSREGISTER" ] || { echo "error: no lsregister — this is a macOS script" >&2; exit 1; }

if [ -z "$BIN" ]; then
  for candidate in ../../../../target/{release,debug}/darkroom; do
    if [ -x "$candidate" ]; then
      BIN=$(resolve "$candidate")
      break
    fi
  done
fi
# Fatal, unlike on Linux: a bundle with a missing executable still claims the types.
if [ -z "$BIN" ]; then
  echo "error: no darkroom binary on PATH or in target/; run cargo build --release" >&2
  exit 1
fi
# Its version, which Info.plist omits, also proves that it runs: a link to one that does not is no
# result, and the bundle in place stays.
VERSION=$("$BIN" --version | awk 'NR==1{print $NF}') || VERSION=
[ -n "$VERSION" ] || { echo "error: $BIN does not run" >&2; exit 1; }

# Re-runnable means rm -rf, so check the bundle is ours first.
if [ -e "$APP" ]; then
  found=$(plutil -extract CFBundleIdentifier raw -o - "$APP/Contents/Info.plist" 2>/dev/null || true)
  [ "$found" = "$APP_ID" ] || { echo "error: $APP exists and is '${found:-unknown}', not $APP_ID" >&2; exit 1; }
  # A program inside the bundle goes with it, and the new one would link to itself. The first path
  # finds a link into the bundle, the second the bundle's own link.
  inside="$(readlink -f "$APP")/"
  for real in "$(readlink -f "$BIN")" "$(cd -P "$(dirname "$BIN")" && pwd -P)/"; do
    case "$real" in
      "$inside"*)
        echo "error: $BIN is this bundle's own program; name another with DARKROOM_BIN" >&2
        exit 1
        ;;
    esac
  done
  rm -rf "$APP"
fi

echo "installing $APP -> $BIN"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp Info.plist "$APP/Contents/Info.plist"
cp ../../../darkroom/assets/icons/darkroom.icns "$APP/Contents/Resources/darkroom.icns"
printf 'APPL????' >"$APP/Contents/PkgInfo" # type code + unset creator code
ln -sfn "$BIN" "$APP/Contents/MacOS/darkroom"
plutil -replace CFBundleShortVersionString -string "$VERSION" "$APP/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$VERSION" "$APP/Contents/Info.plist"

# `-lint` catches plist errors that would register a bundle whose claim does nothing. `duti`
# matters only once something else claims the type; else `LSHandlerRank: Owner` settles it.
"$LSREGISTER" -f -lint "$APP"
if command -v duti >/dev/null; then
  for uti in "${UTIS[@]}"; do
    duti -s "$APP_ID" "$uti" all 2>/dev/null || true
  done
fi

# Read the database back so an unregistrable bundle cannot look installed.
dump=$("$LSREGISTER" -dump 2>/dev/null || true)
if ! grep -Fq "$APP" <<<"$dump"; then
  echo "warning: $APP never reached the database — is $BIN reachable?" >&2
else
  for uti in "${UTIS[@]}"; do
    if grep -Fq "$uti" <<<"$dump"; then
      echo "done: $uti -> $APP"
    else
      echo "warning: nothing claims $uti — check UTExportedTypeDeclarations" >&2
    fi
  done
fi
