#!/usr/bin/env bash
# Writes the licences and notices of everything that GridFlow's packages contain, one HTML file for
# all of them. Usage: notices.sh <file>
#
# The file is made for each package and is not in the repository: it depends on every line of
# Cargo.lock, so a copy there would be out of date after most updates. The lint job (scripts/ci.sh)
# makes it too, so a licence that packaging/about.toml does not accept fails the pull request that
# brings it in, not the release.
set -euo pipefail

if [[ $# -ne 1 || -z $1 ]]; then
  echo "usage: $0 <file>" >&2
  exit 2
fi
case $1 in
  /* | [A-Za-z]:*) out=$1 ;;
  *) out=$PWD/$1 ;;
esac
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/packaging-tools.sh
source scripts/packaging-tools.sh

# Some crates have texts that are not UTF-8, and the `tr` and `sed` of macOS refuse those in any
# other locale.
export LC_ALL=C

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

about=$(cargo_about)
# `cargo about` needs the source of every crate, also those of the other systems.
cargo fetch --locked --quiet
"$about" generate --workspace --frozen --fail -c packaging/about.toml -o "$work/raw.html" \
  packaging/about.hbs 2>"$work/log" || {
  cat "$work/log" >&2
  exit 1
}
# It leaves such a crate out of the list, and only warns.
if grep 'has no license file' "$work/log" >&2; then
  echo "FAILED: these crates would be missing from the notices; see packaging/about.toml" >&2
  exit 1
fi

# about.hbs writes about these by hand, for these versions. The one of `velopack` also stands for the
# AppImage runtime, which comes with `vpk`. Swagger UI 5.32.6 is what comes in
# utoipa-swagger-ui-vendored 0.2.0.
lock=$(tr -d '\r' <Cargo.lock)
for crate in 'hypher 0.1.8' 'two-face 0.4.5' 'utoipa-swagger-ui-vendored 0.2.0' 'velopack 1.2.161'; do
  if [[ $lock != *"name = \"${crate% *}\""$'\n'"version = \"${crate#* }\""* ]]; then
    echo "FAILED: $crate is not in Cargo.lock; see packaging/about.hbs and packaging/licenses/update.sh" >&2
    exit 1
  fi
done

# Every hypher has to be the copy without Slovak: one from crates.io has a `source` line.
original=$'name = "hypher"\nversion = "[^"]*"\nsource'
if [[ $lock =~ $original ]]; then
  echo "FAILED: Cargo.lock has the hypher of crates.io, with GPL patterns; see vendor/hypher/README.md" >&2
  exit 1
fi

escaped() {
  tr -d '\r' <"$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'
}

# Puts the files in the places of the markers of about.hbs. The paths in the markers are of this
# computer and do not stay.
while IFS= read -r line; do
  case $line in
    '<!--file '*)
      file=${line#'<!--file '}
      escaped "${file%'-->'}"
      ;;
    '<!--crate '*)
      read -r name version manifest <<<"${line#'<!--crate '}"
      crate_notices "${manifest%'-->'}"
      # Bash 3.2, the one of macOS, takes an empty list for a variable that is not set.
      for file in ${notice_files[@]+"${notice_files[@]}"}; do
        printf '<h3>%s %s: %s</h3>\n<pre>\n' "$name" "$version" "${file##*/}"
        escaped "$file"
        printf '</pre>\n'
      done
      ;;
    *) printf '%s\n' "$line" ;;
  esac
done < <(tr -d '\r' <"$work/raw.html") >"$work/notices.html"

# What the packages must name, whatever happens to the template or the tool.
for needed in 'id="LicenseRef-Slint-Royalty-free-2.0"' 'The Inter Project Authors' \
  'SmartBear Software' 'option-ext-' 'hyph-hu.tex' 'syntaxes/02_Extra/' '^zstd-sys ' \
  '>typst-assets [0-9.]*: NOTICE<' 'id="Apache-2.0"' 'Understanding Limited' \
  'The LaTeX Project Public License' 'Mozilla Public License Version 1.1' 'UBUNTU FONT LICENCE' 'GNU LESSER GENERAL PUBLIC LICENSE' 'fuse-3.15.0.tar.xz'; do
  grep -q -- "$needed" "$work/notices.html" || {
    echo "FAILED: the notices do not have: $needed" >&2
    exit 1
  }
done
mkdir -p "$(dirname "$out")"
cp "$work/notices.html" "$out"
echo "notices: $out ($(wc -c <"$out" | tr -d ' ') bytes)"
