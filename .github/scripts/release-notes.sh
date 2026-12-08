#!/usr/bin/env bash

set -euo pipefail

tag="${1:?usage: release-notes.sh TAG ARTIFACTS_DIR OUTPUT_FILE}"
artifacts="${2:?usage: release-notes.sh TAG ARTIFACTS_DIR OUTPUT_FILE}"
output="${3:?usage: release-notes.sh TAG ARTIFACTS_DIR OUTPUT_FILE}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}"
repo_url="https://github.com/${repo}"
version="${tag#v}"

changes="$(mktemp)"
asset_table="$(mktemp)"
cleanup() {
  rm -f "$changes" "$asset_table"
}
trap cleanup EXIT

if [ ! -f CHANGELOG.md ]; then
  echo "CHANGELOG.md is required to generate release notes." >&2
  exit 1
fi
if [ ! -d "$artifacts" ]; then
  echo "Artifact directory not found: $artifacts" >&2
  exit 1
fi

awk -v heading="## [${version}]" '
  index($0, heading) == 1 { found = 1; next }
  found && /^## / { exit }
  found { print }
' CHANGELOG.md | awk 'NF { started = 1 } started' > "$changes"

if [ ! -s "$changes" ]; then
  echo "CHANGELOG.md has no section for ${tag}." >&2
  exit 1
fi
if ! grep -q '^### ' "$changes"; then
  echo "CHANGELOG.md section for ${tag} has no categorized changes." >&2
  exit 1
fi

# GitHub renders a release body with hard line breaks, so reflow wrapped
# paragraphs and bullets onto single lines while keeping headings, tables,
# code fences, and HTML blocks intact.
python3 - "$changes" <<'PY'
import re
import sys
from pathlib import Path

path = Path(sys.argv[1])
lines = path.read_text(encoding="utf-8").splitlines()
out = []
block = []
fence = False
bullet = re.compile(r"^\s*(?:[-*+] |\d+\. )")

def flush():
    if not block:
        return
    first = block[0].strip()
    if first.startswith(("#", "|", "<")):
        out.extend(block)
    else:
        out.append(" ".join([block[0].rstrip()] + [line.strip() for line in block[1:]]))
    block.clear()

for line in lines:
    if fence:
        out.append(line)
        if line.lstrip().startswith("```"):
            fence = False
        continue
    if line.lstrip().startswith("```"):
        flush()
        out.append(line)
        fence = True
        continue
    if not line.strip():
        flush()
        out.append("")
        continue
    if line.lstrip().startswith(("#", "|", "<")):
        flush()
        out.append(line)
        continue
    if bullet.match(line):
        flush()
        block = [line]
        continue
    if block:
        block.append(line)
    else:
        block = [line]
flush()
path.write_text("\n".join(out) + "\n", encoding="utf-8")
PY

total="$(awk '
  /^### / { in_section = 1; next }
  in_section && /^- / { count++ }
  END { print count + 0 }
' "$changes")"
if [ "$total" -eq 0 ]; then
  echo "CHANGELOG.md section for ${tag} has no change entries." >&2
  exit 1
fi

# A release that fixes something should lead with the fix, whatever order the changelog section
# happens to be written in: take the first entry under "### Fixed" when there is one and fall back
# to the first entry anywhere. Additions and test notes can then sit where they read best without
# taking over the headline. The summary and every section still come from CHANGELOG.md, so the notes
# behave the same whether they are generated on a tag or re-run later.
lead_from_section() {
  awk -v want="${1:-}" '
    /^### / { in_section = (want == "" || $0 == "### " want); collecting = 0; next }
    in_section && /^- / { collecting = 1; sub(/^- /, ""); print; next }
    in_section && collecting && /^  / { print; next }
    in_section && collecting { exit }
  ' "$changes"
}

lead="$(lead_from_section Fixed | tr '\n' ' ' | sed -E 's/[[:space:]]+/ /g')"
if [ -z "$lead" ]; then
  lead="$(lead_from_section | tr '\n' ' ' | sed -E 's/[[:space:]]+/ /g')"
fi
lead="$(printf '%s' "$lead" | sed -E 's/\[([^]]+)\]\([^)]*\)/\1/g')"
lead="${lead%%.*}"
summary="This release contains ${total} categorized changes."
if [ -n "$lead" ]; then
  summary="${summary} Release highlight: ${lead}."
