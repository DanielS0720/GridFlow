#!/usr/bin/env bash
# Tests check-version.sh, release-notes.sh, crate_notices, assemble-release.sh, push-image.sh,
# draft-release.sh and published-key.sh with a repository, a crate, packages, images, a registry and a GitHub that are not
# real. Needs only Git and jq, no network. release.yml also tests the signature, and the images with a
# real registry.
# Usage: test-release.sh
#
# The dollars and backquotes in single quotes are the test: nothing may run them.
# shellcheck disable=SC2016
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# expect <0|1> <part of what it says> <command>
expect() {
  local wanted=$1 text=$2 status=0
  shift 2
  "$@" >"$work/output" 2>&1 || status=$?
  if [[ $status -ne $wanted || $(<"$work/output") != *"$text"* ]]; then
    printf 'FAILED: "%s" ended with %s, not %s with "%s":\n' "$*" "$status" "$wanted" "$text" >&2
    cat "$work/output" >&2
    exit 1
  fi
}

# --- check-version.sh -----------------------------------------------------------------------------
repo=$work/repo
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init --quiet --initial-branch=main "$repo"
cd "$repo"
git config user.name test
git config user.email test@localhost
mkdir -p scripts packaging/notes
cp "$root/scripts/check-version.sh" "$root/scripts/release-notes.sh" scripts/

# app_notes <version> <Spanish part> <English part>
app_notes() {
  printf '## Español\n\n%s\n\n## English\n\n%s\n' "$2" "$3" >"packaging/notes/$1.md"
}
# release <version in Cargo.toml> <version in CHANGELOG.md>
release() {
  printf '[workspace]\nversion = "9.9.9"\n\n[workspace.package]\nversion = "%s"\nedition = "2024"\n\n[workspace.dependencies]\nversion = "8.8.8"\n' \
    "$1" >Cargo.toml
  printf '# Changelog\n\n## [%s] - 2027-01-01\n\n### Added\n\n- `$(touch bad)` and "quotes".\n\n## [0.1.0]\n\n- Old.\n' \
    "$2" >CHANGELOG.md
  app_notes "$2" '- Nuevo.' '- New.'
  git add .
  git commit --quiet --allow-empty -m "$1"
}
on_main() {
  git update-ref refs/remotes/origin/main HEAD
}

release 0.3.0 0.3.0
on_main
git tag v0.3.0
git tag v0.3.1
git tag -a -m annotated 0.3.0
expect 0 0.3.0 bash scripts/check-version.sh
expect 0 'ok: v0.3.0' bash scripts/check-version.sh v0.3.0 notes.md
[[ $(<notes.md) == $'### Added\n\n- `$(touch bad)` and "quotes".' ]] || {
  echo 'FAILED: the notes are not the section of the changelog' >&2
  exit 1
}
expect 1 "the tag is 'v0.3.1'" bash scripts/check-version.sh v0.3.1
expect 1 "the tag is '0.3.0'" bash scripts/check-version.sh 0.3.0
expect 1 "the tag is 'v0.3.0;ls'" bash scripts/check-version.sh 'v0.3.0;ls'
expect 2 usage bash scripts/check-version.sh ''

release 0.4.0 0.4.0
expect 1 'there is no tag' bash scripts/check-version.sh v0.4.0
git tag -a -m annotated v0.4.0
expect 1 'is not on main' bash scripts/check-version.sh v0.4.0
on_main
expect 0 'ok: v0.4.0' bash scripts/check-version.sh v0.4.0
git commit --quiet --allow-empty -m later
expect 1 'is not the one of v0.4.0' bash scripts/check-version.sh v0.4.0

release 0.5.0 0.5.0-rc.1
on_main
git tag v0.5.0
expect 1 'no section [0.5.0]' bash scripts/check-version.sh v0.5.0
printf '## [0.5.0]\n\n## [0.4.0]\n\n- Old.\n' >CHANGELOG.md
expect 1 'no section [0.5.0]' bash scripts/check-version.sh v0.5.0
expect 1 'no section [0.5.0]' bash scripts/release-notes.sh 0.5.0
expect 0 '- Old.' bash scripts/release-notes.sh 0.4.0
expect 2 usage bash scripts/release-notes.sh ''
printf '## [0.5.0]\r\n\r\n- New.\r\n' >CHANGELOG.md
[[ $(bash scripts/release-notes.sh 0.5.0) == '- New.' ]] || {
  echo 'FAILED: the notes keep the line ends of Windows' >&2
  exit 1
}

