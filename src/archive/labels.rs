//! Chat labels: local ones that never leave this computer, and a mirror of the
//! WhatsApp labels the phone syncs.
//!
//! Local labels (`local_labels`, `local_chat_labels`) are this computer's own.
//! Nothing here uploads them and nothing here talks to the protocol. The `wa_`
//! tables mirror the phone's `regular` app-state collection so a label created
//! or assigned as a WhatsApp label can be shown and edited beside the local
//! ones. Only what the worker explicitly writes to those tables leaves the
//! device; a local label is never copied into them.
//!
//! Wire ids are stored exactly as WhatsApp names them. The `wa:` prefix that
//! tells a wire id from a local `label-` id belongs to the model, not to this
//! archive. A membership keeps both the canonical chat id used to show it and
//! the exact JID the wire named, because a removal must match the JID it was
//! sent with.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};

use super::{Archive, Result};
use crate::model::Label;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS local_labels (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    color TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS local_chat_labels (
    chat TEXT NOT NULL,
    label TEXT NOT NULL,
    PRIMARY KEY (chat, label)
);
CREATE INDEX IF NOT EXISTS local_chat_labels_by_label ON local_chat_labels (label);
CREATE TABLE IF NOT EXISTS wa_labels (
    wire_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    color_index INTEGER,
    color TEXT NOT NULL,
    order_index INTEGER,
    active INTEGER NOT NULL DEFAULT 1,
    immutable INTEGER NOT NULL DEFAULT 0,
    predefined_id INTEGER,
    list_type INTEGER,
    mute_end_time_ms INTEGER,
    action_timestamp_ms INTEGER,
    updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS wa_chat_labels (
    label TEXT NOT NULL,
    chat TEXT NOT NULL,
    jid TEXT NOT NULL,
    action_timestamp_ms INTEGER,
    PRIMARY KEY (label, jid)
);
CREATE INDEX IF NOT EXISTS wa_chat_labels_by_chat ON wa_chat_labels (chat);
";

/// Most labels kept, so the chip row and the chat menu stay short.
pub const LABEL_LIMIT: usize = 20;
/// Longest label name kept, in characters.
pub const NAME_LIMIT: usize = 32;
/// Colour used when the given one is not a hex colour.
pub const DEFAULT_COLOR: &str = "#3b82f6";
/// Most WhatsApp labels WhatsApp keeps, separate from [`LABEL_LIMIT`].
pub const WIRE_LABEL_LIMIT: usize = 20;

/// WhatsApp's label palette, indexed by the wire `color` field. The index is
/// what the phone stores; the hex is only for drawing it here.
pub const WIRE_LABEL_COLORS: [&str; WIRE_LABEL_LIMIT] = [
    "#ff9485", "#64c4ff", "#ffd429", "#dfaef0", "#99b6c1", "#55ccb3", "#ff9dff", "#d3a91d",
    "#6d7cce", "#d7e752", "#00d0e2", "#ffc5c7", "#93ceac", "#f74848", "#00a0f2", "#83e422",
    "#ffaf04", "#b5ebff", "#9ba6ff", "#9368cf",
];

/// The hex for a wire colour index, or [`DEFAULT_COLOR`] when the phone sent
/// an index this build does not know.
pub fn wire_label_color(index: Option<i32>) -> &'static str {
    index
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| WIRE_LABEL_COLORS.get(index))
        .copied()
        .unwrap_or(DEFAULT_COLOR)
}

/// One WhatsApp label as the phone defines it.
#[derive(Clone, PartialEq, Eq)]
pub struct WaLabelRow {
    pub wire_id: String,
    pub name: String,
    pub color_index: Option<i32>,
    /// `#rrggbb` for display. [`Archive::upsert_wa_label`] derives it from
    /// `color_index`; a value passed in is ignored.
    pub color: String,
    pub order_index: Option<i32>,
    pub active: bool,
    pub immutable: bool,
    pub predefined_id: Option<i32>,
    pub list_type: Option<i32>,
    pub mute_end_time_ms: Option<i64>,
    pub action_timestamp_ms: Option<i64>,
    pub updated_at: i64,
}

impl Default for WaLabelRow {
    fn default() -> Self {
        Self {
            wire_id: String::new(),
            name: String::new(),
            color_index: None,
            color: String::new(),
            order_index: None,
            // An absent `is_active` on the wire means the label is active.
            active: true,
            immutable: false,
            predefined_id: None,
            list_type: None,
            mute_end_time_ms: None,
            action_timestamp_ms: None,
            updated_at: 0,
        }
    }
}

/// One chat's place on a WhatsApp label. `chat` is canonical for display;
/// `jid` is exactly what the wire named, for a later removal.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct WaMembershipRow {
    pub label: String,
    pub chat: String,
    pub jid: String,
    pub action_timestamp_ms: Option<i64>,
}

/// A label row's name and wire id are user data: keep them out of Debug.
impl std::fmt::Debug for WaLabelRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaLabelRow")
            .field("wire_id", &"<redacted>")
            .field("name", &"<redacted>")
            .field("color_index", &self.color_index)
            .field("color", &self.color)
            .field("order_index", &self.order_index)
            .field("active", &self.active)
            .field("immutable", &self.immutable)
            .field("predefined_id", &self.predefined_id)
            .field("list_type", &self.list_type)
            .field("mute_end_time_ms", &self.mute_end_time_ms)
            .field("action_timestamp_ms", &self.action_timestamp_ms)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// A membership names a label and a chat JID: keep both out of Debug.
