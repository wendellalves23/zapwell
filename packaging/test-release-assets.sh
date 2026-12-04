#!/usr/bin/env bash
# Exercise the local release asset verification and signing scripts.
#
# Usage: packaging/test-release-assets.sh
#
# The test builds synthetic asset names in a temporary directory. It checks the
# default Linux x86_64 set and the full set, then, when OpenSSL supports
# Ed25519, generates an ephemeral key there and tests signing, verification and
# every expected failure. It never uses the production key and never touches
# the network.
set -euo pipefail
umask 077
ulimit -c 0

usage() {
  cat <<'EOF'
Usage: packaging/test-release-assets.sh

Run the local release asset tests in a temporary directory. No arguments.
EOF
}

die() {
  echo "test-release-assets: $*" >&2
  exit 1
}

case "${1:-}" in
  '') ;;
  -h | --help)
    usage
    exit 0
    ;;
  *)
    usage >&2
    exit 2
    ;;
esac

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$script_dir/.." && pwd -P)
verify="$script_dir/verify-release-assets.sh"
sign="$script_dir/sign-release-assets.sh"
update_key="$script_dir/update-signing-key.sh"
work=$(mktemp -d "${TMPDIR:-/tmp}/zapwell-release-assets-test.XXXXXX")
trap 'rm -rf -- "$work"' EXIT

