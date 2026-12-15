---
title: Using ZapWell
description: Send and schedule messages, open chats from links, and use attachments, interactive messages, voice messages, and keyboard shortcuts.
redirect_from:
  - /using-zapfast/
  - /using-fastsapp/
nav_order: 3
---

## Writing

Undo and redo in the message field apply to its current chat and account.
Switching chats or accounts, closing a chat, or unlinking clears the editor's
undo history. Saved drafts remain available when you return to their chat.

ZapWell reconnects by itself after a lost connection, within about five
seconds once it notices. Text refused while offline goes back to its chat's
composer, unless that chat already has other text there.

Enter sends and Shift+Enter adds a line. Turn off **Enter sends** in Settings
to make Enter add a line and send with Ctrl+Enter (Command+Enter on macOS).
After five seconds without input, the text cursor stays visible without
blinking; it starts blinking again when you use the window.
The emoji picker stays open while you choose emoji and closes when you send
the text.
`*bold*`, `_italic_`, `~strike~`, and ```` ```monospace ```` ```` format
like WhatsApp, and a message of nothing but emoji shows large. Select text in
the composer and right-click (or press Shift+F10 while it is focused) for
**Bold**, **Italic**, **Strikethrough**, or
**Monospace**. Spaces at the edges of the selection stay outside the markers,
and bold, italic and strikethrough mark each selected line. Formatting keeps
the text selected and can be undone.
A line beginning with `> ` (greater-than and a space) is a block quote.
Without the space, text such as `>.<` stays literal.
Paste text with Ctrl+V (Command+V on macOS) or Shift+Insert, as in other
Linux applications.
Use Ctrl+Shift+V (Option+Shift+Command+V on macOS) to paste only text, even when
the clipboard also offers a picture or copied files. If there is no text,
this shortcut inserts nothing.
With **Autocorrect Portuguese** on in **Settings > Chats**, the message field
fixes a Portuguese word as you finish it with a space, a punctuation mark, or
a new line. It adds missing accents (`nao` to `não`, `voce` to `você`) and
fixes a few common misspellings from a small built-in table (`concerteza` to
`com certeza`, `excessao` to `exceção`). Case follows what you typed: `Nao`
becomes `Não`, `NAO` becomes `NÃO`, and mixed case is left alone. Words that
are valid or ambiguous without context stay as typed, including `esta`, `e`,
`seria`, `pais`, and informal spellings such as `vc` and `tbm`. Links, email
addresses, mentions, hashtags, slash commands, paths, and tokens with digits
are left alone too. Ctrl+Z (Command+Z on macOS) restores only the corrected
word, leaving the rest of the draft as it was. Pasted text and text still
being composed with an input method are not corrected. The table is local:
it is not a dictionary, it uses no AI, network, or telemetry, and nothing you
write leaves the app. It is Portuguese (pt-BR) only and off by default.
With the same opt-in on, words whose spelling depends on context (`e`/`é`,
`a`/`à`, `esta`/`está`, `tem`/`têm`, `vem`/`vêm`, `mal`/`mau`,
`por`/`porque`/`por que`/`por quê`/`porquê`, `concerto`/`conserto`,
`sessão`/`seção`) get a dotted underline when the surrounding words suggest
the other spelling, and finishing such a word with a strong suggestion shows
a small chooser instead of changing anything. The chooser never changes the
word on its own: click an option to use it, click the dotted word or press
Shift+F10 with the caret in it to open it deliberately, then use the arrow
keys and Enter to choose and Escape to put it away and return to the message
field. Typing on, or pressing Escape on a passive chooser, dismisses it and
remembers the dismissal for that session. Which option you pick, and a
deliberate dismissal (Escape on a deliberately opened chooser), are counted
by pair and previous word, hashed, in the encrypted archive, so
your usual choice in the same context is offered first next time; turning
**Autocorrect Portuguese** off forgets those counts. This is separate from the
Hunspell underline below, which is always available and only marks words the
dictionary does not know.
Words the message field does not recognise are underlined as you type, using
the Hunspell dictionary this computer already has for the interface language.
Right-click an underlined word, or press Shift+F10 while the field is focused,
for up to five corrections above **Bold**, **Italic**, **Strikethrough**, and
**Monospace**. Choosing one replaces only that word, and Ctrl+Z (Command+Z on
macOS) restores it. Links, email addresses, mentions, hashtags, slash commands,
paths, code, tokens with digits, and text still being composed with an input
method are left alone. The lookup is local: the draft goes to no network and
is never written to a log. ZapWell looks in the system's Hunspell and MySpell
folders and in DICPATH, and a computer without a matching dictionary simply
shows no underlines; the Flatpak can read the host's system dictionaries. This
is separate from **Autocorrect Portuguese**, which changes a word as you finish
it.
Mentions in a group are written with `@`. Suggestions ignore accents and
case, so `@jose` offers José. Choose **all** to mention
everyone when the group's member list is available: the message shows `@all`,
highlighted like any other mention.
Portuguese also accepts `@todos`, and each other language accepts its own
word; the sent message still shows `@all`. In a group of more than 32
people, only admins can mention everyone. People are notified as they are
for any mention. Edits update the visible mentions. Editing an existing `@all`
mention does not notify everyone again; adding `@all` in an edit requests a new
notification. Forwarding or quoting an `@all` message does not notify everyone
again. A forwarded message notifies nobody it mentions: each mention is
written out as the name that person has in ZapWell (their contact name, the
name on their profile, or their number).
A group where an unread message mentions you, or everyone, shows **@**
beside its unread count in the chat list, even when muted, and opening it shows
the oldest unread mention. The smiley opens emoji
(searchable), GIFs, and stickers,
including the stickers used on the phone. GIF searches and trending results
load 24 at a time; **Load more** below the grid fetches the next page. A failed
page keeps the earlier results and offers **Retry**; pressing Enter with the
same search also retries that page. GIF search results play when they come into
view and pause when they scroll away.

When you write a new text message with a web link and pause, ZapWell fetches
that page, and its picture from wherever the page says it is, directly, through
your proxy if one is set, and shows a preview card above the message box, for the first link. Edits
and captions get no card. The card is sent with the message. ZapWell identifies
itself to the site as ZapWell, and some sites give no preview to apps they do
not recognise, in which case the message goes out with a plain link. ZapWell
never looks up or contacts addresses on this computer or your local network
itself, and refuses links that name one outright. With a proxy set, the proxy
looks up the name instead. Click the cross on the card to send the link without
a preview. If your phone has **Privacy > Advanced > Disable link previews** on,
ZapWell makes no previews either, and it makes none until it has read that
setting from your phone.

Right-click a message to reply, react with any emoji, edit, forward, delete, or
check when it was sent, delivered, and read. Right-click a web or email link
inside a message, or its link preview card, and choose **Copy link** to copy
just that address. The reaction row has a **+** that
opens the full emoji picker. Hover over a reaction to see who added it; in
released builds, clicking it adds that reaction or removes your own. When
someone reacts to one of your messages, the chat moves to the top of the list.

**Development builds** show a compact badge with the three most-used reaction
emojis and the total count. Hover for a quick list, or click the badge to see
every person grouped by emoji. Click **You** in that list to remove your
reaction; use React to add or change it.
Editing uses the composer for a text message or the caption of a photo, video
(including GIF), or document. A captionless attachment has nothing to edit,
and clearing an edited caption removes it. Press Escape to cancel. If WhatsApp
refuses an edit, the message keeps its earlier text or caption.

**Development builds** also show when your message was delivered and read when
you click its time or ticks, as on WhatsApp.

Forwarding opens a recipient picker. Its search finds chats by name or number,
ignoring case and accents. Select up to five writable chats, as on
WhatsApp; a message labelled as forwarded many times goes to one chat at a
time. With one chat selected, **Forward** sends it straight away. With
several, **Review recipients** lists them for you to confirm, and **Back**
returns to the picker without losing the selection. If a destination becomes
locked or read-only, ZapWell returns to selection instead of sending a partial
batch. Switching accounts discards the open forwarding selection.
In a large window the dialog takes more of the window, so more recipients fit
at once; it still stays inside a narrow or short one, and searching or changing
the selection does not collapse the list.

Right-click a group message and choose **Reply privately** to open a direct
conversation with its sender while quoting the group message. The quote
survives closing the recipient chat or switching accounts. Locked or
inaccessible source groups hide their quote previews and cannot be used for
sending until authorized again. Deleting the recipient chat discards its
private-reply recovery, including refusals arriving after deletion.

Double-click beside a message, or on its edge, to reply to it. A double-click
on its text still selects the word.

Deleting a message asks which copies to remove. **Delete for everyone**
revokes it through WhatsApp. In **0.19.0**, **Delete for me** removes only this
computer's copy, and individual deletions do not sync to or from your phone.

**Development builds** now sync **Delete for me** with your phone and linked
devices; other people keep their copy. This needs a connection, and the local
copy disappears only after WhatsApp accepts the deletion. Phone deletions sync
here too, and history replay cannot restore deleted messages. Interrupted
requests remain saved for that account and retry when it reconnects, including
when an acknowledgement was lost. Unlinking clears those requests. Confirmed
deletions whose local cleanup failed are repaired on restart or reconnect
without another network request. Neither deletion can be undone.

To delete several messages at once, select them (see
[Selecting messages](#selecting-messages)) and choose **Delete…** in the bar
under the chat, or right-click any selected message. **Delete for everyone** is
offered only when every selected message can still be revoked. The
confirmation shows how many messages it deletes, and each is deleted as it
would be on its own.

**Delete chat** and **Clear chat** already sync in 0.19.0, as described under
[Chats](#chats).

**Development builds** place a message you send at the time WhatsApp's
server acknowledged it, so a reply no longer sorts above it when this
computer's clock runs ahead. Until the server answers, and for a poll, the
message keeps this computer's time.

**Development builds** preserve edited replies and the phone's order for
messages sent within the same second when loading history. If an earlier
build missed a message or put nearby messages in the wrong order, right-click
a message just after the affected area and choose **Reload earlier messages**.
This asks your phone for up to 50 messages before that point and merges them
into the archive. Edited history snapshots restore the reply even when the
original version was never stored on this computer. Keep your phone online.
Availability depends on what the phone sends; messages deleted for you stay
deleted. This action does not require unlinking your account or clearing the
archive.

## Scheduled messages

A message can go out later instead of now. Write text or stage photos, videos,
and documents in the composer, then click the clock beside **Send**, or hold
**Send** for half a second. The **Schedule message** dialog offers a local date
from today through 14 days and a time in 5-minute steps, with quick choices
including **In 15 minutes**, **In 1 hour**, and **Tomorrow at 9:00**. The
chosen time must be at least 10 minutes and at most 14 days ahead.

When its time comes and ZapWell is running and connected, the message goes out
through the same encrypted WhatsApp connection as a message sent now. The
other side sees an ordinary message, with no scheduled marker.

Open the chat header's **More** menu (the three dots at the top) and choose
**Scheduled messages** to see that chat's queue. It lists waiting, sending, and
failed items, grouped by the submission that created them. A waiting or failed
group can be cancelled or deleted. A group already being sent cannot.

The clock in the rail shows **Scheduled messages** while this account has
messages scheduled, and its badge counts the ones still waiting. It lists
every chat's scheduled messages at once, soonest first, with the chat, the
time each will go out, a preview of its first text or attachment, and whether
it is waiting, sending, failed or interrupted. Click a card to open its chat,
or cancel or delete that batch from the card, as in the chat's queue. A
scheduled message cannot be moved to another time: cancel it, open the chat,
and write it again. Opening the list sends nothing.

If ZapWell is closed at the chosen time, the message stays in the local
encrypted archive and is sent when ZapWell next starts and connects. If it is
open but offline, the message waits for the connection. Delivery at the exact
minute is not promised in either case. There is no daemon, server, bot, or
automatic reply: the queue runs only inside ZapWell.

Photos, videos, and documents are copied into the account's state folder when
the message is scheduled, so moving or deleting the original does not break the
send. The copies are removed after the send, or when you cancel or delete the
schedule. The message text and queue details are in the encrypted archive; the
copied attachments are ordinary files under the state folder, like other local
media.

A scheduled text with a link keeps the link but no link preview card. A failed
item is not retried automatically; the queue says why, such as a quote that is
no longer available, a chat you left or that became read-only, a blocked
contact, a missing attachment, an upload failure, or a send interrupted by
closing ZapWell. It
stays in the queue until you delete it. Clearing or deleting a chat cancels
that chat's waiting and failed scheduled messages, and the confirmation says
how many. There is no separate setting for scheduled messages.

## Snoozing a chat

A chat can stay out of your list until later, in ZapWell only. Right-click a
chat and choose **Snooze until…**, or choose the same in the chat header's menu.
The dialog offers **In 1 hour**, **Tomorrow at 9:00**, and **Next week at
9:00**, or a date from today through 14 days and a time in 5-minute steps. The
chosen time must be at least a minute and at most 14 days ahead. Snoozing the
open chat closes it.

While a chat is snoozed it leaves the main list, the **Unread**, **Favorites**
and label chips, and the tray and app-icon unread counts, and its messages do
not notify. Search still finds it. Pinning, favoriting, archiving, muting, and
labeling still work on it, and it keeps its place in those states: an archived
chat that is snoozed comes back still archived, and a pinned one kept under
**Snoozed** comes back still pinned. The **Snoozed** item in the rail, shown
while any chat is snoozed, lists snoozed chats in the order they come back,
each with its return time. Choosing **Unsnooze** there, in a chat's menu, or in
the header menu brings a chat back at once. Opening a snoozed chat from search
does not unsnooze it.

A snooze never leaves this computer: nothing is sent to WhatsApp or your phone,
and other linked devices do not see it. There is no daemon either. If ZapWell
is closed when the time comes, the chat comes back when ZapWell opens again;
while ZapWell is open, it returns on its own. When a chat comes back, ZapWell
shows a short notice in the window and sends at most one desktop notification
for the return. A muted chat, a chat archived underneath its snooze, and a
locked chat stay silent. Behind the app lock, or with notification content
turned off, the notification names no chat. Locking a chat drops its snooze.
There is no separate setting for snoozing.

## Selecting messages

Choose **Select messages** in the chat's menu (the three dots at the top),
**Select** in a message's menu, or Ctrl-click (Command-click on macOS) a
message. As in WhatsApp Web, every message then gets a check box on the left.
Click anywhere on a message's row, its box included, to add or remove it. A
voice message's play button, waveform and speed button keep working, so you
can listen before choosing.
Shift-click adds every message up to the one you click, and a drag adds every
message it passes, scrolling when you hold the pointer at the top or bottom
edge. A drag that starts beside the bubbles, off the text, starts a selection
too. A drag over the text outside a selection still selects the text to copy.
**Forward…** sends the selected messages together, in their original
order, and **Delete…** deletes them all. Unticking the last message keeps the selection open; Escape or the
close button ends it. A batch goes out one message at a time, each starting
once the one before it reached WhatsApp, so a picture cannot overtake the
text that came before it. Deleted or unsupported messages, phone-only content,
polls, events, and interactive messages cannot be selected or forwarded, so they have
no box. If a selected message is deleted, it leaves the selection automatically.
Keyboard focus outlines the box; screen readers identify its message
by sender, time, and a short summary.

## Starred messages

**Development builds** can star messages. Right-click a message and choose
**Star**; once WhatsApp confirms it, a small star shows beside the message's
time. Stars made on your phone or another linked device show up here too, and
the other way round. Stars made before your copy of ZapWell followed them are
read from the phone once, the next time it connects. The star near the foot of the rail on the left of the chat list, above
**Archived** and **Settings**, opens
**Starred**, which lists every starred message, newest star first, with its
chat's name and when it was sent. Text shows as written; a photo, video,
document, or voice message shows the same label the chat list uses. Clicking a
row opens the chat at that message, and right-clicking it offers the chat's own
menu, including **Unstar**. Messages from locked chats stay out of the list.
Click **Chats** in the rail, or press Escape, to go back to the chats.

## Status updates

**Development builds** show the status updates your contacts post, and post
your own. **Status** in the rail on the left of the chat list, under
**Starred**, is there while your account is linked (so you can post) and while
any status is live. **My status** sits at the top of its list: with nothing of
yours live, it invites you to add one; with a post of yours live, it shows
your picture ringed, your latest update, how long it has left, and how many
people have seen it. Under it, one row per contact lists their picture, the
time of their latest update, and how many updates they posted. A ring around
a contact's picture and the count in the rail mark updates this computer has
not shown yet; that mark is local and nothing is sent to WhatsApp. Clicking a
row opens the viewer, where Left and Right step through the updates, Space
advances a text or photo (and plays or pauses a video), and **Reply** opens
that contact's chat with the status quoted in the composer, so your answer
replies to the update itself. Escape closes the viewer. Text shows in full on
the colour it was posted with, photos and videos fill the stage, and a clip
plays inside the viewer.

To post, click **My status** when nothing of yours is live. The composer
posts styled text on a chosen background colour, or a photo or video with an
optional caption. **Who can see this status** offers **All contacts**,
**Exclude contacts**, and **Only share with** (a searchable checklist);
nothing is preselected until you choose or your phone's known status privacy
setting supplies the choice, people you have blocked are never included, and
the count under the choice is who ZapWell resolved as the audience: delivery
to someone WhatsApp cannot reach from that choice (for example a contact
known only by a privacy id) can still fail, and the post goes to everyone
else. Tick **Use as my default for new statuses** to save the choice as your
status privacy setting, which syncs with your phone over WhatsApp's usual
setting sync. A custom list set on your phone is not supported here: the
composer says so, and the choice you make for the post still works. A status
disappears 24 hours after it was posted, from the list, the viewer, and this
computer's encrypted archive.

Clicking **My status** with a post of yours live lists your own updates,
newest first, each with when it was posted and how long it has left. **Seen
by** and **Viewers** name the people WhatsApp recorded as seeing it, oldest
view first. **Delete** asks once ("People who received it will no longer see
it") before taking the update down on WhatsApp; until WhatsApp accepts, the
post stays. Statuses posted from your phone are not listed under **My status**
yet; only ones posted from ZapWell are.

Seeing a contact's status in ZapWell stays on this computer: no receipt goes
to them, so they will not see you in their viewers from ZapWell yet. Status
updates never appear in the chat list, the unread count, search, or
notifications. A reply whose quoted status has expired is refused, with the
composer saying the original status is unavailable.

## Pinned messages

**Development builds** can pin a message for everyone in the chat. Choose
**Pin message** in a message's menu; WhatsApp keeps the pin for seven days. A
chat holds three pins at a time, and ZapWell refuses a fourth instead of
quietly replacing one. A line under the chat's header shows the newest pin,
with a small bar at its left marking how many pins there are and which one is
shown. Click the line to open that message; the line then moves on to the next
pin, so repeated clicks walk through them all.
A pinned message carries a pin beside its time, and the chat shows a notice
where the pin was made, naming who made it. Pins made on your phone or by
others arrive the same way. A pin leaves when it expires, and a message
deleted here or for everyone stops being a pin, even if its pin arrives
again later.

## Stickers

The sticker tab works like WhatsApp's: a row of tabs holds **Recent**
(the clock), **Favorites** (the star), each of your packs, and **+** for
adding more. ZapWell adds **Received** (the speech bubble) after Favorites.
Click a WebP sticker to send it; the picker stays open for the next one.
Animated stickers play on hover. Lottie (`.was`) stickers received from
WhatsApp also play here; sending and favoriting `.was` require native
wire-format support and are not offered.

**Recent** holds the stickers you sent, not the ones you received.
Right-click one to take it out of Recent here and on your phone. A sticker
you sent long ago may be gone from WhatsApp's servers: it joins Recent once
you click it in its chat, which asks your phone for it again.

**Received** holds the stickers people sent you that are already
downloaded, newest first, each once. Stickers already in Recent or
Favorites, and stickers from locked chats, stay out of it.

Right-click a sticker in a chat or the picker to add it to your
**Favorites**. Favorites stay in sync with your phone: a sticker you favorite
or unfavorite on either side follows on the other.

Click a downloaded sticker in a chat to see it on its own, larger and playing
if it is animated, with **Add to favorites** or **Remove from favorites** below
it. Click the sticker or outside it, or press Escape, to close it.

Type in the search field to find stickers by emoji (😂), by a word that names
an emoji ("laugh", "duck"), or by pack name, ignoring case and accents (`cafe`
finds Café). Stickers carry the emojis they
express in their metadata, as WhatsApp's own stickers do.

Under **+**, paste a `signal.art` link from
[signalstickers.org](https://signalstickers.org) (or click **Find packs**), or
open a `.wastickers` file, to import a pack. Signal packs keep each sticker's
emoji. Open a pack's tab and use its delete button to remove it; ZapWell asks
first, since that deletes the pack's files. Packs are stored as WebP files on
your computer.

A WhatsApp sticker pack someone shares in a chat shows its name, publisher,
and size. Click **View stickers** to download and look at it, and **Add to my
stickers** to keep it as a pack here. To share one of your packs, open its tab
and click the send arrow beside its name: it goes to the open chat as a
WhatsApp sticker pack of up to 60 stickers, with each sticker's emojis.
A shared pack or `.wastickers` file is read up to 8 MB per sticker and 64 MB
in all once unpacked; stickers past that are left out.

You can also make packs of your own: type a name under **Make your own** and
click **Create pack**. Right-click any sticker and choose one of your packs in
the menu to add it; a check mark shows the packs it is already in, and
choosing a checked one takes it back out. A pack keeps its own copy of each
sticker, named by the sticker's content, so the same picture is added once
however many chats it came from. Deleting a pack removes its copies and leaves
your favorites and other packs alone.

To make a sticker from a picture, click **Make a sticker from a picture…**
under **+** and choose a PNG, JPEG, WebP, or GIF. Drag the square to choose
the part you want and use **Size** to resize it. A picture with a transparent
background keeps it unless you turn that off, and then the background becomes
white. Type the emojis that describe it, for search here and for WhatsApp's
sticker suggestions, then **Send** it to the open chat or **Add to favorites**.
The sticker is a 512 × 512 WebP under WhatsApp's 100 KB limit.

## Attachments

Paste a picture or copied files, drop files on the window, or select them with
the paperclip.
On Wayland, attachment paste uses the window's native clipboard, including
inside Flatpak without an X11 connection.
A pasted or dropped attachment is ready at once, so the send key sends it even
when pressed straight after pasting, and a quick Ctrl+V tap pastes a picture
just as a held one does. Other text fields, such as search, paste only text,
and nothing is staged while a menu, the picker, a recording, or a full-size
video is open.
Staged files open a review area below the chat header. The selected photo
is shown large and fitted whole; other files show their name and size. Click
a tile along the bottom to review another file, or **+** to add more. The
normal composer stays below the preview for your caption, emoji and mentions;
Send is at the right of the file strip. Enter still follows your send-key
setting. To reply with an attachment, start a reply and then attach the file.
When sending several files, the caption and reply quote belong to the first
one. Hover a tile to remove that file. Escape or the review area's close button
discards all staged files, the caption and its reply quote.

With exactly one supported photo (JPEG, PNG, or WebP) or one MP4 video staged, select
the **View once** icon (a 1 inside a dashed circle) beside the caption. It lights
up when enabled, and sends the photo or video as a WhatsApp view-once message. You can still
add a caption. The sent message appears as a view-once placeholder in ZapWell;
the recipient opens it on their phone. You can reply to a view-once message
like any other. This option is not available for
documents, audio, GIFs, or batches of attachments.
If you add more attachments, or a refused send returns to a draft with other
attachments, remove the extras or turn off **View once** before sending.
ZapWell keeps this choice until you switch it off, send, or clear the draft.

Pictures sent this way become photos, which WhatsApp shows inline but
compresses: transparency and the file's metadata are lost. To send a picture as
it is, choose **Send as document** in the plus menu beside the message field
instead. The files you select there go as documents with their own name and
bytes, pictures included, and show as files in the review area until you send
them.

Videos go as playable video messages only when they are MP4. WhatsApp does
not deliver a video message in another format, and ZapWell does not convert
videos, so a QuickTime `.mov`, WebM, MKV, or AVI file goes as a document
instead and arrives as the original file. Audio works the same way: MP3, M4A,
AAC, AMR, and OGG go as audio messages, other formats as documents.

Staged attachments stay with their chat, along with their caption and reply,
when you switch chats or accounts, and come back when you return. Unlike text
drafts, they are kept only while ZapWell runs. A refused attachment send goes
back to the chat it was meant for.

Pinned chats stay first. Other chats with unsent text or attachments appear
below the pins once you leave their conversation. Opening a draft, typing,
or clearing it keeps its draft priority until you leave again. Within each
group, chats keep their usual latest-message order. The Favorites chip keeps
the phone's favorites order below pins.

While a file or pasted picture goes out, a strip above the composer names it
and shows how much has been sent and, after the first second, about how long
the rest takes; it leaves when the file has gone, or if the send fails. Its
close button cancels the send, and nothing reaches the chat.

Select a picture in the review area and click **Edit picture** to crop it,
turn it, or draw on it before sending. The picture opens over the window with the region to keep marked, and you can drag that
region by its edges and corners or move it whole. **Turn left** and **Turn
right** turn the picture a quarter at a time, and **Reset** puts it back the way
it started, strokes undone with everything else. Press Enter or click the check to keep the crop, or Escape or the
close button to leave the picture as it was. Opened from the keyboard, the
cropper puts focus on the check (**Keep this crop**), Tab moves between its
buttons, and Enter or Space presses the focused one, so Enter on the close
button cancels. The region itself moves and resizes with the pointer only.

Click **Draw** and drag on the picture with the pointer to draw on it: pick a
colour and a stroke size from the strip above the controls, then drag. The
crop's handles step aside while drawing, but its border stays, and anything
drawn outside the region is cut away with the rest. **Undo stroke** takes back
the last stroke and **Clear strokes** takes them all; neither affects the
crop or the turn. Press Enter or click the check and the strokes are baked
into the kept picture with the crop. A picture drawn on this way can still go
view-once, like any other staged photo.

Keeping a crop does not change the file you picked. ZapWell writes the cropped
picture beside its other media and sends that one, keeping any see-through
parts of it. Opening the cropper again
starts from your original with the crop you chose, so you can widen it back out
without a second pass over the picture, and any strokes you drew are still
there to adjust or clear, rather than drawn over the kept copy. GIFs never
open the editor, since keeping one would flatten it to a still; they are sent
animated as they are.

Pictures and videos sent as a WhatsApp album appear together in a grid, and so
do four or more photos in a row from one person on one day, without captions.
Otherwise only
items with the same protocol album identity, sender and local calendar date
are grouped. A reply shared by several items appears once above the grid;
different reply targets keep their own previews. If only some items carry
the quoted text, the preview uses one of those copies.
With automatic downloads on, each item up to 64 MiB downloads as it comes
into view, as a single attachment does.
**Download all** downloads every item that is not on this
computer yet, whatever its size, as clicking each one would, and shows
individual failures; **Save all…** copies downloaded files to a folder
without replacing existing files. Open an item to view it individually, and
right-click it to reply to, react to, forward or delete that item alone. A
download that fails marks only its own item; click it to retry.

Incoming attachments up to 64 MiB download when they enter view if automatic
downloads are on, or on click. Visible stickers download automatically even
when that setting is off. Larger attachments never download on their own:
click one, or choose **Download** in its right-click menu, and it downloads
whatever its size. While it downloads, the ring over it fills as the file
arrives. A download may take longer the larger the file is, at
least two minutes plus one second for every 128 KiB, before it gives up and
offers a retry. If an attachment has expired, ZapWell asks your phone to upload
it again. A live-location share shows the position this linked device received;
WhatsApp sends later positions only to the phone. ZapWell marks when newer
positions are available there, but cannot follow the moving location here.

## Locations

**Send location** in the plus menu beside the message field opens a dialog that
takes a spot as text: a pair of coordinates such as `-23.5505, -46.6333`, or a
link to a spot on Google Maps, Apple Maps, OpenStreetMap, or a `geo:` URI.
Coordinates may be separated by a comma or a space, and written with a dot or a
comma as the decimal mark. The dialog shows the spot and a link to it before
anything is sent, and refuses text it cannot read instead of guessing a place.

ZapWell reads the text on this computer and fetches nothing: no map, no place
name, and no address. Links to other sites are not read, even when they carry
coordinates. Short links such as `maps.app.goo.gl` only say where they lead when
opened online, so the dialog asks for the full link or the coordinates instead;
open the short link in your browser and copy the address it ends up at.

What goes out is a location that stays where it was sent. A position that keeps
moving is shared from the phone only, so a linked device such as ZapWell sends
the spot. It has no place name or address, since ZapWell does not look one up.
If the location cannot be sent, the dialog comes back with the spot in it; if
you have moved to another chat or opened something else since, the coordinates
wait in that chat's message field instead.

A location shows in a chat as a card with the place name and address when the
sender's phone sent them (otherwise its coordinates), and a link that opens in
your browser's map.

## Interactive messages

Business templates and button messages show their image above the formatted
text, with options in separate rows below the timestamp. Lists open a grouped
choice dialog, and carousels show separate image cards in a horizontal strip. You can select the message body, use **Copy text** to
include its option labels, and find these messages through search.

- **Web links** have an external-link icon. Click one to open it in your browser,
  or focus it with the keyboard and press Enter.
- **Reply buttons** send the selected response immediately, quoting the original
  message. ZapWell includes the option identifier so the business can recognize
  the choice. Legacy buttons, hydrated templates, and native-flow quick replies
  are supported.
- **Simple lists** open a dialog with section headings and descriptions. Select an
  item to send it. Legacy single-select lists and native-flow `single_select`
  menus are supported. Opening or dismissing the dialog does not send anything.
- **Copy-code buttons** copy the supplied code to your clipboard without sending
  a message.
- **Unavailable options** have a phone icon and muted text. Forms, payments,
  shopping flows, calls, and carousel choices need WhatsApp Web or your phone.
  Hover over an option to see its explanation. Unsupported or incomplete actions
  never send a guessed text response.

Replies require a connection and a writable chat, and cannot be sent to your own
outgoing cards. During a send, the card waits for its result before accepting
another reply. A failed send shows the normal failure status and allows another
attempt.

**Replies from your other devices** appear as ordinary replies, with a quote
when the original message is included.

Images follow the same automatic-download setting, size limit, and retry
behavior as other photos. Click a downloaded image to open it.

| Dark theme | Light theme |
| --- | --- |
| ![Synthetic business message with an image, three reply buttons, a quoted reply, and a website link in the dark theme](/screenshot-interactive-media.png) | ![The same synthetic interactive messages in the light theme](/screenshot-interactive-light.png) |

![Synthetic reply, list-selection, copy-code, and unavailable-form actions](/screenshot-interactive-actions.png)

All screenshots use offline demo content.

Previously unsupported messages are recovered automatically from the local
archive when their original data is available and they have not been edited.
Existing cards gain their supported actions too. You do not need to link again.
Edited messages keep their current text or caption, and downloaded images stay
available.

Embedded videos, documents, and templates containing only
a reference to server-side text still need another client. A **More content in
WhatsApp Web or on your phone** note marks content ZapWell cannot display.
Interactive messages cannot yet be forwarded from ZapWell.

### Lists, polls, and carousels

Lists open a centered dialog, like **Show votes**, with the message's title,
sections, option names, and descriptions.
Click an option or focus it and press Enter to send that selection. Close the
dialog or press Escape to leave without choosing.

Poll options show a result track even before votes arrive, and your selection
has a checkmark. **Show votes** opens participant names and vote times. If phone
history is still arriving, the dialog explains that earlier votes may be missing.
New polls received live start at zero without requesting earlier votes. Polls
received from history or while offline still recover results from the phone.
Polls archived by older builds may also need this recovery because those builds
did not retain whether the poll originally arrived live.

Carousel messages keep each card's image, text, and actions together. The timestamp
sits below the last card when the strip fits. When cards extend beyond the view,
round previous/next arrows appear over the strip. Click an arrow or focus it and
press Enter to move one card at a time. The arrows disappear at their respective
ends; **Shift + mouse wheel** and horizontal touchpad scrolling remain available
over the cards, without a bottom scrollbar. Image downloads follow your automatic-download
setting. Web links and copy-code buttons work; calls and unsupported carousel
reply actions remain unavailable.

| Carousel cards | Poll result details |
| --- | --- |
| ![Synthetic carousel with separate image cards and local actions](/screenshot-carousel.png) | ![Synthetic poll results showing participants and vote times](/screenshot-poll-results.png) |

| Grouped list dialog | Poll selection and results |
| --- | --- |
| ![Synthetic list dialog with section headings, descriptions and option selectors](/screenshot-interactive-list.png) | ![Synthetic poll with vote counts, result tracks and the selected answer](/screenshot-poll-voted.png) |

![Synthetic carousel cards in the light theme](/screenshot-carousel-light.png)

## Videos and photos

Click a video to download it to the local cache and play it in its message,
with sound, a seek bar, a speed chip, and a mute switch; round video messages
play inside their circle. Click the speed chip to cycle 1x, 1.5x, and 2x, as on
voice messages: voices keep their pitch, stereo sound stays stereo, and the
speed stays for the next video until ZapWell quits. Already downloaded videos
play from their local file. Playback
waits for the download to finish; videos over the
[64 MiB automatic download limit](#attachments) download when you click them.
Double-click one, or use the button at the end of its
controls, to play it in the full-window viewer:
Space plays and pauses, the arrows jump five seconds, M mutes, S changes the
speed, and Escape closes the viewer and stops the video. The built-in player
supports H.264 video in MP4 files; other formats open in your system player.

Click a downloaded JPEG, PNG, or WebP photo to open it in the full-window
viewer, with zoom (wheel, Ctrl+wheel, or a pinch, and a double-click between
fitting the window and the original size) and **Copy image**. **Open in the
viewer** in a photo's or a video's menu does the same. The chat's photos,
videos and interactive-card images run along the bottom: click one, press the
Left and Right arrow keys, or hover over the viewer and click the previous and
next arrows at the window’s edges to move between them. Downloaded photos and
videos get a small local preview when the message did not include a thumbnail.
Very large sources may keep a placeholder in the strip to limit memory use. The
header replies, reacts,
forwards, saves or downloads, and shows the message in the chat. The viewer's
bar sits below the window's caption buttons, clear of the top-right corner,
and wraps onto a second row in a narrow window. A click on the
empty space around the picture, or Escape, closes the viewer. It also closes
when its chat is removed, becomes locked outside the unlocked folder, or when
you close the locked folder. **Save as…** in a downloaded attachment's
right-click menu keeps a copy wherever you choose.

A motion photo has a play button in its corner. Click it to download the short
clip to the local cache and play it over the photo, muted and in a loop; click
again to return to the photo. In the viewer, the play button in the header
plays the clip over the photo with sound, and the photo button beside it goes
back. Clips over 64 MiB are not downloaded.

## Polls

Choose **Create poll** from the plus menu beside the message field to ask a
question with 2 to 12 answers; turn off **Allow multiple answers** for a
single choice. Click an answer to vote, and click it again to take the vote
back. Creating polls in chats with disappearing messages is not supported
yet.

## Events

An event someone shares shows as a read-only card in the chat: its name,
description, when, place (with a map link when coordinates were sent), a join
link, and whether it is a scheduled call, allows extra guests, or was canceled.
Times use this computer's time zone because WhatsApp sends none with the event.
ZapWell offers no response (Going, Not going, Maybe), no event creation, and no
edit control yet. A change made to an event on your phone after it arrives is
not applied to the card; an edited event restored from your phone's history is.
A join link opens only when it passes the same checks as any other link.

## Channels

Channels stay read-only in ZapWell: you can read their posts, but posting,
replying, and creating polls are not offered. You can react to a post and vote
on its polls. WhatsApp counts reactions and votes and sends only the totals, so
ZapWell shows counts without naming who reacted or voted. The card says when a
poll is closed, when the channel was left, or when you need to reconnect
before voting. A poll snapshot received through history sync may still show a
vote control after it closed on WhatsApp, because the result marker arrives
only with a live update. Your own reaction and vote appear as soon as
WhatsApp accepts them.

## Voice messages

Voice messages play in the chat with a seekable waveform; audio files show a
music icon and a seek bar instead. Audio longer than an hour (less for a file with
more than two channels or above 48 kHz) does not play in ZapWell. Pausing releases the sound output so it can
sleep; playing again resumes from the same position. The chip beside the waveform or seek bar
cycles the playback speed between 1x, 1.5x, and 2x. Right-click the
message for every speed, including 1.25x and 1.75x. The choice is remembered
for later messages. To give one chat its own speed, right-click the chat in the
list and pick **Voice message speed**. That chat then always plays at its own
speed, and the chip there changes only that chat. Pick **Default** to follow
the speed of the other chats again. A voice message keeps playing when you
open another chat, with a bar under the header there to pause it, stop it, or
go back to it. With no chat open, the bar sits at the top of the window,
below the window buttons. When a voice message ends, playback carries on
through the voice messages right after it that you have not heard yet, as on the phone;
any other message ends the run. The speaker's pitch stays the same at every
speed. The first play sends
a played receipt, so your phone marks the voice message as heard. With read
receipts off in your account privacy, the receipt goes only to your own
devices and the sender is not told. With **Send read receipts** off in
ZapWell's settings, no played receipt is sent. A voice message you have not
heard yet shows a dot beside its length; it goes away once you play it here or
on another device. When the composer is empty, the send button becomes a
microphone. The light beside the time turns red, and the time starts, once the
microphone delivers sound: one the system had put to sleep can take a moment to
wake, and anything said before then is not recorded. Press Enter or the send
button to send the recording, or Escape or
the delete button to discard it. ZapWell raises the volume of quiet recordings.
The recording strip's dashed-circle icon sends that one recording as a
view-once message. It starts off for every recording, so turning it on
affects only the recording in progress, and ZapWell keeps only the
view-once placeholder for it, like a view-once photo. Starting a reply
before recording includes the quoted message.
When someone else records a voice message, a microphone replaces the typing dots.
A voice message or audio file whose download fails says why in its player and
retries when clicked, and the message keeps its width.

With **Assistente de IA** on and **Ler áudios transcritos** enabled, a voice
message shows a **Transcrever** link under its player. The text appears there
and stays cached, so a later reply draft can read it without asking again.
Audio transcription is off by default: turn on **Ler áudios transcritos** in
**Settings > Assistant** before a reply draft may read voice messages. The
included engine transcribes on this computer, offline; it needs no key and
sends the audio nowhere. With **Automático**, ZapWell may try a configured
Whisper endpoint or a multimodal model before the included engine; choose
**Neste computador** to keep the audio local. The first local transcription
loads a base model of about 57 MB, which every install carries. When the
interface language is Portuguese, transcription asks the engine for Portuguese
instead of detecting the language from the opening of the clip. If a transcript
would miss a stretch of speech, it fails and offers a retry instead of showing
or keeping the incomplete text, and transcripts saved by earlier versions are
made again once.

## AI assistant

The assistant is off by default; turn it on in **Settings > Assistant**, and
choose a direct provider there: a command-line tool or a local server on this
computer, or an API. ZapWell talks to that provider itself. **Sugerir resposta**
and a summary of the whole conversation (`/resumo` without text) read the
conversation here, on this computer, and send its recent messages to the
provider you chose.

**Revisar texto**, **Completar**, `/corrigir`, `/tom` and `/traduzir` send only
the text they work on, not the chat id. `/pesquisa` and `/link` send the search
query or the page they read, and do not read the conversation.

**Regras da IA** in **Settings > Assistant** holds up to 20 rules of 500
characters each. Add a rule, edit it in place, switch it off to keep it without
using it, or remove it. Rules apply to every account and go with every request
to the provider. ZapWell always puts them after its own protections and the
task and before the persona. The rules are stored in plain text in
`settings.json`. Use generic examples: do not paste real messages, names,
phone numbers or keys.
The list warns when a rule looks like it holds a phone number or a key.

**Limite de texto da conversa** sets how much conversation text one request
may read: from 500 to 40,000 characters, 8,000 by default.
The newest messages are kept whole, and the newest one alone may be cut at the
limit, with an ellipsis. Audio transcripts count against the limit. The limit
is applied before a new transcription, so a message left out is not
transcribed for that request. `/resumo 20` still reads 20 messages, and the
text limit caps the total.

`/resumo` summarizes the open conversation, a direct chat or a group.
`/resumo 20` reads the last 20 messages instead of the configured number.
`/resumo` followed by text summarizes that text alone, without reading the
conversation or its voice messages. A summary keeps the material's paragraphs,
line breaks and lists. ZapWell leaves a chat or sender name that is a phone
number, or contains a long run of digits, out of the context it sends to the
AI.

### Translating messages

A message in another language can be translated in place: open its menu and
choose **Translate**, or run `/traduzir` in the chat. The bubble keeps the
original and gains one quiet line under the body, **Translated from
{language}**, with a **Show original** button; pressing it again shows
**Show translation**. Copying a message that is showing its translation
copies the translation. A failed translation says **Translation
unavailable** in the bubble instead, and the menu item can be used again
to retry.

Your own draft can be translated before it is sent: in the assistant popup,
**Translate** previews the translation above the composer instead of
replacing the draft. **Use translation** puts it in the composer (the
original wording is one undo away), **Send translation** sends it through
the ordinary send path, and **Keep original** dismisses the preview with
the draft untouched. Typing over the draft dismisses the preview. The
language picker beside the row remembers the target per chat, as chat
state rather than a new setting; `/traduzir <language>` names one for that
run, translating the quoted or newest message when the chat has one and
the draft otherwise.

Translation sends only the message text (for a photo, video, or document,
only its caption) to the provider you configured, with the target
language. It does not send the chat or sender name, your persona, or your
rules, and a locked chat is refused before anything is read, exactly like
the other assistant actions. Results are cached in the encrypted archive
under the provider and model that made them, so reopening the chat shows
them again without another request; editing the message invalidates its
cached translation, and the next translation replaces the older
generation. Texts
over 4000 characters report unavailable instead of being cut.

### Writing a persona from a chat

**Gerar da conversa**, in the **Personalidade (.md)** block under
**Settings > Assistant**, asks the provider to write a persona
from the open one-to-one chat. It reads only your own text messages from the
last 90 days, within the message and character limits above. Groups, other
people's messages, media captions, quotes, mentions, forwards, and messages
carrying a phone-like number or a link with credentials are left out. The
answer appears as an editable preview. Nothing is saved until you click
**Salvar como .md** and choose a file; the saved document then becomes the
persona for the chosen scope. A locked chat, the assistant turned off, or a
provider that is not ready leaves the button unavailable.

### Command-line providers

A command-line provider such as **OpenCode CLI** runs on this computer, and
the tool may keep its own session history. ZapWell runs it with its
`zapwell-safe` agent, which disables tools, plugins and MCP servers, so the
request cannot read files, run commands or browse. A command-line provider
cannot answer automatically: ZapWell neither writes a draft in the background
nor sends one. Use **Sugerir resposta** in the chat. For automatic replies,
choose an API provider or a local server instead.

## Calls

The phone and camera buttons in a one-to-one chat's header start a voice or a
video call; while that chat has a call, a hang-up button takes their place.
The call screen opens as soon as you press the button and says
**Connecting…** while the call is set up, **Calling…** once it is sent, and
**Ringing…** once the other phone rings, when you also hear a ringback tone.
Hanging up before then cancels the call before it reaches them. An incoming call takes over the
window with the caller's picture and name, and **Accept** and **Decline**. It
also raises a desktop notification and plays a ringtone until it is answered, declined,
or given up, so a window hidden in the tray does not hide the call. If word
that a call ended never arrives (a dropped connection can lose it), a call
still ringing after two minutes is filed as missed, so the next call rings. The
ringtone follows your notification sound: with the sound set to **None**, or
notifications off, a call shows without ringing. A call in a
muted, archived, or locked chat stays as quiet as a message in it. A locked
chat's call waits in a strip at the bottom of the window as "Locked chat" until
you open the locked chats with their code.

During a call the window shows the length of the call, counted from the moment
the two sides are connected, and the controls along the bottom: mute, the
microphone and speaker pickers, and hang up. Mute tells the other side, as on
the phone. The arrow in the top corner puts the call screen aside: the call
keeps running in a strip at the bottom of the window with **Return to the
call** and a hang-up button, and you can read and write in any chat meanwhile.
Escape does the same, and leaves full screen first. Only hanging up ends a
call; closing the window to the tray keeps it running. A call you hang up or
decline leaves the screen at once; one the other side ends, declines, or
misses, or one that could not connect, says so for a second and a half.

The pop-out control beside full screen, or Ctrl+Shift+D, moves a running call
into a small window of its own, with the same mute, hang-up and return
controls. It opens at the bottom right of the monitor on Windows, macOS and
X11. The
window stays above other windows while its pin is on, which is the default;
on Wayland the compositor decides where it goes and whether it stays on top.
Closing the small window, pressing Escape in it, or its Return control brings
the call back to the main window. Closing or hiding the main window closes the small
window, and so does the app lock, which does not bring it back after the
unlock. It always says **ZapWell call**, never the contact's or group's name.

In a video call the other side's picture fills the window and yours sits in the
top corner. The camera button turns your camera off and on; in a voice call it
asks the other side to switch to video, and when they ask, the call screen says
so and the same button answers. A computer without a camera, or with one another
program is using, still takes part in a video call: you see the other side, and
your camera stays off.

When someone shares their screen, ZapWell shows it. In a one-to-one call the
window says **Sharing their screen** under the caller's name, with the monitor
sign. In a group call the shared screen takes a wide stage of its own, with the
sharer named on it, and everyone else stays in a strip of tiles underneath; a
member who shares while another screen holds the stage wears the monitor sign on
their tile.

A group video call can also share this computer's screen. The monitor control
asks first; while the share runs the camera is off, because the screen takes the
call's one video picture, and the call says **Sharing your screen** with our own
tile reading **Your screen**. A one-to-one call is receive-only, and a group
voice call cannot share. No audio is captured. On Linux the system's picker asks
what to share, and sharing needs PipeWire and the desktop portal; on macOS the
first share needs Screen Recording permission; on Windows the main display is
shared. Sharing has not been verified live on a real call yet.

Your picture follows the connection. A call starts at a moderate quality and
rises to 720p at 25 frames a second while the other side reports a clean
connection; when it reports loss, or receives much less than ZapWell sends, or
the connection cannot keep up, ZapWell sends a smaller picture rather than one
that freezes. In a one-to-one call some repair data goes with the picture, so
the other side can rebuild a lost packet instead of freezing until the next
full picture; it comes out of the same budget, so the call uses no more of your
connection.

Calls open the system's default microphone and speaker, and the first camera.
The pickers move a call to another device while it runs without changing your
system's defaults; a device that goes away falls back to the default, and the
call screen says so. Cameras come through Video4Linux on Linux, AVFoundation on
macOS (which asks once for permission), and Media Foundation on Windows. The
Flatpak is allowed its devices for this, since Flatpak has no narrower
permission for cameras. On Linux, YU12 (I420) cameras, including Iriun Webcam,
are read natively without an external converter. Start Iriun on the computer
and connect the phone before selecting its camera in a call.
Calls use your platform's own audio (PipeWire, PulseAudio or ALSA on Linux, Core Audio on
macOS, WASAPI on Windows). ZapWell cancels echo itself, with the echo canceller
browsers use (WebRTC's), so you can call with speakers and a microphone and the
other side does not hear themselves: what the speaker plays is taken back out of
what the microphone picks up before it is sent, including the room's
reverberation, which in a bare room with desk speakers is most of the echo. The
first moments of a call, or of a new device, may let a little echo through while
it learns the room, and while both of you talk at once your voice may come
through a little quieter in a very reverberant room. It
also turns down steady background noise, such as a fan, and raises a quiet
microphone (by at most the same amount voice messages are raised), but it never
changes your system's microphone volume. With headphones there is no echo to
take out and your voice goes out as it is; there is nothing to switch.

### Group calls

Group calls are experimental. A group's header has the same call buttons as
a person's, a call to one of your groups rings here as any call does, and a
call link in a message (`call.whatsapp.com/voice/…` or `/video/…`) asks first,
then joins that call with your microphone on, and your camera too for a
`/video/` link. Everyone hears everyone, and each person's video gets a tile of its own.
In testing your own video, as the others see it, still stopped for a moment
every few seconds: one-to-one calls rebuild lost video from repair packets,
and group calls do not yet. If WhatsApp has not turned on group calls from a
computer for your account, starting one says so: ask someone in the group to
call it, and answer here.

One call at a time: a call to another of your numbers while one is up is
declined there. With several numbers linked, a call to a number that is not on
screen still rings, under that number's own names.

Every call takes its place among the chat's messages, as on the phone: who
called, voice or video, how long it lasted, or that it was missed, declined, or
not answered. Calls made here are filed when they end, and so are the phone's:
the ones it reports as they happen, the calls missed while ZapWell was closed,
and the call history it sends when the computer is linked. Right-click a call
in a chat to call back from there.

**Calls** in the rail on the left of the chat list (`Ctrl+Shift+2`, Command
on macOS) opens the **Calls** tab, laid out as in WhatsApp: the list shows
every call of the number on screen, newest first, with calls in a row from the
same person folded into one row with a count. Each row says which way the call
went (a missed call's name is red), when, and how it went; a group call's row
also says how many people were on it, when the call's own record names who
took part. Its phone or camera button calls back the same way. The search
field finds calls by name or number. The chips under it show **All** calls or
only the **Missed** ones (calls
to you that nobody answered, group calls included); a search looks among the
calls the chip shows, and ZapWell remembers the chip for each number. The chat
you had open stays beside the list; clicking a row opens that
person's chat there instead, at the call, with the voice and video buttons in
its header. With no chat open, the pane beside the list offers **Start call**.
The **New call** button in the list's header (or **Start call**) opens a list
of the people you call most often and all your contacts, searchable by name or
number, each with a voice and a video button. Click **Chats** in the rail,
press `Ctrl+Shift+1`, or press Escape to go back to the chats. Switching
numbers keeps the Calls tab open on the other number's calls. In a narrow
window the list takes the whole window beside the rail, and a picked call's
chat opens over both, with a Back button. Group calls show up in the history
under their group, named by who called; they are started on the phone.

## Copying

Select and copy any message text. You can begin dragging in the padding around
the text instead of landing precisely on a letter. In long chats, the view
stays in place while you select text. Hold the pointer near the top or bottom
edge to scroll and extend the selection; messages that leave the screen remain
included when you copy. A selection across messages uses WhatsApp's sharing
format:

```
[18:21, 8/30/2026] Ada Lovelace: Hello from France!
[18:27, 8/30/2026] You: Sure, I will take a look
```

To copy whole messages, choose **Select** from a message's menu (or
Command-click on macOS, Ctrl-click elsewhere), then select the other messages
you want. Press `Cmd+C` on macOS or `Ctrl+C` elsewhere. The clipboard includes
only the selected messages, in chat order, using the same sharing format,
even if some have scrolled off-screen. Attachments contribute a text label and
any caption; their files are not copied. Copying keeps the selection open.

On Wayland, copied text stays on the clipboard after the window closes to the
tray, so it can be pasted into other apps while ZapWell keeps running in the
background. This needs a desktop that supports clipboard data-control
(Hyprland, wlroots desktops, KDE, sway). Where it is missing, GNOME among them,
the clipboard is only available while the window is open.

## Chats

Someone without a saved contact or profile name shows as their phone number. In
a group that hides numbers, WhatsApp sends only a masked one such as
`+233∙∙∙∙∙∙42`, and ZapWell shows that until WhatsApp reveals the whole number.

To find a contact in **New chat**, type part of their name or number. Each
word you type matches the start of a word in the name, in order: `will shak`
finds William Shakespeare, and `j d` finds John Doe. A plain part of the name
also works, such as `liam`. The first match is highlighted; press Enter to open
its chat. The list is only as tall as its matches, up to the space the window
leaves. Typing a number that parses valid, international or national for your
country, offers **Message +...** beside the contacts, opening the conversation
without saving a contact. Mostly-digits input that is not acceptable,
including a `+` number that does not validate, shows a hint to include the
country code.

Connection and history-sync notices appear below the open chat’s header,
leaving the chat list in place. In a narrow window showing only the list,
the notice appears below the list header. Retry and update actions stay
available in the notice.

To message someone without saving their number, open **New chat**, choose
**Add contact**, pick the country (it starts on your account's country), and
enter the national number: ZapWell formats it as you type, and pasting a full
international number switches the country for you. Leave the name blank and
choose **Message**. Anything that would change the number, such as an
extension, is refused rather than dropped. ZapWell asks WhatsApp whether the
number is registered before it opens the chat, and a failed check can be
retried. Add a name instead to save the contact.

To make a group, open **New chat** and choose **New group**. Each contact gets a
check box: search for a name, check the person, and search for the next; the
people you pick appear above the list, and clicking one there takes them off
again; when they fill several rows, they scroll. Choose **Next**, type the
group's name (WhatsApp allows up to 100 characters), optionally choose **Add
group photo** (cropped to a centred square, as the group details' photo is),
and choose **Create**. In a short window the form scrolls, and **Next**,
**Create** and **Back** stay in view below it. You are the
group's admin, and the new group opens straight away. Some people's privacy
settings only let certain contacts add them to groups: when WhatsApp does not
add someone, ZapWell names them after the group is created, and you can send
them the group's invite link from its details. **Back** steps back, unchecking everyone returns to the
contact list, and Escape closes the dialog.

The search bar finds chats by name, number, latest message, or a word in a
contact note (see below); searches all
messages stored on this computer; and finds contacts without an existing chat.
The **All unread** page has a search field of its own, over the rows it is
showing in every linked number; it does not search messages.
Names match as they do in **New chat**: each word you type can start a word of
the name, in order, so `will shak` finds William Shakespeare. Case and accents in
names do not matter: `angela` finds Ângela. Use `↑`/`↓` to select a matching chat and Enter to open it ready for typing.
Click a message result to jump to it, or a contact to start a chat.

Message search matches whole words by their start, case-insensitive and
insensitive to Latin accents (`cafe` finds a message about café), and every word you type must be found
somewhere in the message; put a phrase in quotes to find it as written. The
middle of a word is no longer found, except for searches made only of symbols
or emoji, which look inside the text as before. Results are grouped by chat
under the chat's name. Filters narrow the matches, alone or with words:
`from:` a sender's name in quotes when it has spaces (`from:"Ada Lovelace"`),
`in:` a chat's name, `has:photo` (pictures and videos), `has:document`,
`has:link`, and `before:` / `after:` a day such as `2026-01-02` (`after:` keeps
that day, `before:` stops before it). A name that matches nobody gives no
results rather than every message. The same filters work in a chat's own
search. Filters you type appear as chips under the search field: choose one
to remove it, or **Clear filters** to remove them all while keeping your
words. Use
`Alt+↑/↓`, or `Ctrl+Shift+[` and `Ctrl+Shift+]` as in WhatsApp, to switch chats
without leaving the composer (Command instead of Ctrl on macOS), and
`Ctrl+1` through `Ctrl+9` to open the chat at that position in the list. Within an open
chat, `PgUp`/`PgDn` scroll by about a page, and `Home`/`End` (or `Ctrl+End`)
jump to the top or the newest message when the input is empty. With text in
the input, they move the text cursor as in any editor.

With a mouse that has them, the **Back** and **Forward** side buttons step
through the places you have visited, as in a browser: between chats, and
between the chat list, Settings, and the wallpaper picker. Forward repeats a
step until you visit something new. The buttons do nothing while a dialog,
menu, or other overlay is open; close it first, with Escape or its own button.

Sending while reading older messages keeps your place. Use the
newest-message button or `End` to return to the latest message when you are
ready. After you send, the chat moves to the top of the chat list, and the list
follows it there when it was already at or near the top. Scrolled further down,
working through older chats, the list keeps your place.
Under the **Favorites** chip, the list keeps the phone's order and stays in place.

While you scroll through a conversation, the day of the first message on screen
stays at the top of the transcript, and fades away a moment after you stop.

A shared contact message shows the name from its vCard. When the card names a
WhatsApp account, **Chat** opens a private conversation with it and, if the
person is not already in ZapWell's contacts, **Add** saves them, adding them to
your phone's contacts if you chose that for the last contact you added. Under the
name the card shows the WhatsApp number those buttons use, which is the one
WhatsApp attached to the card even where the card writes another; a card with
only a local number shows that number.

The contact or group details, opened from the chat header or by right-clicking
a chat in the list, show a chat's disappearing-messages timer, or **Off** once
it has been turned off. Click the timer to choose **Off**, **24 hours**,
**7 days** or **90 days**. Group timers follow the group's settings: when the
group lets members edit its info, any member can change the timer; when only
admins may, only admins can. Members who cannot change it can still see a known
timer. While a timer change is pending, the row is disabled and shows
**Saving…** for both direct chats and groups. Messages you send from ZapWell
follow the timer; messages you receive stay in ZapWell's archive after they
disappear on your other devices.

To block or unblock a person, open their contact info or either chat menu and
choose **Block contact** or **Unblock contact**, then confirm. Blocking keeps
the conversation and its history; the composer shows an **Unblock contact**
button and keeps your unsent draft. Blocked contacts cannot be sent new direct
messages or called from ZapWell. Shared groups are unaffected. Under
**Settings > Privacy > Blocked contacts**, you can also see the account's full
blocked list and unblock people with no chat on this computer.

Changes apply to your WhatsApp account after the server accepts them. ZapWell
refreshes the list when connecting, after blocking or unblocking, and when
opening the blocked list. Changes made on your phone
appear at the next refresh, rather than immediately. A failed lookup keeps the
last confirmed list. Blocking requires WhatsApp's phone/privacy-id mapping;
if it is unavailable, try again or block the person on your phone.

The chips under the search bar narrow the list to **Unread**, **Private**
(one-to-one chats), **Favorites** (in your phone's order), or **Groups**.
Followed channels have their own **Channels** chip. **Archived**, in the rail
on the left above **Settings**, opens the archived chats in the list, and
shows how many of them are unread; with no chat open, Escape goes back to
the chats. **Snoozed** appears beside it while any chat is snoozed, and
lists those chats by when they come back. A chip with unread chats shows how many it has. Click the active
chip again, or **All**, to see every chat. The filter applies only to this list: search and the archive still show everything.
ZapWell remembers the chip or label each account last showed and comes back
to it at the next start.
As on the phone, the list leaves out people you have never exchanged a
message or call with, though your phone sends their chats along with the
others. One stays listed while it is pinned, a favorite, labeled, unread,
locked, open, or holds an unsent draft. Search still finds them, and the
first message or call brings one into the list.
When the chips do not fit the chat list's width, the row fades at its edge:
scroll it with the mouse wheel or a touchpad. The label row scrolls the same
way.

Right-click a chat to pin, favorite, archive, mark as unread, or mute it for
eight hours, one week, or indefinitely. These changes also apply on your
phone. **Clear chat** is in this menu and in the chat header's menu; it needs a
connection and asks first. It clears messages on this computer and your phone,
removes cached media from this computer, and keeps the chat. Media saved in
your configured download folder stays there. **Delete chat** in
the same menu also needs a connection and confirmation. Groups and channels
can be left from the same menu, keeping their history here. `Ctrl+E`
(Command+E on macOS) archives the open chat, or unarchives it from
**Archived**, as in WhatsApp.
Archiving and unarchiving need a connection. The chat moves only after
WhatsApp accepts the change. If syncing fails, ZapWell shows an error and
keeps the last confirmed archive state so you can try again. Failed changes
are not queued.

ZapWell follows your phone's **Keep chats archived** (in WhatsApp's chat
settings): with it off, a new message, received or sent, brings an archived
chat back to the list, as on the phone. Until a phone has sent its setting,
**Keep chats archived** in ZapWell's Settings decides for that account.
Messages older than the archiving, duplicate deliveries, and history replay
leave archived chats in place.

The search icon in a chat's header (`Ctrl+F`) opens a pane listing that
chat's matches, newest first. Its calendar narrows them to one day.

Click the chat header, or choose **Info** in its menu, to open the info panel
beside the chat. It shows the picture, the number or the members, and the
chat's actions. Links in a group's description open when clicked, as they do
in messages. When WhatsApp lets you edit a group's info, change its description with the
pencil beside it, and rename it with the
pencil beside its name and click its photo to change it. Clicking a
`chat.whatsapp.com` invite link shows the group and joins it without leaving
ZapWell. A group that belongs to a community shows a **Community** section in
its info panel. A subgroup names its community, labelled **Announcement
group** or **General chat** when it is one of those, and clicking the name
opens the community's parent group. A parent group lists its subgroups, up to
six at a time, and each opens its chat. The parent itself has no message
field, so the composer is not offered there: write in its subgroups. Creating
a community, linking or unlinking subgroups, and leaving a community happen
on your phone. A person's info panel also carries a local **Note**: choose **Add
note**, or the pencil beside an existing note, type up to 2000 characters of
plain text, and save with `Ctrl+Enter` (Command+Enter on macOS) or the check
button; `Escape` or the cross cancels, and saving an empty note deletes it.
The note is stored only in this computer's encrypted archive for this
account: it is never sent to or synced with WhatsApp, it is not included in
chat exports, and it rides along when the archive (with its key) is backed
up. Clearing or deleting the chat keeps the note; unlinking the account
removes it. A chat with a note shows a file icon in the chat list. Notes are
hidden while the app is locked, and a locked chat's note stays hidden until
the locked folder is opened. The chat list's search (above) finds chats and
contacts by a word in their note.

The details of a group you run (as one of its admins) also let you manage it,
as WhatsApp's own apps do:

- **Invite via link** shows the group's `https://chat.whatsapp.com/` link.
  **Copy link** puts it on the clipboard to paste wherever you like, for
  example to gather friends for a call. **Reset link** asks first, then turns
  the old link off and makes a new one: anyone holding the old link can no
  longer join with it. Anyone with the link can join, so share it only with
  people you would add yourself.
