//! Chats snoozed in this client only.
//!
//! A snooze is a local row in the encrypted archive: setting or clearing one
//! sends nothing to WhatsApp, and no connection is needed for either. When
//! the time comes due the row is taken out and the chat is reported back to
//! the interface, which shows it in the list again and tells the reader.

use super::*;
use crate::util::{SNOOZE_MAX_LEAD, SNOOZE_MIN_LEAD};

impl Worker {
    /// Stores or clears one chat's snooze. Refused, storing nothing, when
    /// the time is outside the allowed window, the chat is not known, or the
    /// chat is locked. Clearing always succeeds, even when absent.
    pub(super) fn set_snoozed(&self, chat: ChatId, until: Option<i64>) {
        let chat = self.canonical_str(&chat);
        let now = crate::util::now();
        match until {
            Some(until) => {
                if !(now + SNOOZE_MIN_LEAD..=now + SNOOZE_MAX_LEAD).contains(&until) {
                    log::info!("snooze refused: time outside the allowed window");
                    return;
                }
                match self.archive.chat(&chat) {
                    Ok(Some(row)) if !row.locked => {}
                    Ok(Some(_)) => {
                        log::info!("snooze refused: chat is locked");
                        return;
                    }
                    Ok(None) => {
                        log::info!("snooze refused: chat not known");
                        return;
                    }
                    Err(error) => {
                        log::warn!("could not read a chat to snooze it: {error}");
                        return;
                    }
                }
                match self.archive.set_snoozed(&chat, until, now) {
                    Ok(_) => self.emit_chat(&chat),
                    Err(error) => log::warn!("could not snooze a chat: {error}"),
                }
            }
            None => match self.archive.clear_snoozed(&chat) {
                Ok(_) => self.emit_chat(&chat),
                Err(error) => log::warn!("could not unsnooze a chat: {error}"),
            },
        }
    }

    /// Brings back every chat whose snooze has come due: each chat is
    /// re-emitted without its snooze, and one [`Event::SnoozeReturned`]
    /// reports them all. Runs disconnected as well; only the privacy
    /// recovery gate holds it, so a due return is never announced for a
    /// chat whose lock state is not known yet.
    pub(super) fn pump_snoozed(&mut self) {
        if !self.privacy_ready {
            return;
        }
        let now = crate::util::now();
        let returned = match self.archive.expire_snoozed(now) {
            Ok(returned) => returned,
            Err(error) => {
                log::warn!("could not expire snoozed chats: {error}");
                return;
            }
        };
        if returned.is_empty() {
            return;
        }
        for item in &returned {
            self.emit_chat(&item.chat);
        }
        self.emit(Event::SnoozeReturned(returned));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Content, Message};

    const PEER: &str = "15550002222@s.whatsapp.net";
    const OTHER: &str = "15550003333@s.whatsapp.net";

    fn drain(events: &std::sync::mpsc::Receiver<Event>) -> Vec<Event> {
        events.try_iter().collect()
    }

    fn snoozed_until(worker: &Worker, chat: &str) -> Option<i64> {
        worker.archive.chat(chat).unwrap().unwrap().snoozed_until
    }

    fn chat_updated(events: &[Event], chat: &str) -> Option<Option<i64>> {
        events.iter().find_map(|event| match event {
            Event::ChatUpdated(row) if row.id == chat => Some(row.snoozed_until),
            _ => None,
        })
    }

    #[test]
    fn a_snooze_is_stored_and_emitted() {
        let (worker, events, _inbox, _wa) = super::super::tests::worker();
        worker.archive.ensure_chat(PEER, "Fixture").unwrap();
        let until = crate::util::now() + SNOOZE_MIN_LEAD + 60;
        worker.set_snoozed(PEER.into(), Some(until));
        let said = drain(&events);
        assert_eq!(chat_updated(&said, PEER), Some(Some(until)));
        assert_eq!(snoozed_until(&worker, PEER), Some(until));
        assert_eq!(
            worker
                .archive
                .snoozed_row(PEER)
                .unwrap()
                .unwrap()
                .snoozed_until,
            until
        );
    }

    #[test]
    fn an_unsnooze_clears_a_snooze_and_an_absent_one() {
        let (worker, events, _inbox, _wa) = super::super::tests::worker();
        worker.archive.ensure_chat(PEER, "Fixture").unwrap();
        let until = crate::util::now() + SNOOZE_MIN_LEAD + 60;
        worker.set_snoozed(PEER.into(), Some(until));
        let _ = drain(&events);
        worker.set_snoozed(PEER.into(), None);
        let said = drain(&events);
        assert_eq!(chat_updated(&said, PEER), Some(None));
        assert_eq!(snoozed_until(&worker, PEER), None);
        // Clearing again changes nothing and still only re-emits the chat.
        worker.set_snoozed(PEER.into(), None);
        assert_eq!(snoozed_until(&worker, PEER), None);
    }

    #[tokio::test]
    async fn snoozing_refuses_past_too_far_locked_and_missing_chats() {
        let (mut worker, events, _inbox, _wa) = super::super::tests::worker();
        worker.archive.ensure_chat(PEER, "Fixture").unwrap();
        worker.archive.ensure_chat(OTHER, "Locked").unwrap();
        worker.archive.set_locked(OTHER, true).unwrap();
        let now = crate::util::now();
        for (chat, until) in [
            (PEER, now + SNOOZE_MIN_LEAD - 1),
            (PEER, now + SNOOZE_MAX_LEAD + 1),
            (OTHER, now + SNOOZE_MIN_LEAD + 60),
            ("15550004444@s.whatsapp.net", now + SNOOZE_MIN_LEAD + 60),
        ] {
            worker
                .handle_command(Command::SetSnoozed(chat.into(), Some(until)))
                .await;
            assert!(
                worker.archive.snoozed_row(chat).unwrap().is_none(),
                "nothing stored for {chat} at {until}"
            );
            assert!(
                drain(&events).is_empty(),
                "a refusal emits nothing for {chat}"
            );
        }
        // The window's edges themselves are accepted.
        worker.set_snoozed(PEER.into(), Some(now + SNOOZE_MIN_LEAD));
        assert!(worker.archive.snoozed_row(PEER).unwrap().is_some());
    }