# What the app shows.
printf '## [0.5.0] - 2027-01-01\r\n\r\n- New.\r\n' >CHANGELOG.md
expect 1 'there is no packaging/notes/0.5.0.md' bash scripts/check-version.sh v0.5.0
app_notes 0.5.0 '- Nuevo.' ''
expect 1 "has nothing under '## English'" bash scripts/check-version.sh v0.5.0
app_notes 0.5.0 'Nuevo.' '- New.'
expect 1 "has nothing under '## Español'" bash scripts/check-version.sh v0.5.0
printf '## English\r\n\r\n- New.\r\n\r\n## Español\r\n\r\n- Nuevo.\r\n' >packaging/notes/0.5.0.md
expect 0 'ok: v0.5.0' bash scripts/check-version.sh v0.5.0
[[ $(bash scripts/release-notes.sh 0.5.0 app) == $'## English\n\n- New.\n\n## Español\n\n- Nuevo.' ]] || {
  echo 'FAILED: the notes of the app are not its file' >&2
  exit 1
}
expect 2 usage bash scripts/release-notes.sh 0.5.0 other
for title in '## [0.5.0] - Unreleased' '## [0.5.0]' '## [0.5.0] 2027-01-01' '## [0.5.0] - 2027-1-1' \
  '## [0.5.0] - 2027-02-30' '## [0.5.0] - tomorrow' '## [0.5.0] - 2027-01-01 (Unreleased)'; do
  printf '%s\n\n- New.\n' "$title" >CHANGELOG.md
  expect 1 'and a date such as 2027-01-31' bash scripts/check-version.sh v0.5.0
  expect 0 '- New.' bash scripts/release-notes.sh 0.5.0
done
release '1.0.0"$(ls)' 1.0.0
expect 1 'which is not 1.2.3' bash scripts/check-version.sh
echo 'ok: check-version.sh'

# --- crate_notices ---------------------------------------------------------------------------------
# notices_of <Cargo.toml>: as notices.sh does, where a failure has to stop the script.
notices_of() {
  bash -euo pipefail -c 'source "$1/scripts/packaging-tools.sh"
    crate_notices "$2"
    echo "found:${notice_files[*]##*/}."' bash "$root" "$1"
}
mkdir "$work/crate"
touch "$work/crate/"{Cargo.toml,NOTICE,authors.txt,README.md}
expect 0 'found:NOTICE authors.txt.' notices_of "$work/crate/Cargo.toml"
expect 1 "there is no $work/gone/Cargo.toml" notices_of "$work/gone/Cargo.toml"
echo 'ok: crate_notices'

# --- assemble-release.sh --------------------------------------------------------------------------
cd "$work"
artifacts=$work/artifacts
assemble() {
  rm -rf "$work/release"
  bash "$root/packaging/assemble-release.sh" 0.3.0 "$artifacts" "$work/release"
}
# updates <folder> <channel>: a package and its list, as `vpk` writes them.
updates() {
  local package=GridFlowApp-0.3.0-$2-full.nupkg sum
  mkdir -p "$artifacts/$1"
  echo "package of $2" >"$artifacts/$1/$package"
  sum=$(sha256sum <"$artifacts/$1/$package")
  sum=${sum%% *}
  printf '{"Assets":[{"PackageId":"GridFlowApp","Version":"0.3.0","Type":"Full","FileName":"%s","SHA1":"","SHA256":"%s","Size":%s,"NotesMarkdown":"\\n- New.\\n"}]}' \
    "$package" "${sum^^}" "$(wc -c <"$artifacts/$1/$package")" >"$artifacts/$1/releases.$2.json"
}
updates windows win-x64
updates macos-arm64 osx-arm64
updates macos-x64 osx-x64
updates linux-x64 linux-x64
mkdir -p "$artifacts/linux-arm64" "$artifacts/linux-x64/aur" "$artifacts/library-sources"
for file in windows/GridFlow-0.3.0-win-x64.msi macos-arm64/GridFlow-0.3.0-macos-arm64.dmg \
  macos-x64/GridFlow-0.3.0-macos-x64.dmg linux-x64/GridFlow-0.3.0-linux-x64.AppImage \
  linux-x64/gridflow_0.3.0_amd64.deb linux-x64/gridflow-api-0.3.0-linux-x64.tar.gz \
  linux-arm64/gridflow-api-0.3.0-linux-arm64.tar.gz library-sources/libfuse.tar.xz; do
  echo "$file" >"$artifacts/$file"
