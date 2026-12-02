use std::collections::HashSet;

use zerovc_core::types::{Channel, Guild, Role};

// Permission bit flags (aligned with client/src/types/index.ts and backend).
pub const ADMINISTRATOR: u64 = 1 << 0;
pub const MANAGE_GUILD: u64 = 1 << 1;
pub const MANAGE_ROLES: u64 = 1 << 2;
pub const MANAGE_CHANNELS: u64 = 1 << 3;
pub const KICK_MEMBERS: u64 = 1 << 4;
pub const BAN_MEMBERS: u64 = 1 << 5;
pub const MUTE_MEMBERS: u64 = 1 << 6;
pub const SEND_MESSAGES: u64 = 1 << 7;
pub const MANAGE_MESSAGES: u64 = 1 << 8;
pub const ATTACH_FILES: u64 = 1 << 9;
pub const CONNECT_VOICE: u64 = 1 << 10;
pub const SPEAK_VOICE: u64 = 1 << 11;
pub const MUTE_VOICE: u64 = 1 << 12;
pub const DEAFEN_VOICE: u64 = 1 << 13;
pub const VIEW_CHANNEL: u64 = 1 << 14;
pub const STREAM_VOICE: u64 = 1 << 15;
pub const CREATE_INSTANT_INVITE: u64 = 1 << 16;
pub const SEND_TTS: u64 = 1 << 17;
pub const MOVE_MEMBERS: u64 = 1 << 18;
pub const USE_COMMANDS: u64 = 1 << 19;

fn is_owner(guild: &Guild, user_id: &str) -> bool {
    !guild.owner_id.is_empty() && guild.owner_id.eq_ignore_ascii_case(user_id)
}

fn everyone_role(guild: &Guild) -> Option<&Role> {
    guild.roles.iter().find(|r| r.name == "@everyone")
}

/// Resolves the unique non-`@everyone` roles assigned to `user_id` in `guild`,
/// preferring live role definitions from `guild.roles` when available.
fn member_custom_roles<'a>(guild: &'a Guild, user_id: &str) -> Vec<&'a Role> {
    let Some(member) = guild
        .members
        .iter()
        .find(|m| m.id.eq_ignore_ascii_case(user_id))
    else {
        return Vec::new();
    };
    let Some(raw_roles) = member.roles.as_deref() else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut resolved = Vec::new();
    for role in raw_roles {
        if role.id.is_empty() || !seen.insert(role.id.as_str()) {
            continue;
        }
        let live = guild
            .roles
            .iter()
            .find(|gr| gr.id == role.id)
            .unwrap_or(role);
        if live.name == "@everyone" {
            continue;
        }
        resolved.push(live);
    }
    resolved
}

/// Parses a `#RRGGBB` / `RRGGBB` role color string, ignoring unset (`#000000`)
/// and default gray (`#99aab5`).
pub fn parse_role_color(raw: &str) -> Option<u32> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let val = u32::from_str_radix(hex, 16).ok()?;
    if val == 0 || val == 0x99aab5 {
        return None;
    }
    Some(val)
}

/// Returns the user's highest-ranking custom role in `guild`.
/// ZeroVC role hierarchy is ascending by `position` (smaller `position` = higher rank).
pub fn highest_role<'a>(guild: &'a Guild, user_id: &str) -> Option<&'a Role> {
    member_custom_roles(guild, user_id)
        .into_iter()
        .min_by_key(|r| r.position)
}

/// Returns the color of the highest-ranking role (ascending `position`) that has a valid color.
pub fn highest_role_color(guild: &Guild, user_id: &str) -> Option<u32> {
    let mut roles = member_custom_roles(guild, user_id);
    roles.sort_by_key(|r| r.position);
    roles.into_iter().find_map(|r| parse_role_color(&r.color))
}

/// Sorts roles in-place by ascending hierarchy (`position` ASC: smaller = higher rank).
pub fn sort_roles_by_hierarchy(roles: &mut [Role]) {
    roles.sort_by(|a, b| a.position.cmp(&b.position));
}

/// Returns the combined guild-level permission bitmask for `user_id`.
/// The guild owner always receives `u64::MAX`.
pub fn guild_permissions(guild: &Guild, user_id: &str) -> u64 {
    if is_owner(guild, user_id) {
        return u64::MAX;
    }

    let mut perms = everyone_role(guild)
        .map(|r| r.permissions.max(0) as u64)
        .unwrap_or(0);

    for role in member_custom_roles(guild, user_id) {
        perms |= role.permissions.max(0) as u64;
    }

    perms
}

