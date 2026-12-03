#!/usr/bin/env bash
# Build the Linux release packages from the portable release tarball.
#
# Usage: packaging/linux/build-packages.sh TARBALL OUTPUT_DIR
#
# TARBALL is zapwell-vX.Y.Z-<target>.tar.gz, as build-release.sh creates it.
# OUTPUT_DIR receives zapwell_X.Y.Z_<deb-arch>.deb,
# zapwell-X.Y.Z-1.<rpm-arch>.rpm and zapwell-X.Y.Z-<appimage-arch>.AppImage.
#
# The package is built on the architecture it targets, from the same binary the
# tarball carries: nothing compiles here. dpkg-deb and rpmbuild are Debian 12
# packages; appimagetool and its runtime are downloaded at pinned versions and
# checked against the SHA-256 values below before they run.
#
# The tarball's binary was linked elsewhere against libpipewire and libdbus;
# the DEB and RPM declare both.
set -euo pipefail

readonly APPIMAGE_TOOL_VERSION=1.9.1
readonly APPIMAGE_RUNTIME_VERSION=20251108
# SHA-256 of the appimagetool release assets and of the type-2 runtimes they
# embed. GitHub release assets can be replaced; these checks reject that.
readonly APPIMAGE_TOOL_X86_64_SHA256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
readonly APPIMAGE_TOOL_AARCH64_SHA256=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
readonly APPIMAGE_RUNTIME_X86_64_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
readonly APPIMAGE_RUNTIME_AARCH64_SHA256=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444

die() {
  echo "build-packages: $*" >&2
  exit 1
}

usage() {
  sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
}

if [ "$#" -ne 2 ]; then
  usage >&2
  exit 2
fi

tarball=$(realpath "${1:?supply the release tarball}")
output=$(realpath -m "${2:?supply the output directory}")
test -f "$tarball" || die "no such tarball: $tarball"

name=$(basename "$tarball" .tar.gz)
case "$name" in
  zapwell-v*-x86_64-unknown-linux-gnu)
    version=${name#zapwell-v}
    version=${version%-x86_64-unknown-linux-gnu}
    deb_arch=amd64
    rpm_arch=x86_64
    appimage_arch=x86_64
    appimage_tool_sha256=$APPIMAGE_TOOL_X86_64_SHA256
    appimage_runtime_sha256=$APPIMAGE_RUNTIME_X86_64_SHA256
    ;;
  zapwell-v*-aarch64-unknown-linux-gnu)
    version=${name#zapwell-v}
    version=${version%-aarch64-unknown-linux-gnu}
    deb_arch=arm64
    rpm_arch=aarch64
    appimage_arch=aarch64
    appimage_tool_sha256=$APPIMAGE_TOOL_AARCH64_SHA256
    appimage_runtime_sha256=$APPIMAGE_RUNTIME_AARCH64_SHA256
    ;;
  *)
    die "unsupported tarball name: $name (expected zapwell-vX.Y.Z-<linux target>.tar.gz)"
    ;;
esac

[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] ||
  die "unexpected version in $name"

# RPM does not allow a hyphen in Version, and Debian and RPM both sort a
# prerelease before its final release with a tilde: v1.2.3-rc.1 becomes
# 1.2.3~rc.1. Stable versions keep their spelling.
package_version=${version//-/\~}

case "$(uname -m)" in
  x86_64) host_arch=x86_64 ;;
  aarch64|arm64) host_arch=aarch64 ;;
  *) die "unsupported build architecture: $(uname -m)" ;;
esac
test "$host_arch" = "$appimage_arch" ||
  die "this is a $host_arch host; $appimage_arch packages need that runner"

for tool in dpkg-deb rpmbuild curl sha256sum; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/zapwell-packages.XXXXXX")
trap 'rm -rf -- "$work"' EXIT

echo "Unpacking $name"
mkdir -p "$work/tree"
tar -xzf "$tarball" -C "$work/tree"
tree="$work/tree/$name"
test -x "$tree/zapwell" || die "$name carries no executable zapwell"
test -f "$tree/LICENSE" || die "$name carries no LICENSE"
test -f "$tree/README.md" || die "$name carries no README.md"
test -f "$tree/THIRD-PARTY-NOTICES.md" || die "$name carries no THIRD-PARTY-NOTICES.md"
test -f "$tree/packaging/applications/zapwell.desktop" ||
  die "$name carries no desktop entry"
