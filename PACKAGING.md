# Packaging

ZapWell is a standalone project. Its releases are built on the
maintainer's machines and published by hand as GitHub release assets, which
users install by hand; nothing in this repository pushes to AUR, Homebrew,
winget or another public registry.

[`native-packages.yaml`](native-packages.yaml) remains the shared configuration
for the Windows MSI and the macOS DMG, and the source of the AUR and Homebrew
recipes; the winget manifests stay under `packaging/winget/`. Linux release
assets are built by
[`packaging/linux/build-release.sh`](packaging/linux/build-release.sh) from a
release binary, without native-packages and without a published release to
download from. Application assets and native recipes stay in `packaging/`.

Version 0.13.0 introduces the ZapWell name and `zapwell` binary. Its AUR recipes
provide and replace the corresponding FastsApp packages. The GitHub repository is
`wendellalves23/zapwell`, so source archives extract into `zapwell-VERSION`. Use the
configuration from the matching tag to rebuild an older FastsApp release.
Existing release files keep their original names.

The commands below rebuild packages with the shared CLI from a local checkout.
They are useful for the Windows and macOS artifacts and for a future public
release; Linux release assets do not use them.

```sh
gem install native-packages --version 0.11.0
native-packages validate
native-packages doctor --target linux-amd64 --target linux-arm64
```

Local use also requires nFPM 2.47.0, `bsdtar`, `readelf` and, for the AppImage,
`mksquashfs` (squashfs-tools); AUR generation needs `makepkg` or Docker.
Install them on the machine that builds the packages. To package local release
archives, put every configured input and recipe asset under `dist/`, then run
`native-packages build --version 1.2.3 --target linux-amd64 --target linux-arm64`.
Outputs go to `dist/packages/1.2.3`; use `--output` for a fresh destination when
rebuilding. This is separate from the Linux release assets below, which
`build-release.sh` builds without native-packages.

Releases are built and published by hand, not by a workflow. For Linux, build
the binary in Debian 12 so glibc 2.36 is the floor, then run
`packaging/linux/build-release.sh`; it writes the portable tarball, DEB, RPM,
AppImage and Flatpak bundle, plus `dist/linux-assets.txt`. Build the Windows and
macOS packages on their own machines with native-packages. A Linux x86_64
release signs and verifies with that list:

```sh
packaging/sign-release-assets.sh dist vX.Y.Z --assets dist/linux-assets.txt
packaging/verify-release-assets.sh --signed dist vX.Y.Z --assets dist/linux-assets.txt
```

For a release that also includes aarch64, macOS and Windows assets, merge them
into the same flat `dist/`, remove `dist/linux-assets.txt`, and use `--all`
instead of `--assets`:

```sh
packaging/sign-release-assets.sh dist vX.Y.Z --all
packaging/verify-release-assets.sh --signed dist vX.Y.Z --all
```

`sign-release-assets.sh` calls the unsigned verifier first, writes
`checksums.txt` over the selected assets, and signs its exact bytes into
`checksums.txt.sig`. It signs the final merged manifest, never a Linux-only
intermediate. The asset list is an input: it is not listed in `checksums.txt`
and must not be uploaded. Publish with `gh release create`, uploading
`checksums.txt` and `checksums.txt.sig` beside every package. Do not edit
`checksums.txt` after signing. No hosted process publishes packages, recipes or
updates to a registry. The workflow files stay in the repository as reference;
this repository has GitHub Actions disabled, so none of them runs.

Review or publish an existing native-packages build with the same installed CLI
when a future public release needs it:

```sh
native-packages publish --from dist/packages/1.2.3 --to github
native-packages repositories
native-packages status --offline
```

For applications with configured AUR or Homebrew destinations, stage the
recipes with `native-packages stage TARGET dist/packages/1.2.3/recipes`,
inspect `native-packages diff TARGET`, run native package validation, and
publish with `native-packages publish TARGET`, from the maintainer's machine,
or update the recipes from the templates in `packaging/arch/` by hand. These
destinations use ignored managed Git clones, recorded in this application's
YAML configuration. The `PUBLISH_AUR` and `PUBLISH_HOMEBREW` variables and
their tokens are for hosted automation; they are not used here.

