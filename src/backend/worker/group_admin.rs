//! Running a group from its info panel: the invite link, adding people, the
//! group's permissions, and making members admins or removing them.
//!
//! Each request goes to whatsapp-rust's `groups()` on a task of its own and
//! comes back as `Command::GroupManaged`; `group_managed` files what WhatsApp
//! accepted, never before, and bumps `settings_generation` so metadata asked
//! for earlier cannot undo it. A refusal re-asks the metadata, so the panel
//! stops offering what we may no longer do. The invite link is a secret:
//! it is never logged and never stored.

use super::*;
use crate::backend::{GroupAnswer, MemberAnswer};
use crate::group_admin::{
    Added, Failure, HistoryShare, HistorySkip, InviteLink, MemberChange, Permission, Refusal,
};
use crate::model::GroupSettings;
use whatsapp_rust::{
    GroupError, GroupMetadata, HistorySharePreparation, MemberAddMode, MemberLinkMode,
    MembershipApprovalMode, ParticipantChangeResponse,
};

impl Worker {
    /// The archived group, when it is one we are in.
    fn managed_group(&self, chat: &str) -> Option<Chat> {
        self.archive
            .chat(chat)
            .ok()
            .flatten()
            .filter(|row| row.is_group() && !row.left)
    }

    /// The client and the group's JID, or why the request cannot go out.
    fn group_link(&self, chat: &str) -> Result<(Arc<Client>, Jid), Failure> {
        let jid = Self::jid_of(chat).ok_or(Failure::Failed)?;
        let client = self.client.clone().ok_or(Failure::Offline)?;
        Ok((client, jid))
    }

