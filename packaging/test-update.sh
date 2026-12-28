#!/usr/bin/env bash
# Updates an installed GridFlow from one version to the next, as its users will, with packages, a key,
# a certificate and a server that are only for this test. In three steps, which release.yml runs on
# different machines:
#
#   test-update.sh keys <folder>
#       makes the update key and the certificates, in <folder>/keys
#   test-update.sh build [--debug] <system> <folder> [old] [new]
#       makes the packages of one version or, with neither word, of both, in <folder>/packages. On the
#       computer that the build script of that system needs; Linux, in docker/release-linux.Dockerfile
#   test-update.sh run <system> <folder>
#       installs the old one and updates it
#
# <system> is windows, macos-arm64, macos-x64 or linux. `run` works in the real folders of the user, so
# on Windows and macOS it refuses to run outside GitHub Actions, and wherever GridFlow already has
# files. On Linux it works in a container of its own and is safe on any computer: it only needs Docker,
# and also runs in Git Bash.
#
# What it cannot prove, because of how the two versions are built: `build` uses the scripts of a
# release, but almost without optimisation, or two of them would take an hour. So the updater, the
# packing, the installation and the restart are the ones of a release, and the machine code of the app
# is not: test-windows.ps1, test-macos.sh and test-linux.sh run that one. Both versions have the same
# database, so it proves no migration either. The packages trust a key and a certificate of the test.
#
# It runs with macOS's own bash, 3.2. The scripts in single quotes are for another shell.
# shellcheck disable=SC2016
set -euo pipefail

readonly OLD=0.3.0-test.1
readonly NEW=0.3.0-test.2

usage() {
  sed -n '6,13s/^# \{0,1\}//p' "${BASH_SOURCE[0]}" >&2
  exit 2
}

fail() {
  echo "FAILED: $1" >&2
  exit 1
}

ok() {
  echo "ok at $SECONDS s: $1"
}

# The path as the programs of this system want it.
native() {
  if command -v cygpath >/dev/null; then cygpath -am "$1"; else echo "$1"; fi
}

