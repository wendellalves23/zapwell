//! Sharing recent text messages with the people an admin adds to a group.
//!
//! The worker selects the messages from the archive, projects each one to the
//! plain-text `WebMessageInfo` the library accepts, and runs the library's
//! prepare/deliver pair. The prepared share or a retry token lives in worker
//! memory only, for as long as the result dialog may ask to try again.
//!
//! Nothing here logs message content, ids, recipients, tokens or bundle
//! details: only counts and the kind of a failure.

use super::*;
use crate::backend::{GroupAnswer, MemberAnswer};
use crate::group_admin::{Failure, HistoryProblem, HistoryResult, HistoryShare, HistorySkip};
use whatsapp_rust::{
    GroupHistoryRetryToken, GroupHistoryShareOutcome, GroupHistorySkipReason,
    PreparedGroupHistoryShare,
};

/// The newest messages a history share may consider, before the library's own
/// smaller count limit.
pub(super) const HISTORY_SCAN_LIMIT: usize = 1000;
/// The library accepts at most this many messages in one bundle.
pub(super) const HISTORY_COUNT_LIMIT: usize = 100;
/// Recent means this many days back, before the library's own AB window.
pub(super) const HISTORY_WINDOW_SECS: i64 = 30 * 24 * 60 * 60;
/// How long Try again can use a prepared share or retry token.
pub(super) const RECOVERY_TTL: Duration = Duration::from_secs(10 * 60);

/// The exact state a retry resumes, held only in worker memory.
pub enum HistoryRecovery {
    /// Prepared and uploaded, not yet delivered.
    Prepared(Box<PreparedGroupHistoryShare>),
    /// The library's token for an upload, bundle or notice retry, and whether
    /// the bundle stage is already behind it.
    Retry {
        token: GroupHistoryRetryToken,
        notice: bool,
    },
}

impl std::fmt::Debug for HistoryRecovery {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Prepared(_) => "HistoryRecovery::Prepared(..)",
            Self::Retry { .. } => "HistoryRecovery::Retry(..)",
        })
    }
}

impl HistoryRecovery {
    /// A notice retry has already delivered the bundle, so the timer gate
    /// would misreport it as "recent messages were not shared".
    pub(super) fn notice_stage(&self) -> bool {
        match self {
            Self::Prepared(_) => false,
            Self::Retry { notice, .. } => *notice,
        }
    }
}

/// A recovery and when it was kept, for the Add members round it belongs to.
pub(super) struct TimedRecovery {
    pub recovery: HistoryRecovery,
    pub round: u64,
    pub at: Instant,
}

impl TimedRecovery {
    pub(super) fn new(recovery: HistoryRecovery, round: u64) -> Self {
        Self {
            recovery,
            round,
            at: Instant::now(),
        }
    }

    pub(super) fn alive(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) < RECOVERY_TTL
    }
}

/// Whether the group's current timer allows recent messages to be shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryTimer {
    Off,
    On,
}

/// Reads the timer from a metadata answer. No `<ephemeral>` node, or a zero
/// duration, means off.
pub(super) fn timer_state(expiration: Option<u32>) -> HistoryTimer {
    if expiration.is_some_and(|seconds| seconds > 0) {
        HistoryTimer::On
    } else {
        HistoryTimer::Off
    }
}

/// The result a timer answer settles on without contacting WhatsApp.
pub(super) fn timer_skip(timer: HistoryTimer) -> Option<HistoryResult> {
    match timer {
        HistoryTimer::Off => None,
        HistoryTimer::On => Some(Ok(HistoryShare::Skipped(HistorySkip::Ephemeral))),
    }
}

/// What a Try again does after checking the timer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TimerGate {
    /// The recovery can run.
    Proceed,
    /// Nothing was shared; the recovery is dropped.
    Stop(HistoryResult),
    /// The timer could not be checked; keep the recovery and offer again.
    Keep(HistoryResult),
}