impl std::fmt::Debug for WaMembershipRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaMembershipRow")
            .field("label", &"<redacted>")
            .field("chat", &"<redacted>")
            .field("jid", &"<redacted>")
            .field("action_timestamp_ms", &self.action_timestamp_ms)
            .finish()
    }
}

/// One change to the WhatsApp label mirror, in the order the worker applies
/// it. It mirrors the library's label mutations, with canonical chats.
#[derive(Clone, PartialEq, Eq)]
pub enum WaLabelChange {
    /// A label definition was created, edited, or imported.
    Upsert(WaLabelRow),
    /// A label was deleted, taking every membership with it.
    Delete { wire_id: String },
    /// A chat joined a label.
    Add(WaMembershipRow),
    /// A chat left a label, named exactly as the wire named it.
    Remove(WaMembershipRow),
}

/// Names, wire ids, and JIDs stay out of Debug through the rows' own impls.
impl std::fmt::Debug for WaLabelChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Upsert(row) => f.debug_tuple("Upsert").field(row).finish(),
            Self::Delete { .. } => f.debug_struct("Delete").finish(),
            Self::Add(row) => f.debug_tuple("Add").field(row).finish(),
            Self::Remove(row) => f.debug_tuple("Remove").field(row).finish(),
        }
    }
}

const WA_LABELS_LAST_ID: &str = "wa_labels_last_id";

const WA_LABEL_COLUMNS: &str = "wire_id, name, color_index, color, order_index, active, immutable,
    predefined_id, list_type, mute_end_time_ms, action_timestamp_ms, updated_at";

/// The phone's label order: `order_index` first, then numeric ids, then the
/// rest by id. The library sorts the same way before handing a view over.
const WA_LABEL_ORDER: &str = "
    CASE WHEN order_index IS NULL THEN 1 ELSE 0 END,
    order_index,
    CASE WHEN wire_id <> '' AND wire_id NOT GLOB '*[^0-9]*' THEN 0 ELSE 1 END,
    CASE WHEN wire_id <> '' AND wire_id NOT GLOB '*[^0-9]*' THEN CAST(wire_id AS INTEGER) ELSE 0 END,
    wire_id";

