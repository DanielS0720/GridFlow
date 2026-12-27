#!/usr/bin/env bash
# Builds the Linux packages, inside the image of docker/release-linux.Dockerfile, which says how to
# run it. Usage: build-linux.sh [--debug] <version> <folder>
#
# It leaves in <folder>, which must be new or empty:
#   GridFlow-<version>-linux-x64.AppImage         one file for any distribution, which updates itself
#   GridFlowApp-<version>-linux-x64-full.nupkg    what the AppImage downloads to update itself
#   releases.linux-x64.json                       the list of updates, not signed yet
#   gridflow_<version>_amd64.deb                  for Ubuntu 22.04, Debian 12 and newer
#   gridflow-api-<version>-linux-x64.tar.gz       the server alone
#   aur/PKGBUILD, aur/.SRCINFO                    the recipe for Arch (AUR), made from the .deb
#
# GRIDFLOW_UPDATE_KEY_FILE is as in build-windows.sh.
#
# --debug packs a debug build, to try the packaging without the long release build. It refuses to
# run in CI, the only place where releases are made, and `-debug` goes in the name of each package. The
# list of updates and the recipe keep their names and the ones of the release inside, so neither finds
# these packages.
set -euo pipefail

readonly PACK_ID=GridFlowApp
readonly PACK_TITLE=GridFlow
readonly CHANNEL=linux-x64

profile=release
if [[ ${1:-} == --debug ]]; then
  profile=debug
  shift
