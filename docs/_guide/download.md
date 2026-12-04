---
title: Download
description: Get ZapWell for Linux, macOS, or Windows, with install instructions for each.
nav_order: 1
seo:
  title: Download for Linux, macOS, and Windows
---

{% assign v = site.zapwell_version %}
{% assign name = site.release_asset_prefix %}
{% assign app = site.release_app_name %}
{% assign base = "https://github.com/wendellalves23/zapwell/releases/download/v" | append: v %}

ZapWell is a standalone project, not a fork of ZapFast. It continues the app
formerly called ZapFast, and before that FastsApp, so a copy of either moves
its session and local data on first start; quit the other app before upgrading.

The current version is **v{{ v }}**. Releases are public: download any asset
directly from the links on this page, or open the
[Releases page](https://github.com/wendellalves23/zapwell/releases). SHA-256
checksums for every published asset are in
[checksums.txt]({{ base }}/checksums.txt). Older versions are on the same
Releases page. Not every release includes every platform; the release notes
list the assets in each version.

Builds older than the first signed build carry no publisher key, so install
the first signed build by hand. From that build on, {{ app }} verifies a release
against its own Ed25519 publisher key before announcing or downloading it, and
checks for updates when it starts and about once a day. The check at startup
opens the update dialog automatically when a newer signed release exists, the
app is linked, and no call, recording, dialog, or lock screen is in the way;
later checks only show a brief notice in the window.

The first signed build turns **Check for updates** and **Download updates
automatically** on once for an existing installation, even if both were off;
either can then be turned off, and the choice is kept. New installations of a
signed build start with both on. AppImages, portable copies (keep
`zapwell-portable.txt` beside the executable), the Windows installer, and the
macOS app in Applications update themselves. With automatic download on, the
signed package for those copies downloads in the background, and **Restart to
update** installs it when you choose. DEB, RPM and Flatpak copies are updated by
their package manager. The updater keeps a backup and restores it if the new
version cannot start.

Each signed release publishes `checksums.txt` with `checksums.txt.sig` beside
it, an Ed25519 signature of the checksum file. ZapWell checks that signature
against its embedded public key before offering the update, and a missing or
invalid signature stops it, with no unsigned fallback. To check the files by
hand, put the assets and `checksums.txt` in one directory and run
`sha256sum --check checksums.txt` there.

## Linux

### Packages from a release

Download the package you need from the links below, or open the
[Releases page](https://github.com/wendellalves23/zapwell/releases) and pick the
matching file. Save it in `~/Downloads`.

On Debian, Ubuntu and their derivatives, install the `.deb`; apt fetches the
libraries it needs:

```sh
sudo apt install ~/Downloads/{{ name }}_{{ v }}_amd64.deb    # or _arm64.deb
```

- [{{ name }}_{{ v }}_amd64.deb]({{ base }}/{{ name }}_{{ v }}_amd64.deb)
- [{{ name }}_{{ v }}_arm64.deb]({{ base }}/{{ name }}_{{ v }}_arm64.deb)

On Fedora, openSUSE and other RPM distributions, take the `.rpm`:

```sh
sudo dnf install ~/Downloads/{{ name }}-{{ v }}-1.x86_64.rpm    # or .aarch64.rpm
sudo zypper install ~/Downloads/{{ name }}-{{ v }}-1.x86_64.rpm # on openSUSE
```

- [{{ name }}-{{ v }}-1.x86_64.rpm]({{ base }}/{{ name }}-{{ v }}-1.x86_64.rpm)
- [{{ name }}-{{ v }}-1.aarch64.rpm]({{ base }}/{{ name }}-{{ v }}-1.aarch64.rpm)

The AppImage is one file to make executable and run, with no installation. It
needs FUSE, or `--appimage-extract-and-run` without it:

```sh
chmod +x ~/Downloads/{{ name }}-{{ v }}-x86_64.AppImage
~/Downloads/{{ name }}-{{ v }}-x86_64.AppImage
```

- [{{ name }}-{{ v }}-x86_64.AppImage]({{ base }}/{{ name }}-{{ v }}-x86_64.AppImage)
- [{{ name }}-{{ v }}-aarch64.AppImage]({{ base }}/{{ name }}-{{ v }}-aarch64.AppImage)

The tarball holds the binary, the desktop entry and the icon. This installs it
for the current user:

```sh
tar xzf ~/Downloads/{{ name }}-{{ v }}-x86_64-unknown-linux-gnu.tar.gz -C ~/Downloads
cd ~/Downloads/{{ name }}-{{ v }}-x86_64-unknown-linux-gnu
install -Dm755 {{ name }} ~/.local/bin/{{ name }}
install -Dm644 {{ name }}-portable.txt ~/.local/bin/{{ name }}-portable.txt
install -Dm644 packaging/icons/{{ name }}.svg ~/.local/share/icons/hicolor/scalable/apps/{{ name }}.svg
install -Dm644 packaging/applications/{{ name }}.desktop ~/.local/share/applications/{{ name }}.desktop
sed -i "s|^Exec={{ name }}|Exec=$HOME/.local/bin/{{ name }}|" ~/.local/share/applications/{{ name }}.desktop
```

- [{{ name }}-v{{ v }}-x86_64-unknown-linux-gnu.tar.gz]({{ base }}/{{ name }}-v{{ v }}-x86_64-unknown-linux-gnu.tar.gz)
- [{{ name }}-v{{ v }}-aarch64-unknown-linux-gnu.tar.gz]({{ base }}/{{ name }}-v{{ v }}-aarch64-unknown-linux-gnu.tar.gz)

With [Flatpak](https://flatpak.org) on x86_64, install the bundle. It runs in Flatpak's
sandbox: it reaches the network, sound, your devices (the camera and
microphone for calls), the keyring and notifications, but not your files,
which you attach through the system's file picker:

```sh
flatpak install --user ~/Downloads/{{ name }}-v{{ v }}-x86_64.flatpak
```

- [{{ name }}-v{{ v }}-x86_64.flatpak]({{ base }}/{{ name }}-v{{ v }}-x86_64.flatpak)

None of these downloads adds a repository. Flatpak, DEB and RPM copies belong
to their package managers and do not self-update, so install each new version by
hand. The AppImage and the portable tarball update themselves. {{ app }} is not
on Flathub yet; a Flathub submission is being prepared.

### Build from source

The [Getting Started](/getting-started/) guide lists the toolchain and the
native libraries for Arch, Debian and Ubuntu, and the commands:

```sh
git clone https://github.com/wendellalves23/zapwell
cd zapwell
cargo build --release --locked
packaging/install-user.sh    # binary, icon and desktop entry under ~/.local
```

With Nix, `nix develop` provides the toolchain and every native dependency,
and `nix run .#zapwell` builds and runs it.

### Runtime libraries

{{ app }} needs glibc 2.36 or newer (Debian 12, Ubuntu 22.10, Fedora 37 and
newer), the standard egui libraries, ALSA, libpipewire 0.3.53 or newer and
libdbus: `libglvnd`, `libxkbcommon`, `wayland`, `libx11`, `alsa-lib`,
`libpipewire` and `libdbus` (on Debian or Ubuntu: `libasound2t64`,
`libpipewire-0.3-0t64`, `libdbus-1-3`, `libgl1`, `libxkbcommon0`,
`libwayland-client0`). Sound goes to PipeWire itself, else to PulseAudio, else
to ALSA. Screen sharing needs a running PipeWire server.
Emoji come from the desktop's colour emoji font when one is installed
(`noto-fonts-emoji`, `fonts-noto-color-emoji` on Debian), else from the copy
{{ app }} bundles. The file picker and screen sharing use
`xdg-desktop-portal`.

## macOS

One download for both Apple Silicon and Intel. Download the DMG from the link
below, then open it:

```sh
open ~/Downloads/{{ name }}-v{{ v }}-macos-universal.dmg
```

- [{{ name }}-v{{ v }}-macos-universal.dmg]({{ base }}/{{ name }}-v{{ v }}-macos-universal.dmg)

Open it and drag **{{ app }}** to Applications. The app is signed with
Developer ID and notarized by Apple; the DMG includes a validated
notarization ticket.

To build it from source on a Mac, install the toolchain from
[rustup](https://rustup.rs), then:

```sh
git clone https://github.com/wendellalves23/zapwell
cd zapwell
cargo build --release --locked
packaging/macos/bundle.sh target/release/zapwell /Applications/ZapWell.app {{ v }}
```

When upgrading from FastsApp or ZapFast, remove the old application bundle
after installing ZapWell.

## Windows

The installer is a Windows Installer package (`.msi`). It adds {{ app }} to
the Start menu and needs no administrator rights. Choose x86_64 for most PCs
or aarch64 for Windows on ARM, and download the file from the link below:

- [{{ name }}-v{{ v }}-x86_64-pc-windows-msvc.msi]({{ base }}/{{ name }}-v{{ v }}-x86_64-pc-windows-msvc.msi)
- [{{ name }}-v{{ v }}-aarch64-pc-windows-msvc.msi]({{ base }}/{{ name }}-v{{ v }}-aarch64-pc-windows-msvc.msi)

Double-click the downloaded `.msi`. The installation may finish without a
setup wizard or a completion message. To start {{ app }}, open the Start menu,
search for {{ app }}, and select it.

If you installed {{ app }} with the older setup program (`-setup.exe`), 0.20.0
and later move to the package through their own updates. On 0.19.0 or earlier,
run the `.msi` once: it installs into the same folder and replaces the old
installer's entry in Settings > Apps. Your session, chats and settings stay.

To run {{ app }} without installing it, download the zip, extract it, and run
`{{ name }}.exe`:

- [{{ name }}-v{{ v }}-x86_64-pc-windows-msvc.zip]({{ base }}/{{ name }}-v{{ v }}-x86_64-pc-windows-msvc.zip)
- [{{ name }}-v{{ v }}-aarch64-pc-windows-msvc.zip]({{ base }}/{{ name }}-v{{ v }}-aarch64-pc-windows-msvc.zip)

To build it from source, install [Rust](https://rustup.rs) with the MSVC
toolchain and run `cargo build --release --locked`; the binary is
`target\release\zapwell.exe`.

{{ app }} draws with OpenGL and needs a graphics driver with OpenGL 2.1 or
newer. Install the driver from the maker of your graphics chip: the Microsoft
Basic Display Adapter, some virtual machines, and some remote desktop sessions
offer no usable OpenGL, and Windows then shows a message instead of starting.

SmartScreen may warn about an unknown publisher on first run. Choose **More
info**, then **Run anyway**.
