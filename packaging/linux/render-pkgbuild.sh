#!/usr/bin/env bash
# Writes the recipe of `gridflow-bin` for Arch (AUR): PKGBUILD and .SRCINFO, which the owner uploads
# by hand (spec section 18, item 55). Usage: render-pkgbuild.sh <version> <.deb> <folder>
#
# The recipe downloads the .deb of the release `v<version>`, so its SHA-256 is the one of this file:
# the release has to have the same file, byte for byte.
set -euo pipefail

if [[ $# -ne 3 || ! $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ || ! -f $2 || ! -d $3 ]]; then
  echo "usage: $0 <version> <.deb> <folder>" >&2
  exit 2
fi
version=$1
sha256=$(sha256sum <"$2")
folder=$3

# Arch allows no hyphen, and for it 0.3.0rc.1 is older than 0.3.0.
sed -e "s/@PKGVER@/${version/-/}/g" -e "s/@VERSION@/$version/g" -e "s/@SHA256@/${sha256%% *}/g" \
  "$(dirname "${BASH_SOURCE[0]}")/PKGBUILD.in" >"$folder/PKGBUILD"

# What `makepkg --printsrcinfo` writes, which only Arch has; test-linux.sh compares the two.
(
  # shellcheck disable=SC1091
  source "$folder/PKGBUILD"
  # shellcheck disable=SC2154
  {
    printf 'pkgbase = %s\n' "$pkgname"
    printf '\tpkgdesc = %s\n\tpkgver = %s\n\tpkgrel = %s\n\turl = %s\n' \
      "$pkgdesc" "$pkgver" "$pkgrel" "$url"
    for field in arch license depends optdepends provides conflicts options source sha256sums; do
      declare -n values=$field
      printf "\t$field = %s\n" "${values[@]}"
    done
    printf '\npkgname = %s\n' "$pkgname"
  }
) >"$folder/.SRCINFO"
