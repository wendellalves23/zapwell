//! The phone's WhatsApp labels: reading its verified view, mirroring it in the
//! archive, applying live app-state events, and sending the writes the reader
//! explicitly asked for.
//!
//! Local labels never enter this module and are never uploaded. A WhatsApp
//! label is mirrored under the `wa:` prefix in the model, while the archive
//! keeps the phone's id exactly. Memberships keep both the canonical chat used
//! to show them and the exact JID the wire named, because a removal must match
//! that JID.
//!
//! All protocol types stay here; the interface only sees [`crate::model::Label`]
//! and [`crate::model::LabelSyncState`]. Nothing here logs label names, wire
//! ids, or JIDs.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use whatsapp_rust::prelude::{Jid, wa};
use whatsapp_rust::types::events as wa_events;
use whatsapp_rust::waproto::protobuf::{Enumeration as _, MessageField};
use whatsapp_rust::{
    AppStateError, ChatLabel, ChatLabelsRebuild, ChatLabelsSyncState, ChatLabelsView,
};

use super::{Event, LinkStatus, RuntimeEvent, Worker};
use crate::archive::Archive;
use crate::archive::{WIRE_LABEL_COLORS, WIRE_LABEL_LIMIT, WaLabelRow, WaMembershipRow};
use crate::model::{Label, LabelSyncState, WIRE_LABEL_PREFIX, WireLabel};

/// The error key the interface translates when a WhatsApp write fails.
pub(super) const LABEL_WRITE_FAILED: &str = "Could not change a WhatsApp label.";
/// The error key the interface translates while the phone's labels are not
/// verified yet.
pub(super) const LABEL_NOT_READY: &str =
    "WhatsApp labels are not ready yet. Try again once they finish syncing.";

/// How long after a connection the first view waits, so the collection has a
/// chance to finish its first page.
const CONNECT_DELAY: Duration = Duration::from_secs(2);
/// A full-sync stream of label events becomes one view after this quiet spell.
const FULL_SYNC_DEBOUNCE: Duration = Duration::from_secs(2);
/// First retry after a partial view, doubling to [`PARTIAL_RETRY_MAX`].
const PARTIAL_RETRY_START: Duration = Duration::from_secs(5);
const PARTIAL_RETRY_MAX: Duration = Duration::from_secs(60);
/// First retry after an uninitialized or failed view, doubling to
/// [`REBUILD_RETRY_MAX`].
const REBUILD_RETRY_START: Duration = Duration::from_secs(30);
const REBUILD_RETRY_MAX: Duration = Duration::from_secs(15 * 60);
/// The wire's `ListType.CUSTOM` value.
const LIST_TYPE_CUSTOM: i32 = 5;

/// The mirror's runtime state for one account. The archive keeps what survives
/// a restart; this keeps what does not.
pub(crate) struct State {
    sync: LabelSyncState,
    /// Changed whenever a view or rebuild is issued, so a late answer from an
    /// older connection or request is ignored.
    generation: u64,
    view_in_flight: bool,
    rebuild_in_flight: bool,
    /// A view was requested while one was in flight.
    view_again: bool,
    /// A rebuild was requested while a view or rebuild was in flight.
    rebuild_pending: bool,
    /// A complete replace arrived while a write was in flight. The next view
    /// after the queue drains replaces the optimistic mirror.
    deferred_replace: bool,
    /// A reconcile is owed even if the link is down; it runs on reconnect.
    reconcile_pending: bool,
    /// The sync state to restore when a check defers its replace.
    prior_sync: LabelSyncState,
    /// Counts applied live label mutations. A complete view whose baseline
    /// epoch is no longer current is stale and must not replace the mirror.
    event_epoch: u64,
    /// The event epoch when the newest view or rebuild was requested.
    view_epoch: u64,
    next_view: Option<Instant>,
    next_rebuild: Option<Instant>,
    view_backoff: Duration,
    rebuild_backoff: Duration,
    first_tick: bool,
    /// Writes in the order the reader made them.
    writes: VecDeque<WriteJob>,
    write_in_flight: Option<u64>,
    write_sequence: u64,
    /// Ignored events, counted only so a debug line can say something moved.
    ignored_message_associations: u64,
    ignored_sublists: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            sync: LabelSyncState::Unknown,
            generation: 0,
            view_in_flight: false,
            rebuild_in_flight: false,
            view_again: false,
            rebuild_pending: false,
            deferred_replace: false,
            reconcile_pending: false,
            prior_sync: LabelSyncState::Unknown,
            event_epoch: 0,
            view_epoch: 0,
            next_view: None,
            next_rebuild: None,
            view_backoff: PARTIAL_RETRY_START,
            rebuild_backoff: REBUILD_RETRY_START,
            first_tick: true,
            writes: VecDeque::new(),
            write_in_flight: None,
            write_sequence: 0,
            ignored_message_associations: 0,
            ignored_sublists: 0,
        }
    }
}

impl State {
    fn has_writes(&self) -> bool {
        self.write_in_flight.is_some() || !self.writes.is_empty()
    }

    fn on_connected(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.view_in_flight = false;
        self.rebuild_in_flight = false;
        self.view_again = false;
        self.rebuild_pending = false;
        self.deferred_replace = false;
        self.view_backoff = PARTIAL_RETRY_START;
        self.rebuild_backoff = REBUILD_RETRY_START;
        // A reconcile owed while the link was down runs at once; the first
        // check otherwise waits for the collection's first page.
        let owed = self.reconcile_pending;
        self.reconcile_pending = false;
        self.next_view = Some(if owed {
            Instant::now()
        } else {
            Instant::now() + CONNECT_DELAY
        });
        self.next_rebuild = None;
    }

    /// Returns the state to restore when a check was running: a disconnect
    /// must not leave the interface showing "Checking" forever.
    fn on_disconnected(&mut self) -> Option<LabelSyncState> {
        let restore = (self.sync == LabelSyncState::Checking).then_some(self.prior_sync);
        self.generation = self.generation.wrapping_add(1);
        self.view_in_flight = false;
        self.rebuild_in_flight = false;
        self.view_again = false;
        self.rebuild_pending = false;
        self.deferred_replace = false;
        self.next_view = None;
        self.next_rebuild = None;
        if let Some(state) = restore {
            self.sync = state;
        }
        restore
    }
}

/// One outbound change, in the order it was queued.
enum WriteJob {
    /// A create or edit: the full `LABEL_EDIT` value comes from the row.
    Label { row: WaLabelRow },
    /// A label deletion through the library's typed helper.
    Delete { wire_id: String },
    /// One chat's association changes, sent in this order under one queue
    /// entry.
    Associations { ops: Vec<AssociationOp> },
}

/// A queued job names a label and a chat JID: keep both out of Debug.
impl std::fmt::Debug for WriteJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Label { row } => f.debug_struct("Label").field("row", row).finish(),
            Self::Delete { .. } => f.debug_struct("Delete").finish(),
            Self::Associations { ops } => f.debug_struct("Associations").field("ops", ops).finish(),
        }
    }
}

enum AssociationOp {
    Add { label: String, jid: String },
    Remove { label: String, jid: String },
}

/// An association names a label and a chat JID: keep both out of Debug.
impl std::fmt::Debug for AssociationOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Add { .. } => f.debug_struct("Add").finish(),
            Self::Remove { .. } => f.debug_struct("Remove").finish(),
        }
    }
}

/// Every label the interface shows: the phone's first in its order, then the
/// local ones in creation order.
pub(super) fn all(archive: &Archive) -> Vec<Label> {
    let mut labels = Vec::new();
    if let Ok(wire) = archive.wire_labels() {
        labels.extend(wire.iter().map(label_from_wire));
    }
    if let Ok(local) = archive.labels() {
        labels.extend(local);
    }
    labels
}

fn label_from_wire(row: &WaLabelRow) -> Label {
    Label {
        id: format!("{WIRE_LABEL_PREFIX}{}", row.wire_id),
        name: row.name.clone(),
        color_hex: row.color.clone(),
        created_at: row.updated_at,
        wire: Some(WireLabel {
            wire_id: row.wire_id.clone(),
            color_index: row.color_index,
            order_index: row.order_index,
            active: row.active,
            immutable: row.immutable,
            muted_until_ms: row.mute_end_time_ms,
        }),
    }
}

fn now_ms() -> i64 {
    crate::util::now().saturating_mul(1000)
}

/// A live mutation is newer only when both timestamps are known and it is
/// strictly later. An absent timestamp cannot be ordered, so it is applied.
fn event_is_newer(incoming: Option<i64>, stored: Option<i64>) -> bool {
    match (incoming, stored) {
        (Some(incoming), Some(stored)) => incoming > stored,
        _ => true,
    }
}

/// What a label edit keeps of the stored row when the event omits a field.
fn merge_label_edit(
    wire_id: &str,
    action: &wa::sync_action_value::LabelEditAction,
    old: WaLabelRow,
    now_ms: i64,
    action_timestamp_ms: Option<i64>,
) -> WaLabelRow {
    WaLabelRow {
        wire_id: wire_id.to_owned(),
        name: action.name.clone().unwrap_or(old.name),
        color_index: action.color.or(old.color_index),
        color: String::new(),
        order_index: action.order_index.or(old.order_index),
        active: action.is_active.unwrap_or(old.active),
        immutable: action.is_immutable.unwrap_or(old.immutable),
        predefined_id: action.predefined_id.or(old.predefined_id),
        list_type: action.r#type.map(|kind| kind.to_i32()).or(old.list_type),
        mute_end_time_ms: action.mute_end_time_ms.or(old.mute_end_time_ms),
        action_timestamp_ms: action_timestamp_ms.or(old.action_timestamp_ms),
        updated_at: now_ms,
    }
}

