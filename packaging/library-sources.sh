#!/usr/bin/env bash
# Downloads the source of the libfuse that is inside the AppImage, to attach it to each release: the
# LGPL 2.1 asks to offer it from the same place as the program (spec section 18, item 64). The AppImage
# runtime brings the change to libfuse and the scripts that build it. Usage: library-sources.sh <folder>
#
# packaging/about.hbs links to the same two files, and packaging/licenses/update.sh tells how to know
# which ones they are.
set -euo pipefail

if [[ $# -ne 1 || -z $1 ]]; then
  echo "usage: $0 <folder>" >&2
  exit 2
fi
mkdir -p "$1"
folder=$(cd "$1" && pwd)
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/packaging-tools.sh
source scripts/packaging-tools.sh

while read -r name sha256 url; do
  grep -qF "href=\"$url\"" packaging/about.hbs || {
    echo "FAILED: the notices do not link to $url" >&2
    exit 1
  }
  fetch_tool "$url" "$sha256" "$folder/$name"
  echo "ok: $name"
done <<'LIST'
libfuse-3.15.0.tar.xz 70589cfd5e1cff7ccd6ac91c86c01be340b227285c5e200baa284e401eea2ca0 https://github.com/libfuse/libfuse/releases/download/fuse-3.15.0/fuse-3.15.0.tar.xz
appimage-type2-runtime-3d17002.tar.gz 5203c9ddb7742cac607060662c58d22102c1e5cc5c0e8e503d174d49a4cc9be6 https://github.com/AppImage/type2-runtime/archive/3d17002ee2a519a288e28aeb7bc41af5f5adaf4e.tar.gz
LIST
