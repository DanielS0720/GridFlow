#!/usr/bin/env bash
# Prints the notes of a version. It runs with macOS's own bash, 3.2. Usage:
#
#   release-notes.sh <version>        its section of CHANGELOG.md, without the title and the empty lines
#                                     around it, for the release on GitHub (check-version.sh)
#   release-notes.sh <version> app    packaging/notes/<version>.md, for the lists of updates, where the
#                                     app reads it (packaging/build-*.sh)
#
# A version without them fails, so no package can be made without notes. The second ones have a part in
# each language of the app, and fail if one has no bullet.
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 || -z $1 || ($# -eq 2 && $2 != app) ]]; then
  echo "usage: $0 <version> [app]" >&2
  exit 2
fi
fail() {
  echo "FAILED: $1; see docs/RELEASING.md" >&2
  exit 1
}
cd "$(dirname "${BASH_SOURCE[0]}")/.."

if [[ $# -eq 2 ]]; then
  file=packaging/notes/$1.md
  [[ -f $file ]] || fail "there is no $file"
  for title in '## Español' '## English'; do
    awk -v title="$title" '
      { sub(/\r$/, "") }
      /^## / { here = $0 == title; next }
      here && /^- +[^ ]/ { found = 1 }
      END { exit !found }' "$file" || fail "$file has nothing under '$title'"
  done
  tr -d '\r' <"$file"
  exit
fi

# From the title of the version to the next one.
notes=$(awk -v title="## [$1]" '
  { sub(/\r$/, "") }
  /^## / { here = index($0, title) == 1; next }
  here && (text || NF) { print; text = 1 }' CHANGELOG.md)
[[ -n $notes ]] || fail "CHANGELOG.md has no section [$1], or it is empty"
printf '%s\n' "$notes"