/// The library's own rule: a custom label is `ListType.CUSTOM`, or a legacy
/// row with neither a predefined id nor a non-custom type.
fn is_custom_label(wire_id: &str, action: &wa::sync_action_value::LabelEditAction) -> bool {
    let mut probe = ChatLabel::new(wire_id, "");
    probe.predefined_id = action.predefined_id;
    probe.list_type = action.r#type.map(|kind| kind.to_i32());
    probe.is_custom()
}

/// The nearest WhatsApp palette index for a `#rrggbb` colour. The manager will
/// offer the palette itself; this keeps a local preset or pasted colour from
/// making an invalid wire value.
fn wire_color_index(color_hex: &str) -> i32 {
    if let Some(index) = WIRE_LABEL_COLORS
        .iter()
        .position(|candidate| candidate.eq_ignore_ascii_case(color_hex))
    {
        return index as i32;
    }
    let Some(rgb) = hex_rgb(color_hex) else {
        return 0;
    };
    WIRE_LABEL_COLORS
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| Some((index, hex_rgb(candidate)?)))
        .min_by_key(|(_, candidate)| color_distance(rgb, *candidate))
        .map(|(index, _)| index as i32)
        .unwrap_or(0)
}

fn hex_rgb(hex: &str) -> Option<(u32, u32, u32)> {
    let raw = hex.trim().trim_start_matches('#');
    let expanded = match raw.len() {
        3 => raw.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => raw.to_owned(),
        _ => return None,
    };
    if !expanded.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some((
        u32::from_str_radix(&expanded[0..2], 16).ok()?,
        u32::from_str_radix(&expanded[2..4], 16).ok()?,
        u32::from_str_radix(&expanded[4..6], 16).ok()?,
    ))
}

fn color_distance(a: (u32, u32, u32), b: (u32, u32, u32)) -> u32 {
    let channel = |x: u32, y: u32| {
        let d = x.abs_diff(y);
        d * d
    };
    channel(a.0, b.0) + channel(a.1, b.1) + channel(a.2, b.2)
}

/// The labels a chat gains and loses when its wire selection changes.
fn partition_wire(current: &HashSet<String>, requested: &[String]) -> (Vec<String>, Vec<String>) {
    let requested_set: HashSet<&str> = requested.iter().map(String::as_str).collect();
    let adds = requested
        .iter()
        .filter(|wire_id| !current.contains(*wire_id))
        .cloned()
        .collect();
    let removes = current
        .iter()
        .filter(|wire_id| !requested_set.contains(wire_id.as_str()))
        .cloned()
        .collect();
    (adds, removes)
}

/// The stored memberships a chat's new selection removes. Unknown and
/// built-in labels are not the reader's custom labels; their rows stay.
fn wire_removals<'a>(
    stored: &'a [WaMembershipRow],
    known: &HashSet<String>,
    requested: &HashSet<&str>,
) -> Vec<&'a WaMembershipRow> {
    stored
        .iter()
        .filter(|row| known.contains(&row.label) && !requested.contains(row.label.as_str()))
        .collect()
}

/// The full `LABEL_EDIT` value, preserving every field the mirror knows.
fn label_edit_value(row: &WaLabelRow, timestamp_ms: i64) -> wa::SyncActionValue {
    let mut action = wa::sync_action_value::LabelEditAction::default();
    action.name = Some(row.name.clone());
    action.color = row.color_index;
    action.deleted = Some(false);
    action.order_index = row.order_index;
    action.is_active = Some(row.active);
    action.r#type = Some(wa::sync_action_value::label_edit_action::ListType::CUSTOM);
    action.predefined_id = row.predefined_id;
    action.is_immutable = Some(row.immutable);
    action.mute_end_time_ms = row.mute_end_time_ms;

    let mut value = wa::SyncActionValue::default();
    value.label_edit_action = MessageField::some(action);
    value.timestamp = Some(timestamp_ms);
    value
}

/// Whether two mirrored label rows say the same thing. `updated_at` is only
/// when we imported it, so it does not count.
fn same_label_content(a: &WaLabelRow, b: &WaLabelRow) -> bool {
    a.wire_id == b.wire_id
        && a.name == b.name
        && a.color_index == b.color_index
        && a.order_index == b.order_index
        && a.active == b.active
        && a.immutable == b.immutable
        && a.predefined_id == b.predefined_id
        && a.list_type == b.list_type
        && a.mute_end_time_ms == b.mute_end_time_ms
        && a.action_timestamp_ms == b.action_timestamp_ms
}

impl Worker {
    /// Whether a model label id names one of the phone's labels.
    pub(super) fn is_wire_label_id(id: &str) -> bool {
        id.starts_with(WIRE_LABEL_PREFIX)
    }

    fn label_can_check(&self) -> bool {
        self.client.is_some() && matches!(self.status, LinkStatus::Connected)
    }

    fn label_can_write(&self) -> bool {
        self.label_can_check() && self.label_sync.sync == LabelSyncState::Synced
    }

    fn set_label_sync(&mut self, state: LabelSyncState) {
        if self.label_sync.sync != state {
            self.label_sync.sync = state;
            self.emit(Event::LabelSync(state));
        }
    }

    fn label_error(&self, key: &str) {
        self.emit(Event::Error(key.to_owned()));
    }

    /// The interface sees labels and the chats wearing them together.
    fn emit_labels_changed(&mut self) {
        self.emit_chats();
    }

    /// A live mutation changed the mirror: a complete view already in flight
    /// predates it and must not replace the newer rows.
    fn note_label_event(&mut self) {
        self.label_sync.event_epoch = self.label_sync.event_epoch.wrapping_add(1);
    }

    /// Drops everything the old account's label session owned. The archive is
    /// cleared by the logout itself; no queued write or completion may reach
    /// the next account.
    pub(super) fn labels_reset(&mut self) {
        let generation = self.label_sync.generation.wrapping_add(1);
        let write_sequence = self.label_sync.write_sequence;
        self.label_sync = State::default();
        // Keep both cursors ahead of anything the old session could still
        // report on a relink that reuses the account session.
        self.label_sync.generation = generation;
        self.label_sync.write_sequence = write_sequence;
        self.emit(Event::LabelSync(LabelSyncState::Unknown));
    }

    fn label_canonical_rows(
        &self,
        view: &ChatLabelsView,
    ) -> (Vec<WaLabelRow>, Vec<WaMembershipRow>) {
        let now = now_ms();
        let labels = view
            .labels
            .iter()
            .map(|label| WaLabelRow {
                wire_id: label.id.clone(),
                name: label.name.clone(),
                color_index: label.color,
                color: String::new(),
                order_index: label.order_index,
                active: label.is_active.unwrap_or(true),
                immutable: label.is_immutable.unwrap_or(false),
                predefined_id: label.predefined_id,
                list_type: label.list_type,
                mute_end_time_ms: label.mute_end_time_ms,
                action_timestamp_ms: label.action_timestamp_ms,
                updated_at: now,
            })
            .collect();
        let memberships = view
            .memberships
            .iter()
            .map(|membership| WaMembershipRow {
                label: membership.label_id.clone(),
                chat: self.canonical(&membership.chat_jid),
                jid: membership.chat_jid.to_string(),
                action_timestamp_ms: membership.action_timestamp_ms,
            })
            .collect();
        (labels, memberships)
    }

    /// Whether replacing the mirror would change what the interface shows.
    /// One read of every row avoids a per-chat query on the worker thread.
    fn label_mirror_differs(
        &self,
        labels: &[WaLabelRow],
        memberships: &[WaMembershipRow],
    ) -> crate::archive::Result<bool> {
        let old = self.archive.wire_labels()?;
        let old_memberships = self.archive.wire_memberships()?;
        if old.len() != labels.len() || old_memberships.len() != memberships.len() {
            return Ok(true);
        }
        let old_by_id: std::collections::HashMap<&str, &WaLabelRow> =
            old.iter().map(|row| (row.wire_id.as_str(), row)).collect();
        if labels.iter().any(|row| {
            old_by_id
                .get(row.wire_id.as_str())
                .is_none_or(|old| !same_label_content(old, row))
        }) {
            return Ok(true);
        }
        let mut old_rows: Vec<(&str, &str, &str, Option<i64>)> = old_memberships
            .iter()
            .map(|row| {
                (
                    row.label.as_str(),
                    row.chat.as_str(),
                    row.jid.as_str(),
                    row.action_timestamp_ms,
                )
            })
            .collect();
        let mut new_rows: Vec<(&str, &str, &str, Option<i64>)> = memberships
            .iter()
            .map(|row| {
                (
                    row.label.as_str(),
                    row.chat.as_str(),
                    row.jid.as_str(),
                    row.action_timestamp_ms,
                )
            })
            .collect();
        old_rows.sort_unstable();
        new_rows.sort_unstable();
        Ok(old_rows != new_rows)
    }

