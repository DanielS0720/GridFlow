#!/usr/bin/env bash
# Joins the images of the server, one for each architecture, and pushes them to a registry under one
# tag. Nothing is pushed under another name, and the tag only moves once everything is there.
# Needs skopeo and jq. Usage: push-image.sh <repository> <version> <amd64 archive> <arm64 archive>
#
# The archives are the ones of `docker buildx build --output type=docker,dest=<file>`. The caller signs
# in to the registry first.
set -euo pipefail

if [[ $# -ne 4 || -z $1 || -z $2 || ! -f $3 || ! -f $4 ]]; then
  echo "usage: $0 <repository> <version> <amd64 archive> <arm64 archive>" >&2
  exit 2
fi
repository=$1
version=$2
fail() {
  echo "FAILED: $1" >&2
  exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
layout=$work/joined
mkdir -p "$layout/blobs/sha256"

# add <architecture> <archive>: adds its files to the joined image, and its line to `manifests`.
manifests=()
add() {
  local part=$work/$1 descriptor digest config
  mkdir "$part"
  tar -xf "$2" -C "$part"
  descriptor=$(jq --exit-status --compact-output \
    'select(.manifests | length == 1).manifests[0] | {mediaType, digest, size}' "$part/index.json") ||
    fail "$2 does not have one image"
  digest=$(jq --raw-output '.digest | ltrimstr("sha256:")' <<<"$descriptor")
  config=$(jq --raw-output '.config.digest | ltrimstr("sha256:")' "$part/blobs/sha256/$digest")
  [[ $(jq --raw-output '.os + "/" + .architecture' "$part/blobs/sha256/$config") == "linux/$1" ]] ||
    fail "$2 is not for linux/$1"
  # The images have layers in common, and the files are read-only: only root could write on them again.
  cp --remove-destination "$part"/blobs/sha256/* "$layout/blobs/sha256/"
  manifests+=("$(jq --compact-output --arg architecture "$1" \
    '. + {platform: {architecture: $architecture, os: "linux"}}' <<<"$descriptor")")
}
add amd64 "$3"
add arm64 "$4"

readonly INDEX_TYPE=application/vnd.oci.image.index.v1+json
printf '%s\n' "${manifests[@]}" | jq --slurp --compact-output --arg type "$INDEX_TYPE" \
  '{schemaVersion: 2, mediaType: $type, manifests: .}' >"$work/index"
digest=$(sha256sum <"$work/index")
digest=${digest%% *}
size=$(wc -c <"$work/index")
mv "$work/index" "$layout/blobs/sha256/$digest"
echo '{"imageLayoutVersion":"1.0.0"}' >"$layout/oci-layout"
jq --null-input --arg type "$INDEX_TYPE" --arg digest "sha256:$digest" --argjson size "$size" \
  --arg version "$version" '{schemaVersion: 2, manifests: [{mediaType: $type, digest: $digest,
    size: $size, annotations: {"org.opencontainers.image.ref.name": $version}}]}' \
  >"$layout/index.json"

# The registry of a test, on this computer, has no HTTPS.
tls=true
[[ $repository != localhost:* ]] || tls=false
skopeo copy --all --preserve-digests --retry-times 3 --dest-tls-verify="$tls" \
  "oci:$layout:$version" "docker://$repository:$version"
pushed=$(skopeo inspect --raw --tls-verify="$tls" "docker://$repository:$version" | sha256sum)
[[ ${pushed%% *} == "$digest" ]] || fail "$repository:$version is not the image that was pushed"
echo "ok: $repository:$version is sha256:$digest, for linux/amd64 and linux/arm64"
