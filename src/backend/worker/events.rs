//! Event display and the creator secret kept for a later RSVP slice.
//!
//! WhatsApp sends no time zone with an event, so the interface reads its epoch
//! times in the computer's own zone. Protocol types stay here; the interface
//! receives only the model's [`Content::Event`].

use super::*;
use crate::model::EventPlace;

/// Every top-level field that carries an `EventMessage`. The pinned
/// whatsapp-rust keeps events in this one slot.
pub(super) fn definition(message: &wa::Message) -> Option<&wa::message::EventMessage> {
    message.event_message.as_option()
}

/// An epoch time as Unix seconds. WhatsApp sends milliseconds, but a value
/// small enough to already be seconds is kept as it is, so a hand-made or
/// older fixture is not divided a second time.
fn seconds(value: i64) -> Option<i64> {
    if value <= 0 {
        return None;
    }
    const MILLISECONDS: i64 = 100_000_000_000;
    Some(if value >= MILLISECONDS {
        value / 1_000
    } else {
        value
    })
}

/// The card's content for an event. A blank name stays blank: the interface,
/// never the archive, decides to label it "Event".
pub(super) fn content(event: &wa::message::EventMessage) -> Content {
    Content::Event {
        name: non_empty(&event.name).unwrap_or_default(),
        description: non_empty(&event.description),
        start: event.start_time.and_then(seconds),
        end: event.end_time.and_then(seconds),
        location: event.location.as_option().map(|place| EventPlace {
            name: non_empty(&place.name).unwrap_or_default(),
            address: non_empty(&place.address),
            latitude: place.degrees_latitude,
            longitude: place.degrees_longitude,
        }),
        join_link: non_empty(&event.join_link),
        is_scheduled_call: event.is_schedule_call.unwrap_or(false),
        extra_guests_allowed: event.extra_guests_allowed.unwrap_or(false),
        canceled: event.is_canceled.unwrap_or(false),
    }
}

/// The creation's per-message secret, from the message or the event slot.
fn secret(message: &wa::Message) -> Option<&[u8]> {
    let base = message.get_base_message();
    let context = message
        .message_context_info
        .as_option()
        .or(base.message_context_info.as_option());
    context
        .and_then(|context| context.message_secret.as_deref())
        .filter(|secret| secret.len() == 32)
}

