#!/usr/bin/env bash

set -euo pipefail

tag="${1:?usage: check-release-page.sh TAG ASSETS_DIR [NOTES_FILE]}"
assets_dir="${2:?usage: check-release-page.sh TAG ASSETS_DIR [NOTES_FILE]}"
notes_override="${3:-}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}"

expected_assets=(
  imagebear-linux-amd64.deb
  imagebear-linux-x86_64.AppImage
  imagebear-linux-x86_64.tar.gz
  imagebear-macos-aarch64.zip
  imagebear-windows-x86_64-setup.exe
  imagebear-windows-x86_64.zip
  SHA256SUMS.txt
)
required_sections=(
  "## Download"
  "## Requirements"
  "## Upgrading"
  "## Related projects"
  "## Changes"
  "## Verification"
  "## Known issues"
  "## Metadata"
  "## Assets"
  "## License"
  "## Privacy"
  "## Support"
  "## Compare"
)

failed=0
fail() {
  printf 'Release page check: %s\n' "$*" >&2
  failed=1
}

[ -d "$assets_dir" ] || {
  printf 'Release page check: asset directory not found: %s\n' "$assets_dir" >&2
  exit 1
}

release_json="$(mktemp)"
body_tmp="$(mktemp)"
cleanup() {
  rm -f "$release_json" "$body_tmp"
}
trap cleanup EXIT

gh release view "$tag" --repo "$repo" \
  --json body,isDraft,isPrerelease,assets > "$release_json"
jq -r .body "$release_json" > "$body_tmp"
if [ -n "$notes_override" ]; then
  notes="$notes_override"
else
  notes="$body_tmp"
fi

[ -s "$notes" ] || fail "release notes are empty"

for section in "${required_sections[@]}"; do
  if ! grep -Fq "$section" "$notes"; then
    fail "missing section: ${section#\#\# }"
  fi
done

if ! bash "$(dirname "$0")/check-branding.sh" "$notes"; then
  fail "release notes contain branding"
fi

if ! jq -e '(.isDraft == false) and (.isPrerelease == false)' "$release_json" >/dev/null; then
  fail "release is still a draft or marked prerelease"
fi

latest_tag="$(gh api "repos/${repo}/releases/latest" --jq .tag_name)"
if [ "$latest_tag" != "$tag" ]; then
  fail "release is not latest: ${latest_tag:-none}"
fi

published_assets="$(jq -r '.assets[].name' "$release_json")"
for asset in "${expected_assets[@]}"; do
  if ! printf '%s\n' "$published_assets" | grep -Fxq "$asset"; then
    fail "missing release asset: $asset"
  fi
  if [ ! -f "$assets_dir/$asset" ]; then
    fail "missing downloaded asset: $assets_dir/$asset"
  fi
done

if ! (cd "$assets_dir" && sha256sum -c SHA256SUMS.txt >/dev/null); then
  fail "published checksums do not verify"
fi

for asset in "${expected_assets[@]}"; do
  case "$asset" in
    SHA256SUMS.txt) continue ;;
  esac
  if ! gh attestation verify "$assets_dir/$asset" --repo "$repo" >/dev/null 2>&1; then
    fail "attestation failed: $asset"
  fi
done

if [ "$failed" -ne 0 ]; then
  printf 'Release page check failed for %s.\n' "$tag" >&2
  exit 1
fi

printf 'Release page check passed for %s.\n' "$tag"
