#!/usr/bin/env bash
set -euo pipefail

package="${1:?package name}"
version="${2:?version}"
binary="${3:?binary path}"
desktop="${4:?desktop file}"
icon="${5:?icon path}"
output="${6:?output .deb path}"
extra_binary="${7:-}"
mime="${8:-}"

root="$(mktemp -d)"
trap 'rm -rf "$root"' EXIT
chmod 0755 "$root"

install -d "$root/DEBIAN" \
  "$root/usr/bin" \
  "$root/usr/share/applications" \
  "$root/usr/share/icons/hicolor/256x256/apps" \
  "$root/usr/share/mime/packages" \
  "$root/usr/share/doc/$package"

install -m 0755 "$binary" "$root/usr/bin/$package"
if [ -n "$extra_binary" ]; then
  install -m 0755 "$extra_binary" "$root/usr/bin/$(basename "$extra_binary")"
fi
install -m 0644 "$desktop" "$root/usr/share/applications/$package.desktop"
install -m 0644 "$icon" "$root/usr/share/icons/hicolor/256x256/apps/$package.png"
if [ -n "$mime" ]; then
  install -m 0644 "$mime" "$root/usr/share/mime/packages/$package.xml"
fi
install -m 0644 LICENSE "$root/usr/share/doc/$package/copyright"

cat > "$root/DEBIAN/control" <<CONTROL
Package: $package
Version: $version
Section: graphics
Priority: optional
Architecture: amd64
Maintainer: Aureus K'Tharr <space-bear-taur@proton.me>
Depends: libc6, libxkbcommon0, libwayland-client0, libx11-6, libxcursor1, libxrandr2, libxi6, libgl1
Conflicts: photobear
Replaces: photobear
Description: ImageBear image editor
 A completely local, pure-Rust raster and vector image editor with layered
 PSD and RPSD support. No account, no AI, no telemetry.
CONTROL

dpkg-deb --build --root-owner-group "$root" "$output" >/dev/null
