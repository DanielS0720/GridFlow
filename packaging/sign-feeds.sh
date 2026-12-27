#!/usr/bin/env bash
# Signs the lists of updates of a folder, `releases.<channel>.json`, and checks each signature with
# the public key that the app trusts. Usage: sign-feeds.sh <folder> <public key file>
#
# MINISIGN_SECRET_KEY is the text of the secret key file (`minisign -G -E`) and MINISIGN_PASSWORD its
# password. They only go to `minisign`, through pipes: never to a file, an argument or the log.
#
# Only on Linux, as a release is put together there.
set -euo pipefail

secret=${MINISIGN_SECRET_KEY:-}
password=${MINISIGN_PASSWORD:-}
# So that no program that starts from here inherits them.
unset MINISIGN_SECRET_KEY MINISIGN_PASSWORD

if [[ $# -ne 2 || ! -d $1 || -z $2 ]]; then
  echo "usage: $0 <folder> <public key file>" >&2
  exit 2
fi
fail() {
  echo "FAILED: $1; see docs/RELEASING.md" >&2
  exit 1
}
[[ -n $secret && -n $password ]] || fail 'MINISIGN_SECRET_KEY or MINISIGN_PASSWORD is empty'
[[ -f $2 ]] || fail "there is no public key $2"
folder=$(cd "$1" && pwd)
public=$(realpath "$2")
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/packaging-tools.sh
source scripts/packaging-tools.sh

# The app only takes Ed25519 keys and signatures (spec section 18, item 62): `Ed` and `ED` in base64.
key_line=$(sed -n 2p "$public")
[[ $key_line == RW[QRST]* ]] || fail "$public is not an Ed25519 key"
feeds=()
for feed in "$folder"/releases.*.json; do
  [[ ! -f $feed ]] || feeds+=("$feed")
done
[[ ${#feeds[@]} -gt 0 ]] || fail "$folder has no list of updates"
minisign -v

for feed in "${feeds[@]}"; do
  rm -f "$feed.minisig"
  printf '%s\n' "$password" |
    minisign -S -s <(printf '%s\n' "${secret//$'\r'/}") -m "$feed" >/dev/null ||
    fail 'minisign did not sign: the password may not be the one of the secret key'
  signature=$(sed -n 2p "$feed.minisig") || fail 'the secret key did not make a .minisig: it is not Ed25519'
  [[ $signature == RU[QRST]* ]] || fail "the signature of ${feed##*/} is not a prehashed Ed25519 one"
  minisign -V -q -p "$public" -m "$feed" || fail "the secret key is not the pair of $2"
  echo "ok: ${feed##*/} is signed, and $2 accepts it"
done
