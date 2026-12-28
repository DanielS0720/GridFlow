#!/usr/bin/env bash
# Writes the public key that the installed apps trust: the packaging/update-key.pub of the highest
# published version, from its tag. The file is empty when there is none: nothing is published yet, or
# that version is from before the updates. Anything else that goes wrong is an error, so that
# sign-feeds.sh never takes a key that could not be read for one that does not exist.
# Usage: published-key.sh <file>
#
# It needs `gh` with its GH_TOKEN, GITHUB_REPOSITORY as `owner/name`, and the tags of the repository.
set -euo pipefail

if [[ $# -ne 1 || -z $1 ]]; then
  echo "usage: $0 <file>" >&2
  exit 2
fi
fail() {
  echo "FAILED: $1; see docs/RELEASING.md" >&2
  exit 1
}
file=$1
[[ $file == /* ]] || file=$PWD/$file
rm -f "$file"
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# Not `releases/latest`: it has nothing while a bad version is marked as a pre-release, and the apps of
# that version are still there. The versions to try, with a hyphen, do not count.
list=$(gh api --paginate "repos/${GITHUB_REPOSITORY:?}/releases?per_page=100") ||
  fail 'the releases cannot be read'
tags=$(jq --raw-output '.[] | select(.draft == false) | .tag_name' <<<"$list") ||
  fail 'the list of releases is not one'
tag=$({ grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || [[ $? -eq 1 ]]; } <<<"$tags" | sort -V | tail -n 1)
if [[ -z $tag ]]; then
  : >"$file"
  echo 'ok: no version is published yet'
  exit
fi
key=packaging/update-key.pub
there=$(git ls-tree --name-only "refs/tags/$tag" -- "$key") || fail "the tag $tag cannot be read"
if [[ -z $there ]]; then
  : >"$file"
  echo "ok: $tag has no $key, so no installed app updates itself"
  exit
fi
git show "refs/tags/$tag:$key" >"$file.partial" || fail "the $key of $tag cannot be read"
[[ $(sed -n 2p "$file.partial") == RW[QRST]* ]] || fail "the $key of $tag is not an Ed25519 key"
mv "$file.partial" "$file"
echo "ok: the installed apps trust the key of $tag"
