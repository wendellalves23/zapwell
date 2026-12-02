//! Creating a WhatsApp group from the New chat dialog: the dialog's own
//! state (who is picked, the name, the photo) and what can go wrong.
//!
//! The dialog draws from [`Draft`] and pushes `Action`s; `App` applies them
//! here, sends `Command::CreateGroup`, and opens the group once the worker
//! answers with `Event::GroupCreated`.
//!
//! The same draft, made with [`Draft::adding`], is the group info panel's
//! Add members dialog: choosing people, then deciding who receives recent
//! text messages, sent as `Command::AddGroupMembers` with both lists.

use std::path::PathBuf;

use crate::i18n::Locale;
use crate::model::{ChatId, GROUP_NAME_LIMIT};

/// Where the New chat dialog is while a group is being made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// Contacts have check boxes; the picked ones sit above as chips.
    #[default]
    Choosing,
    /// The group's name and, optionally, its photo.
    Naming,
    /// The people picked for an existing group, and who among them receives
    /// recent text messages.
    Sharing,
    /// What WhatsApp did with the add and the history share.
    Done,
}

/// A group being put together in the New chat dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub stage: Stage,
    /// The people picked, in the order they were picked.
    pub members: Vec<ChatId>,
    /// The picked people who are to receive recent text messages. Empty
    /// every time the dialog opens.
    pub sharing: Vec<ChatId>,
    /// The name being typed, the view's own field.
    pub name: String,
    /// The photo picked for the group, already cropped and encoded.
    pub picture: Option<PathBuf>,
    /// Whether the group was asked for and WhatsApp has not answered yet.
    pub creating: bool,
    /// The group people are being added to, in the Add members dialog.
    pub adding: Option<ChatId>,
    /// The round this dialog opened in. An answer from another round is not
    /// this dialog's and is ignored.
    pub round: u64,
    /// Who is already in that group, and so not offered.
    pub existing: Vec<ChatId>,
    /// What WhatsApp did with the Add members request.
    pub added: Option<crate::group_admin::Added>,
    /// What happened to the recent messages, once WhatsApp says.
    pub history: Option<crate::group_admin::HistoryShare>,
    /// Why the history command itself could not run, when it could not.
    pub history_error: Option<crate::group_admin::Failure>,
    /// The add or its history share is still running.
    pub history_pending: bool,
    /// Try again is running.
    pub retrying: bool,
}

/// What a step of the dialog leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The draft goes on.
    Stay,
    /// The dialog is the plain contact list again.
    Leave,
}

impl Draft {
    /// The Add members dialog for `chat`, whose `existing` members are not
    /// offered.
    pub fn adding(chat: ChatId, existing: Vec<ChatId>) -> Self {
        Self {
            adding: Some(chat),
            existing,
            ..Self::default()
        }
    }

    /// Whether `id` may be offered: anyone not already in the group.
    pub fn offers(&self, id: &str) -> bool {
        !self.existing.iter().any(|member| member == id)
    }

    /// Picks someone, or lets them go. Letting the last one go while
    /// choosing returns to the plain list, as unchecking everyone should;
    /// the Add members dialog has no plain list and stays.
    pub fn toggle(&mut self, id: &str) -> Step {
        if self.busy() || self.stage != Stage::Choosing || !self.offers(id) {
            return Step::Stay;
        }
        if let Some(index) = self.members.iter().position(|member| member == id) {
            self.members.remove(index);
            self.sharing.retain(|member| member != id);
            if self.members.is_empty() && self.adding.is_none() {
                return Step::Leave;
            }
        } else {
            self.members.push(id.to_owned());
        }
        Step::Stay
    }

    pub fn picked(&self, id: &str) -> bool {
        self.members.iter().any(|member| member == id)
    }