    /// Asks WhatsApp for the group's invite link, or revokes it for a new
    /// one when `reset` (admins only).
    pub(super) fn group_invite_link(&mut self, chat: ChatId, reset: bool) {
        let allowed = self.managed_group(&chat).is_some_and(|row| {
            if reset {
                row.can_manage_group()
            } else {
                row.can_share_invite_link()
            }
        });
        let link = if allowed {
            self.group_link(&chat)
        } else {
            Err(Failure::Refused)
        };
        let (client, jid) = match link {
            Ok(link) => link,
            Err(failure) => {
                return self.group_managed(
                    chat,
                    GroupAnswer::Link {
                        reset,
                        result: Err(failure),
                    },
                );
            }
        };
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let result = match client.groups().get_invite_link(jid, reset).await {
                // Only WhatsApp's own links are taken; nothing else is shown.
                Ok(link) => InviteLink::new(link).ok_or(Failure::Failed),
                Err(error) => Err(failure_of(&error)),
            };
            let _ = commands.send(Command::GroupManaged {
                chat,
                answer: GroupAnswer::Link { reset, result },
            });
            waker.wake();
        });
    }

    /// Adds `members` to the group, and offers the recent text messages to the
    /// picked people in `history` who also opted in. Ourselves and anyone
    /// already in it are left out. `round` names the Add members dialog.
    pub(super) fn add_group_members(
        &mut self,
        chat: ChatId,
        members: Vec<ChatId>,
        history: Vec<ChatId>,
        round: u64,
    ) {
        if self.group_history_busy.contains_key(&chat) {
            self.emit(Event::GroupMembersAdded {
                chat,
                round,
                result: Err(Failure::Busy),
            });
            return;
        }
        // Every dialog is one step after the last, including the wrap from
        // the largest value to zero. Answers compare by equality; an older
        // round is answered with a failure and never becomes current.
        if let Some(current) = self.history_rounds.get(&chat)
            && *current != round.wrapping_sub(1)
        {
            self.emit(Event::GroupMembersAdded {
                chat,
                round,
                result: Err(Failure::Busy),
            });
            return;
        }
        self.history_rounds.insert(chat.clone(), round);
        // A new round supersedes any result the previous one left.
        self.history_recovery.remove(&chat);
        let Some(row) = self.managed_group(&chat).filter(Chat::can_add_members) else {
            return self.group_managed(
                chat,
                GroupAnswer::Added {
                    round,
                    result: Err(Failure::Refused),
                },
            );
        };
        let history_requested = !history.is_empty();
        let mut picked: Vec<ChatId> = Vec::new();
        for member in members {
            let member = self.canonical_id(&member);
            if !self.is_me(&member)
                && !row.participants.contains(&member)
                && !picked.contains(&member)
            {
                picked.push(member);
            }
        }
        let mut opted_in: Vec<ChatId> = Vec::new();
        for member in history {
            let member = self.canonical_id(&member);
            if picked.contains(&member) && !opted_in.contains(&member) {
                opted_in.push(member);
            }
        }
        let jids: Vec<Jid> = picked.iter().filter_map(|id| Self::jid_of(id)).collect();
        if jids.is_empty() {
            // Nothing to add, but the dialog still waits for the history
            // answer it asked for. Release it with nobody to tell.
            self.group_managed(
                chat.clone(),
                GroupAnswer::Added {
                    round,
                    result: Ok(Vec::new()),
                },
            );
            if history_requested {
                self.group_managed(
                    chat,
                    GroupAnswer::History {
                        round,
                        result: Ok(HistoryShare::Skipped(HistorySkip::NoRecipients)),
                    },
                );
            }
            return;
        }
        let recipient_jids: Vec<Jid> = opted_in.iter().filter_map(|id| Self::jid_of(id)).collect();
        let (client, jid) = match self.group_link(&chat) {
            Ok(link) => link,
            Err(failure) => {
                return self.group_managed(
                    chat,
                    GroupAnswer::Added {
                        round,
                        result: Err(failure),
                    },
                );
            }
        };
        let wants_history = !recipient_jids.is_empty();
        let messages = if wants_history {
            let now = crate::util::now();
            let candidates = self.archive.group_history_candidates(
                &chat,
                now.saturating_sub(group_history::HISTORY_WINDOW_SECS),
                now,
                group_history::HISTORY_SCAN_LIMIT,
            );
            match candidates {
                Ok(candidates) => group_history::shareable_history(candidates),
                Err(_) => {
                    log::warn!("could not read a group's recent messages");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        log::info!(
            "adding {} people to a group; {} opted in to history",
            jids.len(),
            recipient_jids.len()
        );
        self.emit(Event::GroupSaving {
            chat: chat.clone(),
            saving: true,
        });
        // A new add supersedes any result an older one left for Try again.
        self.group_history_busy.insert(chat.clone(), round);
        let lids = self.lid_to_pn.clone();
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            // The archive's timer can be stale; ask WhatsApp before sharing.
            let mut history_after = if history_requested && !wants_history {
                Some(Ok(HistoryShare::Skipped(HistorySkip::NoRecipients)))
            } else {
                None
            };
            if wants_history {
                match group_history::fresh_timer(&client, &jid).await {
                    Ok(expiration) => {
                        if let Some(skip) =
                            group_history::timer_skip(group_history::timer_state(expiration))
                        {
                            history_after = Some(skip);
                        }
                    }
                    // The timer could not be checked, so nothing is shared;
                    // the people are still added.
                    Err(_) => {
                        history_after = Some(Ok(HistoryShare::Skipped(HistorySkip::Unavailable)));
                    }
                }
            }
            if wants_history && history_after.is_none() {
                match client
                    .groups()
                    .prepare_group_history_share(jid, &jids, &recipient_jids, &messages)
                    .await
                {
                    Err(error) => {
                        let failure = failure_of(&error);
                        let finished =
                            group_history::finished(&chat, round, Err(failure), None, None);
                        for command in finished {
                            let _ = commands.send(command);
                        }
                        waker.wake();
                    }
                    Ok(HistorySharePreparation::Settled(result)) => {
                        let added = member_answers(&result.participants, &lids);
                        let history = Some(Ok(group_history::share_of(&result.history_share)));
                        let recovery = group_history::recovery_for(&result.history_share, None);
                        for command in
                            group_history::finished(&chat, round, Ok(added), history, recovery)
                        {
                            let _ = commands.send(command);
                        }
                        waker.wake();
                    }
                    Ok(HistorySharePreparation::Ready(prepared)) => {
                        let added = member_answers(&prepared.participants, &lids);
                        // The people reach the window before the share that
                        // may still take a moment, so the dialog can say who
                        // joined while it waits.
                        let _ = commands.send(Command::GroupManaged {
                            chat: chat.clone(),
                            answer: GroupAnswer::Added {
                                round,
                                result: Ok(added),
                            },
                        });
                        waker.wake();
                        let outcome = client
                            .groups()
                            .deliver_prepared_history_share(&prepared)
                            .await;
                        let recovery = group_history::recovery_for(&outcome, Some(prepared));
                        let _ = commands.send(Command::GroupHistoryRecovery {
                            chat: chat.clone(),
                            round,
                            recovery: recovery.map(Box::new),
                        });
                        let _ = commands.send(Command::GroupManaged {
                            chat,
                            answer: GroupAnswer::History {
                                round,
                                result: Ok(group_history::share_of(&outcome)),
                            },
                        });
                        waker.wake();
                    }
                    Ok(_) => {
                        // A preparation the library grows later: say the add
                        // failed rather than leave the dialog waiting, and
                        // release the group.
                        let finished = group_history::finished(
                            &chat,
                            round,
                            Err(Failure::Failed),
                            Some(Ok(HistoryShare::Failed(
                                crate::group_admin::HistoryProblem::Unavailable,
                            ))),
                            None,
                        );
                        for command in finished {
                            let _ = commands.send(command);
                        }
                        waker.wake();
                    }
                }
                return;
            }
            let result = client
                .groups()
                .add_participants(jid, &jids)
                .await
                .map(|answers| member_answers(&answers, &lids))
                .map_err(|error| failure_of(&error));
            let history = match (&result, history_after) {
                (Ok(_), Some(history)) => Some(history),
                _ => None,
            };
            for command in group_history::finished(&chat, round, result, history, None) {
                let _ = commands.send(command);
            }
            waker.wake();
        });
    }

    /// Tries the history share that did not finish, while its result dialog is
    /// still open. This never runs on reconnect.
    pub(super) fn retry_group_history(&mut self, chat: ChatId, round: u64) {
        if self
            .history_rounds
            .get(&chat)
            .is_some_and(|current| *current != round)
        {
            return;
        }
        self.history_rounds.entry(chat.clone()).or_insert(round);
        if self.group_history_busy.get(&chat) == Some(&round) {
            return self.emit(Event::GroupHistoryShared {
                chat,
                round,
                result: Err(Failure::Busy),
            });
        }
        if self.managed_group(&chat).is_none() {
            self.history_recovery.remove(&chat);
            return self.emit(Event::GroupHistoryShared {
                chat,
                round,
                result: Err(Failure::Refused),
            });
        }
        let Some(timed) = self
            .history_recovery
            .remove(&chat)
            .filter(|timed| timed.round == round && timed.alive(Instant::now()))
        else {
            return self.emit(Event::GroupHistoryShared {
                chat,
                round,
                result: Ok(HistoryShare::Failed(
                    crate::group_admin::HistoryProblem::RetryExpired,
                )),
            });
        };
        let Some(client) = self.client.clone() else {
            // Keep the recovery: Try again may follow a reconnect, but only
            // when the reader asks, never by itself.
            self.history_recovery.insert(chat.clone(), timed);
            return self.emit(Event::GroupHistoryShared {
                chat,
                round,
                result: Err(Failure::Offline),
            });
        };
        let Some(jid) = Self::jid_of(&chat) else {
            self.history_recovery.remove(&chat);
            return self.emit(Event::GroupHistoryShared {
                chat,
                round,
                result: Err(Failure::Failed),
            });
        };
        log::info!("retrying a group history share");
        self.group_history_busy.insert(chat.clone(), round);
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let notice = timed.recovery.notice_stage();
            let timer = if notice {
                Ok(None)
            } else {
                group_history::fresh_timer(&client, &jid).await
            };
            match group_history::retry_timer_gate(notice, timer) {
                group_history::TimerGate::Proceed => {}
                group_history::TimerGate::Stop(result) => {
                    let _ = commands.send(Command::GroupHistoryRecovery {
                        chat: chat.clone(),
                        round,
                        recovery: None,
                    });
                    let _ = commands.send(Command::GroupManaged {
                        chat,
                        answer: GroupAnswer::History { round, result },
                    });
                    waker.wake();
                    return;
                }
                group_history::TimerGate::Keep(result) => {
                    // Keep the recovery: the metadata lookup failed, not the
                    // share. The dialog offers Try again.
                    let _ = commands.send(Command::GroupHistoryRecovery {
                        chat: chat.clone(),
                        round,
                        recovery: Some(Box::new(timed.recovery)),
                    });
                    let _ = commands.send(Command::GroupManaged {
                        chat,
                        answer: GroupAnswer::History { round, result },
                    });
                    waker.wake();
                    return;
                }
            }
            let outcome = match timed.recovery {
                group_history::HistoryRecovery::Prepared(prepared) => {
                    client
                        .groups()
                        .deliver_prepared_history_share(&prepared)
                        .await
                }
                group_history::HistoryRecovery::Retry { token, .. } => {
                    client.groups().retry_group_history(&token).await
                }
            };
            let recovery = group_history::recovery_for(&outcome, None);
            let share = if notice {
                group_history::share_of_notice_retry(&outcome)
            } else {
                group_history::share_of(&outcome)
            };
            let _ = commands.send(Command::GroupHistoryRecovery {
                chat: chat.clone(),
                round,
                recovery: recovery.map(Box::new),
            });
            let _ = commands.send(Command::GroupManaged {
                chat,
                answer: GroupAnswer::History {
                    round,
                    result: Ok(share),
                },
            });
            waker.wake();
        });
    }

    /// Drops a result dialog's recovery once it closes.
    pub(super) fn forget_group_history(&mut self, chat: ChatId, round: u64) {
        if self
            .history_recovery
            .get(&chat)
            .is_some_and(|timed| timed.round == round)
        {
            self.history_recovery.remove(&chat);
        }
    }

    /// Keeps the recovery a finished task left, and releases the group's busy
    /// mark. A command from an older round changes nothing.
    pub(super) fn group_history_recovery(
        &mut self,
        chat: ChatId,
        round: u64,
        recovery: Option<Box<group_history::HistoryRecovery>>,
    ) {
        if self.history_rounds.get(&chat) != Some(&round) {
            return;
        }
        if self
            .group_history_busy
            .get(&chat)
            .is_some_and(|busy_round| *busy_round == round)
        {
            self.group_history_busy.remove(&chat);
        }
        match recovery {
            Some(recovery) => {
                self.history_recovery
                    .insert(chat, group_history::TimedRecovery::new(*recovery, round));
            }
            None => {
                if self
                    .history_recovery
                    .get(&chat)
                    .is_some_and(|timed| timed.round == round)
                {
                    self.history_recovery.remove(&chat);
                }
            }
        }
    }

    /// Forgets recoveries once their ten minutes are up, and busy marks from
    /// rounds that are no longer current. The current round's mark stays even
    /// if its task is slow, so a second add cannot slip in behind it.
    pub(super) fn prune_group_history(&mut self) {
        let now = Instant::now();
        self.history_recovery.retain(|_, timed| timed.alive(now));
        self.group_history_busy
            .retain(|chat, round| self.history_rounds.get(chat) == Some(round));
    }

    /// Changes one of the group's permissions, for its admins.
    pub(super) fn set_group_permission(
        &mut self,
        chat: ChatId,
        permission: Permission,
        members: bool,
    ) {
        let allowed = self
            .managed_group(&chat)
            .is_some_and(|row| row.can_manage_group());
        let link = if allowed {
            self.group_link(&chat)
        } else {
            Err(Failure::Refused)
        };
        let (client, jid) = match link {
            Ok(link) => link,
            Err(failure) => {
                return self.group_managed(
                    chat,
                    GroupAnswer::Permission {
                        permission,
                        members,
                        result: Err(failure),
                    },
                );
            }
        };
        log::info!("changing a group permission ({})", permission.kind());
        self.emit(Event::GroupSaving {
            chat: chat.clone(),
            saving: true,
        });
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let groups = client.groups();
            let result = match permission {
                Permission::EditInfo => groups.set_locked(jid, !members).await,
                Permission::SendMessages => groups.set_announce(jid, !members).await,
                Permission::AddMembers => groups.set_member_add_mode(jid, add_mode(members)).await,
                Permission::ApproveMembers => {
                    groups
                        .set_membership_approval(jid, approval_mode(members))
                        .await
                }
            }
            .map_err(|error| failure_of(&error));
            let _ = commands.send(Command::GroupManaged {
                chat,
                answer: GroupAnswer::Permission {
                    permission,
                    members,
                    result,
                },
            });
            waker.wake();
        });
    }

    /// Makes a member an admin, dismisses one, or removes them.
    pub(super) fn change_group_member(
        &mut self,
        chat: ChatId,
        member: ChatId,
        change: MemberChange,
    ) {
        let member = self.canonical_id(&member);
        let allowed = self.managed_group(&chat).is_some_and(|row| {
            row.can_manage_group()
                && !self.is_me(&member)
                && !row.is_group_creator(&member)
                && row.participants.contains(&member)
        });
        let link = if allowed {
            self.group_link(&chat)
        } else {
            Err(Failure::Refused)
        };
        let (client, jid, target) = match link.and_then(|(client, jid)| {
            Self::jid_of(&member)
                .map(|target| (client, jid, target))
                .ok_or(Failure::Failed)
        }) {
            Ok(link) => link,
            Err(failure) => {
                return self.group_managed(
                    chat,
                    GroupAnswer::Member {
                        member,
                        change,
                        result: Err(failure),
                    },
                );
            }
        };
        log::info!("changing a group member ({})", change.kind());
        self.emit(Event::GroupSaving {
            chat: chat.clone(),
            saving: true,
        });
        let lids = self.lid_to_pn.clone();
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let groups = client.groups();
            let targets = [target];
            let result = match change {
                MemberChange::Promote => groups.promote_participants(jid, &targets).await,
                MemberChange::Demote => groups.demote_participants(jid, &targets).await,
                MemberChange::Remove => groups.remove_participants(jid, &targets).await,
            }
            .map(|answers| member_answers(&answers, &lids))
            .map_err(|error| failure_of(&error));
            let _ = commands.send(Command::GroupManaged {
                chat,
                answer: GroupAnswer::Member {
                    member,
                    change,
                    result,
                },
            });
            waker.wake();
        });
    }

    /// Files what WhatsApp accepted and tells the window.
    pub(super) fn group_managed(&mut self, chat: ChatId, answer: GroupAnswer) {
        // The member and history answers name the round that asked for them;
        // a late answer from an earlier Add members dialog is not this one's.
        let round = match &answer {
            GroupAnswer::Added { round, .. } | GroupAnswer::History { round, .. } => Some(*round),
            _ => None,
        };
        if let Some(round) = round
            && self.history_rounds.get(&chat) != Some(&round)
        {
            return;
        }
        if !matches!(
            answer,
            GroupAnswer::Link { .. } | GroupAnswer::History { .. }
        ) {
            self.emit(Event::GroupSaving {
                chat: chat.clone(),
                saving: false,
            });
        }
        let refused = match &answer {
            GroupAnswer::Link { result, .. } => result.as_ref().err().copied(),
            GroupAnswer::Added { result, .. } => result.as_ref().err().copied(),
            GroupAnswer::Permission { result, .. } => result.as_ref().err().copied(),
            GroupAnswer::Member { result, .. } => result.as_ref().err().copied(),
            // A history failure already names itself in the result dialog;
            // it does not mean our rights changed.
            GroupAnswer::History { .. } => None,
        };
        if let Some(failure) = refused {
            log::warn!("a group change did not happen ({})", failure.kind());
            if failure == Failure::Refused {
                // Our rights changed without our knowing: learn them, so the
                // panel stops offering what WhatsApp refuses.
                self.request_group_info(&chat, true);
            }
        }
        match answer {
            GroupAnswer::Link { reset, result } => {
                self.emit(Event::GroupInviteLink {
                    chat,
                    reset,
                    result,
                });
            }
            GroupAnswer::Added { round, result } => {
                let result = result.map(|answers| self.members_added(&chat, answers));
                self.emit(Event::GroupMembersAdded {
                    chat,
                    round,
                    result,
                });
            }
            GroupAnswer::History { round, result } => {
                self.emit(Event::GroupHistoryShared {
                    chat,
                    round,
                    result,
                });
            }
            GroupAnswer::Permission {
                permission,
                members,
                result,
            } => {
                if result.is_ok() {
                    self.permission_set(&chat, permission, members);
                }
                self.emit(Event::GroupPermissionSaved {
                    chat,
                    permission,
                    result,
                });
            }
            GroupAnswer::Member {
                member,
                change,
                result,
            } => {
                let answered = result.is_ok();
                let result = result.and_then(|answers| {
                    // The answer names the one person asked about.
                    match answers.iter().find_map(|answer| answer.error.as_deref()) {
                        Some(code) => Err(code
                            .parse()
                            .map(Failure::from_code)
                            .unwrap_or(Failure::Failed)),
                        None => Ok(()),
                    }
                });
                match result {
                    Ok(()) => self.member_changed(&chat, &member, change),
                    // A refusal for the person, in an answer that came back.
                    Err(failure) if answered => {
                        log::warn!("a member change was refused ({})", failure.kind());
                        if failure == Failure::Refused {
                            self.request_group_info(&chat, true);
                        }
                    }
                    Err(_) => {}
                }
                self.emit(Event::GroupMemberChanged {
                    chat,
                    member,
                    change,
                    result,
                });
            }
        }
    }

    /// Files the people WhatsApp added and says who it would not add.
    fn members_added(&mut self, chat: &str, answers: Vec<MemberAnswer>) -> Added {
        let mut added = Vec::new();
        let mut refused = Vec::new();
        for answer in answers {
            match answer.error.as_deref() {
                // 409: already in the group, which is what was asked.
                None | Some("409") => added.push(answer.id),
                Some(code) => refused.push((answer.id, Refusal::from_code(code))),
            }
        }
        log::info!(
            "added {} people to a group; {} were refused",
            added.len(),
            refused.len()
        );
        if !added.is_empty()
            && let Some(row) = self.managed_group(chat)
        {
            let mut participants = row.participants;
            for id in &added {
                if !participants.contains(id) {
                    participants.push(id.clone());
                }
            }
            self.bump_settings(chat);
            let _ = self.archive.set_participants(chat, &participants);
            self.emit_chat(chat);
        }
        Added {
            chat: chat.to_owned(),
            added,
            refused,
        }
    }

    /// Files a permission WhatsApp accepted.
    fn permission_set(&mut self, chat: &str, permission: Permission, members: bool) {
        let Some(row) = self.managed_group(chat) else {
            return;
        };
        self.bump_settings(chat);
        if permission == Permission::EditInfo {
            let _ = self.archive.set_info_locked(chat, !members);
        } else {
            let mut settings = row.group_settings.unwrap_or_default();
            match permission {
                Permission::SendMessages => settings.announce = !members,
                Permission::AddMembers => settings.members_add = members,
                Permission::ApproveMembers => settings.approval = members,
                Permission::EditInfo => {}
            }
            let _ = self.archive.set_group_settings(chat, &settings);
        }
        self.emit_chat(chat);
    }

    /// Files a member change WhatsApp accepted.
    fn member_changed(&mut self, chat: &str, member: &str, change: MemberChange) {
        let Some(row) = self.managed_group(chat) else {
            return;
        };
        self.bump_settings(chat);
        let mut settings = row.group_settings.unwrap_or_default();
        match change {
            MemberChange::Promote => {
                if !settings.admins.iter().any(|id| id == member) {
                    settings.admins.push(member.to_owned());
                }
            }
            MemberChange::Demote => settings.admins.retain(|id| id != member),
            MemberChange::Remove => {
                settings.admins.retain(|id| id != member);
                let participants: Vec<String> = row
                    .participants
                    .into_iter()
                    .filter(|id| id != member)
                    .collect();
                let _ = self.archive.set_participants(chat, &participants);
            }
        }
        let _ = self.archive.set_group_settings(chat, &settings);
        self.emit_chat(chat);
    }

    fn bump_settings(&mut self, chat: &str) {
        *self.settings_generation.entry(chat.to_owned()).or_default() += 1;
    }
}