done
bash "$root/packaging/linux/render-pkgbuild.sh" 0.3.0 "$artifacts/linux-x64/gridflow_0.3.0_amd64.deb" \
  "$artifacts/linux-x64/aur"

expect 0 gridflow-bin-0.3.0.SRCINFO assemble
cp -R "$work/release" "$work/good"
[[ $(find "$work/good" -type f | wc -l) -eq 18 ]] || {
  echo 'FAILED: the release does not have 18 files' >&2
  exit 1
}
echo changed >>"$artifacts/linux-x64/gridflow_0.3.0_amd64.deb"
expect 1 'PKGBUILD is of another' assemble
cp "$work/good/gridflow_0.3.0_amd64.deb" "$artifacts/linux-x64/"
echo changed >>"$artifacts/macos-x64/GridFlowApp-0.3.0-osx-x64-full.nupkg"
expect 1 'releases.osx-x64.json is not the list' assemble
updates macos-x64 osx-x64
cp "$artifacts/windows/releases.win-x64.json" "$artifacts/macos-x64/releases.osx-x64.json"
expect 1 'releases.osx-x64.json is not the list' assemble
updates macos-x64 osx-x64
for notes in '"\n"' null; do
  jq --argjson notes "$notes" '.Assets[0].NotesMarkdown = $notes' "$work/good/releases.osx-x64.json" \
    >"$artifacts/macos-x64/releases.osx-x64.json"
  expect 1 'releases.osx-x64.json has no release notes' assemble
done
updates macos-x64 osx-x64
rm "$artifacts/windows/GridFlow-0.3.0-win-x64.msi"
expect 1 'there is no windows/GridFlow-0.3.0-win-x64.msi' assemble
echo 'ok: assemble-release.sh'

# --- push-image.sh --------------------------------------------------------------------------------
# A registry in a folder. It takes an image only if every file that it names is there and is right.
mkdir -p "$work/bin" "$work/registry"
export registry=$work/registry
cat >"$work/bin/skopeo" <<'SKOPEO'
#!/usr/bin/env bash
set -euo pipefail
case $1 in
  copy)
    layout=${*: -2:1} layout=${layout#oci:} layout=${layout%:*} target=${*: -1}
    has() {
      [[ $(sha256sum <"$layout/blobs/sha256/$1") == "$1 "* ]]
    }
    index=$(jq -r '.manifests[0].digest | ltrimstr("sha256:")' "$layout/index.json")
    has "$index"
    for manifest in $(jq -r '.manifests[].digest | ltrimstr("sha256:")' "$layout/blobs/sha256/$index"); do
      has "$manifest"
      for blob in $(jq -r '.config, .layers[] | .digest | ltrimstr("sha256:")' \
        "$layout/blobs/sha256/$manifest"); do
        has "$blob"
      done
    done
    cp "$layout/blobs/sha256/$index" "$registry/${target##*:}" ;;
  inspect)
    target=${*: -1}
    cat "$registry/${target##*:}" ;;
  *) exit 9 ;;
esac
SKOPEO
chmod +x "$work/bin/skopeo"

