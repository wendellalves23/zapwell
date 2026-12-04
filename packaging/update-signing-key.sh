#!/usr/bin/env bash
# Check or create the offline Ed25519 key that signs ZapWell update metadata.
#
# Usage: packaging/update-signing-key.sh [--check|--init] [--key PATH] [--public-key PATH]
#
#   --check            verify the private key, its permissions and its public key
#   --init             create the private key and write its public key (once)
#   --key PATH         private key (default: $ZAPWELL_UPDATE_SIGNING_KEY_FILE
#                      or $XDG_DATA_HOME/zapwell-release-signing/update-signing-key.pem)
#   --public-key PATH  test-only public key in hex (default: assets/update-public-key.hex)
#
# The private key must stay outside the repository. It may be an unencrypted
# or encrypted Ed25519 PKCS#8 PEM; OpenSSL prompts for the passphrase on the
# terminal when it is encrypted. This script never prints the private key and
# never enables shell tracing.
set -euo pipefail
umask 077
ulimit -c 0

usage() {
  cat <<'EOF'
Usage: packaging/update-signing-key.sh [--check|--init] [--key PATH] [--public-key PATH]

  --check            verify the private key, its permissions and its public key
  --init             create the private key and write its public key (once)
  --key PATH         private key (default: $ZAPWELL_UPDATE_SIGNING_KEY_FILE
                     or $XDG_DATA_HOME/zapwell-release-signing/update-signing-key.pem)
  --public-key PATH  test-only public key in hex (default: assets/update-public-key.hex)

The private key must stay outside the repository. It may be an unencrypted or
encrypted Ed25519 PKCS#8 PEM; OpenSSL prompts for the passphrase on the
terminal when it is encrypted. This script never prints the private key and
never enables shell tracing.
EOF
}

die() {
  echo "update-signing-key: $*" >&2
  exit 1
}

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$script_dir/.." && pwd -P)
data_home=${XDG_DATA_HOME:-$HOME/.local/share}
key=${ZAPWELL_UPDATE_SIGNING_KEY_FILE:-$data_home/zapwell-release-signing/update-signing-key.pem}
public_key=$repo_root/assets/update-public-key.hex
mode=check

while [ "$#" -gt 0 ]; do
  case "$1" in
    --check) mode=check ;;
    --init) mode=init ;;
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
      die "unexpected argument: $1 (try --help)"
      ;;
  esac
  shift
done

for tool in openssl od tail tr stat realpath sha256sum; do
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

public_fingerprint() {
  local hex=$1
  hex_to_bytes "$hex" | sha256sum | cut -d' ' -f1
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

inside_repo() {
  local path=$1
  local real
  real=$(realpath -m -- "$path")
  case "$real" in
    "$repo_root" | "$repo_root"/*) return 0 ;;
  esac
  return 1
}

derive_public_hex() {
  local path=$1
  local hex
  if ! hex=$(openssl pkey -in "$path" -pubout -outform DER |
    tail -c 32 | od -An -v -tx1 | tr -d ' \n'); then
    die "cannot read the private key with OpenSSL (expected an unencrypted or encrypted Ed25519 PKCS#8 PEM)"
  fi
  [[ $hex =~ ^[0-9a-f]{64}$ ]] ||
    die "could not derive a 32-byte public key from $path"
  printf '%s' "$hex"
}

if [ "$mode" = check ]; then
  [ -e "$key" ] || die "no signing key at $key; run packaging/update-signing-key.sh --init"
  [ -f "$key" ] || die "the signing key is not a regular file: $key"
  [ ! -L "$key" ] || die "refusing a signing key that is a symlink: $key"
  inside_repo "$key" &&
    die "refusing a signing key inside the repository: $key"
  permissions=$(stat -c '%a' "$key")
  if (((8#$permissions & 077) != 0)); then
    die "the signing key must be mode 600 or stricter, found $permissions"
  fi

  expected=$(read_public_hex "$public_key")
  derived=$(derive_public_hex "$key")
  fingerprint=$(public_fingerprint "$derived")

  echo "Public key: $derived"
  echo "SHA-256 fingerprint: $fingerprint"
  if [ "$derived" = "$expected" ]; then
    echo "Matches $public_key: yes"
  else
    echo "Matches $public_key: no"
    die "the private key does not match the public key file"
  fi
  echo "Key check passed."
  exit 0
fi

# --init: create a new key once, outside the repository.
if [ -e "$key" ] || [ -L "$key" ]; then
  die "a key already exists at $key; refusing to replace it"
fi
inside_repo "$key" &&
  die "refusing to create a signing key inside the repository: $key"

parent=$(dirname -- "$key")
if [ ! -d "$parent" ]; then
  (umask 077 && mkdir -p -- "$parent") ||
    die "could not create $parent"
  chmod 700 -- "$parent" ||
    die "could not set $parent to mode 700"
fi

openssl genpkey -algorithm ED25519 -out "$key" >/dev/null 2>&1 || {
  rm -f -- "$key"
  die "OpenSSL could not generate an Ed25519 key (OpenSSL 3 or newer is required)"
}
chmod 600 -- "$key" ||
  die "could not set $key to mode 600"

derived=$(derive_public_hex "$key") || {
  rm -f -- "$key"
  exit 1
}
fingerprint=$(public_fingerprint "$derived")

if [ -e "$public_key" ]; then
  expected=$(read_public_hex "$public_key") || {
    rm -f -- "$key"
    exit 1
  }
  if [ "$derived" != "$expected" ]; then
    rm -f -- "$key"
    die "refusing to overwrite $public_key: it names a different public key; removed the newly generated key"
  fi
else
  mkdir -p -- "$(dirname -- "$public_key")" || {
    rm -f -- "$key"
    die "could not create the directory for $public_key"
  }
  printf '%s\n' "$derived" >"$public_key" || {
    rm -f -- "$key"
    die "could not write $public_key"
  }
  # The public key is not a secret and is committed; keep it readable.
  chmod 644 -- "$public_key" || {
    rm -f -- "$key"
    die "could not set $public_key to mode 644"
  }
fi

echo "Generated $key (mode 600)."
echo "Public key: $derived"
echo "SHA-256 fingerprint: $fingerprint"
if [ -e "$public_key" ]; then
  echo "Public key file: $public_key"
fi
echo
echo "Back up the private key now, outside this machine: a password manager and"
echo "offline encrypted storage. Losing it means no future release can be signed"
echo "for clients that already trust this public key."
