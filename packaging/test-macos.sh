#!/usr/bin/env bash
# Installs GridFlow from its disk image and runs it, in the real folders of the user. Only for a
# throwaway machine of GitHub Actions: it refuses to run anywhere else, and wherever GridFlow
# already has files. Usage: test-macos.sh <arm64|x64> <version> <image>
set -euo pipefail

app=/Applications/GridFlow.app
books="$HOME/Library/Application Support/GridFlow"
updates=$HOME/Library/Caches/velopack/GridFlowApp

# --- the refusals: nothing may be written or started above the end of this section ----------------
if [[ $# -ne 3 || ($1 != arm64 && $1 != x64) || -z $2 || ! -f $3 ]]; then
  echo "usage: $0 <arm64|x64> <version> <image>" >&2
  exit 2
fi
if [[ -z ${CI:-} || ${GITHUB_ACTIONS:-} != true || $(uname -s) != Darwin ]]; then
  echo 'refused: this test installs GridFlow, so it only runs on a Mac of GitHub Actions' >&2
  exit 2
fi
for path in "$app" "$HOME/Applications/GridFlow.app" "$books" "$updates"; do
  if [[ -e $path || -L $path ]]; then
    echo "refused: $path belongs to a GridFlow that is in use" >&2
    exit 2
  fi
done
# --------------------------------------------------------------------------------------------------

arch=$1
version=$2
image=$3
case $arch in
  arm64) machine=arm64 ;;
  x64) machine=x86_64 ;;
esac
program=$app/Contents/MacOS/gridflow
work=$(mktemp -d)
mounted=
started=

fail() {
  echo "FAILED: $1" >&2
  exit 1
}

# The app that this test started, and the one that it starts itself when there is no OpenGL.
app_processes() {
  echo "$started"
  pgrep -P "$started" || true
}

running() {
  [[ -n $(jobs -pr) ]]
}

finish() {
  local status=$? process report
  set +e
  if [[ $status -ne 0 && -n $started ]]; then
    echo '--- the log of the app:'
    cat "$books/gridflow.log"
    echo '--- what it wrote to the terminal:'
    cat "$work/output"
    echo '--- the last answer about its window:'
    cat "$work/window"
    if ! running; then
      # macOS writes the report of a crash some seconds after it.
      for _ in 1 2 3 4 5 6 7 8 9 10; do
        ls "$HOME"/Library/Logs/DiagnosticReports/gridflow*.ips >/dev/null 2>&1 && break
        sleep 2
      done
      for report in "$HOME"/Library/Logs/DiagnosticReports/gridflow*.ips; do
        [[ -f $report ]] && echo "--- $report" && head -c 40000 "$report"
      done
    fi
  fi
  if [[ -n $started ]] && running; then
    for process in $(app_processes); do kill -9 "$process"; done
  fi
  [[ -z $mounted ]] || hdiutil detach -quiet -force "$mounted"
  rm -rf "$work"
  exit "$status"
}
trap finish EXIT

# wait_until <what is wrong if it never happens> <command>
wait_until() {
  local message=$1 end=$((SECONDS + 60))
  shift
  until "$@"; do
    [[ $SECONDS -lt $end ]] || fail "after 60 s, $message"
    sleep 0.2
  done
}

# Sets `owner` to the process that shows the window.
has_window() {
  local process status
  running || fail 'the app ended before its window was there'
  for process in $(app_processes); do
    status=0
    "$work/window-of" "$process" >"$work/window" 2>&1 || status=$?
    [[ $status -le 1 ]] || fail "the windows cannot be listed: $(<"$work/window")"
    if [[ $status -eq 0 ]]; then
      owner=$process
      return
    fi
  done
  return 1
}

ended() {
  ! running
}

# --- the installation, as a person does it --------------------------------------------------------
[[ $(uname -m) == "$machine" ]] || fail "this Mac is $(uname -m): it cannot test $arch"
mounted=$work/image
mkdir "$mounted"
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mounted" "$image"
[[ $(readlink "$mounted/Applications") == /Applications ]] || fail 'the image has no link to Applications'
ditto "$mounted/GridFlow.app" "$app"
hdiutil detach -quiet -force "$mounted"
mounted=

codesign --verify --deep --strict --verbose=2 "$app"
signature=$(codesign --display --verbose=2 "$app" 2>&1)
for line in Identifier=io.github.daniels0720.gridflow Signature=adhoc; do
  [[ $signature == *"$line"* ]] || fail "the signature does not say $line: $signature"