impl Archive {
    /// Labels in the order they were created.
    pub fn labels(&self) -> Result<Vec<Label>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, color, created_at FROM local_labels ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Label {
                id: row.get(0)?,
                name: row.get(1)?,
                color_hex: row.get(2)?,
                created_at: row.get(3)?,
                wire: None,
            })
        })?;
        rows.collect()
    }

    /// Creates a label, unless the ceiling is reached or the name is taken.
    ///
    /// `created_at` is passed in so the caller owns the clock, and the id is
    /// derived from it, which keeps labels stable across restarts without a
    /// generated id in the archive.
    pub fn create_label(
        &self,
        name: &str,
        color_hex: &str,
        created_at: i64,
    ) -> Result<Option<Label>> {
        let name = clean_name(name);
        if name.is_empty() || self.labels()?.len() >= LABEL_LIMIT {
            return Ok(None);
        }
        let taken: i64 = self.connection.query_row(
            "SELECT COUNT(*) FROM local_labels WHERE lower(name) = lower(?1)",
            params![name],
            |row| row.get(0),
        )?;
        if taken > 0 {
            return Ok(None);
        }
        let label = Label {
            id: self.label_id(created_at)?,
            name,
            color_hex: clean_color(color_hex),
            created_at,
            wire: None,
        };
        self.connection.execute(
            "INSERT INTO local_labels (id, name, color, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![label.id, label.name, label.color_hex, label.created_at],
        )?;
        Ok(Some(label))
    }

    /// Renames and recolours a label. Returns false when the name is taken.
    pub fn update_label(&self, id: &str, name: &str, color_hex: &str) -> Result<bool> {
        let name = clean_name(name);
        if name.is_empty() {
            return Ok(false);
        }
        let taken: i64 = self.connection.query_row(
            "SELECT COUNT(*) FROM local_labels WHERE lower(name) = lower(?1) AND id <> ?2",
            params![name, id],
            |row| row.get(0),
        )?;
        if taken > 0 {
            return Ok(false);
        }
        let changed = self.connection.execute(
            "UPDATE local_labels SET name = ?2, color = ?3 WHERE id = ?1",
            params![id, name, clean_color(color_hex)],
        )?;
        Ok(changed > 0)
    }

    /// Deletes a label and takes it off every chat that wore it.
    pub fn delete_label(&self, id: &str) -> Result<bool> {
        let transaction = super::Batch::begin(&self.connection)?;
        transaction.execute(
            "DELETE FROM local_chat_labels WHERE label = ?1",
            params![id],
        )?;
        let changed = transaction.execute("DELETE FROM local_labels WHERE id = ?1", params![id])?;
        transaction.commit()?;
        Ok(changed > 0)
    }

    /// Replaces the labels of one chat; a shorter list unassigns the rest.
    ///
    /// Ids of labels that no longer exist are skipped, so a menu drawn just
    /// before a delete cannot bring a label back onto a chat.
    pub fn set_chat_labels(&self, chat: &str, labels: &[String]) -> Result<()> {
        let transaction = super::Batch::begin(&self.connection)?;
        transaction.execute(
            "DELETE FROM local_chat_labels WHERE chat = ?1",
            params![chat],
        )?;
        for label in labels {
            transaction.execute(
                "INSERT OR IGNORE INTO local_chat_labels (chat, label)
                 SELECT ?1, id FROM local_labels WHERE id = ?2",
                params![chat, label],
            )?;
        }
        transaction.commit()
    }

    /// The label ids a chat wears, in creation order.
    pub fn chat_labels(&self, chat: &str) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT local_chat_labels.label FROM local_chat_labels
             JOIN local_labels ON local_labels.id = local_chat_labels.label
             WHERE local_chat_labels.chat = ?1
             ORDER BY local_labels.created_at ASC, local_labels.rowid ASC",
        )?;
        let rows = statement.query_map(params![chat], |row| row.get::<_, String>(0))?;
        rows.collect()
    }

    /// The ids `Chat::labels` carries: wire labels first as `wa:<wire_id>`,
    /// then local ids in creation order. The prefix is the mapping; no table
    /// joins the two kinds.
    pub fn chat_label_ids(&self, chat: &str) -> Result<Vec<String>> {
        let mut ids: Vec<String> = self
            .wire_chat_labels(chat)?
            .into_iter()
            .map(|wire_id| format!("wa:{wire_id}"))
            .collect();
        ids.extend(self.chat_labels(chat)?);
        Ok(ids)
    }

    /// Every WhatsApp label, in the phone's order: `order_index` first, then
    /// numeric ids, then the rest by id.
    pub fn wire_labels(&self) -> Result<Vec<WaLabelRow>> {
        let mut statement = self.connection.prepare(&format!(
            "SELECT {WA_LABEL_COLUMNS} FROM wa_labels ORDER BY {WA_LABEL_ORDER}"
        ))?;
        let rows = statement.query_map([], wa_label_from_row)?;
        rows.collect()
    }

    /// One WhatsApp label, or `None` when the phone has no such row.
    pub fn wire_label_row(&self, wire_id: &str) -> Result<Option<WaLabelRow>> {
        self.connection
            .query_row(
                &format!("SELECT {WA_LABEL_COLUMNS} FROM wa_labels WHERE wire_id = ?1"),
                params![wire_id],
                wa_label_from_row,
            )
            .optional()
    }

    /// How many WhatsApp labels are mirrored here. The worker compares it with
    /// [`WIRE_LABEL_LIMIT`]; the archive stores whatever it is given.
    pub fn wire_label_count(&self) -> Result<usize> {
        let count: i64 =
            self.connection
                .query_row("SELECT COUNT(*) FROM wa_labels", [], |row| row.get(0))?;
        Ok(usize::try_from(count).unwrap_or(usize::MAX))
    }

    /// The wire ids a chat wears, in the phone's label order. A membership
    /// whose definition has not arrived yet is stored but not listed.
    pub fn wire_chat_labels(&self, chat: &str) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT label FROM wa_chat_labels WHERE chat = ?1")?;
        let assigned: HashSet<String> = statement
            .query_map(params![chat], |row| row.get::<_, String>(0))?
            .collect::<Result<_>>()?;
        Ok(self
            .wire_labels()?
            .into_iter()
            .filter(|label| assigned.contains(&label.wire_id))
            .map(|label| label.wire_id)
            .collect())
    }

    /// Every stored membership, in label and JID order. The whole mirror can
    /// be compared with one read instead of one query per chat.
    pub fn wire_memberships(&self) -> Result<Vec<WaMembershipRow>> {
        let mut statement = self.connection.prepare(
            "SELECT label, chat, jid, action_timestamp_ms FROM wa_chat_labels
             ORDER BY label, jid",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(WaMembershipRow {
                label: row.get(0)?,
                chat: row.get(1)?,
                jid: row.get(2)?,
                action_timestamp_ms: row.get(3)?,
            })
        })?;
        rows.collect()
    }

    /// Every stored membership of a chat, including several JIDs for one
    /// label. A removal needs the exact `jid`, not just the label id.
    pub fn wire_chat_label_rows(&self, chat: &str) -> Result<Vec<WaMembershipRow>> {
        let mut statement = self.connection.prepare(
            "SELECT label, chat, jid, action_timestamp_ms FROM wa_chat_labels
             WHERE chat = ?1 ORDER BY label, jid",
        )?;
        let rows = statement.query_map(params![chat], |row| {
            Ok(WaMembershipRow {
                label: row.get(0)?,
                chat: row.get(1)?,
                jid: row.get(2)?,
                action_timestamp_ms: row.get(3)?,
            })
        })?;
        rows.collect()
    }

    /// The next `order_index` a new label should take: one past the highest.
    pub fn next_wire_order(&self) -> Result<i32> {
        let next: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(order_index), -1) + 1 FROM wa_labels",
            [],
            |row| row.get(0),
        )?;
        Ok(i32::try_from(next).unwrap_or(i32::MAX))
    }

    /// A new high numeric wire id, always above the last one handed out and
    /// above every numeric id already stored. The cursor is kept in `meta`, so
    /// a restart or a clock that steps back cannot hand out an id twice.
    pub fn next_wire_label_id(&self, now_ms: i64) -> Result<String> {
        let last = self
            .meta(WA_LABELS_LAST_ID)?
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0);
        let highest: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(CAST(wire_id AS INTEGER)), 0) FROM wa_labels
             WHERE wire_id <> '' AND wire_id NOT GLOB '*[^0-9]*'",
            [],
            |row| row.get(0),
        )?;
        let next = now_ms
            .max(last.saturating_add(1))
            .max(highest.saturating_add(1));
        let id = next.to_string();
        self.set_meta(WA_LABELS_LAST_ID, &id)?;
        Ok(id)
    }

    /// Stores one label, replacing every field of a row that already exists.
    /// The name is kept exactly as given: the local 32-character cap and the
    /// name-uniqueness check belong to the caller.
    pub fn upsert_wa_label(&self, label: &WaLabelRow) -> Result<()> {
        Self::write_wa_label(&self.connection, label)
    }

    /// Deletes a label and every membership that named it.
    pub fn delete_wa_label(&self, wire_id: &str) -> Result<bool> {
        let transaction = super::Batch::begin(&self.connection)?;
        transaction.execute(
            "DELETE FROM wa_chat_labels WHERE label = ?1",
            params![wire_id],
        )?;
        let changed =
            transaction.execute("DELETE FROM wa_labels WHERE wire_id = ?1", params![wire_id])?;
        transaction.commit()?;
        Ok(changed > 0)
    }

    /// Adds a chat to a label, or takes it off. A removal matches the exact
    /// `jid` the wire named, so another alias for the same chat survives. A
    /// membership may name a label the definition has not reached yet.
    pub fn set_wa_membership(
        &self,
        label: &str,
        chat: &str,
        jid: &str,
        present: bool,
        ts_ms: Option<i64>,
    ) -> Result<bool> {
        if present {
            let changed = self.connection.execute(
                "INSERT INTO wa_chat_labels (label, chat, jid, action_timestamp_ms)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(label, jid) DO UPDATE SET
                    chat = excluded.chat,
                    action_timestamp_ms = excluded.action_timestamp_ms
                 WHERE wa_chat_labels.chat <> excluded.chat
                    OR wa_chat_labels.action_timestamp_ms IS NOT excluded.action_timestamp_ms",
                params![label, chat, jid, ts_ms],
            )?;
            Ok(changed > 0)
        } else {
            let changed = self.connection.execute(
                "DELETE FROM wa_chat_labels WHERE label = ?1 AND jid = ?2",
                params![label, jid],
            )?;
            Ok(changed > 0)
        }
    }

    /// Takes a label off a chat by every JID stored for it.
    pub fn clear_wa_chat_label(&self, chat: &str, label: &str) -> Result<usize> {
        self.connection.execute(
            "DELETE FROM wa_chat_labels WHERE chat = ?1 AND label = ?2",
            params![chat, label],
        )
    }

    /// Replaces the whole wire mirror with one verified view, in one batch.
    /// The caller sets the import state after this succeeds. Local labels and
    /// their memberships are not touched.
    pub fn replace_wa_labels(
        &self,
        labels: &[WaLabelRow],
        memberships: &[WaMembershipRow],
    ) -> Result<()> {
        let transaction = super::Batch::begin(&self.connection)?;
        transaction.execute("DELETE FROM wa_chat_labels", [])?;
        transaction.execute("DELETE FROM wa_labels", [])?;
        for label in labels {
            Self::write_wa_label(&transaction, label)?;
        }
        for membership in memberships {
            transaction.execute(
                "INSERT INTO wa_chat_labels (label, chat, jid, action_timestamp_ms)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(label, jid) DO UPDATE SET
                    chat = excluded.chat,
                    action_timestamp_ms = excluded.action_timestamp_ms",
                params![
                    membership.label,
                    membership.chat,
                    membership.jid,
                    membership.action_timestamp_ms,
                ],
            )?;
        }
        transaction.commit()
    }

    /// Applies one mutation in the order the worker received it.
    pub fn apply_wa_change(&self, change: &WaLabelChange) -> Result<()> {
        match change {
            WaLabelChange::Upsert(label) => self.upsert_wa_label(label),
            WaLabelChange::Delete { wire_id } => {
                self.delete_wa_label(wire_id)?;
                Ok(())
            }
            WaLabelChange::Add(membership) => {
                self.set_wa_membership(
                    &membership.label,
                    &membership.chat,
                    &membership.jid,
                    true,
                    membership.action_timestamp_ms,
                )?;
                Ok(())
            }
            WaLabelChange::Remove(membership) => {
                self.set_wa_membership(
                    &membership.label,
                    &membership.chat,
                    &membership.jid,
                    false,
                    membership.action_timestamp_ms,
                )?;
                Ok(())
            }
        }
    }

    /// Writes one label row. The display colour always follows the wire
    /// index, so an unknown index falls back instead of storing a blank.
    fn write_wa_label(connection: &Connection, label: &WaLabelRow) -> Result<()> {
        connection.execute(
            "INSERT INTO wa_labels (wire_id, name, color_index, color, order_index, active,
                immutable, predefined_id, list_type, mute_end_time_ms, action_timestamp_ms, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(wire_id) DO UPDATE SET
                name = excluded.name,
                color_index = excluded.color_index,
                color = excluded.color,
                order_index = excluded.order_index,
                active = excluded.active,
                immutable = excluded.immutable,
                predefined_id = excluded.predefined_id,
                list_type = excluded.list_type,
                mute_end_time_ms = excluded.mute_end_time_ms,
                action_timestamp_ms = excluded.action_timestamp_ms,
                updated_at = excluded.updated_at",
            params![
                label.wire_id,
                label.name,
                label.color_index,
                wire_label_color(label.color_index),
                label.order_index,
                label.active,
                label.immutable,
                label.predefined_id,
                label.list_type,
                label.mute_end_time_ms,
                label.action_timestamp_ms,
                label.updated_at,
            ],
        )?;
        Ok(())
    }

    /// An id that is free, derived from the creation time.
    fn label_id(&self, created_at: i64) -> Result<String> {
        for suffix in 0..1000 {
            let id = if suffix == 0 {
                format!("label-{created_at}")
            } else {
                format!("label-{created_at}-{suffix}")
            };
            let taken: i64 = self.connection.query_row(
                "SELECT COUNT(*) FROM local_labels WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )?;
            if taken == 0 {
                return Ok(id);
            }
        }
        Ok(format!("label-{created_at}-{}", self.labels()?.len()))
    }
}