- **Add members** opens the same list as **New group**, without the people
  already in it. Check the ones to add and choose **Next**, then decide, one
  person at a time, who should receive recent text messages. Every box starts
  unticked, every time the dialog opens: with none ticked, **Add without
  sharing** only adds the people, and with some ticked, **Add and share** sends
  the recent messages to those among them whom WhatsApp actually adds; people
  it refuses, or who were already in the group, do not receive them. Only
  plain text messages from the last 30 days are considered: no photos, videos,
  documents, stickers, voice messages, captions, quotes, link previews, polls,
  edited messages or disappearing messages. ZapWell asks WhatsApp for the
  group's current disappearing-message setting before sharing; if it is on, or
  cannot be checked, nothing is shared. The choice cannot be undone once the
  add starts, and the dialog stays put, with Back and Close disabled, until
  WhatsApp answers. The result names who joined and who could not be added.
  When sharing did not finish, **Try again** resumes it without adding anyone
  twice, only while the result is open; the prepared share or retry token is
  kept for ten minutes, and closing the result discards it. ZapWell does not
  retry a share by itself after reconnecting. When someone's
  privacy settings do not let you add them, or they left the group recently,
  ZapWell names them; send them the
  invite link instead. Sharing group history with the official WhatsApp apps
  has not been verified in live use.
