#!/usr/bin/env bash
# Builds the x86_64 AppImage from an already built release binary.
#
# linuxdeploy, appimagetool, and the AppImage runtime are MIT-licensed packaging
# tools. They are downloaded here at pinned versions with checksum verification.
set -euo pipefail

usage() {
  printf 'usage: build-appimage.sh BINARY OUTPUT.AppImage [DESKTOP ICON METAINFO]\n' >&2
  exit 2
}

[ "$#" -ge 2 ] || usage
binary="$1"
output="$2"
desktop="${3:-packaging/imagebear.desktop}"
icon="${4:-assets/imagebear-icon.png}"
metainfo="${5:-packaging/io.github.morganlowe.ImageBear.metainfo.xml}"
app_id="io.github.morganlowe.ImageBear"
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/.." && pwd)"

die() {
  printf 'build-appimage: %s\n' "$*" >&2
  exit 1
}

device="$(uname -m)"
[ "$device" = x86_64 ] || die "only x86_64 is supported, got $device"

resolve() {
  case "$1" in
    /*) printf '%s' "$1" ;;
    *) printf '%s/%s' "$root" "$1" ;;
  esac
}
desktop="$(resolve "$desktop")"
icon="$(resolve "$icon")"
metainfo="$(resolve "$metainfo")"

for file in "$binary" "$desktop" "$icon" "$metainfo"; do
  [ -f "$file" ] || die "missing file: $file"
done
[ -x "$binary" ] || die "binary is not executable: $binary"

for tool in patchelf file curl sha256sum; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is required"
done

version="${IMAGEBEAR_VERSION:-}"
if [ -z "$version" ]; then
  version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | head -n 1)"
fi
[ -n "$version" ] || die "cannot read the workspace version from Cargo.toml"

cache="${XDG_CACHE_HOME:-$HOME/.cache}/imagebear-packaging"
mkdir -p "$cache"

fetch_tool() {
  local name="$1" url="$2" expected="$3" path="$cache/$1"
  if [ ! -f "$path" ]; then
    printf 'Downloading %s\n' "$name" >&2
    curl -fsSL --retry 2 -o "$path.tmp" "$url"
    if ! printf '%s  %s\n' "$expected" "$path.tmp" | sha256sum -c --status -; then
      rm -f "$path.tmp"
      die "checksum mismatch for $name"
    fi
    mv "$path.tmp" "$path"
  elif ! printf '%s  %s\n' "$expected" "$path" | sha256sum -c --status -; then
    die "cached tool does not match its checksum: $path"
  fi
  chmod +x "$path"
  printf '%s\n' "$path"
}

linuxdeploy="${LINUXDEPLOY:-}"
if [ -z "$linuxdeploy" ]; then
  linuxdeploy="$(fetch_tool linuxdeploy-x86_64.AppImage \
    "https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage" \
    "c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d")" ||
    die "could not download linuxdeploy"
fi

appimagetool="${APPIMAGETOOL:-}"
if [ -z "$appimagetool" ]; then
  appimagetool="$(fetch_tool appimagetool-x86_64.AppImage \
    "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage" \
    "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0")" ||
    die "could not download appimagetool"
fi

appdir="$(mktemp -d "${TMPDIR:-/tmp}/imagebear-appdir.XXXXXX")"
icon_stage="$(mktemp -d "${TMPDIR:-/tmp}/imagebear-icon.XXXXXX")"
trap 'rm -rf "$appdir" "$icon_stage"' EXIT
mkdir -p "$appdir/usr/share/metainfo"

# linuxdeploy names the icon after its file, and the desktop entry expects
# imagebear.png, so stage the artwork under that name.
cp "$icon" "$icon_stage/imagebear.png"

APPIMAGE_EXTRACT_AND_RUN=1 "$linuxdeploy" \
  --appdir "$appdir" \
  --executable "$binary" \
  --desktop-file "$desktop" \
  --icon-file "$icon_stage/imagebear.png"

install -Dm644 "$metainfo" \
  "$appdir/usr/share/metainfo/$app_id.metainfo.xml"

mkdir -p "$(dirname -- "$output")"
ARCH=x86_64 VERSION="$version" APPIMAGE_EXTRACT_AND_RUN=1 \
  "$appimagetool" "$appdir" "$output"

printf 'AppImage written to %s.\n' "$output"
