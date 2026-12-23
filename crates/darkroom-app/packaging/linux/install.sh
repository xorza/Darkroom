#!/usr/bin/env bash
# Wire darkroom into the desktop: launcher icons, the menu entry, and the
# `.darkroom` and `.darkroomz` file associations. Run after `cargo build --release`; installs no
# binary of its own. Re-runnable.
#
# System-wide:  PREFIX=/usr/local sudo crates/darkroom-app/packaging/linux/install.sh
set -euo pipefail
cd "$(dirname "$0")"

# The entry's basename, the icon name, and the window's Wayland app_id / X11 WM_CLASS (in
# `crates/darkroom/src/lib.rs`) are all this one string: the shell pairs window and launcher by it.
APP_ID=com.cssodessa.darkroom
MIMES=(application/x-darkroom application/x-darkroom-compressed)
DATA="${PREFIX:+$PREFIX/share}"
DATA="${DATA:-$HOME/.local/share}"

# GIO silently discards an entry whose Exec binary it cannot resolve, and file managers fall back
# to the parent `text/plain` or `application/zip` handler. Prefer PATH; else bake in the build
# output, which `cargo clean` removes.
BIN="${DARKROOM_BIN:-}"
if [ -z "$BIN" ] && command -v darkroom >/dev/null; then
  BIN=darkroom # bare, so the entry survives the binary being moved
fi
if [ -z "$BIN" ]; then
  for candidate in ../../../../target/{release,debug}/darkroom; do
    if [ -x "$candidate" ]; then
      BIN=$(readlink -f "$candidate")
      break
    fi
  done
fi
if [ -z "$BIN" ]; then
  echo "warning: no darkroom binary on PATH or in target/; the entry stays inert" >&2
  BIN=darkroom
fi

echo "installing into $DATA (Exec=$BIN)"
for n in 16 24 32 48 64 128 256 512; do
  install -Dm644 "../../../darkroom/assets/icons/darkroom-$n.png" "$DATA/icons/hicolor/${n}x${n}/apps/$APP_ID.png"
  for mime in "${MIMES[@]}"; do
    install -Dm644 "../../../darkroom/assets/icons/darkroom-$n.png" \
      "$DATA/icons/hicolor/${n}x${n}/mimetypes/${mime/\//-}.png"
  done
done
install -Dm644 darkroom-mime.xml "$DATA/mime/packages/darkroom.xml"
sed "s|^Exec=darkroom |Exec=$BIN |" "$APP_ID.desktop" |
  install -Dm644 /dev/stdin "$DATA/applications/$APP_ID.desktop"

gtk-update-icon-cache -f -t "$DATA/icons/hicolor" 2>/dev/null || true
update-mime-database "$DATA/mime" 2>/dev/null || true
update-desktop-database "$DATA/applications" 2>/dev/null || true
# Per-user only: this writes the caller's mimeapps.list.
[ -n "${PREFIX:-}" ] || xdg-mime default "$APP_ID.desktop" "${MIMES[@]}" 2>/dev/null || true

# `xdg-mime query default` only reads back the line just written; `gio mime` resolves the entry
# as a file manager does.
for mime in "${MIMES[@]}"; do
  if command -v gio >/dev/null && ! gio mime "$mime" | grep -q "$APP_ID.desktop"; then
    echo "warning: $mime resolves to nothing — is $BIN reachable?" >&2
  else
    echo "done: $mime -> $APP_ID.desktop"
  fi
done
