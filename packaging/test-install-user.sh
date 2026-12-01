#!/usr/bin/env bash
# Tests packaging/install-user.sh without touching the real home directory.
#
# The interesting cases are prefixes that contain a space, a `%`, or a backslash,
# which are all valid home directories: the generated `Exec=` must be a quoted,
# escaped Desktop Entry value, or the launcher reads the path as an executable
# plus an argument (or as a different path) and the entry does nothing when
# clicked.
#
# Usage: bash packaging/test-install-user.sh
set -euo pipefail

# The model is fetched by the real script; this test only checks the launcher
# entry, and three prefixes would otherwise download it three times.
export ZAPWELL_SKIP_WHISPER_MODEL=1

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

fake="$work/zapwell-fake"
printf '#!/bin/sh\nexit 0\n' > "$fake"
chmod +x "$fake"

# The Desktop Entry Exec escaping, mirroring fastframe-autostart: a backslash is
# doubled first, then `"`, `` ` ``, `$` and `\` are backslash-escaped, and a
# literal `%` is doubled. Written here so the test states the expected bytes
# rather than reading them back from the script under test.
escape_exec() {
  local path=$1
  path=${path//\\/\\\\}
  path=${path//\"/\\\"}
  path=${path//\`/\\\`}
  path=${path//\$/\\$}
  path=${path//%/%%}
  printf '%s' "$path"
}

check_prefix() {
  local prefix="$1"
  mkdir -p "$prefix"
  bash "$script_dir/install-user.sh" "$fake" "$prefix" >/dev/null
  local entry="$prefix/share/applications/zapwell.desktop"
  test -s "$entry"
  test -s "$prefix/share/icons/hicolor/scalable/apps/zapwell.svg"

  # `%U` stays after the quoted path: it is what passes a `whatsapp://` link
  # to the binary, which the MimeType line claims this entry handles.
  local expected
  expected=$(printf 'Exec="%s" %%U' "$(escape_exec "${prefix}/bin/zapwell")")
  grep -qxF "$expected" "$entry" || {
    echo "unexpected Exec for prefix: $prefix" >&2
    grep '^Exec=' "$entry" >&2
    echo "expected: $expected" >&2
    exit 1
  }
  # The Quit action keeps its argument after the quoted path.
  local quit
  quit=$(printf 'Exec="%s" quit' "$(escape_exec "${prefix}/bin/zapwell")")
  grep -qxF "$quit" "$entry" || {
    echo "unexpected Quit action Exec for prefix: $prefix" >&2
    grep '^Exec=' "$entry" >&2
    echo "expected: $quit" >&2
    exit 1
  }

  # desktop-file-validate rejects the spec-correct doubled backslash in a
  # quoted Exec, so it is only consulted for paths without one. The escaping is
  # still checked above, and mirrors fastframe-autostart.
  if command -v desktop-file-validate >/dev/null 2>&1 && [[ "$prefix" != *\\* ]]; then
    desktop-file-validate "$entry"
  fi
}

check_prefix "$work/with space"
check_prefix "$work/with%percent"
# A backslash followed by `n`: `awk -v` would turn this into a newline, so the
# Exec would name a path the binary was never installed to.
check_prefix "$work/with\\nbackslash"

# An explicit prefix wins over XDG_DATA_HOME, so the test never writes into
# the developer's real data directory.
XDG_DATA_HOME="$work/elsewhere" check_prefix "$work/explicit"
test ! -e "$work/elsewhere" || { echo "wrote into XDG_DATA_HOME despite a prefix" >&2; exit 1; }

# A relative prefix becomes absolute, since a launcher cannot resolve it.
(cd "$work" && bash "$script_dir/install-user.sh" "$fake" relative >/dev/null)
grep -qxF "Exec=\"$work/relative/bin/zapwell\" %U" "$work/relative/share/applications/zapwell.desktop" || {
  echo "a relative prefix left a relative Exec" >&2
  exit 1
}

# An explicit model path is copied where the app looks for it, even when the
# download is skipped.
model="$work/model.bin"
printf 'stand-in model' >"$model"
ZAPWELL_SKIP_WHISPER_MODEL= ZAPWELL_WHISPER_MODEL="$model" \
  bash "$script_dir/install-user.sh" "$fake" "$work/with-model" >/dev/null
test -f "$work/with-model/share/zapwell/models/ggml-base-q5_1.bin" || {
  echo "the explicit model was not installed" >&2
  exit 1
}

echo "install-user.sh wrote a valid, escaped launcher entry for every prefix."
