# Packaging

ZapWell is a standalone, private project. Its releases publish build outputs as
GitHub release assets, installed by hand; nothing in this repository pushes to
AUR, Homebrew, winget or another public registry.

[`native-packages.yaml`](native-packages.yaml) remains the shared configuration
for the Windows MSI and the macOS DMG, and the source of the AUR and Homebrew
recipes; the winget manifests stay under `packaging/winget/`. Linux release packages are built by
[`packaging/linux/build-packages.sh`](packaging/linux/build-packages.sh) from
the portable tarball, without native-packages and without a published release
to download from. Application assets and native recipes stay in `packaging/`.

Version 0.13.0 introduces the ZapWell name and `zapwell` binary. Its AUR recipes
provide and replace the corresponding FastsApp packages. The GitHub repository is
`wendellalves23/zapwell`, so source archives extract into `zapwell-VERSION`. Use the
configuration from the matching tag to rebuild an older FastsApp release.
Existing release files keep their original names.

The commands below rebuild packages with the shared CLI from a local checkout.
They are useful for the Windows and macOS artifacts and for a future public
release; the private release workflow does not call them for Linux packages.

```sh
gem install native-packages --version 0.11.0
native-packages validate
native-packages doctor --target linux-amd64 --target linux-arm64
```

Local use also requires nFPM 2.47.0, `bsdtar`, `readelf` and, for the AppImage,
`mksquashfs` (squashfs-tools); AUR generation needs `makepkg` or Docker. CI
installs its tooling. To package local release archives, put every configured
input and recipe asset under `dist/`, then run
`native-packages build --version 1.2.3 --target linux-amd64 --target linux-arm64`.
Outputs go to `dist/packages/1.2.3`; use `--output` for a fresh destination when
rebuilding. This is separate from the release workflow's Linux packages below.

Stable tags build the binaries, the Windows and macOS packages, the Flatpak
bundle and the Linux DEB, RPM and AppImage packages, then publish all of them
with one `checksums.txt`. The release workflow does not call
`.github/workflows/packaging.yml`, so it does not publish packages, recipes or
updates to any registry. The reusable workflow stays in the repository for
public projects.

Review or publish an existing native-packages build with the same installed CLI
when a public release needs it:

```sh
native-packages publish --from dist/packages/1.2.3 --to github
native-packages repositories
native-packages status --offline
```

For applications with configured AUR or Homebrew destinations, stage the
recipes with `native-packages stage TARGET dist/packages/1.2.3/recipes`,
inspect `native-packages diff TARGET`, run native package validation, and
publish with `native-packages publish TARGET`. These destinations use ignored
managed Git clones, recorded in this application's YAML configuration.
AUR automation needs `PUBLISH_AUR=true`, `AUR_SSH_KEY` and `AUR_KNOWN_HOSTS`;
Homebrew automation needs `PUBLISH_HOMEBREW=true` and
`HOMEBREW_TAP_GITHUB_TOKEN`. This private repository enables none of them.

