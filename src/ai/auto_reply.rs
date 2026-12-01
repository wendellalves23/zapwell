//! The decisions behind answering a chat without a person typing.
//!
//! The guard is the account's memory of what it already did: which messages
//! it decided on, when it last answered a chat, how many answers it produced
//! in the last hour, and which ones are still in flight. It owns no network
//! and no archive: the worker gives it facts and it says whether to answer,
//! draft, or stay quiet.
//!
//! Deciding and starting an answer are two steps on purpose.
//! [`AutoReplyGuard::decide`] refuses an old, paused, or duplicate message and
//! remembers the message it cleared; the worker then calls
//! [`AutoReplyGuard::mark_started`] once the answer really exists, and
//! [`AutoReplyGuard::mark_finished`] when it lands or fails. Without the
//! second step, two messages arriving back to back could both pass the
//! in-flight limit.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::settings::{
    CHAT_AUTO_REPLY_MAX_COOLDOWN_SECS, CHAT_AUTO_REPLY_MIN_COOLDOWN_SECS, ChatAutoReplyMode,
    ChatAutoReplyRule,
};

/// A message older than this arrived long before the app could see it, as a
/// history replay does; it is never answered.
pub const MAX_AGE_SECS: i64 = 90;
/// How many answers one chat may have in flight at once.
pub const MAX_IN_FLIGHT_PER_CHAT: usize = 1;
/// How many answers one account may have in flight at once.
pub const MAX_IN_FLIGHT_PER_ACCOUNT: usize = 2;
/// How many `(chat, message)` pairs the duplicate check keeps before the
/// oldest one is forgotten.
pub const MAX_DECIDED: usize = 1024;
/// How long a `(chat, message)` pair stays in the duplicate check. A replay
/// that arrives later than this is treated as a new message.
pub const DECIDED_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// The window the hourly limit counts over.
const HOUR: Duration = Duration::from_secs(3600);

/// What the account knows about one arriving message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoReplyInput<'a> {
    /// The canonical chat id, as the account files it.
    pub chat: &'a str,
    /// The message's own id, for the duplicate check.
    pub message_id: &'a str,
    /// The chat's rule; `Off` when it has none.
    pub rule: ChatAutoReplyRule,
    /// The account's wait when the chat's rule names none.
    pub account_cooldown_secs: u32,
    /// Whether every automatic answer is paused for the account.
    pub paused: bool,
    /// Whether the app lock is up.
    pub app_locked: bool,
    /// Whether the message was written here.
    pub from_me: bool,
    /// How many seconds passed since the message arrived.
    pub age_secs: i64,
    /// Whether the account is syncing history.
    pub is_syncing: bool,
    /// Whether the chat is locked.
    pub chat_locked: bool,
    /// Whether the chat is archived.
    pub chat_archived: bool,
    /// Whether the chat is muted.
    pub chat_muted: bool,
    /// Whether the chat may be written to at all.
    pub can_send: bool,
    /// Whether the chat is a group.
    pub is_group: bool,
    /// The most answers this chat may produce in an hour; zero produces none.
    pub max_per_hour: u32,
    /// Whether the panel itself already answers this account's chats, so
    /// answering here would double every message.
    pub mcp_handles_autosend: bool,
}

impl AutoReplyInput<'_> {
    /// The wait this message's chat enforces, kept inside the panel's bounds.
    fn cooldown(&self) -> Duration {
        let secs = self
            .rule
            .cooldown_secs
            .unwrap_or(self.account_cooldown_secs);
        Duration::from_secs(u64::from(secs.clamp(
            CHAT_AUTO_REPLY_MIN_COOLDOWN_SECS,
            CHAT_AUTO_REPLY_MAX_COOLDOWN_SECS,
        )))
    }
}