    #[test]
    fn a_due_snooze_returns_once_and_then_stays_quiet() {
        let (mut worker, events, _inbox, _wa) = super::super::tests::worker();
        worker.archive.ensure_chat(PEER, "Fixture").unwrap();
        let now = crate::util::now();
        worker
            .archive
            .insert_message(
                &Message {
                    id: "one".into(),
                    chat: PEER.into(),
                    sender: PEER.into(),
                    sender_name: None,
                    from_me: false,
                    timestamp: now - 3600,
                    content: Content::text("hello"),
                    status: crate::model::Delivery::Sent,
                    delivered_at: None,
                    read_at: None,
                    quoted: None,
                    reactions: Vec::new(),
                    channel_reactions: None,
                    history_order: None,
                    edited: false,
                    mentions: Vec::new(),
                    forwarded: false,
                    thumbnail: None,
                },
                None,
            )
            .unwrap();
        worker.archive.set_snoozed(PEER, now + 3600, now).unwrap();
        let _ = drain(&events);

        worker.pump_snoozed();
        assert!(drain(&events).is_empty(), "not due yet");

        // Bring the due time to now by re-storing at the boundary: a snooze
        // until `now` is already due (`snoozed_until <= now`).
        worker.archive.set_snoozed(PEER, now, now).unwrap();
        worker.pump_snoozed();
        let said = drain(&events);
        assert_eq!(chat_updated(&said, PEER), Some(None), "cleared chat");
        let returned: Vec<_> = said
            .iter()
            .filter_map(|event| match event {
                Event::SnoozeReturned(items) => Some(items.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            returned,
            [vec![crate::model::SnoozeReturn {
                chat: PEER.into(),
                last_message: Some("one".into()),
            }]]
        );
        assert_eq!(snoozed_until(&worker, PEER), None);

        worker.pump_snoozed();
        assert!(drain(&events).is_empty(), "a second pump is silent");
    }

    #[test]
    fn a_snooze_held_by_privacy_recovery_returns_after_it() {
        let (mut worker, events, _inbox, _wa) = super::super::tests::worker();
        worker.archive.ensure_chat(PEER, "Fixture").unwrap();
        let now = crate::util::now();
        worker
            .archive
            .set_snoozed(PEER, now - 60, now - 3600)
            .unwrap();
        worker.privacy_ready = false;
        worker.pump_snoozed();
        assert!(worker.archive.snoozed_row(PEER).unwrap().is_some());
        assert!(drain(&events).is_empty());
        worker.privacy_ready = true;
        worker.pump_snoozed();
        assert!(worker.archive.snoozed_row(PEER).unwrap().is_none());
        let said = drain(&events);
        assert!(
            said.iter()
                .any(|event| matches!(event, Event::SnoozeReturned(items) if items.len() == 1))
        );
    }

    #[test]
    fn a_due_snooze_expires_while_disconnected() {
        let (mut worker, events, _inbox, _wa) = super::super::tests::worker();
        worker.archive.ensure_chat(PEER, "Fixture").unwrap();
        let now = crate::util::now();
        worker
            .archive
            .set_snoozed(PEER, now - 60, now - 3600)
            .unwrap();
        worker.status = crate::backend::LinkStatus::Disconnected {
            reason: "fixture".into(),
        };
        worker.pump_snoozed();
        assert!(
            worker.archive.snoozed_row(PEER).unwrap().is_none(),
            "local only: expiry needs no connection"
        );
        let said = drain(&events);
        assert!(
            said.iter()
                .any(|event| matches!(event, Event::SnoozeReturned(_)))
        );
    }

    #[test]
    fn resnoozing_later_survives_the_old_due_time() {
        let (mut worker, events, _inbox, _wa) = super::super::tests::worker();
        worker.archive.ensure_chat(PEER, "Fixture").unwrap();
        let now = crate::util::now();
        worker.archive.set_snoozed(PEER, now + 3600, now).unwrap();
        worker.archive.set_snoozed(PEER, now + 7200, now).unwrap();
        let _ = drain(&events);
        // The first due time passing is not a return: the row moved.
        worker.pump_snoozed();
        assert!(drain(&events).is_empty());
        assert_eq!(snoozed_until(&worker, PEER), Some(now + 7200));
    }

    #[test]
    fn a_past_due_snooze_expires_once_at_the_next_start() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.db");
        let key = [3; 32];
        let now = crate::util::now();
        {
            let archive = Archive::open_encrypted_for_test(&path, &key).unwrap();
            archive.ensure_chat(PEER, "Fixture").unwrap();
            archive.set_snoozed(PEER, now - 60, now - 3600).unwrap();
        }
        let (mut worker, events, _inbox, _wa) = super::super::tests::worker();
        worker.archive = Archive::open_encrypted_for_test(&path, &key).unwrap();
        worker.pump_snoozed();
        let said = drain(&events);
        let returns: Vec<_> = said
            .iter()
            .filter(|event| matches!(event, Event::SnoozeReturned(_)))
            .collect();
        assert_eq!(returns.len(), 1, "exactly one return");
        worker.pump_snoozed();
        assert!(drain(&events).is_empty());
    }
}
