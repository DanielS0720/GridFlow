#!/usr/bin/env bash
# Makes the draft of a release on GitHub, with `gh` and its GH_TOKEN. It never publishes: that is for
# the owner (spec section 18, item 53). Usage:
#
#   draft-release.sh check <tag>                         fails if that release is already published
#   draft-release.sh create <tag> <folder> <notes file>  makes the draft with the files of <folder>
#
# A draft that a run left before is deleted and made again whole, so it never has files of two runs.
# Until every file is there and is the right one, its title says that it is incomplete.
# GITHUB_REPOSITORY is the repository, as `owner/name`.
set -euo pipefail

usage() {
  echo "usage: $0 check <tag> | create <tag> <folder> <notes file>" >&2
  exit 2
}
fail() {
  echo "FAILED: $1" >&2
  exit 1
}
[[ $# -ge 2 && $2 =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || usage
case $1 in
  check) [[ $# -eq 2 ]] || usage ;;
  create) [[ $# -eq 4 && -d $3 && -s $4 ]] || usage ;;
  *) usage ;;
esac
readonly tag=$2
readonly api=repos/${GITHUB_REPOSITORY:?}/releases

# Prints `<id> <draft>` for each release of the tag. By the list and not by the tag: there can be more
# than one draft, and the address of a tag only finds what is published.
releases() {
  gh api --paginate "$api?per_page=100" |
    jq --raw-output --arg tag "$tag" '.[] | select(.tag_name == $tag) | "\(.id) \(.draft)"'
}

refuse_published() {
  local id draft
  while read -r id draft; do
    [[ -z $id || $draft == true ]] ||
      fail "$tag is already published (release $id): publish a higher version, never change a published one"
  done <<<"$1"
}

found=$(releases)
refuse_published "$found"
if [[ $1 == check ]]; then
  echo "ok: $tag is not published"
  exit
fi

folder=$3
notes=$4
files=("$folder"/*)
[[ -f ${files[0]} ]] || fail "$folder has no files"
while read -r id _; do
  [[ -n $id ]] || continue
  echo "deleting the draft $id of another run"
  gh api --method DELETE "$api/$id"
done <<<"$found"

title="GridFlow ${tag#v}"
options=(--draft --verify-tag --title "$title (incomplete: do not publish)" --notes-file "$notes")
# The apps and `releases/latest` never look at one of these.
[[ $tag != *-* ]] || options+=(--prerelease)
gh release create "$tag" "${options[@]}"
gh release upload "$tag" "${files[@]}"

found=$(releases)
[[ $found =~ ^([0-9]+)\ true$ ]] || fail "there is not exactly one draft of $tag: $found"
id=${BASH_REMATCH[1]}
wanted=$(cd "$folder" && for file in *; do
  sum=$(sha256sum <"$file")
  echo "$file $(($(wc -c <"$file"))) sha256:${sum%% *} uploaded"
done | LC_ALL=C sort)
got=$(gh api --paginate "$api/$id/assets?per_page=100" |
  jq --raw-output '.[] | "\(.name) \(.size) \(.digest) \(.state)"' | LC_ALL=C sort)
[[ $got == "$wanted" ]] || fail "the draft does not have the right files:
$(diff <(echo "$wanted") <(echo "$got") || true)"
gh api --method PATCH "$api/$id" --raw-field "name=$title" --field draft=true --jq .html_url
echo "ok: the draft of $tag has its ${#files[@]} files"