- **Group permissions** has WhatsApp's switches: whether members (not only
  admins) may edit the group's settings, send messages and add other members,
  and whether admins approve new members before they join. A switch moves
  once WhatsApp accepts the change. Requests to join wait on your phone.
- Each member's row has a **…** menu (also on right-click): **Make group
  admin**, **Dismiss as admin**, and **Remove from group**, which asks first.
  Admins are tagged **Group admin**. The group's creator cannot be dismissed
  or removed.

Members who are not admins see **Add members** and **Invite via link** only
when the group lets every member add people or share its link. ZapWell keeps
the link only while the details are open, never on disk.

**Media, links and docs** in the panel lists the photos and videos, the
documents, and the links shared in the chat, newest first: click a photo or a
document to go to its message, or a link to open it in the browser.
The square thumbnails here and along the media viewer's bottom edge show a
centered crop without stretching the picture; opening it shows the full image.
Press Escape to go back to the overview, and again to close the panel. Drag its
edge to change its width. The conversation narrows beside the panel, and when the
window is too tight for the chat list as well, the list steps aside until the
panel closes. In a narrow window the panel is a page of its own: **Back**
returns to the chat. A locked
chat's media is listed only while the locked folder is open.

A person's details also list the groups you are both in, under a heading
such as **3 groups in common**: click one to open it. Groups you left and
locked chats are not listed.

