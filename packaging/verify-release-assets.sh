#!/usr/bin/env bash
# Check the release assets before the GitHub release is published.
#
# Usage: packaging/verify-release-assets.sh [--signed] [--checksums-only]
#          [--assets FILE | --all] [--public-key PATH] DIST TAG
#
# DIST holds the merged artifacts in one flat directory. Unsigned mode removes
# stale checksums.txt and checksums.txt.sig, checks the selected assets, then
# writes and verifies checksums.txt. Signed mode changes nothing: it requires
# checksums.txt and checksums.txt.sig beside the assets and verifies the raw
# 64-byte Ed25519 signature over checksums.txt.
#
# The default asset set is the Linux x86_64 build: portable tarball, DEB, RPM,
# AppImage and Flatpak bundle. --all selects the full aarch64, macOS and
# Windows set. --assets FILE names an explicit set, one exact basename per
# line; never add the list to checksums.txt and do not upload it.
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: packaging/verify-release-assets.sh [--signed] [--checksums-only]
         [--assets FILE | --all] [--public-key PATH] DIST TAG

  --signed           verify an existing checksums.txt and its Ed25519 signature
  --checksums-only   with --signed, verify only checksums.txt and its signature
                     (post-upload check; no package files are required)
  --assets FILE      explicit asset set, one exact basename per line
  --all              use the full aarch64, macOS and Windows asset set
  --public-key PATH  test-only 64-hex Ed25519 public key
                     (default: assets/update-public-key.hex)

The default asset set is the Linux x86_64 release: portable tarball, DEB, RPM,
AppImage and Flatpak bundle. Without --signed, stale checksums.txt and
checksums.txt.sig are removed, checksums.txt is written from the selected
assets and verified, and no signature is created. With --signed, nothing is
rewritten and a missing, truncated, changed or invalid signature fails closed.
EOF
}

die() {
  echo "verify-release-assets: $*" >&2
  exit 1
}

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$script_dir/.." && pwd -P)
public_key=$repo_root/assets/update-public-key.hex
signed=false
checksums_only=false
asset_mode=default
assets_file=
dist_arg=
tag=

while [ "$#" -gt 0 ]; do
  case "$1" in
    --signed) signed=true ;;
    --checksums-only) checksums_only=true ;;
    --all)
      [ "$asset_mode" = default ] || die "--all cannot be combined with --assets"
      asset_mode=all
      ;;
    --assets)
      [ "$#" -ge 2 ] || die "--assets needs a path"
      [ "$asset_mode" = default ] || die "--assets cannot be combined with --all"
      asset_mode=file
      assets_file=$2
      shift
      ;;
    --public-key)
      [ "$#" -ge 2 ] || die "--public-key needs a path"
      public_key=$2
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    --*)
      die "unknown argument: $1 (try --help)"
      ;;
    *)
      if [ -z "$dist_arg" ]; then
        dist_arg=$1
      elif [ -z "$tag" ]; then
        tag=$1
      else
        die "unexpected argument: $1"
      fi
      ;;
  esac
  shift
done

[ -n "$dist_arg" ] || {
  usage >&2
  exit 2
}
[ -n "$tag" ] || {
  usage >&2
  exit 2
}
$checksums_only && ! $signed &&
  die "--checksums-only requires --signed"

case "$tag" in
  v*) ;;
  *) die "the tag must start with v" ;;