    fn replace_label_mirror(&mut self, view: &ChatLabelsView) -> Option<bool> {
        let (labels, memberships) = self.label_canonical_rows(view);
        match self.label_mirror_differs(&labels, &memberships) {
            Ok(changed) => {
                if let Err(error) = self.archive.replace_wa_labels(&labels, &memberships) {
                    log::warn!("could not replace the WhatsApp label mirror: {error}");
                    self.labels_unavailable();
                    return None;
                }
                Some(changed)
            }
            Err(error) => {
                log::warn!("could not read the WhatsApp label mirror: {error}");
                self.labels_unavailable();
                None
            }
        }
    }

    fn merge_label_mirror(&mut self, view: &ChatLabelsView) -> bool {
        let (labels, memberships) = self.label_canonical_rows(view);
        let mut changed = false;
        for label in &labels {
            let differs = self
                .archive
                .wire_label_row(&label.wire_id)
                .is_ok_and(|old| old.is_none_or(|old| !same_label_content(&old, label)));
            if differs {
                if let Err(error) = self.archive.upsert_wa_label(label) {
                    log::warn!("could not merge a WhatsApp label: {error}");
                    continue;
                }
                changed = true;
            }
        }
        for membership in &memberships {
            match self.archive.set_wa_membership(
                &membership.label,
                &membership.chat,
                &membership.jid,
                true,
                membership.action_timestamp_ms,
            ) {
                Ok(updated) => changed |= updated,
                Err(error) => log::warn!("could not merge a WhatsApp label membership: {error}"),
            }
        }
        changed
    }

    /// A verified view replaces the whole mirror, including deleting labels
    /// and memberships the phone no longer has.
    fn apply_labels_view(&mut self, view: ChatLabelsView) {
        match view.sync_state {
            ChatLabelsSyncState::Synced { .. } => {
                if self.label_sync.event_epoch != self.label_sync.view_epoch {
                    // A live label event landed after this snapshot was read;
                    // replacing with it would undo the newer mutation.
                    let previous = self.label_sync.prior_sync;
                    self.set_label_sync(previous);
                    self.label_sync.view_again = true;
                    return;
                }
                if self.label_sync.has_writes() {
                    self.label_sync.deferred_replace = true;
                    let previous = self.label_sync.prior_sync;
                    self.set_label_sync(previous);
                    return;
                }
                let changed = match self.replace_label_mirror(&view) {
                    Some(changed) => changed,
                    None => return,
                };
                self.label_sync.view_backoff = PARTIAL_RETRY_START;
                self.label_sync.rebuild_backoff = REBUILD_RETRY_START;
                self.label_sync.next_view = None;
                self.label_sync.next_rebuild = None;
                self.set_label_sync(LabelSyncState::Synced);
                if changed {
                    self.emit_labels_changed();
                }
            }
            ChatLabelsSyncState::Partial { .. } => {
                let changed = self.merge_label_mirror(&view);
                self.label_sync.next_view = Some(Instant::now() + self.label_sync.view_backoff);
                self.label_sync.view_backoff =
                    (self.label_sync.view_backoff * 2).min(PARTIAL_RETRY_MAX);
                self.set_label_sync(LabelSyncState::Partial);
                if changed {
                    self.emit_labels_changed();
                }
            }
            ChatLabelsSyncState::Uninitialized => self.labels_unavailable(),
            _ => self.labels_unavailable(),
        }
    }

    fn labels_unavailable(&mut self) {
        self.set_label_sync(LabelSyncState::Unavailable);
        if self.label_can_check() {
            self.label_sync.next_rebuild = Some(Instant::now() + self.label_sync.rebuild_backoff);
            self.label_sync.rebuild_backoff =
                (self.label_sync.rebuild_backoff * 2).min(REBUILD_RETRY_MAX);
        }
    }

    /// Runs at each worker tick. The first tick schedules the start-up check;
    /// later ticks start whichever check or rebuild is due.
    pub(super) fn pump_labels(&mut self) {
        let now = Instant::now();
        if self.label_sync.first_tick {
            self.label_sync.first_tick = false;
            if self.label_can_check() {
                self.label_sync.next_view = Some(now);
            }
        }
        let view_due = self.label_sync.next_view.is_some_and(|at| at <= now);
        if view_due && self.label_can_check() {
            self.label_sync.next_view = None;
            self.request_label_view();
        }
        let rebuild_due = self.label_sync.next_rebuild.is_some_and(|at| at <= now);
        if rebuild_due && self.label_can_check() {
            self.label_sync.next_rebuild = None;
            self.request_label_rebuild();
        }
    }

    /// Schedules a check soon, for a caller that observed a change.
    fn schedule_label_view(&mut self) {
        if !self.label_can_check() {
            // The link is down: the mirror is no longer verified, and the
            // check runs on reconnect.
            self.label_sync.reconcile_pending = true;
            return;
        }
        if self.label_sync.view_in_flight {
            self.label_sync.view_again = true;
        } else {
            self.label_sync.next_view = Some(Instant::now());
        }
    }

    /// A full-sync burst becomes one view after the events go quiet.
    fn debounce_label_view(&mut self) {
        if self.label_can_check() {
            self.label_sync.next_view = Some(Instant::now() + FULL_SYNC_DEBOUNCE);
        } else {
            self.label_sync.reconcile_pending = true;
        }
    }