**Development builds** also show a group's description in the panel. You can
select and copy its text, and a long description scrolls. To change the
description, use your phone.

## Links

A phone number in a message is a link: clicking it offers to start a chat
with that number or to copy the number as it is written.

ZapWell registers the `whatsapp:` and `wa:` schemes, so a link that names a
chat opens that chat here. This works from a terminal, a script, or anything
else that hands a link to the desktop.

```sh
xdg-open 'whatsapp://send?phone=20123456789'
zapwell 'https://wa.me/20123456789?text=Invoice%20%23123%20is%20attached'
zapwell +20123456789
zapwell 'https://chat.whatsapp.com/AbCdEf1234567890XyZ'
```

A number on its own, a `wa.me` or `api.whatsapp.com` link, and the
`whatsapp://send?phone=` URI all name the same chat. A `text=` template, which
most shared links carry, lands in the composer without being sent, so you can
edit it or add to it before sending. The composer keeps whatever you were
already typing, and a chat with unsent text of your own keeps it: a template
never replaces a draft you wrote.

A `chat.whatsapp.com` group invite link given to `zapwell` shows the same
invite as clicking it in a message: the group is looked up, and you choose
whether to join.

When ZapWell is already running the link brings its window forward on that
chat rather than starting a second copy, and when it is not it starts and
opens the chat. A running copy of an older ZapWell that cannot open the link
only brings its window forward, and the command says so: quit it and run the
command again. While the app lock is up links wait for the unlock rather than
opening anything the lock hides, and then open in the order they arrived.