[[ $# -ge 2 && -n $2 ]] || usage
step=$1
shift
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

# --- keys -----------------------------------------------------------------------------------------
make_keys() {
  mkdir -p "$1/keys"
  cd "$1/keys"
  [[ -z $(ls -A) ]] || fail "$PWD is not empty"
  # The update key: `Ed`, its number and the key, the last 32 bytes of the DER form. minisign-verify
  # reads it like one of `minisign -G -E`.
  openssl genpkey -algorithm ed25519 -out update.key
  openssl rand -out update.id 8
  {
    echo 'untrusted comment: throwaway key of a test build'
    { printf Ed && cat update.id && openssl pkey -in update.key -pubout -outform DER | tail -c 32; } |
      openssl base64 -A
    echo
  } >update-key.pub
  # The secret half, the last 32 bytes too. update-server.py signs with it: not every openssl of the
  # machines that run the update can.
  openssl pkey -in update.key -outform DER | tail -c 32 >update.seed
  rm update.key

  # The root certificate that the packages trust, and the one of the server. The key of the root goes
  # away: nobody can make another one.
  cat >openssl.cnf <<'CNF'
[req]
prompt = no
distinguished_name = name
[name]
CN = GridFlow update test
[root]
basicConstraints = critical,CA:TRUE
keyUsage = critical,keyCertSign
subjectKeyIdentifier = hash
[server]
basicConstraints = critical,CA:FALSE
extendedKeyUsage = serverAuth
subjectAltName = IP:127.0.0.1
CNF
  openssl ecparam -name prime256v1 -genkey -noout -out root.key
  openssl req -x509 -new -key root.key -days 2 -config openssl.cnf -extensions root -out root.crt
  openssl ecparam -name prime256v1 -genkey -noout -out server.key
  openssl req -new -key server.key -config openssl.cnf -out server.csr
  openssl x509 -req -in server.csr -CA root.crt -CAkey root.key -set_serial 2 -days 2 \
    -extfile openssl.cnf -extensions server -out server.crt
  rm root.key server.csr openssl.cnf
}

# --- build ----------------------------------------------------------------------------------------
# In a copy of the code, because the version changes. Both versions use the same copy, so the second
# one only builds again the crates of GridFlow.
build() {
  local version=$1 target=${CARGO_TARGET_DIR:-$root/target} source out=$folder/packages/$1
  mkdir -p "$target"
  target=$(cd "$target" && pwd)
  source=$target/update-test/src
  [[ ! -e $out ]] || fail "$out is already there"
  rm -rf "$source"
  mkdir -p "$source"
  tar -C "$root" --exclude=./target --exclude=./.git --exclude=./.superpowers \
    --exclude=./graphify-out -cf - . | tar -C "$source" -xf -

  # The notices take a minute and a half on a Mac, and those of the first version do for both.
  mv "$source/scripts/notices.sh" "$source/scripts/make-notices.sh"
  cat >"$source/scripts/notices.sh" <<'NOTICES'
made=${BASH_SOURCE[0]%/*}/../../notices.html
[[ -s $made ]] || bash "${BASH_SOURCE[0]%/*}/make-notices.sh" "$made"
cp "$made" "$1"
NOTICES

  # The version of the workspace, and the ones of its crates in Cargo.lock.
  awk -v version="$version" '
    /^\[/ { here = $0 ~ /^\[workspace\.package\]/ }
    here && /^version = / { $0 = "version = \"" version "\"" }
    { print }' "$root/Cargo.toml" >"$source/Cargo.toml"
  awk -v version="$version" '
    ours && /^version = / { $0 = "version = \"" version "\"" }
    { ours = $0 ~ /^name = "gridflow-/; print }' "$root/Cargo.lock" >"$source/Cargo.lock"
  # These versions are only for the test, so their notes are too.
  printf '## Español\n\n- Notas de la versión de prueba %s.\n\n## English\n\n- The notes of the test version %s.\n' \
    "$version" "$version" >"$source/packaging/notes/$version.md"
  # What takes long in a release is the optimisation. Without it, but still a release build: with no
  # debug assertions, its log in a file and, on Windows, without a console. The passwords and the
  # SHA-256 would be too slow.
  cat >>"$source/.cargo/config.toml" <<'TOML'

[profile.release]
opt-level = 0
lto = "off"
codegen-units = 256

[profile.release.package]
argon2 = { opt-level = 3 }
blake2 = { opt-level = 3 }
sha2 = { opt-level = 3 }
TOML

  local GRIDFLOW_UPDATE_KEY_FILE GRIDFLOW_UPDATE_CA_FILE CARGO_TARGET_DIR
  GRIDFLOW_UPDATE_KEY_FILE=$(native "$folder/keys/update-key.pub")
  GRIDFLOW_UPDATE_CA_FILE=$(native "$folder/keys/root.crt")
  CARGO_TARGET_DIR=$(native "$target")
  export GRIDFLOW_UPDATE_KEY_FILE GRIDFLOW_UPDATE_CA_FILE CARGO_TARGET_DIR
  case $system in
    windows) bash "$source/packaging/build-windows.sh" "$version" "$out" ;;
    macos-*) bash "$source/packaging/build-macos.sh" "${system#macos-}" "$version" "$out" ;;
    linux)
      if [[ $debug == true ]]; then
        bash "$source/packaging/build-linux.sh" --debug "$version" "$out"
      else
        bash "$source/packaging/build-linux.sh" "$version" "$out"
      fi
      ;;
  esac
  grep -qF "The notes of the test version $version." "$out"/releases.*.json ||
    fail "the list of updates of $version does not have its notes"
  ok "built $version, and its list has the notes"
}

# --- what `run` needs from each system ------------------------------------------------------------
# here <script> [arguments]: runs it as the user of the app, where the app is.
here() {
  if [[ $system == linux ]]; then
    docker exec --interactive --user maria --workdir /home/maria/test --env HOME=/home/maria "$box" \
      bash -euo pipefail -c "$1" bash "${@:2}"
  else
    (cd "$work" && bash -euo pipefail -c "$1" bash "${@:2}")
  fi
}

# wait_until <what is wrong if it never happens> <command>, for `limit` seconds or 60.
wait_until() {
  local message=$1 seconds=${limit:-60}
  local end=$((SECONDS + seconds))
  shift
  until "$@"; do
    [[ $SECONDS -lt $end ]] || fail "after $seconds s, $message"
    sleep 0.2
  done
}

powershell() {
  MSYS2_ARG_CONV_EXCL='*' powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \
    "\$ErrorActionPreference = 'Stop'; $1" | tr -d '\r'
}

# linux_programs <end of its path>: by the file that runs, in the mounted AppImage. The arguments only
# name the AppImage, and so do the ones of the process that mounts it.
linux_programs() {
  here 'for process in /proc/[0-9]*; do
      if [[ $(readlink "$process/exe" || true) == *"$1" ]]; then echo "${process#/proc/}"; fi
    done' "$1"
}

# The numbers of the processes of the app, one in each line. It fails if it cannot know them.
processes() {
  case $system in
    windows)
      powershell "@(Get-Process | Where-Object ProcessName -eq 'gridflow' |
        Where-Object Path -eq '$(cygpath -w "$program")').Id"
      ;;
    # 1 is none, and more than 1 is an error.
    macos-*) pgrep -f "^$program" || [[ $? -eq 1 ]] ;;
    linux) linux_programs /usr/bin/gridflow ;;
  esac
}

no_app_is_running() {
  local found
  found=$(processes) || fail 'the processes of the app cannot be listed'
  [[ -z $found ]]
}

# The updater can be too quick to be seen among the processes, so what tells that it ran is its own
# log, where each line starts with `[update:<number of the process>]`. These are the numbers, one for
# each start. The folder of the log may not be there yet.
updater_starts() {
  here 'if [[ -e $1 ]]; then
      sed -n "s/^\[update:\([0-9]*\)\].*Starting Velopack Updater.*/\1/p" "$1"
    fi' "$updater_log"
}

# updater_ended <number of its process>
updater_ended() {
  local found
  case $system in
    # Windows soon gives the number to another program.
    windows) found=$(powershell "@(Get-Process | Where-Object Id -eq $1 | Where-Object ProcessName -eq 'Update').Id") ;;
    macos-*) found=$(ps -p "$1" -o pid= || [[ $? -eq 1 ]]) ;;
    linux) found=$(here 'if [[ -e /proc/$1 ]]; then echo "$1"; fi' "$1") ;;
  esac || fail 'the process of the updater cannot be looked for'
  [[ -z $found ]]
}

