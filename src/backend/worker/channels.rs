//! Channel (newsletter) live updates, own add-ons and server-id mapping.
//!
//! Channels are counted by WhatsApp: reactions arrive as aggregate counts and
//! poll votes as per-option tallies. A channel post is addressed on the wire
//! by a server id, which live updates and own add-on readback carry before, or
//! without, the archived message body. The archive keeps the mapping in
//! `newsletter_messages` and the counters in `newsletter_updates`; this module
//! refreshes them for the one channel on screen, and turns them into UI-facing
//! model fields in [`Worker::polish_channel`].
//!
//! Every network answer is a [`Command`] to the worker. A visible refresh has
//! a generation, and each own vote or reaction bumps an own sequence, so a
//! late answer for a channel the reader left, or a readback that started
//! before a just-sent vote, is dropped instead of undoing newer state.

use super::polls::choices_for;
use super::*;
use crate::archive::{Backfill, CountsSource};
use crate::backend::{
    ChannelAddon, ChannelAddonReaction, ChannelAddonVote, ChannelHistoryMessage,
    ChannelReactionResult, ChannelVoteResult,
};
use crate::model::{ChannelReactionCount, ChannelReactions};

/// How many of a channel's own add-ons one readback asks for.
const ADDON_LIMIT: u32 = 50;
/// How many server messages one history page carries.
const PAGE_SIZE: u32 = 100;
/// How many pages one channel opening fetches before it waits for the next
/// open or reconnect.
const PAGES_PER_OPEN: u8 = 8;
/// The shortest subscription renewal, even if the server answers a shorter one.
const MIN_RENEWAL: Duration = Duration::from_secs(30);
/// The longest subscription renewal this client accepts.
const MAX_RENEWAL: Duration = Duration::from_secs(10 * 60);
/// Retry waits after a failed subscription or history page.
const BACKOFF: [Duration; 4] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];
/// Counters that never found an archived body age out after this long.
const UNMAPPED_LIFETIME: i64 = 30 * 24 * 60 * 60;
/// How often unmatched counters are pruned.
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// The visible channel's refresh state. At most one channel is current: a
/// reader can only see one, and its subscription and pages are the only ones
/// worth spending the connection on.
#[derive(Default)]
pub(super) struct Refresh {
    current: Option<VisibleChannel>,
    generation: u64,
    /// Bumped when an own vote or reaction starts and when it is accepted, so
    /// an add-on readback that began before the change cannot overwrite it.
    own_seq: u64,
    pruned: Option<Instant>,
    /// Test-only evidence that the page and add-on writes took the batch path.
    #[cfg(test)]
    page_batches: usize,
    #[cfg(test)]
    addon_batches: usize,
    /// A test hook that makes the next page fail before writing.
    #[cfg(test)]
    fail_next_page: bool,
}

struct VisibleChannel {
    chat: ChatId,
    generation: u64,
    subscription_attempt: u64,
    subscribing: bool,
    renew_at: Option<Instant>,
    subscription_retry_at: Option<Instant>,
    subscription_backoff: usize,
    addons_in_flight: bool,
    /// One add-on readback per visible refresh. A failure waits for the next
    /// open or reconnect instead of repeating on every tick.
    addons_attempted: bool,
    backfill_in_flight: bool,
    backfill_pages: u8,
    backfill_retry_at: Option<Instant>,
    backfill_backoff: usize,
    /// A missing mapping asked for one newest page even after the stored
    /// cursor said the backfill was complete.
    backfill_force: bool,
}

impl VisibleChannel {
    fn new(chat: &str, generation: u64) -> Self {
        Self {
            chat: chat.to_owned(),
            generation,
            subscription_attempt: 0,
            subscribing: false,
            renew_at: None,
            subscription_retry_at: None,
            subscription_backoff: 0,
            addons_in_flight: false,
            addons_attempted: false,
            backfill_in_flight: false,
            backfill_pages: PAGES_PER_OPEN,
            backfill_retry_at: None,
            backfill_backoff: 0,
            backfill_force: false,
        }
    }
}

impl Refresh {
    /// Makes `chat` the visible channel, cancelling the previous refresh.
    pub(super) fn open(&mut self, chat: &str) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.current = Some(VisibleChannel::new(chat, generation));
        generation
    }

    /// Continues the visible channel after a reconnect: a new generation, a
    /// new subscription, a fresh add-on readback and more mapping pages. The
    /// old generation's in-flight answers are discarded.
    pub(super) fn resume(&mut self) -> Option<(ChatId, u64)> {
        let chat = self.current.as_ref()?.chat.clone();
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.current = Some(VisibleChannel::new(&chat, generation));
        Some((chat, generation))
    }

    pub(super) fn is_current(&self, chat: &str) -> bool {
        self.current
            .as_ref()
            .is_some_and(|current| current.chat == chat)
    }

    /// Stops renewing and reading a channel once another chat is open.
    pub(super) fn close(&mut self) {
        self.current = None;
    }

    /// Forgets the visible channel when it was left or deleted, without
    /// affecting any other channel.
    pub(super) fn close_if(&mut self, chat: &str) {
        if self.is_current(chat) {
            self.close();
        }
    }

    /// Forgets everything tied to the old account and advances the
    /// generation so a late answer for its channel cannot reach the new one.
    pub(super) fn reset(&mut self) {
        self.current = None;
        self.generation = self.generation.wrapping_add(1);
        self.own_seq = self.own_seq.wrapping_add(1);
    }

    #[cfg(test)]
    pub(super) fn own_seq(&self) -> u64 {
        self.own_seq
    }

    #[cfg(test)]
    pub(super) fn page_batches(&self) -> usize {
        self.page_batches
    }

    #[cfg(test)]
    pub(super) fn addon_batches(&self) -> usize {
        self.addon_batches
    }

    fn record_page_batch(&mut self) {
        #[cfg(test)]
        {
            self.page_batches = self.page_batches.saturating_add(1);
        }
    }

    fn record_addon_batch(&mut self) {
        #[cfg(test)]
        {
            self.addon_batches = self.addon_batches.saturating_add(1);
        }
    }

    /// Invalidates an add-on readback already in flight.
    pub(super) fn next_own_seq(&mut self) -> u64 {
        self.own_seq = self.own_seq.wrapping_add(1);
        self.own_seq
    }

    fn due_subscription(&mut self, now: Instant) -> Option<(ChatId, u64, u64)> {
        let current = self.current.as_mut()?;
        if current.subscribing
            || current.renew_at.is_some_and(|renew_at| renew_at > now)
            || current
                .subscription_retry_at
                .is_some_and(|retry_at| retry_at > now)
        {
            return None;
        }
        if current.renew_at.is_some() {
            // A renewal replaces the old deadline; a past retry deadline is
            // replaced by the answer.
            current.renew_at = None;
        }
        current.subscribing = true;
        current.subscription_attempt = current.subscription_attempt.wrapping_add(1);
        Some((
            current.chat.clone(),
            current.generation,
            current.subscription_attempt,
        ))
    }

    fn subscription_answer(&mut self, chat: &str, generation: u64, attempt: u64) -> bool {
        let Some(current) = self.current.as_mut() else {
            return false;
        };
        if current.chat != chat
            || current.generation != generation
            || current.subscription_attempt != attempt
        {
            return false;
        }
        current.subscribing = false;
        true
    }

    fn subscription_unstarted(&mut self, chat: &str, generation: u64, attempt: u64) {
        if let Some(current) = self.current.as_mut()
            && current.chat == chat
            && current.generation == generation
            && current.subscription_attempt == attempt
        {
            current.subscribing = false;
        }
    }

    fn subscription_ok(&mut self, now: Instant, duration_secs: u64) {
        if let Some(current) = self.current.as_mut() {
            current.renew_at = Some(now + renewal_delay(duration_secs));
            current.subscription_retry_at = None;
            current.subscription_backoff = 0;
        }
    }

    fn subscription_failed(&mut self, now: Instant) {
        if let Some(current) = self.current.as_mut() {
            current.renew_at = None;
            current.subscription_retry_at = Some(now + backoff(current.subscription_backoff));
            current.subscription_backoff = current.subscription_backoff.saturating_add(1);
        }
    }

    fn due_addons(&mut self) -> Option<(ChatId, u64, u64)> {
        let own_seq = self.own_seq;
        let current = self.current.as_mut()?;
        if current.addons_in_flight || current.addons_attempted {
            return None;
        }
        current.addons_in_flight = true;
        current.addons_attempted = true;
        Some((current.chat.clone(), current.generation, own_seq))
    }

    fn addons_answer(&mut self, chat: &str, generation: u64, own_seq: u64) -> AddonsAnswer {
        let Some(current) = self.current.as_mut() else {
            return AddonsAnswer::Ignored;
        };
        if current.chat != chat || current.generation != generation {
            return AddonsAnswer::Ignored;
        }
        current.addons_in_flight = false;
        if own_seq != self.own_seq {
            // An own vote or reaction began after this readback was asked
            // for: its answer may predate that change and must not undo it.
            return AddonsAnswer::Stale;
        }
        AddonsAnswer::Apply
    }

    fn addons_unstarted(&mut self, chat: &str, generation: u64) {
        if let Some(current) = self.current.as_mut()
            && current.chat == chat
            && current.generation == generation
        {
            current.addons_in_flight = false;
        }
    }

    fn due_backfill(&mut self, now: Instant) -> Option<(ChatId, u64, bool)> {
        let current = self.current.as_mut()?;
        if current.backfill_in_flight
            || current.backfill_pages == 0
            || current
                .backfill_retry_at
                .is_some_and(|retry_at| retry_at > now)
        {
            return None;
        }
        current.backfill_in_flight = true;
        let force = std::mem::take(&mut current.backfill_force);
        Some((current.chat.clone(), current.generation, force))
    }

    fn backfill_answer(&mut self, chat: &str, generation: u64) -> bool {
        let Some(current) = self.current.as_mut() else {
            return false;
        };
        if current.chat != chat || current.generation != generation {
            return false;
        }
        current.backfill_in_flight = false;
        true
    }

    fn backfill_page_done(&mut self, complete: bool) {
        if let Some(current) = self.current.as_mut() {
            current.backfill_pages = current.backfill_pages.saturating_sub(1);
            if complete {
                current.backfill_pages = 0;
            }
            current.backfill_retry_at = None;
            current.backfill_backoff = 0;
        }
    }

    fn backfill_failed(&mut self, now: Instant) {
        if let Some(current) = self.current.as_mut() {
            current.backfill_retry_at = Some(now + backoff(current.backfill_backoff));
            current.backfill_backoff = current.backfill_backoff.saturating_add(1);
        }
    }

    /// Stops this open's page chain after a write failure; the next open or
    /// reconnect reads the stored cursor again.
    fn backfill_aborted(&mut self) {
        if let Some(current) = self.current.as_mut() {
            current.backfill_in_flight = false;
            current.backfill_pages = 0;
        }
    }

    fn backfill_unstarted(&mut self, chat: &str, generation: u64) {
        if let Some(current) = self.current.as_mut()
            && current.chat == chat
            && current.generation == generation
        {
            current.backfill_in_flight = false;
        }
    }

    fn finish_backfill(&mut self) {
        if let Some(current) = self.current.as_mut() {
            current.backfill_pages = 0;
            current.backfill_in_flight = false;
        }
    }

    /// Asks for one more newest page, even if the stored cursor said the
    /// backfill was complete. Used when a vote or reaction finds a post whose
    /// server id is still unknown.
    fn request_backfill(&mut self) {
        if let Some(current) = self.current.as_mut() {
            current.backfill_pages = PAGES_PER_OPEN;
            current.backfill_retry_at = None;
            current.backfill_force = true;
        }
    }

    fn prune_due(&mut self, now: Instant) -> bool {
        match self.pruned {
            Some(pruned) if now.duration_since(pruned) < PRUNE_EVERY => false,
            _ => {
                self.pruned = Some(now);
                true
            }
        }
    }
}