fi
if [[ $# -ne 2 || -z $1 || -z $2 ]]; then
  echo "usage: $0 [--debug] <version> <folder>" >&2
  exit 2
fi
if [[ $profile == debug && -n ${CI:-}${GITHUB_ACTIONS:-} ]]; then
  echo 'refused: --debug is never for CI, where releases are made' >&2
  exit 2
fi
# With a newer C library than the one of Ubuntu 22.04 the program would not start there.
if [[ $(uname -m) != x86_64 || $(getconf GNU_LIBC_VERSION) != 'glibc 2.35' ]]; then
  echo 'run this in the image of docker/release-linux.Dockerfile' >&2
  exit 1
fi
version=$1
label=$version
[[ $profile == release ]] || label=$version-debug
mkdir -p "$2"
out=$(cd "$2" && pwd)
if [[ -n $(ls -A "$out") ]]; then
  # `vpk` would add its packages to the list that is there.
  echo "$out is not empty" >&2
  exit 1
fi
if [[ -n ${GRIDFLOW_UPDATE_KEY_FILE:-} ]]; then
  # Cargo runs the build script in another folder.
  GRIDFLOW_UPDATE_KEY_FILE=$(realpath "$GRIDFLOW_UPDATE_KEY_FILE")
  export GRIDFLOW_UPDATE_KEY_FILE
fi
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/packaging-tools.sh
source scripts/packaging-tools.sh

# The app compares its own version with the one in the list: with two different ones it would offer
# the update for ever.
built=$(cargo pkgid --package gridflow-desktop)
if [[ ${built##*[@#]} != "$version" ]]; then
  echo "Cargo.toml has version ${built##*[@#]}, not $version" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

done_with() {
  echo "== $1: done at $((SECONDS / 60)) min $((SECONDS % 60)) s"
}

# package <app> <server> <new folder>: every package, in <folder>/out.
package() {
  local app=$1 server=$2 folder=$3
  local staged=$folder/target/release appdir=$folder/GridFlow.AppDir tar_folder=$folder/server
  mkdir -p "$staged" "$appdir/usr/bin" "$folder/packages" "$tar_folder" "$folder/out/aur"

  # The .deb: crates/desktop/Cargo.toml says what is in it. `cargo-deb` takes the files from a
  # target folder of its own, so it never packs an older build.
  install -m 755 "$app" "$staged/gridflow"
  install -m 644 "$work/THIRD_PARTY_NOTICES.html" "$staged/"
  echo 'Installed by a package of the system: that is what updates GridFlow.' \
    >"$staged/gridflow.packaged"
  # A `~` goes before nothing at all: 0.3.0~rc.1 is older than 0.3.0. The release build has no
  # symbols already.
  CARGO_TARGET_DIR=$folder/target cargo_deb --package gridflow-desktop --no-build --no-strip \
    --locked --deb-version "${version/-/\~}" --output "$folder/out/gridflow_${label}_amd64.deb"

  # The AppImage. With a folder that ends in `.AppDir`, `vpk` only adds its updater and the
  # manifest. The notices go beside the program, where `files.rs` looks for them.
  install -m 755 "$app" "$appdir/usr/bin/gridflow"
  install -m 644 "$work/THIRD_PARTY_NOTICES.html" LICENSE-MIT LICENSE-APACHE "$appdir/usr/bin/"
  install -m 644 packaging/linux/gridflow.desktop "$appdir/"
  echo "X-AppImage-Version=$version" >>"$appdir/gridflow.desktop"
  install -m 644 packaging/icon/gridflow-256.png "$appdir/gridflow.png"
  ln -s gridflow.png "$appdir/.DirIcon"
  ln -s usr/bin/gridflow "$appdir/AppRun"
  # No deltas: the app always downloads the full package (spec section 18, item 61).
  vpk --yes --skip-updates pack \
    --packId "$PACK_ID" --packTitle "$PACK_TITLE" --packAuthors 'GridFlow contributors' \
    --packVersion "$version" --packDir "$appdir" --mainExe gridflow \
    --channel "$CHANNEL" --runtime "$CHANNEL" --delta None --outputDir "$folder/packages"
  mv "$folder/packages/$PACK_ID-$CHANNEL.AppImage" "$folder/out/GridFlow-$label-$CHANNEL.AppImage"
  mv "$folder/packages/$PACK_ID-$version-$CHANNEL-full.nupkg" \
    "$folder/out/$PACK_ID-$label-$CHANNEL-full.nupkg"
  mv "$folder/packages/releases.$CHANNEL.json" "$folder/out/"

  # The server, with everything at the top level (docs/DEPLOYMENT.md).
  install -m 755 "$server" "$tar_folder/gridflow-api"
  install -m 644 "$work/THIRD_PARTY_NOTICES.html" LICENSE-MIT LICENSE-APACHE "$tar_folder/"
  tar --create --gzip --owner=0 --group=0 --numeric-owner --directory "$tar_folder" \
    --file "$folder/out/gridflow-api-$label-$CHANNEL.tar.gz" \
    gridflow-api LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES.html

  bash packaging/linux/render-pkgbuild.sh "$version" "$folder/out/gridflow_${label}_amd64.deb" \
    "$folder/out/aur"
}

vpk --help >/dev/null
cargo_deb --version >/dev/null
bash scripts/notices.sh "$work/THIRD_PARTY_NOTICES.html"
done_with 'tools and notices'

# Everything but the long build, with a program that does nothing: what is wrong with the packing
# fails now and not twenty minutes later.
echo 'int main(void) { return 0; }' | gcc -x c -o "$work/stand-in" -
package "$work/stand-in" "$work/stand-in" "$work/rehearsal"
rm -rf "$work/rehearsal"
done_with 'rehearsal of the packing'

# Together, because the app has the whole server inside: apart, nearly all would be built twice.
options=(--locked --package gridflow-desktop --bin gridflow --package gridflow-api
  --bin gridflow-api)
if [[ $profile == release ]]; then
  # Its report, target/cargo-timings/cargo-timing.html, tells where the time went.
  options+=(--release --timings)
fi
cargo build "${options[@]}"
done_with "$profile build"

programs=${CARGO_TARGET_DIR:-target}/$profile
package "$programs/gridflow" "$programs/gridflow-api" "$work/real"
cp -R "$work/real/out/." "$out/"
done_with 'packages'
if [[ $profile == debug ]]; then
  echo 'THIS IS A DEBUG BUILD: only to try the packaging'
fi
ls -l "$programs/gridflow" "$programs/gridflow-api" "$out" "$out/aur"
