#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd)"
gate="$script_dir/check-branding.sh"
tmp="$(mktemp -d)"
cleanup() {
  rm -rf "$tmp"
}
trap cleanup EXIT

for tool in tar zip unzip dpkg-deb; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    printf 'Branding archive test requires %s.\n' "$tool" >&2
    exit 1
  fi
done

expect_pass() {
  local archive="$1"
  if ! bash "$gate" "$archive" >/dev/null; then
    printf 'Branding archive test failed: XMP identifiers were rejected.\n' >&2
    exit 1
  fi
}

expect_failure() {
  local archive="$1" label="$2"
  if bash "$gate" "$archive" >/dev/null 2>&1; then
    printf 'Branding archive test failed: a forbidden product name was accepted in %s.\n' "$label" >&2
    exit 1
  fi
}

mkdir -p "$tmp/good" "$tmp/bad" "$tmp/bad-deb/DEBIAN" "$tmp/bad-deb/usr/share/doc/imagebear-branding-test"
printf '%s\n' \
  'https://ns.adobe.com/xap/1.0/' \
  'XML:com.adobe.xmp' > "$tmp/good/README.txt"

forbidden="$(printf 'Photo%s' 'shop')"
printf '%s\n' "$forbidden" > "$tmp/bad/README.txt"
printf '%s\n' \
  'Package: imagebear-branding-test' \
  'Version: 0.0.0' \
  'Architecture: all' \
  'Maintainer: ImageBear Test <test@example.invalid>' \
  'Description: Branding gate test fixture' > "$tmp/bad-deb/DEBIAN/control"
printf '%s\n' "$forbidden" > "$tmp/bad-deb/usr/share/doc/imagebear-branding-test/README.txt"

tar -C "$tmp/good" -czf "$tmp/good.tar.gz" .
tar -C "$tmp/bad" -czf "$tmp/bad.tar.gz" .
(cd "$tmp/bad" && zip -q -r "$tmp/bad.zip" .)
dpkg-deb --build --root-owner-group "$tmp/bad-deb" "$tmp/bad.deb" >/dev/null

expect_pass "$tmp/good.tar.gz"
expect_failure "$tmp/bad.tar.gz" "tar"
expect_failure "$tmp/bad.zip" "zip"
expect_failure "$tmp/bad.deb" "deb"

printf 'Branding archive test passed for tar, zip, and deb.\n'
