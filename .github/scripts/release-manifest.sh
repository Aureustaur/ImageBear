#!/usr/bin/env bash

set -euo pipefail

tag="${1:?usage: release-manifest.sh TAG ARTIFACTS_DIR OUTPUT_FILE}"
artifacts="${2:?usage: release-manifest.sh TAG ARTIFACTS_DIR OUTPUT_FILE}"
output="${3:?usage: release-manifest.sh TAG ARTIFACTS_DIR OUTPUT_FILE}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}"
checksums="$artifacts/SHA256SUMS.txt"

[ -f "$checksums" ] || {
  echo "Combined checksum manifest not found: $checksums" >&2
  exit 1
}

commit="$(git rev-parse "${tag}^{}")"
released_at="$(git log -1 --format=%cI "$tag")"
repo_url="https://github.com/${repo}"
assets='[]'

while read -r checksum asset; do
  asset="${asset#\*}"
  asset="${asset#release/}"
  asset="${asset%$'\r'}"
  checksum="${checksum%$'\r'}"
  [ -n "$asset" ] || continue
  if ! printf '%s' "$checksum" | grep -Eq '^[0-9a-f]{64}$'; then
    echo "Invalid SHA-256 for ${asset}: ${checksum}" >&2
    exit 1
  fi
  path="$artifacts/$asset"
  [ -f "$path" ] || {
    echo "Asset not found: $path" >&2
    exit 1
  }
  size="$(stat -c%s "$path")"
  assets="$(jq \
    --arg name "$asset" \
    --arg sha256 "$checksum" \
    --arg url "${repo_url}/releases/download/${tag}/${asset}" \
    --argjson size "$size" \
    '. + [{name: $name, sha256: $sha256, size: $size, url: $url}]' <<< "$assets")"
done < <(awk 'NF >= 2 { print $1, $2 }' "$checksums")

jq -n \
  --arg product "ImageBear" \
  --arg version "${tag#v}" \
  --arg tag "$tag" \
  --arg commit "$commit" \
  --arg releasedAt "$released_at" \
  --arg repository "$repo" \
  --arg releaseUrl "${repo_url}/releases/tag/${tag}" \
  --arg changelogUrl "${repo_url}/blob/${tag}/CHANGELOG.md" \
  --arg license "Apache-2.0" \
  --argjson assets "$assets" \
  '{
    schemaVersion: 1,
    product: $product,
    version: $version,
    tag: $tag,
    commit: $commit,
    releasedAt: $releasedAt,
    repository: $repository,
    releaseUrl: $releaseUrl,
    changelogUrl: $changelogUrl,
    license: $license,
    assets: ($assets | sort_by(.name))
  }' > "$output"

printf 'Release manifest written to %s\n' "$output"
