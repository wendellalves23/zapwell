#!/usr/bin/env bash
# Publish the landing page in site/ to Cloudflare Pages.
#
# Usage: scripts/deploy-site.sh [--preview]
#
#   --preview   deploy a preview instead of production
#
# Environment:
#   CLOUDFLARE_API_TOKEN    required; never commit or print it
#   CLOUDFLARE_ACCOUNT_ID   optional; defaults to the project owner's account
#   CLOUDFLARE_PAGES_PROJECT  optional; defaults to zapwell
#   WRANGLER_VERSION        optional; defaults to 4.171.0
#
# The token needs Account > Cloudflare Pages > Edit. Zone > DNS > Edit and
# Zone > Zone > Read are needed for the custom domain step.
set -euo pipefail

usage() {
  sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'
}

root=$(git rev-parse --show-toplevel 2>/dev/null) || {
  echo "error: run this from a checkout of the repository" >&2
  exit 1
}
cd "$root"

preview=false
for argument in "$@"; do
  case "$argument" in
    --preview) preview=true ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown argument: $argument" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ -z "${CLOUDFLARE_API_TOKEN:-}" ]]; then
  echo "error: set CLOUDFLARE_API_TOKEN in the environment" >&2
  exit 1
fi

account=${CLOUDFLARE_ACCOUNT_ID:-72172f6ce489fb46b45228b27993cb34}
project=${CLOUDFLARE_PAGES_PROJECT:-zapwell}
branch=main
$preview && branch=preview

site="$root/site"
required=(
  index.html
  404.html
  styles.css
  app.js
  _headers
  _redirects
  robots.txt
  sitemap.xml
  assets/zapwell-0.24.mp4
  assets/zapwell-0.24-poster.webp
  assets/og-0.24.jpg
  assets/logo.svg
  assets/favicon.svg
  assets/apple-touch-icon.png
  assets/screenshot-dark.webp
  assets/screenshot-light.webp
  assets/screenshot-interactive.webp
)
for file in "${required[@]}"; do
  [[ -f "$site/$file" ]] || {
    echo "error: missing site/$file" >&2
    exit 1
  }
done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] || {
  echo "error: Cargo.toml has no release version" >&2
  exit 1
}

# The source page carries a version placeholder. Build a copy with the
# Cargo.toml version before hashing, so a release never needs a manual edit
# to the badge, the structured data or the CSP.
build="$root/target/site-deploy"
rm -rf "$build"
mkdir -p "$build"
cp -a "$site/." "$build/"
trap 'rm -rf "$build"' EXIT

# The page has one inline script: the JSON-LD block. Its hash belongs in the
# CSP in _headers. The hash below covers the substituted JSON-LD, not the
# placeholder in the source.
python3 - "$build" "$version" <<'PY'
import base64
import hashlib
import pathlib
import re
import sys

build = pathlib.Path(sys.argv[1])
version = sys.argv[2]
index = build / "index.html"
html = index.read_text(encoding="utf-8")
html = html.replace("__ZAPWELL_VERSION__", version)
index.write_text(html, encoding="utf-8")
blocks = re.findall(r'<script type="application/ld\+json">(.*?)</script>', html, re.S)
if len(blocks) != 1:
    sys.exit("error: index.html must contain exactly one inline JSON-LD block")
digest = base64.b64encode(hashlib.sha256(blocks[0].encode("utf-8")).digest()).decode()
expected = f"sha256-{digest}"
headers_path = build / "_headers"
headers = headers_path.read_text(encoding="utf-8")
headers, replacements = re.subn(r"sha256-[A-Za-z0-9+/=]+", expected, headers, count=1)
if replacements != 1:
    sys.exit("error: site/_headers must contain one inline-script CSP hash")
headers_path.write_text(headers, encoding="utf-8")
others = re.findall(r'<script(?![^>]*\bsrc=)[^>]*>', html)
if len(others) != 1:
    sys.exit("error: every inline script needs its own CSP hash")
print(f"CSP hash ok: {expected}")
PY

command -v docker >/dev/null || {
  echo "error: docker is required to run Wrangler" >&2
  exit 1
}

# Create the Pages project once. The request keeps the token in the
# environment, never in the command line.
docker run --rm \
  -e CLOUDFLARE_API_TOKEN \
  -e CLOUDFLARE_ACCOUNT_ID="$account" \
  -e CLOUDFLARE_PAGES_PROJECT="$project" \
  -w /tmp \
  node:22-slim \
  node --input-type=module -e '
    const token = process.env.CLOUDFLARE_API_TOKEN;
    const account = process.env.CLOUDFLARE_ACCOUNT_ID;
    const project = process.env.CLOUDFLARE_PAGES_PROJECT;
    const base = `https://api.cloudflare.com/client/v4/accounts/${account}/pages/projects`;
    const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" };
    let response = await fetch(`${base}/${project}`, { headers });
    if (response.status === 404) {
      response = await fetch(base, {
        method: "POST",
        headers,
        body: JSON.stringify({ name: project, production_branch: "main" }),
      });
      if (!response.ok) {
        throw new Error(`could not create project: ${response.status} ${await response.text()}`);
      }
      console.log(`created Cloudflare Pages project ${project}`);
    } else if (!response.ok) {
      throw new Error(`could not read project: ${response.status} ${await response.text()}`);
    } else {
      console.log(`Cloudflare Pages project ${project} exists`);
    }
  '

commit=$(git rev-parse --short HEAD)
wrangler=${WRANGLER_VERSION:-4.171.0}

echo "Deploying site build $version to $project ($branch) ..."
docker run --rm \
  -e CLOUDFLARE_API_TOKEN \
  -e CLOUDFLARE_ACCOUNT_ID="$account" \
  -e CI=true \
  -e HOME=/tmp \
  -v "$build:/site:ro" \
  -w /tmp \
  node:22-slim \
  npx --yes "wrangler@$wrangler" pages deploy /site \
    --project-name "$project" \
    --branch "$branch" \
    --commit-hash "$commit" \
    --commit-dirty=true

echo
echo "Deployed. Attach or check the custom domain at:"
echo "  https://dash.cloudflare.com/$account/pages/view/$project"
