#!/usr/bin/env bash

set -euo pipefail

output="${1:?usage: release-third-party.sh OUTPUT_FILE}"

cargo metadata --format-version 1 --locked | jq -r '
  . as $meta
  | $meta.workspace_members as $members
  | "# Third-party notices",
    "",
    "ImageBear is released under the Apache License 2.0. This file lists the third-party",
    "Rust crates resolved in Cargo.lock and their declared license expressions. It is a",
    "summary; the full license texts are in each crate source distribution.",
    "",
    "| Crate | Version | License | Repository |",
    "| :--- | :--- | :--- | :--- |",
    ($meta.packages
      | sort_by(.name, .version)[]
      | select(.id as $id | ($members | index($id)) | not)
      | "| `\(.name)` | \(.version) | \(.license // "NOASSERTION") | \(.repository // "") |")
' > "$output"

printf 'Third-party notices written to %s\n' "$output"