pub(super) fn retry_timer_gate(
    notice_stage: bool,
    timer: Result<Option<u32>, Failure>,
) -> TimerGate {
    // A notice retry already delivered the bundle. The group's timer cannot
    // turn that into "recent messages were not shared".
    if notice_stage {
        return TimerGate::Proceed;
    }
    match timer {
        Ok(expiration) => match timer_skip(timer_state(expiration)) {
            Some(result) => TimerGate::Stop(result),
            None => TimerGate::Proceed,
        },
        Err(failure) => TimerGate::Keep(Err(lookup_failure(failure))),
    }
}

/// A metadata lookup that fails while trying a share again keeps the
/// recovery. Its failure must be one the result dialog offers to retry.
pub(super) fn lookup_failure(failure: Failure) -> Failure {
    match failure {
        Failure::Timeout => Failure::Timeout,
        Failure::RateLimited => Failure::RateLimited,
        _ => Failure::Offline,
    }
}

/// Asks WhatsApp for the group's current timer rather than trusting the
/// archive, which may predate a change made elsewhere.
pub(super) async fn fresh_timer(client: &Client, jid: &Jid) -> Result<Option<u32>, Failure> {
    client
        .groups()
        .fetch_metadata(jid)
        .await
        .map(|metadata| {
            metadata
                .ephemeral
                .as_ref()
                .and_then(|timer| timer.expiration)
        })
        .map_err(|error| super::group_admin::failure_of(&error))
}

/// The status a message is shared under. An incoming row is already at the
/// server; one of ours only counts once WhatsApp acknowledged it.
pub(super) fn history_status(message: &Message) -> Option<wa::web_message_info::Status> {
    use wa::web_message_info::Status;
    if !message.from_me {
        return Some(Status::SERVER_ACK);
    }
    match message.status {
        Delivery::Sent => Some(Status::SERVER_ACK),
        Delivery::Delivered => Some(Status::DELIVERY_ACK),
        Delivery::Read => Some(Status::READ),
        Delivery::Played => Some(Status::PLAYED),
        Delivery::None | Delivery::Pending | Delivery::Failed => None,
    }
}

/// Why a stored protobuf is not a plain text message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PayloadProblem {
    Decode,
    NotText,
}

/// The plain-text payload to share, with our phone's `device_sent_message`
/// wrapper peeled but no other wrapper touched.
pub(super) fn history_payload(raw: &[u8]) -> Result<wa::Message, PayloadProblem> {
    let outer = wa::Message::decode_from_slice(raw).map_err(|_| PayloadProblem::Decode)?;
    let payload = match outer.device_sent_message.as_option() {
        Some(wrapper) => {
            let mut inner = wrapper
                .message
                .as_option()
                .cloned()
                .ok_or(PayloadProblem::NotText)?;
            // The phone keeps the message secret on the wrapper; carry it to
            // the payload only when the payload does not already have one.
            if inner.message_context_info.as_option().is_none() {
                inner.message_context_info = outer.message_context_info.clone();
            }
            inner
        }
        None => outer,
    };
    if payload
        .conversation
        .as_deref()
        .is_none_or(|text| text.is_empty())
    {
        return Err(PayloadProblem::NotText);
    }
    let mut bare = payload.clone();
    bare.conversation = None;
    bare.message_context_info = MessageField::none();
    if !bare.encode_to_vec().is_empty() {
        return Err(PayloadProblem::NotText);
    }
    if let Some(context) = payload.message_context_info.as_option() {
        let mut allowed = context.clone();
        allowed.message_secret = None;
        allowed.reporting_token_version = None;
        if !allowed.encode_to_vec().is_empty() {
            return Err(PayloadProblem::NotText);
        }
    }
    Ok(payload)
}

