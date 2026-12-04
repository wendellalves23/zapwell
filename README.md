<p align="center">
  <img src="docs/assets/images/logo.svg" alt="ZapWell logo" width="88" height="88">
</p>

<h1 align="center">ZapWell</h1>

<p align="center"><strong>WhatsApp, native and fast.</strong><br>A lightweight WhatsApp app for Linux, macOS, and Windows.</p>

<p align="center">
  <a href="https://zapwell.systo.com.br/download/"><strong>Download</strong></a> ·
  <a href="https://docs.zapwell.systo.com.br/getting-started/">Getting started</a> ·
  <a href="https://docs.zapwell.systo.com.br/using-zapwell/">User guide</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

<p align="center">
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Built_with-Rust-00a884" alt="Built with Rust"></a>
  <a href="https://zapwell.systo.com.br/download/"><img src="https://img.shields.io/badge/Linux_%C2%B7_macOS_%C2%B7_Windows-24292f" alt="Linux, macOS, and Windows"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-00a884" alt="MIT license"></a>
</p>

ZapWell is a WhatsApp client written in Rust with
[egui](https://www.egui.rs) and [fastframe](https://fastframe.dev), the
framework behind a family of native desktop apps. It links to your phone as a
companion device through
[whatsapp-rust](https://github.com/oxidezap/whatsapp-rust) and has no browser
engine. In our Linux test it opens in under a second and uses about 200 MB of
idle RAM, against 1.13 GB for WhatsApp Web.
[See the measurements](https://docs.zapwell.systo.com.br/benchmarks/).

> **ZapWell is an independent project based on
> [ZapFast](https://github.com/crmne/zapfast)**, the WhatsApp client by
> Carmine Paolino. It is renamed and maintained by Wendell Alves, and is not
> affiliated with or endorsed by ZapFast, WhatsApp LLC or Meta. The original
> project is MIT licensed; see [LICENSE](LICENSE). The in-app updater uses
> ZapWell's own signed releases. The first signed build must be installed by
> hand; from that build on, update checks and automatic downloads are on by
> default, and either can be turned off. AppImage, portable, Windows installer,
> and the macOS app in Applications self-update; DEB, RPM and Flatpak installs
> are handled by their package manager. Documentation lives at
> `docs.zapwell.systo.com.br`; the pages under `docs/` are the same guide.

The interface is available in English, Chinese (Simplified and Traditional),
Dutch, French, German, Indonesian, Italian, Javanese, Polish, Portuguese
(Brazil and Portugal), Russian, Spanish, and Turkish.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshot-light.png">
  <img src="docs/screenshot.png" alt="ZapWell showing the scheduled messages queue over a conversation with a photo, a voice message, and a link preview">
</picture>

<details>
<summary><strong>Watch ZapWell in action</strong></summary>

https://github.com/user-attachments/assets/a70bc969-b686-43a4-b1ca-3516138c7a66

</details>

[Features](#your-chats-on-your-desktop) · [Install](#install) · [Link your phone](#link-your-phone) · [Help](#guides-and-help)

## Your chats, on your desktop

| Feature | What you can do |
|---|---|
| **Messages** | Send formatted text, replies, edits, reactions, forwards, pictures, files, stickers, GIFs, polls, and voice messages. |
| **Scheduled messages** | Write text or stage attachments and choose when they go out, from 10 minutes to 14 days ahead. The queue stays in the encrypted archive on this computer. |
| **Media in the chat** | Play voice messages, videos, round video messages, GIFs, and animated stickers in place. |
| **Your history** | Keep your chats in an encrypted archive on this computer, fetch older messages from your phone as you scroll, and export locally saved chat history as text or a ZIP with downloaded attachments. |
| **Several numbers** | Link more than one WhatsApp number and switch between them in one window. |
| **Desktop controls** | Use keyboard shortcuts, select and copy text across messages, and stay linked in the tray with notifications. The tray menu shows each unread chat's picture and a short last-message preview. |
| **Themes** | Choose light, dark, system appearance, or custom colours. On Omarchy, follow your desktop theme. |
| **Updates** | Check for signed releases at startup and about once a day, download them in the background, and restart when you choose. AppImages, portable copies, the Windows installer, and the macOS app in Applications self-update; DEB, RPM and Flatpak installs use their manager. |
| **Privacy** | Hide locked chats behind a code, or the whole window behind an app lock. Nothing goes to a server of ours. |

## Install

The repository and its releases are public. Download the newest release from
the [Releases page](https://github.com/wendellalves23/zapwell/releases/latest),
or build from source. Each signed release publishes `checksums.txt` and its
Ed25519 signature, `checksums.txt.sig`; check the files from the directory that
holds them:

```sh
sha256sum --check checksums.txt
```

Packages are built on each platform's own machine, so not every release
includes every platform. The release notes list the assets in each version.

| Platform | Installation |
|---|---|
| **macOS** | Open the `.dmg` from the release and drag **ZapWell** to Applications, or build it with `packaging/macos/bundle.sh` (see [Download](https://docs.zapwell.systo.com.br/download/#macos)). |
| **Debian, Ubuntu** | `sudo apt install ~/Downloads/zapwell_*_amd64.deb` |
| **Fedora, openSUSE** | `sudo dnf install ~/Downloads/zapwell-*-x86_64.rpm` |
| **Any Linux** | Run the `.AppImage`, or install the tarball (see [Download](https://docs.zapwell.systo.com.br/download/#linux)). |
| **Windows** | Run the `.msi` from the release; the install may finish without a wizard, so start ZapWell from the Start menu. |
| **From source** | `git clone https://github.com/wendellalves23/zapwell && cd zapwell && cargo build --release --locked`, then `packaging/install-user.sh` on Linux. See [Getting started](https://docs.zapwell.systo.com.br/getting-started/) for dependencies. |

## Link your phone

1. Open ZapWell. It shows a QR code.
2. On your phone, open WhatsApp, then **Settings**, **Linked devices**,
   **Link a device**, and scan the code. Or click **Link with phone number**
   and enter the eight-character code on your phone.
3. Your recent chats arrive from the phone. Older messages follow as you
   scroll up.

The link survives restarts, and your phone does not need to stay online to
read what ZapWell has already stored. See
[Getting started](https://docs.zapwell.systo.com.br/getting-started/) for the full
walkthrough and [How it links](https://docs.zapwell.systo.com.br/how-it-links/) for the
details.

## Guides and help

The complete guide lives at **[docs.zapwell.systo.com.br](https://docs.zapwell.systo.com.br/)**.

| You want to… | Read |
|---|---|
| Know what ZapWell does and does not do yet | [What is ZapWell?](https://docs.zapwell.systo.com.br/what-is-zapwell/) |
| Link your phone or build from source | [Getting started](https://docs.zapwell.systo.com.br/getting-started/) |
| Learn messages, stickers, polls, and shortcuts | [Using ZapWell](https://docs.zapwell.systo.com.br/using-zapwell/) |
| Find settings, stored files, encryption, the app lock, and updates | [Settings and files](https://docs.zapwell.systo.com.br/settings-and-files/) |
| Make your own theme | [Making a theme](https://docs.zapwell.systo.com.br/themes/) |
| Understand what stays on this computer | [How it links](https://docs.zapwell.systo.com.br/how-it-links/) |
| Understand account risk | [Account safety](https://docs.zapwell.systo.com.br/what-is-zapwell/#account-safety) |
| Report a bug or propose a feature | Read [Contributing](CONTRIBUTING.md), then use the [issue forms](https://github.com/wendellalves23/zapwell/issues/new/choose). |

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening an issue or pull
request. To look at the interface without a WhatsApp account, run:

```sh
cargo run --features demo -- --demo
```

[AGENTS.md](AGENTS.md) describes the architecture, [DEMO.md](DEMO.md) the
demo pages, screenshots, and recorded tours, and
[PACKAGING.md](PACKAGING.md) releases and packages.

Native notifications use Fastframe on Linux, macOS and Windows. ZapWell keeps
its account/chat routing, privacy settings, notification limits and sound
previews. Clicks open the announced message; reading a chat withdraws its
tracked notifications. OS permissions and notification presentation still apply.


## More native apps

**Want Spotify just as fast and native?** [Spotifast](https://spotifast.rocks)
is ZapWell's sibling. Both are built on
[fastframe](https://fastframe.dev).

## Acknowledgements

ZapWell uses [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust),
[egui](https://www.egui.rs), [fastframe](https://fastframe.dev), the
[Inter](https://rsms.me/inter/) typeface and Noto Color Emoji (OFL), and
[Lucide](https://lucide.dev) icons (ISC), also used for the chat wallpaper
doodles. The notification sounds are [Pidgin](https://pidgin.im)'s, under the
GPL-2.0 (see `assets/sounds/`).

ZapWell is an unofficial client and is not affiliated with WhatsApp or Meta.
Using an unofficial client may be against WhatsApp's terms of service and
could get an account suspended. Use it at your own risk. WhatsApp is a
trademark of WhatsApp LLC.

Licensed under the [MIT License](LICENSE).

## Star history

<a href="https://www.star-history.com/?repos=crmne%2Fzapwell&amp;type=date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=wendellalves23/zapwell&amp;type=date&amp;theme=dark">
    <img alt="ZapWell GitHub stars over time" src="https://api.star-history.com/chart?repos=wendellalves23/zapwell&amp;type=date">
  </picture>
</a>
