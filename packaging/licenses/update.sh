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
readonly SPDX=v3.29.0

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
for file in "$work"/hypher/patterns/*.tex; do
  printf '================ %s\n\n' "${file##*/}"
  # The one of Bulgarian goes on with an essay on hyphenation.
  tr -d '\r' <"$file" | sed -e '/^[[:space:]]*[^%[:space:]]/,$d' -e '/^% Bulgarian hyphenation patterns$/,$d'
  echo
done >packaging/licenses/hypher.txt
get "raw.githubusercontent.com/spdx/license-list-data/$SPDX/text/GPL-2.0-or-later.txt" gpl.txt
tr -d '\r' <"$work/gpl.txt" >packaging/licenses/gpl-2.0.txt

# --- the syntaxes of two-face; its themes are not in the program
get "raw.githubusercontent.com/CosmicHorrorDev/two-face/$TWO_FACE/generated/acknowledgements_full.md" two-face.md
tr -d '\r' <"$work/two-face.md" | sed -e '/^# Themes$/,$d' >packaging/licenses/two-face.txt
grep -q '^# Syntaxes$' packaging/licenses/two-face.txt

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
      files=$(crate_notices "${manifest%'-->'}")
      while IFS= read -r file; do
        [[ -n $file ]] || continue
        printf '================ %s %s: %s\n\n' "$name" "$version" "${file##*/}"
        cat "$file"
        echo
      done <<<"$files"
      ;;
    *) printf '%s\n' "$line" ;;
  esac
done < <(tr -d '\r' <"$work/crates.txt") | tr -d '\r' >packaging/licenses/velopack-crates.txt