/// The protocol record for one archived message, or none when it may not be
/// shared: an unacknowledged outgoing row, a bad timestamp, or a missing id.
pub(super) fn web_message_info(
    message: &Message,
    payload: wa::Message,
) -> Option<wa::WebMessageInfo> {
    if message.id.is_empty() || !message.known_to_phone() {
        return None;
    }
    let status = history_status(message)?;
    let timestamp = u64::try_from(message.timestamp)
        .ok()
        .filter(|timestamp| *timestamp > 0)?;
    let participant = (!message.from_me).then(|| message.sender.clone());
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(message.chat.clone());
    key.id = Some(message.id.clone());
    key.from_me = Some(message.from_me);
    key.participant = participant.clone();
    let mut info = wa::WebMessageInfo::default();
    info.key = MessageField::some(key);
    info.message = MessageField::some(payload);
    info.message_timestamp = Some(timestamp);
    info.status = Some(status);
    info.participant = participant;
    Some(info)
}

/// Projects the archive's candidates to the library's records. Decode and
/// projection failures are skipped and counted, never named.
pub(super) fn shareable_history(candidates: Vec<(Message, Vec<u8>)>) -> Vec<wa::WebMessageInfo> {
    let mut messages = Vec::new();
    let mut skipped = 0usize;
    for (message, raw) in candidates {
        if history_status(&message).is_none() {
            continue;
        }
        let Ok(payload) = history_payload(&raw) else {
            skipped += 1;
            continue;
        };
        match web_message_info(&message, payload) {
            Some(info) => messages.push(info),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        log::warn!("skipped {skipped} messages that could not be shared as text");
    }
    messages.truncate(HISTORY_COUNT_LIMIT);
    messages
}

fn skip_reason(reason: GroupHistorySkipReason) -> HistorySkip {
    match reason {
        GroupHistorySkipReason::NoOptedInSuccessfulRecipients => HistorySkip::NoRecipients,
        GroupHistorySkipReason::SenderNotAuthorized => HistorySkip::NotAllowed,
        GroupHistorySkipReason::UnsupportedGroup => HistorySkip::Unsupported,
        GroupHistorySkipReason::SharingDisabled => HistorySkip::Disabled,
        GroupHistorySkipReason::NoEligibleMessages => HistorySkip::NoMessages,
        GroupHistorySkipReason::AccountPropsUnavailable
        | GroupHistorySkipReason::GroupPropsUnavailable
        | GroupHistorySkipReason::InvalidProperties
        | GroupHistorySkipReason::GroupMetadataUnavailable => HistorySkip::Unavailable,
        _ => HistorySkip::Unavailable,
    }
}

/// The four notice-stage endings, kept apart so each wording is testable
/// without constructing a library retry token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoticeStage {
    NotSent,
    Retryable,
    Rejected,
    Indeterminate,
}

fn notice_problem(stage: NoticeStage) -> HistoryProblem {
    match stage {
        NoticeStage::NotSent => HistoryProblem::NoticeNotSent,
        NoticeStage::Retryable => HistoryProblem::NoticeRateLimited,
        NoticeStage::Rejected => HistoryProblem::NoticeRejected,
        NoticeStage::Indeterminate => HistoryProblem::NoticeUncertain,
    }
}

/// What the result dialog says about an outcome. The library separates the
/// member result from the history result; so does this.
pub(super) fn share_of(outcome: &GroupHistoryShareOutcome) -> HistoryShare {
    match outcome {
        GroupHistoryShareOutcome::NotRequested => HistoryShare::NotRequested,
        GroupHistoryShareOutcome::Shared { message_count, .. } => HistoryShare::Shared {
            messages: *message_count,
        },
        GroupHistoryShareOutcome::Skipped(reason) => HistoryShare::Skipped(skip_reason(*reason)),
        GroupHistoryShareOutcome::PreparationFailed { .. } => {
            HistoryShare::Failed(HistoryProblem::Unavailable)
        }
        GroupHistoryShareOutcome::UploadFailed { .. }
        | GroupHistoryShareOutcome::BundleNotSent { .. } => {
            HistoryShare::Failed(HistoryProblem::NotSent)
        }
        GroupHistoryShareOutcome::BundleRetryableRejection { .. } => {
            HistoryShare::Failed(HistoryProblem::RateLimited)
        }
        GroupHistoryShareOutcome::BundleRejected { .. } => {
            HistoryShare::Failed(HistoryProblem::Rejected)
        }
        GroupHistoryShareOutcome::BundleIndeterminate { .. }
        | GroupHistoryShareOutcome::BundlePartialFanout { .. } => {
            HistoryShare::Failed(HistoryProblem::Uncertain)
        }
        GroupHistoryShareOutcome::NoticeNotSent { .. } => {
            HistoryShare::Failed(notice_problem(NoticeStage::NotSent))
        }
        GroupHistoryShareOutcome::NoticeRetryableRejection { .. } => {
            HistoryShare::Failed(notice_problem(NoticeStage::Retryable))
        }
        GroupHistoryShareOutcome::NoticeRejected { .. } => {
            HistoryShare::Failed(notice_problem(NoticeStage::Rejected))
        }
        GroupHistoryShareOutcome::NoticeIndeterminate { .. } => {
            HistoryShare::Failed(notice_problem(NoticeStage::Indeterminate))
        }
        _ => HistoryShare::Failed(HistoryProblem::Unavailable),
    }
}

