#!/usr/bin/env bash
# Build the Jekyll documentation and publish docs/_site to Cloudflare Pages.
#
# Usage: scripts/deploy-docs.sh [--preview]
#
#   --preview   deploy a preview instead of production
#
# Environment:
#   CLOUDFLARE_API_TOKEN      required; never commit or print it
#   CLOUDFLARE_ACCOUNT_ID     optional; defaults to the project owner's account
#   CLOUDFLARE_PAGES_PROJECT  optional; defaults to zapwell-docs
#   WRANGLER_VERSION          optional; defaults to 4.171.0
#
# The token needs Account > Cloudflare Pages > Edit. Zone > DNS > Edit and
# Zone > Zone > Read are needed for the docs custom domain step.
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
project=${CLOUDFLARE_PAGES_PROJECT:-zapwell-docs}
branch=main
$preview && branch=preview

command -v docker >/dev/null || {
  echo "error: docker is required for the Jekyll build and Wrangler" >&2
  exit 1
}

cache=${DOCS_BUNDLE_CACHE:-$root/.cache/zapwell-docs-bundle}
mkdir -p "$cache"

echo "Building docs/ with Jekyll"
docker run --rm --user "$(id -u):$(id -g)" \
  -e HOME=/tmp -e BUNDLE_PATH=/tmp/bundle -e JEKYLL_ENV=production \
  -v "$root/docs:/srv/jekyll" \
  -v "$cache:/tmp/bundle" \
  -w /srv/jekyll \
  ruby:3.4 \
  bash -c "gem install bundler --no-document >/dev/null && bundle install >/dev/null && bundle exec jekyll build"

[[ -f docs/_site/pt-br/index.html && -f docs/_site/en/index.html ]] || {
  echo "error: Jekyll did not produce the Portuguese and English docs homes" >&2
  exit 1
}

# Jekyll ignores underscore-prefixed files, so the Pages configuration is
# copied into the output after the build. The root redirect opens the
# Portuguese page first; the full guides remain English.
install -m644 docs/_headers docs/_site/_headers
install -m644 docs/_redirects docs/_site/_redirects

commit=$(git rev-parse --short HEAD)
wrangler=${WRANGLER_VERSION:-4.171.0}

# Create the Pages project once. The token stays in the environment.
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

echo "Deploying docs/_site to $project ($branch) ..."
docker run --rm \
  -e CLOUDFLARE_API_TOKEN \
  -e CLOUDFLARE_ACCOUNT_ID="$account" \
  -e CI=true \
  -e HOME=/tmp \
  -v "$root/docs/_site:/site:ro" \
  -w /tmp \
  node:22-slim \
  npx --yes "wrangler@$wrangler" pages deploy /site \
    --project-name "$project" \
    --branch "$branch" \
    --commit-hash "$commit" \
    --commit-dirty=true

echo
echo "Deployed. Attach or check the docs custom domain at:"
echo "  https://dash.cloudflare.com/$account/pages/view/$project"
