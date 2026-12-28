#!/usr/bin/env bash
# Writes again the texts of this folder that come from elsewhere: what the packages contain and no
# crate ships. Run it by hand when scripts/notices.sh says that a version changed, and read the
# difference: a new licence may ask for something else. The build of a package only reads the files.
# Usage: update.sh
#
# velopack.txt (the LICENSE of Velopack) and swagger-ui.txt (the two `*.LICENSE.txt` of the npm
# package swagger-ui-dist 5.32.6) are copies made by hand.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
# shellcheck source=scripts/packaging-tools.sh
source scripts/packaging-tools.sh

# The commits of the tags in the comments: a tag can be moved.
readonly HYPHER=d81cc506416bffef2a75ee2dc969d4b41bc36613 # v0.1.8
readonly TWO_FACE=4f766bcb4499f6340e8d6dd715ab64f52c6e8ca4 # v0.4.5
readonly VELOPACK=92d6a1c91716729d449034df5c50307dcce39493 # 1.2.161, VPK_VERSION
readonly LICENSE_LIST=31ba1a50e5397e00a304dbadc76531740e89ee48 # spdx/license-list-data v3.29.0
readonly UBUNTU_FONT=90abd17b4f97671435798b6147b698aa9087612f # google/fonts; the text has no versions
# The AppImage runtime that `vpk` has, and what is linked in it. `<AppImage> --appimage-version` tells
# the commit of the runtime; its scripts name the versions of libfuse and squashfuse, and the others
# are the ones of Alpine 3.21. When it changes, change also the links to the
# source in about.hbs and the files of packaging/library-sources.sh.
readonly RUNTIME=3d17002ee2a519a288e28aeb7bc41af5f5adaf4e # 2026-03-07
readonly LIBFUSE=6d08472ea47db895748d5ca7d3daf032c3fefcf8 # fuse-3.15.0
readonly SQUASHFUSE=775b4cc72ab47641637897f11ce0da15d5c1f115 # 0.5.2
readonly MUSL=0784374d561435f7c787a555aeab8ede699ed298 # v1.2.5, in a mirror: the original refuses curl
readonly MIMALLOC=8c532c32c3c96e5ba1f2283e032f69ead8add00f # v2.1.7
readonly ZLIB=51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf # v1.3.1
readonly ZSTD=794ea1b0afca0f020f4e57b6732332231fb23c70 # v1.5.6

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

get() {
  curl -sSfL --proto '=https' --retry 3 -o "$work/$2" "https://$1"
}

unpack() {
  get "codeload.github.com/$1/tar.gz/$2" "$3.tar.gz"
  mkdir "$work/$3"
  tar -xzf - -C "$work/$3" --strip-components 1 <"$work/$3.tar.gz"
}

# --- the hyphenation patterns of hypher: the comment at the top of each file, which has its licence
unpack typst/hypher "$HYPHER" hypher
# Slovak is not in vendor/hypher: it is only under the GPL.
rm "$work/hypher/patterns/hyph-sk.tex"
for file in "$work"/hypher/patterns/*.tex; do
  printf '================ %s\n\n' "${file##*/}"
  # The one of Bulgarian goes on with an essay on hyphenation.
  tr -d '\r' <"$file" | sed -e '/^[[:space:]]*[^%[:space:]]/,$d' -e '/^% Bulgarian hyphenation patterns$/,$d'
  echo
done >packaging/licenses/hypher.txt
# The texts that they only link: the LaTeX Project Public License, in its last version, because most of
# them take any later one, and the Mozilla Public License of Hungarian.
for licence in LPPL-1.3c MPL-1.1; do
  get "raw.githubusercontent.com/spdx/license-list-data/$LICENSE_LIST/text/$licence.txt" licence.txt
  tr -d '\r' <"$work/licence.txt" >"packaging/licenses/$licence.txt"
done

# --- the syntaxes of two-face; its themes are not in the program
get "raw.githubusercontent.com/CosmicHorrorDev/two-face/$TWO_FACE/generated/acknowledgements_full.md" two-face.md
tr -d '\r' <"$work/two-face.md" | sed -e '/^# Themes$/,$d' >packaging/licenses/two-face.txt
grep -q '^# Syntaxes$' packaging/licenses/two-face.txt

# --- the AppImage: the runtime at its start, and the font in the windows of Velopack's updater
{
  while read -r name path; do
    get "raw.githubusercontent.com/$path" licence.txt
    printf '================ %s\n\n' "$name"
    tr -d '\r' <"$work/licence.txt"
    echo
  done <<LIST
type2-runtime AppImage/type2-runtime/$RUNTIME/LICENSE
libfuse libfuse/libfuse/$LIBFUSE/LGPL2.txt
squashfuse vasi/squashfuse/$SQUASHFUSE/LICENSE
musl kraj/musl/$MUSL/COPYRIGHT
mimalloc microsoft/mimalloc/$MIMALLOC/LICENSE
zlib madler/zlib/$ZLIB/LICENSE
zstd facebook/zstd/$ZSTD/LICENSE
LIST
} >packaging/licenses/appimage-runtime.txt
get "raw.githubusercontent.com/google/fonts/$UBUNTU_FONT/ufl/ubuntu/UFL.txt" ubuntu-font.txt
tr -d '\r' <"$work/ubuntu-font.txt" >packaging/licenses/ubuntu-font.txt

# --- the crates inside Velopack's programs: `velopack_wix` (the installer's library) has the ones
# of the updater and of the launcher too, for every system
unpack velopack/velopack "$VELOPACK" velopack
about=$(cargo_about)
"$about" generate --manifest-path "$work/velopack/src/wix-dll/Cargo.toml" --locked --fail \
  -c packaging/about.toml -o "$work/crates.txt" packaging/licenses/velopack-crates.hbs \
  2>"$work/log" || {
  cat "$work/log" >&2
  exit 1
}
if grep 'has no license file' "$work/log" >&2; then exit 1; fi
while IFS= read -r line; do
  case $line in
    '<!--crate '*)
      read -r name version manifest <<<"${line#'<!--crate '}"
      crate_notices "${manifest%'-->'}"
      for file in ${notice_files[@]+"${notice_files[@]}"}; do
        printf '================ %s %s: %s\n\n' "$name" "$version" "${file##*/}"
        cat "$file"
        echo
      done
      ;;
    *) printf '%s\n' "$line" ;;
  esac
done < <(tr -d '\r' <"$work/crates.txt") | tr -d '\r' >packaging/licenses/velopack-crates.txt
