#!/usr/bin/env bash
# The tools that make the packages, for the scripts that source this file. Each one has an exact
# version and is checked against its SHA-256 before it runs. They are kept in target/, and nothing
# is installed on the system. What tells that a tool is there is its program and not its folder: the
# cache of the CI can bring the folder back without its files.

readonly CARGO_ABOUT_VERSION=0.9.3
# The same version as the `velopack` crate in Cargo.toml: change both together, and read again what
# is noted in crates/desktop/src/update/mod.rs and packaging/build-windows.sh.
readonly VPK_VERSION=1.2.161
readonly VPK_SHA256=ac9be73846d9a7a76483f8684abd1503cd50703b992727429dcdc045589c5e08
readonly CARGO_DEB_VERSION=3.8.0
readonly CARGO_DEB_SHA256=c6bd0a4affaa232814cc615b2597457f1d44fdfe1c8ebd643f3a491a1f244040
# Signs the lists of updates. The release has a program for each kind of processor.
readonly MINISIGN_VERSION=2.0.1
readonly MINISIGN_SHA256=a6e6f0eb5affcd13b730fcd04acc0537c9260ef03eee0b510af2c35255c4273d

packaging_tools=${CARGO_TARGET_DIR:-$PWD/target}/packaging-tools

# fetch_tool <url> <sha256> <file>
fetch_tool() {
  local url=$1 wanted=$2 file=$3 got
  curl -sSfL --proto '=https' --retry 3 --max-time 300 -o "$file" "$url" || return
  if command -v sha256sum >/dev/null; then
    got=$(sha256sum <"$file")
  else
    got=$(shasum -a 256 <"$file")
  fi
  if [[ ${got%% *} != "$wanted" ]]; then
    echo "$url is not the file it should be: its SHA-256 is ${got%% *}" >&2
    return 1
  fi
}

# unpack_zip <file> <folder>. The Git Bash of the Windows runners has no `unzip`, and its `tar` is
# GNU's, which does not read zip files. The `tar` of Windows and the one of macOS do.
unpack_zip() {
  case $(uname -s) in
    MINGW* | MSYS*)
      "$(cygpath "$SYSTEMROOT")/System32/tar.exe" -xf "$(cygpath -w "$1")" -C "$(cygpath -w "$2")" ;;
    Darwin) /usr/bin/tar -xf "$1" -C "$2" ;;
    *) unzip -q "$1" -d "$2" ;;
  esac
}

# Prints the path of `cargo-about`.
cargo_about() {
  local folder=$packaging_tools/cargo-about-$CARGO_ABOUT_VERSION target sha256 partial
  if [[ ! -f $folder/bin/cargo-about && ! -f $folder/bin/cargo-about.exe ]]; then
    case $(uname -s)-$(uname -m) in
      Linux-x86_64)
        target=x86_64-unknown-linux-musl
        sha256=3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4 ;;
      Linux-aarch64)
        target=aarch64-unknown-linux-musl
        sha256=eb4d9ff6ebd2518152a8308729431a04b3836e71d2bd5ead7aea69f91a71162e ;;
      Darwin-arm64)
        target=aarch64-apple-darwin
        sha256=45520df8680978a6e7c4023ace0e3f311c73efc208cd68e5a7f4ed4822fa0349 ;;
      MINGW*-x86_64 | MSYS*-x86_64)
        target=x86_64-pc-windows-msvc
        sha256=9e2942533ef1c592c4a70bdb384cae1550a3f5fc9ae40379b6662e3d2f16fe02 ;;
      # An Intel Mac: there is no program to download.
      *) target='' ;;
    esac
    # Under its own name only once it is complete, so a run that was cut short leaves nothing.
    partial=$folder.partial
    rm -rf "$partial"
    mkdir -p "$partial/bin"
    if [[ -n $target ]]; then
      fetch_tool "https://github.com/EmbarkStudios/cargo-about/releases/download/$CARGO_ABOUT_VERSION/cargo-about-$CARGO_ABOUT_VERSION-$target.tar.gz" \
        "$sha256" "$partial/archive.tar.gz" || return
      tar -xzf - -C "$partial/bin" --strip-components 1 <"$partial/archive.tar.gz" || return
      rm "$partial/archive.tar.gz"
    else
      cargo install --locked --root "$partial" "cargo-about@$CARGO_ABOUT_VERSION" >&2 || return
    fi
    rm -rf "$folder"
    mv "$partial" "$folder"
  fi
  echo "$folder/bin/cargo-about"
}