A `https://wa.me/...` link opened in a browser still opens WhatsApp Web: the
desktop decides what a web link means, and a browser cannot be told to hand
one link to another app. Use the `whatsapp:` form, or `zapwell`, for that.

An unreadable argument opens nothing and says so, rather than opening a chat
it guessed at.

## Locked chats

**Lock chat** in a chat's right-click menu moves it into a locked folder: it
leaves the chat list, search, and the unread count, and never raises a
notification. The lock syncs with your phone and other linked devices.

Choose **Locked** in the rail on the left, above **Settings**, and type your
local code to open
them; the first time, ZapWell offers to set one up. The code is separate from
your phone's and adds no encryption beyond the encrypted message archive.
Leaving the tab, changing the code, or closing the window hides them again.

## Labels

ZapWell has two kinds of chat labels. **On this computer** labels are yours
alone: their names, colours, and chats stay in the local archive, they never
reach your phone or WhatsApp, and nobody else sees them. **WhatsApp** labels
are part of your WhatsApp account. ZapWell mirrors the labels your phone
already has, so they appear here with the chats assigned to them.

Open **Labels** in any chat's right-click menu and choose **Manage labels…**.
Pick **On this computer** or **WhatsApp** above the name field, then type a
name and choose a colour. The WhatsApp choice shows a note before you create:
the label and its chat assignments will appear on your phone and the other
linked devices, because ZapWell sends them through WhatsApp app state. A local
label is never uploaded.

