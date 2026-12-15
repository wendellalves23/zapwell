//! Counted homophone choices for one account, in its encrypted archive.
//!
//! Recording, forgetting and publishing the counts are local work on the
//! archive alone: no connection is needed and nothing is sent to WhatsApp.
//! Errors are logged as fixed warnings with no pair, option or context
//! value in them.

use super::*;

impl Worker {
    pub(super) fn record_homophone(
        &self,
        pair: &str,
        context: &str,
        option: &str,
        dismissed: bool,
    ) {
        let at = crate::util::now();
        match self
            .archive
            .record_homophone(pair, context, option, dismissed, at)
        {
            Ok(()) => self.emit_homophone_stats(),
            Err(_) => log::warn!("could not record a homophone choice"),
        }
    }

    pub(super) fn forget_homophone_stats(&self) {
        match self.archive.forget_homophone_stats() {
            Ok(()) => self.emit_homophone_stats(),
            Err(_) => log::warn!("could not forget homophone choices"),
        }
    }

    pub(super) fn emit_homophone_stats(&self) {
        match self.archive.homophone_stats() {
            Ok(stats) => self.emit(Event::HomophoneStats(stats)),
            Err(_) => log::warn!("could not read homophone choices"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::homophones::Stat;

    fn drain(events: &std::sync::mpsc::Receiver<Event>) -> Vec<Event> {
        events.try_iter().collect()
    }

    fn stats_events(events: &[Event]) -> Vec<Vec<Stat>> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::HomophoneStats(stats) => Some(stats.clone()),
                _ => None,
            })
            .collect()
    }

    fn no_whatsapp_traffic(wa: &mut tokio::sync::mpsc::UnboundedReceiver<RuntimeEvent>) {
        assert!(wa.try_recv().is_err(), "homophone counts are local only");
    }

    #[test]
    fn a_choice_is_stored_and_reemitted() {
        let (worker, events, _inbox, mut wa) = super::super::tests::worker();
        worker.record_homophone("e", "ctx-ele", "é", false);
        let said = drain(&events);
        let published = stats_events(&said);
        assert_eq!(published.len(), 1, "the full list is re-emitted");
        assert_eq!(published[0].len(), 2, "context row and global row");
        assert!(
            published[0]
                .iter()
                .all(|stat| stat.pair == "e" && stat.option == "é" && stat.chosen == 1)
        );
        assert_eq!(worker.archive.homophone_stats().unwrap().len(), 2);
        no_whatsapp_traffic(&mut wa);
    }

    #[test]
    fn forgetting_empties_the_store_and_emits_empty() {
        let (worker, events, _inbox, mut wa) = super::super::tests::worker();
        worker.record_homophone("mal", "ctx", "mal", true);
        let _ = drain(&events);
        worker.forget_homophone_stats();
        let said = drain(&events);
        assert_eq!(stats_events(&said), [Vec::<Stat>::new()]);
        assert!(worker.archive.homophone_stats().unwrap().is_empty());
        no_whatsapp_traffic(&mut wa);
    }

    #[test]
    fn startup_carries_the_stored_counts() {
        let (mut worker, events, _inbox, mut wa) = super::super::tests::worker();
        worker
            .archive
            .record_homophone("esta", "ctx", "está", false, 42)
            .unwrap();
        let _ = drain(&events);
        worker.emit_chats();
        let said = drain(&events);
        let published = stats_events(&said);
        assert_eq!(published.len(), 1, "the chats publish carries the counts");
        assert!(
            published[0]
                .iter()
                .all(|stat| stat.option == "está" && stat.updated_at == 42)
        );
        no_whatsapp_traffic(&mut wa);
        let _ = &mut worker;
    }

    #[tokio::test]
    async fn the_commands_drive_the_same_local_store() {
        let (mut worker, events, _inbox, mut wa) = super::super::tests::worker();
        worker
            .handle_command(Command::RecordHomophone {
                pair: "tem".into(),
                context: "ctx".into(),
                option: "têm".into(),
                dismissed: false,
            })
            .await;
        assert_eq!(worker.archive.homophone_stats().unwrap().len(), 2);
        worker.handle_command(Command::ForgetHomophoneStats).await;
        assert!(worker.archive.homophone_stats().unwrap().is_empty());
        let said = drain(&events);
        assert_eq!(
            stats_events(&said).last().map(Vec::len),
            Some(0),
            "forget ends with an empty list"
        );
        no_whatsapp_traffic(&mut wa);
    }
}
