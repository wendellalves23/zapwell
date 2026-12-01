#!/usr/bin/env bash
# Bumps every version reference ZapWell keeps in its repository.
#
# Usage:
#   packaging/bump-version.sh X.Y.Z        update every reference and write the release notes stub
#   packaging/bump-version.sh X.Y.Z-rc.N   the same for a prerelease the workflow publishes as one
#   packaging/bump-version.sh --check      report whether the references already agree
#
# A bump edits Cargo.toml, has cargo refresh Cargo.lock, and updates
# docs/_config.yml, docs/_data/versions.yml and the newest Flatpak release.
# packaging/release-notes/vX.Y.Z.md is created only when it does not exist.
# The version must be newer than the one in Cargo.toml: a downgrade, or a
# prerelease of a version already released, is refused. A real bump needs a
# clean git tree; --check writes nothing. Nothing here uses the network: cargo
# runs offline, and every file is restored if any step fails.
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
manifest=Cargo.toml
lockfile=Cargo.lock
docs_config=docs/_config.yml
versions=docs/_data/versions.yml
metainfo=packaging/flatpak/app.zapwell.ZapWell.metainfo.xml
notes_dir=packaging/release-notes
checker=.github/scripts/check-version.py

usage() {
  cat <<'EOF'
Usage: packaging/bump-version.sh X.Y.Z
       packaging/bump-version.sh X.Y.Z-<prerelease>
       packaging/bump-version.sh --check

X.Y.Z          update every version reference to that release
X.Y.Z-rc.N     the same for a prerelease, which the release workflow drafts
--check        report whether the references agree, without writing anything

A real bump runs from the repository root and needs a clean git tree. The
version must be newer than the one in Cargo.toml.
EOF
}

die() {
  echo "error: $*" >&2
  exit 1
}

if [[ $(pwd -P) != "$root" ]]; then
  die "run this from the repository root: $root"
fi
top=$(git rev-parse --show-toplevel 2>/dev/null) || die "$root is not a git checkout"
if [[ $(cd -- "$top" && pwd -P) != "$root" ]]; then
  die "$root is not the top of its git checkout"
fi
for file in "$manifest" "$lockfile" "$docs_config" "$versions" "$metainfo" "$checker"; do
  [[ -f $file ]] || die "$file is missing; is this the ZapWell repository?"
done
[[ -d $notes_dir ]] || die "$notes_dir is missing; is this the ZapWell repository?"

check_only=false
version=
while (($#)); do
  case "$1" in
    --check) check_only=true ;;
    -h | --help)
      usage
      exit 0
      ;;
    -*)
      usage >&2
      exit 2
      ;;
    *)
      [[ -z $version ]] || {
        usage >&2
        exit 2
      }
      version=$1
      ;;
  esac
  shift
done

if $check_only; then
  [[ -z $version ]] || die "--check reads the repository as it is and takes no version"
  exec python3 "$checker"
fi
[[ -n $version ]] || {
  usage >&2
  exit 2
}

current=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$manifest" | head -n 1)
[[ -n $current ]] || die "$manifest has no package version line"

# The checker owns what a release version is, so the bump and --check cannot
# disagree about it, and the bump must move forward: a downgrade, or a
# prerelease of a version already released, would leave the site and the
# Flatpak listing naming a newer release than the package. Build metadata is
# refused with the rest; no release here uses it.
check_release() { # check_release CURRENT VERSION
  python3 - "$1" "$2" "$checker" <<'PY'
import importlib.util
import sys

sys.dont_write_bytecode = True
current, version, path = sys.argv[1], sys.argv[2], sys.argv[3]
spec = importlib.util.spec_from_file_location("check_version", path)
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)

after = checker.release_order(version)
before = checker.release_order(current)
if after is None:
    sys.exit(f"error: {version} is not X.Y.Z or X.Y.Z-<prerelease>")
if before is None:
    sys.exit(f"error: {current} in Cargo.toml is not X.Y.Z or X.Y.Z-<prerelease>")
if after <= before:
    sys.exit(f"error: refusing to go from {current} to {version}; a bump must name a newer release")
PY
}
check_release "$current" "$version"

if [[ -n $(git status --porcelain) ]]; then
  echo "error: the working tree is not clean; commit or stash the changes first" >&2
  git status --short >&2
  exit 1
fi

today=$(date -u +%Y-%m-%d)
notes="$notes_dir/v$version.md"
release_url="https://github.com/wendellalves23/zapwell/releases/tag/v$version"

