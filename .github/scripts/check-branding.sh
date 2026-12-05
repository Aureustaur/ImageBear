#!/usr/bin/env bash

set -euo pipefail

# Scan project text and packaged archives for inherited editor branding.
# Standard XMP identifiers are protocol constants, not product branding, so they
# are removed before matching. Archives are extracted into a temporary directory
# and their text payload is checked with the same rules.
script_path=".github/scripts/check-branding.sh"
banned='(^|[^[:alnum:]_])(adobe|photoshop|cs6|creative suite|creative cloud|illustrator|indesign|lightroom|after effects|premiere pro|acrobat|camera raw|substance 3d)([^[:alnum:]_]|$)'
xmp_allowlist=(
  -e 's#https?://ns\.adobe\.com/xap/1\.0/?##g'
  -e 's#https?://ns\.adobe\.com/xmp/extension/?##g'
  -e 's#XML:com\.adobe\.xmp##g'
  -e 's#adobe:ns:meta/?##g'
)

failed=0

fail() {
  printf 'Branding check: %s\n' "$*" >&2
  failed=1
}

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
    fail "could not scan $file"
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

check_archive() {
  local archive="$1"
  local tmp listing

  tmp="$(mktemp -d)" || {
    fail "could not create a temporary directory"
    return 0
  }

  case "$archive" in
    *.tar.gz|*.tgz)
      if ! listing="$(tar -tzf "$archive")"; then
        fail "could not list archive: $archive"
        rm -rf "$tmp"
        return 0
      fi
      if printf '%s\n' "$listing" | grep -Eq '(^/|(^|/)\.\.(/|$))'; then
        fail "archive contains an unsafe path: $archive"
        rm -rf "$tmp"
        return 0
      fi
      if ! tar -xzf "$archive" -C "$tmp"; then
        fail "could not extract archive: $archive"
        rm -rf "$tmp"
        return 0
      fi
      ;;
    *.zip)
      if ! command -v unzip >/dev/null 2>&1; then
        fail "unzip is required to inspect $archive"
        rm -rf "$tmp"
        return 0
      fi
      if ! listing="$(unzip -Z1 "$archive")"; then
        fail "could not list archive: $archive"
        rm -rf "$tmp"
        return 0
      fi
      if printf '%s\n' "$listing" | grep -Eq '(^/|(^|/)\.\.(/|$))'; then
        fail "archive contains an unsafe path: $archive"
        rm -rf "$tmp"
        return 0
      fi
      if ! unzip -q "$archive" -d "$tmp"; then
        fail "could not extract archive: $archive"
        rm -rf "$tmp"
        return 0
      fi
      ;;
    *.deb)
      if ! command -v dpkg-deb >/dev/null 2>&1; then
        fail "dpkg-deb is required to inspect $archive"
        rm -rf "$tmp"
        return 0
      fi
      if ! dpkg-deb -x "$archive" "$tmp"; then
        fail "could not extract package: $archive"
        rm -rf "$tmp"
        return 0
      fi
      ;;
    *)
      rm -rf "$tmp"
      check_file "$archive"
      return 0
      ;;
  esac

  check_path "$tmp"
  rm -rf "$tmp"
}

check_path() {
  local path="$1"
  local file

  if [ ! -e "$path" ]; then
    fail "path not found: $path"
    return 0
  fi

  if [ -d "$path" ]; then
    while IFS= read -r -d '' file; do
      check_path "$file"
    done < <(find "$path" -type f -print0)
    return 0
  fi

  case "$path" in
    *.tar.gz|*.tgz|*.zip|*.deb) check_archive "$path" ;;
    *) check_file "$path" ;;
  esac
}

if [ "$#" -gt 0 ]; then
  for path in "$@"; do
    check_path "$path"
  done
else
  repo_root="$(git rev-parse --show-toplevel 2>/dev/null)" || {
    printf 'Branding check: run this from inside the repository.\n' >&2
    exit 1
  }
  cd "$repo_root"
  while IFS= read -r -d '' file; do
    check_path "$file"
  done < <(git ls-files -z --cached --others --exclude-standard)
fi

if [ "$failed" -ne 0 ]; then
  printf 'Branding check failed: remove CS6, Photoshop, or Adobe product branding.\n' >&2
  printf 'Standards-defined XMP identifiers are allowed.\n' >&2
  exit 1
fi

printf 'Branding check passed: no CS6, Photoshop, or Adobe product branding found.\n'