enum AddonsAnswer {
    Apply,
    Stale,
    Ignored,
}

/// Renew at 90% of the duration the server granted, kept between
/// [`MIN_RENEWAL`] and [`MAX_RENEWAL`].
fn renewal_delay(duration_secs: u64) -> Duration {
    let ninety_percent = duration_secs.saturating_mul(9) / 10;
    Duration::from_secs(ninety_percent)
        .max(MIN_RENEWAL)
        .min(MAX_RENEWAL)
}

fn backoff(step: usize) -> Duration {
    BACKOFF[step.min(BACKOFF.len() - 1)]
}

/// Sorts and deduplicates a channel poll selection, refusing one the poll
/// cannot carry. An empty selection removes the vote.
fn channel_choices(
    options: usize,
    selectable: usize,
    mut choices: Vec<usize>,
) -> Option<Vec<usize>> {
    choices.sort_unstable();
    choices.dedup();
    let most = if selectable == 0 { options } else { selectable };
    (choices.len() <= most && choices.iter().all(|&index| index < options)).then_some(choices)
}

/// The SHA-256 hashes of the exact option strings a channel vote selects.
fn channel_option_hashes(options: &[String], choices: &[usize]) -> Vec<[u8; 32]> {
    choices
        .iter()
        .filter_map(|&index| options.get(index))
        .map(|option| whatsapp_rust::wacore::poll::compute_option_hash(option))
        .collect()
}

/// Whether a page reaches the oldest message the archive holds for the chat.
/// A zero page timestamp means the server did not date the post, which proves
/// nothing about reaching the archive's start.
fn page_reaches_oldest(page_oldest: i64, archived_oldest: Option<i64>) -> bool {
    page_oldest > 0 && archived_oldest.is_some_and(|oldest| page_oldest <= oldest)
}

impl Worker {
    /// Whether a channel is missing, left, or otherwise read-only.
    fn channel_read_only(&self, chat: &str) -> bool {
        self.archive
            .chat(chat)
            .ok()
            .flatten()
            .is_none_or(|chat| chat.left || chat.read_only)
    }

    /// Forgets the visible channel and every reaction answer still in flight
    /// when the account goes away or is relinked.
    pub(super) fn reset_channel_state(&mut self) {
        self.channels.reset();
        self.reaction_sending.clear();
    }

    /// Stops the refresh when the channel it names was left or deleted.
    pub(super) fn close_channel(&mut self, chat: &str) {
        self.channels.close_if(chat);
    }

    /// Starts the visible channel's refresh: the live subscription, the own
    /// add-on readback and more server-id mapping pages. Does nothing while
    /// the link is down; a later `Connected` resumes all three.
    pub(super) fn open_channel(&mut self, chat: ChatId) {
        self.channels.open(&chat);
        self.pump_channel_subscription();
        self.pump_channel_addons();
        self.pump_channel_backfill();
    }

    /// Resumes the visible channel after the link comes back.
    pub(super) fn resume_channel(&mut self) {
        if self.channels.resume().is_some() {
            self.pump_channel_subscription();
            self.pump_channel_addons();
            self.pump_channel_backfill();
        }
    }

    /// Runs due renewals, own readbacks and mapping pages, and ages out
    /// unmatched counters. Called from the worker's tick.
    pub(super) fn pump_channels(&mut self) {
        let now = Instant::now();
        if self.channels.prune_due(now) {
            let before = crate::util::now() - UNMAPPED_LIFETIME;
            match self.archive.prune_newsletter_updates(before) {
                Ok(removed) if removed > 0 => {
                    log::debug!("removed {removed} unmatched channel counter rows");
                }
                Ok(_) => {}
                Err(_) => log::debug!("could not prune unmatched channel counter rows"),
            }
        }
        if !self.status.is_connected() {
            return;
        }
        self.pump_channel_subscription();
        self.pump_channel_addons();
        self.pump_channel_backfill();
    }