esac
version=${tag#v}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] ||
  die "unexpected tag: $tag"
package_version=${version//-/\~}

test -d "$dist_arg" || die "no such directory: $dist_arg"
dist=$(realpath -- "$dist_arg")
if $signed; then
  resolved_public_key=$(realpath -- "$public_key" 2>/dev/null) ||
    die "no public key file at $public_key"
  public_key=$resolved_public_key
fi
if [ "$asset_mode" = file ]; then
  [ -f "$assets_file" ] || die "no asset list at $assets_file"
  assets_file=$(realpath -- "$assets_file")
fi
cd "$dist"

linux_assets=(
  "zapwell-v${version}-x86_64-unknown-linux-gnu.tar.gz"
  "zapwell_${package_version}_amd64.deb"
  "zapwell-${package_version}-1.x86_64.rpm"
  "zapwell-${version}-x86_64.AppImage"
  "zapwell-v${version}-x86_64.flatpak"
)
all_assets=(
  "${linux_assets[@]}"
  "zapwell-v${version}-aarch64-unknown-linux-gnu.tar.gz"
  "zapwell_${package_version}_arm64.deb"
  "zapwell-${package_version}-1.aarch64.rpm"
  "zapwell-${version}-aarch64.AppImage"
  "zapwell-v${version}-macos-universal.dmg"
  "zapwell-v${version}-x86_64-pc-windows-msvc.zip"
  "zapwell-v${version}-aarch64-pc-windows-msvc.zip"
  "zapwell-v${version}-x86_64-pc-windows-msvc.msi"
  "zapwell-v${version}-aarch64-pc-windows-msvc.msi"
)

expected=()
manifest_name=
manifest_in_dist=false
if [ "$asset_mode" = all ]; then
  expected=("${all_assets[@]}")
elif [ "$asset_mode" = file ]; then
  manifest_name=$(basename -- "$assets_file")
  case "$manifest_name" in
    checksums.txt | checksums.txt.sig)
      die "the asset list must not be named $manifest_name"
      ;;
  esac
  if [ "$(dirname -- "$assets_file")" = "$dist" ]; then
    manifest_in_dist=true
  fi
  while IFS= read -r line || [ -n "$line" ]; do
    line=${line%$'\r'}
    [ -n "$line" ] || die "empty line in asset list: $assets_file"
    case "$line" in
      */* | . | ..)
        die "asset list entries must be exact basenames: $line"
        ;;
      checksums.txt | checksums.txt.sig)
        die "asset list must not name $line"
        ;;
    esac
    [ "$line" != "$manifest_name" ] ||
      die "the asset list must not name itself: $line"
    for existing in "${expected[@]}"; do
      [ "$line" != "$existing" ] || die "duplicate asset in list: $line"
    done
    expected+=("$line")
  done <"$assets_file"
  [ "${#expected[@]}" -gt 0 ] || die "asset list is empty: $assets_file"
else
  expected=("${linux_assets[@]}")
fi

check_flat_files() {
  local unexpected
  unexpected=$(find . -mindepth 1 -maxdepth 1 ! -type f -print -quit)
  [ -z "$unexpected" ] ||
    die "release assets must be flat regular files, found $unexpected"
}

check_exact_files() {
  local wanted_text actual_text
  wanted_text=$(printf '%s\n' "$@" | LC_ALL=C sort)
  actual_text=$(find . -mindepth 1 -maxdepth 1 -type f -printf '%f\n' | LC_ALL=C sort)
  if [ "$actual_text" != "$wanted_text" ]; then
    diff -u <(printf '%s\n' "$wanted_text") <(printf '%s\n' "$actual_text") || true
    die "the release assets do not match the expected names"
  fi
}

hex_to_bytes() {
  local hex=$1
  local escapes=
  local i
  for ((i = 0; i < ${#hex}; i += 2)); do
    escapes+="\\x${hex:i:2}"
  done
  printf '%b' "$escapes"
}

read_public_hex() {
  local path=$1
  local hex
  [ -f "$path" ] || die "no public key file at $path"
  hex=$(tr -d '[:space:]' <"$path" | tr 'A-F' 'a-f')
  [[ $hex =~ ^[0-9a-f]{64}$ ]] ||
    die "public key file $path must hold exactly 64 hex characters"
  printf '%s' "$hex"
}

check_manifest_names() {
  local listed expected_sum
  listed=$(awk '{print $2}' checksums.txt | LC_ALL=C sort)
  expected_sum=$(printf '%s\n' "${expected[@]}" | LC_ALL=C sort)
  [ "$listed" = "$expected_sum" ] ||
    die "checksums.txt must list every selected asset exactly once"
  [ "$(wc -l <checksums.txt | tr -d ' ')" -eq "${#expected[@]}" ] ||
    die "checksums.txt has an unexpected number of entries"
}

verify_signature() {
  local signature_size public_hex
  signature_size=$(stat -c %s checksums.txt.sig)
  [ "$signature_size" -eq 64 ] ||
    die "checksums.txt.sig is $signature_size bytes, expected exactly 64"

  public_hex=$(read_public_hex "$public_key")
  work=$(mktemp -d "${TMPDIR:-/tmp}/zapwell-verify-release.XXXXXX")
  trap 'rm -rf -- "$work"' EXIT

  hex_to_bytes "302a300506032b6570032100${public_hex}" >"$work/public.der"
  openssl pkey -pubin -inform DER -in "$work/public.der" -out "$work/public.pem" \
    >/dev/null || die "could not build the public key PEM"
  openssl pkeyutl -verify -pubin -inkey "$work/public.pem" -rawin \
    -in checksums.txt -sigfile checksums.txt.sig >/dev/null ||
    die "checksums.txt.sig is not a valid Ed25519 signature over checksums.txt"
}

if $checksums_only; then
  check_flat_files
  test -f checksums.txt ||
    die "missing checksums.txt; sign the release before publishing it"
  test -f checksums.txt.sig ||
    die "missing checksums.txt.sig; signed releases require a signature"
  # Authenticate the manifest before parsing or trusting its contents.
  verify_signature
  wanted=(checksums.txt checksums.txt.sig)
  if $manifest_in_dist; then
    wanted+=("$manifest_name")
  fi
  check_exact_files "${wanted[@]}"
  check_manifest_names
  echo "Verified checksums.txt and its Ed25519 signature for ${#expected[@]} selected assets"
elif $signed; then
  check_flat_files
  test -f checksums.txt ||
    die "missing checksums.txt; sign the release before publishing it"
  test -f checksums.txt.sig ||
    die "missing checksums.txt.sig; signed releases require a signature"
  # Authenticate the manifest before parsing or trusting its contents.
  verify_signature
  wanted=("${expected[@]}" checksums.txt checksums.txt.sig)
  if $manifest_in_dist; then
    wanted+=("$manifest_name")
  fi
  check_exact_files "${wanted[@]}"
  for asset in "${expected[@]}"; do
    test -f "$asset" || die "missing release asset: $asset"
    test -s "$asset" || die "empty release asset: $asset"
  done
  check_manifest_names
  sha256sum --check --strict checksums.txt
  echo "Verified ${#expected[@]} release assets, checksums.txt and its Ed25519 signature"
else
  # A release directory may carry checksums from an earlier run. Both are
  # stale here; the unsigned path always ends without a signature.
  rm -f checksums.txt checksums.txt.sig

  check_flat_files
  wanted=("${expected[@]}")
  if $manifest_in_dist; then
    wanted+=("$manifest_name")
  fi
  check_exact_files "${wanted[@]}"
  for asset in "${expected[@]}"; do
    test -f "$asset" || die "missing release asset: $asset"
    test -s "$asset" || die "empty release asset: $asset"
  done

  # checksums.txt is last, and excludes itself, the signature and the asset
  # list. Every selected asset must be in it exactly once.
  for asset in "${expected[@]}"; do
    sha256sum -- "$asset"
  done >checksums.txt
  sha256sum --check --strict checksums.txt
  check_manifest_names
  echo "Verified ${#expected[@]} release assets and wrote unsigned checksums.txt"
fi