started=false
created_note=false
scratch=
rollback() {
  local status=$?
  if ((status != 0)) && $started; then
    echo "rolling back the partial bump" >&2
    if ! git restore -- "$manifest" "$lockfile" "$docs_config" "$versions" "$metainfo"; then
      echo "warning: could not restore every edited file; check git status" >&2
    fi
    if $created_note && [[ -f $notes ]]; then
      rm -f -- "$notes" || echo "warning: could not remove the partial $notes" >&2
    fi
  fi
  if [[ -n $scratch ]]; then
    rm -f -- "$scratch"
  fi
}
trap rollback EXIT

# Replaces FILE with the output of an awk program, keeping its mode. The
# program exits non-zero when it found no line to rewrite, so a file whose
# layout changed stops the bump instead of being half edited.
edit_file() {
  local file=$1
  shift
  scratch=$(mktemp "$file.bump.XXXXXX")
  cp -p "$file" "$scratch"
  if ! awk "$@" "$file" >"$scratch"; then
    die "$file does not have the line this script updates"
  fi
  mv -f "$scratch" "$file"
  scratch=
}

started=true

edit_file "$manifest" -v v="$version" '
  !done && /^version = "/ {
    sub(/^version = "[^"]*"/, "version = \"" v "\"")
    done = 1
  }
  { print }
  END { exit done ? 0 : 1 }
'

edit_file "$docs_config" -v v="$version" '
  !done && /^zapwell_version:/ {
    print "zapwell_version: \"" v "\""
    done = 1
    next
  }
  { print }
  END { exit done ? 0 : 1 }
'

edit_file "$versions" -v v="$version" '
  /^current:/ {
    print "current: v" v
    got_current = 1
    next
  }
  /^  - id:/ && !got_item {
    print "  - id: v" v
    got_item = 1
    next
  }
  got_item && !got_title && /^    title:/ {
    print "    title: v" v
    got_title = 1
    next
  }
  { print }
  END { exit (got_current && got_item && got_title) ? 0 : 1 }
'

metainfo_newest=$(sed -n 's/^[[:space:]]*<release[^>]*version="\([^"]*\)".*/\1/p' "$metainfo" | head -n 1)
if [[ $metainfo_newest == "$version" ]]; then
  echo "note: $metainfo already lists $version as its newest release; leaving the entry alone"
elif grep -Fq "version=\"$version\"" "$metainfo"; then
  die "$metainfo lists $version below its newest release; move it to the first release entry"
else
  edit_file "$metainfo" -v v="$version" -v date="$today" -v url="$release_url" '
    { print }
    !done && /^  <releases>$/ {
      print "    <release version=\"" v "\" date=\"" date "\">"
      print "      <url>" url "</url>"
      print "    </release>"
      done = 1
    }
    END { exit done ? 0 : 1 }
  '
fi

echo "updating Cargo.lock with cargo check --offline"
if ! cargo check --offline --quiet; then
  die "cargo check --offline failed; run cargo fetch once if the registry cache is cold"
fi
locked=$(awk '
  /^name = "zapwell"$/ { found = 1; next }
  found && /^version = "/ {
    value = $0
    sub(/^version = "/, "", value)
    sub(/".*$/, "", value)
    print value
    exit
  }
' "$lockfile")
[[ -n $locked ]] || die "$lockfile has no zapwell package entry"
[[ $locked == "$version" ]] || die "$lockfile names $locked for zapwell, expected $version"

if [[ -f $notes ]]; then
  echo "note: $notes already exists; leaving it alone"
else
  created_note=true
  {
    printf 'ZapWell %s is TODO: say in one sentence what changes for people using it.\n\n' "$version"
    printf '<!-- Download links go here once the release assets exist:\n'
    printf 'https://github.com/wendellalves23/zapwell/releases/download/v%s/... -->\n\n' "$version"
    printf '## New\n\n- TODO\n\n## Fixed\n\n- TODO\n\n## Thanks\n\n'
    printf -- '- TODO: credit reporters and contributors, with issue and pull request numbers.\n'
  } >"$notes"
fi

python3 "$checker" || die "the version references still disagree"

echo
echo "ZapWell is now at $version, from $current."
cat <<EOF

Next:
  1. Complete $notes, following the last two releases.
  2. Run the checks listed in AGENTS.md.
  3. Commit the bump and the release notes to main.
  4. Push main, then tag v$version and push the tag.
  5. Wait for the release workflow, upload the screenshots, and check the site's download page.
EOF