# vpk <arguments>: Velopack's packaging tool. It needs .NET 8, 9 or 10, which the GitHub runners
# have; the runtime is enough.
vpk() {
  local folder=$packaging_tools/vpk-$VPK_VERSION partial runtimes major
  if [[ ! -f $folder/tools/net8.0/any/vpk.dll ]]; then
    partial=$folder.partial
    rm -rf "$partial"
    mkdir -p "$partial"
    fetch_tool "https://api.nuget.org/v3-flatcontainer/vpk/$VPK_VERSION/vpk.$VPK_VERSION.nupkg" \
      "$VPK_SHA256" "$partial/vpk.zip" || return
    unpack_zip "$partial/vpk.zip" "$partial" || return
    rm "$partial/vpk.zip"
    rm -rf "$folder"
    mv "$partial" "$folder"
  fi
  runtimes=$(dotnet --list-runtimes) || return
  for major in 10 9 8; do
    if [[ $runtimes == *"Microsoft.NETCore.App $major."* ]]; then
      dotnet "$folder/tools/net$major.0/any/vpk.dll" "$@"
      return
    fi
  done
  echo "vpk needs .NET 8, 9 or 10" >&2
  return 1
}

# cargo_deb <arguments>: makes the `.deb`. Only on Linux with an Intel or AMD processor.
cargo_deb() {
  local folder=$packaging_tools/cargo-deb-$CARGO_DEB_VERSION partial
  if [[ ! -f $folder/usr/bin/cargo-deb ]]; then
    partial=$folder.partial
    rm -rf "$partial"
    mkdir -p "$partial"
    fetch_tool "https://github.com/kornelski/cargo-deb/releases/download/v$CARGO_DEB_VERSION/cargo-deb_$CARGO_DEB_VERSION-1_amd64.deb" \
      "$CARGO_DEB_SHA256" "$partial/cargo-deb.deb" || return
    dpkg-deb --extract "$partial/cargo-deb.deb" "$partial" || return
    rm "$partial/cargo-deb.deb"
    rm -rf "$folder"
    mv "$partial" "$folder"
  fi
  "$folder/usr/bin/cargo-deb" "$@"
}

# minisign <arguments>: signs, checks a signature or makes a key. Only on Linux.
minisign() {
  local folder=$packaging_tools/minisign-$MINISIGN_VERSION program partial
  program=$folder/minisign-linux/$(uname -m)/minisign
  if [[ ! -f $program ]]; then
    partial=$folder.partial
    rm -rf "$partial"
    mkdir -p "$partial"
    fetch_tool "https://github.com/jedisct1/minisign/releases/download/$MINISIGN_VERSION/minisign-$MINISIGN_VERSION-linux.tar.gz" \
      "$MINISIGN_SHA256" "$partial/archive.tar.gz" || return
    tar -xzf "$partial/archive.tar.gz" -C "$partial" --warning=no-unknown-keyword || return
    rm "$partial/archive.tar.gz"
    rm -rf "$folder"
    mv "$partial" "$folder"
  fi
  "$program" "$@"
}

# crate_notices <Cargo.toml>: puts in `notice_files` the path of each file with notices that comes with
# a crate. `cargo about` only knows licences, but the Apache License also asks for the NOTICE file, and
# some crates keep the notices of what they contain in others.
# It starts no program: there are about a thousand crates, and starting one takes long on Windows.
crate_notices() {
  local LC_ALL=C folder=${1//\\//} file
  notice_files=()
  if [[ ! -f $folder ]]; then
    echo "FAILED: there is no $folder, so the notices of its crate would be missing" >&2
    return 1
  fi
  shopt -s nocasematch
  for file in "${folder%/*}"/*; do
    case ${file##*/} in
      NOTICE* | COPYRIGHT* | AUTHORS* | *THIRD*PARTY* | LICENSE-BoringSSL | LICENSE-other-bits)
        [[ ! -f $file ]] || notice_files+=("$file") ;;
    esac
  done
  shopt -u nocasematch
}