test -f "$tree/packaging/icons/zapwell.svg" || die "$name carries no icon"
test -f "$tree/contrib/omarchy/zapwell.json.tpl" ||
  die "$name carries no Omarchy theme template"
test -x "$tree/contrib/omarchy/zapwell-theme" ||
  die "$name carries no Omarchy theme helper"
test -f "$tree/models/ggml-base-q5_1.bin" ||
  die "$name carries no speech model"

# The installed tree is shared by the three formats. The portable marker is
# deliberately absent: it tells the app the copy is package-managed.
stage="$work/stage"
install -Dm755 "$tree/zapwell" "$stage/usr/bin/zapwell"
install -Dm644 "$tree/LICENSE" "$stage/usr/share/licenses/zapwell/LICENSE"
install -Dm644 "$tree/README.md" "$stage/usr/share/doc/zapwell/README.md"
install -Dm644 "$tree/THIRD-PARTY-NOTICES.md" \
  "$stage/usr/share/doc/zapwell/THIRD-PARTY-NOTICES.md"
install -Dm644 "$tree/packaging/applications/zapwell.desktop" \
  "$stage/usr/share/applications/zapwell.desktop"
install -Dm644 "$tree/packaging/icons/zapwell.svg" \
  "$stage/usr/share/icons/hicolor/scalable/apps/zapwell.svg"
install -Dm644 "$tree/contrib/omarchy/zapwell.json.tpl" \
  "$stage/usr/share/zapwell/omarchy/zapwell.json.tpl"
install -Dm755 "$tree/contrib/omarchy/zapwell-theme" \
  "$stage/usr/share/zapwell/omarchy/zapwell-theme"
install -Dm644 "$tree/models/ggml-base-q5_1.bin" \
  "$stage/usr/share/zapwell/models/ggml-base-q5_1.bin"

mkdir -p "$output"
deb="$output/zapwell_${package_version}_${deb_arch}.deb"
rpm="$output/zapwell-${package_version}-1.${rpm_arch}.rpm"
appimage="$output/zapwell-${version}-${appimage_arch}.AppImage"
rm -f "$deb" "$rpm" "$appimage"

build_deb() {
  local root="$work/deb"
  local installed_size
  cp -a "$stage" "$root"
  mkdir -p "$root/DEBIAN"
  installed_size=$(du -sk "$root" | cut -f1)
  sed -e "s/@VERSION@/$package_version/g" \
    -e "s/@ARCH@/$deb_arch/g" \
    -e "s/@INSTALLED_SIZE@/$installed_size/g" \
    "$script_dir/deb-control.in" >"$root/DEBIAN/control"
  chmod 0755 "$root/DEBIAN"
  chmod 0644 "$root/DEBIAN/control"
  dpkg-deb --root-owner-group --build "$root" "$deb" >/dev/null
  echo "Built $deb"
}

build_rpm() {
  local top="$work/rpmbuild"
  local spec="$top/SPECS/zapwell.spec"
  local built
  mkdir -p "$top"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
  sed -e "s|@VERSION@|$package_version|g" \
    -e "s|@ARCH@|$rpm_arch|g" \
    -e "s|@TAG@|v$version|g" \
    -e "s|@STAGE@|$stage|g" \
    -e "s|@DATE@|$(LC_ALL=C date '+%a %b %d %Y')|g" \
    "$script_dir/zapwell-bin.spec.in" >"$spec"
  rpmbuild --define "_topdir $top" --define "_buildhost github-actions" \
    -bb "$spec" >/dev/null
  built=$(find "$top/RPMS/$rpm_arch" -maxdepth 1 -name '*.rpm' -print -quit)
  test -n "$built" || die "rpmbuild produced no package"
  cp "$built" "$rpm"
  echo "Built $rpm"
}