case "$(realpath -- "$work")" in
  "$repo_root" | "$repo_root"/*)
    die "the temporary directory is inside the repository: $work"
    ;;
esac

version=9.9.9
tag="v$version"
package_version=$version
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

make_assets() {
  local dir=$1
  shift
  local asset
  mkdir -p "$dir"
  for asset in "$@"; do
    printf 'test asset %s\n' "$asset" >"$dir/$asset"
  done
}

expect_failure() {
  local what=$1
  shift
  if "$@" >/dev/null 2>&1; then
    die "$what was accepted"
  fi
}

# Linux x86_64 set, the default.
dist_linux=$work/linux
make_assets "$dist_linux" "${linux_assets[@]}"
printf '%s\n' "${linux_assets[@]}" >"$dist_linux/linux-assets.txt"
printf 'stale checksums\n' >"$dist_linux/checksums.txt"
printf 'stale signature\n' >"$dist_linux/checksums.txt.sig"

# The manifest is an input, not an uploaded asset. Without --assets it must
# not silently disappear from the exact-set check.
expect_failure "a manifest file without --assets" \
  bash "$verify" "$dist_linux" "$tag"

bash "$verify" --assets "$dist_linux/linux-assets.txt" "$dist_linux" "$tag" >/dev/null
test -f "$dist_linux/checksums.txt" || die "unsigned verification wrote no checksums.txt"
test ! -e "$dist_linux/checksums.txt.sig" || die "unsigned verification left checksums.txt.sig"
test "$(wc -l <"$dist_linux/checksums.txt" | tr -d ' ')" -eq "${#linux_assets[@]}" ||
  die "the Linux checksums.txt has the wrong number of entries"
for asset in "${linux_assets[@]}"; do
  grep -q "  $asset$" "$dist_linux/checksums.txt" ||
    die "checksums.txt does not list $asset"
done
grep -q 'linux-assets.txt' "$dist_linux/checksums.txt" &&
  die "checksums.txt lists the asset manifest"
(cd "$dist_linux" && sha256sum --check --strict checksums.txt >/dev/null)

printf 'unexpected\n' >"$dist_linux/unexpected"
expect_failure "an unexpected Linux asset" \
  bash "$verify" --assets "$dist_linux/linux-assets.txt" "$dist_linux" "$tag"
rm -f "$dist_linux/unexpected"

mv "$dist_linux/${linux_assets[0]}" "$work/removed-linux"
expect_failure "a missing Linux asset" \
  bash "$verify" --assets "$dist_linux/linux-assets.txt" "$dist_linux" "$tag"
mv "$work/removed-linux" "$dist_linux/${linux_assets[0]}"

# The default selector needs exactly the five Linux assets and no list file.
dist_default=$work/default
make_assets "$dist_default" "${linux_assets[@]}"
bash "$verify" "$dist_default" "$tag" >/dev/null
test -f "$dist_default/checksums.txt" ||
  die "the default selector wrote no checksums.txt"
test ! -e "$dist_default/checksums.txt.sig" ||
  die "the default selector left a signature"
test "$(wc -l <"$dist_default/checksums.txt" | tr -d ' ')" -eq "${#linux_assets[@]}" ||
  die "the default selector wrote the wrong number of entries"
(cd "$dist_default" && sha256sum --check --strict checksums.txt >/dev/null)

printf '../outside\n' >"$work/invalid-assets.txt"
expect_failure "an asset list with a path" \
  bash "$verify" --assets "$work/invalid-assets.txt" "$dist_default" "$tag"

# Full set.
dist_all=$work/all
make_assets "$dist_all" "${all_assets[@]}"

expect_failure "the full set without --all" \
  bash "$verify" "$dist_all" "$tag"

bash "$verify" --all "$dist_all" "$tag" >/dev/null
test "$(wc -l <"$dist_all/checksums.txt" | tr -d ' ')" -eq "${#all_assets[@]}" ||
  die "the full checksums.txt has the wrong number of entries"
for asset in "${all_assets[@]}"; do
  grep -q "  $asset$" "$dist_all/checksums.txt" ||
    die "checksums.txt does not list $asset"
done
(cd "$dist_all" && sha256sum --check --strict checksums.txt >/dev/null)

printf 'unexpected\n' >"$dist_all/unexpected"
expect_failure "an unexpected full-set asset" \
  bash "$verify" --all "$dist_all" "$tag"
rm -f "$dist_all/unexpected"

mv "$dist_all/${all_assets[0]}" "$work/removed-all"
expect_failure "a missing full-set asset" \
  bash "$verify" --all "$dist_all" "$tag"
mv "$work/removed-all" "$dist_all/${all_assets[0]}"

# Signing needs Ed25519. Without it the unsigned checks above still run.
if ! command -v openssl >/dev/null 2>&1; then
  echo "openssl is not installed; skipping the signing tests"
  echo "Release asset verification test passed (signing skipped)"
  exit 0
fi
if ! openssl genpkey -algorithm ED25519 -out "$work/signing-key.pem" >/dev/null 2>&1; then
  echo "openssl does not support Ed25519; skipping the signing tests"
  echo "Release asset verification test passed (signing skipped)"
  exit 0
fi
chmod 600 "$work/signing-key.pem"
openssl pkey -in "$work/signing-key.pem" -pubout -outform DER |
  tail -c 32 | od -An -v -tx1 | tr -d ' \n' >"$work/public-key.hex"
printf '\n' >>"$work/public-key.hex"
[[ $(tr -d '[:space:]' <"$work/public-key.hex") =~ ^[0-9a-f]{64}$ ]] ||
  die "could not derive the ephemeral public key"

bash "$update_key" --check --key "$work/signing-key.pem" \
  --public-key "$work/public-key.hex" >/dev/null ||
  die "the ephemeral key did not pass update-signing-key.sh --check"

cp "$work/signing-key.pem" "$work/readable-key.pem"
chmod 644 "$work/readable-key.pem"
if bash "$update_key" --check --key "$work/readable-key.pem" \
  --public-key "$work/public-key.hex" >/dev/null 2>&1; then
  die "a mode 0644 signing key was accepted"
fi

ln -s "$work/signing-key.pem" "$work/linked-key.pem"
if bash "$update_key" --check --key "$work/linked-key.pem" \
  --public-key "$work/public-key.hex" >/dev/null 2>&1; then
  die "a symlinked signing key was accepted"
fi

# Linux-only signing, using the manifest written by the build.
bash "$sign" "$dist_linux" "$tag" --assets "$dist_linux/linux-assets.txt" \
  --key "$work/signing-key.pem" --public-key "$work/public-key.hex" >/dev/null ||
  die "sign-release-assets.sh failed for the Linux set"
test -f "$dist_linux/checksums.txt.sig" || die "signing wrote no checksums.txt.sig"
test "$(stat -c %s "$dist_linux/checksums.txt.sig")" -eq 64 ||
  die "the Linux signature is not exactly 64 bytes"
grep -q 'linux-assets.txt' "$dist_linux/checksums.txt" &&
  die "the signed manifest lists the asset list"
bash "$verify" --signed --assets "$dist_linux/linux-assets.txt" \
  --public-key "$work/public-key.hex" "$dist_linux" "$tag" >/dev/null ||
  die "signed verification failed for the Linux set"

mkdir -p "$work/good-linux"
cp "$dist_linux/checksums.txt" "$work/good-linux/checksums.txt"
cp "$dist_linux/checksums.txt.sig" "$work/good-linux/checksums.txt.sig"
restore_linux() {
  cp "$work/good-linux/checksums.txt" "$dist_linux/checksums.txt"
  cp "$work/good-linux/checksums.txt.sig" "$dist_linux/checksums.txt.sig"
}
expect_signed_linux_failure() {
  local what=$1
  expect_failure "$what" bash "$verify" --signed \
    --assets "$dist_linux/linux-assets.txt" \
    --public-key "$work/public-key.hex" "$dist_linux" "$tag"
}

rm -f "$dist_linux/checksums.txt.sig"
expect_signed_linux_failure "a missing signature"
restore_linux

head -c 63 "$work/good-linux/checksums.txt.sig" >"$dist_linux/checksums.txt.sig"
expect_signed_linux_failure "a 63-byte signature"
restore_linux

signature_size=$(stat -c %s "$work/good-linux/checksums.txt.sig")
last_byte=$(tail -c 1 "$work/good-linux/checksums.txt.sig" | od -An -v -tu1 | tr -d ' \n')
if [ "$last_byte" -eq 0 ]; then
  replacement='\x01'
else
  replacement='\x00'
fi
head -c $((signature_size - 1)) "$work/good-linux/checksums.txt.sig" >"$dist_linux/checksums.txt.sig"
printf '%b' "$replacement" >>"$dist_linux/checksums.txt.sig"
expect_signed_linux_failure "an altered signature"
restore_linux

first_character=$(head -c 1 "$work/good-linux/checksums.txt")
if [ "$first_character" = 0 ]; then
  replacement=1
else
  replacement=0
fi
{
  printf '%s' "$replacement"
  tail -c +2 "$work/good-linux/checksums.txt"
} >"$dist_linux/checksums.txt"
expect_signed_linux_failure "altered checksums"
restore_linux

cp "$dist_linux/${linux_assets[0]}" "$work/good-linux/asset"
printf 'changed asset contents\n' >"$dist_linux/${linux_assets[0]}"
expect_signed_linux_failure "an asset changed after signing"
cp "$work/good-linux/asset" "$dist_linux/${linux_assets[0]}"

printf 'unexpected\n' >"$dist_linux/unexpected"
expect_signed_linux_failure "an unexpected signed Linux asset"
rm -f "$dist_linux/unexpected"
restore_linux

mv "$dist_linux/${linux_assets[0]}" "$work/removed-signed-linux"
expect_signed_linux_failure "a missing signed Linux asset"
mv "$work/removed-signed-linux" "$dist_linux/${linux_assets[0]}"
restore_linux

# A post-upload check of only the two published checksum files.
mkdir -p "$work/upload-linux"
cp "$dist_linux/checksums.txt" "$dist_linux/checksums.txt.sig" "$work/upload-linux/"
bash "$verify" --signed --checksums-only --assets "$dist_linux/linux-assets.txt" \
  --public-key "$work/public-key.hex" "$work/upload-linux" "$tag" >/dev/null ||
  die "the checksums-only check failed for the Linux set"

# Full-set signing.
bash "$sign" "$dist_all" "$tag" --all \
  --key "$work/signing-key.pem" --public-key "$work/public-key.hex" >/dev/null ||
  die "sign-release-assets.sh failed for the full set"
test "$(stat -c %s "$dist_all/checksums.txt.sig")" -eq 64 ||
  die "the full signature is not exactly 64 bytes"
bash "$verify" --signed --all --public-key "$work/public-key.hex" \
  "$dist_all" "$tag" >/dev/null ||
  die "signed verification failed for the full set"

printf 'unexpected\n' >"$dist_all/unexpected"
expect_failure "an unexpected signed full-set asset" \
  bash "$verify" --signed --all --public-key "$work/public-key.hex" "$dist_all" "$tag"
rm -f "$dist_all/unexpected"

mv "$dist_all/${all_assets[0]}" "$work/removed-signed-all"
expect_failure "a missing signed full-set asset" \
  bash "$verify" --signed --all --public-key "$work/public-key.hex" "$dist_all" "$tag"
mv "$work/removed-signed-all" "$dist_all/${all_assets[0]}"

mkdir -p "$work/upload-all"
cp "$dist_all/checksums.txt" "$dist_all/checksums.txt.sig" "$work/upload-all/"
bash "$verify" --signed --checksums-only --all \
  --public-key "$work/public-key.hex" "$work/upload-all" "$tag" >/dev/null ||
  die "the checksums-only check failed for the full set"

# A different public key must not verify a valid release.
openssl genpkey -algorithm ED25519 -out "$work/other-key.pem" >/dev/null 2>&1
chmod 600 "$work/other-key.pem"
openssl pkey -in "$work/other-key.pem" -pubout -outform DER |
  tail -c 32 | od -An -v -tx1 | tr -d ' \n' >"$work/other-public-key.hex"
printf '\n' >>"$work/other-public-key.hex"
if bash "$verify" --signed --assets "$dist_linux/linux-assets.txt" \
  --public-key "$work/other-public-key.hex" "$dist_linux" "$tag" >/dev/null 2>&1; then
  die "a different public key accepted the signature"
fi

# The valid releases still verify after every failure case.
bash "$verify" --signed --all --public-key "$work/public-key.hex" \
  "$dist_all" "$tag" >/dev/null ||
  die "the valid full-set release stopped verifying"
bash "$verify" --signed --assets "$dist_linux/linux-assets.txt" \
  --public-key "$work/public-key.hex" "$dist_linux" "$tag" >/dev/null ||
  die "the valid Linux release stopped verifying"

echo "Release asset verification test passed"