    fn pump_channel_subscription(&mut self) {
        if !self.status.is_connected() {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some((chat, generation, attempt)) = self.channels.due_subscription(Instant::now())
        else {
            return;
        };
        let Some(jid) = Self::jid_of(&chat) else {
            self.channels
                .subscription_unstarted(&chat, generation, attempt);
            return;
        };
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = client
                .newsletter()
                .subscribe_live_updates(jid)
                .await
                .map_err(|_| "Could not subscribe to this channel's updates".to_owned());
            let _ = commands.send(Command::ChannelSubscribed {
                chat,
                generation,
                attempt,
                result,
            });
        });
    }

    fn pump_channel_addons(&mut self) {
        if !self.status.is_connected() {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some((chat, generation, own_seq)) = self.channels.due_addons() else {
            return;
        };
        let Some(jid) = Self::jid_of(&chat) else {
            self.channels.addons_unstarted(&chat, generation);
            return;
        };
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = client
                .newsletter()
                .get_my_addons(&jid, ADDON_LIMIT)
                .await
                .map(|entries| {
                    entries
                        .into_iter()
                        .map(|entry| ChannelAddon {
                            server_id: entry.server_id,
                            reaction: entry.reaction.map(|reaction| ChannelAddonReaction {
                                code: reaction.code,
                                at: i64::try_from(reaction.timestamp).unwrap_or(i64::MAX),
                            }),
                            vote: entry.poll_vote.map(|vote| ChannelAddonVote {
                                hashes: vote.option_hashes,
                                at: i64::try_from(vote.timestamp).unwrap_or(i64::MAX),
                            }),
                        })
                        .collect()
                })
                .map_err(|_| "Could not read your channel activity".to_owned());
            let _ = commands.send(Command::ChannelAddonsRead {
                chat,
                generation,
                own_seq,
                result,
            });
        });
    }

    fn pump_channel_backfill(&mut self) {
        if !self.status.is_connected() {
            return;
        }
        if !self.pending_older.is_empty() {
            // Let an older-history sync finish first; channel pages are not
            // urgent and share the same phone-side queue.
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some((chat, generation, force)) = self.channels.due_backfill(Instant::now()) else {
            return;
        };
        let Some(jid) = Self::jid_of(&chat) else {
            self.channels.backfill_unstarted(&chat, generation);
            return;
        };
        let before = if force {
            None
        } else {
            match self.archive.newsletter_backfill(&chat).ok().flatten() {
                Some(Backfill::Complete) => {
                    self.channels.finish_backfill();
                    return;
                }
                Some(Backfill::Before { server_id }) => Some(server_id),
                None => None,
            }
        };
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = client
                .newsletter()
                .get_messages(jid, PAGE_SIZE, before)
                .await
                .map(|messages| {
                    messages
                        .into_iter()
                        .map(|message| ChannelHistoryMessage {
                            message_id: message.message_id.map(|id| id.to_string()),
                            server_id: message.server_id,
                            timestamp: i64::try_from(message.timestamp).unwrap_or(i64::MAX),
                            reactions: message
                                .reactions
                                .into_iter()
                                .map(|reaction| ChannelReactionCount {
                                    code: reaction.code,
                                    count: reaction.count,
                                })
                                .collect(),
                            votes: message
                                .votes
                                .into_iter()
                                .map(|vote| (vote.option_hash, vote.count))
                                .collect(),
                        })
                        .collect()
                })
                .map_err(|_| "Could not load this channel's history".to_owned());
            let _ = commands.send(Command::ChannelPageFetched {
                chat,
                generation,
                before,
                result,
            });
        });
    }

    pub(super) fn channel_subscribed(
        &mut self,
        chat: ChatId,
        generation: u64,
        attempt: u64,
        result: Result<u64, String>,
    ) {
        if !self
            .channels
            .subscription_answer(&chat, generation, attempt)
        {
            return;
        }
        match result {
            Ok(duration) => self.channels.subscription_ok(Instant::now(), duration),
            Err(_) => {
                log::debug!("channel live subscription failed; retry scheduled");
                self.channels.subscription_failed(Instant::now());
            }
        }
    }

    pub(super) fn channel_addons_read(
        &mut self,
        chat: ChatId,
        generation: u64,
        own_seq: u64,
        result: Result<Vec<ChannelAddon>, String>,
    ) {
        match self.channels.addons_answer(&chat, generation, own_seq) {
            AddonsAnswer::Ignored | AddonsAnswer::Stale => return,
            AddonsAnswer::Apply => {}
        }
        match result {
            Ok(entries) => self.apply_channel_addons(&chat, entries),
            Err(_) => log::debug!("channel add-on readback failed; retrying on the next open"),
        }
    }

    fn apply_channel_addons(&mut self, chat: &str, entries: Vec<ChannelAddon>) {
        let batched = self.archive.begin_batch().is_ok();
        if batched {
            self.channels.record_addon_batch();
        }
        let result = self.apply_channel_addons_inner(chat, entries);
        let committed = if batched {
            self.archive.end_batch().is_ok()
        } else {
            true
        };
        let changed = match result {
            Ok(changed) if committed => changed,
            _ => {
                log::warn!("could not store a channel add-on readback");
                return;
            }
        };
        for id in changed {
            self.emit_message(chat, &id);
        }
    }

    fn apply_channel_addons_inner(
        &mut self,
        chat: &str,
        entries: Vec<ChannelAddon>,
    ) -> Result<HashSet<String>, ()> {
        let complete = entries.len() < ADDON_LIMIT as usize;
        let keep: Vec<u64> = entries.iter().map(|entry| entry.server_id).collect();
        let mut max_server_id = None;
        let mut changed = HashSet::new();
        for entry in entries {
            max_server_id =
                Some(max_server_id.map_or(entry.server_id, |max: u64| max.max(entry.server_id)));
            let before = match self.archive.newsletter_state(chat, entry.server_id) {
                Ok(state) => state,
                Err(_) => return Err(()),
            };
            let expected_reaction = entry
                .reaction
                .as_ref()
                .map(|reaction| reaction.code.as_str())
                .filter(|code| !code.is_empty())
                .map(str::to_owned);
            let expected_votes = entry.vote.as_ref().map(|vote| vote.hashes.clone());
            let reaction_changed =
                before.as_ref().and_then(|state| state.own_reaction.clone()) != expected_reaction;
            let votes_changed =
                before.as_ref().and_then(|state| state.own_votes.clone()) != expected_votes;
            let reaction_at = entry.reaction.as_ref().map_or(0, |reaction| reaction.at);
            let vote_at = entry.vote.as_ref().map_or(0, |vote| vote.at);
            if self
                .archive
                .save_own_reaction(
                    chat,
                    entry.server_id,
                    expected_reaction.as_deref(),
                    reaction_at,
                )
                .is_err()
            {
                return Err(());
            }
            if self
                .archive
                .save_own_votes(chat, entry.server_id, expected_votes.as_deref(), vote_at)
                .is_err()
            {
                return Err(());
            }
            if reaction_changed || votes_changed {
                match self.archive.newsletter_id_for_server(chat, entry.server_id) {
                    Ok(Some(id)) => {
                        changed.insert(id);
                    }
                    Ok(None) => {}
                    Err(_) => return Err(()),
                }
            }
        }
        let cleared = if complete {
            // A complete response lists every post with an add-on. Anything
            // else still claiming one here was removed on another device.
            self.archive.clear_own_addons_not_in(chat, &keep)
        } else if let Some(max_server_id) = max_server_id {
            // The response may be cut at the limit, so only posts above the
            // highest one returned are certainly stale.
            self.archive.clear_own_addons_after(chat, max_server_id)
        } else {
            Ok(Vec::new())
        };
        match cleared {
            Ok(ids) => changed.extend(ids),
            Err(_) => return Err(()),
        }
        Ok(changed)
    }

    pub(super) fn channel_page_fetched(
        &mut self,
        chat: ChatId,
        generation: u64,
        before: Option<u64>,
        result: Result<Vec<ChannelHistoryMessage>, String>,
    ) {
        if !self.channels.backfill_answer(&chat, generation) {
            return;
        }
        let messages = match result {
            Ok(messages) => messages,
            Err(_) => {
                log::debug!("channel history page failed; retry scheduled");
                self.channels.backfill_failed(Instant::now());
                return;
            }
        };
        let batched = self.archive.begin_batch().is_ok();
        if batched {
            self.channels.record_page_batch();
        }
        let result = self.apply_channel_page(&chat, before, messages);
        let committed = if batched {
            self.archive.end_batch().is_ok()
        } else {
            true
        };
        let (complete, updates) = match result {
            Ok(page) if committed => page,
            _ => {
                log::warn!("could not store a channel history page");
                self.channels.backfill_aborted();
                return;
            }
        };
        self.channels.backfill_page_done(complete);
        for id in updates {
            self.emit_message(&chat, &id);
        }
        self.pump_channel_backfill();
    }

    fn apply_channel_page(
        &mut self,
        chat: &str,
        before: Option<u64>,
        messages: Vec<ChannelHistoryMessage>,
    ) -> Result<(bool, HashSet<String>), ()> {
        #[cfg(test)]
        if std::mem::take(&mut self.channels.fail_next_page) {
            return Err(());
        }
        let stored = match self.archive.newsletter_backfill(chat) {
            Ok(stored) => stored,
            Err(_) => return Err(()),
        };
        let archived_oldest = match self.archive.oldest(chat) {
            Ok(oldest) => oldest.map(|message| message.timestamp),
            Err(_) => return Err(()),
        };
        let newest_page = before.is_none();
        let mut updates = HashSet::new();
        let mut complete = messages.is_empty();
        let mut min_server = None;
        let mut page_oldest = None;
        let now = crate::util::now();
        for message in messages {
            min_server =
                Some(min_server.map_or(message.server_id, |min: u64| min.min(message.server_id)));
            page_oldest = Some(page_oldest.map_or(message.timestamp, |oldest: i64| {
                oldest.min(message.timestamp)
            }));
            let known = match message.message_id.as_ref() {
                Some(id) => match self.archive.newsletter_id(chat, id) {
                    Ok(known) => known.is_some_and(|server_id| server_id == message.server_id),
                    Err(_) => return Err(()),
                },
                None => false,
            };
            let mapped = match message.message_id.as_ref() {
                Some(id) if !known => {
                    match self.archive.set_newsletter_id(chat, id, message.server_id) {
                        Ok(mapped) => mapped,
                        Err(_) => return Err(()),
                    }
                }
                Some(_) => true,
                None => false,
            };
            let new_mapping = mapped && !known;
            let counts_changed = {
                let reactions: Vec<crate::archive::ChannelReactionCount> = message
                    .reactions
                    .iter()
                    .map(|reaction| crate::archive::ChannelReactionCount {
                        code: reaction.code.clone(),
                        count: reaction.count,
                    })
                    .collect();
                match self.archive.save_newsletter_counts(
                    chat,
                    message.server_id,
                    CountsSource::History,
                    &reactions,
                    &message.votes,
                    now,
                ) {
                    Ok(changed) => changed,
                    Err(_) => return Err(()),
                }
            };
            if newest_page
                && mapped
                && (counts_changed || new_mapping)
                && let Some(id) = message.message_id
            {
                updates.insert(id);
            }
        }
        if !complete {
            complete = page_reaches_oldest(page_oldest.unwrap_or(i64::MAX), archived_oldest);
        }
        if complete {
            if self
                .archive
                .set_newsletter_backfill(chat, &Backfill::Complete)
                .is_err()
            {
                return Err(());
            }
        } else if let Some(min_server) = min_server {
            // Never move the cursor back toward newer posts: smaller server
            // ids are deeper progress. A forced mapping retry that started
            // from `Complete` leaves the completed state alone.
            let next = match stored {
                Some(Backfill::Complete) => None,
                Some(Backfill::Before { server_id }) => Some(server_id.min(min_server)),
                None => Some(min_server),
            };
            if let Some(server_id) = next
                && self
                    .archive
                    .set_newsletter_backfill(chat, &Backfill::Before { server_id })
                    .is_err()
            {
                return Err(());
            }
        }
        Ok((complete, updates))
    }

    /// Applies a live counter update. A message missing from the update has
    /// not changed. A message that is present carries both collections as the
    /// parser read them; the wire does not distinguish an omitted collection
    /// from an empty one, so a present poll whose `<votes>` was omitted can
    /// clear its tallies until the next snapshot. This is the known zero-drop
    /// limitation; it never invents counts.
    pub(super) fn channel_live_update(&mut self, update: &wa_events::NewsletterLiveUpdate) {
        let chat = update.newsletter_jid.to_non_ad_string();
        if !crate::model::is_channel_id(&chat)
            || !self
                .archive
                .chat(&chat)
                .ok()
                .flatten()
                .is_some_and(|chat| chat.is_channel())
        {
            return;
        }
        let now = crate::util::now();
        let mut changed = HashSet::new();
        for message in &update.messages {
            let reactions: Vec<crate::archive::ChannelReactionCount> = message
                .reactions
                .iter()
                .map(|reaction| crate::archive::ChannelReactionCount {
                    code: reaction.code.clone(),
                    count: reaction.count,
                })
                .collect();
            let votes: Vec<([u8; 32], u64)> = message
                .votes
                .iter()
                .map(|vote| (vote.option_hash, vote.count))
                .collect();
            if self
                .archive
                .save_newsletter_counts(
                    &chat,
                    message.server_id,
                    CountsSource::Live,
                    &reactions,
                    &votes,
                    now,
                )
                .unwrap_or(false)
                && let Ok(Some(id)) = self
                    .archive
                    .newsletter_id_for_server(&chat, message.server_id)
            {
                changed.insert(id);
            }
        }
        for id in changed {
            self.emit_message(&chat, &id);
        }
    }

    /// Sends a channel poll selection. The archive is written only once
    /// WhatsApp accepts it; the option hashes are the exact stored option
    /// strings, which the server tallies by.
    pub(super) fn channel_vote(&mut self, chat: ChatId, id: String, choices: Vec<usize>) {
        if self.poll_sending.contains(&(chat.clone(), id.clone())) {
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("Your vote is still being sent.".into()),
            });
            return;
        }
        if !self.status.is_connected() {
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("Not connected to WhatsApp".into()),
            });
            return;
        }
        let mut row = match self.archive.message(&chat, &id) {
            Ok(Some(row)) => row,
            Ok(None) | Err(_) => {
                self.emit(Event::PollVoted {
                    chat,
                    message: id,
                    error: Some("This poll is not stored on this computer.".into()),
                });
                return;
            }
        };
        if self.channel_read_only(&chat) {
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("This channel is read-only.".into()),
            });
            return;
        }
        self.polish_channel(&mut row);
        let Content::Poll { options, state, .. } = &row.content else {
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("This message is not a poll.".into()),
            });
            return;
        };
        if state.closed {
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("This poll has closed.".into()),
            });
            return;
        }
        let Some(choices) = channel_choices(options.len(), state.selectable, choices) else {
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("That selection is not valid for this poll.".into()),
            });
            return;
        };
        let Some(server_id) = self.archive.newsletter_id(&chat, &id).ok().flatten() else {
            self.request_channel_backfill(&chat);
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("This channel poll is still loading. Try again in a moment.".into()),
            });
            return;
        };
        let hashes = channel_option_hashes(options, &choices);
        let Some(jid) = Self::jid_of(&chat) else {
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("This channel is not available.".into()),
            });
            return;
        };
        let Some(client) = self.client.clone() else {
            self.emit(Event::PollVoted {
                chat,
                message: id,
                error: Some("Not connected to WhatsApp".into()),
            });
            return;
        };
        self.channels.next_own_seq();
        self.poll_sending.insert((chat.clone(), id.clone()));
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let error = client
                .newsletter()
                .send_poll_vote_raw(&jid, server_id, &hashes)
                .await
                .err()
                .map(|_| "Could not send your vote. Please try again.".to_owned());
            let _ = commands.send(Command::ChannelVoteSent(Box::new(ChannelVoteResult {
                chat,
                message: id,
                server_id,
                hashes,
                at: crate::util::now(),
                error,
            })));
        });
    }

    pub(super) fn channel_vote_sent(&mut self, result: ChannelVoteResult) {
        if !self
            .poll_sending
            .remove(&(result.chat.clone(), result.message.clone()))
        {
            return;
        }
        if let Some(error) = result.error {
            self.emit(Event::PollVoted {
                chat: result.chat,
                message: result.message,
                error: Some(error),
            });
            return;
        }
        // A readback that began before this vote landed may still carry the
        // old selection; bumping the sequence discards it.
        self.channels.next_own_seq();
        let error = match self.archive.save_own_votes(
            &result.chat,
            result.server_id,
            Some(result.hashes.as_slice()),
            result.at,
        ) {
            Ok(_) => {
                self.emit_message(&result.chat, &result.message);
                None
            }
            Err(_) => Some("Your vote was sent, but could not be saved locally.".into()),
        };
        self.emit(Event::PollVoted {
            chat: result.chat,
            message: result.message,
            error,
        });
    }

    /// Sends a reaction to a channel post. WhatsApp counts reactions on the
    /// server, so no aggregate is adjusted here; only our own reaction is
    /// written, and only once the server accepts it.
    pub(super) fn channel_react(&mut self, chat: ChatId, id: String, emoji: String) {
        if !self.reaction_sending.insert((chat.clone(), id.clone())) {
            self.emit(Event::Error(
                "Your reaction is still being sent.".to_owned(),
            ));
            return;
        }
        if !self.status.is_connected() {
            self.reaction_sending.remove(&(chat.clone(), id.clone()));
            self.emit(Event::Error("Not connected to WhatsApp".to_owned()));
            return;
        }
        if self.channel_read_only(&chat) {
            self.reaction_sending.remove(&(chat.clone(), id.clone()));
            self.emit(Event::Error("This channel is read-only.".to_owned()));
            return;
        }
        if !matches!(self.archive.message(&chat, &id), Ok(Some(_))) {
            self.reaction_sending.remove(&(chat.clone(), id.clone()));
            self.emit(Event::Error(
                "This channel post is not stored on this computer.".to_owned(),
            ));
            return;
        }
        let Some(server_id) = self.archive.newsletter_id(&chat, &id).ok().flatten() else {
            self.reaction_sending.remove(&(chat.clone(), id.clone()));
            self.request_channel_backfill(&chat);
            self.emit(Event::Error(
                "This channel post is still loading. Try again in a moment.".to_owned(),
            ));
            return;
        };
        let Some(jid) = Self::jid_of(&chat) else {
            self.reaction_sending.remove(&(chat.clone(), id));
            self.emit(Event::Error("This channel is not available.".to_owned()));
            return;
        };
        let Some(client) = self.client.clone() else {
            self.reaction_sending.remove(&(chat.clone(), id));
            self.emit(Event::Error("Not connected to WhatsApp".to_owned()));
            return;
        };
        self.channels.next_own_seq();
        let code = (!emoji.is_empty()).then_some(emoji);
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let newsletter = client.newsletter();
            let sent = newsletter.send_reaction_raw(&jid, server_id, code.as_deref().unwrap_or(""));
            let error = match sent.await {
                Ok(_) => None,
                Err(_) => Some("Could not send your reaction. Please try again.".to_owned()),
            };
            let _ = commands.send(Command::ChannelReactionSent(Box::new(
                ChannelReactionResult {
                    chat,
                    message: id,
                    server_id,
                    code,
                    error,
                },
            )));
        });
    }

    pub(super) fn channel_reaction_sent(&mut self, result: ChannelReactionResult) {
        if !self
            .reaction_sending
            .remove(&(result.chat.clone(), result.message.clone()))
        {
            return;
        }
        if let Some(error) = result.error {
            self.emit(Event::Error(error));
            return;
        }
        self.channels.next_own_seq();
        if self
            .archive
            .save_own_reaction(
                &result.chat,
                result.server_id,
                result.code.as_deref(),
                crate::util::now(),
            )
            .is_err()
        {
            self.emit(Event::Error(
                "Your reaction was sent, but could not be saved locally.".to_owned(),
            ));
            return;
        }
        self.emit_message(&result.chat, &result.message);
    }

    /// Fills a channel post's aggregate reactions and poll tallies from the
    /// archive. Only UI-facing data: no hashes or server ids reach the view.
    pub(super) fn polish_channel(&self, row: &mut Message) {
        if !crate::model::is_channel_id(&row.chat) {
            return;
        }
        // Channels never name individual reactors here.
        row.reactions.clear();
        let chat = self.archive.chat(&row.chat).ok().flatten();
        let left = chat.as_ref().is_some_and(|chat| chat.left);
        let server_id = self
            .archive
            .newsletter_id(&row.chat, &row.id)
            .ok()
            .flatten();
        let post = server_id.and_then(|server_id| {
            self.archive
                .newsletter_state(&row.chat, server_id)
                .ok()
                .flatten()
        });
        row.channel_reactions = post.as_ref().map(|post| ChannelReactions {
            counts: post
                .reactions
                .iter()
                .map(|reaction| ChannelReactionCount {
                    code: reaction.code.clone(),
                    count: reaction.count,
                })
                .collect(),
            mine: post.own_reaction.clone(),
        });
        let Content::Poll { options, state, .. } = &mut row.content else {
            return;
        };
        state.channel = true;
        state.counts = vec![0; options.len()];
        state.selected.clear();
        state.voters = 0;
        state.votes.clear();
        // Channel polls never use the phone's encrypted vote history; their
        // counters are complete as WhatsApp sends them.
        state.history_complete = true;
        state.refresh_needed = false;
        state.refreshing = false;
        state.refresh_failed = false;
        let mut tallies = HashMap::new();
        if let Some(post) = &post {
            for (hash, count) in &post.votes {
                tallies.insert(*hash, *count);
            }
            if let Some(own) = &post.own_votes {
                let hashes: Vec<Vec<u8>> = own.iter().map(|hash| hash.to_vec()).collect();
                state.selected = choices_for(options, &hashes).unwrap_or_default();
            }
        }
        for (index, option) in options.iter().enumerate() {
            let hash = whatsapp_rust::wacore::poll::compute_option_hash(option);
            state.counts[index] = tallies
                .get(&hash)
                .copied()
                .map_or(0, |count| usize::try_from(count).unwrap_or(usize::MAX));
        }
        state.voters = tallies.values().fold(0usize, |total, count| {
            total.saturating_add(usize::try_from(*count).unwrap_or(usize::MAX))
        });
        state.can_vote = self.status.is_connected() && !left && !state.closed;
    }

    /// Starts a mapping page for a post whose server id is still unknown.
    pub(super) fn request_channel_backfill(&mut self, chat: &str) {
        if !self.channels.is_current(chat) {
            self.open_channel(chat.to_owned());
            return;
        }
        self.channels.request_backfill();
        self.pump_channel_backfill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Content;
    use std::sync::mpsc::Receiver;

    const CHANNEL: &str = "120363000000000001@newsletter";
    const PEER: &str = "4917663430455@s.whatsapp.net";

    fn channel_worker() -> (Worker, Receiver<Event>) {
        let (worker, events, _commands, _wa) = super::super::receipt_tests::worker();
        worker.archive.ensure_chat(CHANNEL, "Channel").unwrap();
        (worker, events)
    }

    fn drain(events: &Receiver<Event>) {
        while events.try_recv().is_ok() {}
    }

    fn post(worker: &mut Worker, id: &str, server_id: u64, timestamp: i64) {
        let mut row = crate::archive::tests::message(CHANNEL, id, timestamp, false);
        row.content = Content::text("a channel post");
        worker.store_message(row, None, None);
        assert!(
            worker
                .archive
                .set_newsletter_id(CHANNEL, id, server_id)
                .unwrap()
        );
    }

    fn channel_info(id: &str, server_id: Option<u64>) -> MessageInfo {
        let chat: Jid = CHANNEL.parse().unwrap();
        MessageInfo {
            id: id.into(),
            source: MessageSource {
                chat: chat.clone(),
                sender: chat,
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(100).unwrap(),
            newsletter_server_id: server_id,
            ..Default::default()
        }
    }

    fn text(text: &str) -> Arc<wa::Message> {
        let mut message = wa::Message::default();
        message.conversation = Some(text.into());
        Arc::new(message)
    }

    fn live_update(
        server_id: u64,
        reaction: Option<(&str, u64)>,
        votes: Vec<([u8; 32], u64)>,
    ) -> wa_events::NewsletterLiveUpdate {
        use whatsapp_rust::wacore::types::events::{
            NewsletterLiveUpdate, NewsletterLiveUpdateMessage, NewsletterLiveUpdatePollVote,
            NewsletterLiveUpdateReaction,
        };
        let reactions = reaction
            .map(|(code, count)| {
                vec![
                    NewsletterLiveUpdateReaction::builder()
                        .code(code.to_owned())
                        .count(count)
                        .build(),
                ]
            })
            .unwrap_or_default();
        let votes = votes
            .into_iter()
            .map(|(hash, count)| {
                NewsletterLiveUpdatePollVote::builder()
                    .option_hash(hash)
                    .count(count)
                    .build()
            })
            .collect();
        NewsletterLiveUpdate::builder()
            .newsletter_jid(CHANNEL.parse().unwrap())
            .messages(vec![
                NewsletterLiveUpdateMessage::builder()
                    .server_id(server_id)
                    .reactions(reactions)
                    .votes(votes)
                    .build(),
            ])
            .build()
    }

    fn addon(server_id: u64, reaction: Option<&str>, votes: Option<Vec<[u8; 32]>>) -> ChannelAddon {
        ChannelAddon {
            server_id,
            reaction: reaction.map(|code| ChannelAddonReaction {
                code: code.into(),
                at: 100,
            }),
            vote: votes.map(|hashes| ChannelAddonVote { hashes, at: 100 }),
        }
    }

    #[test]
    fn an_answer_for_a_previous_channel_refresh_is_dropped() {
        let (mut worker, _events) = channel_worker();
        let other = "120363000000000002@newsletter";
        worker.archive.ensure_chat(other, "Other").unwrap();
        let mut row = crate::archive::tests::message(CHANNEL, "post", 100, false);
        row.content = Content::text("a channel post");
        worker.store_message(row, None, None);
        let stale_generation = worker.channels.open(CHANNEL);
        worker.channels.open(other);
        worker.channel_page_fetched(
            CHANNEL.into(),
            stale_generation,
            None,
            Ok(vec![ChannelHistoryMessage {
                message_id: Some("post".into()),
                server_id: 7001,
                timestamp: 100,
                reactions: Vec::new(),
                votes: Vec::new(),
            }]),
        );
        assert_eq!(worker.archive.newsletter_id(CHANNEL, "post").unwrap(), None);
    }

    #[test]
    fn ingest_maps_a_channel_server_id_and_hydrates_its_counters() {
        let (mut worker, _events) = channel_worker();
        worker
            .archive
            .save_newsletter_counts(
                CHANNEL,
                7001,
                CountsSource::Live,
                &[crate::archive::ChannelReactionCount {
                    code: "👍".into(),
                    count: 4,
                }],
                &[],
                100,
            )
            .unwrap();
        let info = channel_info("post", Some(7001));
        worker.ingest(&text("hello"), &info);

        assert_eq!(
            worker.archive.newsletter_id(CHANNEL, "post").unwrap(),
            Some(7001)
        );
        let mut row = worker.archive.message(CHANNEL, "post").unwrap().unwrap();
        worker.polish(&mut row);
        let reactions = row.channel_reactions.expect("hydrated");
        assert_eq!(reactions.counts.len(), 1);
        assert_eq!(reactions.counts[0].count, 4);
        assert!(row.reactions.is_empty());
    }

    #[test]
    fn a_server_id_of_zero_is_not_mapped() {
        let (mut worker, _events) = channel_worker();
        let info = channel_info("post", Some(0));
        worker.ingest(&text("hello"), &info);
        assert_eq!(worker.archive.newsletter_id(CHANNEL, "post").unwrap(), None);
    }

    #[test]
    fn history_carries_the_channel_server_id_into_the_mapping() {
        let (mut worker, _events) = channel_worker();
        let mut conversation = wa::Conversation::default();
        conversation.id = CHANNEL.into();
        conversation.messages = vec![{
            let mut entry = wa::HistorySyncMsg::default();
            entry.message = MessageField::some({
                let mut info = wa::WebMessageInfo::default();
                info.key = MessageField::some({
                    let mut key = wa::MessageKey::default();
                    key.id = Some("history-post".into());
                    key.remote_jid = Some(CHANNEL.into());
                    key.from_me = Some(false);
                    key
                });
                info.message = MessageField::some({
                    let mut message = wa::Message::default();
                    message.conversation = Some("from history".into());
                    message
                });
                info.message_timestamp = Some(100);
                info.newsletter_server_id = Some(7002);
                info
            });
            entry
        }];
        let parsed = parse_conversation(conversation);
        worker.apply_history(
            ParsedHistory {
                chats: vec![parsed],
                push_names: Vec::new(),
                lids: Vec::new(),
                stickers: Vec::new(),
            },
            false,
        );
        assert_eq!(
            worker
                .archive
                .newsletter_id(CHANNEL, "history-post")
                .unwrap(),
            Some(7002)
        );
    }

    #[test]
    fn a_live_update_emits_one_message_update_per_mapped_changed_post() {
        let (mut worker, events) = channel_worker();
        post(&mut worker, "post", 7001, 100);
        worker
            .archive
            .save_newsletter_counts(
                CHANNEL,
                7001,
                CountsSource::History,
                &[crate::archive::ChannelReactionCount {
                    code: "👍".into(),
                    count: 1,
                }],
                &[],
                100,
            )
            .unwrap();
        drain(&events);

        worker.channel_live_update(&live_update(7001, Some(("👍", 5)), Vec::new()));

        let updates: Vec<_> = events
            .try_iter()
            .filter(|event| matches!(event, Event::MessageUpdated(_)))
            .collect();
        assert_eq!(updates.len(), 1);
        let state = worker
            .archive
            .newsletter_state(CHANNEL, 7001)
            .unwrap()
            .unwrap();
        assert_eq!(state.reactions[0].count, 5);
    }

    #[test]
    fn a_history_page_cannot_undo_a_live_counter() {
        let (mut worker, _events) = channel_worker();
        post(&mut worker, "post", 7001, 100);
        worker.channel_live_update(&live_update(7001, Some(("👍", 5)), Vec::new()));
        let generation = worker.channels.open(CHANNEL);
        worker.channel_page_fetched(
            CHANNEL.into(),
            generation,
            None,
            Ok(vec![ChannelHistoryMessage {
                message_id: Some("post".into()),
                server_id: 7001,
                timestamp: 100,
                reactions: vec![ChannelReactionCount {
                    code: "👍".into(),
                    count: 2,
                }],
                votes: Vec::new(),
            }]),
        );
        let state = worker
            .archive
            .newsletter_state(CHANNEL, 7001)
            .unwrap()
            .unwrap();
        assert_eq!(state.reactions[0].count, 5);
    }

    #[test]
    fn a_page_maps_its_posts_and_persists_its_cursor() {
        let (mut worker, events) = channel_worker();
        let mut row = crate::archive::tests::message(CHANNEL, "post", 100, false);
        row.content = Content::text("a channel post");
        worker.store_message(row, None, None);
        drain(&events);
        let generation = worker.channels.open(CHANNEL);

        worker.channel_page_fetched(
            CHANNEL.into(),
            generation,
            None,
            Ok(vec![ChannelHistoryMessage {
                message_id: Some("post".into()),
                server_id: 7001,
                timestamp: 150,
                reactions: vec![ChannelReactionCount {
                    code: "❤️".into(),
                    count: 3,
                }],
                votes: Vec::new(),
            }]),
        );

        assert_eq!(
            worker.archive.newsletter_id(CHANNEL, "post").unwrap(),
            Some(7001)
        );
        assert_eq!(
            worker.archive.newsletter_backfill(CHANNEL).unwrap(),
            Some(Backfill::Before { server_id: 7001 })
        );
        assert!(
            events
                .try_iter()
                .any(|event| matches!(event, Event::MessageUpdated(_))),
            "the newest page updates the post it mapped"
        );
        assert!(worker.channels.page_batches() > 0, "the page is batched");
        drain(&events);

        let generation = worker.channels.open(CHANNEL);
        worker.channel_page_fetched(CHANNEL.into(), generation, Some(7001), Ok(Vec::new()));
        assert_eq!(
            worker.archive.newsletter_backfill(CHANNEL).unwrap(),
            Some(Backfill::Complete)
        );
    }

    #[test]
    fn a_page_past_the_oldest_archived_post_finishes_the_backfill() {
        let (mut worker, _events) = channel_worker();
        let mut row = crate::archive::tests::message(CHANNEL, "post", 100, false);
        row.content = Content::text("a channel post");
        worker.store_message(row, None, None);
        let generation = worker.channels.open(CHANNEL);
        worker.channel_page_fetched(
            CHANNEL.into(),
            generation,
            None,
            Ok(vec![ChannelHistoryMessage {
                message_id: None,
                server_id: 6999,
                timestamp: 50,
                reactions: Vec::new(),
                votes: Vec::new(),
            }]),
        );
        assert_eq!(
            worker.archive.newsletter_backfill(CHANNEL).unwrap(),
            Some(Backfill::Complete)
        );
    }

    #[test]
    fn add_ons_are_read_once_per_open_and_once_more_after_a_reconnect() {
        let (mut worker, _events) = channel_worker();
        let generation = worker.channels.open(CHANNEL);
        let (chat, opened_generation, own_seq) =
            worker.channels.due_addons().expect("first open reads");
        assert_eq!((chat.as_str(), opened_generation), (CHANNEL, generation));
        worker.channel_addons_read(chat, opened_generation, own_seq, Ok(Vec::new()));
        assert!(
            worker.channels.due_addons().is_none(),
            "a successful readback is not repeated on every tick"
        );

        worker.channels.open(CHANNEL);
        assert!(
            worker.channels.due_addons().is_some(),
            "a new open makes a new attempt"
        );

        worker.channels.resume();
        assert!(
            worker.channels.due_addons().is_some(),
            "a reconnect makes a new attempt"
        );
    }

    #[test]
    fn a_failed_add_on_readback_waits_for_the_next_open() {
        let (mut worker, _events) = channel_worker();
        worker.channels.open(CHANNEL);
        let (chat, generation, own_seq) = worker.channels.due_addons().expect("attempt");
        worker.channel_addons_read(chat, generation, own_seq, Err("offline".into()));
        assert!(worker.channels.due_addons().is_none());
        worker.channels.open(CHANNEL);
        assert!(worker.channels.due_addons().is_some());
    }

    #[test]
    fn a_failed_page_write_does_not_advance_the_cursor() {
        let (mut worker, _events) = channel_worker();
        worker
            .archive
            .set_newsletter_backfill(CHANNEL, &Backfill::Before { server_id: 8000 })
            .unwrap();
        let generation = worker.channels.open(CHANNEL);
        worker.channels.fail_next_page = true;
        worker.channel_page_fetched(
            CHANNEL.into(),
            generation,
            Some(8000),
            Ok(vec![ChannelHistoryMessage {
                message_id: None,
                server_id: 7000,
                timestamp: 50,
                reactions: Vec::new(),
                votes: Vec::new(),
            }]),
        );
        assert_eq!(
            worker.archive.newsletter_backfill(CHANNEL).unwrap(),
            Some(Backfill::Before { server_id: 8000 }),
            "the page aborts and the next open retries it"
        );
    }

    #[test]
    fn a_newer_page_cannot_regress_a_deeper_backfill_cursor() {
        let (mut worker, _events) = channel_worker();
        worker
            .archive
            .set_newsletter_backfill(CHANNEL, &Backfill::Before { server_id: 8000 })
            .unwrap();
        let generation = worker.channels.open(CHANNEL);
        worker.channel_page_fetched(
            CHANNEL.into(),
            generation,
            None,
            Ok(vec![ChannelHistoryMessage {
                message_id: None,
                server_id: 9000,
                timestamp: 150,
                reactions: Vec::new(),
                votes: Vec::new(),
            }]),
        );
        assert_eq!(
            worker.archive.newsletter_backfill(CHANNEL).unwrap(),
            Some(Backfill::Before { server_id: 8000 })
        );
    }

    #[test]
    fn a_forced_page_from_complete_does_not_regress_the_cursor() {
        let (mut worker, _events) = channel_worker();
        worker
            .archive
            .set_newsletter_backfill(CHANNEL, &Backfill::Complete)
            .unwrap();
        let generation = worker.channels.open(CHANNEL);
        worker.channel_page_fetched(
            CHANNEL.into(),
            generation,
            None,
            Ok(vec![ChannelHistoryMessage {
                message_id: None,
                server_id: 9000,
                timestamp: 150,
                reactions: Vec::new(),
                votes: Vec::new(),
            }]),
        );
        assert_eq!(
            worker.archive.newsletter_backfill(CHANNEL).unwrap(),
            Some(Backfill::Complete)
        );
    }

    #[test]
    fn later_channel_history_invalidates_a_complete_cursor() {
        let (mut worker, _events) = channel_worker();
        worker
            .archive
            .set_newsletter_backfill(CHANNEL, &Backfill::Complete)
            .unwrap();
        let mut conversation = wa::Conversation::default();
        conversation.id = CHANNEL.into();
        conversation.messages = vec![{
            let mut entry = wa::HistorySyncMsg::default();
            entry.message = MessageField::some({
                let mut info = wa::WebMessageInfo::default();
                info.key = MessageField::some({
                    let mut key = wa::MessageKey::default();
                    key.id = Some("older".into());
                    key.remote_jid = Some(CHANNEL.into());
                    key.from_me = Some(false);
                    key
                });
                info.message = MessageField::some({
                    let mut message = wa::Message::default();
                    message.conversation = Some("older channel post".into());
                    message
                });
                info.message_timestamp = Some(50);
                info
            });
            entry
        }];
        let parsed = parse_conversation(conversation);
        worker.apply_history(
            ParsedHistory {
                chats: vec![parsed],
                push_names: Vec::new(),
                lids: Vec::new(),
                stickers: Vec::new(),
            },
            false,
        );
        assert_eq!(
            worker.archive.newsletter_backfill(CHANNEL).unwrap(),
            Some(Backfill::Before {
                server_id: u64::MAX
            }),
            "a future open scans from the newest page again"
        );
    }

    #[test]
    fn duplicate_page_ids_are_announced_once() {
        let (mut worker, events) = channel_worker();
        let mut row = crate::archive::tests::message(CHANNEL, "post", 100, false);
        row.content = Content::text("a channel post");
        worker.store_message(row, None, None);
        drain(&events);
        let generation = worker.channels.open(CHANNEL);
        worker.channel_page_fetched(
            CHANNEL.into(),
            generation,
            None,
            Ok(vec![
                ChannelHistoryMessage {
                    message_id: Some("post".into()),
                    server_id: 7001,
                    timestamp: 150,
                    reactions: Vec::new(),
                    votes: Vec::new(),
                },
                ChannelHistoryMessage {
                    message_id: Some("post".into()),
                    server_id: 7002,
                    timestamp: 150,
                    reactions: Vec::new(),
                    votes: Vec::new(),
                },
            ]),
        );
        assert_eq!(
            events
                .try_iter()
                .filter(|event| matches!(event, Event::MessageUpdated(_)))
                .count(),
            1
        );
    }

    #[test]
    fn add_ons_set_own_state_and_clear_mapped_posts_above_the_window() {
        let (mut worker, events) = channel_worker();
        for (id, server_id) in [("p1", 7001), ("p2", 7002), ("p3", 7003)] {
            post(&mut worker, id, server_id, 100);
        }
        worker
            .archive
            .save_own_reaction(CHANNEL, 7002, Some("👍"), 100)
            .unwrap();
        worker
            .archive
            .save_own_reaction(CHANNEL, 7003, Some("❤️"), 100)
            .unwrap();
        drain(&events);
        let generation = worker.channels.open(CHANNEL);
        let own_seq = worker.channels.own_seq();
        worker.channel_addons_read(
            CHANNEL.into(),
            generation,
            own_seq,
            Ok(vec![addon(7001, Some("😂"), Some(vec![[1; 32]]))]),
        );

        let first = worker
            .archive
            .newsletter_state(CHANNEL, 7001)
            .unwrap()
            .unwrap();
        assert_eq!(first.own_reaction.as_deref(), Some("😂"));
        assert_eq!(first.own_votes, Some(vec![[1; 32]]));
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7002)
                .unwrap()
                .unwrap()
                .own_reaction,
            None,
            "a row above the readback window is cleared"
        );
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7003)
                .unwrap()
                .unwrap()
                .own_reaction,
            None
        );
        let mut updated: Vec<String> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::MessageUpdated(message) => Some(message.id),
                _ => None,
            })
            .collect();
        updated.sort();
        assert_eq!(
            updated,
            vec!["p1".to_owned(), "p2".to_owned(), "p3".to_owned()],
            "the readback row and both cleared window rows are announced once"
        );
        assert!(
            worker.channels.addon_batches() > 0,
            "the writes are batched"
        );
    }

    #[test]
    fn an_empty_add_on_response_clears_every_mapped_own_add_on() {
        let (mut worker, events) = channel_worker();
        for (id, server_id) in [("p1", 7001), ("p2", 7002)] {
            post(&mut worker, id, server_id, 100);
            worker
                .archive
                .save_own_reaction(CHANNEL, server_id, Some("👍"), 100)
                .unwrap();
        }
        drain(&events);
        let generation = worker.channels.open(CHANNEL);
        worker.channel_addons_read(
            CHANNEL.into(),
            generation,
            worker.channels.own_seq(),
            Ok(Vec::new()),
        );
        for server_id in [7001, 7002] {
            assert_eq!(
                worker
                    .archive
                    .newsletter_state(CHANNEL, server_id)
                    .unwrap()
                    .unwrap()
                    .own_reaction,
                None
            );
        }
        let mut updated: Vec<String> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::MessageUpdated(message) => Some(message.id),
                _ => None,
            })
            .collect();
        updated.sort();
        assert_eq!(updated, vec!["p1".to_owned(), "p2".to_owned()]);
    }

    #[test]
    fn a_complete_add_on_response_clears_stale_rows_below_the_highest_id() {
        let (mut worker, events) = channel_worker();
        for (id, server_id) in [("p1", 7001), ("p2", 7002), ("p3", 7003)] {
            post(&mut worker, id, server_id, 100);
            worker
                .archive
                .save_own_reaction(CHANNEL, server_id, Some("👍"), 100)
                .unwrap();
        }
        drain(&events);
        let generation = worker.channels.open(CHANNEL);
        worker.channel_addons_read(
            CHANNEL.into(),
            generation,
            worker.channels.own_seq(),
            Ok(vec![addon(7003, None, None)]),
        );
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7001)
                .unwrap()
                .unwrap()
                .own_reaction,
            None
        );
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7002)
                .unwrap()
                .unwrap()
                .own_reaction,
            None
        );
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7003)
                .unwrap()
                .unwrap()
                .own_reaction,
            None
        );
    }

    #[test]
    fn a_limit_sized_add_on_response_preserves_rows_below_the_highest_id() {
        let (mut worker, _events) = channel_worker();
        post(&mut worker, "old", 7001, 100);
        worker
            .archive
            .save_own_reaction(CHANNEL, 7001, Some("👍"), 100)
            .unwrap();
        let generation = worker.channels.open(CHANNEL);
        let entries = (0..ADDON_LIMIT)
            .map(|index| addon(7002 + u64::from(index), None, None))
            .collect();
        worker.channel_addons_read(
            CHANNEL.into(),
            generation,
            worker.channels.own_seq(),
            Ok(entries),
        );
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7001)
                .unwrap()
                .unwrap()
                .own_reaction
                .as_deref(),
            Some("👍"),
            "a response cut at the limit does not prove older rows stale"
        );
    }

    #[test]
    fn a_stale_add_on_readback_cannot_undo_an_own_change() {
        let (mut worker, _events) = channel_worker();
        post(&mut worker, "post", 7001, 100);
        worker
            .archive
            .save_own_reaction(CHANNEL, 7001, Some("👍"), 100)
            .unwrap();
        let generation = worker.channels.open(CHANNEL);
        let stale_seq = worker.channels.own_seq();
        worker.channels.next_own_seq();
        worker.channel_addons_read(
            CHANNEL.into(),
            generation,
            stale_seq,
            Ok(vec![addon(7001, None, None)]),
        );
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7001)
                .unwrap()
                .unwrap()
                .own_reaction
                .as_deref(),
            Some("👍")
        );
    }

    #[test]
    fn a_removed_vote_readback_is_kept_as_removed_not_unknown() {
        let (mut worker, _events) = channel_worker();
        post(&mut worker, "post", 7001, 100);
        let generation = worker.channels.open(CHANNEL);
        worker.channel_addons_read(
            CHANNEL.into(),
            generation,
            worker.channels.own_seq(),
            Ok(vec![addon(7001, None, Some(Vec::new()))]),
        );
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7001)
                .unwrap()
                .unwrap()
                .own_votes,
            Some(Vec::new())
        );
    }

    #[test]
    fn a_failed_vote_leaves_the_own_selection_untouched() {
        let (mut worker, _events) = channel_worker();
        post(&mut worker, "post", 7001, 100);
        worker
            .archive
            .save_own_votes(CHANNEL, 7001, Some(&[[7; 32]]), 100)
            .unwrap();
        let request = (CHANNEL.to_owned(), "post".to_owned());
        worker.poll_sending.insert(request.clone());
        worker.channel_vote_sent(ChannelVoteResult {
            chat: request.0,
            message: request.1,
            server_id: 7001,
            hashes: vec![[8; 32]],
            at: 200,
            error: Some("server refused".into()),
        });
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7001)
                .unwrap()
                .unwrap()
                .own_votes,
            Some(vec![[7; 32]])
        );
    }

    #[test]
    fn a_vote_reports_every_unavailable_path() {
        let (mut worker, events) = channel_worker();
        worker.channel_vote(CHANNEL.into(), "absent".into(), vec![0]);
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::PollVoted { error: Some(error), .. } if error.contains("not stored")
        )));

        let mut row = crate::archive::tests::message(CHANNEL, "text", 100, false);
        row.content = Content::text("not a poll");
        worker.store_message(row, None, None);
        worker.channel_vote(CHANNEL.into(), "text".into(), vec![0]);
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::PollVoted { error: Some(error), .. } if error.contains("not a poll")
        )));

        worker
            .poll_sending
            .insert((CHANNEL.to_owned(), "absent".to_owned()));
        worker.channel_vote(CHANNEL.into(), "absent".into(), vec![0]);
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::PollVoted { error: Some(error), .. } if error.contains("still being sent")
        )));
    }

    #[test]
    fn an_unparseable_channel_is_reported_for_vote_and_reaction() {
        let (mut worker, events) = channel_worker();
        let bad = "a@b@newsletter";
        worker.archive.ensure_chat(bad, "Bad").unwrap();
        let mut row = crate::archive::tests::message(bad, "post", 100, false);
        row.content = Content::Poll {
            question: "Lunch?".into(),
            options: vec!["Pizza".into(), "Pasta".into()],
            state: crate::model::PollState {
                selectable: 1,
                ..Default::default()
            },
        };
        worker.store_message(row, None, None);
        worker.archive.set_newsletter_id(bad, "post", 7001).unwrap();
        worker.channel_vote(bad.into(), "post".into(), vec![0]);
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::PollVoted { error: Some(error), .. } if error.contains("not available")
        )));
        worker.channel_react(bad.into(), "post".into(), "👍".into());
        assert!(
            events.try_iter().any(
                |event| matches!(event, Event::Error(error) if error.contains("not available"))
            )
        );
        assert!(worker.reaction_sending.is_empty());
    }

    #[test]
    fn a_left_channel_refuses_votes_and_reactions() {
        let (mut worker, events) = channel_worker();
        post(&mut worker, "post", 7001, 100);
        worker.archive.set_left(CHANNEL, true).unwrap();
        worker.channel_vote(CHANNEL.into(), "post".into(), vec![0]);
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::PollVoted { error: Some(error), .. } if error.contains("read-only")
        )));

        worker.channel_react(CHANNEL.into(), "post".into(), "👍".into());
        assert!(
            events
                .try_iter()
                .any(|event| matches!(event, Event::Error(error) if error.contains("read-only")))
        );
    }

    #[test]
    fn logging_out_and_relinking_forget_channel_refresh_state() {
        let (mut worker, _events) = channel_worker();
        let generation = worker.channels.open(CHANNEL);
        worker
            .reaction_sending
            .insert((CHANNEL.to_owned(), "post".to_owned()));
        worker.reset_channel_state();
        assert!(!worker.channels.is_current(CHANNEL));
        assert!(worker.reaction_sending.is_empty());
        let next = worker.channels.open(CHANNEL);
        assert_ne!(next, generation, "stale answers keep the old generation");
    }

    #[test]
    fn leaving_or_removing_a_channel_stops_its_refresh() {
        let (mut worker, _events) = channel_worker();
        worker.channels.open(CHANNEL);
        worker.finish_leave(CHANNEL, false);
        assert!(!worker.channels.is_current(CHANNEL));

        worker.channels.open(CHANNEL);
        worker.remove_chat(CHANNEL, i64::MAX, false);
        assert!(!worker.channels.is_current(CHANNEL));
    }

    #[test]
    fn a_vote_without_a_server_mapping_asks_for_a_page_and_reports_a_retry() {
        let (mut worker, events) = channel_worker();
        let mut row = crate::archive::tests::message(CHANNEL, "poll", 100, false);
        row.content = Content::Poll {
            question: "Lunch?".into(),
            options: vec!["Pizza".into(), "Pasta".into()],
            state: crate::model::PollState {
                selectable: 1,
                ..Default::default()
            },
        };
        worker.store_message(row, None, None);
        drain(&events);
        let mut stored = worker.archive.message(CHANNEL, "poll").unwrap().unwrap();
        worker.polish(&mut stored);
        let Content::Poll { state, .. } = &stored.content else {
            panic!("poll")
        };
        assert!(
            state.can_vote,
            "a missing server id still offers the worker's backfill path"
        );
        worker.channel_vote(CHANNEL.into(), "poll".into(), vec![0]);
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7001)
                .unwrap()
                .map(|state| state.own_votes),
            None
        );
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::PollVoted { error: Some(error), .. } if error.contains("loading")
        )));
    }

    #[test]
    fn an_accepted_channel_reaction_sets_only_our_own_and_keeps_the_aggregate() {
        let (mut worker, events) = channel_worker();
        post(&mut worker, "post", 7001, 100);
        worker
            .archive
            .save_newsletter_counts(
                CHANNEL,
                7001,
                CountsSource::Live,
                &[crate::archive::ChannelReactionCount {
                    code: "👍".into(),
                    count: 5,
                }],
                &[],
                100,
            )
            .unwrap();
        drain(&events);
        worker
            .reaction_sending
            .insert((CHANNEL.to_owned(), "post".to_owned()));
        worker.channel_reaction_sent(ChannelReactionResult {
            chat: CHANNEL.into(),
            message: "post".into(),
            server_id: 7001,
            code: Some("❤️".into()),
            error: None,
        });

        let state = worker
            .archive
            .newsletter_state(CHANNEL, 7001)
            .unwrap()
            .unwrap();
        assert_eq!(state.own_reaction.as_deref(), Some("❤️"));
        assert_eq!(state.reactions[0].count, 5, "the aggregate is not adjusted");
        assert!(
            !worker
                .reaction_sending
                .contains(&(CHANNEL.to_owned(), "post".to_owned()))
        );
        assert!(
            events
                .try_iter()
                .any(|event| matches!(event, Event::MessageUpdated(_)))
        );
    }

    #[test]
    fn an_accepted_vote_keeps_the_exact_hashes_and_removal_is_empty() {
        let (mut worker, _events) = channel_worker();
        post(&mut worker, "post", 7001, 100);
        let request = (CHANNEL.to_owned(), "post".to_owned());
        worker.poll_sending.insert(request.clone());
        worker.channel_vote_sent(ChannelVoteResult {
            chat: request.0,
            message: request.1,
            server_id: 7001,
            hashes: vec![[8; 32]],
            at: 200,
            error: None,
        });
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7001)
                .unwrap()
                .unwrap()
                .own_votes,
            Some(vec![[8; 32]])
        );

        let request = (CHANNEL.to_owned(), "post".to_owned());
        worker.poll_sending.insert(request.clone());
        worker.channel_vote_sent(ChannelVoteResult {
            chat: request.0,
            message: request.1,
            server_id: 7001,
            hashes: Vec::new(),
            at: 300,
            error: None,
        });
        assert_eq!(
            worker
                .archive
                .newsletter_state(CHANNEL, 7001)
                .unwrap()
                .unwrap()
                .own_votes,
            Some(Vec::new())
        );
    }

    #[test]
    fn hydration_fills_channel_poll_tallies_and_clears_phone_history_flags() {
        let (mut worker, _events) = channel_worker();
        let mut row = crate::archive::tests::message(CHANNEL, "poll", 100, false);
        row.content = Content::Poll {
            question: "Lunch?".into(),
            options: vec!["Pizza".into(), " Pizza ".into()],
            state: crate::model::PollState {
                selectable: 1,
                refresh_needed: true,
                refreshing: true,
                refresh_failed: true,
                ..Default::default()
            },
        };
        worker.store_message(row.clone(), None, None);
        worker
            .archive
            .set_newsletter_id(CHANNEL, "poll", 7001)
            .unwrap();
        let pizza = whatsapp_rust::wacore::poll::compute_option_hash(" Pizza ");
        worker
            .archive
            .save_newsletter_counts(
                CHANNEL,
                7001,
                CountsSource::Live,
                &[crate::archive::ChannelReactionCount {
                    code: "👍".into(),
                    count: 2,
                }],
                &[(pizza, 3)],
                100,
            )
            .unwrap();
        worker
            .archive
            .save_own_votes(CHANNEL, 7001, Some(&[pizza]), 100)
            .unwrap();
        worker
            .archive
            .save_own_reaction(CHANNEL, 7001, Some("❤️"), 100)
            .unwrap();

        worker.polish(&mut row);
        let Content::Poll { state, .. } = &row.content else {
            panic!("poll")
        };
        assert!(state.channel);
        assert_eq!(state.counts, vec![0, 3]);
        assert_eq!(state.selected, vec![1]);
        assert_eq!(state.voters, 3);
        assert!(state.can_vote);
        assert!(state.history_complete);
        assert!(!state.refresh_needed);
        assert!(!state.refreshing);
        assert!(!state.refresh_failed);
        assert!(state.votes.is_empty());
        let reactions = row.channel_reactions.expect("channel reactions");
        assert_eq!(reactions.mine.as_deref(), Some("❤️"));
        assert_eq!(reactions.counts[0].count, 2);
    }

    #[test]
    fn a_result_snapshot_is_closed_and_cannot_be_voted_on() {
        let (mut worker, _events) = channel_worker();
        let mut poll = wa::message::PollCreationMessage::default();
        poll.name = Some("Lunch?".into());
        poll.selectable_options_count = Some(1);
        poll.options = vec![
            {
                let mut option = wa::message::poll_creation_message::Option::default();
                option.option_name = Some("Pizza".into());
                option
            },
            {
                let mut option = wa::message::poll_creation_message::Option::default();
                option.option_name = Some("Pasta".into());
                option
            },
        ];
        let mut raw = wa::Message::default();
        raw.poll_creation_message_v3 = MessageField::some(poll);
        let mut info = channel_info("snapshot", Some(7001));
        info.meta_info = Some(Box::new(whatsapp_rust::types::message::MsgMetaInfo {
            poll_type: Some(PollType::ResultSnapshot),
            ..Default::default()
        }));
        worker.ingest(&Arc::new(raw), &info);

        let mut row = worker
            .archive
            .message(CHANNEL, "snapshot")
            .unwrap()
            .unwrap();
        worker.polish(&mut row);
        let Content::Poll { state, .. } = row.content else {
            panic!("poll")
        };
        assert!(state.closed);
        assert!(!state.can_vote);
        assert!(state.channel);
    }

    #[test]
    fn a_channel_per_person_reaction_is_ignored() {
        let (mut worker, _events) = channel_worker();
        worker.ingest(&text("post"), &channel_info("post", Some(7001)));
        let mut reaction = wa::message::ReactionMessage::default();
        reaction.key = MessageField::some({
            let mut key = wa::MessageKey::default();
            key.id = Some("post".into());
            key.remote_jid = Some(CHANNEL.into());
            key.participant = Some(PEER.into());
            key
        });
        reaction.text = Some("👍".into());
        let mut raw = wa::Message::default();
        raw.reaction_message = MessageField::some(reaction);
        let mut info = channel_info("reaction", None);
        info.source.sender = PEER.parse().unwrap();
        worker.ingest(&Arc::new(raw), &info);

        let mut row = worker.archive.message(CHANNEL, "post").unwrap().unwrap();
        worker.polish(&mut row);
        assert!(row.reactions.is_empty());
        assert!(row.channel_reactions.is_none());
    }

    #[test]
    fn renewal_is_ninety_percent_between_thirty_seconds_and_ten_minutes() {
        assert_eq!(renewal_delay(90), Duration::from_secs(81));
        assert_eq!(renewal_delay(300), Duration::from_secs(270));
        assert_eq!(renewal_delay(10), MIN_RENEWAL);
        assert_eq!(renewal_delay(0), MIN_RENEWAL);
        assert_eq!(renewal_delay(3600), MAX_RENEWAL);
        assert_eq!(renewal_delay(u64::MAX), MAX_RENEWAL);
    }

    #[test]
    fn retry_waits_grow_and_stop_at_five_minutes() {
        assert_eq!(backoff(0), Duration::from_secs(30));
        assert_eq!(backoff(1), Duration::from_secs(60));
        assert_eq!(backoff(2), Duration::from_secs(120));
        assert_eq!(backoff(3), Duration::from_secs(300));
        assert_eq!(backoff(99), Duration::from_secs(300));
    }

    #[test]
    fn option_hashes_use_the_exact_stored_strings() {
        let options = vec!["Pizza".to_owned(), " Pizza ".to_owned()];
        assert_eq!(
            channel_option_hashes(&options, &[1]),
            vec![whatsapp_rust::wacore::poll::compute_option_hash(" Pizza ")]
        );
        assert_eq!(
            channel_option_hashes(&options, &[0, 1]),
            vec![
                whatsapp_rust::wacore::poll::compute_option_hash("Pizza"),
                whatsapp_rust::wacore::poll::compute_option_hash(" Pizza ")
            ]
        );
        assert!(channel_option_hashes(&options, &[]).is_empty());
    }

    #[test]
    fn single_and_multiple_selections_are_sorted_deduplicated_and_validated() {
        assert_eq!(channel_choices(3, 1, vec![2, 0]), None);
        assert_eq!(channel_choices(3, 1, vec![0, 0]), Some(vec![0]));
        assert_eq!(channel_choices(3, 0, vec![2, 0, 1]), Some(vec![0, 1, 2]));
        assert_eq!(channel_choices(3, 2, vec![3]), None);
        assert_eq!(channel_choices(3, 1, vec![]), Some(vec![]));
    }

    #[test]
    fn a_page_reaches_the_oldest_archived_message_at_or_before_it() {
        assert!(page_reaches_oldest(100, Some(100)));
        assert!(page_reaches_oldest(90, Some(100)));
        assert!(!page_reaches_oldest(110, Some(100)));
        assert!(!page_reaches_oldest(100, None));
        assert!(!page_reaches_oldest(0, Some(100)));
    }
}
