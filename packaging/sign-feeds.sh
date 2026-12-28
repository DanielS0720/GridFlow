#!/usr/bin/env bash
# Signs the lists of updates of a folder, `releases.<channel>.json`, and checks each signature with
# the public keys that the apps trust. Usage:
#
#   sign-feeds.sh <folder> <public key> <published key> [<notes file>]
#
# <public key> is the one inside the apps of this version. <published key> is the one that the installed
# apps trust, as published-key.sh writes it: an empty file if there are none. They only differ in the
# version that changes the key, and there the signature may be of either:
#
#   - of the old key, when it was stolen: the installed apps accept this version, and then only the new
#     key. The next version has the new key as its published one, so there the old one is refused.
#   - of the new key, when the old one is lost: no installed app accepts it.
#
# Then it says so at the end of <notes file>, for the owner to read in the draft.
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

if [[ $# -lt 3 || $# -gt 4 || ! -d $1 || -z $2 || -z $3 || ($# -eq 4 && ! -f $4) ]]; then
  echo "usage: $0 <folder> <public key> <published key> [<notes file>]" >&2
  exit 2
fi
fail() {
  echo "FAILED: $1; see docs/RELEASING.md" >&2
  exit 1
}
[[ -n $secret && -n $password ]] || fail 'MINISIGN_SECRET_KEY or MINISIGN_PASSWORD is empty'
[[ -f $2 ]] || fail "there is no public key $2"
[[ -f $3 ]] || fail "nobody knows which key the installed apps trust: there is no $3"
folder=$(cd "$1" && pwd)
public=$(realpath "$2")
published=$(realpath "$3")
notes=
[[ $# -eq 3 ]] || notes=$(realpath "$4")
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/packaging-tools.sh
source scripts/packaging-tools.sh

# The app only takes Ed25519 keys and signatures (spec section 18, item 62): `Ed` and `ED` in base64.
# key_of <file>: without the line end of Windows.
key_of() {
  sed -n '2s/\r$//;2p' "$1"
}
key_line=$(key_of "$public")
[[ $key_line == RW[QRST]* ]] || fail "$public is not an Ed25519 key"
old_line=
if [[ -s $published ]]; then
  old_line=$(key_of "$published")
  [[ $old_line == RW[QRST]* ]] || fail "$published is not an Ed25519 key"
fi
changes=false
[[ -z $old_line || $old_line == "$key_line" ]] || changes=true
feeds=()
for feed in "$folder"/releases.*.json; do
  [[ ! -f $feed ]] || feeds+=("$feed")
done
[[ ${#feeds[@]} -gt 0 ]] || fail "$folder has no list of updates"
minisign -v

by=
for feed in "${feeds[@]}"; do
  rm -f "$feed.minisig"
  printf '%s\n' "$password" |
    minisign -S -s <(printf '%s\n' "${secret//$'\r'/}") -m "$feed" >/dev/null ||
    fail 'minisign did not sign: the password may not be the one of the secret key'
  signature=$(sed -n 2p "$feed.minisig") || fail 'the secret key did not make a .minisig: it is not Ed25519'
  [[ $signature == RU[QRST]* ]] || fail "the signature of ${feed##*/} is not a prehashed Ed25519 one"
  if minisign -V -q -p "$public" -m "$feed"; then
    by=$2
  elif [[ $changes == true ]] && minisign -V -q -p "$published" -m "$feed"; then
    by='the published key'
  else
    rm "$feed.minisig"
    fail "the secret key is not the pair of $2$([[ $changes == false ]] || echo ', nor of the published key')"
  fi
  echo "ok: ${feed##*/} is signed, and $by accepts it"
done

[[ $changes == true ]] || exit 0
if [[ $by == "$2" ]]; then
  text='The update key changes in this version, and it is signed with the NEW key: no installed app accepts it, and everybody has to install it by hand. This is right only if the old key is lost. If you still have the old one, do not publish this.'
else
  text='The update key changes in this version, and it is signed with the OLD key: the installed apps accept it, and from it on only the new key. Before the next version, put the new key in the secrets of GitHub. Who skips this version has to install a later one by hand.'
fi
echo "::warning::$text"
[[ -z $notes ]] || printf '\n> **For the owner, delete this before publishing.** %s\n' "$text" >>"$notes"