/// Why a message is not answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// Every automatic answer is paused for the account.
    Paused,
    /// The chat has no active rule.
    ModeOff,
    /// The app lock is up.
    AppLocked,
    /// The message was written here.
    FromMe,
    /// The message is too old to be new.
    TooOld,
    /// History is syncing.
    Syncing,
    /// The chat is locked.
    ChatLocked,
    /// The chat is archived.
    ChatArchived,
    /// The chat is muted.
    ChatMuted,
    /// The chat cannot be written to.
    CannotSend,
    /// A group has no opt-in.
    GroupNotAllowed,
    /// This message was already answered or reserved by the panel.
    Duplicate,
    /// The chat answered too recently.
    Cooldown,
    /// The chat reached its hourly limit.
    HourlyLimit,
    /// The chat already has an answer in flight.
    ChatBusy,
    /// The account already has as many answers in flight as it allows.
    AccountBusy,
    /// The panel answers this account's chats itself.
    McpHandlesAutosend,
}

/// What to do with one arriving message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoReplyDecision {
    /// Ask for an answer and leave it as the chat's draft.
    Draft,
    /// Ask for an answer and send it without the person.
    Send,
    /// Do nothing, for the reason given.
    Skip(SkipReason),
}

/// What one account already decided, produced, and still owes.
#[derive(Debug, Default)]
pub struct AutoReplyGuard {
    /// Every `(chat, message)` this guard already decided on, and when.
    decided: HashMap<(String, String), Instant>,
    /// The last answer each chat started.
    last_by_chat: HashMap<String, Instant>,
    /// The answers each chat produced in the last hour.
    answers_by_chat: HashMap<String, Vec<Instant>>,
    /// The answers each chat still has in flight.
    in_flight_by_chat: HashMap<String, usize>,
    /// Every answer this account still has in flight.
    in_flight: usize,
}