/// Returns whether `actor_id` can edit `target_role` in `guild`.
/// The owner can always edit; otherwise `actor` needs `ADMINISTRATOR` or `MANAGE_ROLES`
/// and a strictly higher hierarchy (`actor_highest_pos < target_role.position`).
pub fn can_edit_role(guild: &Guild, actor_id: &str, target_role: &Role) -> bool {
    if is_owner(guild, actor_id) {
        return true;
    }

    let perms = guild_permissions(guild, actor_id);
    if (perms & (ADMINISTRATOR | MANAGE_ROLES)) == 0 {
        return false;
    }

    let Some(actor_highest) = highest_role(guild, actor_id) else {
        return false;
    };
    actor_highest.position < target_role.position
}

/// Returns whether `actor_id` can moderate `target_id` with `required_bit` in `guild`.
/// Never allows moderating oneself or the guild owner. The owner can always moderate others.
/// Otherwise `actor` needs `required_bit` or `ADMINISTRATOR` and `actor_highest_pos < target_highest_pos`.
pub fn can_moderate_member(
    guild: &Guild,
    actor_id: &str,
    target_id: &str,
    required_bit: u64,
) -> bool {
    if actor_id.eq_ignore_ascii_case(target_id) || is_owner(guild, target_id) {
        return false;
    }
    if is_owner(guild, actor_id) {
        return true;
    }

    let perms = guild_permissions(guild, actor_id);
    if (perms & ADMINISTRATOR) == 0 && (perms & required_bit) == 0 {
        return false;
    }

    let Some(actor_highest) = highest_role(guild, actor_id) else {
        return false;
    };
    let target_pos = highest_role(guild, target_id)
        .map(|r| r.position)
        .unwrap_or(i32::MAX);

    actor_highest.position < target_pos
}

/// Evaluates effective permissions for `user_id` in `channel`.
/// Applies: server base -> category overwrites (`channel.category_id`) -> channel overwrites.
/// Within each level: `@everyone` -> user roles -> member; `deny` overrides `allow` at the same level.
pub fn channel_permissions(guild: &Guild, channel: &Channel, user_id: &str) -> u64 {
    if is_owner(guild, user_id) {
        return u64::MAX;
    }

    let base_perms = guild_permissions(guild, user_id);
    if (base_perms & ADMINISTRATOR) != 0 {
        return u64::MAX;
    }

    let user_roles = member_custom_roles(guild, user_id);
    let mut perms = base_perms;

    if channel.is_private == Some(true) {
        let has_private_access = channel
            .role_ids
            .as_deref()
            .is_some_and(|allowed| {
                user_roles
                    .iter()
                    .any(|ur| allowed.iter().any(|id| id == &ur.id))
            });
        if has_private_access {
            perms |= VIEW_CHANNEL;
        } else {
            perms &= !VIEW_CHANNEL;
        }
    }

    let everyone_id = everyone_role(guild).map(|r| r.id.as_str());

    let apply_overwrites = |target_ch: &Channel, mut current: u64| -> u64 {
        let Some(overwrites) = target_ch.permission_overwrites.as_deref() else {
            return current;
        };
        if overwrites.is_empty() {
            return current;
        }

        // 1. @everyone overwrite (deny overrides allow at the same level).
        if let Some(ev_id) = everyone_id {
            if let Some(ow) = overwrites.iter().find(|o| o.role_id == ev_id) {
                current |= ow.allow.max(0) as u64;
                current &= !(ow.deny.max(0) as u64);
            }
        }

        // 2. User custom roles combined (deny overrides allow at the same level).
        let mut role_allow: u64 = 0;
        let mut role_deny: u64 = 0;
        for role in &user_roles {
            if let Some(ow) = overwrites.iter().find(|o| o.role_id == role.id) {
                role_allow |= ow.allow.max(0) as u64;
                role_deny |= ow.deny.max(0) as u64;
            }
        }
        current |= role_allow;
        current &= !role_deny;

        // 3. Direct member overwrite (deny overrides allow at the same level).
        let mut member_allow: u64 = 0;
        let mut member_deny: u64 = 0;
        for ow in overwrites
            .iter()
            .filter(|o| o.role_id.eq_ignore_ascii_case(user_id))
        {
            member_allow |= ow.allow.max(0) as u64;
            member_deny |= ow.deny.max(0) as u64;
        }
        current |= member_allow;
        current &= !member_deny;

        current
    };

    if let Some(cat_id) = channel.category_id.as_deref() {
        if let Some(category_ch) = guild.channels.iter().find(|c| c.id == cat_id) {
            perms = apply_overwrites(category_ch, perms);
        }
    }

    apply_overwrites(channel, perms)
}