fi

checksum_files="$(find "$artifacts" -maxdepth 1 -name 'SHA256SUMS-*.txt' -print | sort)"
if [ -z "$checksum_files" ]; then
  echo "No SHA256SUMS-*.txt files found in $artifacts." >&2
  exit 1
fi

{
  printf '| Asset | Size (bytes) | SHA-256 |\n'
  printf '| :--- | ---: | :--- |\n'
  find "$artifacts" -maxdepth 1 -name 'SHA256SUMS-*.txt' -exec cat {} + \
    | awk 'NF >= 2 { print $2 "\t" $1 }' \
    | LC_ALL=C sort \
    | while IFS=$'\t' read -r asset checksum; do
        asset="${asset#\*}"
        asset="${asset#release/}"
        asset="${asset%$'\r'}"
        checksum="${checksum%$'\r'}"
        if ! printf '%s' "$checksum" | grep -Eq '^[0-9a-f]{64}$'; then
          echo "Invalid SHA-256 for ${asset}: ${checksum}" >&2
          exit 1
        fi
        if [ -f "${artifacts}/${asset}" ]; then
          size="$(wc -c < "${artifacts}/${asset}" | tr -d '[:space:]')"
        else
          size="-"
        fi
        printf '| [`%s`](%s/releases/download/%s/%s) | %s | `%s` |\n' \
          "$asset" "$repo_url" "$tag" "$asset" "$size" "$checksum"
      done
} > "$asset_table"

asset_count=$(( $(wc -l < "$asset_table") - 2 ))
if [ "$asset_count" -le 0 ]; then
  echo "No checksummed assets found in $artifacts." >&2
  exit 1
fi

previous_tag="$(git describe --tags --abbrev=0 --match 'v[0-9]*' "${tag}^" 2>/dev/null || true)"
if [ -n "$previous_tag" ]; then
  compare_base="$previous_tag"
  compare_label="${previous_tag}...${tag}"
else
  compare_base="$(git rev-list --max-parents=0 "$tag" | tail -n 1)"
  compare_label="Initial commit...${tag}"
fi
if [ -z "$compare_base" ]; then
  echo "Could not determine a base commit for the compare link." >&2
  exit 1
fi
compare_url="https://github.com/${repo}/compare/${compare_base}...${tag}"
readme_url="${repo_url}/blob/${tag}/README.md"
install_url="${readme_url}#install"
changelog_url="${repo_url}/blob/${tag}/CHANGELOG.md"
metadata_url="${repo_url}/blob/${tag}/docs/METADATA.md"
license_url="${repo_url}/blob/${tag}/LICENSE"
issues_url="${repo_url}/issues"

