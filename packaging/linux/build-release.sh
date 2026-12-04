#!/usr/bin/env bash
# Build every Linux release asset on this machine.
#
# Usage: packaging/linux/build-release.sh [--no-flatpak] [--output DIR]
#
#   --no-flatpak  build only the tarball, DEB, RPM and AppImage
#   --output DIR  where the assets go (default: dist)
#
# The version comes from Cargo.toml and must match the release binary. The
# binary defaults to target/release/zapwell; set BINARY to use a binary built
# elsewhere, for example in the Debian 12 container used for portability.
# The speech model is model/ggml-base-q5_1.bin; fetch it with
# packaging/fetch-whisper-model.sh.
#
# Nothing is uploaded here. Publish the resulting files with gh release create.
set -euo pipefail

die() {
  echo "build-release: $*" >&2
  exit 1
}

usage() {
  sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
}

root=$(git rev-parse --show-toplevel 2>/dev/null) || {
  die "run this from a checkout of the repository"
}
cd "$root"

flatpak=true
output=$root/dist
while [ "$#" -gt 0 ]; do
  case "$1" in
    --no-flatpak) flatpak=false ;;
    --output)
      [ "$#" -ge 2 ] || die "--output needs a directory"
      output=$2
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      die "unknown argument: $1 (try --help)"
      ;;
  esac
  shift
done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] ||
  die "unexpected version in Cargo.toml: $version"

binary=${BINARY:-$root/target/release/zapwell}
model=$root/model/ggml-base-q5_1.bin
[ -x "$binary" ] || die "no release binary at $binary; build it first or set BINARY"
[ -f "$model" ] || die "no speech model at $model; run packaging/fetch-whisper-model.sh --dest model"

# shellcheck source=../whisper-model.env
. "$root/packaging/whisper-model.env"
actual_size=$(stat -c %s "$model")
[ "$actual_size" = "$WHISPER_MODEL_BYTES" ] ||
  die "$model is $actual_size bytes, expected $WHISPER_MODEL_BYTES"
actual_sha256=$(sha256sum "$model" | cut -d' ' -f1)
[ "$actual_sha256" = "$WHISPER_MODEL_SHA256" ] ||
  die "$model has the wrong SHA-256"

reported=$("$binary" --version | awk '{print $2}')
[ "$reported" = "$version" ] ||
  die "$binary reports $reported, but Cargo.toml says $version"

case "$(uname -m)" in
  x86_64)
    target=x86_64-unknown-linux-gnu
    bundle_arch=x86_64
    deb_arch=amd64
    rpm_arch=x86_64
    ;;
  aarch64 | arm64)
    target=aarch64-unknown-linux-gnu
    bundle_arch=aarch64
    deb_arch=arm64
    rpm_arch=aarch64
    ;;
  *)
    die "unsupported build architecture: $(uname -m)"
    ;;
esac
package_version=${version//-/\~}

for tool in tar sha256sum dpkg-deb rpmbuild curl; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done
if $flatpak; then
  for tool in flatpak flatpak-builder; do
    command -v "$tool" >/dev/null ||
      die "$tool is not installed; install flatpak-builder or pass --no-flatpak"
  done
fi

mkdir -p "$output"
output=$(realpath "$output")
name="zapwell-v${version}-${target}"
tarball="$output/$name.tar.gz"
deb="$output/zapwell_${package_version}_${deb_arch}.deb"
rpm="$output/zapwell-${package_version}-1.${rpm_arch}.rpm"
appimage="$output/zapwell-${version}-${bundle_arch}.AppImage"
flatpak_file="$output/zapwell-v${version}-${bundle_arch}.flatpak"

work=$(mktemp -d "$output/.build-release.XXXXXX")
built_dir=$root/packaging/flatpak/built
cleanup() {
  rm -rf -- "$work"
  rm -rf -- "$built_dir"
}
trap cleanup EXIT

echo "Building ZapWell $version for $target in $output"
stage="$work/$name"
mkdir -p "$stage/models"
install -m755 "$binary" "$stage/zapwell"
install -m644 README.md LICENSE THIRD-PARTY-NOTICES.md \
  packaging/zapwell-portable.txt "$stage/"
install -m644 "$model" "$stage/models/ggml-base-q5_1.bin"
cp --parents \
  packaging/applications/zapwell.desktop \
  packaging/icons/zapwell.svg \
  contrib/omarchy/zapwell.json.tpl \
  contrib/omarchy/zapwell-theme \
  "$stage/"
tar czf "$tarball" -C "$work" "$name"
echo "Built $tarball"

mkdir -p "$work/tmp"
TMPDIR="$work/tmp" packaging/linux/build-packages.sh "$tarball" "$output"

if $flatpak; then
  manifest=$root/packaging/flatpak/app.zapwell.ZapWell.bundle.yml
  [ -f "$manifest" ] || die "no Flatpak manifest at $manifest"
  rm -rf "$built_dir"
  mkdir -p "$built_dir" "$work/flatpak"
  tar -xzf "$tarball" -C "$work/flatpak"
  # The manifest's dir source is built/ beside the manifest.
  cp -a "$work/flatpak/$name/." "$built_dir/"
  repo="$work/flatpak-repo"
  state="$work/flatpak-state"
  build="$work/flatpak-build"
  flatpak-builder --force-clean --user --install-deps-from=flathub \
    --repo="$repo" --state-dir="$state" "$build" "$manifest"
  flatpak build-bundle "$repo" "$flatpak_file" app.zapwell.ZapWell
  echo "Built $flatpak_file"
fi

(
  cd "$output"
  rm -f checksums.txt checksums.txt.sig
  assets=("$(basename "$tarball")" "$(basename "$deb")" "$(basename "$rpm")" "$(basename "$appimage")")
  if $flatpak; then
    assets+=("$(basename "$flatpak_file")")
  fi
  printf '%s\n' "${assets[@]}" >linux-assets.txt
)

echo
ls -lh "$output"/*.tar.gz "$output"/*.deb "$output"/*.rpm "$output"/*.AppImage \
  "$output"/*.flatpak "$output/linux-assets.txt" 2>/dev/null || true
echo
echo "Merge every platform's assets into $output in one flat directory, then"
echo "sign, verify and publish:"
echo "  packaging/sign-release-assets.sh $output v$version --assets $output/linux-assets.txt"
echo "  packaging/verify-release-assets.sh --signed $output v$version --assets $output/linux-assets.txt"
echo "  gh release create v$version --title \"ZapWell $version\" --notes-file packaging/release-notes/v$version.md \\"
for asset in "$tarball" "$deb" "$rpm" "$appimage"; do
  echo "    $asset \\"
done
if $flatpak; then
  echo "    $flatpak_file \\"
fi
echo "    $output/checksums.txt \\"
echo "    $output/checksums.txt.sig"
echo
echo "For a release with aarch64, macOS and Windows assets, merge them too,"
echo "remove linux-assets.txt, and pass --all instead of --assets."
echo "Upload checksums.txt and checksums.txt.sig, never linux-assets.txt."
