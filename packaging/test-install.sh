#!/usr/bin/env bash
# Usage: bash packaging/test-install.sh ubuntu:24.04 PACKAGE_DIRECTORY
# PACKAGE_DIRECTORY is a native-packages output tree or a flat directory of
# release packages. The compiler runs on the host so it cannot supply missing
# runtime libraries.
set -euo pipefail
image=${1:?Supply an Ubuntu, Debian, Fedora or openSUSE container image}
packages=$(realpath "${2:?Supply a native-packages output directory}")
case "$(uname -m)" in
  x86_64) target=linux-amd64; deb_arch=amd64; rpm_arch=x86_64 ;;
  aarch64) target=linux-arm64; deb_arch=arm64; rpm_arch=aarch64 ;;
  *) echo 'Unsupported test architecture' >&2; exit 1 ;;
esac
case "$image" in
  ubuntu:*|debian:*) format=deb installer=apt ;;
  fedora:*) format=rpm installer=dnf ;;
  opensuse/*) format=rpm installer=zypper ;;
  *) echo 'Unsupported test distribution' >&2; exit 1 ;;
esac
staging=
if [ -d "$packages/packages/$target/$format" ]; then
  package_dir="$packages/packages/$target/$format"
else
  # A flat directory, as the release workflow builds. Select this runner's
  # architecture before the container sees it, because a published directory
  # holds both.
  case "$format" in
    deb) pattern="*_${deb_arch}.deb" ;;
    rpm) pattern="*.${rpm_arch}.rpm" ;;
  esac
  selected=$(find "$packages" -maxdepth 1 -type f -name "$pattern" -print -quit)
  if [ -z "$selected" ]; then
    echo "No $format package for $target in $packages" >&2
    exit 1
  fi
  staging=$(mktemp -d)
  package_dir=$staging
  cp "$selected" "$package_dir/"
fi
test -d "$package_dir"
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
checks=$(mktemp -d)
cleanup() {
  [ -z "$staging" ] || rm -rf -- "$staging"
  rm -rf -- "$checks"
}
trap cleanup EXIT
cc -std=c99 -Wall -Wextra -Werror "$script_dir/check-runtime-libs.c" -ldl -o "$checks/check-runtime-libs"
docker run --rm \
  --volume "$package_dir:/packages:ro" \
  --volume "$checks:/checks:ro" \
  --env "FORMAT=$format" --env "INSTALLER=$installer" "$image" sh -ec '
    set -- /packages/*."$FORMAT"
    test "$#" -eq 1
    test -f "$1"
    mkdir -p /root/.config/zapwell
    printf "%s\n" "preserve-existing-settings" > /root/.config/zapwell/fixture
    if [ "$FORMAT" = deb ]; then
      apt-get update
      DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "$1"
      dpkg-query -W zapwell
    elif [ "$INSTALLER" = zypper ]; then
      # Release packages are not signed with a key zypper knows.
      zypper --non-interactive install --no-recommends --allow-unsigned-rpm "$1"
      rpm -q zapwell
    else
      dnf install -y --setopt=install_weak_deps=False "$1"
      rpm -q zapwell
    fi
    zapwell --version
    /checks/check-runtime-libs
    test -s /usr/share/applications/zapwell.desktop
    test -s /usr/share/icons/hicolor/scalable/apps/zapwell.svg
    grep -qx "Icon=zapwell" /usr/share/applications/zapwell.desktop
    grep -qx "StartupWMClass=zapwell" /usr/share/applications/zapwell.desktop
    test -s /usr/share/zapwell/omarchy/zapwell.json.tpl
    test -x /usr/share/zapwell/omarchy/zapwell-theme
    case "$INSTALLER" in
      apt) apt-get remove -y zapwell ;;
      zypper) zypper --non-interactive remove zapwell ;;
      *) dnf remove -y zapwell ;;
    esac
    test ! -e /usr/bin/zapwell
    test ! -e /usr/share/applications/zapwell.desktop
    test ! -e /usr/share/icons/hicolor/scalable/apps/zapwell.svg
    test ! -e /usr/share/zapwell/omarchy/zapwell.json.tpl
    test ! -e /usr/share/zapwell/omarchy/zapwell-theme
    test "$(cat /root/.config/zapwell/fixture)" = preserve-existing-settings
  '