    /// Ticks or unticks one picked person for the recent messages. Nobody is
    /// ticked when the dialog opens.
    pub fn toggle_sharing(&mut self, id: &str) {
        if self.stage != Stage::Sharing || self.busy() || !self.picked(id) {
            return;
        }
        if let Some(index) = self.sharing.iter().position(|member| member == id) {
            self.sharing.remove(index);
        } else {
            self.sharing.push(id.to_owned());
        }
    }

    pub fn sharing(&self, id: &str) -> bool {
        self.sharing.iter().any(|member| member == id)
    }

    /// Whether an add, a prepare/deliver or a retry is still running. Nothing
    /// the reader may press moves while it is.
    pub fn busy(&self) -> bool {
        self.creating || self.history_pending || self.retrying
    }

    /// Next is offered once someone is picked. Adding has no naming step, but
    /// its choice leads to the sharing step.
    pub fn can_advance(&self) -> bool {
        self.stage == Stage::Choosing && !self.busy() && !self.members.is_empty()
    }

    /// Whether Add is offered in the sharing step of the Add members dialog.
    pub fn can_add(&self) -> bool {
        self.adding.is_some()
            && self.stage == Stage::Sharing
            && !self.busy()
            && !self.members.is_empty()
    }

    pub fn advance(&mut self) {
        if !self.can_advance() {
            return;
        }
        self.stage = if self.adding.is_some() {
            Stage::Sharing
        } else {
            Stage::Naming
        };
    }

    /// Back from naming returns to the choice, from sharing to the choice,
    /// from the result closes the dialog, and from the choice to the plain
    /// list. Nothing moves while WhatsApp is working.
    pub fn back(&mut self) -> Step {
        if self.busy() {
            return Step::Stay;
        }
        if self.adding.is_some() {
            return match self.stage {
                Stage::Sharing => {
                    self.stage = Stage::Choosing;
                    Step::Stay
                }
                Stage::Done | Stage::Choosing => Step::Leave,
                Stage::Naming => Step::Leave,
            };
        }
        match self.stage {
            Stage::Naming => {
                self.stage = Stage::Choosing;
                Step::Stay
            }
            Stage::Choosing => Step::Leave,
            Stage::Sharing | Stage::Done => Step::Stay,
        }
    }

    /// The history answer as the view shows it, or none while it runs or
    /// when nobody asked for it.
    pub fn history_result(&self) -> Option<crate::group_admin::HistoryResult> {
        if self.history_pending || self.retrying {
            return None;
        }
        match (&self.history, self.history_error) {
            (Some(share), _) => Some(Ok(share.clone())),
            (None, Some(failure)) => Some(Err(failure)),
            (None, None) => None,
        }
    }

    /// Whether the result dialog offers Try again.
    pub fn can_retry(&self) -> bool {
        self.adding.is_some()
            && self.stage == Stage::Done
            && !self.busy()
            && self
                .history_result()
                .is_some_and(|result| crate::group_admin::can_retry(&result))
    }

    /// The name as it is sent: trimmed.
    pub fn subject(&self) -> &str {
        self.name.trim()
    }

    /// Why the draft cannot be created yet, if anything stops it.
    pub fn problem(&self) -> Option<CreateFailure> {
        if self.members.is_empty() {
            Some(CreateFailure::NoMembers)
        } else if self.subject().is_empty() {
            Some(CreateFailure::NoName)
        } else if self.subject().chars().count() > GROUP_NAME_LIMIT {
            Some(CreateFailure::NameTooLong)
        } else {
            None
        }
    }

    /// Whether Create is offered.
    pub fn can_create(&self) -> bool {
        self.stage == Stage::Naming && !self.busy() && self.problem().is_none()
    }
}

/// Why a group was not created, in the terms the window explains it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateFailure {
    NoName,
    NameTooLong,
    NoMembers,
    /// There is no link to WhatsApp.
    Offline,
    /// WhatsApp did not answer in time; the group may still have been made.
    Timeout,
    /// WhatsApp refused this account (not authorized, forbidden).
    Refused,
    /// Too many groups made recently.
    RateLimited,
    /// WhatsApp rejected the request itself: the name or the members.
    NotAccepted,
    /// Anything else.
    Failed,
}