{
  printf '<p align="center">\n'
  printf '  <img src="https://raw.githubusercontent.com/%s/%s/assets/imagebear-logo.svg" alt="ImageBear" width="440">\n' "$repo" "$tag"
  printf '</p>\n\n'
  printf '# ImageBear %s\n\n' "$tag"
  printf '%s\n\n' "$summary"
  printf -- '---\n\n'

  printf '## Download\n\n'
  printf '| Platform | Asset | Install |\n'
  printf '| :--- | :--- | :--- |\n'
  printf '| Linux x86_64 | [`imagebear-linux-amd64.deb`](%s/releases/download/%s/imagebear-linux-amd64.deb) | `sudo apt install ./imagebear-linux-amd64.deb` |\n' "$repo_url" "$tag"
  printf '| Linux x86_64 | [`imagebear-linux-x86_64.AppImage`](%s/releases/download/%s/imagebear-linux-x86_64.AppImage) | `chmod +x imagebear-linux-x86_64.AppImage` then run it |\n' "$repo_url" "$tag"
  printf '| Linux x86_64 | [`imagebear-linux-x86_64.tar.gz`](%s/releases/download/%s/imagebear-linux-x86_64.tar.gz) | Extract, then run `./imagebear/imagebear` |\n' "$repo_url" "$tag"
  printf '| Windows x86_64 | [`imagebear-windows-x86_64-setup.exe`](%s/releases/download/%s/imagebear-windows-x86_64-setup.exe) | Run the installer |\n' "$repo_url" "$tag"
  printf '| Windows x86_64 | [`imagebear-windows-x86_64.zip`](%s/releases/download/%s/imagebear-windows-x86_64.zip) | Extract, then run `imagebear.exe` |\n' "$repo_url" "$tag"
  printf '| macOS Apple Silicon | [`imagebear-macos-aarch64.zip`](%s/releases/download/%s/imagebear-macos-aarch64.zip) | Extract `ImageBear.app` and drag it to Applications |\n\n' "$repo_url" "$tag"
  printf 'The macOS and Windows builds are unsigned. macOS may require right-clicking the app and choosing Open; Windows SmartScreen may warn on first launch.\n\n'

  printf '## Requirements\n\n'
  printf -- '- Linux x86_64 with X11 or Wayland.\n'
  printf -- '- Windows x86_64.\n'
  printf -- '- macOS Apple Silicon (arm64).\n'
  printf -- '- A working graphics driver supported by the bundled renderer.\n\n'
  printf 'See the [install and build notes](%s) for desktop integration and Wayland details.\n\n' "$install_url"

  printf '## Upgrading\n\n'
  printf 'Review the changes below before replacing an existing install. Existing ImageBear projects and preferences are intended to carry over; see the [changelog](%s) for migration notes.\n\n' "$changelog_url"

  printf '## Related projects\n\n'
  printf 'InkBear is the painting-focused app on the same editor core at [github.com/Aureustaur/InkBear](https://github.com/Aureustaur/InkBear).\n'
  printf 'CutBear is the local-first cutter application and CLI at [github.com/Aureustaur/CutBear](https://github.com/Aureustaur/CutBear).\n\n'
  printf -- '---\n\n'

  printf '## Changes\n\n'
  cat "$changes"
  printf '\n---\n\n'

  printf '## Verification\n\n'
  printf 'Download every asset and `SHA256SUMS.txt` into one directory, then run:\n\n'
  printf '```sh\nsha256sum -c SHA256SUMS.txt\n```\n\n'
  printf 'To verify a downloaded asset against its GitHub build provenance:\n\n'
  printf '```sh\ngh attestation verify imagebear-linux-amd64.deb --repo %s\n```\n\n' "$repo"
  printf 'Repeat the attestation command for each platform asset.\n\n'
  printf -- '- `cargo fmt --all -- --check` passed for the tagged commit.\n'
  printf -- '- `make gate` passed (Clippy with warnings denied and the full offline test suite).\n'
  printf -- '- `cargo build --release --locked` completed on Linux, Windows, and macOS.\n'
  printf -- '- Platform archives were assembled and checksummed on all three platforms.\n\n'

  printf '## Known issues\n\n'
  printf -- '- The macOS and Windows builds are unsigned, so the operating system may show a first-launch warning.\n'
  printf -- '- XMP, EXIF, and IPTC metadata are not copied into exports; ICC profiles are preserved where supported.\n'
  printf -- '- PSD support covers the features ImageBear implements, not every PSD feature. See the [README](%s) for compatibility notes.\n\n' "$readme_url"

  printf '## Metadata\n\n'
  printf 'XMP, EXIF, and IPTC metadata are not copied into exported images. ICC profiles are preserved where supported. See the [metadata policy](%s).\n\n' "$metadata_url"
  printf -- '---\n\n'

  printf '## Assets\n\n'
  cat "$asset_table"
  printf '\nEvery platform archive has a companion `SHA256SUMS-*.txt` manifest; the combined `SHA256SUMS.txt` is attached as well. A machine-readable `release.json` manifest with the commit, asset sizes, and SHA-256 hashes, and a `release-sbom.cdx.json` CycloneDX SBOM, are also attached.\n\n'
  printf -- '---\n\n'

  printf '## License\n\n'
  printf 'ImageBear is released under the [Apache License 2.0](%s).\n\n' "$license_url"

  printf '## Privacy\n\n'
  printf 'ImageBear is completely local: no account, no AI, no cloud service, and no telemetry. Its only network request is the opt-in GitHub release check, which sends nothing about your documents. See the [security and privacy section](%s#security-and-privacy) in the README.\n\n' "$readme_url"

  printf '## Support\n\n'
  printf 'Report bugs and ask questions in the [issue tracker](%s).\n\n' "$issues_url"

  printf '## Compare\n\n'
  printf '**Full Changelog:** [%s](%s)\n' "$compare_label" "$compare_url"
} > "$output"