# image <architecture>: an archive as `docker buildx build` writes it. Its files are read-only, and the
# two images have a layer in common.
image() {
  local folder=$work/image-$1 layers='' text digest
  mkdir -p "$folder/blobs/sha256"
  # Writes a file and leaves its line in `line`.
  add_blob() {
    digest=$(printf '%s' "$1" | sha256sum)
    digest=${digest%% *}
    printf '%s' "$1" >"$folder/blobs/sha256/$digest"
    line="{\"mediaType\":\"test\",\"digest\":\"sha256:$digest\",\"size\":${#1}}"
  }
  for text in 'the same layer' "the layer of $1"; do
    add_blob "$text"
    layers=$layers${layers:+,}$line
  done
  add_blob "{\"os\":\"linux\",\"architecture\":\"$1\"}"
  add_blob "{\"config\":$line,\"layers\":[$layers]}"
  echo "{\"manifests\":[$line]}" >"$folder/index.json"
  chmod 444 "$folder"/blobs/sha256/*
  tar -cf "$work/$1.tar" -C "$folder" index.json blobs
}
image amd64
image arm64

# Root may write on a read-only file, so it would not find that mistake: the local CI is root.
user=()
if [[ $(id -u) -eq 0 ]]; then
  chmod 755 "$work"
  chown -R 65534:65534 "$registry"
  user=(setpriv --reuid=65534 --regid=65534 --clear-groups)
fi
push() {
  "${user[@]}" env PATH="$work/bin:$PATH" bash "$root/scripts/push-image.sh" localhost:5000/test "$@"
}
expect 0 'for linux/amd64 and linux/arm64' push 0.3.0 "$work/amd64.tar" "$work/arm64.tar"
[[ $(jq -r '[.manifests[].platform | .os + "/" + .architecture] | join(" ")' "$registry/0.3.0") == \
  'linux/amd64 linux/arm64' ]] || {
  echo 'FAILED: the image is not for the two architectures' >&2
  exit 1
}
expect 1 'arm64.tar is not for linux/amd64' push 0.3.1 "$work/arm64.tar" "$work/amd64.tar"
[[ ! -e $registry/0.3.1 ]] || {
  echo 'FAILED: it pushed a wrong image' >&2
  exit 1
}
echo 'ok: push-image.sh'

# --- draft-release.sh -----------------------------------------------------------------------------
# A GitHub in a folder: releases/<id>/{tag,draft,name,prerelease,assets/}. It writes each change in
# `calls`, and `broken` makes it lose the end of the last file.
github=$work/github
mkdir -p "$work/bin" "$github/releases"
export github
cat >"$work/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
id_of() {
  grep -lx "$1" "$github"/releases/*/tag | tail -n 1 | sed -E 's|.*/([0-9]+)/tag|\1|'
}
case "$1 $2" in
  'api --paginate')
    case $3 in
      'repos/owner/name/releases?per_page=100')
        for folder in "$github"/releases/*/; do
          [[ -d $folder ]] || continue
          jq -n --argjson id "$(basename "$folder")" --arg tag "$(<"$folder/tag")" \
            --argjson draft "$(<"$folder/draft")" '[{id: $id, tag_name: $tag, draft: $draft}]'
        done ;;
      repos/owner/name/releases/*/assets*)
        id=${3#repos/owner/name/releases/}
        for file in "$github/releases/${id%%/*}"/assets/*; do
          sum=$(sha256sum <"$file")
          jq -n --arg name "$(basename "$file")" --argjson size "$(wc -c <"$file")" \
            --arg digest "sha256:${sum%% *}" '[{name: $name, size: $size, digest: $digest, state: "uploaded"}]'
        done ;;
      *) exit 9 ;;
    esac ;;
  'api --method')
    id=${4##*/}
    echo "$3 $id" >>"$github/calls"
    case $3 in
      DELETE) rm -r "$github/releases/$id" ;;
      PATCH)
        [[ $5 == --raw-field && $6 == name=* && $7 == --field && $8 == draft=true ]] || exit 9
        echo "${6#name=}" >"$github/releases/$id/name" ;;
      *) exit 9 ;;
    esac ;;
  'release create')
    tag=$3
    shift 3
    id=$(($(cat "$github/last" 2>/dev/null || echo 100) + 1))
    echo "$id" >"$github/last"
    folder=$github/releases/$id
    mkdir -p "$folder/assets"
    echo "$tag" >"$folder/tag"
    echo false | tee "$folder/draft" >"$folder/prerelease"
    while [[ $# -gt 0 ]]; do
      case $1 in
        --draft) echo true >"$folder/draft" ;;
        --prerelease) echo true >"$folder/prerelease" ;;
        --verify-tag) echo verified >"$folder/verified" ;;
        --title) echo "$2" >"$folder/name" && shift ;;
        --notes-file) cp "$2" "$folder/notes" && shift ;;
        *) exit 9 ;;
      esac
      shift
    done
    echo "create $id" >>"$github/calls" ;;
  'release upload')
    folder=$github/releases/$(id_of "$3")
    shift 3
    cp "$@" "$folder/assets/"
    [[ ! -e $github/broken ]] || echo cut >"$folder/assets/$(basename "$1")" ;;
  *) exit 9 ;;