/// A group's permissions and admins from its metadata, members under
/// canonical chat ids. Only an explicit "all members" lets members add
/// people or share the link: WhatsApp's default is admins only.
pub(super) fn settings_of(
    metadata: &GroupMetadata,
    lids: &HashMap<String, String>,
) -> GroupSettings {
    let mut settings = GroupSettings {
        announce: metadata.is_announcement,
        members_add: metadata.member_add_mode == Some(MemberAddMode::AllMemberAdd),
        approval: metadata.membership_approval,
        members_share_link: metadata.member_link_mode == Some(MemberLinkMode::AllMemberLink),
        ..GroupSettings::default()
    };
    for participant in &metadata.participants {
        if !participant.is_admin() {
            continue;
        }
        let id = participant
            .phone_number
            .as_ref()
            .map(|jid| new_group::canonical_jid(jid, lids))
            .unwrap_or_else(|| new_group::canonical_jid(&participant.jid, lids));
        if participant.is_super_admin() {
            settings.super_admins.push(id.clone());
        }
        settings.admins.push(id);
    }
    settings
}

/// WhatsApp's per-person answers, under canonical chat ids.
fn member_answers(
    answers: &[ParticipantChangeResponse],
    lids: &HashMap<String, String>,
) -> Vec<MemberAnswer> {
    answers
        .iter()
        .map(|answer| {
            member_answer(
                &answer.jid,
                answer.phone_number.as_ref(),
                answer.error.clone(),
                lids,
            )
        })
        .collect()
}

