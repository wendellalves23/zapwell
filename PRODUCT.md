# Product

## Users and purpose

ZapWell serves people reading and sending WhatsApp messages on Linux, macOS,
and Windows. It is a small native companion client built with Rust and egui.
The conversation is the primary workspace, with chats beside it and a composer
below it.

## Product character

Native, familiar, restrained. Preserve the existing interface, fonts, local
themes, and platform behaviour. WhatsApp Web is the supplied reference for
interactive message anatomy: media, readable text, message metadata, then
separated action rows.

## Design principles

- Keep messages readable and the composer immediately available.
- Use existing shared controls and theme colours consistently.
- Make working actions and unavailable actions distinguishable. Reply buttons
  send immediately, lists open dialogs with grouped choices, and copy-code actions stay local.
  Carousels keep independent cards in a horizontal strip. Poll results disclose
  known voters and vote times, preserving incomplete-history notices.
  Disable only unsupported actions or replies blocked by connection, chat
  permissions, or an in-flight send.
- Preserve selection, copying, emoji, links, and narrow-window usability.
- Validate screenshots with synthetic offline content only.

## Boundaries and accessibility

No browser engine, hosted backend, telemetry, or ZapWell-operated account system.
WhatsApp only: no other networks or protocols (Matrix, Signal, Telegram) and no bridges to them.
No automation by default: no bots, server, or interface for other programs to
read or send messages, and no scheduled or bulk replies. A message the reader
writes and schedules once from the composer is not automation; it waits in the
local encrypted queue and goes out through the normal send path. The personal
assistant is the one exception: the reader may enable it per conversation to
draft or send replies. It is off by default, rate-limited, pausable and never
acts on a chat whose rule is off. WhatsApp's terms still forbid automated use,
so the interface warns before automatic sending is enabled.
Several WhatsApp accounts may be linked locally. Current feature limitations
are not permanent exclusions; see the product boundaries in [AGENTS.md](AGENTS.md#product-boundaries).
Avoid decorative dashboards and extra nested cards inside message bubbles.
Retain keyboard operation, zoom, text selection, and light and dark themes.
No additional accessibility certification target is specified by the project.
