#!/usr/bin/env bash
set -euo pipefail

version="${1:?usage: build-winget.sh VERSION INSTALLER_SHA256 [OUTPUT_DIR]}"
sha256="${2:?usage: build-winget.sh VERSION INSTALLER_SHA256 [OUTPUT_DIR]}"
output_dir="${3:-dist/winget}"
sha256="${sha256,,}"

die() {
  printf 'build-winget: %s\n' "$*" >&2
  exit 1
}

[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
  die "version must be X.Y.Z, got: $version"
[[ "$sha256" =~ ^[0-9a-f]{64}$ ]] ||
  die "installer SHA-256 must be 64 hex digits"

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
today="$(date -u +%F)"

mkdir -p "$output_dir"
for template in "$here"/winget/*.in; do
  name="$(basename "$template" .in)"
  sed -e "s/@VERSION@/$version/g" \
    -e "s/@SHA256@/$sha256/g" \
    -e "s/@DATE@/$today/g" \
    "$template" > "$output_dir/$name"
done

printf 'Winget manifests written to %s for %s.\n' "$output_dir" "$version"