impl CreateFailure {
    /// A short name for the log, never anything about the group.
    pub fn kind(self) -> &'static str {
        match self {
            Self::NoName => "no name",
            Self::NameTooLong => "name too long",
            Self::NoMembers => "no members",
            Self::Offline => "offline",
            Self::Timeout => "timeout",
            Self::Refused => "refused",
            Self::RateLimited => "rate limited",
            Self::NotAccepted => "not accepted",
            Self::Failed => "failed",
        }
    }

    /// What the toast says. Literal calls, so xgettext extracts each.
    pub fn message(self, locale: Locale) -> String {
        use crate::i18n::gettext;
        match self {
            Self::NoName => gettext(locale, "Enter a name for the group.").into_owned(),
            Self::NameTooLong => {
                gettext(locale, "A group name can have at most {count} characters.")
                    .replace("{count}", &GROUP_NAME_LIMIT.to_string())
            }
            Self::NoMembers => {
                gettext(locale, "Choose at least one person for the group.").into_owned()
            }
            Self::Offline => gettext(locale, "Connect to WhatsApp to create a group.").into_owned(),
            Self::Timeout => gettext(
                locale,
                "WhatsApp did not answer in time. If the group does not appear shortly, try again.",
            )
            .into_owned(),
            Self::Refused => gettext(
                locale,
                "WhatsApp does not allow this account to create groups right now.",
            )
            .into_owned(),
            Self::RateLimited => gettext(
                locale,
                "You have created too many groups recently. Try again later.",
            )
            .into_owned(),
            Self::NotAccepted => gettext(
                locale,
                "WhatsApp did not accept this group's name or members.",
            )
            .into_owned(),
            Self::Failed => gettext(locale, "Could not create the group. Try again.").into_owned(),
        }
    }

    /// The failure an IQ error code stands for.
    pub fn from_code(code: u16) -> Self {
        match code {
            401 | 403 => Self::Refused,
            429 => Self::RateLimited,
            400 | 406 | 409 => Self::NotAccepted,
            408 | 504 => Self::Timeout,
            _ => Self::Failed,
        }
    }
}

/// A group WhatsApp created, as the window hears of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Created {
    pub chat: ChatId,
    /// The people picked whom WhatsApp did not add (their privacy settings
    /// allow only some to add them), by canonical chat id.
    pub unadded: Vec<ChatId>,
}

/// The people picked who are not among the group's members. `members` are
/// canonical ids, as the archive files them.
pub fn unadded(requested: &[ChatId], members: &[String]) -> Vec<ChatId> {
    requested
        .iter()
        .filter(|id| !members.contains(id))
        .cloned()
        .collect()
}

