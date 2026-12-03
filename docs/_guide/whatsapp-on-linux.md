---
title: WhatsApp on Linux
description: WhatsApp has no Linux app. ZapWell is a native WhatsApp client for Linux, with packages for Arch, Fedora, Debian, Ubuntu, Nix, Flatpak and AppImage.
permalink: /whatsapp-on-linux/
nav_order: 4
seo:
  title: "WhatsApp for Linux: a Native App"
alternates:
  - lang: en
    url: /whatsapp-on-linux/
  - lang: pt-BR
    url: /pt-br/
---

WhatsApp makes apps for phones, Windows and macOS, and none for Linux. On a
Linux desktop you have three choices:

- **WhatsApp Web in a browser tab.** It works everywhere, but it is a tab:
  it closes with the browser, and the page with its browser processes takes
  about a gigabyte of memory.
- **An app that wraps WhatsApp Web.** It gives WhatsApp a window and a tray
  icon, but inside it is still the web page and a browser engine.
- **A native client such as ZapWell.** It speaks WhatsApp's linked-device
  protocol itself, with no web page and no browser engine.

ZapWell is a single binary written in Rust. In our Linux test it opens in
under a second and uses about 200 MB of memory, against 1.13 GB for WhatsApp
Web and its Chromium processes. [See the measurements](/benchmarks/).

<img class="VPImage dark" src="{{ '/screenshot.png' | relative_url }}" alt="ZapWell showing the scheduled messages queue over a conversation with a photo, a voice message, and a link preview" width="1280" height="800">
<img class="VPImage light" src="{{ '/screenshot-light.png' | relative_url }}" alt="ZapWell showing the scheduled messages queue over a conversation with a photo, a voice message, and a link preview" width="1280" height="800">

## Install it

Every Linux package is on the [download page](/download/#linux). In short:

| Distribution | How |
| --- | --- |
| Arch, Manjaro, CachyOS, Omarchy | the AppImage, or build from source (see [Download](/download/#linux)) |
| Fedora | `sudo dnf install ~/Downloads/zapwell-*-x86_64.rpm` |
| Debian, Ubuntu, Linux Mint, Pop!_OS | `sudo apt install ~/Downloads/zapwell_*_amd64.deb` |
| Other RPM distributions | the `.rpm` from the download page |
| NixOS and Nix | `nix profile install github:wendellalves23/zapwell`, or the Home Manager module |
| Any distribution | the Flatpak bundle, the tarball, or the AppImage |

Then open ZapWell and link it from your phone, under **Linked devices**,
with the QR code or a code sent to your number. [Getting started](/getting-started/)
walks through it.

## What it does on Linux

- **Your chats, stored on your computer.** Messages are kept in an encrypted
  file, with the key in your desktop's keyring, and older messages come from
  your phone as you scroll.
- **Voice and video calls.** Place and answer one-to-one calls, with your
  choice of microphone, speaker and camera.
- **It stays running.** Closing the window keeps ZapWell in the tray, and
  notifications open the chat at the message they announced. The tray menu's
  unread chats show the chat picture and a one-line preview, unless the app
  lock or notification settings hide message content.
- **Your desktop's look.** Light, dark or the system's, your own colour
  themes, and on Omarchy your desktop theme.
- **Several numbers.** Link more than one WhatsApp number and switch between
  them in one window.

[Everything ZapWell does](/what-is-zapwell/), and what it does not do yet.

## Questions

### Can you install WhatsApp on Linux?

Not WhatsApp's own app: there isn't one. You can use WhatsApp Web in a
browser, or install a client such as ZapWell, which links to your account
the way WhatsApp Web does.

### How do I use WhatsApp on Ubuntu?

Download the `.deb` from the [download page](/download/#linux), install it
with `sudo apt install ./zapwell_*_amd64.deb`, open ZapWell from your apps,
and scan the QR code with your phone under **Linked devices**.

### Does my phone need to stay on?

No. ZapWell is a linked device, like WhatsApp Web, so it sends and receives
messages while your phone is off. Older history comes from your phone, so
scrolling further back than ZapWell has stored waits for the phone to be
online.

### Is it free?

Yes. ZapWell is open source under the MIT licence, and the code is
[on GitHub](https://github.com/wendellalves23/zapwell).

### Is it safe for my account?

ZapWell is an unofficial client, and using one may be against WhatsApp's
terms. It links as a normal companion device and never automates or sends
messages in bulk, but WhatsApp may still restrict accounts that use
unofficial clients. [Account safety](/what-is-zapwell/#account-safety) says
more.