The manager shows how far the WhatsApp mirror has been checked and offers
**Sync now** while connected. A WhatsApp label can be renamed, recoloured, or
deleted only once the mirror is up to date, and never when WhatsApp says it is
managed there. Rows also say when a label is turned off on the phone, muted
there, or managed by WhatsApp. A label muted on the phone does not change
ZapWell's notifications. ZapWell keeps up to twenty local labels and twenty
WhatsApp labels, as separate limits, and a name cannot be used by both kinds.
Message labels are not synced.

A chat can wear several labels at once. The **Labels** submenu of a chat's
right-click menu lists the WhatsApp labels first, then a separator, then the
local ones, with a checkmark beside the ones the chat wears. Click one to add
or remove it. Adding a chat to a WhatsApp label sends that assignment to your
phone and other linked devices; adding it to a local label stays here.
Deleting a label takes it off every chat and nothing else; the chats keep their
messages.

Once a label exists, a row of label chips appears under the other chips, with
the WhatsApp labels in the phone's order first, a divider, the local labels in
creation order, and a **+** that opens the label manager. Each chip shows its
colour and the number of unread chats wearing it. Pick a label to list only the
chats wearing it, channels included. A label is one more chip: picking it lets
go of **Unread** or **Groups**, and picking one of those lets go of the label.
Like the other chips, it does not narrow search or the archive. Click the
active label chip again, or **All**, to see every chat.

