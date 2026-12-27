#!/usr/bin/env bash
# Tests sign-feeds.sh with keys that it makes and throws away. Only on Linux.
# Usage: test-sign-feeds.sh [<list> <folder>]
#
# With <list>, a list of updates that `vpk` made, it leaves in <folder> what the tests of the app
# (crates/desktop/tests/fixtures/signed-feed) read: the list, its signature and the public key.
set -euo pipefail

list=${1:-}
folder=${2:-}
[[ -z $list ]] || list=$(realpath "$list")
[[ -z $folder ]] || folder=$(realpath "$folder")
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/packaging-tools.sh
source scripts/packaging-tools.sh

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() {
  echo "FAILED: $1" >&2
  exit 1
}

# Pairs of keys, each with its password.
for name in good other; do
  printf '%s\n%s\n' "$name password" "$name password" |
    minisign -G -E -p "$work/$name.pub" -s "$work/$name.key" >/dev/null
done

# sign <key> <password> <public key>
sign() {
  rm -rf "$work/feeds"
  mkdir "$work/feeds"
  echo '{"Assets":[]}' >"$work/feeds/releases.win-x64.json"
  if [[ -n $list ]]; then
    cp "$list" "$work/feeds/releases.linux-x64.json"
  else
    echo '{"Assets":[]}' >"$work/feeds/releases.linux-x64.json"
  fi
  MINISIGN_SECRET_KEY=$1 MINISIGN_PASSWORD=$2 \
    bash packaging/sign-feeds.sh "$work/feeds" "$3" >"$work/output" 2>&1
}
refused() {
  if sign "$1" "$2" "$3"; then fail "it accepts $4"; fi
  grep -qF "$5" "$work/output" || {
    cat "$work/output" >&2
    fail "it does not say why it refuses $4"
  }
}

good=$(<"$work/good.key")
refused '' 'good password' "$work/good.pub" 'no secret key' 'is empty'
refused "$good" '' "$work/good.pub" 'no password' 'is empty'
refused "$good" 'other password' "$work/good.pub" 'a wrong password' 'did not sign'
refused "$good" 'good password' "$work/other.pub" 'keys that are not a pair' 'is not the pair'
refused "$good" 'good password' "$work/none.pub" 'no public key' 'there is no public key'
# As the owner may paste it in GitHub, with the line ends of Windows.
sign "${good//$'\n'/$'\r\n'}" 'good password' "$work/good.pub" || {
  cat "$work/output" >&2
  fail 'it does not sign'
}
secret=$(sed -n 2p "$work/good.key")
if grep -rqF -e "$secret" -e 'good password' "$work/output" "$work/feeds"; then
  fail 'the secret key or the password is in what it writes'
fi
for feed in win-x64 linux-x64; do
  minisign -V -q -p "$work/good.pub" -m "$work/feeds/releases.$feed.json" || fail "$feed is not signed"
done
echo changed >>"$work/feeds/releases.win-x64.json"
if minisign -V -q -p "$work/good.pub" -m "$work/feeds/releases.win-x64.json" 2>/dev/null; then
  fail 'a list that changed is still valid'
fi
if [[ -n $folder ]]; then
  cp "$work/feeds"/releases.linux-x64.json* "$folder/"
  cp "$work/good.pub" "$folder/update-key.pub"
fi
echo 'ok: sign-feeds.sh'