pub fn can_view_channel(guild: &Guild, channel: &Channel, user_id: &str) -> bool {
    (channel_permissions(guild, channel, user_id) & VIEW_CHANNEL) != 0
}

pub fn can_manage_messages(guild: &Guild, channel: &Channel, user_id: &str) -> bool {
    (channel_permissions(guild, channel, user_id) & MANAGE_MESSAGES) != 0
}

pub fn can_manage_channels(guild: &Guild, user_id: &str) -> bool {
    let perms = guild_permissions(guild, user_id);
    (perms & (ADMINISTRATOR | MANAGE_CHANNELS)) != 0
}

pub fn can_manage_guild(guild: &Guild, user_id: &str) -> bool {
    let perms = guild_permissions(guild, user_id);
    (perms & (ADMINISTRATOR | MANAGE_GUILD)) != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerovc_core::types::{ChannelPermissionOverwrite, ChannelType, User};

    fn make_role(id: &str, name: &str, position: i32, permissions: u64, color: &str) -> Role {
        Role {
            id: id.to_string(),
            guild_id: "g1".to_string(),
            name: name.to_string(),
            color: color.to_string(),
            position,
            permissions: permissions as i64,
            ..Default::default()
        }
    }

    fn make_user(id: &str, roles: Vec<Role>) -> User {
        User {
            id: id.to_string(),
            username: id.to_string(),
            roles: Some(roles),
            ..Default::default()
        }
    }

    fn sample_guild() -> Guild {
        let everyone = make_role("r_ev", "@everyone", 99, VIEW_CHANNEL | SEND_MESSAGES, "");
        let head_admin = make_role("r_head", "Head Admin", 1, MANAGE_ROLES | KICK_MEMBERS, "#ff0000");
        let mod_role = make_role("r_mod", "Mod", 2, MANAGE_ROLES | KICK_MEMBERS | MANAGE_MESSAGES, "#00ff00");
        let helper = make_role("r_helper", "Helper", 5, MANAGE_MESSAGES, "#0000ff");

        Guild {
            id: "g1".to_string(),
            name: "ZeroVC".to_string(),
            owner_id: "owner1".to_string(),
            roles: vec![everyone, head_admin.clone(), mod_role.clone(), helper.clone()],
            members: vec![
                make_user("owner1", vec![]),
                make_user("head1", vec![head_admin, helper.clone()]),
                make_user("mod1", vec![mod_role.clone()]),
                make_user("mod2", vec![mod_role]),
                make_user("helper1", vec![helper]),
                make_user("plain1", vec![]),
            ],
            channels: vec![],
            ..Default::default()
        }
    }

    #[test]
    fn hierarchy_is_ascending_by_position() {
        let guild = sample_guild();
        // head1 has position 1 and 5 -> highest role is position 1
        let top = highest_role(&guild, "head1").expect("head1 should have a role");
        assert_eq!(top.id, "r_head");
        assert_eq!(top.position, 1);
        assert_eq!(highest_role_color(&guild, "head1"), Some(0xff0000));

        let mut roles = guild.roles.clone();
        roles.reverse();
        sort_roles_by_hierarchy(&mut roles);
        let positions: Vec<i32> = roles.iter().map(|r| r.position).collect();
        assert_eq!(positions, vec![1, 2, 5, 99]);
    }

    #[test]
    fn can_edit_role_respects_owner_and_ascending_hierarchy() {
        let guild = sample_guild();
        let head_role = &guild.roles[1]; // pos 1
        let mod_role = &guild.roles[2]; // pos 2
        let helper_role = &guild.roles[3]; // pos 5

        // Owner can edit any role
        assert!(can_edit_role(&guild, "owner1", head_role));
        // Head (pos 1) can edit Mod (pos 2) and Helper (pos 5), but not itself (pos 1)
        assert!(!can_edit_role(&guild, "head1", head_role));
        assert!(can_edit_role(&guild, "head1", mod_role));
        assert!(can_edit_role(&guild, "head1", helper_role));
        // Mod (pos 2) cannot edit Head (pos 1) or Mod (pos 2), can edit Helper (pos 5)
        assert!(!can_edit_role(&guild, "mod1", head_role));
        assert!(!can_edit_role(&guild, "mod1", mod_role));
        assert!(can_edit_role(&guild, "mod1", helper_role));
        // Helper lacks MANAGE_ROLES
        assert!(!can_edit_role(&guild, "helper1", helper_role));
    }

    #[test]
    fn can_moderate_member_enforces_hierarchy_and_protects_self_and_owner() {
        let guild = sample_guild();

        // Nobody can moderate self or owner
        assert!(!can_moderate_member(&guild, "owner1", "owner1", KICK_MEMBERS));
        assert!(!can_moderate_member(&guild, "head1", "owner1", KICK_MEMBERS));
        assert!(!can_moderate_member(&guild, "head1", "head1", KICK_MEMBERS));

        // Owner can moderate anyone else
        assert!(can_moderate_member(&guild, "owner1", "head1", KICK_MEMBERS));

        // Head (pos 1) can kick Mod (pos 2) and plain member (no custom role)
        assert!(can_moderate_member(&guild, "head1", "mod1", KICK_MEMBERS));
        assert!(can_moderate_member(&guild, "head1", "plain1", KICK_MEMBERS));

        // Equal rank (pos 2 vs pos 2) cannot moderate each other
        assert!(!can_moderate_member(&guild, "mod1", "mod2", KICK_MEMBERS));

        // Mod (pos 2) cannot moderate Head (pos 1)
        assert!(!can_moderate_member(&guild, "mod1", "head1", KICK_MEMBERS));

        // Mod lacks BAN_MEMBERS
        assert!(!can_moderate_member(&guild, "mod1", "helper1", BAN_MEMBERS));
    }

    #[test]
    fn channel_permissions_precedence_channel_over_category_over_guild() {
        let mut guild = sample_guild();

        let category = Channel {
            id: "cat1".to_string(),
            guild_id: "g1".to_string(),
            name: "Cat".to_string(),
            channel_type: ChannelType::Category,
            permission_overwrites: Some(vec![
                // Category denies SEND_MESSAGES for @everyone, allows MANAGE_MESSAGES for @everyone
                ChannelPermissionOverwrite {
                    channel_id: "cat1".to_string(),
                    role_id: "r_ev".to_string(),
                    allow: MANAGE_MESSAGES as i64,
                    deny: SEND_MESSAGES as i64,
                },
            ]),
            ..Default::default()
        };

        let channel = Channel {
            id: "ch1".to_string(),
            guild_id: "g1".to_string(),
            name: "general".to_string(),
            channel_type: ChannelType::Text,
            category_id: Some("cat1".to_string()),
            permission_overwrites: Some(vec![
                // Channel re-allows SEND_MESSAGES for @everyone, but denies MANAGE_MESSAGES for helper role
                ChannelPermissionOverwrite {
                    channel_id: "ch1".to_string(),
                    role_id: "r_ev".to_string(),
                    allow: SEND_MESSAGES as i64,
                    deny: 0,
                },
                ChannelPermissionOverwrite {
                    channel_id: "ch1".to_string(),
                    role_id: "r_helper".to_string(),
                    allow: MANAGE_MESSAGES as i64,
                    deny: MANAGE_MESSAGES as i64, // deny overrides allow at same level
                },
            ]),
            ..Default::default()
        };

        guild.channels = vec![category, channel.clone()];

        // plain1: guild allows SEND_MESSAGES, category denies it, channel re-allows it.
        // Category allowed MANAGE_MESSAGES for @everyone, channel didn't touch @everyone MANAGE_MESSAGES.
        let plain_perms = channel_permissions(&guild, &channel, "plain1");
        assert_ne!(plain_perms & SEND_MESSAGES, 0);
        assert_ne!(plain_perms & MANAGE_MESSAGES, 0);

        // helper1: channel explicitly denies MANAGE_MESSAGES on r_helper (even though allow also set).
        assert!(!can_manage_messages(&guild, &channel, "helper1"));
        assert!(can_view_channel(&guild, &channel, "helper1"));
    }
}
