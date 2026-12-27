#!/usr/bin/env bash
# Installs the Linux packages in containers, runs them and removes them. Needs only Docker, and also
# runs in Git Bash. Usage: test-linux.sh <version> <folder> [server], the folder that build-linux.sh
# filled. With `server` it only tests the archive of the server, as after `build-linux.sh --server`.
#
# It is safe on any computer: nothing of it is mounted in the containers, which get copies of the
# packages, and only the containers and the volume that this run creates are removed.
#
# The distributions get only what each package asks for, so a dependency that is missing in it makes
# the test fail. That is why the X server is in a container of its own: it would bring its
# libraries with it. What an image has from the start cannot be found missing: in the one of Arch, the
# certificates, glibc and libgcc.
#
# The images have no digest on purpose: the packages have to work on what people install today.
#
# The scripts in single quotes are for the shell of a container.
# shellcheck disable=SC2016
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 || -z $1 || ! -d $2 || ${3:-server} != server ]]; then
  echo "usage: $0 <version> <folder> [server]" >&2
  exit 2
fi
readonly version=$1
packages=$(cd "$2" && pwd)
case $(docker version --format '{{.Server.Arch}}') in
  amd64) readonly arch=x64 ;;
  arm64) readonly arch=arm64 ;;
  *)
    echo 'Docker is not for Intel, AMD or ARM of 64 bits, or it does not answer' >&2
    exit 2
    ;;
esac
# What `build-linux.sh --debug` makes has other names.
label=$version
if [[ -f $packages/gridflow-api-$version-debug-linux-$arch.tar.gz ]]; then
  if [[ -n ${CI:-}${GITHUB_ACTIONS:-} ]]; then
    echo 'refused: these packages have a debug build, and CI only tests real ones' >&2
    exit 2
  fi
  label=$version-debug
fi
readonly label
readonly deb=gridflow_${label}_amd64.deb
readonly appimage=GridFlow-$label-linux-x64.AppImage
readonly archive=gridflow-api-$label-linux-$arch.tar.gz
wanted=("$archive")
jobs=(server)
images=(ubuntu:22.04 debian:12)
if [[ -z ${3:-} ]]; then
  wanted+=("$deb" "$appimage" "GridFlowApp-$label-linux-x64-full.nupkg" releases.linux-x64.json
    aur/PKGBUILD aur/.SRCINFO)
  jobs+=(ubuntu-22.04 ubuntu-24.04 debian-12 fedora fedora-no-fuse arch)
  images+=(ubuntu:24.04 fedora:latest archlinux:base-devel archlinux:base)
fi
readonly wanted jobs images
for file in "${wanted[@]}"; do
  if [[ ! -f $packages/$file ]]; then
    echo "FAILED: $packages has no $file" >&2
    exit 1
  fi
done

# Git Bash would rewrite the paths that are inside the containers.
export MSYS_NO_PATHCONV=1
# Two runs may have the same number: from Git Bash and from WSL, for example.
run=gridflow-linux-test-$$-$(od -An -N4 -tx1 /dev/urandom | tr -d ' \n')
readonly run
work=$(mktemp -d)
work_native=$work
if command -v cygpath >/dev/null; then
  work_native=$(cygpath -m "$work")
  packages=$(cygpath -m "$packages")
fi

