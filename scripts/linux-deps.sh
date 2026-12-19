#!/usr/bin/env bash
# Installs the Debian/Ubuntu packages that building the desktop app (gridflow-desktop, Slint)
# needs on Linux. Used by the GitHub `lint` and `test-linux` jobs and by docker/ci.Dockerfile.
#
# Measured on a clean rust:1.100.1-bookworm container (Phase 4, Task 15): of Slint's documented
# list (pkg-config, libfontconfig1-dev, libxkbcommon-dev) the build only links fontconfig.
# xkbcommon, Wayland, X11 and OpenGL are loaded at run time with dlopen, so the build and the
# headless UI tests need none of their -dev packages.
set -euo pipefail

packages=(
  # Finds fontconfig for the yeslogic-fontconfig-sys build script (fontique, Slint's font lookup).
  pkg-config
  # fontconfig headers and libfontconfig.so, linked by yeslogic-fontconfig-sys.
  libfontconfig1-dev
)

missing=()
for package in "${packages[@]}"; do
  if ! dpkg-query -W -f='${Status}' "$package" 2>/dev/null | grep -q '^install ok installed$'; then
    missing+=("$package")
  fi
done
if [[ ${#missing[@]} -eq 0 ]]; then
  echo "linux-deps: all packages already installed"
  exit 0
fi

sudo=()
if [[ $(id -u) -ne 0 ]]; then
  sudo=(sudo)
fi

"${sudo[@]}" apt-get update -qq
DEBIAN_FRONTEND=noninteractive "${sudo[@]}" apt-get install -y --no-install-recommends "${missing[@]}"