/// What the window says after creating a group some could not join.
pub fn unadded_message(locale: Locale, names: &[String]) -> String {
    crate::i18n::gettext(
        locale,
        "{names} could not be added to the group. Their privacy settings may not allow it.",
    )
    .replace("{names}", &names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(members: &[&str]) -> Draft {
        Draft {
            members: members.iter().map(|id| (*id).to_owned()).collect(),
            ..Draft::default()
        }
    }

    #[test]
    fn checking_and_unchecking_everyone_returns_to_the_plain_list() {
        let mut draft = Draft::default();
        assert!(!draft.can_advance(), "Next waits for someone");
        assert_eq!(draft.toggle("1@s.whatsapp.net"), Step::Stay);
        assert_eq!(draft.toggle("2@s.whatsapp.net"), Step::Stay);
        assert!(draft.picked("2@s.whatsapp.net"));
        assert!(draft.can_advance());
        assert_eq!(draft.toggle("1@s.whatsapp.net"), Step::Stay);
        assert_eq!(draft.members, ["2@s.whatsapp.net"]);
        assert_eq!(draft.toggle("2@s.whatsapp.net"), Step::Leave);
    }

    #[test]
    fn next_names_the_group_and_back_steps_out_one_stage_at_a_time() {
        let mut draft = draft(&["1@s.whatsapp.net"]);
        draft.advance();
        assert_eq!(draft.stage, Stage::Naming);
        assert!(!draft.can_create(), "a name is required");
        assert_eq!(draft.problem(), Some(CreateFailure::NoName));
        draft.name = "   ".into();
        assert!(!draft.can_create(), "a blank name is no name");
        draft.name = " Book club ".into();
        assert!(draft.can_create());
        assert_eq!(draft.subject(), "Book club");
        assert_eq!(draft.back(), Step::Stay);
        assert_eq!(draft.stage, Stage::Choosing);
        assert_eq!(draft.name, " Book club ", "the name is kept for Next");
        assert_eq!(draft.back(), Step::Leave);
    }

    #[test]
    fn the_name_follows_whatsapps_subject_limit_in_characters() {
        let mut draft = draft(&["1@s.whatsapp.net"]);
        draft.advance();
        draft.name = "é".repeat(GROUP_NAME_LIMIT);
        assert!(draft.can_create(), "counted in characters, not bytes");
        draft.name.push('é');
        assert_eq!(draft.problem(), Some(CreateFailure::NameTooLong));
        assert!(!draft.can_create());
    }

    #[test]
    fn nothing_moves_while_whatsapp_is_creating_the_group() {
        let mut draft = draft(&["1@s.whatsapp.net"]);
        draft.advance();
        draft.name = "Trip".into();
        draft.creating = true;
        assert!(!draft.can_create(), "Create is not offered twice");
        assert_eq!(draft.back(), Step::Stay);
        assert_eq!(draft.stage, Stage::Naming);
        assert_eq!(draft.toggle("1@s.whatsapp.net"), Step::Stay);
        assert_eq!(draft.members.len(), 1);
    }

    #[test]
    fn adding_offers_only_people_outside_the_group_and_walks_two_steps() {
        let mut draft = Draft::adding(
            "120363000000000001@g.us".into(),
            vec!["1@s.whatsapp.net".into()],
        );
        assert!(!draft.offers("1@s.whatsapp.net"), "already a member");
        assert_eq!(draft.toggle("1@s.whatsapp.net"), Step::Stay);
        assert!(draft.members.is_empty(), "and cannot be picked");
        assert!(!draft.can_add(), "Add waits for someone to share with");
        assert!(!draft.can_advance(), "Next waits for someone");
        assert_eq!(draft.toggle("2@s.whatsapp.net"), Step::Stay);
        assert!(draft.can_advance());
        assert!(!draft.can_add(), "the sharing step comes first");
        draft.advance();
        assert_eq!(draft.stage, Stage::Sharing);
        assert!(draft.can_add());
        assert!(!draft.sharing("2@s.whatsapp.net"), "nothing is ticked");
        draft.toggle_sharing("2@s.whatsapp.net");
        assert!(draft.sharing("2@s.whatsapp.net"));
        draft.toggle_sharing("2@s.whatsapp.net");
        assert!(!draft.sharing("2@s.whatsapp.net"));
        assert_eq!(draft.back(), Step::Stay, "Back returns to the choice");
        assert_eq!(draft.stage, Stage::Choosing);
        assert_eq!(draft.back(), Step::Leave, "Back then closes it");
    }

    #[test]
    fn consent_starts_empty_and_only_follows_picked_people() {
        let mut draft = Draft::adding("g@g.us".into(), Vec::new());
        draft.toggle("1@s.whatsapp.net");
        draft.toggle("2@s.whatsapp.net");
        draft.advance();
        assert!(draft.sharing.is_empty(), "every opening starts off");
        draft.toggle_sharing("3@s.whatsapp.net");
        assert!(draft.sharing.is_empty(), "nobody outside the pick");
        draft.toggle_sharing("2@s.whatsapp.net");
        assert_eq!(draft.sharing, ["2@s.whatsapp.net"]);
        assert_eq!(draft.back(), Step::Stay);
        assert_eq!(draft.toggle("2@s.whatsapp.net"), Step::Stay);
        assert!(
            draft.sharing.is_empty(),
            "letting someone go takes their consent with them"
        );
    }

    #[test]
    fn the_result_waits_and_then_offers_try_again_only_when_it_can_help() {
        use crate::group_admin::{HistoryProblem, HistoryShare};
        let mut draft = Draft::adding("g@g.us".into(), Vec::new());
        draft.toggle("1@s.whatsapp.net");
        draft.advance();
        draft.stage = Stage::Done;
        draft.history_pending = true;
        assert!(draft.history_result().is_none(), "still running");
        assert!(!draft.can_retry());
        draft.history_pending = false;
        draft.history = Some(HistoryShare::Failed(HistoryProblem::Uncertain));
        assert!(draft.can_retry(), "an uncertain share can be tried again");
        draft.retrying = true;
        assert!(!draft.can_retry(), "one retry at a time");
        assert!(!draft.can_add(), "and no second add");
        draft.retrying = false;
        draft.history = Some(HistoryShare::Failed(HistoryProblem::Rejected));
        assert!(!draft.can_retry(), "a refusal is final");
        draft.history = Some(HistoryShare::Failed(HistoryProblem::RetryExpired));
        assert!(!draft.can_retry(), "an expired try again is not offered");
        draft.history = Some(HistoryShare::Shared { messages: 3 });
        assert!(!draft.can_retry());
    }

    #[test]
    fn nothing_moves_while_the_add_or_its_history_runs() {
        let mut draft = Draft::adding("g@g.us".into(), Vec::new());
        draft.toggle("1@s.whatsapp.net");
        draft.advance();
        draft.creating = true;
        assert!(draft.busy());
        assert!(!draft.can_add());
        assert_eq!(draft.back(), Step::Stay);
        assert_eq!(draft.toggle("1@s.whatsapp.net"), Step::Stay);
        draft.creating = false;
        draft.history_pending = true;
        assert!(!draft.can_add());
        assert_eq!(draft.back(), Step::Stay);
        draft.history_pending = false;
        draft.stage = Stage::Done;
        draft.history = Some(crate::group_admin::HistoryShare::Shared { messages: 1 });
        assert_eq!(draft.back(), Step::Leave, "Done closes");
    }

    #[test]
    fn the_people_left_out_are_those_picked_and_not_listed() {
        let requested = vec!["1@s.whatsapp.net".to_owned(), "2@s.whatsapp.net".to_owned()];
        let members = vec![
            "me@s.whatsapp.net".to_owned(),
            "1@s.whatsapp.net".to_owned(),
        ];
        assert_eq!(unadded(&requested, &members), ["2@s.whatsapp.net"]);
        assert!(unadded(&requested[..1], &members).is_empty());
    }

    #[test]
    fn error_codes_read_as_plain_reasons() {
        assert_eq!(CreateFailure::from_code(403), CreateFailure::Refused);
        assert_eq!(CreateFailure::from_code(401), CreateFailure::Refused);
        assert_eq!(CreateFailure::from_code(429), CreateFailure::RateLimited);
        assert_eq!(CreateFailure::from_code(406), CreateFailure::NotAccepted);
        assert_eq!(CreateFailure::from_code(408), CreateFailure::Timeout);
        assert_eq!(CreateFailure::from_code(500), CreateFailure::Failed);
        let limit = CreateFailure::NameTooLong.message(Locale::English);
        assert!(limit.contains(&GROUP_NAME_LIMIT.to_string()), "{limit}");
        assert_eq!(
            unadded_message(Locale::English, &["Ada".into(), "Grace".into()]),
            "Ada, Grace could not be added to the group. Their privacy settings may not allow it."
        );
    }
}