    fn request_label_view(&mut self) {
        if self.label_sync.view_in_flight {
            self.label_sync.view_again = true;
            return;
        }
        if self.label_sync.rebuild_in_flight {
            // A view asked for while the snapshot rebuilds does not need a
            // second full rebuild; read its result and follow up with a view.
            self.label_sync.view_again = true;
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        if !matches!(self.status, LinkStatus::Connected) {
            return;
        }
        self.label_sync.prior_sync = self.label_sync.sync;
        self.label_sync.view_epoch = self.label_sync.event_epoch;
        self.label_sync.generation = self.label_sync.generation.wrapping_add(1);
        let generation = self.label_sync.generation;
        let session = self.account_session;
        self.label_sync.view_in_flight = true;
        self.label_sync.view_again = false;
        self.label_sync.next_view = None;
        self.set_label_sync(LabelSyncState::Checking);
        let sender = self.wa_sender.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let result = client.labels().view().await;
            let _ = sender.send(RuntimeEvent::LabelView {
                session,
                generation,
                result,
            });
            waker.wake();
        });
    }

    fn request_label_rebuild(&mut self) {
        if self.label_sync.has_writes() {
            self.label_sync.rebuild_pending = true;
            return;
        }
        if self.label_sync.view_in_flight || self.label_sync.rebuild_in_flight {
            self.label_sync.rebuild_pending = true;
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        if !matches!(self.status, LinkStatus::Connected) {
            return;
        }
        self.label_sync.prior_sync = self.label_sync.sync;
        self.label_sync.view_epoch = self.label_sync.event_epoch;
        self.label_sync.generation = self.label_sync.generation.wrapping_add(1);
        let generation = self.label_sync.generation;
        let session = self.account_session;
        self.label_sync.rebuild_in_flight = true;
        self.label_sync.rebuild_pending = false;
        self.label_sync.next_rebuild = None;
        self.set_label_sync(LabelSyncState::Checking);
        let sender = self.wa_sender.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let result = client.labels().rebuild().await;
            let _ = sender.send(RuntimeEvent::LabelRebuilt {
                session,
                generation,
                result,
            });
            waker.wake();
        });
    }

    pub(super) fn labels_connected(&mut self) {
        self.label_sync.on_connected();
        self.start_next_label_write();
    }

    pub(super) fn labels_disconnected(&mut self) {
        if let Some(state) = self.label_sync.on_disconnected() {
            self.emit(Event::LabelSync(state));
        }
    }

    pub(super) fn labels_offline_sync_completed(&mut self) {
        self.schedule_label_view();
    }

    pub(super) fn labels_app_state_sync_failed(&mut self, failed: &wa_events::AppStateSyncFailed) {
        let regular = failed
            .fatal
            .iter()
            .chain(failed.retryable.iter())
            .chain(failed.skipped.iter())
            .any(|collection| collection == "regular");
        if regular {
            self.schedule_label_view();
        }
    }

    pub(super) fn labels_view_done(
        &mut self,
        session: u64,
        generation: u64,
        result: Result<ChatLabelsView, AppStateError>,
    ) {
        if session != self.account_session {
            return;
        }
        if generation != self.label_sync.generation || !self.label_sync.view_in_flight {
            return;
        }
        self.label_sync.view_in_flight = false;
        match result {
            Ok(view) => self.apply_labels_view(view),
            Err(_) => {
                log::debug!("label sync: view failed");
                self.labels_unavailable();
            }
        }
        if self.label_sync.rebuild_pending {
            self.label_sync.rebuild_pending = false;
            self.request_label_rebuild();
        } else if self.label_sync.view_again {
            self.label_sync.view_again = false;
            self.request_label_view();
        }
    }

    pub(super) fn labels_rebuild_done(
        &mut self,
        session: u64,
        generation: u64,
        result: Result<ChatLabelsRebuild, AppStateError>,
    ) {
        if session != self.account_session {
            return;
        }
        if generation != self.label_sync.generation || !self.label_sync.rebuild_in_flight {
            return;
        }
        self.label_sync.rebuild_in_flight = false;
        match result {
            Ok(rebuilt) => {
                let complete = rebuilt.is_complete();
                if complete {
                    self.apply_labels_view(rebuilt.view);
                } else {
                    log::debug!("label sync: rebuild was not complete");
                    self.labels_unavailable();
                }
            }
            Err(_) => {
                log::debug!("label sync: rebuild failed");
                self.labels_unavailable();
            }
        }
        if self.label_sync.view_again {
            self.label_sync.view_again = false;
            self.request_label_view();
        } else if self.label_sync.rebuild_pending {
            self.label_sync.rebuild_pending = false;
            self.request_label_rebuild();
        }
    }

    pub(super) fn labels_edit_update(&mut self, update: &wa_events::LabelEditUpdate) {
        let wire_id = update.label_id.as_str();
        let action = &update.action;
        let action_timestamp = update.action_timestamp.map(|at| at.as_millis());
        let old = match self.archive.wire_label_row(wire_id) {
            Ok(old) => old,
            Err(error) => {
                log::warn!("could not read a WhatsApp label: {error}");
                return;
            }
        };
        if old
            .as_ref()
            .is_some_and(|old| !event_is_newer(action_timestamp, old.action_timestamp_ms))
        {
            if update.from_full_sync {
                self.debounce_label_view();
            }
            return;
        }
        self.note_label_event();
        if action.deleted == Some(true) {
            match self.archive.delete_wa_label(wire_id) {
                Ok(true) => self.emit_labels_changed(),
                Ok(false) => {}
                Err(error) => log::warn!("could not delete a WhatsApp label: {error}"),
            }
            if update.from_full_sync {
                self.debounce_label_view();
            }
            return;
        }
        if !is_custom_label(wire_id, action) {
            // A built-in list reached the custom mirror: drop any old row and
            // ignore it. It is not one of the reader's labels.
            if let Ok(true) = self.archive.delete_wa_label(wire_id) {
                self.emit_labels_changed();
            }
            if update.from_full_sync {
                self.debounce_label_view();
            }
            return;
        }
        // A definition arrives before its name on some full-sync paths; a row
        // with no name is not a label the reader can use. Ask the verified
        // view instead of creating a blank entry.
        let missing_name = old.is_none()
            && action
                .name
                .as_deref()
                .is_none_or(|name| name.trim().is_empty());
        if missing_name {
            self.schedule_label_view();
            return;
        }
        let row = merge_label_edit(
            wire_id,
            action,
            old.clone().unwrap_or_default(),
            now_ms(),
            action_timestamp,
        );
        let changed = old
            .as_ref()
            .is_none_or(|before| !same_label_content(before, &row));
        if let Err(error) = self.archive.upsert_wa_label(&row) {
            log::warn!("could not store a WhatsApp label: {error}");
            return;
        }
        if changed {
            self.emit_labels_changed();
        }
        if update.from_full_sync {
            self.debounce_label_view();
        }
    }

    pub(super) fn labels_association_update(&mut self, update: &wa_events::LabelAssociationUpdate) {
        if update.label_id.is_empty() {
            return;
        }
        let Some(present) = update.action.labeled else {
            // An association action without the flag says nothing about the
            // chat; never take it as a removal.
            return;
        };
        let jid = update.chat_jid.to_string();
        let chat = self.canonical(&update.chat_jid);
        let timestamp = update.action_timestamp.map(|at| at.as_millis());
        let stored = match self.archive.wire_chat_label_rows(&chat) {
            Ok(rows) => rows
                .into_iter()
                .find(|row| row.label == update.label_id && row.jid == jid),
            Err(error) => {
                log::warn!("could not read a WhatsApp label membership: {error}");
                return;
            }
        };
        if stored
            .as_ref()
            .is_some_and(|row| !event_is_newer(timestamp, row.action_timestamp_ms))
        {
            if update.from_full_sync {
                self.debounce_label_view();
            }
            return;
        }
        self.note_label_event();
        match self
            .archive
            .set_wa_membership(&update.label_id, &chat, &jid, present, timestamp)
        {
            Ok(true) => {
                self.emit_labels_changed();
            }
            Ok(false) => {}
            Err(error) => log::warn!("could not store a WhatsApp label membership: {error}"),
        }
        if update.from_full_sync {
            self.debounce_label_view();
        }
    }

    pub(super) fn labels_ignore_message_association(
        &mut self,
        _update: &wa_events::MessageLabelAssociationUpdate,
    ) {
        self.label_sync.ignored_message_associations =
            self.label_sync.ignored_message_associations.wrapping_add(1);
        log::debug!(
            "label sync: ignored message label updates ({})",
            self.label_sync.ignored_message_associations
        );
    }

    pub(super) fn labels_ignore_sublist(&mut self, _update: &wa_events::LabelSublistUpdate) {
        self.label_sync.ignored_sublists = self.label_sync.ignored_sublists.wrapping_add(1);
        log::debug!(
            "label sync: ignored label sublist updates ({})",
            self.label_sync.ignored_sublists
        );
    }

    // --- outbound ---------------------------------------------------------

    pub(super) fn create_label_sync(&mut self, name: String, color_hex: String, sync: bool) {
        if sync {
            self.create_wire_label(&name, &color_hex);
        } else {
            self.create_label(name, color_hex);
        }
    }

    pub(super) fn refresh_labels(&mut self) {
        if self.label_sync.sync == LabelSyncState::Unavailable {
            // A manual refresh is the reader asking to try again now, not
            // another wait on the automatic backoff.
            self.label_sync.rebuild_backoff = REBUILD_RETRY_START;
            self.label_sync.next_rebuild = Some(Instant::now());
            if self.label_can_check() && !self.label_sync.has_writes() {
                self.request_label_rebuild();
            }
        } else {
            self.schedule_label_view();
        }
    }

    /// Whether a name is taken across both the phone's labels and the local
    /// ones. `except` is the wire id an edit keeps.
    fn wire_name_taken(&self, name: &str, except: Option<&str>) -> crate::archive::Result<bool> {
        let folded = name.to_lowercase();
        if self
            .archive
            .labels()?
            .iter()
            .any(|label| label.name.to_lowercase() == folded)
        {
            return Ok(true);
        }
        Ok(self.archive.wire_labels()?.iter().any(|label| {
            Some(label.wire_id.as_str()) != except && label.name.to_lowercase() == folded
        }))
    }

    fn create_wire_label(&mut self, name: &str, color_hex: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if !self.label_can_write() {
            self.label_error(LABEL_NOT_READY);
            return;
        }
        match self.archive.wire_label_count() {
            Ok(count) if count < WIRE_LABEL_LIMIT => {}
            Ok(_) => return,
            Err(error) => {
                log::warn!("could not count the WhatsApp labels: {error}");
                return;
            }
        }
        match self.wire_name_taken(name, None) {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => {
                log::warn!("could not check the WhatsApp label names: {error}");
                return;
            }
        }
        let timestamp = now_ms();
        let wire_id = match self.archive.next_wire_label_id(timestamp) {
            Ok(id) => id,
            Err(error) => {
                log::warn!("could not allocate a WhatsApp label id: {error}");
                return;
            }
        };
        let order = match self.archive.next_wire_order() {
            Ok(order) => order,
            Err(error) => {
                log::warn!("could not allocate a WhatsApp label order: {error}");
                return;
            }
        };
        let row = WaLabelRow {
            wire_id,
            name: name.to_owned(),
            color_index: Some(wire_color_index(color_hex)),
            color: String::new(),
            order_index: Some(order),
            active: true,
            immutable: false,
            predefined_id: None,
            list_type: Some(LIST_TYPE_CUSTOM),
            mute_end_time_ms: None,
            action_timestamp_ms: Some(timestamp),
            updated_at: timestamp,
        };
        if let Err(error) = self.archive.upsert_wa_label(&row) {
            log::warn!("could not store a new WhatsApp label: {error}");
            return;
        }
        self.label_sync.writes.push_back(WriteJob::Label { row });
        self.emit_labels_changed();
        self.start_next_label_write();
    }

    pub(super) fn update_wire_label(&mut self, prefixed_id: &str, name: &str, color_hex: &str) {
        let Some(wire_id) = prefixed_id.strip_prefix(WIRE_LABEL_PREFIX) else {
            return;
        };
        let Some(mut row) = (match self.archive.wire_label_row(wire_id) {
            Ok(row) => row,
            Err(error) => {
                log::warn!("could not read a WhatsApp label: {error}");
                return;
            }
        }) else {
            return;
        };
        if row.immutable {
            self.label_error(LABEL_WRITE_FAILED);
            return;
        }
        if !self.label_can_write() {
            self.label_error(LABEL_NOT_READY);
            return;
        }
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        // Keeping the name is always allowed, even when an imported label has
        // the same name; only a real rename must be free.
        if row.name.to_lowercase() != name.to_lowercase() {
            match self.wire_name_taken(name, Some(wire_id)) {
                Ok(true) => return,
                Ok(false) => {}
                Err(error) => {
                    log::warn!("could not check the WhatsApp label names: {error}");
                    return;
                }
            }
        }
        let timestamp = now_ms();
        row.name = name.to_owned();
        row.color_index = Some(wire_color_index(color_hex));
        row.action_timestamp_ms = Some(timestamp);
        row.updated_at = timestamp;
        if let Err(error) = self.archive.upsert_wa_label(&row) {
            log::warn!("could not store a WhatsApp label edit: {error}");
            return;
        }
        self.label_sync.writes.push_back(WriteJob::Label { row });
        self.emit_labels_changed();
        self.start_next_label_write();
    }

    pub(super) fn delete_wire_label(&mut self, prefixed_id: &str) {
        let Some(wire_id) = prefixed_id.strip_prefix(WIRE_LABEL_PREFIX) else {
            return;
        };
        let Some(row) = (match self.archive.wire_label_row(wire_id) {
            Ok(row) => row,
            Err(error) => {
                log::warn!("could not read a WhatsApp label: {error}");
                return;
            }
        }) else {
            // A deletion that already landed is idempotent.
            return;
        };
        if row.immutable {
            self.label_error(LABEL_WRITE_FAILED);
            return;
        }
        if !self.label_can_write() {
            self.label_error(LABEL_NOT_READY);
            return;
        }
        match self.archive.delete_wa_label(wire_id) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                log::warn!("could not remove a WhatsApp label: {error}");
                return;
            }
        }
        self.label_sync.writes.push_back(WriteJob::Delete {
            wire_id: wire_id.to_owned(),
        });
        self.emit_labels_changed();
        self.start_next_label_write();
    }

    /// The JID an addition should use: a known privacy id for a direct chat,
    /// else the chat's own JID.
    fn preferred_wire_jid(&self, chat: &str) -> Option<String> {
        let jid = chat.parse::<Jid>().ok()?;
        if jid.is_pn()
            && let Some((lid, _)) = self
                .lid_to_pn
                .iter()
                .find(|(_, pn)| pn.as_str() == jid.user_base())
        {
            return Some(format!("{lid}@lid"));
        }
        Some(jid.to_non_ad_string())
    }

    pub(super) fn set_chat_labels(&mut self, chat: String, labels: Vec<String>) {
        let local_ids: HashSet<String> = match self.archive.labels() {
            Ok(labels) => labels.into_iter().map(|label| label.id).collect(),
            Err(error) => {
                log::warn!("could not read local labels: {error}");
                return;
            }
        };
        let current: HashSet<String> = match self.archive.wire_chat_labels(&chat) {
            Ok(labels) => labels.into_iter().collect(),
            Err(error) => {
                log::warn!("could not read a chat's WhatsApp labels: {error}");
                return;
            }
        };
        let stored = match self.archive.wire_chat_label_rows(&chat) {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not read a chat's WhatsApp label memberships: {error}");
                return;
            }
        };
        let known: HashSet<String> = match self.archive.wire_labels() {
            Ok(labels) => labels.into_iter().map(|label| label.wire_id).collect(),
            Err(error) => {
                log::warn!("could not read the WhatsApp label mirror: {error}");
                return;
            }
        };
        let local: Vec<String> = labels
            .iter()
            .filter(|id| local_ids.contains(*id))
            .cloned()
            .collect();
        if let Err(error) = self.archive.set_chat_labels(&chat, &local) {
            log::warn!("could not assign local labels: {error}");
            return;
        }

        let requested: Vec<String> = labels
            .iter()
            .filter_map(|id| id.strip_prefix(WIRE_LABEL_PREFIX))
            .filter(|wire_id| !wire_id.is_empty())
            .map(str::to_owned)
            .collect();
        let requested_set: HashSet<&str> = requested.iter().map(String::as_str).collect();
        let timestamp = now_ms();
        let mut ops = Vec::new();
        let (adds, _) = partition_wire(&current, &requested);
        for wire_id in &adds {
            let Some(jid) = self.preferred_wire_jid(&chat) else {
                continue;
            };
            ops.push(AssociationOp::Add {
                label: wire_id.clone(),
                jid,
            });
        }
        for row in wire_removals(&stored, &known, &requested_set) {
            ops.push(AssociationOp::Remove {
                label: row.label.clone(),
                jid: row.jid.clone(),
            });
        }

        if !ops.is_empty() {
            if !self.label_can_write() {
                self.label_error(LABEL_NOT_READY);
                self.emit_labels_changed();
                return;
            }
            for op in &ops {
                let (label, jid, present) = match op {
                    AssociationOp::Add { label, jid } => (label, jid, true),
                    AssociationOp::Remove { label, jid } => (label, jid, false),
                };
                if let Err(error) =
                    self.archive
                        .set_wa_membership(label, &chat, jid, present, Some(timestamp))
                {
                    log::warn!("could not update a WhatsApp label membership: {error}");
                }
            }
            self.label_sync
                .writes
                .push_back(WriteJob::Associations { ops });
            self.start_next_label_write();
        }
        self.emit_labels_changed();
    }

    fn start_next_label_write(&mut self) {
        if self.label_sync.write_in_flight.is_some() {
            return;
        }
        if !self.label_can_check() {
            // The queue stays put while the link is down; a failure must not
            // advance it against a connection that is not there.
            return;
        }
        let Some(job) = self.label_sync.writes.pop_front() else {
            return;
        };
        let Some(client) = self.client.clone() else {
            self.label_sync.writes.push_front(job);
            self.label_error(LABEL_NOT_READY);
            return;
        };
        self.label_sync.write_sequence = self.label_sync.write_sequence.wrapping_add(1);
        let id = self.label_sync.write_sequence;
        let session = self.account_session;
        self.label_sync.write_in_flight = Some(id);
        let sender = self.wa_sender.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let result = run_label_write(client, job).await;
            let _ = sender.send(RuntimeEvent::LabelWriteDone {
                session,
                id,
                result,
            });
            waker.wake();
        });
    }

    pub(super) fn labels_write_done(
        &mut self,
        session: u64,
        id: u64,
        result: Result<(), AppStateError>,
    ) {
        if session != self.account_session {
            return;
        }
        if self.label_sync.write_in_flight != Some(id) {
            return;
        }
        self.label_sync.write_in_flight = None;
        if result.is_err() {
            log::warn!("label sync: a WhatsApp label write failed");
            self.label_error(LABEL_WRITE_FAILED);
            self.set_label_sync(LabelSyncState::Unavailable);
            self.schedule_label_view();
        }
        if !self.label_sync.writes.is_empty() {
            self.start_next_label_write();
            return;
        }
        if self.label_sync.deferred_replace {
            self.label_sync.deferred_replace = false;
            self.schedule_label_view();
        } else if self.label_sync.rebuild_pending {
            self.label_sync.rebuild_pending = false;
            self.request_label_rebuild();
        } else {
            self.schedule_label_view();
        }
    }
}

