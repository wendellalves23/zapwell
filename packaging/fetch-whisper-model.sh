#!/usr/bin/env bash
# Fetches the speech model every ZapWell install carries.
#
# Usage: packaging/fetch-whisper-model.sh [--dest DIR] [--optional]
#
#   --dest DIR   where ggml-base-q5_1.bin goes (default: the user data dir
#                $XDG_DATA_HOME/zapwell/models, else ~/.local/share/zapwell/models)
#   --optional   a failed download warns and exits 0, so an installer can
#                finish offline; without it the script exits 1
#
# A complete file already in place is left alone. Downloads are atomic: a
# partial or wrong file never takes the destination's name. ZAPWELL_WHISPER_MODEL
# names an existing local model instead of downloading, and
# ZAPWELL_WHISPER_MODEL_URL overrides the pinned address for a mirror.
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=packaging/whisper-model.env
. "$here/whisper-model.env"

dest=${XDG_DATA_HOME:-$HOME/.local/share}/zapwell/models
optional=false
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dest)
      dest=${2:?--dest needs a directory}
      shift 2
      ;;
    --optional)
      optional=true
      shift
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

url=${ZAPWELL_WHISPER_MODEL_URL:-$WHISPER_MODEL_URL}
target="$dest/$WHISPER_MODEL_NAME"

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    return 1
  fi
}

is_ready() {
  [[ -f "$1" ]] || return 1
  local size
  size=$(wc -c <"$1" | tr -d ' ')
  [[ "$size" == "$WHISPER_MODEL_BYTES" ]] || return 1
  local digest
  digest=$(sha256_file "$1") || return 1
  [[ "$digest" == "$WHISPER_MODEL_SHA256" ]]
}

if [[ -n ${ZAPWELL_WHISPER_MODEL:-} ]]; then
  if [[ ! -f $ZAPWELL_WHISPER_MODEL ]]; then
    echo "ZAPWELL_WHISPER_MODEL is not a file: $ZAPWELL_WHISPER_MODEL" >&2
    exit 1
  fi
  mkdir -p "$dest"
  install -Dm644 "$ZAPWELL_WHISPER_MODEL" "$target"
  exit 0
fi

if is_ready "$target"; then
  exit 0
fi

mkdir -p "$dest"
part="$target.part"
rm -f -- "$part"

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl --fail --location --retry 3 --connect-timeout 20 \
      --output "$part" "$url"
  elif command -v wget >/dev/null 2>&1; then
    wget --tries=3 --timeout=20 --output-document="$part" "$url"
  else
    return 1
  fi
}

warn() {
  echo "warning: could not fetch the included speech model ($WHISPER_MODEL_NAME)." >&2
  echo "warning: $1" >&2
  echo "warning: run this again when online, or set ZAPWELL_WHISPER_MODEL." >&2
}

if ! fetch; then
  rm -f -- "$part"
  if $optional; then
    warn "the download failed."
    exit 0
  fi
  exit 1
fi

if ! is_ready "$part"; then
  rm -f -- "$part"
  if $optional; then
    warn "the downloaded file failed its checksum."
    exit 0
  fi
  echo "the downloaded model failed its checksum" >&2
  exit 1
fi

mv -f -- "$part" "$target"
echo "installed the included speech model at $target"
