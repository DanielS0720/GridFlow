#!/usr/bin/env bash
# Puts together the files of a release from what the jobs of release.yml made, and checks that they
# belong together. It signs nothing. Usage: assemble-release.sh <version> <artifacts> <folder>
#
# <artifacts> has one folder for each job: windows, macos-arm64, macos-x64, linux-x64, linux-arm64 and
# library-sources. <folder> must be new or empty. The names are the ones that the app
# (crates/desktop/src/update/source.rs), the recipe of Arch and docs/DEPLOYMENT.md look for.
set -euo pipefail

if [[ $# -ne 3 || -z $1 || ! -d $2 || -z $3 ]]; then
  echo "usage: $0 <version> <artifacts> <folder>" >&2
  exit 2
fi
version=$1
artifacts=$2
out=$3
fail() {
  echo "FAILED: $1" >&2
  exit 1
}
mkdir -p "$out"
[[ -z $(ls -A "$out") ]] || fail "$out is not empty"

# take <path in the artifacts> [<name in the release>]
take() {
  [[ -s $artifacts/$1 ]] || fail "there is no $1"
  cp "$artifacts/$1" "$out/${2:-${1##*/}}"
}

sha256_of() {
  local sum
  sum=$(sha256sum <"$1")
  echo "${sum%% *}"
}

# take_updates <folder> <channel>: the list of updates and the package that it names, which has to be
# this very file: the app compares both.
take_updates() {
  local feed=releases.$2.json package=GridFlowApp-$version-$2-full.nupkg
  take "$1/$feed"
  take "$1/$package"
  jq --exit-status --arg version "$version" --arg package "$package" \
    --arg sha256 "$(sha256_of "$out/$package")" --argjson size "$(wc -c <"$out/$package")" '
      (.Assets | length) == 1 and (.Assets[0] |
        .PackageId == "GridFlowApp" and .Version == $version and .Type == "Full" and
        .FileName == $package and (.SHA256 | ascii_downcase) == $sha256 and .Size == $size)
    ' "$out/$feed" >/dev/null || fail "$feed is not the list of $package"
  jq --exit-status '.Assets[0].NotesMarkdown // "" | test("\\S")' "$out/$feed" >/dev/null ||
    fail "$feed has no release notes, which the app shows"
}

take "windows/GridFlow-$version-win-x64.msi"
take_updates windows win-x64
for arch in arm64 x64; do
  take "macos-$arch/GridFlow-$version-macos-$arch.dmg"
  take_updates "macos-$arch" "osx-$arch"
  take "linux-$arch/gridflow-api-$version-linux-$arch.tar.gz"
done
take "linux-x64/GridFlow-$version-linux-x64.AppImage"
take_updates linux-x64 linux-x64

deb=gridflow_${version}_amd64.deb
take "linux-x64/$deb"
# GitHub changes the name of a file that starts with a dot.
take linux-x64/aur/PKGBUILD "gridflow-bin-$version.PKGBUILD"
take linux-x64/aur/.SRCINFO "gridflow-bin-$version.SRCINFO"
sha256=$(sha256_of "$out/$deb")
for recipe in PKGBUILD SRCINFO; do
  grep -qF "$sha256" "$out/gridflow-bin-$version.$recipe" || fail "$recipe is of another $deb"
done

# packaging/library-sources.sh names them.
sources=0
for file in "$artifacts"/library-sources/*; do
  [[ -f $file ]] || continue
  take "library-sources/${file##*/}"
  sources=$((sources + 1))
done
[[ $sources -gt 0 ]] || fail 'the source of libfuse is missing'

for file in "$out"/*; do
  # Any other character would get another name on GitHub.
  [[ ${file##*/} =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || fail "'${file##*/}' is no name for a release"
done
ls -l "$out"
