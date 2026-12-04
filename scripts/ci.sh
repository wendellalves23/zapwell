#!/usr/bin/env bash
# Run the checks this repository used to run on GitHub Actions.
#
# Usage: scripts/ci.sh [--quick]
#
#   --quick   skip the all-features suite and the dependency audit
#
# Environment:
#   JOBS=4          cargo build jobs
#   NICE=10         process priority
#   TEST_THREADS=1  test harness threads
#
# This covers Linux. Run the same script on macOS and Windows for their
# platform coverage.
set -euo pipefail

usage() {
  sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
}

root=$(git rev-parse --show-toplevel 2>/dev/null) || {
  echo "error: run this from a checkout of the repository" >&2
  exit 1
}
cd "$root"

quick=false
for argument in "$@"; do
  case "$argument" in
    --quick) quick=true ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $argument" >&2
      usage >&2
      exit 2
      ;;
  esac
done

jobs=${JOBS:-4}
priority=${NICE:-10}
threads=${TEST_THREADS:-1}
export CARGO_BUILD_JOBS=$jobs

use_nice=false
if command -v nice >/dev/null 2>&1; then
  use_nice=true
fi

run() {
  if $use_nice; then
    nice -n "$priority" "$@"
  else
    "$@"
  fi
}

step() {
  local name=$1
  shift
  echo
  echo "== $name"
  local started=$SECONDS
  run "$@"
  echo "   $((SECONDS - started))s"
}

skipped() {
  echo
  echo "== $1"
  echo "   skipped: $2"
}

echo "ZapWell local CI on $(uname -s) $(uname -m)"
echo "cargo jobs $jobs, test threads $threads, priority $priority"
if [[ $(uname -s) == Linux ]]; then
  echo "macOS and Windows are not covered here; run this script there too."
fi

step "Formatting" cargo fmt --all --check
step "Clippy (default features)" cargo clippy --locked --all-targets -- -D warnings
step "Tests (default features)" \
  cargo test --locked --all-targets -j "$jobs" -- --test-threads="$threads"
step "Rustdoc" \
  env RUSTDOCFLAGS='-D warnings' cargo doc --locked --all-features --no-deps -j "$jobs"

if $quick; then
  skipped "Clippy (all features)" "--quick"
  skipped "Tests (all features)" "--quick"
  skipped "Dependency advisories" "--quick"
else
  step "Clippy (all features)" \
    cargo clippy --locked --all-targets --all-features -- -D warnings
  step "Tests (all features)" \
    cargo test --locked --all-targets --all-features -j "$jobs" -- --test-threads="$threads"
  if cargo audit --version >/dev/null 2>&1; then
    step "Dependency advisories" cargo audit
  else
    skipped "Dependency advisories" \
      "cargo-audit is not installed; run: cargo install cargo-audit --version 0.22.2 --locked --no-default-features"
  fi
fi

if [[ $(uname -s) == Linux ]]; then
  step "Release asset scripts" packaging/test-release-assets.sh
else
  skipped "Release asset scripts" "Linux only"
fi

step "Version references" python3 .github/scripts/check-version.py
step "Dependency sources" python3 .github/scripts/check-dependency-sources.py
step "No review evidence" python3 .github/scripts/check-review-evidence.py
step "Pinned actions" python3 .github/scripts/check-action-pins.py
step "Policy check regressions" python3 .github/scripts/test-policy-checks.py
step "Whitespace" git diff --check

echo
echo "All local CI checks passed."