fn wa_label_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WaLabelRow> {
    Ok(WaLabelRow {
        wire_id: row.get(0)?,
        name: row.get(1)?,
        color_index: row.get(2)?,
        color: row.get(3)?,
        order_index: row.get(4)?,
        active: row.get(5)?,
        immutable: row.get(6)?,
        predefined_id: row.get(7)?,
        list_type: row.get(8)?,
        mute_end_time_ms: row.get(9)?,
        action_timestamp_ms: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

/// Trims a label name and caps its length.
fn clean_name(name: &str) -> String {
    name.trim().chars().take(NAME_LIMIT).collect()
}

/// Normalises `#rgb`, `#rrggbb`, `rgb` and `rrggbb` to `#rrggbb`.
///
/// Anything else falls back to [`DEFAULT_COLOR`], so a stray paste cannot make
/// a label invisible.
pub fn clean_color(color: &str) -> String {
    let raw = color.trim().trim_start_matches('#');
    let expanded = match raw.len() {
        3 => raw.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => raw.to_owned(),
        _ => return DEFAULT_COLOR.to_owned(),
    };
    if !expanded.chars().all(|c| c.is_ascii_hexdigit()) {
        return DEFAULT_COLOR.to_owned();
    }
    format!("#{}", expanded.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive() -> Archive {
        Archive::in_memory().expect("opens")
    }

    #[test]
    fn labels_are_created_in_order_and_names_are_unique() {
        let archive = archive();
        let first = archive
            .create_label("Novos Clientes", "#FF8800", 10)
            .expect("create")
            .expect("created");
        assert_eq!(first.name, "Novos Clientes");
        assert_eq!(first.color_hex, "#ff8800", "colours normalise");
        assert_eq!(first.created_at, 10);
        let second = archive
            .create_label("Pagamento Pendente", "3b82f6", 20)
            .expect("create")
            .expect("created");
        assert_eq!(second.color_hex, "#3b82f6", "a bare hex is accepted");
        assert!(
            archive
                .create_label("novos clientes", "#000000", 30)
                .expect("create")
                .is_none(),
            "names are unique regardless of case"
        );
        assert!(
            archive
                .create_label("   ", "#000000", 40)
                .expect("create")
                .is_none()
        );
        assert_eq!(
            archive.labels().expect("labels").len(),
            2,
            "only the two good ones are stored"
        );
    }

    #[test]
    fn the_ceiling_is_twenty_labels() {
        let archive = archive();
        for index in 0..LABEL_LIMIT {
            assert!(
                archive
                    .create_label(&format!("Label {index}"), "#101010", index as i64)
                    .expect("create")
                    .is_some(),
                "label {index} fits"
            );
        }
        assert!(
            archive
                .create_label("One too many", "#101010", 99)
                .expect("create")
                .is_none(),
            "the twenty-first label is refused"
        );
        assert_eq!(archive.labels().expect("labels").len(), LABEL_LIMIT);
    }

    #[test]
    fn a_chat_can_wear_several_labels_and_deleting_one_takes_it_off() {
        let archive = archive();
        archive
            .ensure_chat("1@s.whatsapp.net", "Ana")
            .expect("chat");
        archive
            .ensure_chat("2@s.whatsapp.net", "Bia")
            .expect("chat");
        let work = archive
            .create_label("Trabalho", "#111111", 1)
            .expect("create")
            .expect("created");
        let money = archive
            .create_label("Dinheiro", "#222222", 2)
            .expect("create")
            .expect("created");
        archive
            .set_chat_labels("1@s.whatsapp.net", &[work.id.clone(), money.id.clone()])
            .expect("assign");
        archive
            .set_chat_labels("2@s.whatsapp.net", std::slice::from_ref(&money.id))
            .expect("assign");
        assert_eq!(
            archive.chat_labels("1@s.whatsapp.net").expect("labels"),
            vec![work.id.clone(), money.id.clone()]
        );
        assert_eq!(
            archive.chat_labels("2@s.whatsapp.net").expect("labels"),
            vec![money.id.clone()],
            "the money label is on both chats"
        );

        // Unassigning is assigning a shorter list.
        archive
            .set_chat_labels("1@s.whatsapp.net", std::slice::from_ref(&work.id))
            .expect("assign");
        assert_eq!(
            archive.chat_labels("1@s.whatsapp.net").expect("labels"),
            vec![work.id.clone()]
        );
        assert!(archive.delete_label(&money.id).expect("delete"));
        assert!(
            archive
                .chat_labels("2@s.whatsapp.net")
                .expect("labels")
                .is_empty(),
            "deleting a label takes it off every chat"
        );
        assert_eq!(archive.labels().expect("labels").len(), 1);
    }

    #[test]
    fn labels_made_in_the_same_second_keep_their_order() {
        let archive = archive();
        for name in ["Zeta", "Alpha", "Mid"] {
            archive
                .create_label(name, "#111111", 7)
                .expect("create")
                .expect("created");
        }
        let names: Vec<String> = archive
            .labels()
            .expect("labels")
            .into_iter()
            .map(|label| label.name)
            .collect();
        assert_eq!(names, ["Zeta", "Alpha", "Mid"]);
    }

    #[test]
    fn a_deleted_label_cannot_be_put_back_on_a_chat() {
        let archive = archive();
        archive
            .ensure_chat("1@s.whatsapp.net", "Ana")
            .expect("chat");
        archive
            .set_chat_labels("1@s.whatsapp.net", &["label-gone".to_owned()])
            .expect("assign");
        let stored: i64 = archive
            .connection
            .query_row("SELECT COUNT(*) FROM local_chat_labels", [], |row| {
                row.get(0)
            })
            .expect("count");
        assert_eq!(stored, 0);
    }

    #[test]
    fn colours_fall_back_to_the_default() {
        assert_eq!(clean_color("#abc"), "#aabbcc");
        assert_eq!(clean_color("AABBCC"), "#aabbcc");
        assert_eq!(clean_color(""), DEFAULT_COLOR);
        assert_eq!(clean_color("not a colour"), DEFAULT_COLOR);
        assert_eq!(clean_color("#12345"), DEFAULT_COLOR);
    }

    fn wire_label(wire_id: &str, name: &str, order: Option<i32>) -> WaLabelRow {
        WaLabelRow {
            wire_id: wire_id.to_owned(),
            name: name.to_owned(),
            order_index: order,
            updated_at: 1,
            ..WaLabelRow::default()
        }
    }

    #[test]
    fn an_older_archive_gains_the_wire_tables_and_keeps_local_labels() {
        use rusqlite::Connection;

        let connection = Connection::open_in_memory().expect("opens");
        connection
            .execute_batch(super::super::SCHEMA)
            .expect("core schema");
        // The labels schema an archive had before WhatsApp labels existed.
        connection
            .execute_batch(
                "CREATE TABLE local_labels (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    color TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE local_chat_labels (
                    chat TEXT NOT NULL,
                    label TEXT NOT NULL,
                    PRIMARY KEY (chat, label)
                );
                CREATE INDEX local_chat_labels_by_label ON local_chat_labels (label);",
            )
            .expect("old labels schema");
        connection
            .execute(
                "INSERT INTO local_labels (id, name, color, created_at)
                 VALUES ('label-1', 'Local', '#112233', 1)",
                [],
            )
            .expect("local label");
        connection
            .execute(
                "INSERT INTO local_chat_labels (chat, label)
                 VALUES ('1@s.whatsapp.net', 'label-1')",
                [],
            )
            .expect("local membership");

        let archive = Archive::prepare(connection).expect("migrates");

        assert_eq!(archive.labels().expect("labels").len(), 1);
        assert_eq!(
            archive
                .chat_labels("1@s.whatsapp.net")
                .expect("chat labels"),
            ["label-1"]
        );
        assert!(archive.wire_labels().expect("wire labels").is_empty());
        assert!(
            archive
                .wire_chat_labels("1@s.whatsapp.net")
                .expect("wire chat labels")
                .is_empty()
        );
        let tables: i64 = archive
            .connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'
                   AND name IN ('wa_labels', 'wa_chat_labels')",
                [],
                |row| row.get(0),
            )
            .expect("tables");
        assert_eq!(tables, 2, "the wire tables were added");
    }

    #[test]
    fn wire_labels_keep_the_phones_order_and_every_field() {
        let archive = archive();
        for (id, order) in [
            ("10", Some(1)),
            ("2", Some(1)),
            ("alpha", Some(1)),
            ("1", None),
            ("3", Some(0)),
        ] {
            archive
                .upsert_wa_label(&wire_label(id, id, order))
                .expect("upsert");
        }
        let ids: Vec<String> = archive
            .wire_labels()
            .expect("labels")
            .into_iter()
            .map(|label| label.wire_id)
            .collect();
        assert_eq!(ids, ["3", "2", "10", "alpha", "1"]);
        assert_eq!(archive.next_wire_order().expect("order"), 2);

        let long_name = "A name longer than the local limit of thirty-two characters";
        let row = WaLabelRow {
            wire_id: "7".to_owned(),
            name: long_name.to_owned(),
            color_index: Some(3),
            color: "ignored".to_owned(),
            order_index: Some(4),
            active: false,
            immutable: true,
            predefined_id: Some(9),
            list_type: Some(5),
            mute_end_time_ms: Some(1_234),
            action_timestamp_ms: Some(5_678),
            updated_at: 42,
        };
        archive.upsert_wa_label(&row).expect("upsert");
        let stored = archive.wire_label_row("7").expect("row").expect("stored");
        assert_eq!(stored.name, long_name, "imported names are stored whole");
        assert_eq!(stored.color, "#dfaef0", "the hex comes from the wire index");
        assert_eq!(stored.color_index, Some(3));
        assert_eq!(stored.order_index, Some(4));
        assert!(!stored.active);
        assert!(stored.immutable);
        assert_eq!(stored.predefined_id, Some(9));
        assert_eq!(stored.list_type, Some(5));
        assert_eq!(stored.mute_end_time_ms, Some(1_234));
        assert_eq!(stored.action_timestamp_ms, Some(5_678));
        assert_eq!(stored.updated_at, 42);

        let unknown = WaLabelRow {
            wire_id: "8".to_owned(),
            color_index: Some(99),
            ..WaLabelRow::default()
        };
        archive.upsert_wa_label(&unknown).expect("upsert");
        assert_eq!(
            archive
                .wire_label_row("8")
                .expect("row")
                .expect("stored")
                .color,
            DEFAULT_COLOR
        );
        assert_eq!(wire_label_color(Some(0)), "#ff9485");
        assert_eq!(wire_label_color(Some(19)), "#9368cf");
        assert_eq!(wire_label_color(Some(99)), DEFAULT_COLOR);
        assert_eq!(wire_label_color(Some(-1)), DEFAULT_COLOR);
        assert_eq!(wire_label_color(None), DEFAULT_COLOR);
        assert_eq!(WIRE_LABEL_COLORS.len(), WIRE_LABEL_LIMIT);
        assert_eq!(WIRE_LABEL_LIMIT, 20);
    }

    #[test]
    fn wire_ids_are_monotonic_and_above_ids_already_stored() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("archive.db");
        let key = [31; 32];
        {
            let archive = Archive::open_encrypted_for_test(&path, &key).expect("open");
            assert_eq!(archive.next_wire_label_id(1_000).expect("id"), "1000");
            assert_eq!(archive.next_wire_label_id(1_000).expect("id"), "1001");
            archive
                .upsert_wa_label(&wire_label("5000", "Phone", None))
                .expect("upsert");
            assert_eq!(archive.next_wire_label_id(1_000).expect("id"), "5001");
            assert_eq!(archive.next_wire_label_id(9_000).expect("id"), "9000");
        }
        let archive = Archive::open_encrypted_for_test(&path, &key).expect("reopen");
        assert_eq!(
            archive.next_wire_label_id(1).expect("id"),
            "9001",
            "the cursor survives reopening"
        );
    }

    #[test]
    fn memberships_keep_the_exact_jid_and_delete_only_that_one() {
        let archive = archive();
        let chat = "1@s.whatsapp.net";
        archive
            .set_wa_membership("1", chat, "1@s.whatsapp.net", true, Some(10))
            .expect("add");
        archive
            .set_wa_membership("1", chat, "999@lid", true, Some(11))
            .expect("alias");
        assert!(
            archive.wire_chat_labels(chat).expect("labels").is_empty(),
            "a membership waits for its definition"
        );
        archive
            .upsert_wa_label(&wire_label("1", "Clientes", Some(0)))
            .expect("label");
        assert_eq!(archive.wire_chat_labels(chat).expect("labels"), ["1"]);
        assert_eq!(
            archive.wire_chat_label_rows(chat).expect("rows").len(),
            2,
            "both aliases are stored"
        );

        assert!(
            archive
                .set_wa_membership("1", chat, "999@lid", false, Some(12))
                .expect("remove")
        );
        let rows = archive.wire_chat_label_rows(chat).expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].jid, "1@s.whatsapp.net");
        assert!(
            !archive
                .set_wa_membership("1", chat, "999@lid", false, Some(13))
                .expect("remove again"),
            "removing an absent alias changes nothing"
        );
        assert!(
            archive
                .set_wa_membership("1", chat, "1@s.whatsapp.net", false, Some(14))
                .expect("remove")
        );
        assert!(archive.wire_chat_labels(chat).expect("labels").is_empty());
    }

    #[test]
    fn replacing_labels_swaps_the_wire_mirror_and_leaves_local_labels_alone() {
        let archive = archive();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Ana").expect("chat");
        let local = archive
            .create_label("Local", "#101010", 1)
            .expect("create")
            .expect("created");
        archive
            .set_chat_labels(chat, std::slice::from_ref(&local.id))
            .expect("assign");
        archive
            .upsert_wa_label(&wire_label("1", "Old", Some(0)))
            .expect("label");
        archive
            .set_wa_membership("1", chat, chat, true, Some(1))
            .expect("membership");

        // A failure while replacing rolls the whole swap back.
        archive
            .connection
            .execute_batch(
                "CREATE TRIGGER reject_wa_label BEFORE INSERT ON wa_labels
                 BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;",
            )
            .expect("trigger");
        assert!(
            archive
                .replace_wa_labels(&[wire_label("2", "New", Some(0))], &[])
                .is_err()
        );
        assert_eq!(archive.wire_labels().expect("labels").len(), 1);
        assert_eq!(archive.wire_chat_labels(chat).expect("labels"), ["1"]);
        archive
            .connection
            .execute_batch("DROP TRIGGER reject_wa_label")
            .expect("drop");

        // The confirmed-empty view clears only the wire mirror.
        archive.replace_wa_labels(&[], &[]).expect("replace");
        assert!(archive.wire_labels().expect("labels").is_empty());
        assert!(archive.wire_chat_labels(chat).expect("labels").is_empty());
        assert_eq!(archive.labels().expect("labels").len(), 1);
        assert_eq!(archive.chat_labels(chat).expect("labels"), [local.id]);
    }

    #[test]
    fn a_privacy_mapping_rekeys_wire_memberships_beside_local_labels() {
        let archive = archive();
        let lid = "9@lid";
        let phone = "1@s.whatsapp.net";
        archive.ensure_chat(lid, "Lid").expect("chat");
        let local = archive
            .create_label("Local", "#101010", 1)
            .expect("create")
            .expect("created");
        archive
            .set_chat_labels(lid, std::slice::from_ref(&local.id))
            .expect("local");
        archive
            .upsert_wa_label(&wire_label("1", "Clientes", Some(0)))
            .expect("label");
        archive
            .set_wa_membership("1", lid, lid, true, Some(5))
            .expect("membership");

        assert!(archive.put_lid("9", "1").expect("merge"));

        assert_eq!(archive.chat_labels(phone).expect("local"), [local.id]);
        assert_eq!(archive.wire_chat_labels(phone).expect("wire"), ["1"]);
        assert!(
            archive.wire_chat_labels(lid).expect("wire").is_empty(),
            "the privacy-id chat keeps no membership"
        );
        let rows = archive.wire_chat_label_rows(phone).expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].jid, lid, "the exact wire JID is kept for removal");
    }

    #[test]
    fn clearing_or_deleting_a_chat_drops_its_wire_memberships_and_clear_resets_all() {
        let archive = archive();
        let first = "1@s.whatsapp.net";
        let second = "2@s.whatsapp.net";
        archive
            .upsert_wa_label(&wire_label("1", "Clientes", Some(0)))
            .expect("label");
        archive
            .set_wa_membership("1", first, first, true, Some(1))
            .expect("first");
        archive
            .set_wa_membership("1", second, second, true, Some(2))
            .expect("second");
        archive.next_wire_label_id(10).expect("cursor");

        archive.clear_chat(first).expect("clear chat");
        assert!(archive.wire_chat_labels(first).expect("wire").is_empty());
        assert_eq!(archive.wire_chat_labels(second).expect("wire"), ["1"]);
        assert_eq!(
            archive.wire_label_count().expect("count"),
            1,
            "the definition stays"
        );

        archive.delete_chat(second).expect("delete chat");
        assert!(archive.wire_chat_labels(second).expect("wire").is_empty());
        assert_eq!(archive.wire_label_count().expect("count"), 1);

        archive.clear().expect("clear archive");
        assert!(archive.wire_labels().expect("labels").is_empty());
        assert!(archive.wire_chat_labels(first).expect("wire").is_empty());
    }

    #[test]
    fn a_chat_carries_wire_labels_before_local_ones() {
        let archive = archive();
        let chat = "1@s.whatsapp.net";
        archive
            .upsert_wa_label(&wire_label("10", "Wire", Some(1)))
            .expect("wire");
        archive
            .upsert_wa_label(&wire_label("2", "Other", Some(0)))
            .expect("wire");
        archive
            .set_wa_membership("10", chat, chat, true, Some(1))
            .expect("membership");
        archive
            .set_wa_membership("2", chat, chat, true, Some(2))
            .expect("membership");
        let local = archive
            .create_label("Local", "#101010", 1)
            .expect("create")
            .expect("created");
        archive
            .set_chat_labels(chat, std::slice::from_ref(&local.id))
            .expect("local");

        assert_eq!(
            archive.chat_label_ids(chat).expect("ids"),
            vec!["wa:2".to_owned(), "wa:10".to_owned(), local.id]
        );
        assert_eq!(archive.wire_chat_labels(chat).expect("wire"), ["2", "10"]);
    }

    #[test]
    fn the_wire_ceiling_is_twenty_and_the_archive_reports_its_count() {
        let archive = archive();
        for index in 0..WIRE_LABEL_LIMIT {
            archive
                .upsert_wa_label(&wire_label(&index.to_string(), "Label", Some(index as i32)))
                .expect("upsert");
        }
        assert_eq!(archive.wire_label_count().expect("count"), WIRE_LABEL_LIMIT);
        assert_eq!(WIRE_LABEL_LIMIT, 20);
        // The archive stores what it is given; the worker checks the ceiling.
        archive
            .upsert_wa_label(&wire_label("extra", "Label", Some(20)))
            .expect("upsert");
        assert_eq!(
            archive.wire_label_count().expect("count"),
            WIRE_LABEL_LIMIT + 1
        );
    }

    #[test]
    fn the_wire_mirror_can_be_read_whole_for_diffing() {
        let archive = archive();
        archive
            .set_wa_membership("1", "1@s.whatsapp.net", "999@lid", true, Some(4))
            .expect("first");
        archive
            .set_wa_membership("2", "2@s.whatsapp.net", "2@s.whatsapp.net", true, Some(5))
            .expect("second");
        let rows = archive.wire_memberships().expect("memberships");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "1");
        assert_eq!(rows[0].jid, "999@lid");
        assert_eq!(rows[1].label, "2");
    }

    #[test]
    fn label_rows_keep_names_and_jids_out_of_debug() {
        let label = WaLabelRow {
            wire_id: "42".into(),
            name: "Secret".into(),
            ..WaLabelRow::default()
        };
        let printed = format!("{label:?}");
        assert!(!printed.contains("42"));
        assert!(!printed.contains("Secret"));

        let membership = WaMembershipRow {
            label: "42".into(),
            chat: "1@s.whatsapp.net".into(),
            jid: "999@lid".into(),
            action_timestamp_ms: None,
        };
        let printed = format!("{membership:?}");
        assert!(!printed.contains("42"));
        assert!(!printed.contains("1@s.whatsapp.net"));
        assert!(!printed.contains("999@lid"));
    }

    #[test]
    fn a_change_applies_in_the_order_it_is_given() {
        let archive = archive();
        let chat = "1@s.whatsapp.net";
        archive
            .apply_wa_change(&WaLabelChange::Upsert(wire_label("1", "Clientes", Some(0))))
            .expect("upsert");
        archive
            .apply_wa_change(&WaLabelChange::Add(WaMembershipRow {
                label: "1".to_owned(),
                chat: chat.to_owned(),
                jid: chat.to_owned(),
                action_timestamp_ms: Some(1),
            }))
            .expect("add");
        assert_eq!(archive.wire_chat_labels(chat).expect("labels"), ["1"]);
        archive
            .apply_wa_change(&WaLabelChange::Remove(WaMembershipRow {
                label: "1".to_owned(),
                chat: chat.to_owned(),
                jid: chat.to_owned(),
                action_timestamp_ms: Some(2),
            }))
            .expect("remove");
        assert!(archive.wire_chat_labels(chat).expect("labels").is_empty());
        archive
            .apply_wa_change(&WaLabelChange::Delete {
                wire_id: "1".to_owned(),
            })
            .expect("delete");
        assert!(archive.wire_label_row("1").expect("row").is_none());
    }
}