/// What a notice retry reports. The bundle is already shared, so a terminal
/// skip can never be written as "recent messages were not shared".
pub(super) fn share_of_notice_retry(outcome: &GroupHistoryShareOutcome) -> HistoryShare {
    match share_of(outcome) {
        HistoryShare::Shared { messages } => HistoryShare::Shared { messages },
        HistoryShare::Failed(
            problem @ (HistoryProblem::NoticeNotSent
            | HistoryProblem::NoticeUncertain
            | HistoryProblem::NoticeRateLimited
            | HistoryProblem::NoticeRejected
            | HistoryProblem::NoticeUnavailable),
        ) => HistoryShare::Failed(problem),
        _ => HistoryShare::Failed(HistoryProblem::NoticeUnavailable),
    }
}

/// The library's token for the exact stage that must be retried, if any.
pub(super) fn retry_token_of(outcome: &GroupHistoryShareOutcome) -> Option<GroupHistoryRetryToken> {
    match outcome {
        GroupHistoryShareOutcome::UploadFailed { retry, .. }
        | GroupHistoryShareOutcome::BundleNotSent { retry, .. }
        | GroupHistoryShareOutcome::BundleRetryableRejection { retry, .. }
        | GroupHistoryShareOutcome::BundleIndeterminate { retry, .. }
        | GroupHistoryShareOutcome::BundlePartialFanout { retry, .. }
        | GroupHistoryShareOutcome::NoticeNotSent { retry, .. }
        | GroupHistoryShareOutcome::NoticeRetryableRejection { retry, .. }
        | GroupHistoryShareOutcome::NoticeIndeterminate { retry, .. } => Some(retry.clone()),
        _ => None,
    }
}

/// Outcomes that cannot be resumed, whether or not a prepared share exists.
fn terminal(outcome: &GroupHistoryShareOutcome) -> bool {
    matches!(
        outcome,
        GroupHistoryShareOutcome::NotRequested
            | GroupHistoryShareOutcome::Shared { .. }
            | GroupHistoryShareOutcome::Skipped(_)
            | GroupHistoryShareOutcome::PreparationFailed { .. }
            | GroupHistoryShareOutcome::BundleRejected { .. }
            | GroupHistoryShareOutcome::NoticeRejected { .. }
    )
}

/// What kind of state a Try again needs, kept apart from the handle itself so
/// the decision can be tested without constructing a library token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecoveryKind {
    None,
    Prepared,
    Retry,
}

pub(super) fn recovery_kind(outcome: &GroupHistoryShareOutcome, prepared: bool) -> RecoveryKind {
    recovery_kind_flags(
        retry_token_of(outcome).is_some(),
        prepared,
        terminal(outcome),
    )
}

/// The decision without the handles, so every branch is testable.
fn recovery_kind_flags(has_token: bool, prepared: bool, terminal: bool) -> RecoveryKind {
    if has_token {
        RecoveryKind::Retry
    } else if prepared && !terminal {
        RecoveryKind::Prepared
    } else {
        RecoveryKind::None
    }
}