The native macOS configuration, Windows and Flatpak build steps remain responsible
for their native artifacts. Additional nFPM formats require suitable platform
inputs and dependencies; adding a format does not port the application.
See the [shared CLI documentation](https://github.com/crmne/native-packages/tree/v0.11.0)
for commands and supported formats.

To upgrade the tool, change `tool.version` in `native-packages.yaml`, the matching immutable workflow reference, and any release-job gem installation
pin together. Applications need no packaging Gemfile, lockfile or Ruby wrapper.

## Automatic macOS notarization

`packaging/macos/entitlements.plist` grants microphone access under the hardened
runtime, and `Info.plist` supplies the permission prompt. `bundle.sh` embeds the
entitlement in its initial signature so native-packages preserves it when signing
with Developer ID. After notarization, `verify.sh` mounts the final DMG and checks
its ticket, Gatekeeper acceptance, both architectures, and microphone metadata.

The macOS release job builds the app first, then uses
`native-packages.yaml` and `packaging/macos/dmg.rb` to package it.
The shared gem signs its owned input copy, notarizes the DMG, staples and validates
Apple's ticket, and only then records final checksums. Configure these repository
secrets, which the job exposes as environment variables:

- `APPLE_CERTIFICATE_P12`: base64 PKCS#12 Developer ID Application certificate and private key.
- `APPLE_CERTIFICATE_PASSWORD`: the export password.
- `APPLE_SIGNING_IDENTITY`: exact `Developer ID Application: Name (TEAMID)` identity.
- `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD`: Apple email, Team ID and app-specific password.

A complete set enables notarization automatically. An incomplete set fails;
no values retain local builds without Developer ID signing. Application inputs
and the user's normal keychains remain unchanged. See the shared
[Apple setup and phase contract](https://github.com/crmne/native-packages/blob/v0.11.0/docs/apple-notarization.md).

After preparing `dist/macos-input` on a Mac, test packaging without publishing:

```sh
native-packages build \
  --version 1.2.3 --target macos-universal --defer-recipes --output dist/macos-packages-test
```

Secret configuration applies to future builds. Existing published DMGs retain
their original signatures; this setup does not replace release assets.

## Linux release packages

The release workflow builds the Linux packages in Debian 12 with
`packaging/linux/build-packages.sh` from the same portable tarball the release
publishes. The binary needs glibc 2.36 or newer, so the packages install on
Debian 12, Ubuntu 22.10, Fedora 37 and newer. Ubuntu 22.04 is not supported:
its libpipewire is older than the 0.3.53 fastframe-audio's PipeWire output
builds against. DEB and RPM declare runtime-loaded Wayland, X11 and EGL
libraries as well as ALSA (`libasound2t64 | libasound2`, the package's name
before and after the 64-bit time transition) and libpipewire
(`libpipewire-0.3-0t64 | libpipewire-0.3-0`). Sound goes to PipeWire or
PulseAudio directly, so ALSA's PulseAudio plugin is not needed.

For each architecture the script writes:

- `zapwell_X.Y.Z_amd64.deb` and `zapwell_X.Y.Z_arm64.deb`;
- `zapwell-X.Y.Z-1.x86_64.rpm` and `zapwell-X.Y.Z-1.aarch64.rpm`;
- `zapwell-X.Y.Z-x86_64.AppImage` and `zapwell-X.Y.Z-aarch64.AppImage`.

Each package installs the binary, desktop entry, icon, Omarchy theme helper and
the bundled speech model. They deliberately omit `zapwell-portable.txt`, so the
app treats them as package-managed copies. The script uses `dpkg-deb` and
`rpmbuild`, downloads appimagetool 1.9.1 and the type-2 runtime at pinned
versions, checks their SHA-256 values, and extracts the static tool, so the
build needs neither FUSE nor squashfs-tools. It writes no AppImage update
information.

Build locally in Debian 12, or on a system with `dpkg-deb`, `rpmbuild`, `curl`
and coreutils:

```sh
packaging/linux/build-packages.sh \
  zapwell-v1.2.3-x86_64-unknown-linux-gnu.tar.gz dist/packages
```

The tarball name supplies the version and architecture. Prerelease hyphens
become tildes in DEB and RPM versions, so `v1.2.3-rc.1` sorts before `v1.2.3`.
`packaging/linux/test-packages.sh` builds a synthetic tarball and checks all
three formats without compiling. `packaging/verify-release-assets.sh` checks the
expected asset names and writes `checksums.txt` before the GitHub release is
published.

`packaging/test-install.sh` installs and removes the packages in clean Ubuntu,
Debian, Fedora and openSUSE containers. It accepts native-packages output or
the release workflow's flat package directory; the `linux-install` job runs it
against each release before publishing.

## Windows installer

Windows releases ship the portable zip and a per-user Windows Installer
package, `zapwell-vX.Y.Z-<target>.msi`, built by native-packages from
`packaging/windows/zapwell.wxs` (`packaging/windows/msi.rb`). Releases up to
0.20.1 also shipped an Inno Setup program (`-setup.exe`); it is gone, because
the package is the one winget's manifests install, and the one signed and tested.

The package takes over a copy the Inno Setup program installed: it installs
into that folder, removes Inno's uninstaller and its Settings > Apps entry, and
leaves the user's data (session, archive, settings) alone, as they live
outside the program folder. ZapWell 0.20.0 and later update to the package by
themselves (the updater prefers the `.msi`). Older versions look for a
`-setup.exe` that new releases no longer have, so they stop finding updates;
their users download the `.msi` once (`docs/_guide/download.md` says so).
`packaging/windows/zapwell.iss` stays only so `test-installer.ps1` can make an
Inno install for the package to take over.

## Windows signing

Tag releases sign `zapwell.exe` and the MSI with Azure Artifact Signing, as
**PlentyLabs UG (haftungsbeschränkt) & Co. KG**, through native-packages:
`windows.signing` in `native-packages.yaml` turns it on,
`native-packages sign-windows` signs `zapwell.exe` before the zip and the MSI
pack it, and `native-packages build` signs the MSI before recording its
checksum. Each
signature is SHA-256 Authenticode with Microsoft's RFC 3161 timestamp, checked
to be `Valid` and PlentyLabs' before anything is attested or uploaded (see
native-packages'
[Windows code signing](https://github.com/crmne/native-packages/blob/v0.11.0/docs/_guides/windows-signing.md)).
The account, `plentylabs` in West Europe,
is shared by Carmine's Windows apps and managed in `crmne/terraform`
(`azure/signing.tf`, its README's "Code signing").

No secret is involved. The Windows build jobs run in this repository's
`windows-signing` environment, which deploys only from `v*` tags, and sign in
through GitHub's OIDC token as the Entra app `GitHub zapwell Windows signing`.
That app trusts only `repo:wendellalves23@72266731/zapwell@1477324834:environment:windows-signing` (GitHub's immutable subject, with the owner's and repository's ids) and holds
the "Artifact Signing Certificate Profile Signer" role on the account. The
environment's variables, none of them secret, are `AZURE_CLIENT_ID`,
`AZURE_TENANT_ID`, `AZURE_SUBSCRIPTION_ID`, `AZURE_SIGNING_ENDPOINT`,
`AZURE_SIGNING_ACCOUNT` and `AZURE_SIGNING_PROFILE`.

`AZURE_SIGNING_PROFILE` names the Public Trust certificate profile
`plentylabs`, created once PlentyLabs' identity validation completed
(2026-10-26), so every tag release signs. Without the environment's signing
variables releases build unsigned; with only some of them, the Windows build
fails rather than ship unsigned.

A signature doesn't silence SmartScreen at once: reputation builds as people
download releases signed by the same publisher, so keep signing every release
with this identity.

## Flatpak

`packaging/flatpak/app.zapwell.ZapWell.yml` builds from source, with offline Cargo
sources generated from the selected revision's lockfile. The adjacent bundle
manifest reuses the Linux release binary, as in Spotifast. Both grant Wayland/X11,
GPU, audio, network, keyring and tray access; attachments chosen by the user use
portals. No home-directory permission is granted. `--persist=.local/state` keeps
the archive and session on Flatpak versions without `XDG_STATE_HOME`.

Generate a pinned Flathub checkout (Python needs `aiohttp`, `tomlkit` and `PyYAML`):

```sh
packaging/flatpak/flathub.sh vX.Y.Z /path/to/flathub-checkout
flatpak-builder --user --install --force-clean build-dir /path/to/flathub-checkout/app.zapwell.ZapWell.yml
```

Flathub submission/review is a separate publication step; the manifest alone does
not make ZapWell available in Flathub. A maintainer must submit it manually:
[Flathub's requirements](https://docs.flathub.org/docs/for-app-authors/requirements#generative-ai-policy)
prohibit AI agents from submitting or writing submission interactions and require
disclosure of generated material. Review the manifests and these changes before
submitting. The manifests use the current Freedesktop 26.08 runtime; the CI builder
container is 25.08 and installs the runtime and SDK named by the manifest. The GitHub release job includes the bundle
in `checksums.txt`. No existing release files are replaced by this change.

## Fedora COPR and openSUSE OBS

These are public distribution channels and are not used by this private
repository: neither service can read the private source or release assets.
They remain documented for a future public release. The `packaging/rpm/zapwell.spec`
file builds ZapWell from its release source for the
[paolino/zapwell](https://copr.fedorainfracloud.org/coprs/paolino/zapwell/) COPR
and the `home:paolino` OBS project. Fill in `@VERSION@` and `@DATE@` (in RPM
changelog form, such as `Tue Nov 03 2026`), then build a source RPM and submit
it. Cargo fetches the locked dependencies during the build, so the COPR project
has network access turned on for builds. Fedora 44 and newer ship a new enough
Rust. Submissions are a manual maintainer step that needs a COPR API token:
`~/.config/copr`, also in 1Password as "Fedora COPR API". It lasts 180 days
from the COPR API page; the current one expires on 2026-12-03. `copr-cli` is
not packaged for Arch, so run it from a Fedora container with the config
mounted read-only.

```sh
sed -e "s/@VERSION@/X.Y.Z/g" -e "s/@DATE@/$(LC_ALL=C date '+%a %b %d %Y')/" \
  packaging/rpm/zapwell.spec > zapwell.spec
spectool -g -R zapwell.spec && rpmbuild -bs zapwell.spec
copr-cli build paolino/zapwell ~/rpmbuild/SRPMS/zapwell-X.Y.Z-1.*.src.rpm
```

## winget

This is a public distribution channel and is not used by this private
repository. The MSI is published as a release asset only. The manifests remain
documented for a future public release.

`packaging/winget/` holds the manifests for the `wendellalves23.ZapWell` package in
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs). They install
the per-user MSI of each stable release, which also takes over a copy installed
by the Inno Setup installer; its fixed UpgradeCode tells winget which installed
program is ZapWell. v0.19.0 and earlier ship no MSI, so the first winget
version is the first release that does.

Submission is a manual step for the maintainer, after the release's assets and
`checksums.txt` exist. Nothing in CI submits it. Write the manifests from the
published release, then validate and submit them from a fork of winget-pkgs:

```sh
python3 packaging/winget/manifests.py vX.Y.Z /path/to/winget-pkgs
winget validate --manifest /path/to/winget-pkgs/manifests/c/crmne/ZapWell/X.Y.Z
winget install --manifest /path/to/winget-pkgs/manifests/c/crmne/ZapWell/X.Y.Z
```

Commit only that version's directory and open a pull request to
`microsoft/winget-pkgs` (or use `wingetcreate submit` on the directory). Its
validation installs the package and records anything else it needs. Later
releases can reuse the same command or `wingetcreate update wendellalves23.ZapWell`;
change the templates here when the description or installers change, so the
next submission keeps them.
