#!/usr/bin/env bash
# Builds the macOS packages, on a Mac of either kind. Usage: build-macos.sh <arm64|x64> <version> <folder>
#
# It leaves in <folder>, which must be new or empty:
#   GridFlow-<version>-macos-<arch>.dmg        the disk image, with the app and a link to Applications
#   GridFlowApp-<version>-osx-<arch>-full.nupkg  what an installed app downloads to update itself
#   releases.osx-<arch>.json                   the list of updates, not signed yet
#
# There is no Apple identity: the signature is an ad-hoc one, which only proves that the bundle is
# complete. GRIDFLOW_UPDATE_KEY_FILE is as in build-windows.sh. It runs with macOS's own bash, 3.2.
set -euo pipefail

# On macOS Velopack 1.2.161 only writes and deletes the bundle itself, wherever it is, and
# ~/Library/Caches/velopack/<id>, and it logs to ~/Library/Logs/velopack_<id>.log (`apply_osx_impl.rs`
# and `util_osx.rs` in its src/bins; `locator.rs` and `logging.rs` in its src/lib-rust). The books are
# in ~/Library/Application Support/GridFlow. The title only names the bundle and the updater's
# windows here, so it can be `GridFlow`, unlike on Windows.
readonly PACK_ID=GridFlowApp
readonly PACK_TITLE=GridFlow
readonly BUNDLE_ID=io.github.daniels0720.gridflow
# The oldest macOS: Rust's own limit for Apple Silicon, and the same for Intel. For the C code too.
export MACOSX_DEPLOYMENT_TARGET=11.0

if [[ $# -ne 3 || -z $2 || -z $3 ]]; then
  echo "usage: $0 <arm64|x64> <version> <folder>" >&2
  exit 2
fi
case $1 in
  arm64) target=aarch64-apple-darwin machine=arm64 ;;
  x64) target=x86_64-apple-darwin machine=x86_64 ;;
  *)
    echo "$1 is not arm64 or x64" >&2
    exit 2
    ;;
esac
if [[ $(uname -s) != Darwin ]]; then
  echo "vpk only makes the macOS packages on a Mac" >&2
  exit 1
fi
arch=$1
version=$2
channel=osx-$arch
mkdir -p "$3"
out=$(cd "$3" && pwd)
if [[ -n $(ls -A "$out") ]]; then
  # `vpk` would add its packages to the list that is there.
  echo "$out is not empty" >&2
  exit 1
fi
if [[ -n ${GRIDFLOW_UPDATE_KEY_FILE:-} ]]; then
  # Cargo runs the build script in another folder.
  GRIDFLOW_UPDATE_KEY_FILE=$(cd "$(dirname "$GRIDFLOW_UPDATE_KEY_FILE")" && pwd)/$(basename "$GRIDFLOW_UPDATE_KEY_FILE")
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
if [[ ! -d $(rustc --print target-libdir --target "$target") ]]; then
  echo "Rust cannot build for $target here: rustup target add $target" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Before the long build: a version without notes fails in seconds. The app shows them.
bash scripts/release-notes.sh "$version" app >"$work/notes.md"

done_with() {
  echo "== $1: done at $((SECONDS / 60)) min $((SECONDS % 60)) s"
}