A thin rail runs down the left of the chat list: **Chats** and **Calls**
(`Ctrl+Shift+1` and `Ctrl+Shift+2`, Command on macOS) at the top;
**All unread**, above **Starred**, while two numbers are linked and one of them
has unread chats; **Starred**, **Archived**, **Snoozed**, **Scheduled messages**
(while you have scheduled messages) and **Locked** (while you have archived,
snoozed or locked chats), **Settings**, and your own
picture (the account switcher) at the bottom. The one on screen is lit. The chat list's header keeps its title, **New
chat**, and the button beside it (`Ctrl+B`), which hides the list: the chats'
avatars then fill the rail between its top and bottom buttons. Unread chats
show their badge, hovering names a chat, clicking opens it, and `Ctrl+B` or
the button under **Calls** brings the full list back.
In a short window, scroll the rail to reach its lower buttons. Tab and
Shift+Tab bring the focused button into view, too.

## All unread

With two numbers linked, **All unread** in the rail lists every unread chat
from both in one place, newest first. Each row names its number and shows the
chat's picture, preview, time, unread count, mention mark and mute mark.
Muted chats are listed. Archived, snoozed, locked and channel chats stay out,
as they do from the **Unread** chip; broadcast lists stay in. A number that is
disconnected but still linked keeps its rows, marked **Offline**. The search
field and the **Unread** and **Mentions** chips filter the rows in memory as
you type; they do not scan the message archive.

Opening a row marks that chat read in its own number and opens it there.
Visiting the page marks nothing read and changes no unread count. Back, Escape
or **Chats** returns to the chat list.

## Backup and restore

**Settings > System > Files > Encrypted backup** saves one number's messages to
a file protected by a passphrase you choose, and puts one back. The file holds
messages, chats, contacts, groups, labels, stars, pins, notes, drafts,
scheduled message text, assistant rules and locked chats. It does not hold
downloaded attachments or media, saved stickers, the wallpaper, app or
per-number settings, copies of scheduled attachments, the session keys, AI
transcripts or logs; missing attachments download again from WhatsApp when
they are available.

Choose **Back up…**, read what is included, and type the same passphrase twice.
It needs at least eight characters. Then pick where to save the file, which is
named after the number and the date. ZapWell copies and seals the archive and
then reads the whole file back before it says it is saved. Cancel stops it and
removes the partial file. The passphrase is not stored anywhere: if it is
forgotten, the backup cannot be opened.

Choose **Restore…**, read the warning, pick a `.zwb` file and type its
passphrase. ZapWell checks the file without changing anything and shows the
number, date, version, size and counts it carries. A file made for another
number, or by a newer ZapWell, is marked. **Restore this backup** then stops
ZapWell's background work, keeps the current archive in a recovery folder and
installs the backup, and asks you to quit and start again. Your current archive
is not deleted until the restored one opens; if it does not open, the login
screen offers **Undo the restore** to put the previous one back.