download() {
  local url=$1 expected=$2 destination=$3
  if [ -f "$destination" ] &&
    printf '%s  %s\n' "$expected" "$destination" | sha256sum --check --status; then
    return
  fi
  rm -f "$destination" "$destination.part"
  curl --fail --silent --show-error --location --retry 3 --retry-delay 2 \
    --proto '=https' --tlsv1.2 -o "$destination.part" "$url"
  if ! printf '%s  %s\n' "$expected" "$destination.part" |
    sha256sum --check --status; then
    die "checksum mismatch for $url"
  fi
  mv "$destination.part" "$destination"
}

build_appimage() {
  local tools="$work/appimagetool"
  local tool="$tools/appimagetool-$appimage_arch.AppImage"
  local runtime="$tools/runtime-$appimage_arch"
  local appdir="$work/AppDir"
  mkdir -p "$tools"
  download \
    "https://github.com/AppImage/appimagetool/releases/download/$APPIMAGE_TOOL_VERSION/appimagetool-$appimage_arch.AppImage" \
    "$appimage_tool_sha256" "$tool"
  download \
    "https://github.com/AppImage/type2-runtime/releases/download/$APPIMAGE_RUNTIME_VERSION/runtime-$appimage_arch" \
    "$appimage_runtime_sha256" "$runtime"
  chmod +x "$tool"
  # The extracted tool carries a static mksquashfs, so the build container
  # needs neither FUSE nor squashfs-tools.
  (cd "$tools" && "$tool" --appimage-extract >/dev/null)
  test -x "$tools/squashfs-root/AppRun" || die "appimagetool did not extract"

  cp -a "$stage" "$appdir"
  ln -s usr/bin/zapwell "$appdir/AppRun"
  cp "$stage/usr/share/applications/zapwell.desktop" "$appdir/zapwell.desktop"
  cp "$stage/usr/share/icons/hicolor/scalable/apps/zapwell.svg" "$appdir/zapwell.svg"

  # No --updateinformation: these releases are installed by hand and must not
  # advertise an AppImage update source.
  ARCH="$appimage_arch" "$tools/squashfs-root/AppRun" --no-appstream \
    --runtime-file "$runtime" "$appdir" "$appimage" >/dev/null
  chmod 0755 "$appimage"
  echo "Built $appimage"
}

check_deb() {
  local contents
  test "$(dpkg-deb -f "$deb" Package)" = zapwell
  test "$(dpkg-deb -f "$deb" Version)" = "$package_version"
  test "$(dpkg-deb -f "$deb" Architecture)" = "$deb_arch"
  contents=$(dpkg-deb --contents "$deb")
  grep -q ' \./usr/bin/zapwell$' <<<"$contents"
  grep -q ' \./usr/share/zapwell/models/ggml-base-q5_1.bin$' <<<"$contents"
  if grep -q 'zapwell-portable.txt' <<<"$contents"; then
    die "$deb carries the portable marker"
  fi
}

check_rpm() {
  local files
  test "$(rpm -qp --qf '%{NAME}' "$rpm")" = zapwell
  test "$(rpm -qp --qf '%{VERSION}' "$rpm")" = "$package_version"
  test "$(rpm -qp --qf '%{RELEASE}' "$rpm")" = 1
  test "$(rpm -qp --qf '%{ARCH}' "$rpm")" = "$rpm_arch"
  files=$(rpm -qpl "$rpm")
  grep -qx /usr/bin/zapwell <<<"$files"
  grep -qx /usr/share/zapwell/models/ggml-base-q5_1.bin <<<"$files"
  if grep -q 'zapwell-portable.txt' <<<"$files"; then
    die "$rpm carries the portable marker"
  fi
}

check_appimage() {
  local magic
  test -s "$appimage"
  test -x "$appimage"
  # Type 2 writes the magic over the ELF identification padding, at byte 8.
  magic=$(od -An -tx1 -j 8 -N 3 "$appimage" | tr -d ' \n')
  test "$magic" = 414902 || die "$appimage is not a type-2 AppImage"
}

echo "Applying version $package_version ($deb_arch, $rpm_arch, $appimage_arch)"
build_deb
build_rpm
build_appimage
check_deb
check_rpm
check_appimage
ls -lh "$deb" "$rpm" "$appimage"
