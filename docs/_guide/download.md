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

The current version is **v{{ v }}**. Every release publishes DEB, RPM and
AppImage packages for Linux x86_64 and aarch64, a Flatpak bundle, the portable
tarballs, Windows zip and MSI packages, and the macOS DMG. SHA-256 checksums
for every asset are in [checksums.txt]({{ base }}/checksums.txt). Older
versions are on the
[repository's Releases tab](https://github.com/wendellalves23/zapwell/releases).

ZapWell's releases live in a **private** GitHub repository. Open the
[ZapWell repository on GitHub](https://github.com/wendellalves23/zapwell) and
use the **Releases** tab. The commands below need the
[GitHub CLI](https://cli.github.com) signed in once with an account that can
read it:

```sh
gh auth login
```

Automatic updates are unavailable while the repository is private: the in-app
updater cannot read private releases, update checks stay off, and each new
version is installed by hand the same way. There is no signed update metadata
in these releases. To check downloads, fetch every asset into one directory and
run `sha256sum --check checksums.txt` there.

Until a release is published, build from source (below); the same commands
work unchanged after the first tag.

## Linux

### Packages from a release

Download every asset, or only the one you need with `--pattern`:

```sh
gh release download --repo wendellalves23/zapwell --dir ~/Downloads
```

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
gh release download --repo wendellalves23/zapwell --pattern '*.flatpak' --dir ~/Downloads
flatpak install --user ~/Downloads/{{ name }}-v{{ v }}-x86_64.flatpak
```

- [{{ name }}-v{{ v }}-x86_64.flatpak]({{ base }}/{{ name }}-v{{ v }}-x86_64.flatpak)

These packages do not add a repository, and {{ app }} cannot check a private
repository for updates. Watch the Releases tab in the repository and install
each new package the same way. {{ app }} is not on Flathub.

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

One download for both Apple Silicon and Intel:

```sh
gh release download --repo wendellalves23/zapwell --pattern '*.dmg' --dir ~/Downloads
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
or aarch64 for Windows on ARM:

```powershell
gh release download --repo wendellalves23/zapwell --pattern '*.msi' --dir $HOME\Downloads
Start-Process msiexec.exe -ArgumentList '/i', (Get-ChildItem $HOME\Downloads\zapwell-*-x86_64-pc-windows-msvc.msi).FullName
```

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
