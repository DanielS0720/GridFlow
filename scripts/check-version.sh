#!/usr/bin/env bash
# Checks that a tag can become a release. Usage:
#
#   check-version.sh                  prints the version of the workspace
#   check-version.sh <tag> [<file>]   checks the tag, and writes the notes of the release in <file>
#
# The tag has to be `v` and the version of the workspace, the code that is here has to be the one of
# the tag, it has to be on `main`, CHANGELOG.md has to have a section for the version, with its date, and
# the app has to have its notes in each language.
set -euo pipefail

fail() {
  echo "FAILED: $1; see docs/RELEASING.md" >&2
  exit 1
}

if [[ $# -gt 2 || ($# -ge 1 && -z $1) || ($# -eq 2 && -z $2) ]]; then
  echo "usage: $0 [<tag> [<file>]]" >&2
  exit 2
fi
tag=${1:-}
notes=${2:-}
[[ $notes == '' || $notes == /* ]] || notes=$PWD/$notes
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# Every crate takes its version from here. Nothing else than a version may get to the names of files.
version=$(sed -n '/^\[workspace\.package\]$/,/^\[/ s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] ||
  fail "Cargo.toml has the version '$version', which is not 1.2.3 nor 1.2.3-rc.1"
if [[ -z $tag ]]; then
  echo "$version"
  exit
fi

[[ $tag == "v$version" ]] || fail "the tag is '$tag', and Cargo.toml has the version $version"
commit=$(git rev-parse --verify --quiet "refs/tags/$tag^{commit}") || fail "there is no tag $tag here"
[[ $commit == "$(git rev-parse HEAD)" ]] || fail "the code that is here is not the one of $tag"
git merge-base --is-ancestor "$commit" refs/remotes/origin/main || fail "$tag is not on main"

section=$(bash scripts/release-notes.sh "$version")
title=$(awk -v title="## [$version]" '{ sub(/\r$/, "") } index($0, title) == 1 { print; exit }' CHANGELOG.md)
day=${title#"## [$version] - "}
# `date` alone takes words such as `tomorrow`, and the pattern alone takes February 30.
[[ $day =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ && $(date -d "$day" +%F 2>/dev/null) == "$day" ]] ||
  fail "CHANGELOG.md says '$title', and not '## [$version] - ' and a date such as 2027-01-31"
bash scripts/release-notes.sh "$version" app >/dev/null
[[ -z $notes ]] || printf '%s\n' "$section" >"$notes"
echo "ok: $tag is the version $version, on main, in CHANGELOG.md and with its notes for the app"
