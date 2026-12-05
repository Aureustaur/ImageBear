#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd)"
gate="$script_dir/check-branding.sh"
tmp="$(mktemp -d)"
cleanup() {
  rm -rf "$tmp"
}
trap cleanup EXIT

mkdir -p "$tmp/good" "$tmp/bad"
printf '%s\n' \
  'https://ns.adobe.com/xap/1.0/' \
  'XML:com.adobe.xmp' > "$tmp/good/README.txt"

forbidden="$(printf 'Photo%s' 'shop')"
printf '%s\n' "$forbidden" > "$tmp/bad/README.txt"

tar -C "$tmp/good" -czf "$tmp/good.tar.gz" .
tar -C "$tmp/bad" -czf "$tmp/bad.tar.gz" .

if ! bash "$gate" "$tmp/good.tar.gz" >/dev/null; then
  printf 'Branding archive test failed: XMP identifiers were rejected.\n' >&2
  exit 1
fi

if bash "$gate" "$tmp/bad.tar.gz" >/dev/null 2>&1; then
  printf 'Branding archive test failed: a forbidden product name was accepted.\n' >&2
  exit 1
fi

printf 'Branding archive test passed.\n'