done
[[ $signature == *'(adhoc,runtime)'* ]] || fail "the hardened runtime is off: $signature"
for signed in "$program" "$app/Contents/MacOS/UpdateMac"; do
  entitlements=$(codesign --display --entitlements - --xml "$signed" 2>/dev/null)
  [[ $entitlements != *com.apple.* ]] || fail "$signed has entitlements: $entitlements"
done
[[ $(lipo -archs "$program") == "$machine" ]] || fail "the program is for $(lipo -archs "$program")"
# This Mac is newer than the oldest one that GridFlow supports, and it has Homebrew, so a program that
# needs either would still start here. 11.0 is MACOSX_DEPLOYMENT_TARGET in build-macos.sh.
oldest=$(vtool -show-build "$program" | awk '$1 == "minos" { print $2 }')
[[ $oldest == 11.0 ]] || fail "the program needs macOS '$oldest', not 11.0"
libraries=$(otool -L "$program" | awk 'NR > 1 { print $1 }')
[[ -n $libraries ]] || fail 'otool lists no libraries'
while IFS= read -r library; do
  case $library in
    /usr/lib/* | /System/Library/*) ;;
    *) fail "the program needs $library, which a new Mac does not have" ;;
  esac
done <<<"$libraries"
echo "ok: installed in $app, complete, for $machine and macOS $oldest or later"

# What `installed` (crates/desktop/src/update/mod.rs) and Velopack look for.
updater=$app/Contents/MacOS/UpdateMac
[[ -x $updater && $(lipo -archs "$updater") == *"$machine"* ]] || fail 'the updater is not there'
manifest=$(<"$app/Contents/MacOS/sq.version")
for text in '<id>GridFlowApp</id>' "<channel>osx-$arch</channel>" "<version>$version</version>"; do
  [[ $manifest == *"$text"* ]] || fail "the manifest does not have $text"
done
[[ $(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist") == "${version%%[-+]*}" ]] ||
  fail 'macOS would show another version'
grep -q 'Slint Royalty-free' "$app/Contents/Resources/THIRD_PARTY_NOTICES.html" ||
  fail 'the notices are not complete'
echo 'ok: it has the updater, its manifest and the third-party notices'

# --- the self-check -------------------------------------------------------------------------------
unset GRIDFLOW_DATA_DIR
"$program" --self-check "$work/report.json" || fail "the self-check: $(cat "$work/report.json")"
report=$(<"$work/report.json")
[[ $report == "{\"version\":\"$version\",\"schema_version\":"[1-9]*",\"ok\":true}" ]] ||
  fail "the self-check says $report"
[[ ! -e $books ]] || fail 'the self-check touched the folder of the books'
echo "ok: self-check $report"

# --- a real start, in the real folders ------------------------------------------------------------
helpers=$(cd "$(dirname "${BASH_SOURCE[0]}")/macos" && pwd)
swiftc -o "$work/window-of" "$helpers/window.swift" || fail 'window.swift does not compile'
swiftc -o "$work/quit" "$helpers/quit.swift" || fail 'quit.swift does not compile'
mkdir -p "$books"
printf '{"mode":{"type":"local","database":"%s"}}\n' "$books/gridflow.db" >"$books/prefs.json"
: >"$work/window"
"$program" >"$work/output" 2>&1 &
started=$!
owner=
wait_until 'the window is not there' has_window
wait_until 'there is no database' test -s "$books/gridflow.db"
# `install_kind` only makes this folder for a copy that Velopack packed and this user can replace.
wait_until 'the app does not see that it can update itself' test -d "$updates/packages"
# What Cmd+Q, Quit in the Dock and the end of the session do. The click on the red button is not
# covered here: it needs the permission of Accessibility.
"$work/quit" "$owner" || fail 'the app cannot be asked to quit'
wait_until 'the app does not close' ended
code=0
wait "$started" || code=$?
[[ $code -eq 0 ]] || fail "the app ended with $code"
# macOS ends a program that says nothing about it at once: the last line, and a database without its
# `-wal` file, tell that the app stopped its server and closed the books first.
[[ $(tail -n 1 "$books/gridflow.log") == *'GridFlow closed'* ]] || fail 'the app did not end in order'
[[ ! -e $books/gridflow.db-wal ]] || fail 'the database was not closed'

[[ $(head -c 15 "$books/gridflow.db") == 'SQLite format 3' ]] || fail 'the database is not one'
echo '--- the log:'
cat "$books/gridflow.log"
for private in "$USER" "$HOME" "$(hostname -s)"; do
  if grep -qiF -- "$private" "$books/gridflow.log"; then fail "the log has '$private'"; fi
done
echo 'ok: it opens and closes, and its log has nothing of the user'
echo 'macos package test passed'
