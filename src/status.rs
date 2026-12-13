//! Ordering and navigation for received status updates.
//!
//! The archive keeps one row per status. The list column groups them into one
//! poster per contact and the viewer walks the sequence the contact list
//! presents: posters newest first, and each poster's own updates oldest first.
//! Nothing here touches the archive or the protocol.

use std::collections::HashMap;

use crate::model::Status;

/// Where the viewer stands: one status, by its poster and id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StatusView {
    pub sender: String,
    pub id: String,
}

impl StatusView {
    pub fn new(sender: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            sender: sender.into(),
            id: id.into(),
        }
    }
}

/// The pair that names one status in the archive and in an account's maps.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StatusKey {
    pub sender: String,
    pub id: String,
}

impl StatusKey {
    pub fn new(sender: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            sender: sender.into(),
            id: id.into(),
        }
    }
}

/// The key a status's video is played under in the shared player, so it never
/// collides with a chat message's id.
pub fn video_key(sender: &str, id: &str) -> String {
    format!("status:{sender}:{id}")
}

/// One contact's live statuses, newest last, with the one the row shows.
#[derive(Clone, Debug)]
pub struct Poster {
    pub sender: String,
    pub latest: Status,
    pub seen_count: usize,
    pub count: usize,
}

impl Poster {
    /// Whether any of the poster's statuses has not been shown here.
    pub fn unseen(&self) -> bool {
        self.seen_count < self.count
    }
}

/// The statuses that are still live at `now`, grouped by poster.
fn live_by_poster(statuses: &[Status], now: i64) -> Vec<Vec<&Status>> {
    // Newest first, so the first sighting of a sender is the newest poster.
    let mut live: Vec<&Status> = statuses
        .iter()
        .filter(|status| !status.is_expired(now))
        .collect();
    live.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| b.id.cmp(&a.id)));
    let mut order: Vec<&str> = Vec::new();
    let mut groups: HashMap<&str, Vec<&Status>> = HashMap::new();
    for status in live {
        let sender = status.sender.as_str();
        if !groups.contains_key(sender) {
            order.push(sender);
        }
        groups.entry(sender).or_default().push(status);
    }
    order
        .into_iter()
        .filter_map(|sender| {
            let mut group = groups.remove(sender)?;
            // Inside a poster the viewer runs oldest to newest.
            group.reverse();
            Some(group)
        })
        .collect()
}

/// The viewer's flat sequence: posters newest first, each poster's updates
/// oldest first.
pub fn sequence(statuses: &[Status], now: i64) -> Vec<StatusView> {
    live_by_poster(statuses, now)
        .into_iter()
        .flatten()
        .map(|status| StatusView::new(status.sender.clone(), status.id.clone()))
        .collect()
}

/// One row per contact, newest poster first, showing that poster's own latest
/// status and how much of it was already seen here.
pub fn posters(statuses: &[Status], now: i64) -> Vec<Poster> {
    live_by_poster(statuses, now)
        .into_iter()
        .filter_map(|group| {
            let latest = (*group.last()?).clone();
            let seen_count = group.iter().filter(|status| status.seen).count();
            Some(Poster {
                sender: latest.sender.clone(),
                latest,
                seen_count,
                count: group.len(),
            })
        })
        .collect()
}

/// Where the viewer opens: the first status not yet shown, else the newest
/// status of the newest poster.
pub fn start_index(sequence: &[StatusView], statuses: &[Status]) -> usize {
    if sequence.is_empty() {
        return 0;
    }
    let seen = |view: &StatusView| {
        statuses
            .iter()
            .find(|status| status.sender == view.sender && status.id == view.id)
            .is_some_and(|status| status.seen)
    };
    if let Some(index) = sequence.iter().position(|view| !seen(view)) {
        return index;
    }
    // The newest poster's newest status is the last of its contiguous run.
    let first = &sequence[0].sender;
    sequence
        .iter()
        .rposition(|view| &view.sender == first)
        .unwrap_or(0)
}