The native macOS configuration, Windows and Flatpak build steps remain responsible
for their native artifacts. Additional nFPM formats require suitable platform
inputs and dependencies; adding a format does not port the application.
See the [shared CLI documentation](https://github.com/crmne/native-packages/tree/v0.11.0)
for commands and supported formats.

To upgrade the tool, change `tool.version` in `native-packages.yaml` and the
`gem install` version in this guide together. Applications need no packaging
Gemfile, lockfile or Ruby wrapper.

## Automatic macOS notarization

`packaging/macos/entitlements.plist` grants microphone access under the hardened
runtime, and `Info.plist` supplies the permission prompt. `bundle.sh` embeds the
entitlement in its initial signature so native-packages preserves it when signing
with Developer ID. After notarization, `verify.sh` mounts the final DMG and checks
its ticket, Gatekeeper acceptance, both architectures, and microphone metadata.

On the Mac that builds the release, build the app first, then use
`native-packages.yaml` and `packaging/macos/dmg.rb` to package it.
The shared gem signs its owned input copy, notarizes the DMG, staples and validates
Apple's ticket, and only then records final checksums. Set these environment
variables on that machine:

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

Credential changes apply to future builds. Existing published DMGs retain
their original signatures; this setup does not replace release assets.

## Linux release packages

`packaging/linux/build-release.sh` builds the Linux release assets on the
maintainer's machine from a release binary and the speech model. It writes the
portable tarball, calls `packaging/linux/build-packages.sh` for the DEB, RPM
and AppImage from that tarball, and builds the Flatpak bundle. Build the binary
in Debian 12 so glibc 2.36 is the floor, and fetch the model with
`packaging/fetch-whisper-model.sh --dest model`; the script checks the model's
size and SHA-256. Set `BINARY` when the binary is not
`target/release/zapwell`.

Build that binary in Debian 12 with the development packages the CI container
installs: `build-essential`, `pkg-config`, `cmake`, `perl`, `clang`,
`libclang-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libgl1-mesa-dev`,
`libasound2-dev`, `libpipewire-0.3-dev` and `libdbus-1-dev`. The root
`Dockerfile` is that environment. Build in a target directory of its own so
the container never reuses host output:

```sh
docker build -t zapwell-build .
docker run --rm -v "$PWD":/src -w /src \
  -e CARGO_TARGET_DIR=target/debian-12 zapwell-build cargo build --release --locked
```

The binary is `target/debian-12/release/zapwell`; pass it as `BINARY` to
`build-release.sh`.

The binary needs glibc 2.36 or newer, so the packages install on Debian 12,
Ubuntu 22.10, Fedora 37 and newer. Ubuntu 22.04 is not supported: its
libpipewire is older than the 0.3.53 fastframe-audio's PipeWire output builds
against. DEB and RPM declare the Wayland, X11 and EGL libraries the app loads
at runtime, as well as ALSA (`libasound2t64 | libasound2`, the package's name
before and after the 64-bit time transition), libpipewire
(`libpipewire-0.3-0t64 | libpipewire-0.3-0`) and libdbus (`libdbus-1-3`; the
RPM requires `libdbus-1.so.3()(64bit)`, which Fedora's `dbus-libs` provides).
Sound goes to PipeWire or PulseAudio directly, so ALSA's PulseAudio plugin is
not needed. libdbus is linked, not loaded later: screen sharing's `scap` crate
reaches the XDG ScreenCast portal through the `dbus` crate, whose
`libdbus-sys` build script finds `dbus-1` with pkg-config and links the system
library.

Screen sharing uses the same PipeWire Rust bindings as fastframe: the pinned
`scap` fork runs on the `pipewire` 0.10 line, so there is no second copy and no
second bindgen pass. It connects to the default PipeWire server rather than the
fd the portal's `OpenPipeWireRemote` returns, so the Flatpak grants that socket.
`libpipewire-0.3-dev` (or Fedora's `pipewire-devel`, Arch's `pipewire`) covers
the headers, and the binary links one `libpipewire-0.3.so.0`.

On the architecture it runs on, the script writes that architecture's package
names and a `linux-assets.txt` list:

- `zapwell-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz` or
  `zapwell-vX.Y.Z-aarch64-unknown-linux-gnu.tar.gz`;
- `zapwell_X.Y.Z_amd64.deb` or `zapwell_X.Y.Z_arm64.deb`;
- `zapwell-X.Y.Z-1.x86_64.rpm` or `zapwell-X.Y.Z-1.aarch64.rpm`;
- `zapwell-X.Y.Z-x86_64.AppImage` or `zapwell-X.Y.Z-aarch64.AppImage`;
- `zapwell-vX.Y.Z-x86_64.flatpak` or `zapwell-vX.Y.Z-aarch64.flatpak`.

Each package installs the binary, desktop entry, icon, Omarchy theme helper and
the bundled speech model. They deliberately omit `zapwell-portable.txt`, so the
app treats them as package-managed copies. `build-packages.sh` uses `dpkg-deb`
and `rpmbuild`, downloads appimagetool 1.9.1 and the type-2 runtime at pinned
versions, checks their SHA-256 values, and extracts the static tool, so the
build needs neither FUSE nor squashfs-tools. It writes no AppImage update
information.

From the checkout, with the binary and model in place, build every asset:

```sh
packaging/linux/build-release.sh
```

It needs `dpkg-deb`, `rpmbuild`, `curl`, `flatpak` and `flatpak-builder`;
`--no-flatpak` builds only the tarball, DEB, RPM and AppImage. The lower-level
package step needs Debian 12, or a system with `dpkg-deb`, `rpmbuild`, `curl`
and coreutils:

```sh
packaging/linux/build-packages.sh \
  zapwell-v1.2.3-x86_64-unknown-linux-gnu.tar.gz dist/packages
```

The tarball name supplies the version and architecture. Prerelease hyphens
become tildes in DEB and RPM versions, so `v1.2.3-rc.1` sorts before `v1.2.3`.
`packaging/linux/test-packages.sh` builds a synthetic tarball and checks all
three formats without compiling. `build-release.sh` writes `linux-assets.txt`
with the five Linux asset names (four with `--no-flatpak`). After every
platform's assets are merged, `packaging/sign-release-assets.sh` writes
`checksums.txt` for the selected set and signs it into `checksums.txt.sig`; the
default set is those five Linux assets, `--all` adds aarch64, macOS and
Windows, and `--assets FILE` takes an explicit list. The asset list is never
listed in `checksums.txt`. `packaging/verify-release-assets.sh --signed` checks
a signed directory without changing it, and its `--checksums-only` mode checks
the uploaded checksum files without the packages.

`packaging/test-install.sh` installs and removes the packages in clean Ubuntu,
Debian, Fedora and openSUSE containers. It accepts native-packages output or a
flat directory of release packages; run it against the packages before
publishing.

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

Release builds sign `zapwell.exe` and the MSI with Azure Artifact Signing, as
**PlentyLabs UG (haftungsbeschränkt) & Co. KG**, through native-packages:
`windows.signing` in `native-packages.yaml` turns it on,
`native-packages sign-windows` signs `zapwell.exe` before the zip and the MSI
pack it, and `native-packages build` signs the MSI before recording its
checksum. Each signature is SHA-256 Authenticode with Microsoft's RFC 3161
timestamp, checked to be `Valid` and PlentyLabs' before the release is
published (see native-packages'
[Windows code signing](https://github.com/crmne/native-packages/blob/v0.11.0/docs/_guides/windows-signing.md)).
The account, `plentylabs` in West Europe, is shared by Carmine's Windows apps
and managed in `crmne/terraform` (`azure/signing.tf`, its README's "Code
signing").

No client secret or certificate file is involved. Sign on an x64 Windows
machine with the Azure CLI and the .NET 8 or newer runtime: run `az login` as
an account with the "Artifact Signing Certificate Profile Signer" role on the
account, then set the variables, none of them secret:

```powershell
$env:AZURE_SIGNING_ENDPOINT = "https://weu.codesigning.azure.net/"
$env:AZURE_SIGNING_ACCOUNT = "plentylabs"
$env:AZURE_SIGNING_PROFILE = "plentylabs"
native-packages doctor --target windows-amd64
native-packages sign-windows target\x86_64-pc-windows-msvc\release\zapwell.exe
native-packages build --version X.Y.Z --target windows-amd64 --defer-recipes --output dist\windows-packages
```

Use `windows-arm64` for the arm64 MSI. `native-packages build` signs the MSI
after the input's executables and libraries; `sign-windows` signs the portable
zip's `zapwell.exe`, which the package does not build.

`AZURE_SIGNING_PROFILE` names the Public Trust certificate profile
`plentylabs`, created once PlentyLabs' identity validation completed
(2026-10-26), so every release built with it signs. Without the signing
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
portals. Screen sharing grants the XDG ScreenCast portal
(`--talk-name=org.freedesktop.portal.Desktop`) and the session's PipeWire
socket (`--filesystem=xdg-run/pipewire-0`), the one filesystem permission,
because scap connects to the default PipeWire server rather than the fd the
portal's `OpenPipeWireRemote` returns. No portal backend name is granted:
xdg-desktop-portal, not the sandboxed app, talks to its backend. No
home-directory permission is granted. `--persist=.local/state` keeps the
archive and session on Flatpak versions without `XDG_STATE_HOME`.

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
submitting. The manifests use the current Freedesktop 26.08 runtime;
`build-release.sh` builds the bundle with flatpak-builder, which installs the
runtime and SDK named by the manifest. The bundle is included in
`checksums.txt`. No existing release files are replaced by this change.

## Fedora COPR and openSUSE OBS

These are public distribution channels and are not used by this repository
yet. They remain documented for a future publication. The `packaging/rpm/zapwell.spec`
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

This is a public distribution channel and is not used by this repository yet.
The MSI is published as a release asset only. The manifests remain documented
for a future publication.

`packaging/winget/` holds the manifests for the `wendellalves23.ZapWell` package in
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs). They install
the per-user MSI of each stable release, which also takes over a copy installed
by the Inno Setup installer; its fixed UpgradeCode tells winget which installed
program is ZapWell. v0.19.0 and earlier ship no MSI, so the first winget
version is the first release that does.

Submission is a manual step for the maintainer, after the release's assets and
`checksums.txt` exist. Nothing submits it automatically. Write the manifests
from the published release, then validate and submit them from a fork of
winget-pkgs:

```sh
python3 packaging/winget/manifests.py vX.Y.Z /path/to/winget-pkgs
winget validate --manifest /path/to/winget-pkgs/manifests/w/wendellalves23/ZapWell/X.Y.Z
winget install --manifest /path/to/winget-pkgs/manifests/w/wendellalves23/ZapWell/X.Y.Z
```

Commit only that version's directory and open a pull request to
`microsoft/winget-pkgs` (or use `wingetcreate submit` on the directory). Its
validation installs the package and records anything else it needs. Later
releases can reuse the same command or `wingetcreate update wendellalves23.ZapWell`;
change the templates here when the description or installers change, so the
next submission keeps them.
