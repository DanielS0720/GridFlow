#!/usr/bin/env bash
# Builds the Windows packages, in Git Bash on Windows. Usage: build-windows.sh <version> <folder>
#
# It leaves in <folder>, which must be new or empty:
#   GridFlow-<version>-win-x64.msi            the installer
#   GridFlowApp-<version>-win-x64-full.nupkg  what an installed app downloads to update itself
#   releases.win-x64.json                     the list of updates, not signed yet
#
# GRIDFLOW_UPDATE_KEY_FILE names a public key for a test build. Without it the app trusts
# packaging/update-key.pub, and has no updates when there is no such file.
set -euo pipefail

# The folder and the name of the installation. Neither may ever be `GridFlow`, in any mix of upper
# and lower case: the books are in %LocalAppData%\GridFlow, and Velopack's uninstaller deletes both
# %LocalAppData%\<id> and %LocalAppData%\<title> (`RustAppId` in its MsiTemplate.hbs is the title;
# `CleanupDeferred` in its src/wix-dll/src/lib.rs deletes that folder). test-windows.ps1 checks it.
readonly PACK_ID=GridFlowApp
readonly PACK_TITLE='GridFlow App'
readonly CHANNEL=win-x64
readonly TARGET=x86_64-pc-windows-msvc

if [[ $# -ne 2 || -z $1 || -z $2 ]]; then
  echo "usage: $0 <version> <folder>" >&2
  exit 2
fi
version=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
if [[ -n $(ls -A "$out") ]]; then
  # `vpk` would add its packages to the list that is there.
  echo "$out is not empty" >&2
  exit 1
fi
if [[ -n ${GRIDFLOW_UPDATE_KEY_FILE:-} ]]; then
  # Cargo runs the build script in another folder.
  GRIDFLOW_UPDATE_KEY_FILE=$(cygpath -am "$GRIDFLOW_UPDATE_KEY_FILE")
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

# Before the long build, so that a tool that is missing or does not start fails in seconds.
vpk --help >/dev/null

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/app" "$work/packages"

# Before the long build: a version without notes fails in seconds. The app shows them.
bash scripts/release-notes.sh "$version" app >"$work/notes.md"

done_with() {
  echo "== $1: done at $((SECONDS / 60)) min $((SECONDS % 60)) s"
}
done_with 'tools'

# While the program is built, which for minutes at a time has work for only one processor.
{
  bash scripts/notices.sh "$work/app/THIRD_PARTY_NOTICES.html"
  done_with 'notices'
} &
notices=$!
cp LICENSE-MIT LICENSE-APACHE "$work/app/"

# With the C library inside: a new Windows does not have Visual C++'s, and without it the program
# does not start. RUSTFLAGS would win over this variable.
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS='-C target-feature=+crt-static'
# Its report, target/cargo-timings/cargo-timing.html, tells where the time went.
cargo build --release --locked --package gridflow-desktop --bin gridflow --target "$TARGET" --timings
done_with 'release build'
wait "$notices"
program=${CARGO_TARGET_DIR:-target}/$TARGET/release/gridflow.exe
if grep -aqiE '(vcruntime|msvcp)[0-9_]+\.dll' "$program"; then
  echo "gridflow.exe needs the Visual C++ library" >&2
  exit 1
fi
cp "$program" "$work/app/"

# No deltas: the app always downloads the full package (spec section 18, item 61).
vpk --yes --skip-updates pack \
  --packId "$PACK_ID" --packTitle "$PACK_TITLE" --packAuthors 'GridFlow contributors' \
  --packVersion "$version" --packDir "$(cygpath -wl "$work/app")" --mainExe gridflow.exe \
  --icon packaging/icon/gridflow.ico --channel "$CHANNEL" --runtime win-x64 \
  --msi --instLocation PerUser --noPortable --delta None \
  --releaseNotes "$(cygpath -wl "$work/notes.md")" \
  --outputDir "$(cygpath -wl "$work/packages")"

mv "$work/packages/$PACK_ID-$CHANNEL.msi" "$out/GridFlow-$version-$CHANNEL.msi"
mv "$work/packages/$PACK_ID-$version-$CHANNEL-full.nupkg" "$work/packages/releases.$CHANNEL.json" \
  "$out/"
# The rest stays behind: Setup.exe is not published, and the other lists are for old clients and
# for `vpk upload`.
done_with 'packages'
echo "gridflow.exe: $(wc -c <"$program") bytes"
ls -l "$out"
