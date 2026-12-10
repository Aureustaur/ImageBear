#!/usr/bin/env bash
# Installs the ImageBear release AppImage into the user's home directory with a
# desktop entry and icon, so a fresh machine needs no root access and no manual
# copying. Run it again to update; the previous build is kept for a rollback.
#
# usage: install-appimage.sh [TAG] [--dir DIR] [--repo OWNER/NAME]
set -euo pipefail

repo="${IMAGEBEAR_REPO:-Aureustaur/ImageBear}"
asset="imagebear-linux-x86_64.AppImage"
tag=""
dir="${IMAGEBEAR_DIR:-$HOME/Applications/ImageBear}"

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/.." && pwd)"

usage() {
  sed -n '2,6p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
  exit "${1:-0}"
}

die() {
  printf 'install-appimage: %s\n' "$*" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dir)
      [ "$#" -ge 2 ] || usage 2
      dir="$2"
      shift 2
      ;;
    --repo)
      [ "$#" -ge 2 ] || usage 2
      repo="$2"
      shift 2
      ;;
    --tag)
      [ "$#" -ge 2 ] || usage 2
      tag="$2"
      shift 2
      ;;
    -h | --help) usage 0 ;;
    -*)
      printf 'install-appimage: unknown option %s\n' "$1" >&2
      exit 2
      ;;
    *)
      [ -z "$tag" ] || die "only one tag may be given"
      tag="$1"
      shift
      ;;
  esac
done

for tool in curl sha256sum find install; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is required"
done

[ "$(uname -s)" = Linux ] || die "the AppImage runs on Linux only"
[ "$(uname -m)" = x86_64 ] || die "the release AppImage is x86_64 only, got $(uname -m)"

if [ -z "$tag" ]; then
  tag="$(curl -fsSL --retry 2 --max-time 30 \
    -H 'User-Agent: imagebear-install' \
    "https://api.github.com/repos/$repo/releases/latest" |
    sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)" ||
    die "cannot reach GitHub"
  [ -n "$tag" ] || die "the release response had no tag"
fi
case "$tag" in
  v[0-9]*) ;;
  *) die "the tag must look like vX.Y.Z, got $tag" ;;
esac

app_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
icon_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
pixmap_dir="${XDG_DATA_HOME:-$HOME/.local/share}/pixmaps"

tmp="$(mktemp -d "${TMPDIR:-/tmp}/imagebear-install.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
base="https://github.com/$repo/releases/download/$tag"

printf 'Downloading ImageBear %s\n' "$tag"
curl -fsSL --retry 2 --max-time 300 -o "$tmp/$asset" "$base/$asset" ||
  die "downloading $tag failed"
curl -fsSL --retry 2 --max-time 30 -o "$tmp/sums" "$base/SHA256SUMS-$asset.txt" ||
  die "downloading the checksum for $tag failed"
(cd "$tmp" && sha256sum -c sums >/dev/null) ||
  die "checksum mismatch for $tag"

mkdir -p "$dir/releases"
install -m 755 "$tmp/$asset" "$dir/releases/ImageBear-$tag.AppImage"
ln -sfn "releases/ImageBear-$tag.AppImage" "$dir/current"
printf '%s\n' "$tag" >"$dir/installed-tag"

# Keep the two newest builds so a bad release can be rolled back by hand.
find "$dir/releases" -maxdepth 1 -name 'ImageBear-*.AppImage' -printf '%T@ %p\n' |
  sort -rn | tail -n +3 | cut -d' ' -f2- | while read -r old; do
  rm -f "$old"
done

# The icon lives in the icon theme, not in the install directory, so replacing
# the AppImage or clearing that directory cannot lose it. The AppImage carries
# the artwork; the checkout art is the fallback.
src=""
work="$(mktemp -d "${TMPDIR:-/tmp}/imagebear-icon.XXXXXX")"
if (cd "$work" && "$dir/current" --appimage-extract \
  'usr/share/icons/hicolor/256x256/apps/*.png' >/dev/null 2>&1); then
  src="$(find "$work/squashfs-root" -name '*.png' -print -quit 2>/dev/null || true)"
fi
if [ -z "$src" ] && [ -f "$root/assets/imagebear-icon.png" ]; then
  src="$root/assets/imagebear-icon.png"
fi
if [ -n "$src" ]; then
  install -Dm644 "$src" "$icon_dir/imagebear.png"
  install -Dm644 "$src" "$pixmap_dir/imagebear.png"
else
  printf 'install-appimage: no icon found, the launcher will use a generic icon\n' >&2
fi
rm -rf "$work"

mkdir -p "$app_dir"
cat >"$app_dir/imagebear-release.desktop" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=ImageBear (release)
GenericName=Image Editor
Comment=Completely local raster and vector image editor with no account and no AI
Exec="$dir/current" %F
TryExec=$dir/current
Icon=imagebear
Terminal=false
Categories=Graphics;2DGraphics;RasterGraphics;VectorGraphics;
MimeType=image/png;image/jpeg;image/webp;image/tiff;image/bmp;image/gif;image/svg+xml;application/x-imagebear;
Keywords=photo;image;editor;paint;svg;psd;raster;
StartupNotify=true
StartupWMClass=imagebear
EOF
chmod 644 "$app_dir/imagebear-release.desktop"

if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "$app_dir/imagebear-release.desktop" ||
    printf 'install-appimage: the desktop entry did not validate\n' >&2
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -f -t \
    "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor" 2>/dev/null || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q "$app_dir" 2>/dev/null || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

printf 'Installed ImageBear %s\n' "$tag"
printf '  app:   %s\n' "$dir/current"
printf '  entry: %s\n' "$app_dir/imagebear-release.desktop"
printf '  icon:  %s\n' "$icon_dir/imagebear.png"
