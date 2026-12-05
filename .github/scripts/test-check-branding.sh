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
    printf 'Branding archive test failed: a forbidden name or unlisted alias was accepted in %s.\n' "$label" >&2
    exit 1
  fi
}

mkdir -p \
  "$tmp/good" \
  "$tmp/bad" \
  "$tmp/bad-deb/DEBIAN" \
  "$tmp/bad-deb/usr/share/doc/imagebear-branding-test" \
  "$tmp/bad-deb-legacy/DEBIAN" \
  "$tmp/bad-deb-legacy/usr/share/doc/imagebear-branding-test"
printf '%s\n' \
  'https://ns.adobe.com/xap/1.0/' \
  'XML:com.adobe.xmp' > "$tmp/good/README.txt"

forbidden="$(printf 'Photo%s' 'shop')"
legacy="$(printf 'photo%s' 'bear')"
printf '%s\n' "$forbidden" > "$tmp/bad/README.txt"
printf '%s\n' \
  'Package: imagebear-branding-test' \
  'Version: 0.0.0' \
  'Architecture: all' \
  'Maintainer: ImageBear Test <test@example.invalid>' \
  'Description: Branding gate test fixture' > "$tmp/bad-deb/DEBIAN/control"
printf '%s\n' "$forbidden" > "$tmp/bad-deb/usr/share/doc/imagebear-branding-test/README.txt"
printf '%s\n' \
  'Package: imagebear-branding-test' \
  'Version: 0.0.0' \
  'Architecture: all' \
  'Maintainer: ImageBear Test <test@example.invalid>' \
  "Conflicts: $legacy, $legacy" \
  'Description: Branding gate test fixture' > "$tmp/bad-deb-legacy/DEBIAN/control"
printf '%s\n' 'ImageBear' \
  > "$tmp/bad-deb-legacy/usr/share/doc/imagebear-branding-test/README.txt"

mkdir -p \
  "$tmp/good-legacy" \
  "$tmp/bad-legacy" \
  "$tmp/bad-legacy-file" \
  "$tmp/bad-legacy-readme" \
  "$tmp/bad-legacy-readme-crlf" \
  "$tmp/bad-legacy-markers" \
  "$tmp/good-legacy-crlf" \
  "$tmp/good-deb/DEBIAN" \
  "$tmp/good-deb/usr/share/doc/imagebear-branding-test"
printf 'MimeType=image/png;application/x-imagebear;application/x-%s;\n' "$legacy" \
  > "$tmp/good-legacy/imagebear.desktop"
printf '%s\n' \
  '<!-- legacy names:start -->' \
  "ImageBear is the new name for ${legacy}." \
  '<!-- legacy names:end -->' > "$tmp/good-legacy/README.md"
printf '<!-- legacy names:start -->\r\nImageBear is the new name for %s.\r\n<!-- legacy names:end -->\r\n' \
  "$legacy" > "$tmp/good-legacy-crlf/README.md"
printf '%s\n' \
  '<!-- legacy names:start -->' \
  '<!-- legacy names:end -->' \
  "${legacy} is an unlisted name here." > "$tmp/bad-legacy-readme/README.md"
printf '<!-- legacy names:start -->\r\n<!-- legacy names:end -->\r\n%s is an unlisted name here.\r\n' \
  "$legacy" > "$tmp/bad-legacy-readme-crlf/README.md"
printf '%s\n' \
  '<!-- legacy names:start -->' \
  "$legacy" > "$tmp/bad-legacy-markers/README.md"
printf 'const CONFIG: &str = "%s.config";\n' "$legacy" \
  > "$tmp/bad-legacy/notes.txt"
printf 'MimeType=application/x-%s;\n' "$legacy" \
  > "$tmp/bad-legacy-file/notes.txt"
mkdir -p "$tmp/bad-legacy-mixed"
printf 'MimeType=application/x-%s;\nX-Legacy=%s.config\n' "$legacy" "$legacy" \
  > "$tmp/bad-legacy-mixed/imagebear.desktop"
printf '%s\n' \
  'Package: imagebear-branding-test' \
  'Version: 0.0.0' \
  'Architecture: all' \
  'Maintainer: ImageBear Test <test@example.invalid>' \
  "Conflicts: $legacy" \
  "Replaces: $legacy" \
  'Description: Branding gate test fixture' > "$tmp/good-deb/DEBIAN/control"
printf '%s\n' 'ImageBear' \
  > "$tmp/good-deb/usr/share/doc/imagebear-branding-test/README.txt"

tar -C "$tmp/good-legacy" -czf "$tmp/good-legacy.tar.gz" .
tar -C "$tmp/bad-legacy" -czf "$tmp/bad-legacy.tar.gz" .
tar -C "$tmp/bad-legacy-file" -czf "$tmp/bad-legacy-file.tar.gz" .
tar -C "$tmp/bad-legacy-mixed" -czf "$tmp/bad-legacy-mixed.tar.gz" .
tar -C "$tmp/bad-legacy-readme" -czf "$tmp/bad-legacy-readme.tar.gz" .
tar -C "$tmp/bad-legacy-readme-crlf" -czf "$tmp/bad-legacy-readme-crlf.tar.gz" .
tar -C "$tmp/bad-legacy-markers" -czf "$tmp/bad-legacy-markers.tar.gz" .
tar -C "$tmp/good-legacy-crlf" -czf "$tmp/good-legacy-crlf.tar.gz" .
dpkg-deb --build --root-owner-group "$tmp/good-deb" "$tmp/good.deb" >/dev/null

tar -C "$tmp/good" -czf "$tmp/good.tar.gz" .
tar -C "$tmp/bad" -czf "$tmp/bad.tar.gz" .
(cd "$tmp/bad" && zip -q -r "$tmp/bad.zip" .)
dpkg-deb --build --root-owner-group "$tmp/bad-deb" "$tmp/bad.deb" >/dev/null
dpkg-deb --build --root-owner-group "$tmp/bad-deb-legacy" "$tmp/bad-deb-legacy.deb" >/dev/null

expect_pass "$tmp/good.tar.gz"
expect_failure "$tmp/bad.tar.gz" "tar"
expect_failure "$tmp/bad.zip" "zip"
expect_failure "$tmp/bad.deb" "deb"
expect_failure "$tmp/bad-deb-legacy.deb" "a broad Debian control line"
expect_pass "$tmp/good-legacy.tar.gz"
expect_pass "$tmp/good-legacy-crlf.tar.gz"
expect_pass "$tmp/good.deb"
expect_failure "$tmp/bad-legacy.tar.gz" "an unlisted legacy leftover"
expect_failure "$tmp/bad-legacy-file.tar.gz" "a legacy alias in an unlisted file"
expect_failure "$tmp/bad-legacy-mixed.tar.gz" "an allowed alias hiding a second mention"
expect_failure "$tmp/bad-legacy-readme.tar.gz" "a legacy alias outside the documented block"
expect_failure "$tmp/bad-legacy-readme-crlf.tar.gz" "a legacy alias outside a CRLF documented block"
expect_failure "$tmp/bad-legacy-markers.tar.gz" "an unbalanced legacy name marker"

printf 'Branding archive test passed for tar, zip, and deb, including legacy aliases.\n'
