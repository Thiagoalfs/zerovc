use std::collections::HashSet;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use zerovc_core::types::{Guild, Role, User};

use crate::bridge::AppBridge;
use crate::permissions::{
    can_edit_role, can_moderate_member, highest_role, parse_role_color, sort_roles_by_hierarchy,
    BAN_MEMBERS, KICK_MEMBERS, MUTE_MEMBERS,
};
use crate::theme::{svg_icon, DND_RED};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextMenuAction {
    CopyText(String),
    MentionUser(String),
    OpenUserProfile(User),
    OpenDmWithUser(String),
    RemoveFriend(String),
    BlockUser(String),
    CloseDmRoom(String),
    EditDmGroup(String),
    LeaveDmGroup(String),
    DeleteDmGroup(String),
    ConfirmDeleteDmGroup(String),
    LeaveGuild(String),
    OpenChannelSettings(String),
    DeleteChannel { guild_id: String, channel_id: String },
    OpenCreateChannel(String),
    OpenServerSettings(String),
    OpenInvite(String),
    ToggleMemberRole {
        guild_id: String,
        user_id: String,
        role_id: String,
        assign: bool,
    },
    TransferGuildOwnership {
        guild_id: String,
        user_id: String,
        username: String,
    },
    ConfirmTransferGuildOwnership {
        guild_id: String,
        user_id: String,
    },
    KickMember { guild_id: String, user_id: String },
    MuteMember {
        guild_id: String,
        user_id: String,
        duration_secs: i64,
    },
    BanMember { guild_id: String, user_id: String },
    PinMessage {
        channel_id: String,
        message_id: String,
        currently_pinned: bool,
    },
    ReplyMessage(String),
    EditMessage(String),
    DeleteMessage { channel_id: String, message_id: String },
    OpenVoiceVolumePopover { user_id: String, position: (i32, i32) },
}

#[derive(Clone, Debug)]
pub enum ContextMenuEntry {
    Item {
        label: String,
        icon: Option<&'static str>,
        destructive: bool,
        action: ContextMenuAction,
    },
    Submenu {
        label: String,
        icon: Option<&'static str>,
        items: Vec<ContextMenuEntry>,
    },
    #[allow(dead_code)]
    Header(String),
    Separator,
}

#[derive(Clone, Debug)]
pub struct ContextMenuState {
    pub position: (f32, f32),
    pub entries: Vec<ContextMenuEntry>,
    pub open_submenu: Option<usize>,
}

