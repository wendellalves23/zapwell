---
title: What is ZapWell?
description: Why ZapWell exists, what it supports, and its current limitations.
redirect_from:
  - /what-is-zapfast/
  - /what-is-fastsapp/
nav_order: 0
seo:
  title: What is ZapWell? An Open-Source WhatsApp Client
---

## Why ZapWell

WhatsApp has no official Linux app. ZapWell is a native WhatsApp client
written in Rust with [egui](https://www.egui.rs) and
[fastframe](https://fastframe.dev), the framework behind a family of native
desktop apps. It connects through
[whatsapp-rust](https://github.com/oxidezap/whatsapp-rust). ZapWell is a
single binary with no browser engine and uses a layout similar to WhatsApp Web.
In our Linux test, it opens in under a second and uses about 200 MB of idle
RAM, compared with 1.13 GB for WhatsApp Web and its Chromium processes.
[See the measurements](/benchmarks/).

<img class="VPImage dark" src="{{ '/screenshot.png' | relative_url }}" alt="ZapWell showing the scheduled messages queue over a conversation with a photo, a voice message, and a link preview" width="1280" height="800">
<img class="VPImage light" src="{{ '/screenshot-light.png' | relative_url }}" alt="ZapWell showing the scheduled messages queue over a conversation with a photo, a voice message, and a link preview" width="1280" height="800">

## What it does

- **Stores your chats.** ZapWell links as a companion device and stores
  messages in an encrypted SQLite file per account. History remains after
  restart, and older messages are fetched from your phone as you scroll.
- **Sends common message types.** Send formatted text, replies, edits,
  reactions, forwards, pictures, files, stickers, GIFs, and recorded voice
  messages. You can add captions to attachments and send one photo, video, or
  recorded voice message as a WhatsApp view-once message.
- **Schedules a message.** Write text or stage attachments and choose when
  they go out, from 10 minutes to 14 days ahead. The queue stays on this
  computer and sends through the normal connection.
  [Scheduled messages](/using-zapwell/#scheduled-messages).
- **Makes calls.** Place and answer one-to-one voice and video calls, with
  mute, camera and a choice of microphone, speaker and camera, and see every
  call, group calls included, in its chat and on the Calls page.
  [Calls](/using-zapwell/#calls).
- **Plays media in the chat.** Voice messages, videos, round video messages,
  GIFs, and animated WebP and supported Lottie stickers play in place. H.264 videos in MP4 files play
  after downloading to the local cache; other formats open in your system
  player. [Download limits and playback controls](/using-zapwell/#videos-and-photos).
- **Uses interactive messages.** Business templates show their text, images,
  and options. Reply buttons and simple lists send the selected response with
  a quote, web links open in your browser, and copy-code buttons use the clipboard. [See examples and limitations](/using-zapwell/#interactive-messages).
- **Uses consistent names.** Address-book names take priority over public
  WhatsApp profile names for chats, mentions, replies, and notifications.
- **Shows communities read-only.** A community's parent group and its
  subgroups appear in the info panel, with announcement and general chats
  labelled and the parent's subgroups listed. Creating a community, linking
  or unlinking subgroups, and leaving a community stay on your phone.
- **Runs in the background.** Closing the window keeps ZapWell in the system
  tray. Notifications can show the chat picture and open the chat at the
  message they announced; the tray menu's unread chats show the picture and a
  one-line preview. Supported desktops show the unread count on the app
  icon in the taskbar or the macOS Dock; on Windows, the count appears while the window
  has a taskbar button. Muting a chat also mutes it on your phone.
- **Keeps several numbers.** Link more than one WhatsApp number and switch
  between them in one window.
- **Keeps chats private on this computer.** The archive is encrypted with a
  key in your OS keyring, locked chats stay hidden behind a local code, and an
  optional app lock hides the whole window behind a password.
- **Copies message text.** Select part of a message or copy across messages
  with the time, date, and sender included.
- **Shows status updates.** Received text, photo, and video statuses appear
  under **Status** in the rail for the 24 hours WhatsApp keeps them, and play
  in a full-window viewer. ZapWell does not post them.

## What it does not do yet

These are current implementation limits, not permanent product exclusions.
Feature requests can be discussed within the project's
[product boundaries](https://github.com/wendellalves23/zapwell/blob/main/CONTRIBUTING.md#before-opening-an-issue).
ZapWell does not currently support:

- Creating call links; starting a screen share in a one-to-one call (a
  one-to-one peer's share is received as ordinary video, and group video calls
  can share); posting status updates and publishing to channels. Viewing
  received status updates works. Group calls work, as an experiment (see the
  guide).
- Playing videos outside the supported H.264 MP4 format in the app; they open
  in your system player. Attachments over 64 MiB download only when you click
  them, never automatically.
- Interactive forms, payments, shopping flows, carousel selections, or forwarding
  interactive messages. Use these in WhatsApp Web or on your phone. Embedded
  videos, documents, and templates without readable text
  also need another client.

In **0.19.0**, **Delete for me** for individual messages affects only the local
copy. Syncing these deletions with the phone and other linked devices is now
implemented on main, but has not yet been released. See
[deletion behavior](/using-zapwell/#writing).

When reporting [an issue](https://github.com/wendellalves23/zapwell/issues), include
what happened, what you expected, and when it happened. This helps match the
problem to the log in the state directory.

## Account safety

ZapWell is an **unofficial** client. Using it may be against WhatsApp's terms
of service. It uses WhatsApp's companion-device protocol, sends normal
receipts, and does not automate or send messages in bulk. WhatsApp may still
restrict accounts that use unofficial clients. Use an official client if you
cannot accept that risk.

## Prior art

ZapWell connects through
[whatsapp-rust](https://github.com/oxidezap/whatsapp-rust), which grew out
of the [whatsmeow](https://github.com/tulir/whatsmeow) lineage. WhatsApp
Web defines the companion-device model. ZapWell is a sibling of
[Spotifast](https://spotifast.rocks), a native client for Spotify. Both are
built on [fastframe](https://fastframe.dev), the shared foundation for native
Rust apps built with [egui](https://www.egui.rs).

ZapWell is an independent project, not affiliated with or endorsed by
WhatsApp LLC or Meta. WhatsApp is a trademark of WhatsApp LLC.
