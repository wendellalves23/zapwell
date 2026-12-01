#!/usr/bin/env bash
# Check the release assets before the GitHub release is published.
#
# Usage: packaging/verify-release-assets.sh DIST_DIR vX.Y.Z
#
# DIST_DIR holds the merged artifacts. This checks that every expected asset
# for the version is present, that no signed updater metadata is published by
# this private project, and writes and verifies checksums.txt over everything
# that will be uploaded.
set -euo pipefail

die() {
  echo "verify-release-assets: $*" >&2
  exit 1
}

if [ "$#" -ne 2 ]; then
  sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
fi

dist=$(realpath "${1:?supply the directory holding the release assets}")
tag=${2:?supply the release tag, such as v1.2.3}
case "$tag" in
  v*) ;;
  *) die "the tag must start with v" ;;
esac
version=${tag#v}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] ||
  die "unexpected tag: $tag"
package_version=${version//-/\~}

test -d "$dist" || die "no such directory: $dist"
cd "$dist"

test ! -e checksums.txt.sig ||
  die "checksums.txt.sig must not be published: these private releases are manual installations, not signed automatic updates"

expected=(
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

for asset in "${expected[@]}"; do
  test -f "$asset" || die "missing release asset: $asset"
  test -s "$asset" || die "empty release asset: $asset"
done

# A merged artifact download is one flat directory. Anything else would be
# uploaded with a path the release notes do not link.
if [ -n "$(find . -mindepth 1 -maxdepth 1 -type d -print -quit)" ]; then
  die "release assets must be flat files, found a directory"
fi
actual=$(find . -mindepth 1 -maxdepth 1 -type f -printf '%f\n' | LC_ALL=C sort)
wanted=$(printf '%s\n' "${expected[@]}" | LC_ALL=C sort)
if [ "$actual" != "$wanted" ]; then
  diff -u <(printf '%s\n' "$wanted") <(printf '%s\n' "$actual") || true
  die "the release assets do not match the expected names"
fi

# checksums.txt is last, and excludes itself. Every expected asset must be in
# it exactly once.
rm -f checksums.txt
for asset in "${expected[@]}"; do
  sha256sum "$asset"
done >checksums.txt
sha256sum --check --strict checksums.txt
test "$(wc -l <checksums.txt | tr -d ' ')" -eq "${#expected[@]}"
echo "Verified ${#expected[@]} release assets and wrote checksums.txt"