/// Builds the unified right-click context menu for a member across the entire app
/// (sidebar member list, voice channel participants, chat author menu, and voice stage).
pub fn build_member_context_menu(
    guild: Option<&Guild>,
    actor_id: &str,
    target: &User,
) -> Vec<ContextMenuEntry> {
    let is_self = !actor_id.is_empty() && actor_id.eq_ignore_ascii_case(&target.id);
    let mut entries = vec![ContextMenuEntry::Item {
        label: "Ver Perfil".to_string(),
        icon: Some("icons/users.svg"),
        destructive: false,
        action: ContextMenuAction::OpenUserProfile(target.clone()),
    }];

    if !is_self {
        entries.push(ContextMenuEntry::Item {
            label: "Enviar Mensagem".to_string(),
            icon: Some("icons/message-square.svg"),
            destructive: false,
            action: ContextMenuAction::OpenDmWithUser(target.id.clone()),
        });
        if !target.username.trim().is_empty() {
            entries.push(ContextMenuEntry::Item {
                label: format!("Mencionar (@{})", target.username),
                icon: Some("icons/reply.svg"),
                destructive: false,
                action: ContextMenuAction::MentionUser(target.username.clone()),
            });
        }
    }

    if let Some(guild) = guild {
        let is_owner = !guild.owner_id.is_empty() && guild.owner_id.eq_ignore_ascii_case(actor_id);
        let target_is_owner =
            !guild.owner_id.is_empty() && guild.owner_id.eq_ignore_ascii_case(&target.id);

        let guild_member = guild
            .members
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(&target.id));

        // Role assignment/removal (respects owner override & hierarchy matching backend).
        let can_manage_target_roles = if is_owner {
            true
        } else if target_is_owner {
            false
        } else if is_self {
            true
        } else {
            match highest_role(guild, actor_id) {
                Some(actor_top) => {
                    let target_pos = highest_role(guild, &target.id)
                        .map(|r| r.position)
                        .unwrap_or(i32::MAX);
                    actor_top.position < target_pos
                }
                None => false,
            }
        };

        if can_manage_target_roles {
            let mut editable_roles: Vec<Role> = guild
                .roles
                .iter()
                .filter(|r| r.name != "@everyone" && can_edit_role(guild, actor_id, r))
                .cloned()
                .collect();
            sort_roles_by_hierarchy(&mut editable_roles);

            if !editable_roles.is_empty() {
                let assigned_ids: HashSet<&str> = guild_member
                    .and_then(|m| m.roles.as_deref())
                    .or(target.roles.as_deref())
                    .map(|rs| rs.iter().map(|r| r.id.as_str()).collect())
                    .unwrap_or_default();

                let role_items: Vec<ContextMenuEntry> = editable_roles
                    .into_iter()
                    .map(|role| {
                        let has_role = assigned_ids.contains(role.id.as_str());
                        let icon = if has_role {
                            Some("icons/check.svg")
                        } else {
                            None
                        };
                        ContextMenuEntry::Item {
                            label: role.name,
                            icon,
                            destructive: false,
                            action: ContextMenuAction::ToggleMemberRole {
                                guild_id: guild.id.clone(),
                                user_id: target.id.clone(),
                                role_id: role.id,
                                assign: !has_role,
                            },
                        }
                    })
                    .collect();

                entries.push(ContextMenuEntry::Separator);
                entries.push(ContextMenuEntry::Submenu {
                    label: "Cargos".to_string(),
                    icon: Some("icons/star.svg"),
                    items: role_items,
                });
            }
        }

        // Moderation actions (always evaluated via `can_moderate_member`).
        let can_mute = can_moderate_member(guild, actor_id, &target.id, MUTE_MEMBERS);
        let can_kick = can_moderate_member(guild, actor_id, &target.id, KICK_MEMBERS);
        let can_ban = can_moderate_member(guild, actor_id, &target.id, BAN_MEMBERS);
        let has_mod_actions = can_mute || can_kick || can_ban;
        let can_transfer = is_owner && !is_self;

        if has_mod_actions {
            let is_muted = guild_member
                .and_then(|m| m.muted_until.as_deref())
                .or(target.muted_until.as_deref())
                .is_some_and(|s| !s.trim().is_empty());

            entries.push(ContextMenuEntry::Separator);
            if can_mute {
                let mut mute_items = Vec::new();
                if is_muted {
                    mute_items.push(ContextMenuEntry::Item {
                        label: "Remover silêncio".to_string(),
                        icon: Some("icons/volume.svg"),
                        destructive: false,
                        action: ContextMenuAction::MuteMember {
                            guild_id: guild.id.clone(),
                            user_id: target.id.clone(),
                            duration_secs: 0,
                        },
                    });
                }
                for (label, secs) in [
                    ("5 minutos", 300),
                    ("1 hora", 3600),
                    ("24 horas", 86400),
                ] {
                    mute_items.push(ContextMenuEntry::Item {
                        label: label.to_string(),
                        icon: Some("icons/volume-x.svg"),
                        destructive: false,
                        action: ContextMenuAction::MuteMember {
                            guild_id: guild.id.clone(),
                            user_id: target.id.clone(),
                            duration_secs: secs,
                        },
                    });
                }
                entries.push(ContextMenuEntry::Submenu {
                    label: "Silenciar".to_string(),
                    icon: Some("icons/volume-x.svg"),
                    items: mute_items,
                });
            }
            if can_kick {
                entries.push(ContextMenuEntry::Item {
                    label: "Expulsar".to_string(),
                    icon: Some("icons/x.svg"),
                    destructive: true,
                    action: ContextMenuAction::KickMember {
                        guild_id: guild.id.clone(),
                        user_id: target.id.clone(),
                    },
                });
            }
            if can_ban {
                entries.push(ContextMenuEntry::Item {
                    label: "Banir".to_string(),
                    icon: Some("icons/trash-2.svg"),
                    destructive: true,
                    action: ContextMenuAction::BanMember {
                        guild_id: guild.id.clone(),
                        user_id: target.id.clone(),
                    },
                });
            }
        }

        if can_transfer {
            entries.push(ContextMenuEntry::Separator);
            let display = target
                .display_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&target.username)
                .to_string();
            entries.push(ContextMenuEntry::Item {
                label: "Transferir propriedade".to_string(),
                icon: Some("icons/crown.svg"),
                destructive: true,
                action: ContextMenuAction::TransferGuildOwnership {
                    guild_id: guild.id.clone(),
                    user_id: target.id.clone(),
                    username: display,
                },
            });
        }
    }

    entries.push(ContextMenuEntry::Separator);
    entries.push(ContextMenuEntry::Item {
        label: "Copiar ID".to_string(),
        icon: Some("icons/copy.svg"),
        destructive: false,
        action: ContextMenuAction::CopyText(target.id.clone()),
    });

    entries
}