The file is encrypted with your passphrase and cannot be read without it. It is
safe to keep it outside ZapWell's folders, on another disk or in your own
encrypted storage. Do not put it inside ZapWell's configuration, state or cache
folders: the wizard refuses a destination there.

## Notifications and the tray

Closing the window keeps ZapWell linked in the tray, unless **Keep running when
the window closes** is off, which also leaves out the tray icon. On macOS,
closing the window always keeps ZapWell running in the Dock, as other Mac apps
do: click the Dock icon to reopen the window, and turn off **Show in the menu
bar** if you do not want the menu bar icon. With the icon, click it to open its
menu, then choose **Show or hide ZapWell**. On Linux and Windows, click the tray icon to reopen it, and click it
again to hide a window that is in front. Launching the
app again reopens the window on every platform. To quit, use **Quit** in the
tray menu, or **Quit** in the Dock icon's menu on macOS, or on Linux **Quit ZapWell** in the
launcher's right-click menu (KDE Plasma's task manager and application menu,
GNOME's Dash). `Ctrl+Q` (`Command+Q` on macOS) also quits. Adding Alt does
not quit, so `Ctrl+Alt+Q` / `AltGr+Q` stays available for typing `@` on
keyboard layouts that use it. On every platform, `zapwell quit` in a terminal or a script quits
the running copy the same way, and does nothing when none runs. A copy from
before this command is left running, and the command says so and fails.

Fedora Workstation and other GNOME desktops do not show StatusNotifierItem
tray icons without the AppIndicator extension. On Fedora, install and enable
it with:

```sh
sudo dnf install gnome-shell-extension-appindicator
gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com
```

Log out and back in if the icon does not appear. KDE Plasma shows it without
the extension. Until a panel shows the icon, closing the window quits instead
of hiding it, since nothing could bring it back. A start at login waits up to
30 seconds for a panel; if none appears, it opens the window instead of
staying hidden.

With several numbers linked, a notification's title also names the number it
came to. The tray icon shows how many chats are unread, up to 9+. It is white on a dark
panel and black on a light one: on Windows it follows the taskbar, and on Linux
the desktop's colour scheme (GNOME's top bar counts as dark). A Linux desktop
that does not say keeps the green icon. Launchers that support
the Unity Launcher API
show the unread count as a badge on the app icon: KDE Plasma's taskbar, with
**Show badges** enabled in the Task Manager settings, and GNOME's Dash to Dock
or Dash to Panel. Windows overlays a compact unread-message count on ZapWell's
taskbar button while the window is open, using `99+` above 99. Windows must use
its regular taskbar icon size for overlays to appear. The count
does not count toasts remaining in Windows notification history. On macOS, the
Dock icon shows the number of unread chats in a red badge. The icon and
badge stay with the app when its window is closed and reopened. A macOS
source build run through Cargo uses ZapWell's icon too. Starting hidden
lets you open the first window from the menu-bar menu. On Linux and
Windows, notifications show the chat picture. On Linux, Windows, and macOS, a
click on a notification opens the chat at the message it announced. New-message
notifications also offer **Reply**, which opens the chat at that message with
the quote ready and the composer focused. This version has no inline typing in
the notification itself: use the **Reply** button. The action respects the app
lock, asking you to unlock first, and is not offered on calls or snooze returns.
This holds for the 32 most recent tracked notifications on all three platforms;
older notifications remain in system history without a message click listener.
Reading a chat removes its tracked notifications, including Windows toasts.
On Windows, while every display is off, ZapWell leaves new-message notifications
to the phone instead of queuing desktop banners to appear when the display turns on.
Fastframe provides the same delivery and cancellation interface on each platform. macOS
asks once for permission to show notifications. On Linux, a notification that arrives while the
window is open behind others also highlights ZapWell in the taskbar until you
switch to it. GNOME and Hyprland get no highlight: GNOME would show a second
notice, and Hyprland can bring the window to the front instead. Muted chats do not send notifications, and
archived chats stay quiet while they remain archived. A snoozed chat stays quiet too while it is snoozed; when it comes back, ZapWell sends one notification for the return, unless the chat is muted, locked, or archived underneath its snooze. You can change both settings.
With several numbers linked, turning a mouse wheel over your picture moves to
the next or previous number. The bell beside a number in the account switcher
mutes all of that number's notifications while it stays connected, and leaves
its unread chats out of the app icon's badge, as a muted chat's are.

The tray menu lists the six newest unread chats, across every number whose
notifications are on. Each entry shows the chat picture and a one-line preview
of its last message; an incoming group message includes the sender's first
name. Clicking one opens that chat in its number and brings the window up.
When more unread chats remain, **More unread chats** opens the chat list on its
**Unread** chip. With two numbers linked and something unread, it opens
**All unread** instead. Archived, locked, muted, snoozed, and channel chats are
not listed; the unread badge leaves out the same chats.

To keep messages off the screen, turn off **Show message content in
notifications** in Settings: notifications then say only "New message", and
the tray menu's unread section shows only "New message", with no names,
pictures, previews, or **More unread chats**. The same happens while ZapWell is
locked.
To hear less from busy chats, set **Limit repeat notifications** in
**Settings > Chats > Notifications** to direct messages, groups, or both: a chat then
sends one notification, then stays quiet for 10 minutes or until you read it,
here or on another device. In a group, a mention of you or a reply to you always notifies.

Press `Ctrl+/` or click the keyboard button under the composer to list all
shortcuts.

`Ctrl+K` opens the quick switcher, a large dialog sized to the window:
in a tall window its results take about 80 percent of the window
height, and at the smallest heights it fills the window (below the
caption row when the custom title bar is drawn), its results area
always at the full reserved height even for one result, and its width
follows the window up to a cap. Type to find chats (archived ones included,
locked ones never listed), contacts, words and phrases from messages,
and media hits labelled by kind (Photo, Video, Voice message, Document
and the rest), then labels and, with more than one number linked,
accounts, followed by the rail's destinations and a few actions. Each
group has its own heading with a count, and empty groups stay hidden.
Tabs under the search field filter the groups, each labelled with its
result count once the scan lands (while a scan is pending, the tabs it
feeds, All, Words and phrases and Media, show no count yet): All (the
default every time the switcher opens, keeping the grouped list
above), Chats, Contacts, Words and phrases and Media.
Click a tab, cycle with `Ctrl+Tab` and `Ctrl+Shift+Tab`, or jump with
`Ctrl+1` to `Ctrl+5` (All, Chats, Contacts, Words and phrases, Media).
Switching tabs puts the cursor back on the first row, and the arrow
keys then walk only the tab on screen; in All they walk the whole
list across the groups as before. Enter opens the row under the
cursor, or click it; a screen reader announces each row with its
group name, and each tab with its count (Chats and Contacts always
carry theirs; the scan-backed tabs carry theirs once the scan lands)
and whether it is selected.
Escape or `Ctrl+K` again closes it and returns focus to where it was.
`Ctrl+Shift+F` focuses the chat list search, and `Ctrl+F` still searches
the open chat or the settings. Note that `Ctrl+K` searched the chat list
before: use `Ctrl+Shift+F` for that now.

To show or hide ZapWell from anywhere, bind `zapwell toggle` as a global
shortcut in your desktop environment: the command shows the window while
it is hidden and hides it while it is up, and with ZapWell not running
yet it starts the app with its window shown. Hiding needs the tray icon
to bring the window back: on Linux that needs a panel showing the tray
item, and without one hiding does nothing, as closing the window does.
On macOS and Windows ZapWell keeps running in the background, so toggling
works there.

One line per desktop:

- GNOME: **Settings > Keyboard > View and Custom Shortcuts**, add a
  shortcut whose command is `zapwell toggle`.
- KDE Plasma: **System Settings > Shortcuts**, add a global shortcut
  whose command is `zapwell toggle`.
- Windows: PowerToys **Keyboard Manager**, or a shortcut's **Shortcut
  key**, with the target `zapwell toggle`.
- macOS: in the **Shortcuts** app, create a shortcut that runs the shell
  command `zapwell toggle`, then assign it a key combination in its
  details.

## Screen readers

ZapWell announces confirmations, errors, connection changes and history loading
through the screen reader without moving focus. While the app is locked, only
connection and history changes are announced.

Each message, or album, is exposed as one item that reads its sender, text,
time and delivery status, then any quote, forward, edit and reactions; the
first message of a day starts with the day and the first unread one with
Unread.

The messages form one list, named for the chat, such as "Messages with Ada" or
"Messages in Rust Berlin", and each message, or album, reports its position in
it. The list is a single Tab stop: Alt+2 (Control+2 on macOS) also moves there.
In the list, Up and Down move one item, Home and End go to the oldest loaded
and the newest message, and PgUp and PgDn move about a screen; Home on the
oldest loaded message loads older history. The current message stays put when
new messages arrive, and follows when ZapWell itself takes you to a message:
the next voice message playing on, a quoted message, or a search result. After
keyboard navigation it is outlined like any other focused control.

Shift+F10 opens the current message's menu with focus on its first item; Tab,
Shift+Tab, Up and Down move through the menu, and Escape closes it and returns
to the list. The Applications key does not work yet: egui does not report it.
In this menu, as in any other, typing a letter moves to the next item whose
name starts with it without choosing it, and the same letter again moves on.
Opened from the keyboard, the menu also lists a card's buttons, so none of them
needs the pointer, and what is about the message rather than in it: going to
the replied message and the sender's info in a group. The right-click menu is
unchanged. In the list, R replies to the current message and moves to the
message input, E reacts to it, C copies its text (or a downloaded picture), F
forwards it, G goes to the message it replies to, Delete (on a Mac, Delete or
Fn+Delete) asks to delete it for you, and Shift+Delete asks to delete it for
everyone, with the same dialog as the menu, when that is allowed; otherwise it
says why.
These keys wait while the chat selects messages. A call in the chat has only a
menu to call back, which Space and Enter open too.

In the chat view, Tab moves through the message input and its buttons, phone
numbers in messages, chat search, the chat info panel, the message list, the
rail, the chat list's header, search and the chat filters, then returns to the
input. Shift+Tab goes back; hidden controls are skipped. Single messages,
reactions and chat rows are not stops. The React, Reply and Forward buttons
that appear beside a hovered message are for the pointer only; keyboard and
screen-reader users reach them from the message menu. Alt+Up/Down switches
conversations.
