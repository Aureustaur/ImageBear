#!/usr/bin/env bash

set -euo pipefail

# Scan project text for inherited editor branding. Standard XMP identifiers are
# protocol constants, not product branding, so they are removed before matching.
script_path=".github/scripts/check-branding.sh"
banned='(^|[^[:alnum:]_])(adobe|photoshop|cs6|creative suite|creative cloud|illustrator|indesign|lightroom|after effects|premiere pro|acrobat|camera raw|substance 3d)([^[:alnum:]_]|$)'
xmp_allowlist=(
  -e 's#https?://ns\.adobe\.com/xap/1\.0/?##g'
  -e 's#https?://ns\.adobe\.com/xmp/extension/?##g'
  -e 's#XML:com\.adobe\.xmp##g'
  -e 's#adobe:ns:meta/?##g'
)

failed=0

check_file() {
  local file="$1"
  local status matches line_number line_text sanitized

  [ -f "$file" ] || return 0
  case "$file" in
    "$script_path"|*/"$script_path") return 0 ;;
  esac

  # -I skips binary files. A status of 1 means no candidate matches.
  matches="$(grep -n -I -i -E "$banned" -- "$file")" || {
    status=$?
    if [ "$status" -eq 1 ]; then
      return 0
    fi
    printf 'Branding check: could not scan %s\n' "$file" >&2
    failed=1
    return 0
  }

  while IFS=: read -r line_number _; do
    line_text="$(sed -n "${line_number}p" < "$file")"
    sanitized="$(printf '%s\n' "$line_text" | sed -E "${xmp_allowlist[@]}")"
    if printf '%s\n' "$sanitized" | grep -q -i -E "$banned"; then
      printf 'Branding check: %s:%s: %s\n' "$file" "$line_number" "$line_text" >&2
      failed=1
    fi
  done <<< "$matches"
}

if [ "$#" -gt 0 ]; then
  for file in "$@"; do
    check_file "$file"
  done
else
  repo_root="$(git rev-parse --show-toplevel 2>/dev/null)" || {
    printf 'Branding check: run this from inside the repository.\n' >&2
    exit 1
  }
  cd "$repo_root"
  while IFS= read -r -d '' file; do
    check_file "$file"
  done < <(git ls-files -z --cached --others --exclude-standard)
fi

if [ "$failed" -ne 0 ]; then
  printf 'Branding check failed: remove CS6, Photoshop, or Adobe product branding.\n' >&2
  printf 'Standards-defined XMP identifiers are allowed.\n' >&2
  exit 1
fi

printf 'Branding check passed: no CS6, Photoshop, or Adobe product branding found.\n'