fn estimate_entry_height(entry: &ContextMenuEntry) -> f32 {
    match entry {
        ContextMenuEntry::Item { .. } | ContextMenuEntry::Submenu { .. } => 30.0,
        ContextMenuEntry::Header(_) => 22.0,
        ContextMenuEntry::Separator => 9.0,
    }
}

fn estimate_menu_width(entries: &[ContextMenuEntry], min_w: f32, max_w: f32) -> f32 {
    let widest = entries
        .iter()
        .map(|entry| match entry {
            ContextMenuEntry::Item { label, icon, .. } => {
                let icon_w = if icon.is_some() { 22.0 } else { 0.0 };
                let text_w = label.chars().count() as f32 * 7.1;
                28.0 + icon_w + text_w
            }
            ContextMenuEntry::Submenu { label, icon, .. } => {
                let icon_w = if icon.is_some() { 22.0 } else { 0.0 };
                let chevron_w = 22.0;
                let text_w = label.chars().count() as f32 * 7.1;
                28.0 + icon_w + chevron_w + text_w
            }
            ContextMenuEntry::Header(text) => 28.0 + text.chars().count() as f32 * 6.5,
            ContextMenuEntry::Separator => 0.0,
        })
        .fold(0.0_f32, f32::max);

    widest.clamp(min_w, max_w)
}

fn estimate_menu_height(entries: &[ContextMenuEntry]) -> f32 {
    14.0 + entries.iter().map(estimate_entry_height).sum::<f32>()
}

