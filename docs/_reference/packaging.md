---
title: Release packaging
description: Local release packaging and application-specific release definitions.
nav_order: 20
---

ZapWell keeps release asset definitions, nFPM configuration and native AUR
templates in `native-packages.yaml` and `packaging/`. Common automation comes
from the pinned [native-packages](https://github.com/crmne/native-packages)
gem, installed with `gem install native-packages --version 0.11.0`.

Releases are built and published by hand. GitHub Actions is disabled for this
repository, so no hosted runner builds, signs or publishes anything.
Run `scripts/ci.sh` before tagging, and the same script on macOS and Windows
when those assets are built. `packaging/linux/build-release.sh` builds the
Linux assets from a release binary and the speech model (the portable tarball,
DEB, RPM, AppImage and Flatpak bundle) and writes `linux-assets.txt`.
`packaging/sign-release-assets.sh` writes the final `checksums.txt` for the
selected asset set and signs it into `checksums.txt.sig`.
`packaging/verify-release-assets.sh --signed` checks the result without
rewriting it. macOS and Windows packages are built on their own machines with
native-packages. Upload `checksums.txt.sig` beside `checksums.txt` and publish
the release assets with `gh release create`; no hosted process pushes packages,
recipes or updates to a registry.

Native bundle contents, signing and installer settings remain application-specific.
See the repository's [maintainer packaging guide](https://github.com/wendellalves23/zapwell/blob/main/PACKAGING.md)
for commands and the shared tool's [platform coverage](https://github.com/crmne/native-packages/blob/main/docs/platforms.md)
for the boundaries.

macOS release builds use `native-packages.yaml` and
`packaging/macos/dmg.rb`. On the Mac that builds the release, the Apple
credentials described in `PACKAGING.md` enable Developer ID signing and
notarization; native-packages validates the ticket before recording checksums,
and `packaging/macos/verify.sh` checks the final DMG. Earlier downloads retain
their original signing status.
