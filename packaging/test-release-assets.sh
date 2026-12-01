#!/usr/bin/env bash
# Exercise packaging/verify-release-assets.sh with synthetic asset names.
#
# Usage: packaging/test-release-assets.sh
set -euo pipefail

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/zapwell-release-assets-test.XXXXXX")
trap 'rm -rf -- "$work"' EXIT

die() {
  echo "test-release-assets: $*" >&2
  exit 1
}

version=9.9.9
tag="v$version"
package_version=$version
assets=(
  "zapwell-v${version}-x86_64-unknown-linux-gnu.tar.gz"
  "zapwell-v${version}-aarch64-unknown-linux-gnu.tar.gz"
  "zapwell_${package_version}_amd64.deb"
  "zapwell_${package_version}_arm64.deb"
  "zapwell-${package_version}-1.x86_64.rpm"
  "zapwell-${package_version}-1.aarch64.rpm"
  "zapwell-${version}-x86_64.AppImage"
  "zapwell-${version}-aarch64.AppImage"
  "zapwell-v${version}-x86_64.flatpak"
  "zapwell-v${version}-macos-universal.dmg"
  "zapwell-v${version}-x86_64-pc-windows-msvc.zip"
  "zapwell-v${version}-aarch64-pc-windows-msvc.zip"
  "zapwell-v${version}-x86_64-pc-windows-msvc.msi"
  "zapwell-v${version}-aarch64-pc-windows-msvc.msi"
)
for asset in "${assets[@]}"; do
  printf 'test asset %s\n' "$asset" >"$work/$asset"
done

bash "$script_dir/verify-release-assets.sh" "$work" "$tag" >/dev/null
test -f "$work/checksums.txt"
for asset in "${assets[@]}"; do
  grep -q "  $asset$" "$work/checksums.txt" ||
    die "checksums.txt does not list $asset"
done
(cd "$work" && sha256sum --check --strict checksums.txt >/dev/null)

printf 'unexpected\n' >"$work/unexpected"
if bash "$script_dir/verify-release-assets.sh" "$work" "$tag" >/dev/null 2>&1; then
  die "an unexpected asset was accepted"
fi
rm -f "$work/unexpected"

printf 'not a signature\n' >"$work/checksums.txt.sig"
if bash "$script_dir/verify-release-assets.sh" "$work" "$tag" >/dev/null 2>&1; then
  die "a signed update manifest was accepted"
fi
rm -f "$work/checksums.txt.sig"

mv "$work/${assets[0]}" "$work/removed"
if bash "$script_dir/verify-release-assets.sh" "$work" "$tag" >/dev/null 2>&1; then
  die "a missing asset was accepted"
fi

echo "Release asset verification test passed"
