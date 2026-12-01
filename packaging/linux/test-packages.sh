#!/usr/bin/env bash
# Exercise packaging/linux/build-packages.sh without compiling ZapWell.
#
# Usage: packaging/linux/test-packages.sh
#
# Makes a synthetic release tarball for this machine's architecture, builds the
# DEB, RPM and AppImage from it, and checks their metadata and contents. The
# fake zapwell is a shell script, so the test needs no GUI libraries. Run it in
# the Debian 12 container the release uses, which has dpkg-deb and rpmbuild.
set -euo pipefail

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/zapwell-packaging-test.XXXXXX")
trap 'rm -rf -- "$work"' EXIT

die() {
  echo "test-packages: $*" >&2
  exit 1
}

for tool in dpkg-deb rpmbuild rpm curl sha256sum tar; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done

case "$(uname -m)" in
  x86_64)
    target=x86_64-unknown-linux-gnu
    deb_arch=amd64
    rpm_arch=x86_64
    appimage_arch=x86_64
    ;;
  aarch64|arm64)
    target=aarch64-unknown-linux-gnu
    deb_arch=arm64
    rpm_arch=aarch64
    appimage_arch=aarch64
    ;;
  *) die "unsupported test architecture: $(uname -m)" ;;
esac

version=9.9.9
root="$work/zapwell-v$version-$target"
mkdir -p "$root/models" "$root/packaging/applications" \
  "$root/packaging/icons" "$root/contrib/omarchy"

cat >"$root/zapwell" <<'EOF'
#!/bin/sh
case "${1:-}" in
  --version) echo "zapwell 9.9.9" ;;
  *) echo "zapwell test payload" ;;
esac
EOF
chmod 0755 "$root/zapwell"
printf 'fake model\n' >"$root/models/ggml-base-q5_1.bin"
printf 'MIT\n' >"$root/LICENSE"
printf '# ZapWell\n' >"$root/README.md"
printf 'Third-party notices\n' >"$root/THIRD-PARTY-NOTICES.md"
cat >"$root/packaging/applications/zapwell.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=ZapWell
Exec=zapwell %U
Icon=zapwell
Terminal=false
Categories=Network;InstantMessaging;Chat;
StartupWMClass=zapwell
EOF
cat >"$root/packaging/icons/zapwell.svg" <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect width="24" height="24"/></svg>
EOF
printf '{}\n' >"$root/contrib/omarchy/zapwell.json.tpl"
cat >"$root/contrib/omarchy/zapwell-theme" <<'EOF'
#!/bin/sh
exit 0
EOF
chmod 0755 "$root/contrib/omarchy/zapwell-theme"

tarball="$work/zapwell-v$version-$target.tar.gz"
tar czf "$tarball" -C "$work" "zapwell-v$version-$target"

output="$work/out"
bash "$script_dir/build-packages.sh" "$tarball" "$output"

deb="$output/zapwell_${version}_${deb_arch}.deb"
rpm="$output/zapwell-${version}-1.${rpm_arch}.rpm"
appimage="$output/zapwell-${version}-${appimage_arch}.AppImage"

test -f "$deb" || die "missing $deb"
test -f "$rpm" || die "missing $rpm"
test -f "$appimage" || die "missing $appimage"
test -x "$appimage" || die "$appimage is not executable"

test "$(dpkg-deb -f "$deb" Package)" = zapwell
test "$(dpkg-deb -f "$deb" Version)" = "$version"
test "$(dpkg-deb -f "$deb" Architecture)" = "$deb_arch"
deb_contents=$(dpkg-deb --contents "$deb")
grep -q ' \./usr/bin/zapwell$' <<<"$deb_contents"
grep -q ' \./usr/share/zapwell/models/ggml-base-q5_1.bin$' <<<"$deb_contents"
grep -q ' \./usr/share/applications/zapwell.desktop$' <<<"$deb_contents"

test "$(rpm -qp --qf '%{NAME}' "$rpm")" = zapwell
test "$(rpm -qp --qf '%{VERSION}' "$rpm")" = "$version"
test "$(rpm -qp --qf '%{ARCH}' "$rpm")" = "$rpm_arch"
rpm_files=$(rpm -qpl "$rpm")
grep -qx /usr/bin/zapwell <<<"$rpm_files"
grep -qx /usr/share/zapwell/models/ggml-base-q5_1.bin <<<"$rpm_files"

mkdir -p "$work/deb-root"
dpkg-deb -x "$deb" "$work/deb-root"
test "$("$work/deb-root/usr/bin/zapwell" --version)" = "zapwell $version"

mkdir -p "$work/appimage-root"
(cd "$work/appimage-root" && "$appimage" --appimage-extract >/dev/null)
test "$("$work/appimage-root/squashfs-root/AppRun" --version)" = "zapwell $version"
test -f "$work/appimage-root/squashfs-root/usr/share/zapwell/models/ggml-base-q5_1.bin"
test -f "$work/appimage-root/squashfs-root/usr/share/applications/zapwell.desktop"

echo "Packaging test passed: $deb, $rpm, $appimage"