pub fn render_context_menu(
    state: &ContextMenuState,
    bridge: Entity<AppBridge>,
    guilds: &[Guild],
    window: &Window,
) -> AnyElement {
    const MENU_MIN_W: f32 = 150.0;
    const MENU_MAX_W: f32 = 320.0;
    const SUBMENU_MIN_W: f32 = 150.0;
    const SUBMENU_MAX_W: f32 = 260.0;

    let menu_w = estimate_menu_width(&state.entries, MENU_MIN_W, MENU_MAX_W);
    let est_h = estimate_menu_height(&state.entries);

    let vp = window.viewport_size();
    let vp_w = f32::from(vp.width).max(320.0);
    let vp_h = f32::from(vp.height).max(240.0);
    let left = state.position.0.clamp(8.0, (vp_w - menu_w - 8.0).max(8.0));
    let top = state.position.1.clamp(8.0, (vp_h - est_h - 12.0).max(8.0));

    let mut card = div()
        .id("context-menu-card")
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(menu_w))
        .min_w(px(MENU_MIN_W))
        .max_w(px(MENU_MAX_W))
        .bg(rgb(0x111214))
        .rounded(px(8.0))
        .border_1()
        .border_color(rgba(0xffffff1a))
        .p(px(6.0))
        .shadow_lg()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());

    let mut active_submenu: Option<(f32, &[ContextMenuEntry])> = None;
    let mut y_offset: f32 = 6.0;

    for (idx, entry) in state.entries.iter().enumerate() {
        let entry_y = y_offset;
        y_offset += estimate_entry_height(entry);

        match entry {
            ContextMenuEntry::Header(text) => {
                card = card.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .px(px(8.0))
                        .pt(px(4.0))
                        .pb(px(2.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child(text.clone()),
                );
            }
            ContextMenuEntry::Separator => {
                card = card.child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .my(px(4.0))
                        .bg(rgba(0xffffff14)),
                );
            }
            ContextMenuEntry::Submenu { label, icon, items } => {
                let is_open = state.open_submenu == Some(idx);
                if is_open {
                    active_submenu = Some((entry_y, items.as_slice()));
                }

                let text_color = rgb(crate::theme::active_palette().text_primary);
                let hover_bg = rgb(crate::theme::active_palette().bg_hover);
                let muted_color = rgb(crate::theme::active_palette().text_muted);

                let bridge_hover = bridge.clone();
                let bridge_click = bridge.clone();

                let mut row = div()
                    .id(SharedString::from(format!("ctx-menu-submenu-{idx}")))
                    .w_full()
                    .min_w_0()
                    .rounded(px(4.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_xs()
                    .text_color(text_color)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .when(is_open, |el| el.bg(hover_bg))
                    .hover(move |s| s.bg(hover_bg))
                    .on_hover(move |hovered, _, cx| {
                        if *hovered {
                            bridge_hover.update(cx, |b, cx| {
                                b.set_context_menu_submenu(Some(idx), cx);
                            });
                        }
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        bridge_click.update(cx, |b, cx| {
                            b.set_context_menu_submenu(Some(idx), cx);
                        });
                    });

                if let Some(icon_path) = icon {
                    row = row.child(div().flex_shrink_0().child(svg_icon(icon_path, 14.0, text_color)));
                }

                row = row
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(svg_icon("icons/chevron-right.svg", 14.0, muted_color)),
                    );

                card = card.child(row);
            }
            ContextMenuEntry::Item {
                label,
                icon,
                destructive,
                action,
            } => {
                let role_color = match action {
                    ContextMenuAction::ToggleMemberRole {
                        guild_id, role_id, ..
                    } => guilds
                        .iter()
                        .find(|g| g.id == *guild_id)
                        .and_then(|g| g.roles.iter().find(|r| r.id == *role_id))
                        .and_then(|r| parse_role_color(&r.color)),
                    _ => None,
                };
                let text_color = if *destructive {
                    rgb(DND_RED)
                } else if let Some(rc) = role_color {
                    rgb(rc)
                } else {
                    rgb(crate::theme::active_palette().text_primary)
                };
                let hover_bg = if *destructive {
                    rgba(0xda373c2e)
                } else {
                    rgb(crate::theme::active_palette().bg_hover)
                };
                let bridge_item = bridge.clone();
                let bridge_hover = bridge.clone();
                let action_clone = action.clone();

                let mut row = div()
                    .id(SharedString::from(format!("ctx-menu-item-{idx}")))
                    .w_full()
                    .min_w_0()
                    .rounded(px(4.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_xs()
                    .text_color(text_color)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_hover(move |hovered, _, cx| {
                        if *hovered {
                            bridge_hover.update(cx, |b, cx| {
                                b.set_context_menu_submenu(None, cx);
                            });
                        }
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let act = action_clone.clone();
                        bridge_item.update(cx, |b, cx| {
                            b.close_context_menu(cx);
                            b.execute_context_menu_action(act, cx);
                        });
                    });

                if let Some(icon_path) = icon {
                    row = row.child(div().flex_shrink_0().child(svg_icon(icon_path, 14.0, text_color)));
                }

                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label.clone()),
                );
                card = card.child(row);
            }
        }
    }

    let submenu_el = active_submenu.map(|(entry_y, items)| {
        let submenu_w = estimate_menu_width(items, SUBMENU_MIN_W, SUBMENU_MAX_W);
        let submenu_h = estimate_menu_height(items);
        let menu_right = left + menu_w;
        let submenu_left = if menu_right + submenu_w + 8.0 <= vp_w {
            menu_right - 4.0
        } else {
            (left - submenu_w + 4.0).max(8.0)
        };
        let submenu_top = (top + entry_y - 6.0).clamp(8.0, (vp_h - submenu_h - 12.0).max(8.0));

        let mut sub_card = div()
            .id("context-menu-submenu-card")
            .absolute()
            .left(px(submenu_left))
            .top(px(submenu_top))
            .w(px(submenu_w))
            .min_w(px(SUBMENU_MIN_W))
            .max_w(px(SUBMENU_MAX_W))
            .bg(rgb(0x111214))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgba(0xffffff1a))
            .p(px(6.0))
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());

        for (sub_idx, sub_entry) in items.iter().enumerate() {
            match sub_entry {
                ContextMenuEntry::Header(text) => {
                    sub_card = sub_card.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .px(px(8.0))
                            .pt(px(4.0))
                            .pb(px(2.0))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .child(text.clone()),
                    );
                }
                ContextMenuEntry::Separator => {
                    sub_card = sub_card.child(
                        div()
                            .w_full()
                            .h(px(1.0))
                            .my(px(4.0))
                            .bg(rgba(0xffffff14)),
                    );
                }
                ContextMenuEntry::Item {
                    label,
                    icon,
                    destructive,
                    action,
                } => {
                    let role_color = match action {
                        ContextMenuAction::ToggleMemberRole {
                            guild_id, role_id, ..
                        } => guilds
                            .iter()
                            .find(|g| g.id == *guild_id)
                            .and_then(|g| g.roles.iter().find(|r| r.id == *role_id))
                            .and_then(|r| parse_role_color(&r.color)),
                        _ => None,
                    };
                    let text_color = if *destructive {
                        rgb(DND_RED)
                    } else if let Some(rc) = role_color {
                        rgb(rc)
                    } else {
                        rgb(crate::theme::active_palette().text_primary)
                    };
                    let hover_bg = if *destructive {
                        rgba(0xda373c2e)
                    } else {
                        rgb(crate::theme::active_palette().bg_hover)
                    };
                    let bridge_item = bridge.clone();
                    let action_clone = action.clone();

                    let mut row = div()
                        .id(SharedString::from(format!("ctx-submenu-item-{sub_idx}")))
                        .w_full()
                        .min_w_0()
                        .rounded(px(4.0))
                        .px(px(8.0))
                        .py(px(6.0))
                        .text_xs()
                        .text_color(text_color)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            let act = action_clone.clone();
                            bridge_item.update(cx, |b, cx| {
                                b.close_context_menu(cx);
                                b.execute_context_menu_action(act, cx);
                            });
                        });

                    if let Some(icon_path) = icon {
                        row = row.child(
                            div()
                                .flex_shrink_0()
                                .child(svg_icon(icon_path, 14.0, text_color)),
                        );
                    }

                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(label.clone()),
                    );
                    sub_card = sub_card.child(row);
                }
                ContextMenuEntry::Submenu { .. } => {}
            }
        }

        sub_card
    });

    let bridge_left = bridge.clone();
    let bridge_right = bridge;

    let mut backdrop = div()
        .id("context-menu-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x00000000))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            bridge_left.update(cx, |b, cx| b.close_context_menu(cx));
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            bridge_right.update(cx, |b, cx| b.close_context_menu(cx));
        })
        .child(card);

    if let Some(sub_card) = submenu_el {
        backdrop = backdrop.child(sub_card);
    }

    backdrop.into_any_element()
}