/// The index reached by stepping `delta` from `current`, clamped to the ends.
pub fn step(sequence: &[StatusView], current: usize, delta: i32) -> usize {
    if sequence.is_empty() {
        return 0;
    }
    let last = sequence.len() - 1;
    if delta.is_negative() {
        current.saturating_sub(delta.unsigned_abs() as usize)
    } else {
        current.saturating_add(delta as usize).min(last)
    }
}

/// Where `view` sits in the current sequence, if it is still live.
pub fn position(sequence: &[StatusView], view: &StatusView) -> Option<usize> {
    sequence.iter().position(|candidate| candidate == view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Content;

    fn status(sender: &str, id: &str, at: i64, seen: bool) -> Status {
        Status {
            id: id.to_owned(),
            sender: sender.to_owned(),
            sender_name: None,
            timestamp: at,
            expires_at: at + crate::model::STATUS_TTL_SECS,
            content: Content::text(format!("{sender} {id}")),
            thumbnail: None,
            seen,
        }
    }

    #[test]
    fn a_status_expires_after_a_full_day_and_not_a_second_sooner() {
        let posted = 1_000_000;
        let status = status("a@s.whatsapp.net", "one", posted, false);
        assert!(!status.is_expired(posted + crate::model::STATUS_TTL_SECS - 1));
        assert!(status.is_expired(posted + crate::model::STATUS_TTL_SECS));
    }

    #[test]
    fn posters_are_newest_first_and_their_updates_oldest_first() {
        let statuses = vec![
            status("old@s.whatsapp.net", "a", 100, false),
            status("new@s.whatsapp.net", "b", 300, false),
            status("old@s.whatsapp.net", "c", 200, false),
            status("new@s.whatsapp.net", "d", 400, false),
        ];
        let rows = sequence(&statuses, 500);
        let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["b", "d", "a", "c"]);
        let posters = posters(&statuses, 500);
        assert_eq!(posters[0].sender, "new@s.whatsapp.net");
        assert_eq!(posters[0].latest.id, "d");
        assert_eq!(posters[0].count, 2);
        assert_eq!(posters[0].seen_count, 0);
    }

    #[test]
    fn expired_statuses_leave_the_sequence_and_the_posters() {
        let posted = 1_000_000;
        let statuses = vec![
            status("a@s.whatsapp.net", "gone", posted, false),
            status("a@s.whatsapp.net", "live", posted + 2, false),
        ];
        let now = posted + crate::model::STATUS_TTL_SECS;
        assert!(statuses[0].is_expired(now));
        assert_eq!(sequence(&statuses, now).len(), 1);
        assert_eq!(posters(&statuses, now).len(), 1);
        assert!(sequence(&statuses, now)[0].id == "live");
    }

    #[test]
    fn the_viewer_starts_at_the_first_unseen_else_the_newest() {
        let statuses = vec![
            status("a@s.whatsapp.net", "old", 100, true),
            status("a@s.whatsapp.net", "new", 200, false),
            status("b@s.whatsapp.net", "other", 300, true),
        ];
        let rows = sequence(&statuses, 500);
        // Posters newest first: b, then a.
        assert_eq!(rows[0].id, "other");
        assert_eq!(rows[1].id, "old");
        assert_eq!(rows[2].id, "new");
        assert_eq!(start_index(&rows, &statuses), 2);
        let seen: Vec<_> = statuses
            .iter()
            .map(|status| Status {
                seen: true,
                ..status.clone()
            })
            .collect();
        assert_eq!(start_index(&rows, &seen), 0);
    }

    #[test]
    fn stepping_stops_at_both_ends() {
        let statuses = vec![
            status("a@s.whatsapp.net", "one", 100, false),
            status("a@s.whatsapp.net", "two", 200, false),
        ];
        let rows = sequence(&statuses, 500);
        assert_eq!(step(&rows, 0, -3), 0);
        assert_eq!(step(&rows, 0, 1), 1);
        assert_eq!(step(&rows, 1, 5), 1);
    }

    #[test]
    fn a_status_video_never_shares_a_message_id() {
        assert_eq!(
            video_key("a@s.whatsapp.net", "m"),
            "status:a@s.whatsapp.net:m"
        );
    }
}
