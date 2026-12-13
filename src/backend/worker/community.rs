//! A group's place in a WhatsApp community, read from its metadata.
//!
//! The library normalizes the wire flags once, in `GroupMetadata::hierarchy`,
//! where an explicit linked parent wins over a bare parent marker. This module
//! only translates that answer into the archive's two values: the parent's
//! canonical id, for a subgroup, and a [`CommunityRole`]. A group outside a
//! community is standalone; both enums are non-exhaustive, so a role a later
//! library version adds reads as standalone rather than guessed at.

use crate::model::CommunityRole;
use whatsapp_rust::{GroupHierarchy, GroupMetadata, SubgroupKind};

/// The parent's id as the protocol names it, and the group's role. The
/// worker canonicalizes the id before filing it.
pub(super) fn of(metadata: &GroupMetadata) -> (Option<String>, CommunityRole) {
    match metadata.hierarchy() {
        GroupHierarchy::Community => (None, CommunityRole::Parent),
        GroupHierarchy::Subgroup { parent, kind } => {
            let role = match kind {
                SubgroupKind::Announcement => CommunityRole::Announcements,
                SubgroupKind::General => CommunityRole::General,
                _ => CommunityRole::Subgroup,
            };
            (Some(parent.to_non_ad_string()), role)
        }
        _ => (None, CommunityRole::Standalone),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::Jid;

    const GROUP: &str = "120363000000000001@g.us";
    const PARENT: &str = "120363000000000002@g.us";

    fn metadata() -> GroupMetadata {
        GroupMetadata::new(GROUP.parse::<Jid>().expect("group jid"))
    }

    #[test]
    fn a_community_parent_holds_its_subgroups() {
        let mut metadata = metadata();
        metadata.is_parent_group = true;
        assert_eq!(of(&metadata), (None, CommunityRole::Parent));
    }

    #[test]
    fn a_linked_parent_alone_names_a_regular_subgroup() {
        let mut metadata = metadata();
        metadata.parent_group_jid = Some(PARENT.parse::<Jid>().expect("parent jid"));
        assert_eq!(
            of(&metadata),
            (Some(PARENT.into()), CommunityRole::Subgroup)
        );
    }

    #[test]
    fn the_default_subgroup_is_the_announcement_group() {
        let mut metadata = metadata();
        metadata.parent_group_jid = Some(PARENT.parse::<Jid>().expect("parent jid"));
        metadata.is_default_sub_group = true;
        assert_eq!(
            of(&metadata),
            (Some(PARENT.into()), CommunityRole::Announcements)
        );
    }

    #[test]
    fn the_general_chat_is_its_own_role() {
        let mut metadata = metadata();
        metadata.parent_group_jid = Some(PARENT.parse::<Jid>().expect("parent jid"));
        metadata.is_general_chat = true;
        assert_eq!(of(&metadata), (Some(PARENT.into()), CommunityRole::General));
    }

    /// Both flags arrive together on a subgroup, and the library names the
    /// subgroup: the linked parent wins over the bare parent marker.
    #[test]
    fn a_linked_parent_wins_over_the_parent_marker() {
        let mut metadata = metadata();
        metadata.is_parent_group = true;
        metadata.parent_group_jid = Some(PARENT.parse::<Jid>().expect("parent jid"));
        assert_eq!(
            of(&metadata),
            (Some(PARENT.into()), CommunityRole::Subgroup)
        );
    }

    #[test]
    fn a_plain_group_stands_alone() {
        assert_eq!(of(&metadata()), (None, CommunityRole::Standalone));
    }
}
