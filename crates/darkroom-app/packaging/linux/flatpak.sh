#!/usr/bin/env bash
# Build darkroom with the `release` profile and wrap it in a single-file Flatpak bundle that
# carries the binary, its icons and the `.darkroom` association, so it installs on any distro.
# Unlike install.sh, which points the desktop entry at the last local build. Re-runnable.
#
#   crates/darkroom-app/packaging/linux/flatpak.sh
#   flatpak install --user darkroom.flatpak
#
# Environment:
#   BUNDLE_DIR   where darkroom.flatpak and darkroom.debug are written (default
#                target/<profile>/bundle/linux)
#   PROFILE      cargo profile to build and bundle (default release)
#   BRANCH       flatpak branch to export under (default master)
#   RUNTIME_VER  freedesktop runtime/SDK version (default 25.08)
#   FINISH_ARGS  sandbox permissions, replacing the defaults below
#   SKIP_BUILD   non-empty reuses the existing binary instead of invoking cargo
#
# The compile runs inside the SDK sandbox, not on the host: the runtime's glibc is older than a
# rolling distro's, so a host-built binary would resolve symbols the runtime cannot provide at
# load time. The rust SDK extension is installed below if missing; host ~/.cargo is shared in.
#
# Objects land in target/<profile>. The two toolchains differ in sysroot and libc, so alternating
# a host build with this one rebuilds the graph, and the last to run owns target/<profile>/darkroom.
#
# The thin-LTO, one-codegen-unit release link is long and memory-hungry.
#
# The bundle carries the binary without its debug info, which goes to darkroom.debug beside it,
# linked by debuglink: keep it to symbolicate a crash from this build.
set -euo pipefail
# Read against the caller's folder, which the `cd` leaves.
case "${BUNDLE_DIR:-/}" in /*) ;; *) BUNDLE_DIR=$PWD/$BUNDLE_DIR ;; esac
cd "$(dirname "$0")"
ROOT=$(cd ../../../.. && pwd)

[ "$(uname -s)" = Linux ] || { echo "error: this is a Linux script" >&2; exit 1; }
command -v flatpak >/dev/null || { echo "error: flatpak is not installed" >&2; exit 1; }
command -v objcopy >/dev/null || { echo "error: objcopy (binutils) is not installed" >&2; exit 1; }

# Must match the desktop entry's basename and the window's Wayland app_id (in
# `crates/darkroom/src/lib.rs`): flatpak exports only files named for the app id, and the shell
# pairs window and launcher by it.
APP_ID=com.cssodessa.darkroom
PROFILE="${PROFILE:-release}"
BRANCH="${BRANCH:-master}"
RUNTIME_VER="${RUNTIME_VER:-25.08}"
RUST_EXT=org.freedesktop.Sdk.Extension.rust-stable

# `--profile dev`/`test` build into target/debug; other profiles into a directory of their name.
case "$PROFILE" in
  dev | test) TARGET_DIR="$ROOT/target/debug" ;;
  *) TARGET_DIR="$ROOT/target/$PROFILE" ;;
esac
BIN="$TARGET_DIR/darkroom"

# Staged here whatever BUNDLE_DIR names, as the `rm`s below clear it.
WORK="$TARGET_DIR/bundle/linux"
BUILD="$WORK/build"
REPO="$WORK/repo"
OUT="${BUNDLE_DIR:-$WORK}"
BUNDLE="$OUT/darkroom.flatpak"
DEBUG="$OUT/darkroom.debug"

missing=()
for ref in "org.freedesktop.Platform//$RUNTIME_VER" "org.freedesktop.Sdk//$RUNTIME_VER" \
  "$RUST_EXT//$RUNTIME_VER"; do
  flatpak info "$ref" >/dev/null 2>&1 || missing+=("$ref")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "installing ${missing[*]}"
  # The per-user installation needs no root, but has its own remote list: a system-wide flathub is
  # not visible from it.
  flatpak remote-add --user --if-not-exists flathub https://flathub.org/repo/flathub.flatpakrepo
  flatpak install --user --noninteractive flathub "${missing[@]}"
fi

if [ -z "${SKIP_BUILD:-}" ]; then
  echo "building darkroom (--profile $PROFILE, inside $RUST_EXT//$RUNTIME_VER)"
  # lens turns on lumos/ml, so ort-sys downloads a static onnxruntime and emits an absolute -L
  # into this cache. The sandbox must mount it or the link fails on the missing library. Created
  # first: --filesystem silently skips a path that does not exist.
  ORT_CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/ort.pyke.io"
  mkdir -p "$ORT_CACHE"
  # A throwaway prefix: build-init wants a directory it owns.
  rm -rf "$WORK/sdk"
  # Under its own id, not $APP_ID: `flatpak build` names its systemd scope after the id, and the
  # shell reads a scope matching an installed desktop entry as that app launching.
  flatpak build-init --sdk-extension="$RUST_EXT" \
    "$WORK/sdk" "$APP_ID.Build" org.freedesktop.Sdk org.freedesktop.Platform "$RUNTIME_VER"
  # cargo finds .cargo/config.toml from the working directory, not --manifest-path, so the
  # workspace's rustflags apply only if the sandbox starts here.
  (cd "$ROOT" && flatpak build \
    --share=network \
    --filesystem="$ROOT" \
    --filesystem="${CARGO_HOME:-$HOME/.cargo}" \
    --filesystem="$ORT_CACHE" \
    --env=PATH="/usr/lib/sdk/rust-stable/bin:/app/bin:/usr/bin" \
    --env=CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
    "$WORK/sdk" \
    cargo build --profile "$PROFILE" -p darkroom-app)
fi

[ -x "$BIN" ] || { echo "error: no binary at $BIN" >&2; exit 1; }

rm -rf "$BUILD"

echo "assembling $BUILD"
flatpak build-init "$BUILD" "$APP_ID" org.freedesktop.Sdk org.freedesktop.Platform "$RUNTIME_VER"
FILES="$BUILD/files"
# Debug info into its own file; the shipped binary names it by debuglink.
mkdir -p "$FILES/bin" "$OUT"
objcopy --only-keep-debug "$BIN" "$DEBUG"
objcopy --strip-debug --add-gnu-debuglink="$DEBUG" "$BIN" "$FILES/bin/darkroom"
chmod 755 "$FILES/bin/darkroom"
for n in 16 24 32 48 64 128 256 512; do
  install -Dm644 "../../../darkroom/assets/icons/darkroom-$n.png" "$FILES/share/icons/hicolor/${n}x${n}/apps/$APP_ID.png"
done
# Exec stays bare: flatpak rewrites it at export into a `flatpak run` line.
install -Dm644 "$APP_ID.desktop" "$FILES/share/applications/$APP_ID.desktop"

# install.sh drops a mime icon into the theme's `mimetypes` directories, but flatpak exports only
# files named for the app id. Naming the app's icon in the type declaration goes through an
# exported file instead.
MIME_XML=$(sed "s|<sub-class-of|<icon name=\"$APP_ID\"/>\n    <sub-class-of|" darkroom-mime.xml)
case "$MIME_XML" in
  *"<icon name=\"$APP_ID\"/>"*) ;;
  *) echo "error: darkroom-mime.xml no longer has the anchor the icon is spliced onto" >&2; exit 1 ;;
esac
printf '%s\n' "$MIME_XML" | install -Dm644 /dev/stdin "$FILES/share/mime/packages/$APP_ID.xml"

# Ask the binary, not Cargo.toml: it describes what was packaged and proves the copy runs under
# the runtime it ships against: a bundle that does not is no result.
VERSION=$(flatpak build "$BUILD" /app/bin/darkroom --version | awk 'NR==1{print $NF}') || VERSION=
[ -n "$VERSION" ] || { echo "error: the bundled binary does not run" >&2; exit 1; }

# Wayland with an X11 fallback (which needs ipc for MIT-SHM), the GPU for wgpu's vulkan backend,
# and $HOME for the files the editor opens. Portals need no permission of their own.
read -ra finish <<<"${FINISH_ARGS:---socket=wayland --socket=fallback-x11 --share=ipc --device=dri --filesystem=home}"
flatpak build-finish "$BUILD" --command=darkroom "${finish[@]}"

echo "exporting to $REPO"
flatpak build-export "$REPO" "$BUILD" "$BRANCH"
# Without the runtime repo the bundle installs only where the freedesktop runtime already is.
flatpak build-bundle --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo \
  "$REPO" "$BUNDLE" "$APP_ID" "$BRANCH"

echo "done: $BUNDLE ($(du -h "$BUNDLE" | awk '{print $1}'), version $VERSION)"
echo "      flatpak install --user $BUNDLE"
echo "debug info: $DEBUG"

# wgpu reaches the GPU through the runtime's driver extension, which flatpak picks by exact host
# driver version; a mismatch drops it to llvmpipe or fails at run time.
if [ -r /sys/module/nvidia/version ]; then
  GL="org.freedesktop.Platform.GL.nvidia-$(tr . - </sys/module/nvidia/version)"
  flatpak info "$GL" >/dev/null 2>&1 ||
    echo "note: host nvidia driver has no runtime counterpart — flatpak install --user flathub $GL" >&2
fi