esac
GH
chmod +x "$work/bin/gh"
export PATH=$work/bin:$PATH GITHUB_REPOSITORY=owner/name
draft() {
  bash "$root/scripts/draft-release.sh" "$@"
}
# has <release> <file> <text>
has() {
  [[ $(<"$github/releases/$1/$2") == "$3" ]] || {
    echo "FAILED: the $2 of the release $1 is '$(<"$github/releases/$1/$2")', not '$3'" >&2
    exit 1
  }
}
# release_there <id> <tag> <draft>
release_there() {
  mkdir -p "$github/releases/$1/assets"
  echo "$2" >"$github/releases/$1/tag"
  echo "$3" >"$github/releases/$1/draft"
  echo old >"$github/releases/$1/assets/old"
}
echo 'the notes' >notes

release_there 1 v0.2.0 false
expect 0 'is not published' draft check v0.3.0
expect 0 'has its 18 files' draft create v0.3.0 good notes
has 101 name 'GridFlow 0.3.0'
has 101 draft true
has 101 prerelease false
has 101 notes 'the notes'
has 101 verified verified
diff -r good "$github/releases/101/assets"

# Again: the drafts of before go away, also when there are two, and nothing of them stays.
release_there 2 v0.3.0 true
expect 0 'has its 18 files' draft create v0.3.0 good notes
[[ -d $github/releases/1 && ! -e $github/releases/101 && ! -e $github/releases/2 ]] || {
  echo 'FAILED: there is a draft of another run' >&2
  exit 1
}
diff -r good "$github/releases/102/assets"

touch "$github/broken"
expect 1 'does not have the right files' draft create v0.3.0 good notes
has 103 name 'GridFlow 0.3.0 (incomplete: do not publish)'
rm "$github/broken"

expect 0 'has its 18 files' draft create v0.3.0-rc.1 good notes
has 104 prerelease true

# Published, with a draft beside it: nothing is touched.
echo false >"$github/releases/103/draft"
release_there 3 v0.3.0 true
: >"$github/calls"
expect 1 'already published' draft check v0.3.0
expect 1 'already published' draft create v0.3.0 good notes
[[ ! -s $github/calls && -d $github/releases/3 ]] || {
  echo 'FAILED: it changed a published version' >&2
  exit 1
}
expect 2 usage draft create 'v0.3.0 --draft=false' good notes
echo 'ok: draft-release.sh'

# --- published-key.sh -----------------------------------------------------------------------------
repo=$work/keys
git init --quiet --initial-branch=main "$repo"
cd "$repo"
git config user.name test
git config user.email test@localhost
mkdir packaging
cp "$root/packaging/published-key.sh" packaging/
# version <version> [<second line of the key>]
version() {
  rm -f packaging/update-key.pub
  [[ $# -eq 1 ]] || printf 'untrusted comment: test\n%s\n' "$2" >packaging/update-key.pub
  git add .
  git commit --quiet --allow-empty -m "$1"
  git tag "v$1"
}
version 0.2.0
version 0.9.0 RWQold
version 0.10.0 RWQnew
version 0.11.0-rc.1 RWQtry
version 0.12.0 RWQdraft
version 0.13.0 broken
rm -rf "$github/releases"
mkdir "$github/releases"
# key_is <key>
key_is() {
  [[ $(sed -n 2p key.pub) == "$1" ]] || {
    echo "FAILED: the published key is '$(<key.pub)', not '$1'" >&2
    exit 1
  }
}
published() {
  bash packaging/published-key.sh key.pub
}
release_there 1 v0.12.0 true
release_there 2 v0.11.0-rc.1 false
expect 0 'no version is published' published
key_is ''
release_there 3 v0.2.0 false
expect 0 'v0.2.0 has no packaging/update-key.pub' published
key_is ''
release_there 4 v0.10.0 false
release_there 5 v0.9.0 false
expect 0 'the key of v0.10.0' published
key_is RWQnew

# What cannot be read is not the same as nothing: no file, and sign-feeds.sh stops without it.
no_key() {
  [[ ! -e key.pub ]] || {
    echo 'FAILED: it leaves a key that it could not read' >&2
    exit 1
  }
}
release_there 6 v0.13.0 false
expect 1 'is not an Ed25519 key' published
no_key
release_there 7 v0.14.0 false
expect 1 'the tag v0.14.0 cannot be read' published
no_key
expect 1 'the releases cannot be read' env GITHUB_REPOSITORY=owner/other bash packaging/published-key.sh key.pub
no_key
echo 'ok: published-key.sh'
