# ZapWell's landing page

`site/` is the static landing page served at
[zapwell.systo.com.br](https://zapwell.systo.com.br). It is a hand-written HTML,
CSS and JavaScript site with no external requests. The deploy script fills the
one version placeholder from `Cargo.toml` and recomputes the JSON-LD CSP hash
before Cloudflare Pages publishes it; nothing else is generated.

The documentation site under `docs/` is separate. It is not published by this
site.

## Files

- `site/index.html`: the landing page, Portuguese by default with an English
  translation applied by `site/app.js`.
- `site/404.html`: the not-found page.
- `site/styles.css`, `site/app.js`: the page's only stylesheet and script.
- `site/_headers`: the security headers, the CSP and the cache rules.
- `site/_redirects`: short paths kept from the old site.
- `site/robots.txt`, `site/sitemap.xml`: crawling metadata.
- `site/assets/`: the logo, the app screenshots, the launch film, its poster
  and the social card. Everything is local.

The page makes no network requests beyond its own files. There are no cookies,
no analytics, no fonts from a CDN and no third-party scripts.

## Preview

The source has a `__ZAPWELL_VERSION__` placeholder, so a plain
`python3 -m http.server --directory site` shows it literally. Publish a
Cloudflare preview with `scripts/deploy-site.sh --preview` for the assembled
page, or serve a copy after replacing the placeholder with the `Cargo.toml`
version. The CSP is sent by Cloudflare in production, so a local server does
not exercise it. The security headers can be checked with `curl` after a
deployment.

## Media

The hero film is recorded from a clean 0.24 demo build, never from the working
tree. It combines the `launch` tour with the `whats-new-24` scheduling tour and
two Portuguese title cards. The demo window must use English, because the tours
look up their targets by their English labels. Build the release commit in a
separate worktree:

```sh
git worktree add --detach /tmp/zapwell-0.24 2ef1bc2
cd /tmp/zapwell-0.24
cargo build --locked --release --features demo
```

Record and render each tour. The `launch` tour is 41 seconds and the scheduling
tour is 11 seconds:

```sh
for script in launch whats-new-24; do
  LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 xvfb-run -a \
    ./target/release/zapwell --demo-tour --demo-tour-script "$script" \
    --demo-size 1280x800 --demo-tour-frames "/tmp/zapwell-$script-frames" \
    --demo-tour-events "/tmp/zapwell-$script.json"
  ffmpeg -framerate 30 -i "/tmp/zapwell-$script-frames/frame-%05d.png" \
    -c:v libx264 -crf 12 -pix_fmt yuv420p "/tmp/zapwell-$script-raw.mp4"
  python3 scripts/render-demo.py "/tmp/zapwell-$script-raw.mp4" \
    "/tmp/zapwell-$script.json" "/tmp/zapwell-$script-annotated.mp4"
done
```

The title cards are 1280x864 stills made with ImageMagick and the app logo,
encoded in H.264 at 30 fps like the tours. The first says **ZapWell 0.24** and
the second **Novo na 0.24, Mensagens agendadas**. Concatenate the title card,
the launch tour, the second card and the scheduling tour, then encode the web
file and take its poster:

```sh
cat > /tmp/zapwell-film.txt <<'EOF'
file '/tmp/zapwell-title.mp4'
file '/tmp/zapwell-launch-annotated.mp4'
file '/tmp/zapwell-whats-new-card.mp4'
file '/tmp/zapwell-whats-new-24-annotated.mp4'
EOF
ffmpeg -f concat -safe 0 -i /tmp/zapwell-film.txt -an -r 30 \
  -c:v libx264 -preset slow -crf 23 -pix_fmt yuv420p \
  -profile:v high -level 4.0 -movflags +faststart site/assets/zapwell-0.24.mp4
ffmpeg -ss 7.2 -i site/assets/zapwell-0.24.mp4 -frames:v 1 -q:v 2 \
  /tmp/zapwell-0.24-poster.jpg
magick /tmp/zapwell-0.24-poster.jpg -quality 82 \
  site/assets/zapwell-0.24-poster.webp
```

The finished film is about 56 seconds at 1280x864 including the caption band,
around 3 MB. The landing shows the poster and a play button; the video itself
is requested only after the person presses play, so the first load stays around
150 KB. The docs home follows the same rule. The screenshots come from the demo
pages in `docs/`:

```sh
magick docs/screenshot.png -resize '1280x>' -quality 82 \
  site/assets/screenshot-dark.webp
magick docs/screenshot-light.png -resize '1280x>' -quality 82 \
  site/assets/screenshot-light.webp
magick docs/screenshot-interactive-media.png -resize '1280x>' -quality 82 \
  site/assets/screenshot-interactive.webp
```

`site/assets/og-0.24.jpg` is a 1200x630 social card composed from the poster,
the logo and the Portuguese headline and subtitle.

## Deployment

The site is a Cloudflare Pages project named `zapwell` with the custom domain
`zapwell.systo.com.br`. The first deployment creates the project. The script
runs Wrangler in Docker, so Node does not need to be installed on the host:

```sh
export CLOUDFLARE_API_TOKEN=...   # never commit this value
scripts/deploy-site.sh
```

The token needs:

- Account > Cloudflare Pages > Edit, to create the project and deploy.
- Zone > DNS > Edit and Zone > Zone > Read, for the custom domain.

The token is read from the environment, passed to Wrangler inside the container
by name, and never written to the repository or printed. Do not put it in a
command line, a script or a file in the checkout.

`scripts/deploy-site.sh` reads the release version from `Cargo.toml`, replaces
`__ZAPWELL_VERSION__` in the build copy, recomputes the inline JSON-LD CSP hash
into that copy's `_headers`, and deploys the copy. The badge, the window title
and the structured data follow a release without editing the landing. The
`sha256-...` value in `site/_headers` covers the source placeholder; the deploy
still recomputes it for the substituted page.

After the first deployment, add the custom domain in the Pages project
(**Custom domains > Set up a domain**). Cloudflare creates the DNS record for
the zone. The zone already redirects HTTP to HTTPS, serves TLS 1.2 and newer,
and sends HSTS for six months with subdomains included. The page adds a
content security policy, no-sniff, no-framing, a strict referrer policy, a
permissions policy that disables the camera, microphone and location, and
long-lived caching for `assets/`.

Check the live headers and certificate:

```sh
curl -sI https://zapwell.systo.com.br/ | grep -i -E 'content-security|strict-transport|x-frame|x-content|referrer|permissions'
curl -sI https://zapwell.systo.com.br/assets/zapwell-0.24.mp4 | grep -i cache-control
```

## Documentation

The guides in `docs/` are published to a second Cloudflare Pages project,
`zapwell-docs`, at <https://docs.zapwell.systo.com.br>. The Jekyll `url` in
`docs/_config.yml` and `docs/CNAME` point to that subdomain. The docs home
uses the same 0.24 film and poster as the landing page.

```sh
export CLOUDFLARE_API_TOKEN=...   # never commit this value
scripts/deploy-docs.sh
```

The script builds the site with Jekyll in Docker, copies `docs/_headers` and
`docs/_redirects` into the output because Jekyll ignores underscore-prefixed
files, creates the Pages project if needed and deploys. The custom domain is
attached once in the Pages project; the zone's `docs.zapwell` CNAME points to
`zapwell-docs.pages.dev`.

The docs open in Portuguese: `docs/_redirects` sends `/` to `/pt-br/`. The
English home moved to `/en/`, and the full guides stay at their English paths,
linked from the Portuguese page. Keep the root redirect when the docs are
rebuilt; `scripts/deploy-docs.sh` installs it into `_site`.

The docs add basic security headers but no CSP, because the Jekyll theme uses
inline scripts and styles. The zone's HSTS and TLS settings apply. The docs
home film is 1280x864; the video and poster paths in `docs/index.md` match its
aspect ratio, and the film loads only when the person presses play.

The main landing's `/download/` still redirects to its download section. The
README, CONTRIBUTING, the issue template and the triage mapping now point to
the docs subdomain. The app's hardcoded guide links, such as the themes guide,
still point to the main domain and are a follow-up.