/// Runs one queue entry against the client. The worker loop owns the archive;
/// this only talks to the protocol.
async fn run_label_write(
    client: Arc<whatsapp_rust::prelude::Client>,
    job: WriteJob,
) -> Result<(), AppStateError> {
    match job {
        WriteJob::Label { row } => {
            let value = label_edit_value(&row, now_ms());
            client
                .send_app_state_action(
                    &whatsapp_rust::schemas::LABEL_EDIT,
                    &[row.wire_id.as_str()],
                    &value,
                )
                .await
        }
        WriteJob::Delete { wire_id } => client.labels().delete_label(&wire_id).await,
        WriteJob::Associations { ops } => {
            for op in ops {
                let (label, jid, present) = match op {
                    AssociationOp::Add { label, jid } => (label, jid, true),
                    AssociationOp::Remove { label, jid } => (label, jid, false),
                };
                let jid = jid.parse::<Jid>().map_err(|_| {
                    AppStateError::InvalidRequest("label association jid".to_owned())
                })?;
                if present {
                    client.labels().add_chat_label(&label, &jid).await?;
                } else {
                    client.labels().remove_chat_label(&label, &jid).await?;
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::WIRE_LABEL_COLORS;
    use crate::backend::worker::tests::worker;
    use whatsapp_rust::ChatLabelMembership;
    use whatsapp_rust::wacore::time::Timestamp;

    fn view(
        state: ChatLabelsSyncState,
        labels: Vec<ChatLabel>,
        memberships: Vec<ChatLabelMembership>,
    ) -> ChatLabelsView {
        ChatLabelsView::new(state, labels, memberships)
    }

    fn custom(id: &str, name: &str, order: i32) -> ChatLabel {
        let mut label = ChatLabel::new(id, name);
        label.order_index = Some(order);
        label.list_type = Some(LIST_TYPE_CUSTOM);
        label.is_active = Some(true);
        label
    }

    fn membership(label: &str, jid: &str, at: Option<i64>) -> ChatLabelMembership {
        let mut membership = ChatLabelMembership::new(label, jid.parse().expect("jid"));
        membership.action_timestamp_ms = at;
        membership
    }

    #[test]
    fn a_synced_empty_view_clears_only_the_wire_mirror() {
        let (mut worker, _events, _commands, _runtime) = worker();
        let chat = "1@s.whatsapp.net";
        worker.archive.ensure_chat(chat, "Ana").expect("chat");
        let local = worker
            .archive
            .create_label("Local", "#101010", 1)
            .expect("create")
            .expect("created");
        worker
            .archive
            .set_chat_labels(chat, std::slice::from_ref(&local.id))
            .expect("assign");
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Phone".into(),
                order_index: Some(0),
                ..WaLabelRow::default()
            })
            .expect("wire label");
        worker
            .archive
            .set_wa_membership("1", chat, chat, true, Some(1))
            .expect("wire membership");

        worker.apply_labels_view(view(
            ChatLabelsSyncState::Synced { version: 7 },
            Vec::new(),
            Vec::new(),
        ));

        assert!(worker.archive.wire_labels().expect("wire").is_empty());
        assert!(
            worker
                .archive
                .wire_chat_labels(chat)
                .expect("wire")
                .is_empty()
        );
        assert_eq!(worker.archive.labels().expect("local").len(), 1);
        assert_eq!(worker.archive.chat_labels(chat).expect("local"), [local.id]);
        assert_eq!(worker.label_sync.sync, LabelSyncState::Synced);
    }

    #[test]
    fn a_partial_view_merges_and_never_deletes() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Kept".into(),
                order_index: Some(0),
                ..WaLabelRow::default()
            })
            .expect("wire label");
        worker.apply_labels_view(view(
            ChatLabelsSyncState::Partial { version: 3 },
            vec![custom("2", "New", 1)],
            vec![membership("2", "1@s.whatsapp.net", Some(4))],
        ));
        let labels = worker.archive.wire_labels().expect("wire");
        assert_eq!(labels.len(), 2, "the unknown label is kept");
        assert!(labels.iter().any(|label| label.wire_id == "1"));
        assert!(labels.iter().any(|label| label.wire_id == "2"));
        assert_eq!(worker.label_sync.sync, LabelSyncState::Partial);
    }

    #[test]
    fn a_synced_view_canonicalizes_lids_and_keeps_the_exact_jid() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.lid_to_pn.insert("999".into(), "1".into());
        worker.apply_labels_view(view(
            ChatLabelsSyncState::Synced { version: 9 },
            vec![custom("1", "Clientes", 0)],
            vec![membership("1", "999@lid", Some(2))],
        ));
        let rows = worker
            .archive
            .wire_chat_label_rows("1@s.whatsapp.net")
            .expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].chat, "1@s.whatsapp.net");
        assert_eq!(rows[0].jid, "999@lid");
        assert!(
            worker.archive.chats().expect("chats").is_empty(),
            "a membership never creates a chat"
        );
    }

    #[test]
    fn a_complete_replace_is_deferred_while_a_write_is_in_flight() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.label_sync.write_in_flight = Some(1);
        worker.label_sync.sync = LabelSyncState::Synced;
        worker.label_sync.prior_sync = LabelSyncState::Synced;
        worker.apply_labels_view(view(
            ChatLabelsSyncState::Synced { version: 4 },
            vec![custom("1", "Phone", 0)],
            Vec::new(),
        ));
        assert!(worker.archive.wire_labels().expect("wire").is_empty());
        assert!(worker.label_sync.deferred_replace);
        assert_eq!(worker.label_sync.sync, LabelSyncState::Synced);
    }

    #[test]
    fn a_rebuild_is_deferred_while_a_write_is_in_flight() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.label_sync.writes.push_back(WriteJob::Delete {
            wire_id: "1".into(),
        });
        worker.request_label_rebuild();
        assert!(worker.label_sync.rebuild_pending);
        assert!(!worker.label_sync.rebuild_in_flight);
    }

    #[test]
    fn an_uninitialized_view_keeps_the_mirror_and_schedules_a_rebuild() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.client = None; // no spawned task: this only checks the mirror and timer
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Kept".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker.apply_labels_view(view(
            ChatLabelsSyncState::Uninitialized,
            Vec::new(),
            Vec::new(),
        ));
        assert_eq!(worker.archive.wire_labels().expect("wire").len(), 1);
        assert_eq!(worker.label_sync.sync, LabelSyncState::Unavailable);
    }

    #[test]
    fn a_failed_view_keeps_the_mirror() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.client = None;
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Kept".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker.labels_unavailable();
        assert_eq!(worker.archive.wire_labels().expect("wire").len(), 1);
        assert_eq!(worker.label_sync.sync, LabelSyncState::Unavailable);
    }

    #[test]
    fn a_label_edit_merges_missing_optional_fields() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Old".into(),
                color_index: Some(3),
                order_index: Some(5),
                active: false,
                immutable: true,
                predefined_id: Some(2),
                list_type: Some(LIST_TYPE_CUSTOM),
                mute_end_time_ms: Some(9),
                action_timestamp_ms: Some(1),
                ..WaLabelRow::default()
            })
            .expect("wire");
        let mut action = wa::sync_action_value::LabelEditAction::default();
        action.name = Some("New".into());
        action.color = Some(4);
        action.deleted = Some(false);
        let update = wa_events::LabelEditUpdate::builder()
            .label_id("1".to_owned())
            .timestamp(Timestamp::from_secs(10).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_edit_update(&update);
        let row = worker
            .archive
            .wire_label_row("1")
            .expect("row")
            .expect("stored");
        assert_eq!(row.name, "New");
        assert_eq!(row.order_index, Some(5), "the old order is kept");
        assert!(!row.active, "the old active flag is kept");
        assert!(row.immutable, "the old immutable flag is kept");
        assert_eq!(row.predefined_id, Some(2));
        assert_eq!(row.mute_end_time_ms, Some(9));
    }

    #[test]
    fn a_non_custom_label_edit_removes_an_old_row() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Old".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        let mut action = wa::sync_action_value::LabelEditAction::default();
        action.deleted = Some(false);
        action.predefined_id = Some(4);
        action.r#type = Some(wa::sync_action_value::label_edit_action::ListType::UNREAD);
        let update = wa_events::LabelEditUpdate::builder()
            .label_id("1".to_owned())
            .timestamp(Timestamp::from_secs(10).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_edit_update(&update);
        assert!(worker.archive.wire_label_row("1").expect("row").is_none());
    }

    #[test]
    fn an_association_removal_matches_the_exact_jid() {
        let (mut worker, _events, _commands, _runtime) = worker();
        let chat = "1@s.whatsapp.net";
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Phone".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker
            .archive
            .set_wa_membership("1", chat, chat, true, Some(1))
            .expect("membership");
        worker
            .archive
            .set_wa_membership("1", chat, "999@lid", true, Some(2))
            .expect("membership");
        let mut action = wa::sync_action_value::LabelAssociationAction::default();
        action.labeled = Some(false);
        let update = wa_events::LabelAssociationUpdate::builder()
            .label_id("1".to_owned())
            .chat_jid(chat.parse().expect("jid"))
            .timestamp(Timestamp::from_secs(3).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_association_update(&update);
        let rows = worker.archive.wire_chat_label_rows(chat).expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].jid, "999@lid");
    }

    #[test]
    fn a_label_edit_value_carries_every_known_field() {
        let row = WaLabelRow {
            wire_id: "42".into(),
            name: "Clientes".into(),
            color_index: Some(4),
            color: String::new(),
            order_index: Some(7),
            active: false,
            immutable: true,
            predefined_id: None,
            list_type: Some(LIST_TYPE_CUSTOM),
            mute_end_time_ms: Some(123),
            action_timestamp_ms: Some(5),
            updated_at: 6,
        };
        let value = label_edit_value(&row, 99);
        let action = value
            .label_edit_action
            .as_option()
            .expect("label edit action");
        assert_eq!(value.timestamp, Some(99));
        assert_eq!(action.name.as_deref(), Some("Clientes"));
        assert_eq!(action.color, Some(4));
        assert_eq!(action.deleted, Some(false));
        assert_eq!(action.order_index, Some(7));
        assert_eq!(action.is_active, Some(false));
        assert_eq!(action.is_immutable, Some(true));
        assert_eq!(action.mute_end_time_ms, Some(123));
        assert_eq!(
            action.r#type,
            Some(wa::sync_action_value::label_edit_action::ListType::CUSTOM)
        );
    }

    #[test]
    fn colors_choose_the_nearest_palette_index() {
        for (index, hex) in WIRE_LABEL_COLORS.iter().enumerate() {
            assert_eq!(wire_color_index(hex), index as i32);
        }
        let nearest = wire_color_index("not a colour");
        assert!((0..WIRE_LABEL_LIMIT as i32).contains(&nearest));
    }

    #[test]
    fn the_wire_ceiling_and_name_checks_are_separate_from_local_labels() {
        let (worker, _events, _commands, _runtime) = worker();
        assert!(!worker.wire_name_taken("Taken", None).expect("names"));
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Taken".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        assert!(worker.wire_name_taken("taken", None).expect("names"));
        assert!(
            !worker.wire_name_taken("taken", Some("1")).expect("names"),
            "an edit keeping its own name is allowed"
        );
        for index in 0..WIRE_LABEL_LIMIT {
            worker
                .archive
                .upsert_wa_label(&WaLabelRow {
                    wire_id: (index + 10).to_string(),
                    name: format!("Label {index}"),
                    ..WaLabelRow::default()
                })
                .expect("wire");
        }
        assert_eq!(
            worker.archive.wire_label_count().expect("count"),
            WIRE_LABEL_LIMIT + 1
        );
    }

    #[test]
    fn set_chat_labels_partitions_wire_adds_and_removes() {
        let current: HashSet<String> = ["7", "8"].into_iter().map(str::to_owned).collect();
        let requested = ["8".to_owned(), "9".to_owned()];
        let (adds, removes) = partition_wire(&current, &requested);
        assert_eq!(adds, ["9"]);
        assert_eq!(removes, ["7"]);
    }

    #[test]
    fn set_chat_labels_applies_the_local_subset_before_the_wire_gate() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.client = None;
        let chat = "1@s.whatsapp.net";
        worker.archive.ensure_chat(chat, "Ana").expect("chat");
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "7".into(),
                name: "Phone".into(),
                order_index: Some(0),
                ..WaLabelRow::default()
            })
            .expect("wire");
        let local = worker
            .archive
            .create_label("Local", "#101010", 1)
            .expect("create")
            .expect("created");
        worker.label_sync.sync = LabelSyncState::Synced;
        worker.set_chat_labels(
            chat.to_owned(),
            vec![format!("{WIRE_LABEL_PREFIX}7"), local.id.clone()],
        );
        assert_eq!(worker.archive.chat_labels(chat).expect("local"), [local.id]);
        assert!(
            worker
                .label_sync
                .writes
                .iter()
                .all(|job| !matches!(job, WriteJob::Associations { .. })),
            "without a client no wire write may be queued"
        );
    }

    #[test]
    fn preferred_jids_use_a_known_lid_for_direct_chats() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.lid_to_pn.insert("999".into(), "1".into());
        assert_eq!(
            worker.preferred_wire_jid("1@s.whatsapp.net").as_deref(),
            Some("999@lid")
        );
        assert_eq!(
            worker.preferred_wire_jid("2@s.whatsapp.net").as_deref(),
            Some("2@s.whatsapp.net")
        );
        assert_eq!(
            worker.preferred_wire_jid("999@lid").as_deref(),
            Some("999@lid")
        );
    }

    #[test]
    fn the_queue_keeps_creation_edit_delete_and_association_order() {
        let (mut worker, _events, _commands, _runtime) = worker();
        let job = |id: &str| WriteJob::Delete {
            wire_id: id.to_owned(),
        };
        worker.label_sync.writes.push_back(job("1"));
        worker.label_sync.writes.push_back(job("2"));
        worker.label_sync.writes.push_back(job("3"));
        let order: Vec<&str> = worker
            .label_sync
            .writes
            .iter()
            .map(|job| match job {
                WriteJob::Delete { wire_id } => wire_id.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(order, ["1", "2", "3"]);
    }

    #[test]
    fn labels_are_listed_wire_first_then_local() {
        let (worker, _events, _commands, _runtime) = worker();
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "2".into(),
                name: "Second".into(),
                order_index: Some(1),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "First".into(),
                order_index: Some(0),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker
            .archive
            .create_label("Local", "#101010", 1)
            .expect("create")
            .expect("created");
        let labels = all(&worker.archive);
        let ids: Vec<&str> = labels.iter().map(|label| label.id.as_str()).collect();
        assert_eq!(ids, ["wa:1", "wa:2", "label-1"]);
        assert!(labels[0].is_whatsapp());
        assert_eq!(labels[0].wire_id(), Some("1"));
        assert!(!labels[2].is_whatsapp());
    }

    #[test]
    fn a_chat_shows_wire_labels_before_local_ones() {
        let (worker, _events, _commands, _runtime) = worker();
        let chat = "1@s.whatsapp.net";
        worker.archive.ensure_chat(chat, "Ana").expect("chat");
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "7".into(),
                name: "Phone".into(),
                order_index: Some(0),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker
            .archive
            .set_wa_membership("7", chat, chat, true, Some(1))
            .expect("wire");
        let local = worker
            .archive
            .create_label("Local", "#101010", 1)
            .expect("create")
            .expect("created");
        worker
            .archive
            .set_chat_labels(chat, std::slice::from_ref(&local.id))
            .expect("local");
        let mut row = worker.archive.chat(chat).expect("chat").expect("chat");
        worker.polish_chat(&mut row);
        assert_eq!(row.labels, ["wa:7".to_owned(), local.id]);
    }

    #[test]
    fn a_deleted_label_event_removes_its_memberships() {
        let (mut worker, _events, _commands, _runtime) = worker();
        let chat = "1@s.whatsapp.net";
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Phone".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker
            .archive
            .set_wa_membership("1", chat, chat, true, Some(1))
            .expect("membership");
        let mut action = wa::sync_action_value::LabelEditAction::default();
        action.deleted = Some(true);
        let update = wa_events::LabelEditUpdate::builder()
            .label_id("1".to_owned())
            .timestamp(Timestamp::from_secs(3).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_edit_update(&update);
        assert!(worker.archive.wire_label_row("1").expect("row").is_none());
        assert!(
            worker
                .archive
                .wire_chat_labels(chat)
                .expect("wire")
                .is_empty()
        );
    }

    #[test]
    fn legacy_labels_without_a_type_or_predefined_id_are_custom() {
        let mut legacy = wa::sync_action_value::LabelEditAction::default();
        legacy.name = Some("Legacy".into());
        assert!(is_custom_label("1", &legacy));
        let mut built_in = wa::sync_action_value::LabelEditAction::default();
        built_in.predefined_id = Some(2);
        assert!(!is_custom_label("2", &built_in));
        let mut custom = wa::sync_action_value::LabelEditAction::default();
        custom.r#type = Some(wa::sync_action_value::label_edit_action::ListType::CUSTOM);
        assert!(is_custom_label("3", &custom));
    }

    #[test]
    fn an_imported_name_is_never_truncated_by_an_edit() {
        let old = WaLabelRow {
            wire_id: "1".into(),
            name: "short".into(),
            ..WaLabelRow::default()
        };
        let long = "A name longer than the local limit of thirty-two characters";
        let mut action = wa::sync_action_value::LabelEditAction::default();
        action.name = Some(long.into());
        let row = merge_label_edit("1", &action, old, 5, None);
        assert_eq!(row.name, long);
    }

    #[test]
    fn writes_are_refused_until_synced_and_immutable_labels_stay() {
        let (mut worker, events, _commands, _runtime) = worker();
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Locked".into(),
                immutable: true,
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker.create_label_sync("New".into(), "#ff9485".into(), true);
        assert!(worker.label_sync.writes.is_empty());
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::Error(message) if message == LABEL_NOT_READY
        )));

        worker.label_sync.sync = LabelSyncState::Synced;
        worker.update_wire_label("wa:1", "Renamed", "#64c4ff");
        worker.delete_wire_label("wa:1");
        assert!(
            worker.label_sync.writes.is_empty(),
            "an immutable label stays"
        );
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::Error(message) if message == LABEL_WRITE_FAILED
        )));
    }

    #[test]
    fn a_connection_schedules_a_delayed_view_and_a_partial_view_retries() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.labels_connected();
        assert!(worker.label_sync.next_view.is_some());
        worker.apply_labels_view(view(
            ChatLabelsSyncState::Partial { version: 1 },
            vec![custom("1", "Phone", 0)],
            Vec::new(),
        ));
        assert!(
            worker.label_sync.next_view.is_some(),
            "a partial view retries"
        );
        worker.apply_labels_view(view(
            ChatLabelsSyncState::Synced { version: 2 },
            Vec::new(),
            Vec::new(),
        ));
        assert!(worker.label_sync.next_view.is_none());
        assert!(worker.label_sync.next_rebuild.is_none());
    }

    #[test]
    fn the_queue_keeps_each_kind_in_order() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.label_sync.writes.push_back(WriteJob::Label {
            row: WaLabelRow {
                wire_id: "1".into(),
                ..WaLabelRow::default()
            },
        });
        worker.label_sync.writes.push_back(WriteJob::Delete {
            wire_id: "2".into(),
        });
        worker.label_sync.writes.push_back(WriteJob::Associations {
            ops: vec![AssociationOp::Add {
                label: "3".into(),
                jid: "4@s.whatsapp.net".into(),
            }],
        });
        let kinds: Vec<&str> = worker
            .label_sync
            .writes
            .iter()
            .map(|job| match job {
                WriteJob::Label { .. } => "label",
                WriteJob::Delete { .. } => "delete",
                WriteJob::Associations { .. } => "associations",
            })
            .collect();
        assert_eq!(kinds, ["label", "delete", "associations"]);
    }

    #[test]
    fn set_chat_labels_never_removes_unknown_or_built_in_associations() {
        let stored = vec![
            WaMembershipRow {
                label: "7".into(),
                chat: "1@s.whatsapp.net".into(),
                jid: "1@s.whatsapp.net".into(),
                action_timestamp_ms: Some(1),
            },
            WaMembershipRow {
                label: "unread".into(),
                chat: "1@s.whatsapp.net".into(),
                jid: "1@s.whatsapp.net".into(),
                action_timestamp_ms: Some(2),
            },
            WaMembershipRow {
                label: "built-in".into(),
                chat: "1@s.whatsapp.net".into(),
                jid: "1@s.whatsapp.net".into(),
                action_timestamp_ms: Some(3),
            },
        ];
        let known: HashSet<String> = ["7".to_owned()].into_iter().collect();
        let requested: HashSet<&str> = HashSet::new();
        let removed = wire_removals(&stored, &known, &requested);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].label, "7", "only the known custom label goes");
        assert!(
            stored.iter().any(|row| row.label == "unread"),
            "the predefined association is still stored"
        );
    }

    #[test]
    fn a_complete_view_behind_a_live_event_is_discarded() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Old".into(),
                action_timestamp_ms: Some(1),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker.label_sync.sync = LabelSyncState::Synced;
        worker.label_sync.prior_sync = LabelSyncState::Synced;
        worker.label_sync.view_in_flight = true;

        let mut action = wa::sync_action_value::LabelEditAction::default();
        action.name = Some("New".into());
        action.deleted = Some(false);
        action.r#type = Some(wa::sync_action_value::label_edit_action::ListType::CUSTOM);
        let update = wa_events::LabelEditUpdate::builder()
            .label_id("1".to_owned())
            .timestamp(Timestamp::from_secs(2).expect("timestamp"))
            .action_timestamp(Timestamp::from_secs(2).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_edit_update(&update);
        assert_eq!(
            worker
                .archive
                .wire_label_row("1")
                .expect("row")
                .expect("stored")
                .name,
            "New"
        );

        worker.apply_labels_view(view(
            ChatLabelsSyncState::Synced { version: 5 },
            vec![custom("1", "Old", 0)],
            Vec::new(),
        ));

        assert_eq!(
            worker
                .archive
                .wire_label_row("1")
                .expect("row")
                .expect("stored")
                .name,
            "New",
            "the stale snapshot did not undo the live edit"
        );
        assert!(
            worker.label_sync.view_again,
            "a follow-up view is requested"
        );
    }

    #[test]
    fn login_reset_clears_the_label_queue_and_old_completions() {
        let (mut worker, events, _commands, _runtime) = worker();
        worker.label_sync.sync = LabelSyncState::Synced;
        worker.label_sync.writes.push_back(WriteJob::Delete {
            wire_id: "1".into(),
        });
        worker.label_sync.write_in_flight = Some(1);
        worker.label_sync.next_view = Some(Instant::now());
        worker.label_sync.view_again = true;
        worker.label_sync.rebuild_pending = true;

        worker.labels_reset();

        assert!(worker.label_sync.writes.is_empty());
        assert!(worker.label_sync.write_in_flight.is_none());
        assert!(worker.label_sync.next_view.is_none());
        assert!(worker.label_sync.next_rebuild.is_none());
        assert!(!worker.label_sync.view_again);
        assert!(!worker.label_sync.rebuild_pending);
        assert_eq!(worker.label_sync.sync, LabelSyncState::Unknown);
        assert!(
            events
                .try_iter()
                .any(|event| matches!(event, Event::LabelSync(LabelSyncState::Unknown)))
        );

        let old_session = worker.account_session.wrapping_sub(1);
        worker.labels_write_done(old_session, 1, Ok(()));
        assert!(worker.label_sync.writes.is_empty());

        worker.labels_connected();
        assert!(worker.label_sync.writes.is_empty());
    }

    #[test]
    fn an_older_edit_is_ignored_after_a_newer_one() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Newest".into(),
                action_timestamp_ms: Some(20),
                ..WaLabelRow::default()
            })
            .expect("wire");
        let mut action = wa::sync_action_value::LabelEditAction::default();
        action.name = Some("Older".into());
        action.deleted = Some(false);
        let update = wa_events::LabelEditUpdate::builder()
            .label_id("1".to_owned())
            .timestamp(Timestamp::from_millis(19).expect("timestamp"))
            .action_timestamp(Timestamp::from_millis(19).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_edit_update(&update);
        assert_eq!(
            worker
                .archive
                .wire_label_row("1")
                .expect("row")
                .expect("stored")
                .name,
            "Newest"
        );
    }

    #[test]
    fn an_older_association_removal_is_ignored() {
        let (mut worker, _events, _commands, _runtime) = worker();
        let chat = "1@s.whatsapp.net";
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Phone".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker
            .archive
            .set_wa_membership("1", chat, chat, true, Some(20))
            .expect("membership");
        let mut action = wa::sync_action_value::LabelAssociationAction::default();
        action.labeled = Some(false);
        let update = wa_events::LabelAssociationUpdate::builder()
            .label_id("1".to_owned())
            .chat_jid(chat.parse().expect("jid"))
            .timestamp(Timestamp::from_millis(19).expect("timestamp"))
            .action_timestamp(Timestamp::from_millis(19).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_association_update(&update);
        assert_eq!(
            worker
                .archive
                .wire_chat_label_rows(chat)
                .expect("rows")
                .len(),
            1
        );
    }

    #[test]
    fn a_failed_write_unverifies_and_keeps_the_queue_offline() {
        let (mut worker, _events, _commands, _runtime) = worker();
        let session = worker.account_session;
        worker.label_sync.sync = LabelSyncState::Synced;
        worker.label_sync.write_in_flight = Some(1);
        worker.label_sync.writes.push_back(WriteJob::Delete {
            wire_id: "1".into(),
        });
        worker.status = LinkStatus::Disconnected {
            reason: "test".into(),
        };

        worker.labels_write_done(session, 1, Err(AppStateError::NotConnected));

        assert_eq!(worker.label_sync.sync, LabelSyncState::Unavailable);
        assert!(worker.label_sync.write_in_flight.is_none());
        assert_eq!(worker.label_sync.writes.len(), 1, "the queue stays put");
        assert!(worker.label_sync.reconcile_pending);

        worker.label_sync.write_in_flight = Some(2);
        worker.labels_write_done(session.wrapping_add(1), 2, Ok(()));
        assert_eq!(
            worker.label_sync.write_in_flight,
            Some(2),
            "a completion from the old session is ignored"
        );
    }

    #[test]
    fn the_mirror_diff_compares_one_membership_snapshot() {
        let (worker, _events, _commands, _runtime) = worker();
        let chat = "1@s.whatsapp.net";
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Phone".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker
            .archive
            .set_wa_membership("1", chat, chat, true, Some(1))
            .expect("membership");
        let labels = worker.archive.wire_labels().expect("labels");
        let memberships = worker.archive.wire_memberships().expect("memberships");
        assert!(
            !worker
                .label_mirror_differs(&labels, &memberships)
                .expect("diff")
        );
        let mut changed = memberships.clone();
        changed[0].jid = "999@lid".into();
        assert!(
            worker
                .label_mirror_differs(&labels, &changed)
                .expect("diff")
        );
        assert!(
            worker.label_mirror_differs(&labels, &[]).expect("diff"),
            "a removed membership is a change"
        );
    }

    #[test]
    fn a_live_label_without_a_name_is_not_created() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.client = None;
        let action = wa::sync_action_value::LabelEditAction::default();
        let update = wa_events::LabelEditUpdate::builder()
            .label_id("1".to_owned())
            .timestamp(Timestamp::from_secs(2).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_edit_update(&update);
        assert!(worker.archive.wire_label_row("1").expect("row").is_none());
        assert!(worker.label_sync.reconcile_pending);
    }

    #[test]
    fn an_association_without_labeled_is_ignored() {
        let (mut worker, _events, _commands, _runtime) = worker();
        let chat = "1@s.whatsapp.net";
        worker
            .archive
            .upsert_wa_label(&WaLabelRow {
                wire_id: "1".into(),
                name: "Phone".into(),
                ..WaLabelRow::default()
            })
            .expect("wire");
        worker
            .archive
            .set_wa_membership("1", chat, chat, true, Some(1))
            .expect("membership");
        let action = wa::sync_action_value::LabelAssociationAction::default();
        let update = wa_events::LabelAssociationUpdate::builder()
            .label_id("1".to_owned())
            .chat_jid(chat.parse().expect("jid"))
            .timestamp(Timestamp::from_secs(2).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build();
        worker.labels_association_update(&update);
        assert_eq!(worker.archive.wire_chat_labels(chat).expect("wire"), ["1"]);
    }

    #[test]
    fn a_view_requested_during_a_rebuild_follows_up_with_a_view() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.label_sync.rebuild_in_flight = true;
        worker.request_label_view();
        assert!(worker.label_sync.view_again);
        assert!(
            !worker.label_sync.rebuild_pending,
            "a view does not force another full rebuild"
        );
    }

    #[test]
    fn a_disconnect_while_checking_restores_the_prior_state() {
        let (mut worker, events, _commands, _runtime) = worker();
        worker.label_sync.sync = LabelSyncState::Checking;
        worker.label_sync.prior_sync = LabelSyncState::Partial;
        worker.labels_disconnected();
        assert_eq!(worker.label_sync.sync, LabelSyncState::Partial);
        assert!(
            events
                .try_iter()
                .any(|event| matches!(event, Event::LabelSync(LabelSyncState::Partial)))
        );
    }

    #[test]
    fn a_manual_refresh_from_unavailable_forces_a_rebuild() {
        let (mut worker, _events, _commands, _runtime) = worker();
        worker.label_sync.sync = LabelSyncState::Unavailable;
        worker.label_sync.rebuild_backoff = REBUILD_RETRY_MAX;
        worker.label_sync.next_rebuild = Some(Instant::now() + Duration::from_secs(3600));
        worker.refresh_labels();
        assert_eq!(worker.label_sync.rebuild_backoff, REBUILD_RETRY_START);
        assert!(
            worker
                .label_sync
                .next_rebuild
                .is_some_and(|at| at <= Instant::now())
        );
    }

    #[test]
    fn label_jobs_redact_names_and_jids_in_debug() {
        let row = WaLabelRow {
            wire_id: "42".into(),
            name: "Secret label".into(),
            ..WaLabelRow::default()
        };
        let printed = format!("{row:?}");
        assert!(!printed.contains("42"));
        assert!(!printed.contains("Secret label"));

        let membership = WaMembershipRow {
            label: "42".into(),
            chat: "1@s.whatsapp.net".into(),
            jid: "999@lid".into(),
            action_timestamp_ms: Some(1),
        };
        let printed = format!("{membership:?}");
        assert!(!printed.contains("42"));
        assert!(!printed.contains("1@s.whatsapp.net"));
        assert!(!printed.contains("999@lid"));

        let job = WriteJob::Delete {
            wire_id: "42".into(),
        };
        assert!(!format!("{job:?}").contains("42"));
        let op = AssociationOp::Add {
            label: "42".into(),
            jid: "999@lid".into(),
        };
        let printed = format!("{op:?}");
        assert!(!printed.contains("42"));
        assert!(!printed.contains("999@lid"));
    }
}