impl Worker {
    /// Reclassify events archived as unsupported before they were read. Raw
    /// protobufs keep the creation and its secret, so no phone history is
    /// needed. A row edited since is left as it is.
    pub(super) fn backfill_events(&mut self) {
        const KEY: &str = "events_v1";
        if self.archive.meta(KEY).ok().flatten().as_deref() == Some("1") {
            return;
        }
        let result = (|| -> anyhow::Result<usize> {
            let mut updated = 0;
            let mut failed = false;
            for (chat, id, raw) in self.archive.rows_with_raw()? {
                let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                    continue;
                };
                let base = message.get_base_message();
                let Some(event) = definition(base) else {
                    continue;
                };
                let Some(mut row) = self.archive.message(&chat, &id)? else {
                    continue;
                };
                if row.edited {
                    continue;
                }
                let content = content(event);
                if matches!(row.content, Content::Unsupported { .. }) {
                    let mentions = self.mentions_of(&recorded_mention_ids(base));
                    if self
                        .archive
                        .set_derived(
                            &chat,
                            &id,
                            &content,
                            &mentions,
                            thumbnail_of(base).as_deref(),
                            forwarded_of(base),
                        )
                        .is_err()
                    {
                        failed = true;
                        continue;
                    }
                    row.content = content;
                    updated += 1;
                }
                let creator = row.sender.clone();
                if !self.remember_event(
                    &row,
                    &message,
                    &creator,
                    message_secret_from_raw(&raw).as_deref(),
                ) {
                    failed = true;
                }
            }
            // A failed write leaves the marker unset so the next start tries
            // again. Rewriting a row that already landed is harmless.
            if !failed {
                self.archive.set_meta(KEY, "1")?;
            }
            Ok(updated)
        })();
        match result {
            Ok(updated) if updated > 0 => {
                log::info!("reclassified {updated} archived events");
                self.emit_chats();
            }
            Err(_) => {
                log::warn!("could not reclassify archived events; will retry at next startup")
            }
            _ => {}
        }
    }

    /// Keeps the event's creator and secret for a later RSVP slice, mirroring
    /// how a poll's key is retained. Returns whether the write, if any, worked.
    pub(super) fn remember_event(
        &self,
        row: &Message,
        message: &wa::Message,
        creator: &str,
        history_secret: Option<&[u8]>,
    ) -> bool {
        if !matches!(row.content, Content::Event { .. }) {
            return true;
        }
        let Some(secret) = history_secret
            .filter(|secret| secret.len() == 32)
            .or_else(|| secret(message))
        else {
            return true;
        };
        if let Err(error) =
            self.archive
                .save_event(&row.chat, &row.id, creator, secret, row.timestamp)
        {
            log::warn!("could not save an event definition: {error}");
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::types::message::{EditAttribute, MessageInfo, MessageSource};

    fn event_raw(name: &str, secret: Option<&[u8]>) -> wa::Message {
        let mut event = wa::message::EventMessage::default();
        event.name = Some(name.into());
        event.description = Some("Bring the notes".into());
        event.start_time = Some(1_773_237_600_000);
        event.end_time = Some(1_773_241_200_000);
        event.location = MessageField::some({
            let mut place = wa::message::LocationMessage::default();
            place.name = Some("Studio".into());
            place.address = Some("1 Fixture Lane".into());
            place.degrees_latitude = Some(48.8566);
            place.degrees_longitude = Some(2.3522);
            place
        });
        event.join_link = Some("https://example.com/event-call".into());
        event.is_schedule_call = Some(true);
        event.extra_guests_allowed = Some(true);
        let mut message = wa::Message::default();
        message.event_message = MessageField::some(event);
        if let Some(secret) = secret {
            message.message_context_info = MessageField::some({
                let mut context = wa::MessageContextInfo::default();
                context.message_secret = Some(secret.to_vec());
                context
            });
        }
        message
    }

    fn info(id: &str) -> MessageInfo {
        MessageInfo {
            id: id.into(),
            source: MessageSource {
                chat: "200@s.whatsapp.net".parse().unwrap(),
                sender: "200@s.whatsapp.net".parse().unwrap(),
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(100).unwrap(),
            ..Default::default()
        }
    }

    #[test]
    fn epoch_milliseconds_are_divided_once_and_zero_is_absent() {
        assert_eq!(seconds(0), None);
        assert_eq!(seconds(-5), None);
        assert_eq!(seconds(1_773_237_600), Some(1_773_237_600));
        assert_eq!(seconds(1_773_237_600_000), Some(1_773_237_600));
    }

    #[test]
    fn classification_reads_every_event_field() {
        let message = event_raw("Launch", Some(&[7; 32]));
        let Some(Content::Event {
            name,
            description,
            start,
            end,
            location,
            join_link,
            is_scheduled_call,
            extra_guests_allowed,
            canceled,
        }) = super::super::classify(&message)
        else {
            panic!("an event");
        };
        assert_eq!(name, "Launch");
        assert_eq!(description.as_deref(), Some("Bring the notes"));
        assert_eq!(start, Some(1_773_237_600));
        assert_eq!(end, Some(1_773_241_200));
        let place = location.expect("a place");
        assert_eq!(place.name, "Studio");
        assert_eq!(place.address.as_deref(), Some("1 Fixture Lane"));
        assert_eq!(place.spot().map(|spot| spot.latitude), Some(48.8566));
        assert_eq!(join_link.as_deref(), Some("https://example.com/event-call"));
        assert!(is_scheduled_call);
        assert!(extra_guests_allowed);
        assert!(!canceled);
    }

    #[test]
    fn a_blank_name_is_not_replaced_with_a_fake_one() {
        let Some(Content::Event { name, .. }) = super::super::classify(&event_raw("", None)) else {
            panic!("an event");
        };
        assert_eq!(name, "");
    }

    #[test]
    fn a_live_event_keeps_its_creator_and_secret() {
        let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
        let secret = [9; 32];
        worker.ingest(
            &Arc::new(event_raw("Launch", Some(&secret))),
            &info("event"),
        );
        let row = worker
            .archive
            .message("200@s.whatsapp.net", "event")
            .unwrap()
            .expect("the event is filed");
        assert!(matches!(row.content, Content::Event { .. }));
        assert_eq!(
            worker
                .archive
                .event_key("200@s.whatsapp.net", "event")
                .unwrap(),
            Some(("200@s.whatsapp.net".into(), secret.to_vec()))
        );
        assert_eq!(
            worker
                .archive
                .event_at("200@s.whatsapp.net", "event")
                .unwrap(),
            Some(100)
        );
    }

    #[test]
    fn a_live_event_edit_does_not_become_a_second_bubble() {
        let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
        worker.ingest(
            &Arc::new(event_raw("Launch", Some(&[9; 32]))),
            &info("event"),
        );
        let mut edit = info("event-edit");
        edit.edit = EditAttribute::MessageEdit;
        worker.ingest(&Arc::new(event_raw("Launch moved", None)), &edit);
        assert!(
            worker
                .archive
                .message("200@s.whatsapp.net", "event-edit")
                .unwrap()
                .is_none()
        );
        let row = worker
            .archive
            .message("200@s.whatsapp.net", "event")
            .unwrap()
            .unwrap();
        assert!(matches!(&row.content, Content::Event { name, .. } if name == "Launch"));
    }

    #[test]
    fn backfill_reclassifies_an_unsupported_event_and_keeps_its_secret() {
        let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
        let raw = event_raw("Launch", Some(&[9; 32])).encode_to_vec();
        let mut row = crate::archive::tests::message("200@s.whatsapp.net", "event", 100, false);
        row.content = Content::Unsupported {
            what: "event".into(),
        };
        worker.archive.insert_message(&row, Some(&raw)).unwrap();
        // An edited row is never rewritten, even beneath an event definition.
        let mut edited = crate::archive::tests::message("200@s.whatsapp.net", "edited", 110, false);
        edited.content = Content::text("Edited elsewhere");
        edited.edited = true;
        worker.archive.insert_message(&edited, Some(&raw)).unwrap();
        worker.backfill_events();
        let row = worker
            .archive
            .message("200@s.whatsapp.net", "event")
            .unwrap()
            .unwrap();
        assert!(matches!(row.content, Content::Event { .. }));
        assert_eq!(
            worker
                .archive
                .event_key("200@s.whatsapp.net", "event")
                .unwrap(),
            Some(("200@s.whatsapp.net".into(), vec![9; 32]))
        );
        assert_eq!(
            worker.archive.meta("events_v1").unwrap().as_deref(),
            Some("1")
        );
        let edited = worker
            .archive
            .message("200@s.whatsapp.net", "edited")
            .unwrap()
            .unwrap();
        assert_eq!(edited.content, Content::text("Edited elsewhere"));
        assert!(
            worker
                .archive
                .event_key("200@s.whatsapp.net", "edited")
                .unwrap()
                .is_none()
        );
    }
}
