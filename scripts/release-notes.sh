#!/usr/bin/env bash
# Prints the notes of a version: its section of CHANGELOG.md, without the title and the empty lines
# around it. They go in the release on GitHub (check-version.sh) and in the lists of updates, where the
# app reads them (packaging/build-*.sh). A version without a section fails, so no package can be made
# without notes. It runs with macOS's own bash, 3.2. Usage: release-notes.sh <version>
set -euo pipefail

if [[ $# -ne 1 || -z $1 ]]; then
  echo "usage: $0 <version>" >&2
  exit 2
fi
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# From the title of the version to the next one.
notes=$(awk -v title="## [$1]" '
  { sub(/\r$/, "") }
  /^## / { here = index($0, title) == 1; next }
  here && (text || NF) { print; text = 1 }' CHANGELOG.md)
if [[ -z $notes ]]; then
  echo "FAILED: CHANGELOG.md has no section [$1], or it is empty; see docs/RELEASING.md" >&2
  exit 1
fi
printf '%s\n' "$notes"