# package <program> <new folder>: the app, signed and packed by `vpk` in <folder>/packages, and the
# disk image <folder>/GridFlow.dmg.
package() {
  local program=$1 folder=$2
  local contents=$folder/bundle/GridFlow.app/Contents
  mkdir -p "$contents/MacOS" "$contents/Resources" "$folder/packages" "$folder/image"
  install -m 755 "$program" "$contents/MacOS/gridflow"
  # `files.rs` looks for the notices in Resources.
  install -m 644 "$work/THIRD_PARTY_NOTICES.html" LICENSE-MIT LICENSE-APACHE \
    packaging/icon/gridflow.icns "$contents/Resources/"
  # Apple's version numbers have no `-test.1`. The languages are the ones of the app: without them
  # the dialogs of macOS to open and save would always be in English.
  cat >"$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleName</key><string>GridFlow</string>
  <key>CFBundleExecutable</key><string>gridflow</string>
  <key>CFBundleIconFile</key><string>gridflow.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>${version%%[-+]*}</string>
  <key>CFBundleVersion</key><string>${version%%[-+]*}</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>es</string></array>
  <key>LSApplicationCategoryType</key><string>public.app-category.finance</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
  plutil -lint "$contents/Info.plist"

  # `vpk` adds its updater and then signs the whole bundle with the identity `-`: no identity. It also
  # turns on macOS's hardened runtime, and its own entitlements would take most of it away again:
  # generated code, libraries of others and DYLD variables. GridFlow and the updater need none.
  # No deltas: the app always downloads the full package (spec section 18, item 61).
  vpk --yes --skip-updates pack \
    --packId "$PACK_ID" --packTitle "$PACK_TITLE" --packAuthors 'GridFlow contributors' \
    --packVersion "$version" --packDir "$folder/bundle/GridFlow.app" --mainExe gridflow \
    --channel "$channel" --runtime "$channel" --signAppIdentity=- \
    --signEntitlements packaging/gridflow.entitlements --noInst --delta None \
    --releaseNotes "$work/notes.md" --outputDir "$folder/packages"

  # The app exactly as `vpk` packed it.
  ditto -x -k "$folder/packages/$PACK_ID-$channel-Portable.zip" "$folder/image"
  codesign --verify --deep --strict "$folder/image/$PACK_TITLE.app"
  ln -s /Applications "$folder/image/Applications"
  # Not `hdiutil makehybrid`: it gives the files old Finder attributes, and with them the signature of
  # the copied app is not valid. `create` mounts the new image, and on the GitHub runners the antivirus
  # of macOS sometimes keeps it busy and makes that fail (actions/runner-images#7522): hence the tries.
  local try=1
  until hdiutil create -volname GridFlow -fs HFS+ -format UDZO -ov -srcfolder "$folder/image" \
    "$folder/GridFlow.dmg"; do
    if [[ $try -ge 5 ]]; then
      echo "hdiutil could not make the image in $try tries" >&2
      exit 1
    fi
    try=$((try + 1))
    sleep 5
  done

  # The app as a person gets it: making the image must not have changed it.
  local valid=true
  mkdir "$folder/mounted"
  hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$folder/mounted" "$folder/GridFlow.dmg"
  codesign --verify --deep --strict --verbose=2 "$folder/mounted/$PACK_TITLE.app" || valid=false
  hdiutil detach -quiet -force "$folder/mounted"
  if [[ $valid != true ]]; then
    echo 'the signature of the app is not valid inside the image' >&2
    exit 1
  fi
}

vpk --help >/dev/null
bash scripts/notices.sh "$work/THIRD_PARTY_NOTICES.html"
done_with 'tools and notices'

# Everything but the long build, with a program that does nothing: what is wrong with the packing
# fails now and not twenty minutes later.
echo 'int main(void) { return 0; }' | cc -arch "$machine" -x c -o "$work/stand-in" -
package "$work/stand-in" "$work/rehearsal"
rm -rf "$work/rehearsal"
done_with 'rehearsal of the packing'

# Its report, target/cargo-timings/cargo-timing.html, tells where the time went.
cargo build --release --locked --package gridflow-desktop --bin gridflow --target "$target" --timings
done_with 'release build'

program=${CARGO_TARGET_DIR:-target}/$target/release/gridflow
package "$program" "$work/real"
mv "$work/real/GridFlow.dmg" "$out/GridFlow-$version-macos-$arch.dmg"
mv "$work/real/packages/$PACK_ID-$version-$channel-full.nupkg" \
  "$work/real/packages/releases.$channel.json" "$out/"
done_with 'packages'
echo "gridflow: $(wc -c <"$program" | tr -d ' ') bytes"
ls -l "$out"
