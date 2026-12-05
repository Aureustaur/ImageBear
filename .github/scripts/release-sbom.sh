#!/usr/bin/env bash

set -euo pipefail

tag="${1:?usage: release-sbom.sh TAG OUTPUT_FILE}"
output="${2:?usage: release-sbom.sh TAG OUTPUT_FILE}"
version="${tag#v}"
if command -v uuidgen >/dev/null 2>&1; then
  serial="$(uuidgen)"
else
  serial="$(cat /proc/sys/kernel/random/uuid)"
fi
timestamp="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
root="pkg:cargo/imagebear@${version}"

cargo metadata --format-version 1 --locked | jq \
  --arg version "$version" \
  --arg serial "urn:uuid:${serial}" \
  --arg timestamp "$timestamp" \
  --arg root "$root" \
  '
  . as $meta
  | $meta.workspace_members as $members
  | ($meta.packages
      | map(select(.id as $id | ($members | index($id)) | not))) as $packages
  | ($packages
      | map({key: .id, value: "pkg:cargo/\(.name)@\(.version)"})
      | from_entries) as $refs
  | {
      bomFormat: "CycloneDX",
      specVersion: "1.5",
      serialNumber: $serial,
      version: 1,
      metadata: {
        timestamp: $timestamp,
        tools: [{vendor: "ImageBear", name: "release-sbom.sh", version: "1"}],
        component: {
          type: "application",
          "bom-ref": $root,
          name: "ImageBear",
          version: $version,
          licenses: [{license: {id: "Apache-2.0"}}]
        }
      },
      components: ($packages
        | sort_by(.name, .version)
        | map({
            type: "library",
            "bom-ref": $refs[.id],
            name: .name,
            version: .version,
            purl: $refs[.id],
            licenses: (if .license then [{expression: .license}] else [{expression: "NOASSERTION"}] end),
            externalReferences: (if .repository then [{type: "vcs", url: .repository}] else [] end)
          })),
      dependencies: ($meta.resolve.nodes
        | map(select(.id as $id | ($members | index($id)) | not))
        | map({
            ref: $refs[.id],
            dependsOn: ([.deps[]?.pkg | $refs[.] // empty] | unique | sort)
          }))
    }
  ' > "$output"

jq -e '.bomFormat == "CycloneDX" and .specVersion == "1.5"' "$output" >/dev/null
printf 'Release SBOM written to %s\n' "$output"