/// One person's answer, under their phone number when it is known.
fn member_answer(
    jid: &Jid,
    phone: Option<&Jid>,
    error: Option<String>,
    lids: &HashMap<String, String>,
) -> MemberAnswer {
    MemberAnswer {
        id: phone
            .map(|jid| new_group::canonical_jid(jid, lids))
            .unwrap_or_else(|| new_group::canonical_jid(jid, lids)),
        error,
    }
}

fn add_mode(members: bool) -> MemberAddMode {
    if members {
        MemberAddMode::AllMemberAdd
    } else {
        MemberAddMode::AdminAdd
    }
}

fn approval_mode(on: bool) -> MembershipApprovalMode {
    if on {
        MembershipApprovalMode::On
    } else {
        MembershipApprovalMode::Off
    }
}

/// What a failed group request comes to, in the window's terms.
pub(super) fn failure_of(error: &GroupError) -> Failure {
    use whatsapp_rust::IqError;
    match error {
        GroupError::Iq(IqError::Timeout) => Failure::Timeout,
        GroupError::Iq(
            IqError::NotConnected
            | IqError::Disconnected(_)
            | IqError::Socket(_)
            | IqError::ClientState(_)
            | IqError::InternalChannelClosed,
        ) => Failure::Offline,
        GroupError::Iq(IqError::ServerError { code, .. }) => Failure::from_code(*code),
        _ => Failure::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::{GroupParticipant, ParticipantType};

    const GROUP: &str = "120363000000000001@g.us";
    const ME: &str = "15550000000@s.whatsapp.net";
    const ADA: &str = "15550000001@s.whatsapp.net";
    const GRACE: &str = "15550000002@s.whatsapp.net";

    /// A worker with a group we are in, as an admin or not.
    fn group_worker(admin: bool) -> (Worker, std::sync::mpsc::Receiver<Event>) {
        let (mut worker, events, _commands, _wa) = super::super::receipt_tests::worker();
        worker.me_pn = Some(ME.into());
        worker.archive.ensure_chat(GROUP, "Club").unwrap();
        worker
            .archive
            .set_group_info(GROUP, Some("Club"), &[ME.into(), ADA.into()], false)
            .unwrap();
        worker.archive.set_group_rights(GROUP, true, admin).unwrap();
        worker
            .archive
            .set_group_settings(
                GROUP,
                &GroupSettings {
                    admins: vec![ME.into()],
                    ..GroupSettings::default()
                },
            )
            .unwrap();
        (worker, events)
    }

    fn row(worker: &Worker) -> Chat {
        worker.archive.chat(GROUP).unwrap().unwrap()
    }

    fn answer(id: &str, error: Option<&str>) -> MemberAnswer {
        MemberAnswer {
            id: id.into(),
            error: error.map(str::to_owned),
        }
    }

    #[test]
    fn metadata_reads_as_permissions_and_admins() {
        let lids = HashMap::from([("900".to_owned(), "15550000003".to_owned())]);
        let mut metadata = GroupMetadata::new(GROUP.parse().unwrap());
        metadata.is_announcement = true;
        metadata.membership_approval = true;
        metadata.member_add_mode = Some(MemberAddMode::AllMemberAdd);
        metadata.member_link_mode = Some(MemberLinkMode::AdminLink);
        let mut creator = GroupParticipant::new("900@lid".parse().unwrap());
        creator.participant_type = ParticipantType::SuperAdmin;
        let mut admin = GroupParticipant::new("200@lid".parse().unwrap());
        admin.phone_number = Some(ADA.parse().unwrap());
        admin.participant_type = ParticipantType::Admin;
        let member = GroupParticipant::new(GRACE.parse().unwrap());
        metadata.participants = vec![creator, admin, member];
        let settings = settings_of(&metadata, &lids);
        assert_eq!(
            settings,
            GroupSettings {
                announce: true,
                members_add: true,
                approval: true,
                members_share_link: false,
                admins: vec!["15550000003@s.whatsapp.net".into(), ADA.into()],
                super_admins: vec!["15550000003@s.whatsapp.net".into()],
            }
        );
        // Unsaid modes are WhatsApp's default: admins only.
        let bare = settings_of(&GroupMetadata::new(GROUP.parse().unwrap()), &lids);
        assert!(!bare.members_add && !bare.members_share_link);
    }

    #[test]
    fn modes_and_errors_translate_to_the_library_and_back() {
        use whatsapp_rust::IqError;
        assert_eq!(add_mode(true), MemberAddMode::AllMemberAdd);
        assert_eq!(add_mode(false), MemberAddMode::AdminAdd);
        assert_eq!(approval_mode(true), MembershipApprovalMode::On);
        assert_eq!(approval_mode(false), MembershipApprovalMode::Off);
        assert_eq!(
            failure_of(&GroupError::Iq(IqError::Timeout)),
            Failure::Timeout
        );
        assert_eq!(
            failure_of(&GroupError::Iq(IqError::NotConnected)),
            Failure::Offline
        );
        assert_eq!(
            failure_of(&GroupError::InvalidRequest("x".into())),
            Failure::Failed
        );
        let lids = HashMap::from([("200".to_owned(), "15550000001".to_owned())]);
        let lid: Jid = "200@lid".parse().unwrap();
        assert_eq!(
            member_answer(&lid, None, Some("403".into()), &lids),
            answer(ADA, Some("403")),
            "a privacy id is filed under its number"
        );
        let grace: Jid = GRACE.parse().unwrap();
        assert_eq!(
            member_answer(&lid, Some(&grace), None, &HashMap::new()),
            answer(GRACE, None)
        );
    }

    /// Nothing reaches WhatsApp unless the group lets us, and without the
    /// link the window hears so at once.
    #[tokio::test]
    async fn requests_are_gated_by_our_rights_and_the_link() {
        let (mut worker, events) = group_worker(false);
        worker
            .handle_command(Command::GroupInviteLink {
                chat: GROUP.into(),
                reset: false,
            })
            .await;
        worker
            .handle_command(Command::AddGroupMembers {
                chat: GROUP.into(),
                members: vec![GRACE.into()],
                history: Vec::new(),
                round: 1,
            })
            .await;
        worker
            .handle_command(Command::SetGroupPermission {
                chat: GROUP.into(),
                permission: Permission::SendMessages,
                members: false,
            })
            .await;
        worker
            .handle_command(Command::ChangeGroupMember {
                chat: GROUP.into(),
                member: ADA.into(),
                change: MemberChange::Remove,
            })
            .await;
        let refused: Vec<_> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::GroupInviteLink { result, .. } => Some(result.err()),
                Event::GroupMembersAdded { result, .. } => Some(result.err()),
                Event::GroupPermissionSaved { result, .. } => Some(result.err()),
                Event::GroupMemberChanged { result, .. } => Some(result.err()),
                _ => None,
            })
            .collect();
        assert_eq!(refused, [Some(Failure::Refused); 4], "a member may do none");
        assert!(
            worker.group_info_queue.contains(&GROUP.to_owned()),
            "a refusal relearns our rights"
        );

        // An admin is allowed, but there is no link to WhatsApp here.
        let (mut worker, events) = group_worker(true);
        worker
            .handle_command(Command::GroupInviteLink {
                chat: GROUP.into(),
                reset: true,
            })
            .await;
        worker
            .handle_command(Command::ChangeGroupMember {
                chat: GROUP.into(),
                member: ME.into(),
                change: MemberChange::Demote,
            })
            .await;
        let answers: Vec<_> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::GroupInviteLink { result, .. } => Some(result.err()),
                Event::GroupMemberChanged { result, .. } => Some(result.err()),
                _ => None,
            })
            .collect();
        assert_eq!(
            answers,
            [Some(Failure::Offline), Some(Failure::Refused)],
            "offline, and never a change to ourselves"
        );
    }

    #[tokio::test]
    async fn added_people_are_filed_and_the_refused_named_by_reason() {
        let (mut worker, events) = group_worker(true);
        let tom = "15550000003@s.whatsapp.net";
        worker.history_rounds.insert(GROUP.to_owned(), 1);
        worker
            .handle_command(Command::GroupManaged {
                chat: GROUP.into(),
                answer: GroupAnswer::Added {
                    round: 1,
                    result: Ok(vec![
                        answer(GRACE, None),
                        answer(tom, Some("403")),
                        answer(ADA, Some("409")),
                    ]),
                },
            })
            .await;
        assert_eq!(row(&worker).participants, [ME, ADA, GRACE]);
        let added = events.try_iter().find_map(|event| match event {
            Event::GroupMembersAdded { result, .. } => Some(result),
            _ => None,
        });
        assert_eq!(
            added,
            Some(Ok(Added {
                chat: GROUP.into(),
                added: vec![GRACE.into(), ADA.into()],
                refused: vec![(tom.into(), Refusal::Privacy)],
            }))
        );
    }

    /// An accepted permission is filed, and metadata asked for before it
    /// cannot bring the old one back.
    #[tokio::test]
    async fn an_accepted_permission_outlives_older_metadata() {
        let (mut worker, _events) = group_worker(true);
        let before = worker.settings_generation.get(GROUP).copied().unwrap_or(0);
        for (permission, members) in [
            (Permission::EditInfo, true),
            (Permission::SendMessages, false),
            (Permission::AddMembers, true),
            (Permission::ApproveMembers, true),
        ] {
            worker
                .handle_command(Command::GroupManaged {
                    chat: GROUP.into(),
                    answer: GroupAnswer::Permission {
                        permission,
                        members,
                        result: Ok(()),
                    },
                })
                .await;
        }
        let filed = row(&worker);
        assert_eq!(filed.info_locked, Some(false));
        let settings = filed.group_settings.unwrap();
        assert!(settings.announce && settings.members_add && settings.approval);

        worker.request_group_info(GROUP, true);
        let generation = worker
            .group_info_generation
            .get(GROUP)
            .copied()
            .unwrap_or(0);
        worker
            .handle_command(Command::GroupInfo {
                chat: GROUP.into(),
                request_generation: generation,
                name: Some("Club".into()),
                description: String::new(),
                description_generation: 0,
                participants: vec![ME.into()],
                read_only: false,
                ephemeral_expiration: None,
                ephemeral_setting_timestamp: None,
                leave_generation: 0,
                info_locked: true,
                admin: true,
                subject_generation: 0,
                settings: GroupSettings::default(),
                settings_generation: before,
                community_parent: None,
                community_role: crate::model::CommunityRole::Standalone,
            })
            .await;
        let filed = row(&worker);
        assert_eq!(
            filed.info_locked,
            Some(false),
            "the older snapshot is ignored"
        );
        assert!(filed.group_settings.unwrap().announce);
        assert_eq!(filed.participants, [ME, ADA], "and so are its members");
    }

    #[tokio::test]
    async fn accepted_member_changes_move_admins_and_members() {
        let (mut worker, events) = group_worker(true);
        for change in [
            MemberChange::Promote,
            MemberChange::Demote,
            MemberChange::Promote,
        ] {
            worker
                .handle_command(Command::GroupManaged {
                    chat: GROUP.into(),
                    answer: GroupAnswer::Member {
                        member: ADA.into(),
                        change,
                        result: Ok(vec![answer(ADA, None)]),
                    },
                })
                .await;
        }
        assert!(row(&worker).is_group_admin(ADA));
        worker
            .handle_command(Command::GroupManaged {
                chat: GROUP.into(),
                answer: GroupAnswer::Member {
                    member: ADA.into(),
                    change: MemberChange::Remove,
                    result: Ok(vec![answer(ADA, None)]),
                },
            })
            .await;
        let filed = row(&worker);
        assert_eq!(filed.participants, [ME]);
        assert!(!filed.is_group_admin(ADA));
        events.try_iter().for_each(drop);

        // A per-person refusal is a failure, and nothing is filed.
        worker
            .handle_command(Command::GroupManaged {
                chat: GROUP.into(),
                answer: GroupAnswer::Member {
                    member: ME.into(),
                    change: MemberChange::Demote,
                    result: Ok(vec![answer(ME, Some("403"))]),
                },
            })
            .await;
        assert!(row(&worker).is_group_admin(ME));
        let changed = events.try_iter().find_map(|event| match event {
            Event::GroupMemberChanged { result, .. } => Some(result),
            _ => None,
        });
        assert_eq!(changed, Some(Err(Failure::Refused)));
    }

    #[tokio::test]
    async fn users_are_added_before_the_history_answer_is_filed() {
        let (mut worker, events) = group_worker(true);
        worker.history_rounds.insert(GROUP.to_owned(), 1);
        let before = worker.settings_generation.get(GROUP).copied().unwrap_or(0);
        for answer in [
            GroupAnswer::Added {
                round: 1,
                result: Ok(vec![answer(GRACE, None), answer(ADA, Some("409"))]),
            },
            GroupAnswer::History {
                round: 1,
                result: Ok(crate::group_admin::HistoryShare::Shared { messages: 2 }),
            },
        ] {
            worker
                .handle_command(Command::GroupManaged {
                    chat: GROUP.into(),
                    answer,
                })
                .await;
        }
        let filed: Vec<_> = events.try_iter().collect();
        let added_at = filed
            .iter()
            .position(|event| matches!(event, Event::GroupMembersAdded { .. }));
        let history_at = filed
            .iter()
            .position(|event| matches!(event, Event::GroupHistoryShared { .. }));
        assert!(
            added_at.is_some() && added_at < history_at,
            "the people reach the window before the history: {filed:?}"
        );
        assert_eq!(
            worker.settings_generation.get(GROUP).copied().unwrap_or(0),
            before + 1,
            "the accepted add invalidates older metadata"
        );
        assert_eq!(
            row(&worker).participants,
            [ME, ADA, GRACE],
            "409 means already in, which is a success for the people list"
        );
        assert!(
            filed.iter().any(|event| matches!(
                event,
                Event::GroupMembersAdded { result: Ok(added), .. }
                    if added.added == [GRACE, ADA]
            )),
            "and is reported as added"
        );
    }

    /// A second add, or a retry, never runs behind the first: the busy mark
    /// answers at once without reaching WhatsApp.
    #[tokio::test]
    async fn a_busy_group_refuses_another_add_or_retry() {
        let (mut worker, events) = group_worker(true);
        worker.history_rounds.insert(GROUP.to_owned(), 1);
        worker.group_history_busy.insert(GROUP.to_owned(), 1);
        worker
            .handle_command(Command::AddGroupMembers {
                chat: GROUP.into(),
                members: vec![GRACE.into()],
                history: vec![GRACE.into()],
                round: 2,
            })
            .await;
        worker
            .handle_command(Command::RetryGroupHistory {
                chat: GROUP.into(),
                round: 1,
            })
            .await;
        let answers: Vec<_> = events.try_iter().collect();
        assert!(answers.iter().any(|event| matches!(
            event,
            Event::GroupMembersAdded {
                round: 2,
                result: Err(Failure::Busy),
                ..
            }
        )));
        assert!(answers.iter().any(|event| matches!(
            event,
            Event::GroupHistoryShared {
                round: 1,
                result: Err(Failure::Busy),
                ..
            }
        )));
        assert_eq!(row(&worker).participants, [ME, ADA], "nothing was sent");
        assert_eq!(
            worker.history_rounds.get(GROUP),
            Some(&1),
            "a refused add does not adopt the newer round"
        );
    }

    /// The task's one recovery command releases the group, but only for the
    /// round the busy mark belongs to.
    #[tokio::test]
    async fn a_finished_task_releases_only_its_own_round() {
        let (mut worker, _events) = group_worker(true);
        worker.history_rounds.insert(GROUP.to_owned(), 2);
        worker.group_history_busy.insert(GROUP.to_owned(), 2);
        worker
            .handle_command(Command::GroupHistoryRecovery {
                chat: GROUP.into(),
                round: 1,
                recovery: None,
            })
            .await;
        assert!(
            worker.group_history_busy.contains_key(GROUP),
            "an old round cannot free the new one"
        );
        worker
            .handle_command(Command::GroupHistoryRecovery {
                chat: GROUP.into(),
                round: 2,
                recovery: None,
            })
            .await;
        assert!(!worker.group_history_busy.contains_key(GROUP));
        assert!(!worker.history_recovery.contains_key(GROUP));
    }

    /// A history list whose people were all filtered out still answers the
    /// dialog, so it cannot stay busy forever.
    #[tokio::test]
    async fn a_filtered_history_list_still_answers() {
        let (mut worker, events) = group_worker(true);
        worker
            .handle_command(Command::AddGroupMembers {
                chat: GROUP.into(),
                members: vec![ADA.into()],
                history: vec![ADA.into()],
                round: 9,
            })
            .await;
        let filed: Vec<_> = events.try_iter().collect();
        assert!(filed.iter().any(|event| matches!(
            event,
            Event::GroupMembersAdded {
                round: 9,
                result: Ok(added),
                ..
            } if added.added.is_empty()
        )));
        assert!(filed.iter().any(|event| matches!(
            event,
            Event::GroupHistoryShared {
                round: 9,
                result: Ok(crate::group_admin::HistoryShare::Skipped(
                    crate::group_admin::HistorySkip::NoRecipients
                )),
                ..
            }
        )));
    }

    /// The round sequence may wrap; a new round after the last is different,
    /// not older, and must still be answered.
    #[tokio::test]
    async fn a_wrapped_round_is_a_new_round() {
        let (mut worker, events) = group_worker(true);
        worker.history_rounds.insert(GROUP.to_owned(), u64::MAX);
        worker
            .handle_command(Command::AddGroupMembers {
                chat: GROUP.into(),
                members: vec![ADA.into()],
                history: vec![ADA.into()],
                round: 0,
            })
            .await;
        assert_eq!(worker.history_rounds.get(GROUP), Some(&0));
        let filed: Vec<_> = events.try_iter().collect();
        assert!(
            filed
                .iter()
                .any(|event| matches!(event, Event::GroupMembersAdded { round: 0, .. }))
        );
        assert!(
            filed
                .iter()
                .any(|event| matches!(event, Event::GroupHistoryShared { round: 0, .. }))
        );
    }

    /// A late answer from an older Add members round reaches nothing.
    #[tokio::test]
    async fn an_older_rounds_answer_is_dropped() {
        let (mut worker, events) = group_worker(true);
        worker.history_rounds.insert(GROUP.to_owned(), 2);
        for answer in [
            GroupAnswer::Added {
                round: 1,
                result: Ok(vec![answer(GRACE, None)]),
            },
            GroupAnswer::History {
                round: 1,
                result: Ok(crate::group_admin::HistoryShare::Shared { messages: 1 }),
            },
        ] {
            worker
                .handle_command(Command::GroupManaged {
                    chat: GROUP.into(),
                    answer,
                })
                .await;
        }
        assert!(
            events.try_iter().next().is_none(),
            "nothing from round 1 reaches the window"
        );
        assert_eq!(row(&worker).participants, [ME, ADA], "nor the archive");
        worker
            .handle_command(Command::RetryGroupHistory {
                chat: GROUP.into(),
                round: 1,
            })
            .await;
        assert!(
            events.try_iter().next().is_none(),
            "an old round cannot deliver a share meant for the new one"
        );
        worker
            .handle_command(Command::AddGroupMembers {
                chat: GROUP.into(),
                members: vec![ADA.into()],
                history: Vec::new(),
                round: 1,
            })
            .await;
        assert!(
            events.try_iter().any(|event| matches!(
                event,
                Event::GroupMembersAdded {
                    round: 1,
                    result: Err(Failure::Busy),
                    ..
                }
            )),
            "an old add is answered with a failure"
        );
        assert_eq!(worker.history_rounds.get(GROUP), Some(&2));
    }

    /// Without a recovery, Try again says it expired and offers no retry;
    /// Forget clears whatever a result dialog left.
    #[tokio::test]
    async fn try_again_without_recovery_expires_and_forget_clears_it() {
        let (mut worker, events) = group_worker(true);
        worker.history_rounds.insert(GROUP.to_owned(), 3);
        worker
            .handle_command(Command::ForgetGroupHistory {
                chat: GROUP.into(),
                round: 3,
            })
            .await;
        worker
            .handle_command(Command::RetryGroupHistory {
                chat: GROUP.into(),
                round: 3,
            })
            .await;
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::GroupHistoryShared {
                round: 3,
                result: Ok(crate::group_admin::HistoryShare::Failed(
                    crate::group_admin::HistoryProblem::RetryExpired
                )),
                ..
            }
        )));

        // A busy mark from a round that is no longer current is forgotten on
        // the tick; the current round's mark is not.
        worker.group_history_busy.insert(GROUP.to_owned(), 2);
        worker.prune_group_history();
        assert!(!worker.group_history_busy.contains_key(GROUP));
        worker.group_history_busy.insert(GROUP.to_owned(), 3);
        worker.prune_group_history();
        assert!(worker.group_history_busy.contains_key(GROUP));
    }

    #[tokio::test]
    async fn the_invite_link_reaches_the_window_unlogged() {
        let (mut worker, events) = group_worker(true);
        let link = InviteLink::new("https://chat.whatsapp.com/Demo123".into()).unwrap();
        worker
            .handle_command(Command::GroupManaged {
                chat: GROUP.into(),
                answer: GroupAnswer::Link {
                    reset: true,
                    result: Ok(link.clone()),
                },
            })
            .await;
        let event = events
            .try_iter()
            .find(|event| matches!(event, Event::GroupInviteLink { .. }))
            .expect("the link is sent on");
        assert!(!format!("{event:?}").contains("Demo123"));
        assert!(matches!(
            event,
            Event::GroupInviteLink { reset: true, result: Ok(got), .. } if got == link
        ));
    }
}
