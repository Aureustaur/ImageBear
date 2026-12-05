#!/usr/bin/env bash

set -euo pipefail

# Scan project text and packaged archives for inherited editor branding.
# Standard XMP identifiers are protocol constants, not product branding, so they
# are removed before matching. Archives are extracted into a temporary directory
# and their text payload is checked with the same rules.
#
# The 1.x name is a legacy alias, not a banned vendor name: it is rejected unless
# the allowlist below names the file and literal that may keep it, so a new leftover
# fails while documented upgrade aliases stay permitted.
script_path=".github/scripts/check-branding.sh"
banned='(^|[^[:alnum:]_])(adobe|photoshop|cs6|creative suite|creative cloud|illustrator|indesign|lightroom|after effects|premiere pro|acrobat|camera raw|substance 3d)([^[:alnum:]_]|$)'
xmp_allowlist=(
  -e 's#https?://ns\.adobe\.com/xap/1\.0/?##g'
  -e 's#https?://ns\.adobe\.com/xmp/extension/?##g'
  -e 's#XML:com\.adobe\.xmp##g'
  -e 's#adobe:ns:meta/?##g'
)
legacy_banned='photobear'
# Prose may mention the legacy name only between these marker lines.
legacy_marker_start='<!-- legacy names:start -->'
legacy_marker_end='<!-- legacy names:end -->'
legacy_marker_files=(
  README.md
  CHANGELOG.md
  COMPATIBILITY.md
)
# Entries are "<file name>|<literal this file may keep>". Matching by file name
# covers release archives without duplicating paths. Every permitted literal is
# removed (case-insensitively) before the line is rejected, so an allowed alias
# cannot hide a second, unlisted mention on the same line.
# Whole-line exceptions are for packaging metadata where the documented alias is
# the entire line, rather than a fragment inside code or a path.
legacy_line_allowlist=(
  'build-deb.sh|conflicts: photobear'
  'build-deb.sh|replaces: photobear'
  'control|conflicts: photobear'
  'control|replaces: photobear'
)
legacy_allowlist=(
  'main.rs|PHOTOBEAR_BACKEND'
  'preferences.rs|PHOTOBEAR_CONFIG'
  'preferences.rs|"photobear"'
  'imagebear.desktop|application/x-photobear'
  'application-x-imagebear.xml|application/x-photobear'
  'imagebear.xml|application/x-photobear'
  'imagebear.iss.in|photobear.exe'
  'imagebear.iss.in|\PhotoBear'
)

failed=0

fail() {
  printf 'Branding check: %s\n' "$*" >&2
  failed=1
}

check_vendor_branding() {
  local file="$1"
  local status matches line_number line_text sanitized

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

is_marker_file() {
  local name="$1" marker

  for marker in "${legacy_marker_files[@]}"; do
    [ "$marker" = "$name" ] && return 0
  done
  return 1
}

check_doc_markers() {
  local file="$1"
  local name="${file##*/}"
  local starts ends

  is_marker_file "$name" || return 0
  # Windows checkouts and archives can carry CRLF line endings. Ignore the
  # carriage return so the same markers work in every packaged archive.
  starts="$(awk -v marker="$legacy_marker_start" '
    { sub(/\r$/, "") }
    $0 == marker { count++ }
    END { print count + 0 }
  ' "$file")"
  ends="$(awk -v marker="$legacy_marker_end" '
    { sub(/\r$/, "") }
    $0 == marker { count++ }
    END { print count + 0 }
  ' "$file")"
  if [ "$starts" -ne "$ends" ]; then
    fail "unbalanced legacy name markers in $name"
    return 1
  fi
  return 0
}

is_exact_allowed_line() {
  local name="$1"
  local line="${2,,}"
  local entry allow_name allow_line

  for entry in "${legacy_line_allowlist[@]}"; do
    IFS='|' read -r allow_name allow_line <<< "$entry"
    [ "$allow_name" = "$name" ] || continue
    [ "$line" = "$allow_line" ] && return 0
  done
  return 1
}

is_inside_marker_block() {
  local file="$1"
  local line_number="$2"
  local allowed

  allowed="$(awk -v start="$legacy_marker_start" -v end="$legacy_marker_end" '
    { sub(/\r$/, "") }
    $0 == start { inside = 1; next }
    $0 == end { inside = 0; next }
    inside { print NR }
  ' "$file")"
  printf '%s\n' "$allowed" | grep -Fxq "$line_number"
}

check_legacy_aliases() {
  local file="$1"
  local name="${file##*/}"
  local status matches line_number line_text entry allow_name allow_text
  local sanitized allowed

  check_doc_markers "$file" || return 0

  # Binary files are skipped: an embedded env var name is not a text leftover.
  matches="$(grep -n -I -i -E "$legacy_banned" -- "$file")" || {
    status=$?
    if [ "$status" -eq 1 ]; then
      return 0
    fi
    fail "could not scan $file for legacy aliases"
    return 0
  }

  while IFS=: read -r line_number _; do
    line_text="$(sed -n "${line_number}p" < "$file")"
    if is_exact_allowed_line "$name" "$line_text"; then
      continue
    fi
    if is_inside_marker_block "$file" "$line_number"; then
      continue
    fi
    sanitized="${line_text,,}"
    for entry in "${legacy_allowlist[@]}"; do
      IFS='|' read -r allow_name allow_text <<< "$entry"
      [ "$allow_name" = "$name" ] || continue
      allowed="${allow_text,,}"
      [ -n "$allowed" ] || continue
      sanitized="${sanitized//"$allowed"/}"
    done
    if [[ "$sanitized" == *"$legacy_banned"* ]]; then
      printf 'Branding check: %s:%s: %s\n' "$file" "$line_number" "$line_text" >&2
      fail "unlisted legacy alias in $name:$line_number"
    fi
  done <<< "$matches"
}

check_file() {
  local file="$1"

  [ -f "$file" ] || return 0
  case "$file" in
    "$script_path"|*/"$script_path") return 0 ;;
  esac

  check_vendor_branding "$file"
  check_legacy_aliases "$file"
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
      if ! dpkg-deb -R "$archive" "$tmp"; then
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
  printf 'Legacy PhotoBear aliases are allowed only where %s names the file and literal.\n' "$script_path" >&2
  exit 1
fi

printf 'Branding check passed: no CS6, Photoshop, or Adobe product branding, and no unlisted legacy PhotoBear aliases.\n'