# close_window <number of the process>: as its user does; on macOS it checks the window and asks the app
# to quit, as the Dock does. On Linux, <display> instead.
close_window() {
  case $system in
    windows)
      [[ $(powershell "\$app = Get-Process -Id $1; if (\$app.MainWindowTitle -eq 'GridFlow') { \$app.CloseMainWindow() }") == True ]]
      ;;
    macos-*)
      # A click on the button needs the permission of Accessibility, and the runners do not always give
      # it. Neither of these two programs does.
      local status=0
      "$work/window-of" "$1" >"$work/window" 2>&1 || status=$?
      [[ $status -le 1 ]] || fail "the windows cannot be listed: $(<"$work/window")"
      [[ $status -eq 0 ]] || return 1
      cat "$work/window"
      "$work/quit" "$1" || fail 'the app cannot be asked to quit'
      ;;
    linux)
      docker exec "$box" python3 /window.py "$1" look >/dev/null 2>&1 &&
        docker exec "$box" python3 /window.py "$1" close
      ;;
  esac
}

install_old() {
  local packages=$folder/packages/$OLD mounted
  case $system in
    windows)
      MSYS2_ARG_CONV_EXCL='*' msiexec.exe /i "$(cygpath -w "$packages/GridFlow-$OLD-win-x64.msi")" /qn \
        /norestart /l\*v "$(cygpath -w "$work/install.log")" || {
        iconv -f UTF-16LE -t UTF-8 "$work/install.log" | tail -n 60
        fail 'msiexec did not install it'
      }
      ;;
    macos-*)
      mounted=$work/image
      mkdir "$mounted"
      hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mounted" \
        "$packages/GridFlow-$OLD-$system.dmg"
      ditto "$mounted/GridFlow.app" "$installed"
      hdiutil detach -quiet -force "$mounted"
      ;;
    linux)
      docker cp "$(native "$(echo "$packages/GridFlow-$OLD"*.AppImage)")" "$box:/GridFlow.AppImage"
      docker exec "$box" install -D -o maria -g maria -m 755 /GridFlow.AppImage "$installed"
      docker exec "$box" chown maria: "${installed%/*}"
      ;;
  esac
}

