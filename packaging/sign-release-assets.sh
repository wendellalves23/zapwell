#!/usr/bin/env bash
# Sign checksums.txt for a local ZapWell release.
#
# Usage: packaging/sign-release-assets.sh DIST TAG [--assets FILE | --all]
#          [--key PATH] [--public-key PATH]
#
#   DIST       flat directory holding the release assets
#   TAG        release tag, such as vX.Y.Z
#   --assets FILE  explicit asset set, one exact basename per line
#   --all          use the full aarch64, macOS and Windows asset set
#   --key PATH     private Ed25519 key (default: $ZAPWELL_UPDATE_SIGNING_KEY_FILE
#                  or $XDG_DATA_HOME/zapwell-release-signing/update-signing-key.pem)
#   --public-key PATH  test-only public key in hex (default: assets/update-public-key.hex)
#
# The default asset set is the Linux x86_64 release: portable tarball, DEB,
# RPM, AppImage and Flatpak bundle. The script regenerates and verifies
# checksums.txt first, checks the private key and its public key, signs the
# exact checksum bytes into checksums.txt.sig, then runs the signed
# verification. It never prints the private key and never enables tracing.
set -euo pipefail
umask 077
ulimit -c 0

usage() {
  cat <<'EOF'
Usage: packaging/sign-release-assets.sh DIST TAG [--assets FILE | --all]
         [--key PATH] [--public-key PATH]

  DIST       flat directory holding the release assets
  TAG        release tag, such as vX.Y.Z
  --assets FILE  explicit asset set, one exact basename per line
  --all          use the full aarch64, macOS and Windows asset set
  --key PATH     private Ed25519 key (default: $ZAPWELL_UPDATE_SIGNING_KEY_FILE
                 or $XDG_DATA_HOME/zapwell-release-signing/update-signing-key.pem)
  --public-key PATH  test-only public key in hex (default: assets/update-public-key.hex)

The default asset set is the Linux x86_64 release: portable tarball, DEB, RPM,
AppImage and Flatpak bundle. The key must be an unencrypted or encrypted
Ed25519 PKCS#8 PEM, mode 600 or stricter, and outside the repository. OpenSSL
prompts for the passphrase on the terminal when the key is encrypted. The
script never prints the private key.
EOF
}

die() {
  echo "sign-release-assets: $*" >&2
  exit 1
}

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$script_dir/.." && pwd -P)
verify="$script_dir/verify-release-assets.sh"
update_key="$script_dir/update-signing-key.sh"
data_home=${XDG_DATA_HOME:-$HOME/.local/share}
key=${ZAPWELL_UPDATE_SIGNING_KEY_FILE:-$data_home/zapwell-release-signing/update-signing-key.pem}
public_key=$repo_root/assets/update-public-key.hex
asset_mode=default
assets_file=
dist_arg=
tag=

while [ "$#" -gt 0 ]; do
  case "$1" in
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
    --key)
      [ "$#" -ge 2 ] || die "--key needs a path"
      key=$2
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

[ -d "$dist_arg" ] || die "no such directory: $dist_arg"
dist=$(realpath -- "$dist_arg")
case "$tag" in
  v*) ;;
  *) die "the tag must start with v" ;;
esac
version=${tag#v}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] ||
  die "unexpected tag: $tag"

asset_args=()
if [ "$asset_mode" = all ]; then
  asset_args=(--all)
elif [ "$asset_mode" = file ]; then
  [ -f "$assets_file" ] || die "no asset list at $assets_file"
  asset_args=(--assets "$assets_file")
fi

[ -f "$key" ] ||
  die "no signing key at $key; run packaging/update-signing-key.sh --init"
resolved_public_key=$(realpath -- "$public_key" 2>/dev/null) ||
  die "no public key file at $public_key"
public_key=$resolved_public_key

# Rebuild checksums.txt from the selected assets and remove any stale
# signature before touching the key.
echo "Verifying release assets and regenerating checksums.txt"
bash "$verify" "${asset_args[@]}" "$dist" "$tag"

# The same checks as update-signing-key.sh --check: regular file, no symlink,
# outside the repository, mode 600 or stricter, and the matching public key.
# Capture its report so the derived public key can be reused without prompting
# OpenSSL a second time for an encrypted key.
check_output=$(bash "$update_key" --check --key "$key" --public-key "$public_key") ||
  die "the signing key check failed"
printf '%s\n' "$check_output"
derived=$(printf '%s\n' "$check_output" | sed -n 's/^Public key: //p' | head -n 1)
[[ $derived =~ ^[0-9a-f]{64}$ ]] ||
  die "could not read the derived public key from the key check"
expected=$(tr -d '[:space:]' <"$public_key" | tr 'A-F' 'a-f')
[ "$derived" = "$expected" ] ||
  die "the signing key does not match $public_key"

for tool in openssl stat; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is not installed"
done

hex_to_bytes() {
  local hex=$1
  local escapes=
  local i
  for ((i = 0; i < ${#hex}; i += 2)); do
    escapes+="\\x${hex:i:2}"
  done
  printf '%b' "$escapes"
}

work=$(mktemp -d "${TMPDIR:-/tmp}/zapwell-sign-release.XXXXXX")
complete=false
cleanup() {
  rm -rf -- "$work"
  if ! $complete; then
    rm -f -- "$dist/checksums.txt.sig"
  fi
}
trap cleanup EXIT

hex_to_bytes "302a300506032b6570032100${derived}" >"$work/public.der"
openssl pkey -pubin -inform DER -in "$work/public.der" -out "$work/public.pem" \
  >/dev/null || die "could not build the public key PEM"

openssl pkeyutl -sign -inkey "$key" -rawin \
  -in "$dist/checksums.txt" -out "$work/checksums.txt.sig" ||
  die "OpenSSL could not sign checksums.txt"

size=$(stat -c %s "$work/checksums.txt.sig")
[ "$size" -eq 64 ] ||
  die "checksums.txt.sig is $size bytes after signing, expected exactly 64"

openssl pkeyutl -verify -pubin -inkey "$work/public.pem" -rawin \
  -in "$dist/checksums.txt" -sigfile "$work/checksums.txt.sig" >/dev/null ||
  die "the new signature does not verify with $public_key"

mv -- "$work/checksums.txt.sig" "$dist/checksums.txt.sig"

# Final gate: exact asset set, checksum re-check and signature verification,
# without rewriting anything.
bash "$verify" --signed --public-key "$public_key" "${asset_args[@]}" "$dist" "$tag"

complete=true
echo "Signed $dist/checksums.txt as checksums.txt.sig (64-byte Ed25519)"
