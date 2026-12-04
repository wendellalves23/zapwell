---
layout: home
title: ZapWell
description: ZapWell is a lightweight WhatsApp client for Linux, macOS, and Windows, written in Rust with no browser engine. Opens in under a second, about 200 MB of RAM.
seo:
  title: Native WhatsApp Client for Linux, macOS and Windows
permalink: /en/
lang: en-US
alternates:
  - lang: en
    url: /en/
  - lang: pt-BR
    url: /pt-br/
hero:
  name: ZapWell
  text: WhatsApp, native and fast
  tagline: A lightweight WhatsApp app for Linux, macOS, and Windows. Chat, send voice messages, and share files.
  actions:
    - theme: brand
      text: Download
      link: /download/
    - theme: alt
      text: What is ZapWell?
      link: /what-is-zapwell/
    - theme: alt
      text: GitHub
      link: https://github.com/wendellalves23/zapwell
  image:
    dark: /assets/images/launch-film-poster.webp
    light: /assets/images/launch-film-poster.webp
    alt: "ZapWell 0.24 showing a chat with a photo, a voice message, a document and a link"
    width: 1280
    height: 864

features:
  - icon: ⚡
    title: Lightweight
    details: Opens in under a second and uses about 200MB of RAM. No browser engine.
  - icon: 🦀
    title: Native, in Rust
    details: "Built with [egui](https://www.egui.rs) and [fastframe](https://fastframe.dev), the framework behind a family of native desktop apps. No browser engine inside."
  - icon: 🎤
    title: Voice messages
    details: Play, seek, and record voice messages in the chat. OGG/Opus support is built in.
  - icon: 🕒
    title: Scheduled messages
    details: Write text or stage attachments and choose when they go out, from 10 minutes to 14 days ahead. The queue stays on your computer.
  - icon: 🖼️
    title: Attachments
    details: Photos, GIFs, stickers, documents, polls, locations, and link previews appear in the chat. Add captions before sending files.
  - icon: 🔔
    title: Background mode
    details: Closing the window keeps ZapWell linked in the tray. Notifications and the tray menu show the chat picture, and the tray menu adds a one-line preview. Muted chats stay quiet.
  - icon: 👥
    title: Several numbers
    details: Link more than one WhatsApp number and switch between them from your picture at the foot of the rail beside the chat list.
  - icon: 🎨
    title: Themes
    details: Light, dark, or the system's appearance, custom colour themes, and on Omarchy your desktop theme.
    link: /themes/
    link_text: Make a theme
  - icon: ⌨️
    title: Keyboard shortcuts
    details: Search, switch chats, reply, and record with shortcuts. Select and copy text, including across messages.
  - icon: 🔓
    title: Open source
    details: MIT-licensed Rust that links through whatsapp-rust. The linking process is documented.
    link: https://github.com/wendellalves23/zapwell
    link_text: Read the source
---

<script type="application/ld+json">
{"@context":"https://schema.org","@type":"SoftwareApplication","name":"ZapWell","url":"https://zapwell.systo.com.br/","downloadUrl":"https://zapwell.systo.com.br/download/","softwareVersion":"{{ site.zapwell_version }}","operatingSystem":"Linux, macOS, Windows","applicationCategory":"CommunicationApplication","license":"https://github.com/wendellalves23/zapwell/blob/main/LICENSE","isAccessibleForFree":true,"offers":{"@type":"Offer","price":"0","priceCurrency":"USD"},"image":"https://zapwell.systo.com.br/screenshot.png","author":{"@type":"Person","name":"Wendell Alves","url":"https://github.com/wendellalves23"}}
</script>

<p class="sibling"><strong>Want Spotify just as fast and native?</strong> <a href="https://spotifast.rocks">Spotifast</a> is ZapWell's sibling: the same native interface, for Spotify. Both are built on <a href="https://fastframe.dev">fastframe</a>, the shared foundation for native Rust apps built with <a href="https://www.egui.rs">egui</a>.</p>

<video class="hero-film image-src" width="1280" height="864" controls muted loop playsinline preload="none" poster="{{ '/assets/images/launch-film-poster.webp' | relative_url }}" aria-label="A short tour of ZapWell 0.24: chats, media, replies, themes and scheduled messages" hidden>
  <source src="{{ '/assets/videos/launch-film.mp4' | relative_url }}" type="video/mp4">
</video>

<script>
  // The theme's hero takes a picture; the film takes its place where
  // scripts run, and the screenshot stays where they do not. The film is
  // loaded and played only when the person asks for it.
  (function () {
    var film = document.querySelector(".hero-film");
    var slot = document.querySelector(".VPHero .image-container");
    if (!film || !slot) return;
    slot.replaceChildren(film);
    film.hidden = false;
  })();
</script>

<style>
  .hero-film {
    display: block;
    /* The film's box before its metadata arrives, so nothing moves. */
    aspect-ratio: 1280 / 864;
    background: #0b141a;
  }
  .sibling {
    max-width: 1152px;
    margin: 48px auto 0;
    padding: 0 24px;
    text-align: center;
    color: var(--vp-c-text-2);
  }
  /* Override the square hero slot to fit the screenshot. */
  .VPHero .image-container {
    width: 100% !important;
    height: auto !important;
    transform: none !important;
  }
  .VPHero .image-src {
    position: relative !important;
    top: auto !important;
    left: auto !important;
    transform: none !important;
    width: 100% !important;
    height: auto !important;
    max-width: 100% !important;
    max-height: none !important;
    padding: 0 !important;
    border-radius: 12px;
    box-shadow: 0 12px 48px rgba(0, 0, 0, 0.45);
  }
  @media (max-width: 959px) {
    .VPHero .image {
      margin: 0 0 24px !important;
    }
  }
</style>