/// The state a retry resumes, or none when the share is settled. A token is
/// always preferred: a notice-stage failure must post its notice again, not
/// restart at the bundle.
pub(super) fn recovery_for(
    outcome: &GroupHistoryShareOutcome,
    prepared: Option<PreparedGroupHistoryShare>,
) -> Option<HistoryRecovery> {
    match recovery_kind(outcome, prepared.is_some()) {
        RecoveryKind::Prepared => {
            prepared.map(|prepared| HistoryRecovery::Prepared(Box::new(prepared)))
        }
        RecoveryKind::Retry => retry_token_of(outcome).map(|token| HistoryRecovery::Retry {
            token,
            notice: matches!(
                outcome,
                GroupHistoryShareOutcome::NoticeNotSent { .. }
                    | GroupHistoryShareOutcome::NoticeRetryableRejection { .. }
                    | GroupHistoryShareOutcome::NoticeIndeterminate { .. }
            ),
        }),
        RecoveryKind::None => None,
    }
}

/// The commands one finished add sends, in the window's required order: the
/// members it added, then the recovery the result dialog may use, then the
/// history result. The recovery command also releases the group's busy mark.
pub(super) fn finished(
    chat: &ChatId,
    round: u64,
    added: Result<Vec<MemberAnswer>, Failure>,
    history: Option<HistoryResult>,
    recovery: Option<HistoryRecovery>,
) -> Vec<Command> {
    let mut commands = vec![Command::GroupManaged {
        chat: chat.clone(),
        answer: GroupAnswer::Added {
            round,
            result: added,
        },
    }];
    commands.push(Command::GroupHistoryRecovery {
        chat: chat.clone(),
        round,
        recovery: recovery.map(Box::new),
    });
    if let Some(result) = history {
        commands.push(Command::GroupManaged {
            chat: chat.clone(),
            answer: GroupAnswer::History { round, result },
        });
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Content;

    const GROUP: &str = "120363000000000001@g.us";
    const ME: &str = "15550000000@s.whatsapp.net";
    const ADA: &str = "15550000001@s.whatsapp.net";

    fn row(id: &str, from_me: bool, status: Delivery, timestamp: i64) -> Message {
        Message {
            id: id.into(),
            chat: GROUP.into(),
            sender: if from_me { ME.into() } else { ADA.into() },
            sender_name: None,
            from_me,
            timestamp,
            content: Content::text("synthetic text"),
            status,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            channel_reactions: None,
            edited: false,
            history_order: None,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        }
    }

    fn text(text: &str) -> wa::Message {
        let mut proto = wa::Message::default();
        proto.conversation = Some(text.into());
        proto
    }

    #[test]
    fn status_reads_from_the_acknowledgement() {
        use wa::web_message_info::Status;
        assert_eq!(
            history_status(&row("in", false, Delivery::None, 100)),
            Some(Status::SERVER_ACK)
        );
        for (delivery, status) in [
            (Delivery::Sent, Status::SERVER_ACK),
            (Delivery::Delivered, Status::DELIVERY_ACK),
            (Delivery::Read, Status::READ),
            (Delivery::Played, Status::PLAYED),
            (Delivery::None, Status::SERVER_ACK),
        ] {
            let mut message = row("out", true, delivery, 100);
            if delivery == Delivery::None {
                message.status = Delivery::None;
                assert_eq!(history_status(&message), None, "unknown outgoing row");
            } else {
                assert_eq!(history_status(&message), Some(status));
            }
        }
        for delivery in [Delivery::Pending, Delivery::Failed] {
            assert_eq!(history_status(&row("out", true, delivery, 100)), None);
        }
    }

    #[test]
    fn payloads_are_plain_text_only_and_keep_the_wrappers_secret() {
        assert_eq!(
            history_payload(&text("hello").encode_to_vec()),
            Ok(text("hello"))
        );
        for forbidden in [
            {
                let mut proto = text("caption");
                proto.image_message = MessageField::some(Default::default());
                proto
            },
            {
                let mut proto = text("extended");
                proto.extended_text_message = MessageField::some(Default::default());
                proto
            },
            {
                let mut proto = text("quoted");
                proto.message_context_info = MessageField::some({
                    let mut context = wa::MessageContextInfo::default();
                    context.padding_bytes = Some(Vec::new());
                    context
                });
                proto
            },
            {
                let mut proto = wa::Message::default();
                proto.ephemeral_message = MessageField::some(Default::default());
                proto
            },
        ] {
            assert_eq!(
                history_payload(&forbidden.encode_to_vec()),
                Err(PayloadProblem::NotText),
                "{forbidden:?}"
            );
        }
        assert_eq!(
            history_payload(b"not a protobuf"),
            Err(PayloadProblem::Decode)
        );
    }

    /// Our phone wraps its own messages; the wrapper's secret must survive
    /// the peel, and wrappers other than `device_sent_message` never do.
    #[test]
    fn device_sent_messages_are_peeled_with_their_secret() {
        let inner = text("hello");
        let mut outer = wa::Message::default();
        outer.message_context_info = MessageField::some({
            let mut context = wa::MessageContextInfo::default();
            context.message_secret = Some(vec![7; 32]);
            context.reporting_token_version = Some(1);
            context
        });
        outer.device_sent_message = MessageField::some({
            let mut wrapper = wa::message::DeviceSentMessage::default();
            wrapper.destination_jid = Some(GROUP.into());
            wrapper.message = MessageField::some(inner.clone());
            wrapper
        });
        let payload = history_payload(&outer.encode_to_vec()).unwrap();
        assert_eq!(payload.conversation, inner.conversation);
        assert_eq!(
            payload
                .message_context_info
                .as_option()
                .and_then(|context| context.message_secret.clone()),
            Some(vec![7; 32])
        );
        // A payload that already says its own context keeps it.
        let mut own = inner;
        own.message_context_info = MessageField::some({
            let mut context = wa::MessageContextInfo::default();
            context.message_secret = Some(vec![9; 32]);
            context
        });
        if let Some(wrapper) = outer.device_sent_message.as_option_mut() {
            wrapper.message = MessageField::some(own);
        }
        let payload = history_payload(&outer.encode_to_vec()).unwrap();
        assert_eq!(
            payload
                .message_context_info
                .as_option()
                .and_then(|context| context.message_secret.clone()),
            Some(vec![9; 32])
        );
        // A view-once wrapper is not peeled.
        let mut once = wa::Message::default();
        once.view_once_message = MessageField::some(Default::default());
        assert_eq!(
            history_payload(&once.encode_to_vec()),
            Err(PayloadProblem::NotText)
        );
    }

    #[test]
    fn a_record_names_the_group_the_participant_and_the_timestamp() {
        let info = web_message_info(&row("in", false, Delivery::None, 100), text("hello")).unwrap();
        let key = info.key.as_option().unwrap();
        assert_eq!(key.remote_jid.as_deref(), Some(GROUP));
        assert_eq!(key.id.as_deref(), Some("in"));
        assert_eq!(key.from_me, Some(false));
        assert_eq!(key.participant.as_deref(), Some(ADA));
        assert_eq!(info.participant.as_deref(), Some(ADA));
        assert_eq!(info.message_timestamp, Some(100));
        assert_eq!(info.status, Some(wa::web_message_info::Status::SERVER_ACK));
        assert_eq!(
            info.message
                .as_option()
                .and_then(|message| message.conversation.as_deref()),
            Some("hello")
        );
        let own =
            web_message_info(&row("out", true, Delivery::Delivered, 101), text("hi")).unwrap();
        assert_eq!(own.key.as_option().unwrap().participant, None);
        assert_eq!(own.participant, None);
        assert_eq!(own.status, Some(wa::web_message_info::Status::DELIVERY_ACK));
        assert!(web_message_info(&row("out", true, Delivery::Pending, 101), text("hi")).is_none());
        assert!(web_message_info(&row("zero", false, Delivery::None, 0), text("hi")).is_none());
    }

    #[test]
    fn candidates_skip_what_cannot_be_shared_and_keep_the_newest_hundred() {
        let candidates = vec![
            (
                row("plain", false, Delivery::None, 100),
                text("hello").encode_to_vec(),
            ),
            (row("photo", false, Delivery::None, 99), {
                let mut proto = text("caption");
                proto.image_message = MessageField::some(Default::default());
                proto.encode_to_vec()
            }),
            (
                row("pending", true, Delivery::Pending, 98),
                text("x").encode_to_vec(),
            ),
            (row("broken", false, Delivery::None, 97), b"broken".to_vec()),
        ];
        let shared = shareable_history(candidates);
        assert_eq!(shared.len(), 1);
        assert_eq!(
            shared[0].key.as_option().and_then(|key| key.id.as_deref()),
            Some("plain")
        );
    }

    #[test]
    fn outcomes_read_as_the_result_dialogs_lines() {
        use whatsapp_rust::GroupHistoryShareOutcome;
        assert_eq!(
            share_of(&GroupHistoryShareOutcome::NotRequested),
            HistoryShare::NotRequested
        );
        assert_eq!(
            share_of(&GroupHistoryShareOutcome::Shared {
                bundle_message_id: "id".into(),
                notice_message_id: "notice".into(),
                message_count: 3,
            }),
            HistoryShare::Shared { messages: 3 }
        );
        assert_eq!(
            share_of(&GroupHistoryShareOutcome::Skipped(
                GroupHistorySkipReason::NoOptedInSuccessfulRecipients
            )),
            HistoryShare::Skipped(HistorySkip::NoRecipients)
        );
        assert_eq!(
            share_of(&GroupHistoryShareOutcome::Skipped(
                GroupHistorySkipReason::SharingDisabled
            )),
            HistoryShare::Skipped(HistorySkip::Disabled)
        );
        assert_eq!(
            share_of(&GroupHistoryShareOutcome::PreparationFailed { error: "x".into() }),
            HistoryShare::Failed(HistoryProblem::Unavailable)
        );
        assert_eq!(
            share_of(&GroupHistoryShareOutcome::BundleRejected {
                bundle_message_id: "id".into(),
                error: None,
                code: None,
            }),
            HistoryShare::Failed(HistoryProblem::Rejected)
        );
        assert_eq!(
            recovery_kind(&GroupHistoryShareOutcome::NotRequested, false),
            RecoveryKind::None
        );
        assert_eq!(
            recovery_kind(&GroupHistoryShareOutcome::NotRequested, true),
            RecoveryKind::None,
            "a terminal outcome keeps nothing to retry"
        );
        for terminal in [
            GroupHistoryShareOutcome::Shared {
                bundle_message_id: "id".into(),
                notice_message_id: "notice".into(),
                message_count: 2,
            },
            GroupHistoryShareOutcome::Skipped(GroupHistorySkipReason::NoEligibleMessages),
            GroupHistoryShareOutcome::PreparationFailed { error: "x".into() },
            GroupHistoryShareOutcome::NoticeRejected {
                bundle_message_id: "id".into(),
                notice_message_id: "notice".into(),
                error: None,
                code: None,
            },
        ] {
            assert_eq!(
                recovery_kind(&terminal, true),
                RecoveryKind::None,
                "{terminal:?}"
            );
        }
        assert_eq!(
            share_of(&GroupHistoryShareOutcome::NoticeRejected {
                bundle_message_id: "id".into(),
                notice_message_id: "notice".into(),
                error: None,
                code: None,
            }),
            HistoryShare::Failed(HistoryProblem::NoticeRejected),
            "a notice refusal is not a bundle failure"
        );
        assert_eq!(
            share_of_notice_retry(&GroupHistoryShareOutcome::Skipped(
                GroupHistorySkipReason::NoEligibleMessages
            )),
            HistoryShare::Failed(HistoryProblem::NoticeUnavailable),
            "a notice retry never says the shared messages were not shared"
        );
    }

    #[test]
    fn the_finished_add_puts_added_before_history_and_releases_busy() {
        let history = Some(Ok(HistoryShare::Skipped(HistorySkip::Ephemeral)));
        let commands = finished(&GROUP.into(), 7, Ok(Vec::new()), history, None);
        assert_eq!(commands.len(), 3);
        assert!(matches!(
            &commands[0],
            Command::GroupManaged {
                answer: GroupAnswer::Added {
                    round: 7,
                    result: Ok(_)
                },
                ..
            }
        ));
        assert!(matches!(
            &commands[1],
            Command::GroupHistoryRecovery {
                round: 7,
                recovery: None,
                ..
            }
        ));
        assert!(matches!(
            &commands[2],
            Command::GroupManaged {
                answer: GroupAnswer::History {
                    round: 7,
                    result: Ok(HistoryShare::Skipped(HistorySkip::Ephemeral))
                },
                ..
            }
        ));
        let without_history = finished(&GROUP.into(), 7, Ok(Vec::new()), None, None);
        assert_eq!(
            without_history.len(),
            2,
            "an add alone has no history answer"
        );
    }

    #[test]
    fn the_timer_check_reads_off_and_on_and_a_lookup_failure_keeps_the_recovery() {
        assert_eq!(timer_state(None), HistoryTimer::Off);
        assert_eq!(timer_state(Some(0)), HistoryTimer::Off);
        assert_eq!(timer_state(Some(86_400)), HistoryTimer::On);
        assert_eq!(timer_skip(HistoryTimer::Off), None);
        assert_eq!(
            timer_skip(HistoryTimer::On),
            Some(Ok(HistoryShare::Skipped(HistorySkip::Ephemeral))),
            "a known timer on shares nothing, retry included"
        );
        assert_eq!(
            retry_timer_gate(false, Err(Failure::Timeout)),
            TimerGate::Keep(Err(Failure::Timeout)),
            "a failed lookup keeps the recovery and offers Try again"
        );
        assert_eq!(
            retry_timer_gate(false, Err(Failure::Refused)),
            TimerGate::Keep(Err(Failure::Offline)),
            "even a lookup refusal is retryable here"
        );
        assert_eq!(
            retry_timer_gate(false, Ok(Some(86_400))),
            TimerGate::Stop(Ok(HistoryShare::Skipped(HistorySkip::Ephemeral)))
        );
        assert_eq!(
            retry_timer_gate(true, Ok(Some(86_400))),
            TimerGate::Proceed,
            "a notice retry never reports the bundle as not shared"
        );
        assert_eq!(retry_timer_gate(false, Ok(None)), TimerGate::Proceed);
    }

    #[test]
    fn notice_stage_failures_name_the_shared_messages_and_the_missing_notice() {
        for (stage, problem, retry) in [
            (NoticeStage::NotSent, HistoryProblem::NoticeNotSent, true),
            (
                NoticeStage::Retryable,
                HistoryProblem::NoticeRateLimited,
                true,
            ),
            (NoticeStage::Rejected, HistoryProblem::NoticeRejected, false),
            (
                NoticeStage::Indeterminate,
                HistoryProblem::NoticeUncertain,
                true,
            ),
        ] {
            assert_eq!(notice_problem(stage), problem);
            assert_eq!(problem.can_retry(), retry, "{stage:?}");
            assert!(
                problem
                    .message(crate::i18n::Locale::English)
                    .contains("shared"),
                "the wording says the messages went out: {problem:?}"
            );
        }
    }

    #[test]
    fn a_token_is_preferred_over_a_prepared_share_and_terminal_outcomes_keep_nothing() {
        assert_eq!(
            recovery_kind_flags(true, true, false),
            RecoveryKind::Retry,
            "a notice-stage token must resume at the notice"
        );
        assert_eq!(recovery_kind_flags(true, false, true), RecoveryKind::Retry);
        assert_eq!(
            recovery_kind_flags(false, true, false),
            RecoveryKind::Prepared
        );
        assert_eq!(
            recovery_kind_flags(false, true, true),
            RecoveryKind::None,
            "a settled outcome keeps no prepared recovery"
        );
        assert_eq!(recovery_kind_flags(false, false, false), RecoveryKind::None);
    }
}