# Only what this run created: Docker writes the id of each container in a file.
remove_containers() {
  local file
  for file in "$work"/*.cid; do
    [[ ! -s $file ]] || docker rm --force --volumes "$(<"$file")" >/dev/null 2>&1 || true
  done
}

clean_up() {
  local status=$?
  trap - EXIT
  trap '' INT TERM
  # The jobs that are still there after an interruption. Each one ends when its current command does,
  # and without the containers that is soon. One may be creating a container right now: hence the
  # second time, once nothing else can appear.
  # shellcheck disable=SC2046
  kill $(jobs -p) 2>/dev/null || true
  remove_containers
  wait
  remove_containers
  [[ ! -e $work/volume ]] || docker volume rm "$run" >/dev/null 2>&1 || true
  rm -rf "$work"
  exit "$status"
}
trap clean_up EXIT
trap 'exit 130' INT TERM

fail() {
  echo "FAILED: $1"
  exit 1
}

ok() {
  echo "ok at $SECONDS s: $1"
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

# The images that are not on this computer, before anything else: a job that is interrupted would
# otherwise wait for its download.
get_images() {
  local image pulling=()
  for image in "${images[@]}"; do
    docker image inspect "$image" >/dev/null 2>&1 && continue
    docker pull --quiet "$image" &
    pulling+=($!)
  done
  for image in "${pulling[@]}"; do
    wait "$image" || fail 'an image could not be downloaded'
  done
}

# --- the X server ---------------------------------------------------------------------------------
# window.py <display> <look|close>: `look` succeeds once the window is there and something is drawn
# in it, and prints its class; `close` asks it to close, as its button does.
cat >"$work/window.py" <<'PYTHON'
import sys
from Xlib import X, display, error
from Xlib.protocol import event

screen = display.Display(sys.argv[1])
found = None
for window in screen.screen().root.query_tree().children:
    try:
        if window.get_wm_name() == "GridFlow" and window.get_attributes().map_state == X.IsViewable:
            found = window
    except error.XError:
        pass
if found is None:
    sys.exit("there is no window")
if sys.argv[2] == "close":
    protocols = screen.intern_atom("WM_PROTOCOLS")
    data = (32, [screen.intern_atom("WM_DELETE_WINDOW"), X.CurrentTime, 0, 0, 0])
    found.send_event(event.ClientMessage(window=found, client_type=protocols, data=data))
    screen.sync()
else:
    size = found.get_geometry()
    image = found.get_image(0, 0, size.width, size.height, X.ZPixmap, 0xFFFFFFFF).data
    colours = {image[at:at + 4] for at in range(0, len(image), 4)}
    if len(colours) < 20:
        sys.exit(f"the window has only {len(colours)} colours")
    print(found.get_wm_class()[1])
PYTHON

# The other containers share its memory, as programs on one computer do, so it has to be there first.
create_x() {
  touch "$work/volume"
  docker volume create "$run" >/dev/null
  docker run --detach --init --name "$run-x" --cidfile "$work_native/x.cid" --ipc shareable --volume "$run:/tmp/.X11-unix" \
    debian:12 sleep infinity >/dev/null
}

# In the background, while the other containers install their packages.
start_x() {
  trap '[[ -e $work/x.ready ]] || touch "$work/x.failed"' EXIT
  trap 'exit 143' TERM
  docker cp "$work_native/window.py" "$run-x:/window.py"
  docker exec "$run-x" timeout 240 sh -ec '
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends xvfb python3-xlib'
  local number
  for number in "${!jobs[@]}"; do
    docker exec --detach "$run-x" Xvfb ":$((number + 1))" -ac -screen 0 1280x800x24
  done
  # A real connection to each one: a program that comes earlier finds no window system and ends.
  docker exec --interactive "$run-x" timeout 30 python3 - "${#jobs[@]}" <<'PYTHON'
import sys, time
from Xlib import display, error

for number in range(1, int(sys.argv[1]) + 1):
    while True:
        try:
            display.Display(f":{number}").close()
            break
        except (error.DisplayError, OSError):
            time.sleep(0.1)
PYTHON
  touch "$work/x.ready"
}

x_is_ready() {
  [[ ! -e $work/x.failed ]] || fail 'the X server did not start'
  [[ -e $work/x.ready ]]
}

# --- what every job does --------------------------------------------------------------------------
# start_container <image> [options]
start_container() {
  local image=$1
  shift
  docker run --detach --init --name "$box" --cidfile "$work_native/${box#"$run-"}.cid" \
    --ipc "container:$run-x" --env "DISPLAY=:$screen" \
    --volume "$run:/tmp/.X11-unix" "$@" "$image" sleep infinity >/dev/null
}

# as_root <script> [arguments], and the same as the user of the app. It is a login, as a person does.
as_root() {
  docker exec --interactive "$box" bash -euo pipefail -c "$1" bash "${@:2}"
}

as_user() {
  docker exec --interactive --user maria --workdir /home/maria --env HOME=/home/maria "$box" \
    bash -euo pipefail -c "$1" bash "${@:2}"
}

window() {
  docker exec "$run-x" python3 /window.py ":$screen" "$1"
}

has_window() {
  if as_user 'test -s code'; then
    fail "the app ended before its window was there, with $(as_user 'cat code')"
  fi
  window look >"$work/$job.window" 2>&1
}

show_app() {
  echo '--- what the app wrote:'
  as_user 'cat output .local/share/gridflow/gridflow.log 2>/dev/null' || true
  echo '--- the last answer about its window:'
  cat "$work/$job.window" 2>/dev/null || true
}

# check_app <command>: the self-check and a real start, in the standard folders of the user.
check_app() {
  local report
  as_user "$1 --self-check report.json" || fail "the self-check: $(as_user 'cat report.json')"
  report=$(as_user 'cat report.json')
  [[ $report == "{\"version\":\"$version\",\"schema_version\":"[1-9]*",\"ok\":true}" ]] ||
    fail "the self-check says $report"
  as_user 'test ! -e .local/share/gridflow -a ! -e .config/gridflow' ||
    fail 'the self-check touched the folders of the books'
  ok "self-check $report"

  as_user 'mkdir -p .config/gridflow .local/share/gridflow
    printf '\''{"mode":{"type":"local","database":"%s"}}\n'\'' ~/.local/share/gridflow/gridflow.db \
      >.config/gridflow/prefs.json'
  # More than what `start_x` gives to its own steps.
  limit=300 wait_until 'the X server is not ready' x_is_ready
  docker exec --detach --user maria --workdir /home/maria --env HOME=/home/maria "$box" \
    bash -c "$1 >output 2>&1; echo \$? >code"
  trap show_app EXIT
  wait_until 'the window is not there' has_window
  wait_until 'there is no database' as_user 'test -s .local/share/gridflow/gridflow.db'
  # `StartupWMClass` in gridflow.desktop: without it the desktop shows no icon for the window.
  [[ $(<"$work/$job.window") == gridflow ]] ||
    fail "the class of the window is $(<"$work/$job.window")"
  window close
  wait_until 'the app does not close' as_user 'test -s code'
  [[ $(as_user 'cat code') == 0 ]] || fail "the app ended with $(as_user 'cat code')"
  [[ $(as_user 'head -c 15 .local/share/gridflow/gridflow.db') == 'SQLite format 3' ]] ||
    fail 'the database is not one'
  # A debug build writes its log to the terminal.
  local log=.local/share/gridflow/gridflow.log
  [[ $label == "$version" ]] || log=output
  as_user 'test -s "$1"; ! grep -iF -e maria -e "$HOSTNAME" "$1"' "$log" ||
    fail 'the log is not there, or it names the user'
  trap - EXIT
  ok "it opens a window, draws in it, makes the database and closes"
}

# check_removal <root's command>: it takes the program away and leaves the books as they are.
check_removal() {
  local sums='find .config/gridflow .local/share/gridflow -type f -exec sha256sum {} + | sort'
  local before
  before=$(as_user "$sums")
  [[ $before == *gridflow.db* ]] || fail 'there are no books to keep'
  as_root "$1"
  as_root '! command -v gridflow && test ! -e /usr/bin/gridflow.packaged &&
    test ! -e /usr/share/doc/gridflow' || fail 'the package left files behind'
  [[ $(as_user "$sums") == "$before" ]] || fail 'REMOVING THE PROGRAM CHANGED THE BOOKS'
  ok "removed, and the books are the same"
}

# What a package of the system has besides the program.
check_files() {
  as_root 'cd /usr/share
    test -f /usr/bin/gridflow.packaged
    grep -q "Slint Royalty-free" doc/gridflow/THIRD_PARTY_NOTICES.html
    grep -q "GNU LESSER GENERAL PUBLIC LICENSE" doc/gridflow/THIRD_PARTY_NOTICES.html
    test -s doc/gridflow/LICENSE-MIT -a -s doc/gridflow/LICENSE-APACHE
    test -s applications/gridflow.desktop -a -s icons/hicolor/256x256/apps/gridflow.png
    test -s icons/hicolor/scalable/apps/gridflow.svg' ||
    fail 'the marker, the notices, the icon or the menu entry is missing'
  as_user 'test ! -e .cache/gridflow' || fail 'the app would try to replace a package of the system'
  ok "it has the marker, the notices, the icon and the menu entry"
}

# --- the jobs -------------------------------------------------------------------------------------
test_deb() {
  start_container "$1"
  docker cp "$packages/$deb" "$box:/$deb"
  as_root 'useradd --create-home maria
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    # The images of Docker leave the documentation out, and with it the notices.
    apt-get install -y -qq --no-install-recommends \
      -o Dpkg::Options::="--path-include=/usr/share/doc/gridflow/*" "/$1" >/install.log 2>&1 ||
      { cat /install.log; exit 1; }
    [[ $(dpkg-query -W -f="\${Version}" gridflow) == "$2" ]]
    # The names of what it recommends are right on this system.
    apt-get install -qq --simulate libgl1 libegl1 gnome-keyring kwalletmanager xdg-desktop-portal \
      xdg-utils >/dev/null' "$deb" "${version/-/\~}"
  ok "installed with apt"
  check_app gridflow
  check_files
  check_removal 'apt-get purge -y -qq gridflow >/dev/null'
}

# test_appimage <arguments to run it> <packages of the system> [options of docker]
test_appimage() {
  local arguments=$1 needs=$2
  shift 2
  start_container fedora:latest "$@"
  docker cp "$packages/$appimage" "$box:/$appimage"
  # shellcheck disable=SC2086
  as_root 'useradd --create-home maria
    dnf install -y -q --setopt=install_weak_deps=False "${@:2}" >/install.log 2>&1 ||
      { cat /install.log; exit 1; }
    install -D -o maria -g maria -m 755 "/$1" /home/maria/Apps/GridFlow.AppImage
    chown maria: /home/maria/Apps' "$appimage" $needs
  as_user 'cd "$(mktemp -d)"
    ~/Apps/GridFlow.AppImage --appimage-extract >/dev/null
    cd squashfs-root
    for text in "<id>GridFlowApp</id>" "<channel>linux-x64</channel>" "<version>$1</version>"; do
      grep -qF "$text" usr/bin/sq.version
    done
    test -x usr/bin/UpdateNix -a -s gridflow.desktop -a -s gridflow.png -a -s .DirIcon
    test ! -e usr/bin/gridflow.packaged
    test -s usr/bin/LICENSE-MIT -a -s usr/bin/LICENSE-APACHE
    grep -q "GNU LESSER GENERAL PUBLIC LICENSE" usr/bin/THIRD_PARTY_NOTICES.html' "$version" ||
    fail 'the AppImage is not complete'
  ok "it has the updater, its manifest and the notices"
  check_app "Apps/GridFlow.AppImage $arguments"
  # `install_kind` only makes this folder for a copy that Velopack packed and this user can replace.
  as_user 'test -d .cache/gridflow/updates' || fail 'the app does not see that it can update itself'
  check_removal 'rm /home/maria/Apps/GridFlow.AppImage'
}

test_arch() {
  start_container archlinux:base-devel
  as_root 'useradd --create-home maria
    # The image leaves the documentation out, and with it the notices.
    sed -i "/^NoExtract/d" /etc/pacman.conf
    pacman -Syu --noconfirm --needed namcap >/install.log 2>&1 || { cat /install.log; exit 1; }
    install -d -o maria -g maria /aur'
  docker cp "$packages/aur/." "$box:/aur/"
  # Under the name that it has in a release, so `makepkg` does not download it.
  docker cp "$packages/$deb" "$box:/aur/gridflow_${version}_amd64.deb"
  as_root 'chown -R maria: /aur'
  as_user 'cd /aur
    makepkg --printsrcinfo | diff - .SRCINFO
    makepkg --nodeps --noconfirm >makepkg.log 2>&1 || { cat makepkg.log; exit 1; }
    namcap -i PKGBUILD ./*.pkg.tar.zst | tee namcap.log
    ! grep -q " E: " namcap.log' || fail 'makepkg or namcap refused the recipe'
  ok "makepkg builds it and namcap finds no error"
  as_root 'cat /aur/*.pkg.tar.zst' >"$work/arch.pkg.tar.zst"

  # In another container, without what the tools above bring.
  box=$box-plain
  start_container archlinux:base
  docker cp "$work_native/arch.pkg.tar.zst" "$box:/gridflow-bin.pkg.tar.zst"
  as_root 'useradd --create-home maria
    sed -i "/^NoExtract/d" /etc/pacman.conf
    { pacman -Syu --noconfirm && pacman -U --noconfirm /gridflow-bin.pkg.tar.zst; } \
      >/install.log 2>&1 || { cat /install.log; exit 1; }'
  ok "installed with pacman"
  check_app gridflow
  check_files
  check_removal 'pacman -Rns --noconfirm gridflow-bin >/dev/null'
}

test_server() {
  start_container ubuntu:22.04
  docker cp "$packages/$archive" "$box:/$archive"
  as_root 'useradd --create-home maria
    mkdir /server
    tar -xzf "/$1" -C /server
    cd /server
    test -s LICENSE-MIT -a -s LICENSE-APACHE -a -s THIRD_PARTY_NOTICES.html
    install -m 755 gridflow-api /usr/local/bin/gridflow-api' "$archive"
  docker exec --detach --user maria --workdir /home/maria \
    --env GRIDFLOW_DATABASE_URL=sqlite:///home/maria/books.db "$box" \
    bash -c 'gridflow-api >output 2>&1'
  trap "as_user 'cat output'" EXIT
  wait_until 'the server does not answer' as_user 'gridflow-api healthcheck 2>/dev/null'
  trap - EXIT
  ok "the server starts on a system with nothing installed"
}

run_job() {
  SECONDS=0
  # Bash waits for the current command first, so no container appears after the clean-up.
  trap 'exit 143' TERM
  job=$1 screen=$2 box=$run-$1
  case $job in
    ubuntu-*) test_deb "ubuntu:${job#*-}" ;;
    debian-*) test_deb "debian:${job#*-}" ;;
    fedora)
      test_appimage '' "$APPIMAGE_NEEDS fuse3" \
        --device /dev/fuse --cap-add SYS_ADMIN --security-opt apparmor=unconfined
      ;;
    fedora-no-fuse) test_appimage --appimage-extract-and-run "$APPIMAGE_NEEDS" ;;
    arch) test_arch ;;
    server) test_server ;;
  esac
}

# What any desktop has and the container does not.
readonly APPIMAGE_NEEDS='fontconfig libX11 libX11-xcb libXcursor libXi libwayland-client
  libwayland-egl libxkbcommon-x11'

get_images
create_x
# The server needs no window.
if [[ ${#jobs[@]} -gt 1 ]]; then
  start_x >"$work/x.log" 2>&1 &
fi
declare -A running
for number in "${!jobs[@]}"; do
  (run_job "${jobs[number]}" "$((number + 1))") >"$work/${jobs[number]}.log" 2>&1 &
  running[${jobs[number]}]=$!
done
failed=
for job in "${jobs[@]}"; do
  result=passed
  wait "${running[$job]}" || result=FAILED failed="$failed $job"
  printf '=== %s: %s\n' "$job" "$result"
  cat "$work/$job.log"
done
if [[ -n $failed ]]; then
  if [[ -e $work/x.log && ! -e $work/x.ready ]]; then
    echo '=== the X server:'
    cat "$work/x.log"
  fi
  echo "FAILED:$failed" >&2
  exit 1
fi
if [[ $label != "$version" ]]; then
  echo 'THIS WAS A DEBUG BUILD: it says nothing about the packages of a release'
fi
echo "linux package test passed in $SECONDS s"