impl AutoReplyGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decides one message, remembering it when the answer may proceed. The
    /// caller must hand the chat to [`Self::mark_started`] when it really
    /// starts an answer, and to [`Self::mark_finished`] when that answer ends.
    ///
    /// The checks run in the order the account must respect them: a paused
    /// account answers nothing, an old replay is never new, and a chat that
    /// already answered recently or has an answer in flight waits.
    pub fn decide(&mut self, input: &AutoReplyInput<'_>, now: Instant) -> AutoReplyDecision {
        if input.paused {
            return AutoReplyDecision::Skip(SkipReason::Paused);
        }
        if !input.rule.is_active() {
            return AutoReplyDecision::Skip(SkipReason::ModeOff);
        }
        if input.app_locked {
            return AutoReplyDecision::Skip(SkipReason::AppLocked);
        }
        if input.from_me {
            return AutoReplyDecision::Skip(SkipReason::FromMe);
        }
        if input.age_secs > MAX_AGE_SECS {
            return AutoReplyDecision::Skip(SkipReason::TooOld);
        }
        if input.is_syncing {
            return AutoReplyDecision::Skip(SkipReason::Syncing);
        }
        if input.chat_locked {
            return AutoReplyDecision::Skip(SkipReason::ChatLocked);
        }
        if input.chat_archived {
            return AutoReplyDecision::Skip(SkipReason::ChatArchived);
        }
        if input.chat_muted {
            return AutoReplyDecision::Skip(SkipReason::ChatMuted);
        }
        if !input.can_send {
            return AutoReplyDecision::Skip(SkipReason::CannotSend);
        }
        if input.is_group && !input.rule.allow_group {
            return AutoReplyDecision::Skip(SkipReason::GroupNotAllowed);
        }

        let key = (input.chat.to_owned(), input.message_id.to_owned());
        if self
            .decided
            .get(&key)
            .is_some_and(|at| now.saturating_duration_since(*at) < DECIDED_TTL)
        {
            return AutoReplyDecision::Skip(SkipReason::Duplicate);
        }
        if let Some(last) = self.last_by_chat.get(input.chat)
            && now.saturating_duration_since(*last) < input.cooldown()
        {
            return AutoReplyDecision::Skip(SkipReason::Cooldown);
        }
        if input.max_per_hour == 0 || self.answers_this_hour(input.chat, now) >= input.max_per_hour
        {
            return AutoReplyDecision::Skip(SkipReason::HourlyLimit);
        }
        if self
            .in_flight_by_chat
            .get(input.chat)
            .is_some_and(|count| *count >= MAX_IN_FLIGHT_PER_CHAT)
        {
            return AutoReplyDecision::Skip(SkipReason::ChatBusy);
        }
        if self.in_flight >= MAX_IN_FLIGHT_PER_ACCOUNT {
            return AutoReplyDecision::Skip(SkipReason::AccountBusy);
        }
        // The panel already owns this account's automatic answers. The
        // message is still remembered, so turning the panel off later cannot
        // make this side answer it a second time.
        if input.mcp_handles_autosend {
            self.remember_decided(key, now);
            return AutoReplyDecision::Skip(SkipReason::McpHandlesAutosend);
        }

        self.remember_decided(key, now);
        match input.rule.mode {
            ChatAutoReplyMode::Draft => AutoReplyDecision::Draft,
            // Off was refused above, so only AutoSend is left.
            ChatAutoReplyMode::Off | ChatAutoReplyMode::AutoSend => AutoReplyDecision::Send,
        }
    }

    /// Records that `chat` really began one answer now, taking its in-flight
    /// slot and starting its cooldown and hourly window.
    pub fn mark_started(&mut self, chat: &str, now: Instant) {
        self.last_by_chat.insert(chat.to_owned(), now);
        self.answers_by_chat
            .entry(chat.to_owned())
            .or_default()
            .push(now);
        *self.in_flight_by_chat.entry(chat.to_owned()).or_default() += 1;
        self.in_flight = self.in_flight.saturating_add(1);
    }

    /// Marks one answer of `chat` as finished, freeing its slot. A task that
    /// completes after [`Self::cancel_all_in_flight`] changes nothing.
    pub fn mark_finished(&mut self, chat: &str) {
        let Some(count) = self.in_flight_by_chat.get_mut(chat) else {
            return;
        };
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.in_flight_by_chat.remove(chat);
        }
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// Forgets every answer still in flight, as pausing the account does.
    pub fn cancel_all_in_flight(&mut self) {
        self.in_flight_by_chat.clear();
        self.in_flight = 0;
    }

    /// How many answers this account still has in flight.
    pub fn in_flight_count(&self) -> usize {
        self.in_flight
    }

    /// Forgets a chat's history, as removing the chat does.
    pub fn forget_chat(&mut self, chat: &str) {
        if let Some(count) = self.in_flight_by_chat.remove(chat) {
            self.in_flight = self.in_flight.saturating_sub(count);
        }
        self.last_by_chat.remove(chat);
        self.answers_by_chat.remove(chat);
        self.decided.retain(|key, _| key.0 != chat);
    }

    /// The answers `chat` produced in the last hour from `now`.
    fn answers_this_hour(&mut self, chat: &str, now: Instant) -> u32 {
        let Some(answers) = self.answers_by_chat.get_mut(chat) else {
            return 0;
        };
        answers.retain(|at| now.saturating_duration_since(*at) < HOUR);
        answers.len() as u32
    }

    /// Remembers one decided message, dropping expired pairs and the oldest
    /// one once the table is full.
    fn remember_decided(&mut self, key: (String, String), now: Instant) {
        self.decided
            .retain(|_, at| now.saturating_duration_since(*at) < DECIDED_TTL);
        if self.decided.len() >= MAX_DECIDED {
            let oldest = self
                .decided
                .iter()
                .min_by_key(|entry| *entry.1)
                .map(|entry| entry.0.clone());
            if let Some(oldest) = oldest {
                self.decided.remove(&oldest);
            }
        }
        self.decided.insert(key, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "1@s.whatsapp.net";

    fn input<'a>(
        chat: &'a str,
        message_id: &'a str,
        mode: ChatAutoReplyMode,
    ) -> AutoReplyInput<'a> {
        AutoReplyInput {
            chat,
            message_id,
            rule: ChatAutoReplyRule {
                mode,
                allow_group: false,
                cooldown_secs: Some(15),
            },
            account_cooldown_secs: 60,
            paused: false,
            app_locked: false,
            from_me: false,
            age_secs: 1,
            is_syncing: false,
            chat_locked: false,
            chat_archived: false,
            chat_muted: false,
            can_send: true,
            is_group: false,
            max_per_hour: 12,
            mcp_handles_autosend: false,
        }
    }

    fn first(mode: ChatAutoReplyMode) -> AutoReplyInput<'static> {
        input(CHAT, "m1", mode)
    }

    fn started(
        guard: &mut AutoReplyGuard,
        input: &AutoReplyInput<'_>,
        now: Instant,
    ) -> AutoReplyDecision {
        let decision = guard.decide(input, now);
        if matches!(decision, AutoReplyDecision::Draft | AutoReplyDecision::Send) {
            guard.mark_started(input.chat, now);
        }
        decision
    }

    fn skip_reason(mutate: impl FnOnce(&mut AutoReplyInput<'static>)) -> SkipReason {
        let mut guard = AutoReplyGuard::new();
        let mut input = first(ChatAutoReplyMode::AutoSend);
        mutate(&mut input);
        match guard.decide(&input, Instant::now()) {
            AutoReplyDecision::Skip(reason) => reason,
            other => panic!("expected a skip, got {other:?}"),
        }
    }

    #[test]
    fn every_guard_refuses_a_message_that_must_not_be_answered() {
        assert_eq!(skip_reason(|input| input.paused = true), SkipReason::Paused);
        assert_eq!(
            skip_reason(|input| input.rule.mode = ChatAutoReplyMode::Off),
            SkipReason::ModeOff
        );
        assert_eq!(
            skip_reason(|input| input.app_locked = true),
            SkipReason::AppLocked
        );
        assert_eq!(
            skip_reason(|input| input.from_me = true),
            SkipReason::FromMe
        );
        assert_eq!(
            skip_reason(|input| input.age_secs = MAX_AGE_SECS + 1),
            SkipReason::TooOld
        );
        assert_eq!(
            skip_reason(|input| input.is_syncing = true),
            SkipReason::Syncing
        );
        assert_eq!(
            skip_reason(|input| input.chat_locked = true),
            SkipReason::ChatLocked
        );
        assert_eq!(
            skip_reason(|input| input.chat_archived = true),
            SkipReason::ChatArchived
        );
        assert_eq!(
            skip_reason(|input| input.chat_muted = true),
            SkipReason::ChatMuted
        );
        assert_eq!(
            skip_reason(|input| input.can_send = false),
            SkipReason::CannotSend
        );
        assert_eq!(
            skip_reason(|input| input.is_group = true),
            SkipReason::GroupNotAllowed
        );
    }

    #[test]
    fn the_first_refusal_that_applies_is_the_one_reported() {
        assert_eq!(
            skip_reason(|input| {
                input.paused = true;
                input.rule.mode = ChatAutoReplyMode::Off;
                input.app_locked = true;
                input.from_me = true;
                input.age_secs = MAX_AGE_SECS + 1;
            }),
            SkipReason::Paused
        );
    }

    #[test]
    fn a_ninety_second_old_message_is_still_new() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let mut at_limit = first(ChatAutoReplyMode::AutoSend);
        at_limit.age_secs = MAX_AGE_SECS;
        assert_eq!(guard.decide(&at_limit, now), AutoReplyDecision::Send);
    }

    #[test]
    fn a_group_needs_an_explicit_opt_in() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let mut group = first(ChatAutoReplyMode::AutoSend);
        group.is_group = true;
        assert_eq!(
            guard.decide(&group, now),
            AutoReplyDecision::Skip(SkipReason::GroupNotAllowed)
        );
        group.rule.allow_group = true;
        assert_eq!(guard.decide(&group, now), AutoReplyDecision::Send);
    }

    #[test]
    fn an_active_rule_decides_between_a_draft_and_a_send() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        assert_eq!(
            started(&mut guard, &first(ChatAutoReplyMode::Draft), now),
            AutoReplyDecision::Draft
        );
        guard.mark_finished(CHAT);

        let mut next = first(ChatAutoReplyMode::AutoSend);
        next.message_id = "m2";
        assert_eq!(
            started(&mut guard, &next, now + Duration::from_secs(14)),
            AutoReplyDecision::Skip(SkipReason::Cooldown)
        );
        assert_eq!(
            started(&mut guard, &next, now + Duration::from_secs(15)),
            AutoReplyDecision::Send
        );
    }

    #[test]
    fn a_draft_holds_the_same_slots_as_a_send() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        assert_eq!(
            started(&mut guard, &first(ChatAutoReplyMode::Draft), now),
            AutoReplyDecision::Draft
        );
        assert_eq!(guard.in_flight_count(), 1);
        let second = input(CHAT, "m2", ChatAutoReplyMode::Draft);
        assert_eq!(
            guard.decide(&second, now + Duration::from_secs(16)),
            AutoReplyDecision::Skip(SkipReason::ChatBusy)
        );
    }

    #[test]
    fn the_chat_cooldown_falls_back_to_the_account_and_clamps() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let mut custom = first(ChatAutoReplyMode::AutoSend);
        custom.rule.cooldown_secs = None;
        assert_eq!(started(&mut guard, &custom, now), AutoReplyDecision::Send);
        guard.mark_finished(CHAT);

        let mut next = first(ChatAutoReplyMode::AutoSend);
        next.message_id = "m2";
        next.rule.cooldown_secs = None;
        assert_eq!(
            guard.decide(&next, now + Duration::from_secs(59)),
            AutoReplyDecision::Skip(SkipReason::Cooldown)
        );
        assert_eq!(
            guard.decide(&next, now + Duration::from_secs(60)),
            AutoReplyDecision::Send
        );

        // A rule asking for no wait still keeps the panel's shortest one.
        let mut clamped = AutoReplyGuard::new();
        let mut short = first(ChatAutoReplyMode::AutoSend);
        short.rule.cooldown_secs = Some(0);
        assert_eq!(started(&mut clamped, &short, now), AutoReplyDecision::Send);
        clamped.mark_finished(CHAT);
        let mut quick = first(ChatAutoReplyMode::AutoSend);
        quick.message_id = "m2";
        quick.rule.cooldown_secs = Some(0);
        assert_eq!(
            clamped.decide(&quick, now + Duration::from_secs(14)),
            AutoReplyDecision::Skip(SkipReason::Cooldown)
        );
        assert_eq!(
            clamped.decide(&quick, now + Duration::from_secs(15)),
            AutoReplyDecision::Send
        );

        // So does an account wait below the shortest one.
        let mut account = AutoReplyGuard::new();
        let mut account_short = first(ChatAutoReplyMode::AutoSend);
        account_short.rule.cooldown_secs = None;
        account_short.account_cooldown_secs = 0;
        assert_eq!(
            started(&mut account, &account_short, now),
            AutoReplyDecision::Send
        );
        account.mark_finished(CHAT);
        let mut account_next = first(ChatAutoReplyMode::AutoSend);
        account_next.message_id = "m2";
        account_next.rule.cooldown_secs = None;
        account_next.account_cooldown_secs = 0;
        assert_eq!(
            account.decide(&account_next, now + Duration::from_secs(14)),
            AutoReplyDecision::Skip(SkipReason::Cooldown)
        );
    }

    #[test]
    fn one_message_is_answered_once_even_after_its_chat_is_free() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let first = first(ChatAutoReplyMode::AutoSend);
        assert_eq!(started(&mut guard, &first, now), AutoReplyDecision::Send);
        guard.mark_finished(CHAT);
        assert_eq!(
            guard.decide(&first, now + Duration::from_secs(3600)),
            AutoReplyDecision::Skip(SkipReason::Duplicate)
        );

        let second = input(CHAT, "m2", ChatAutoReplyMode::AutoSend);
        assert_eq!(
            started(&mut guard, &second, now + Duration::from_secs(16)),
            AutoReplyDecision::Send
        );
    }

    #[test]
    fn the_duplicate_check_forgets_a_pair_after_a_day() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let first = first(ChatAutoReplyMode::AutoSend);
        assert_eq!(guard.decide(&first, now), AutoReplyDecision::Send);
        assert_eq!(
            guard.decide(&first, now + DECIDED_TTL - Duration::from_secs(1)),
            AutoReplyDecision::Skip(SkipReason::Duplicate)
        );
        assert_eq!(
            guard.decide(&first, now + DECIDED_TTL),
            AutoReplyDecision::Send
        );
    }

    #[test]
    fn the_duplicate_check_keeps_only_the_newest_thousand_pairs() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        for index in 0..MAX_DECIDED {
            let message_id = format!("m{index}");
            let input = input(CHAT, &message_id, ChatAutoReplyMode::AutoSend);
            assert_eq!(
                guard.decide(&input, now + Duration::from_millis(index as u64)),
                AutoReplyDecision::Send
            );
        }
        assert_eq!(guard.decided.len(), MAX_DECIDED);

        // One more pair pushes the oldest one out.
        let extra = input(CHAT, "extra", ChatAutoReplyMode::AutoSend);
        let extra_at = now + Duration::from_millis(MAX_DECIDED as u64);
        assert_eq!(guard.decide(&extra, extra_at), AutoReplyDecision::Send);
        assert_eq!(guard.decided.len(), MAX_DECIDED);

        let oldest = input(CHAT, "m0", ChatAutoReplyMode::AutoSend);
        assert_eq!(
            guard.decide(&oldest, extra_at + Duration::from_millis(1)),
            AutoReplyDecision::Send
        );
        // The new pair pushed the next oldest one out too.
        let second = input(CHAT, "m1", ChatAutoReplyMode::AutoSend);
        assert_eq!(
            guard.decide(&second, extra_at + Duration::from_millis(2)),
            AutoReplyDecision::Send
        );
        // A newer pair is still remembered.
        let third = input(CHAT, "m1023", ChatAutoReplyMode::AutoSend);
        assert_eq!(
            guard.decide(&third, extra_at + Duration::from_millis(3)),
            AutoReplyDecision::Skip(SkipReason::Duplicate)
        );
    }

    #[test]
    fn the_hourly_limit_counts_over_a_rolling_hour() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let mut limited = first(ChatAutoReplyMode::AutoSend);
        limited.max_per_hour = 2;
        assert_eq!(started(&mut guard, &limited, now), AutoReplyDecision::Send);
        guard.mark_finished(CHAT);

        let mut second = first(ChatAutoReplyMode::AutoSend);
        second.message_id = "m2";
        second.max_per_hour = 2;
        assert_eq!(
            started(&mut guard, &second, now + Duration::from_secs(15)),
            AutoReplyDecision::Send
        );
        guard.mark_finished(CHAT);

        let mut third = first(ChatAutoReplyMode::AutoSend);
        third.message_id = "m3";
        third.max_per_hour = 2;
        assert_eq!(
            guard.decide(&third, now + Duration::from_secs(30)),
            AutoReplyDecision::Skip(SkipReason::HourlyLimit)
        );
        assert_eq!(
            guard.decide(&third, now + Duration::from_secs(3599)),
            AutoReplyDecision::Skip(SkipReason::HourlyLimit)
        );
        // The first answer leaves the window after an hour, freeing a slot.
        assert_eq!(
            started(&mut guard, &third, now + Duration::from_secs(3600)),
            AutoReplyDecision::Send
        );
    }

    #[test]
    fn a_zero_hourly_limit_sends_nothing() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let mut limited = first(ChatAutoReplyMode::AutoSend);
        limited.max_per_hour = 0;
        assert_eq!(
            guard.decide(&limited, now),
            AutoReplyDecision::Skip(SkipReason::HourlyLimit)
        );
    }

    #[test]
    fn one_chat_answers_one_message_at_a_time() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let first = first(ChatAutoReplyMode::AutoSend);
        assert_eq!(started(&mut guard, &first, now), AutoReplyDecision::Send);
        assert_eq!(guard.in_flight_count(), 1);

        let second = input(CHAT, "m2", ChatAutoReplyMode::AutoSend);
        assert_eq!(
            guard.decide(&second, now + Duration::from_secs(16)),
            AutoReplyDecision::Skip(SkipReason::ChatBusy)
        );
        guard.mark_finished(CHAT);
        assert_eq!(guard.in_flight_count(), 0);
        assert_eq!(
            started(&mut guard, &second, now + Duration::from_secs(16)),
            AutoReplyDecision::Send
        );
    }

    #[test]
    fn an_account_answers_at_most_two_chats_at_once() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let first = input("a", "m1", ChatAutoReplyMode::AutoSend);
        let second = input("b", "m1", ChatAutoReplyMode::AutoSend);
        assert_eq!(started(&mut guard, &first, now), AutoReplyDecision::Send);
        assert_eq!(started(&mut guard, &second, now), AutoReplyDecision::Send);
        assert_eq!(guard.in_flight_count(), 2);

        let third = input("c", "m1", ChatAutoReplyMode::AutoSend);
        assert_eq!(
            guard.decide(&third, now),
            AutoReplyDecision::Skip(SkipReason::AccountBusy)
        );
        guard.mark_finished("a");
        assert_eq!(guard.in_flight_count(), 1);
        assert_eq!(started(&mut guard, &third, now), AutoReplyDecision::Send);
        guard.mark_finished("b");
        guard.mark_finished("c");
        assert_eq!(guard.in_flight_count(), 0);
    }

    #[test]
    fn cancelling_every_answer_frees_every_slot() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let first = input("a", "m1", ChatAutoReplyMode::AutoSend);
        let second = input("b", "m1", ChatAutoReplyMode::AutoSend);
        assert_eq!(started(&mut guard, &first, now), AutoReplyDecision::Send);
        assert_eq!(started(&mut guard, &second, now), AutoReplyDecision::Send);
        assert_eq!(guard.in_flight_count(), 2);

        guard.cancel_all_in_flight();
        assert_eq!(guard.in_flight_count(), 0);
        // A task that completes after the cancel changes nothing.
        guard.mark_finished("a");
        assert_eq!(guard.in_flight_count(), 0);

        let third = input("c", "m1", ChatAutoReplyMode::AutoSend);
        assert_eq!(started(&mut guard, &third, now), AutoReplyDecision::Send);
    }

    #[test]
    fn pausing_stops_the_next_answer_at_once_and_changes_nothing_else() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let first = first(ChatAutoReplyMode::AutoSend);
        assert_eq!(started(&mut guard, &first, now), AutoReplyDecision::Send);
        guard.cancel_all_in_flight();

        let mut paused = input(CHAT, "m2", ChatAutoReplyMode::AutoSend);
        paused.paused = true;
        assert_eq!(
            guard.decide(&paused, now + Duration::from_secs(16)),
            AutoReplyDecision::Skip(SkipReason::Paused)
        );
        // The paused message was not remembered: the same one may be answered
        // once the pause lifts and the chat's wait is over.
        paused.paused = false;
        assert_eq!(
            guard.decide(&paused, now + Duration::from_secs(16)),
            AutoReplyDecision::Send
        );
    }

    #[test]
    fn a_panel_that_answers_itself_blocks_a_double_send() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let mut handled = first(ChatAutoReplyMode::AutoSend);
        handled.mcp_handles_autosend = true;
        assert_eq!(
            guard.decide(&handled, now),
            AutoReplyDecision::Skip(SkipReason::McpHandlesAutosend)
        );
        assert_eq!(guard.in_flight_count(), 0);

        // The panel owned this message: when the panel stops, this side still
        // does not answer it a second time.
        handled.mcp_handles_autosend = false;
        assert_eq!(
            guard.decide(&handled, now),
            AutoReplyDecision::Skip(SkipReason::Duplicate)
        );

        let mut next = first(ChatAutoReplyMode::AutoSend);
        next.message_id = "m2";
        assert_eq!(guard.decide(&next, now), AutoReplyDecision::Send);
    }

    #[test]
    fn forgetting_a_chat_clears_its_memory_and_slot() {
        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        let first = first(ChatAutoReplyMode::AutoSend);
        let other = input("b", "m1", ChatAutoReplyMode::AutoSend);
        assert_eq!(started(&mut guard, &first, now), AutoReplyDecision::Send);
        assert_eq!(started(&mut guard, &other, now), AutoReplyDecision::Send);

        guard.forget_chat(CHAT);
        assert_eq!(guard.in_flight_count(), 1);
        // No duplicate, cooldown, or in-flight state is left for this chat.
        assert_eq!(guard.decide(&first, now), AutoReplyDecision::Send);
        // The other chat keeps what it already knew.
        assert_eq!(
            guard.decide(&other, now),
            AutoReplyDecision::Skip(SkipReason::Duplicate)
        );
    }
}