# --- run ------------------------------------------------------------------------------------------
# check <state of the server> [<data folder>]: `--self-check --update`. Sets `code` and `report`.
check() {
  answer_as "$1"
  code=0
  # Not a pipe: the new version, which starts by itself, would keep it open.
  here 'rm -f report.json
    [[ -z $2 ]] || export GRIDFLOW_DATA_DIR=$2
    "$1" --self-check report.json --update >>output 2>&1 </dev/null' "$program" "${2:-}" || code=$?
  report=$(here 'cat report.json') || fail "there is no report (exit code $code)"
}

# field <name>: of the last report. Empty for `null`.
field() {
  [[ $report =~ \"$1\":(null|\"([^\"]*)\") ]] || fail "the report has no $1: $report"
  echo "${BASH_REMATCH[2]:-}"
}

# expect_report <version> <business> <the version that it is updating to> <part of the error>
expect_report() {
  local wanted=0
  [[ -z $4 ]] || wanted=1
  [[ $code -eq $wanted && $(field version) == "$1" && $(field business) == "$2" &&
    $(field updating_to) == "$3" && $(field error) == *"$4"* && ($4 != '' || -z $(field error)) ]] ||
    fail "exit code $code, and the report says $report"
}

answer_as() {
  if [[ $system == linux ]]; then
    docker exec "$box" bash -c 'echo "$1" >/server/state && : >/server/requests' bash "$1"
  else
    echo "$1" >"$work/server/state"
    : >"$work/server/requests"
  fi
}

requests() {
  if [[ $system == linux ]]; then docker exec "$box" cat /server/requests; else cat "$work/server/requests"; fi
}

# The SHA-256 of each file of the installed program.
fingerprint() {
  here 'sum=sha256sum
    command -v sha256sum >/dev/null || sum="shasum -a 256"
    find "$@" -type f -exec $sum {} + | sort' "${program_files[@]}"
}

# has_opened <version> <folder of the log> <what it wrote to the terminal>: whether a window of that
# version opened books that have a business. A new or another database would have none. A debug build
# has no log file and writes to the terminal, with colours.
has_opened() {
  here '{ cat "$2/gridflow.log" "$3" 2>/dev/null || true; } | sed "s/$(printf "\033")\[[0-9;]*m//g" |
    grep -F "the server answers app=\"$1\" has_business=true" >/dev/null' "$1" "$2" "$3"
}

# closed_in_order <folder of the log> <what it wrote to the terminal>: whether the last window that
# opened those books said that it ended, and left the database without its `-wal` file.
closed_in_order() {
  here '[[ -z $(find "$1" -name "*-wal") ]] &&
    { cat "$1/gridflow.log" "$2" 2>/dev/null || true; } |
      grep -E "the server answers|GridFlow closed" | tail -n 1 | grep -F "GridFlow closed" >/dev/null' "$1" "$2"
}

refused() {
  local state=$1 error=$2 asked
  check "$state"
  expect_report "$OLD" "$business" '' "$error"
  asked=$(requests)
  if [[ $state == feed ]]; then
    [[ $asked != *.nupkg* ]] || fail 'it asked for the package of a list that it refused'
  else
    [[ $asked == *.nupkg* ]] || fail 'it never asked for the package'
  fi
  no_app_is_running || fail 'the app started'
  [[ $(fingerprint) == "$before" ]] || fail 'the installed program changed'
  left=$(here 'find "$1" -name "*.partial" -o -name "*$2*"' "$updates" "$NEW") ||
    fail 'the folder of the packages cannot be read'
  [[ -z $left ]] || fail "it left $left"
  # The books too: the first version opens them.
  check old
  expect_report "$OLD" "$business" '' ''
  # After those seconds an updater would be in the log.
  asked=$(updater_starts)
  [[ $asked == "$earlier_starts" ]] || fail 'the updater started'
  ok "refused, and nothing was applied or left behind: $state"
}

show_what_happened() {
  echo '--- the last report:'
  echo "${report:-}"
  echo '--- what was asked to the server:'
  requests
  echo '--- the server itself:'
  if [[ $system == linux ]]; then docker exec "$box" cat /server/output; else cat "$work/server.output"; fi
  echo '--- the updater:'
  here 'tail -n 80 "$1"' "$updater_log"
  echo '--- the app:'
  here 'cat output other.output; tail -n 40 "$1/gridflow.log" other/gridflow.log' "$books"
  echo '--- the last answer about a window:'
  cat "$work/window"
  if [[ $system == macos-* ]]; then show_app_management; fi
}

# Whether macOS had anything to say about a program that changes an app (Privacy & Security, App
# Management). The machines of GitHub may allow more than a Mac at home. It only reads. The counts tell
# whether there was anything to search in: without them an empty answer would mean nothing.
show_app_management() {
  local settings='/Library/Application Support/com.apple.TCC/TCC.db' log=$work/privacy.log
  echo '--- App Management, in the settings of this Mac:'
  sudo sqlite3 -readonly "$settings" \
    "select service, client, auth_value from access where service like '%AppBundles%'" 2>&1 || true
  echo "all the permissions there: $(sudo sqlite3 -readonly "$settings" 'select count(*) from access' 2>&1)"
  echo '--- and in its log:'
  # Most of what it writes about permissions has the levels info and debug, which are not shown
  # without asking. The second half is the kernel, when it stops a program.
  log show --last 5m --info --debug --style compact --predicate \
    'subsystem == "com.apple.TCC" OR (process == "kernel" AND eventMessage CONTAINS "System Policy")' \
    >"$log" 2>&1 || echo 'the log cannot be read'
  LC_ALL=C grep -aE 'AppBundles|System Policy.*(UpdateMac|gridflow)' "$log" | tail -n 20 | LC_ALL=C cut -c 1-400 || true
  echo "lines about permissions: $(LC_ALL=C grep -ac . "$log" || true). The permissions that they name:"
  LC_ALL=C grep -aoE 'kTCCService[A-Za-z]+' "$log" | sort | uniq -c || true
}

clean_up() {
  local status=$? process
  trap - EXIT
  # Also when nobody reads what it writes any more.
  trap '' INT TERM PIPE
  set +e
  if [[ $status -ne 0 ]]; then show_what_happened 2>&1; fi
  if [[ $system == linux ]]; then
    # Only the container of this run: Docker writes its id in the file.
    [[ ! -s $work/box.cid ]] || docker rm --force --volumes "$(<"$work/box.cid")" >/dev/null
  else
    for process in $(processes); do
      if [[ $system == windows ]]; then powershell "Stop-Process -Force -Id $process"; else kill -9 "$process"; fi
    done
    [[ -z $server ]] || kill "$server"
  fi
  rm -rf "$work"
  exit "$status"
}

refuse_to_run_here() {
  local path
  [[ $system != linux ]] || return 0
  if [[ -z ${CI:-} || ${GITHUB_ACTIONS:-} != true ]]; then
    echo 'refused: this test installs and updates GridFlow, so it only runs in GitHub Actions' >&2
    exit 2
  fi
  for path in "$@"; do
    if [[ -e $path || -L $path ]]; then
      echo "refused: $path belongs to a GridFlow that is in use" >&2
      exit 2
    fi
  done
}

start_linux_box() {
  # Git Bash would rewrite the paths that are inside the container.
  export MSYS_NO_PATHCONV=1
  docker run --detach --init --name "$box" --cidfile "$(native "$work")/box.cid" \
    --device /dev/fuse --cap-add SYS_ADMIN --security-opt apparmor=unconfined \
    --env DISPLAY=:1 --env GRIDFLOW_UPDATE_URL=https://127.0.0.1:8443/ \
    debian:12 sleep infinity >/dev/null
  docker exec "$box" bash -euo pipefail -c '
    export DEBIAN_FRONTEND=noninteractive
    { apt-get update -qq
      apt-get install -y -qq --no-install-recommends ca-certificates fuse3 python3-xlib xvfb \
        libfontconfig1 libx11-6 libx11-xcb1 libxcursor1 libxi6 libxkbcommon0 libxkbcommon-x11-0 \
        libwayland-client0 libwayland-egl1; } >/install.log 2>&1 || { cat /install.log; exit 1; }
    useradd --create-home maria
    install -d -o maria -g maria /home/maria/test'
  docker cp "$(native "$root")/packaging/linux/window.py" "$box:/window.py"
  # One for each window: they have the same title.
  local display
  for display in 1 2; do
    docker exec --detach "$box" Xvfb ":$display" -ac -screen 0 1280x800x24
    wait_until 'the X server is not ready' docker exec "$box" python3 -c \
      "from Xlib import display; display.Display(':$display')" 2>/dev/null
  done
}

# The two lists, the new package and the keys, in the folder of the server, which signs the lists.
start_server() {
  local files=$work/server version name
  mkdir "$files"
  for version in "$OLD" "$NEW"; do
    name=old
    [[ $version == "$OLD" ]] || name=new
    cp "$folder/packages/$version/releases.$channel.json" "$files/$name.json"
  done
  # A debug build has another name on disk.
  cp "$folder/packages/$NEW/GridFlowApp-$NEW"*-full.nupkg "$files/new.nupkg"
  cp "$folder/keys/server.crt" "$folder/keys/server.key" "$folder/keys/update.id" \
    "$folder/keys/update.seed" "$files/"
  echo old >"$files/state"
  if [[ $system == linux ]]; then
    docker cp "$(native "$files")" "$box:/server"
    docker cp "$(native "$root")/packaging/update-server.py" "$box:/update-server.py"
    docker exec --detach "$box" bash -c \
      'exec python3 /update-server.py /server "$1" "$2" 8443 >/server/output 2>&1' bash "$channel" "$NEW"
    wait_until 'the update server is not ready' docker exec "$box" test -s /server/port
    return
  fi
  local python=python3
  [[ $system != windows ]] || python=python
  "$python" "$(native "$root/packaging/update-server.py")" "$(native "$files")" "$channel" "$NEW" 0 \
    >"$work/server.output" 2>&1 &
  server=$!
  wait_until 'the update server is not ready' test -s "$files/port"
  GRIDFLOW_UPDATE_URL=https://127.0.0.1:$(<"$files/port")/
  export GRIDFLOW_UPDATE_URL
}

run() {
  # Where the app, its books, its packages and the log of Velopack are.
  case $system in
    windows)
      local appdata
      appdata=$(cygpath -u "$LOCALAPPDATA")
      channel=win-x64 installed=$appdata/GridFlowApp books=$appdata/GridFlow/data
      program=$installed/current/gridflow.exe updates=$installed/packages
      program_files=("$installed/current" "$installed/Update.exe")
      updater_log=$appdata/velopack/velopack_GridFlowApp.log
      refuse_to_run_here "$installed" "$appdata/GridFlow"
      ;;
    macos-*)
      channel=osx-${system#macos-} installed=/Applications/GridFlow.app
      books="$HOME/Library/Application Support/GridFlow"
      program=$installed/Contents/MacOS/gridflow
      updates=$HOME/Library/Caches/velopack/GridFlowApp/packages
      program_files=("$installed")
      updater_log=$HOME/Library/Logs/velopack_GridFlowApp.log
      refuse_to_run_here "$installed" "$HOME/Applications/GridFlow.app" "$books" "${updates%/*}"
      # Every Mac has it, and without it the log of Velopack would be in another place.
      mkdir -p "$HOME/Library/Logs"
      ;;
    linux)
      channel=linux-x64 installed=/home/maria/Apps/GridFlow.AppImage
      books=/home/maria/.local/share/gridflow
      program=$installed updates=/home/maria/.cache/gridflow/updates
      program_files=("$installed")
      updater_log=/tmp/velopack_GridFlowApp.log
      box=gridflow-update-test-$$-$(od -An -N4 -tx1 /dev/urandom | tr -d ' \n')
      ;;
  esac
  unset GRIDFLOW_DATA_DIR
  server=''
  work=$(mktemp -d)
  : >"$work/window"
  trap clean_up EXIT
  trap 'exit 130' INT TERM

  if [[ $system == linux ]]; then start_linux_box; fi
  if [[ $system == macos-* ]]; then
    swiftc -o "$work/window-of" "$root/packaging/macos/window.swift" || fail 'window.swift does not compile'
    swiftc -o "$work/quit" "$root/packaging/macos/quit.swift" || fail 'quit.swift does not compile'
  fi
  start_server
  install_old
  check old
  business=$(field business)
  [[ $business == 'Update test '* ]] || fail "there is no new business: $report"
  expect_report "$OLD" "$business" '' ''
  ok "installed $OLD, with the business '$business'"

  local before earlier_starts
  before=$(fingerprint)
  earlier_starts=$(updater_starts)
  refused feed 'no valid signature'
  refused package 'not the signed one'
  refused cut 'did not give an answer'

  # A normal start after all that applies nothing. It has books of its own and stays open: a second
  # GridFlow during the update.
  local other other_business process
  other=$(here 'mkdir other; cd other; pwd')
  [[ $system != windows ]] || other=$(cygpath -m "$other")
  check old "$other"
  other_business=$(field business)
  [[ $other_business == 'Update test '* && $other_business != "$business" ]] ||
    fail "the other books are not other ones: $report"
  answer_as new
  here 'export GRIDFLOW_DATA_DIR=$2 DISPLAY=:2
    "$1" >other.output 2>&1 </dev/null &' "$program" "$other"
  wait_until "$OLD does not open its books" has_opened "$OLD" "$other" other.output
  [[ $(fingerprint) == "$before" ]] || fail 'a normal start changed the program'
  process=$(processes)
  [[ $process =~ ^[0-9]+$ ]] || fail 'the second GridFlow is not running'
  ok "a normal start opens $OLD"

  check new
  expect_report "$OLD" "$business" "$NEW" ''
  # The updater may wait 60 s for the old one.
  limit=120 wait_until "$NEW did not start by itself with the same books" has_opened "$NEW" "$books" output
  # Exactly one start more than before the attacks, and it is the one that applied the package.
  local starts updater
  starts=$(updater_starts)
  updater=${starts##*$'\n'}
  if [[ -n $earlier_starts ]]; then earlier_starts+=$'\n'; fi
  [[ $updater =~ ^[0-9]+$ && $starts == "$earlier_starts$updater" ]] ||
    fail "the updater did not start once: $starts"
  here 'grep -F "[update:$1]" "$3" | grep -F "Package version $2 applied successfully." >/dev/null' \
    "$updater" "$NEW" "$updater_log" || fail 'the updater does not say that it applied the package'
  wait_until 'the updater did not end' updater_ended "$updater"
  ok "updated, and $NEW started by itself and opened the books"

  # On Windows the updater ends every program of its folder. On the others the old one goes on.
  local new_process='' number running
  running=$(processes)
  for number in $running; do
    [[ $'\n'$process$'\n' == *$'\n'$number$'\n'* ]] || new_process=$number
  done
  if [[ $system == windows ]]; then
    [[ $'\n'$running$'\n' != *$'\n'$process$'\n'* ]] || fail 'the second GridFlow goes on'
    ok 'the updater closed the second GridFlow'
  else
    [[ $'\n'$running$'\n' == *$'\n'$process$'\n'* ]] || fail 'the second GridFlow ended'
    ok 'the second GridFlow goes on'
  fi
  [[ -n $new_process ]] || fail 'the new version is not running'
  if [[ $system == linux ]]; then new_process=:1 process=:2; fi
  wait_until 'the new version has no window' close_window "$new_process"
  if [[ $system != windows ]]; then
    wait_until 'the second GridFlow has no window' close_window "$process"
  fi
  wait_until 'a GridFlow does not close' no_app_is_running
  closed_in_order "$books" output || fail "$NEW did not end in order"
  # On Windows the updater ended the second one, which could do nothing about it.
  [[ $system == windows ]] || closed_in_order "$other" other.output ||
    fail 'the second GridFlow did not end in order'

  local after
  check new
  expect_report "$NEW" "$business" '' ''
  check new "$other"
  expect_report "$NEW" "$other_business" '' ''
  after=$(fingerprint)
  [[ $after != "$before" ]] || fail 'the program is the same'
  if [[ $system == macos-* ]]; then
    codesign --verify --deep --strict "$installed" || fail 'the signature of the new version is not valid'
    show_app_management
  fi
  ok "$NEW has the same books, and those of the second GridFlow"
  echo 'update test passed'
}

# --------------------------------------------------------------------------------------------------
debug=false
if [[ $step == build && $1 == --debug ]]; then
  debug=true
  shift
fi
case $step in
  keys)
    [[ $# -eq 1 ]] || usage
    make_keys "$1"
    ;;
  build | run)
    system=$1
    case $system in windows | macos-arm64 | macos-x64 | linux) ;; *) usage ;; esac
    [[ $# -ge 2 && -d $2 ]] || usage
    [[ $debug == false || $system == linux ]] || fail '--debug is only for linux'
    folder=$(cd "$2" && pwd)
    [[ -s $folder/keys/update-key.pub ]] || fail "$folder has no keys: run the step 'keys' first"
    shift 2
    if [[ $step == run ]]; then
      [[ $# -eq 0 ]] || usage
      run
    else
      [[ $# -gt 0 ]] || set -- old new
      rm -f "${CARGO_TARGET_DIR:-$root/target}/update-test/notices.html"
      for word in "$@"; do
        case $word in old) build "$OLD" ;; new) build "$NEW" ;; *) usage ;; esac
      done
    fi
    ;;
  *) usage ;;
esac
