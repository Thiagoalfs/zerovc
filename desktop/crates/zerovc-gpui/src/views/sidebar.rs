use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    div, img, linear_color_stop, linear_gradient, px, rgb, rgba, AnyElement, Context, Div, Entity,
    FontWeight, InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Subscription, Task, Window,
};
use zerovc_core::types::{Channel, ChannelType, DMGroup, Guild, Role, User, UserStatus, VoiceSession};

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::modals::context_menu::{ContextMenuAction, ContextMenuEntry};
use crate::theme::{
    avatar_accent, avatar_circle, initials_for, pill_badge, resolve_media_url, status_color,
    status_label, svg_icon, svg_icon_button, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST, BG_HOVER,
    BORDER_SUBTLE, BRAND, DND_RED, IDLE_YELLOW, SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};

// ============================================================================
// ServerList (72px leftmost guild rail)
// ============================================================================

pub struct ServerList {
    bridge: Entity<AppBridge>,
    _sub: Subscription,
}

impl ServerList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self { bridge, _sub: sub }
    }
}

impl Render for ServerList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (guilds, active_view, selected_guild_id, read_states, base_url) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.guilds.clone(),
                b.active_view.clone(),
                b.selected_guild_id.clone(),
                b.snapshot.read_states.clone(),
                b.base_url.clone(),
            )
        };

        let is_home_active = matches!(
            active_view,
            ActiveView::Home | ActiveView::Dm { .. } | ActiveView::DmGroup { .. }
        );

        let bridge_home = self.bridge.clone();
        let bridge_create = self.bridge.clone();

        let mut list = div()
            .id("server-list-scroll")
            .w(px(72.0))
            .h_full()
            .bg(rgb(BG_DARKEST))
            .border_r_1()
            .border_color(rgba(BORDER_SUBTLE))
            .py(px(12.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .overflow_y_scroll()
            .child(render_rail_item(
                "rail-home-btn",
                svg_icon("icons/message-square.svg", 20.0, rgb(TEXT_PRIMARY)).into_any_element(),
                None,
                is_home_active,
                0,
                if is_home_active { BRAND } else { BG_DARK },
                None,
                move |_, _, cx| {
                    bridge_home.update(cx, |b, cx| {
                        b.set_active_view(ActiveView::Home, cx);
                    });
                },
            ))
            .child(
                div()
                    .w(px(32.0))
                    .h(px(2.0))
                    .rounded_full()
                    .bg(rgba(BORDER_SUBTLE))
                    .flex_shrink_0(),
            );

        for guild in guilds {
            let gid = guild.id.clone();
            let is_active = selected_guild_id.as_deref() == Some(gid.as_str())
                || matches!(&active_view, ActiveView::GuildChannel { guild_id, .. } if guild_id == &gid);
            let unread_count: u32 = guild
                .channels
                .iter()
                .filter(|c| c.channel_type != ChannelType::Category)
                .filter_map(|c| read_states.get(&c.id))
                .map(|r| r.unread_count)
                .sum();
            let initials = initials_for(&guild.name);
            let accent = if is_active {
                BRAND
            } else {
                avatar_accent(&guild.name)
            };
            let bridge_click = self.bridge.clone();
            let resolved_icon = guild
                .icon_url
                .as_deref()
                .map(|u| resolve_media_url(&base_url, u));

            list = list.child(render_rail_item(
                SharedString::from(format!("rail-guild-{}", guild.id)),
                div().child(initials).into_any_element(),
                resolved_icon.as_deref(),
                is_active,
                unread_count,
                accent,
                Some((gid.clone(), self.bridge.clone())),
                move |_, _, cx| {
                    let gid_clone = gid.clone();
                    bridge_click.update(cx, |b, cx| {
                        b.select_guild(gid_clone, cx);
                    });
                },
            ));
        }

        list.child(
            div()
                .id("rail-create-server")
                .w(px(48.0))
                .h(px(48.0))
                .rounded_full()
                .bg(rgb(BG_DARK))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| {
                    s.bg(rgba((SPEAKING_GREEN << 8) | 0x26))
                        .rounded(px(16.0))
                })
                .on_click(move |_, _, cx| {
                    bridge_create.update(cx, |b, cx| {
                        b.open_modal(ActiveModal::CreateServer, cx);
                    });
                })
                .child(svg_icon("icons/plus.svg", 20.0, rgb(SPEAKING_GREEN))),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_rail_item(
    id: impl Into<gpui::ElementId>,
    fallback_content: AnyElement,
    icon_url: Option<&str>,
    is_active: bool,
    unread_count: u32,
    bg_hex: u32,
    guild_menu: Option<(String, Entity<AppBridge>)>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    let mut icon_box = div()
        .id(id)
        .w(px(48.0))
        .h(px(48.0))
        .rounded(if is_active { px(16.0) } else { px(24.0) })
        .bg(rgb(bg_hex))
        .overflow_hidden()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(TEXT_PRIMARY))
        .text_sm()
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .hover(|s| s.rounded(px(16.0)).bg(rgb(BRAND)))
        .on_click(on_click)
        .child(fallback_content);

    if let Some((gid, bridge_ctx)) = guild_menu {
        icon_box = icon_box.on_mouse_down(MouseButton::Right, move |ev, _, cx| {
            cx.stop_propagation();
            let pos = ev.position;
            let entries = vec![
                ContextMenuEntry::Item {
                    label: "Configurações do Servidor".to_string(),
                    icon: Some("icons/settings.svg"),
                    destructive: false,
                    action: ContextMenuAction::OpenServerSettings(gid.clone()),
                },
                ContextMenuEntry::Item {
                    label: "Convidar Pessoas".to_string(),
                    icon: Some("icons/user-plus.svg"),
                    destructive: false,
                    action: ContextMenuAction::OpenInvite(gid.clone()),
                },
                ContextMenuEntry::Item {
                    label: "Criar Canal".to_string(),
                    icon: Some("icons/plus.svg"),
                    destructive: false,
                    action: ContextMenuAction::OpenCreateChannel(gid.clone()),
                },
                ContextMenuEntry::Separator,
                ContextMenuEntry::Item {
                    label: "Copiar ID do Servidor".to_string(),
                    icon: Some("icons/copy.svg"),
                    destructive: false,
                    action: ContextMenuAction::CopyText(gid.clone()),
                },
                ContextMenuEntry::Item {
                    label: "Sair do Servidor".to_string(),
                    icon: Some("icons/external-link.svg"),
                    destructive: true,
                    action: ContextMenuAction::LeaveGuild(gid.clone()),
                },
            ];
            bridge_ctx.update(cx, |b, cx| {
                b.open_context_menu((f32::from(pos.x), f32::from(pos.y)), entries, cx);
            });
        });
    }

    if let Some(url) = icon_url.map(str::trim).filter(|u| !u.is_empty()) {
        icon_box = icon_box.child(
            img(url.to_string())
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Cover),
        );
    }

    let mut avatar_wrap = div()
        .relative()
        .w(px(48.0))
        .h(px(48.0))
        .child(icon_box);

    if unread_count > 0 && !is_active {
        let badge_text = if unread_count > 99 {
            "99+".to_string()
        } else {
            unread_count.to_string()
        };
        avatar_wrap = avatar_wrap.child(
            div()
                .absolute()
                .bottom(px(-2.0))
                .right(px(-2.0))
                .min_w(px(18.0))
                .h(px(18.0))
                .px(px(4.0))
                .rounded_full()
                .bg(rgb(DND_RED))
                .border_2()
                .border_color(rgb(BG_DARKEST))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(TEXT_PRIMARY))
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .child(badge_text),
        );
    }

    let mut row = div()
        .w_full()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(avatar_wrap);

    if is_active {
        row = row.child(
            div()
                .absolute()
                .left(px(0.0))
                .w(px(4.0))
                .h(px(36.0))
                .rounded_r(px(4.0))
                .bg(rgb(TEXT_PRIMARY)),
        );
    } else if unread_count > 0 {
        row = row.child(
            div()
                .absolute()
                .left(px(0.0))
                .w(px(4.0))
                .h(px(8.0))
                .rounded_r(px(4.0))
                .bg(rgb(TEXT_PRIMARY)),
        );
    }

    row
}

// ============================================================================
// ChannelList (text & voice channels grouped by category + voice participants)
// ============================================================================

pub struct ChannelList {
    bridge: Entity<AppBridge>,
    collapsed_categories: HashSet<String>,
    _sub: Subscription,
}

impl ChannelList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self {
            bridge,
            collapsed_categories: HashSet::new(),
            _sub: sub,
        }
    }

    fn channel_voice_sessions(
        bridge: &AppBridge,
        channel: &Channel,
    ) -> Vec<VoiceSession> {
        if let Some(list) = bridge.snapshot.voice_states_by_channel.get(&channel.id) {
            return list.clone();
        }
        channel.voice_sessions.clone().unwrap_or_default()
    }
}

impl Render for ChannelList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (guild_opt, active_view, active_voice_id, read_states, speaking_ids, base_url) = {
            let b = self.bridge.read(cx);
            (
                b.active_guild().cloned(),
                b.active_view.clone(),
                b.snapshot.active_voice_channel_id.clone(),
                b.snapshot.read_states.clone(),
                b.speaking_user_ids.clone(),
                b.base_url.clone(),
            )
        };

        let Some(guild) = guild_opt else {
            return div()
                .w_full()
                .flex_1()
                .bg(rgb(BG_DARKER))
                .p(px(16.0))
                .text_color(rgb(TEXT_MUTED))
                .text_sm()
                .child("Selecione um servidor");
        };

        let active_channel_id = match &active_view {
            ActiveView::GuildChannel { channel_id, .. } => Some(channel_id.as_str()),
            _ => None,
        };

        let bridge_invite = self.bridge.clone();
        let bridge_create_ch = self.bridge.clone();
        let bridge_settings = self.bridge.clone();

        let header_controls = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .child(
                svg_icon_button("ch-invite-btn", "icons/user-plus.svg", false, false).on_click(
                    move |_, _, cx| {
                        bridge_invite.update(cx, |b, cx| {
                            b.open_modal(ActiveModal::Invite, cx);
                        });
                    },
                ),
            )
            .child(
                svg_icon_button("ch-add-btn", "icons/plus.svg", false, false).on_click(
                    move |_, _, cx| {
                        bridge_create_ch.update(cx, |b, cx| {
                            b.open_modal(ActiveModal::CreateChannel, cx);
                        });
                    },
                ),
            )
            .child(
                svg_icon_button("ch-srv-settings-btn", "icons/settings.svg", false, false).on_click(
                    move |_, _, cx| {
                        bridge_settings.update(cx, |b, cx| {
                            b.open_modal(ActiveModal::ServerSettings, cx);
                        });
                    },
                ),
            );

        let banner_url = guild
            .banner_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(|u| resolve_media_url(&base_url, u));

        let header = if let Some(banner) = banner_url {
            div()
                .w_full()
                .h(px(96.0))
                .relative()
                .overflow_hidden()
                .border_b_1()
                .border_color(rgba(BORDER_SUBTLE))
                .flex_shrink_0()
                .child(
                    img(banner)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(rgba(0x000000cc), 0.0),
                            linear_color_stop(rgba(0x00000022), 1.0),
                        )),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .px(px(14.0))
                        .pt(px(10.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .child(guild.name.clone()),
                        )
                        .child(header_controls),
                )
        } else {
            div()
                .w_full()
                .h(px(48.0))
                .px(px(14.0))
                .border_b_1()
                .border_color(rgba(BORDER_SUBTLE))
                .flex()
                .items_center()
                .justify_between()
                .flex_shrink_0()
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .child(guild.name.clone()),
                )
                .child(header_controls)
        };

        let mut categories: Vec<&Channel> = guild
            .channels
            .iter()
            .filter(|c| c.channel_type == ChannelType::Category)
            .collect();
        categories.sort_by_key(|c| c.position);

        let mut uncategorized: Vec<&Channel> = guild
            .channels
            .iter()
            .filter(|c| c.channel_type != ChannelType::Category && c.category_id.is_none())
            .collect();
        uncategorized.sort_by_key(|c| c.position);

        let mut body = div()
            .id("channel-list-scroll")
            .w_full()
            .flex_1()
            .overflow_y_scroll()
            .px(px(8.0))
            .py(px(10.0))
            .flex()
            .flex_col()
            .gap(px(2.0));

        let b_ref = self.bridge.read(cx);
        for ch in uncategorized {
            body = body.child(self.render_channel_block(
                &guild,
                ch,
                active_channel_id,
                active_voice_id.as_deref(),
                read_states.get(&ch.id).map(|r| r.unread_count).unwrap_or(0),
                Self::channel_voice_sessions(b_ref, ch),
                &speaking_ids,
                &base_url,
            ));
        }

        for cat in categories {
            let is_collapsed = self.collapsed_categories.contains(&cat.id);
            let cat_id = cat.id.clone();

            body = body.child(
                div()
                    .id(SharedString::from(format!("cat-header-{}", cat.id)))
                    .mt(px(12.0))
                    .mb(px(4.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_color(rgb(TEXT_MUTED))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(TEXT_SECONDARY)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed_categories.remove(&cat_id) {
                            this.collapsed_categories.insert(cat_id.clone());
                        }
                        cx.notify();
                    }))
                    .child(svg_icon(
                        if is_collapsed {
                            "icons/chevron-right.svg"
                        } else {
                            "icons/chevron-down.svg"
                        },
                        12.0,
                        rgb(TEXT_MUTED),
                    ))
                    .child(cat.name.to_uppercase()),
            );

            if !is_collapsed {
                let mut children: Vec<&Channel> = guild
                    .channels
                    .iter()
                    .filter(|c| {
                        c.channel_type != ChannelType::Category
                            && c.category_id.as_deref() == Some(cat.id.as_str())
                    })
                    .collect();
                children.sort_by_key(|c| c.position);

                for ch in children {
                    body = body.child(self.render_channel_block(
                        &guild,
                        ch,
                        active_channel_id,
                        active_voice_id.as_deref(),
                        read_states.get(&ch.id).map(|r| r.unread_count).unwrap_or(0),
                        Self::channel_voice_sessions(b_ref, ch),
                        &speaking_ids,
                        &base_url,
                    ));
                }
            }
        }

        div()
            .w_full()
            .flex_1()
            .bg(rgb(BG_DARKER))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(body)
    }
}

impl ChannelList {
    #[allow(clippy::too_many_arguments)]
    fn render_channel_block(
        &self,
        guild: &Guild,
        channel: &Channel,
        active_channel_id: Option<&str>,
        active_voice_id: Option<&str>,
        unread_count: u32,
        voice_sessions: Vec<VoiceSession>,
        speaking_ids: &[String],
        base_url: &str,
    ) -> Div {
        let is_voice = channel.channel_type == ChannelType::Voice;
        let is_selected = if is_voice {
            active_voice_id == Some(channel.id.as_str())
        } else {
            active_channel_id == Some(channel.id.as_str())
        };
        let is_private = channel.is_private.unwrap_or(false);

        let guild_id = guild.id.clone();
        let channel_id = channel.id.clone();
        let guild_id_ctx = guild.id.clone();
        let channel_id_ctx = channel.id.clone();
        let bridge_click = self.bridge.clone();
        let bridge_ctx = self.bridge.clone();

        let prefix_icon = if is_voice {
            "icons/volume.svg"
        } else {
            "icons/hash.svg"
        };
        let row_bg = if is_selected {
            rgb(BG_ACTIVE)
        } else {
            rgba(0x00000000)
        };
        let text_col = if is_selected || unread_count > 0 {
            rgb(TEXT_PRIMARY)
        } else {
            rgb(TEXT_MUTED)
        };

        let mut name_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .flex_1()
            .overflow_hidden()
            .child(svg_icon(
                prefix_icon,
                15.0,
                if is_selected && is_voice {
                    rgb(SPEAKING_GREEN)
                } else {
                    rgb(TEXT_MUTED)
                },
            ))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(text_col)
                    .text_sm()
                    .font_weight(if is_selected || unread_count > 0 {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(channel.name.clone()),
            );

        if is_private {
            name_row = name_row.child(svg_icon("icons/lock.svg", 13.0, rgb(TEXT_MUTED)));
        }

        let mut row = div()
            .id(SharedString::from(format!("channel-row-{}", channel.id)))
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .bg(row_bg)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
            .on_click(move |_, _, cx| {
                let cid = channel_id.clone();
                let gid = guild_id.clone();
                bridge_click.update(cx, |b, cx| {
                    if is_voice {
                        b.join_voice_channel(cid, cx);
                    } else {
                        b.set_active_view(
                            ActiveView::GuildChannel {
                                guild_id: gid,
                                channel_id: cid,
                            },
                            cx,
                        );
                    }
                });
            })
            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let entries = vec![
                    ContextMenuEntry::Item {
                        label: "Configurações do Canal".to_string(),
                        icon: Some("icons/settings.svg"),
                        destructive: false,
                        action: ContextMenuAction::OpenChannelSettings(channel_id_ctx.clone()),
                    },
                    ContextMenuEntry::Item {
                        label: "Copiar ID do Canal".to_string(),
                        icon: Some("icons/copy.svg"),
                        destructive: false,
                        action: ContextMenuAction::CopyText(channel_id_ctx.clone()),
                    },
                    ContextMenuEntry::Separator,
                    ContextMenuEntry::Item {
                        label: "Excluir Canal".to_string(),
                        icon: Some("icons/trash-2.svg"),
                        destructive: true,
                        action: ContextMenuAction::DeleteChannel {
                            guild_id: guild_id_ctx.clone(),
                            channel_id: channel_id_ctx.clone(),
                        },
                    },
                ];
                bridge_ctx.update(cx, |b, cx| {
                    b.open_context_menu((f32::from(pos.x), f32::from(pos.y)), entries, cx);
                });
            })
            .child(name_row);

        if unread_count > 0 && !is_voice {
            row = row.child(pill_badge(unread_count.to_string(), BRAND, TEXT_PRIMARY));
        }

        let mut block = div().flex().flex_col().gap(px(2.0)).child(row);

        if is_voice && !voice_sessions.is_empty() {
            let mut participants_col = div().pl(px(22.0)).flex().flex_col().gap(px(2.0));
            for vs in voice_sessions {
                let name = vs
                    .user
                    .display_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&vs.user.username);
                let is_speaking = speaking_ids.iter().any(|id| id == &vs.user_id);

                let mut state_icons = div().flex().items_center().gap(px(4.0));
                if vs.is_screensharing {
                    state_icons = state_icons.child(pill_badge("LIVE", DND_RED, TEXT_PRIMARY));
                }
                if vs.is_muted || vs.server_muted.unwrap_or(false) {
                    state_icons =
                        state_icons.child(svg_icon("icons/mic-off.svg", 12.0, rgb(DND_RED)));
                }
                if vs.is_deafened || vs.server_deafened.unwrap_or(false) {
                    state_icons =
                        state_icons.child(svg_icon("icons/headphone-off.svg", 12.0, rgb(DND_RED)));
                }

                participants_col = participants_col.child(
                    div()
                        .w_full()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_1()
                                .overflow_hidden()
                                .child(avatar_circle(
                                    name,
                                    vs.user
                                        .avatar_url
                                        .as_deref()
                                        .map(|u| resolve_media_url(base_url, u))
                                        .as_deref(),
                                    22.0,
                                    is_speaking,
                                    None,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(if is_speaking {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .text_xs()
                                        .child(name.to_string()),
                                ),
                        )
                        .child(state_icons),
                );
            }
            block = block.child(participants_col);
        }

        block
    }
}

// ============================================================================
// DMChannelList (Friends button + DM rooms + DM groups)
// ============================================================================

pub struct DMChannelList {
    bridge: Entity<AppBridge>,
    _sub: Subscription,
}

impl DMChannelList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self { bridge, _sub: sub }
    }
}

impl Render for DMChannelList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (dm_rooms, dm_groups, active_view, pending_count, base_url) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.dm_rooms.clone(),
                b.snapshot.dm_groups.clone(),
                b.active_view.clone(),
                b.snapshot.incoming_friends.len(),
                b.base_url.clone(),
            )
        };

        let is_friends_active = matches!(active_view, ActiveView::Home);
        let bridge_friends = self.bridge.clone();
        let bridge_create_group = self.bridge.clone();

        let header = div()
            .w_full()
            .h(px(48.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .flex_shrink_0()
            .child(
                div()
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child("Mensagens Diretas"),
            );

        let mut friends_btn = div()
            .id("dm-friends-btn")
            .w_full()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(if is_friends_active {
                rgb(BRAND)
            } else {
                rgba(0x00000000)
            })
            .flex()
            .items_center()
            .justify_between()
            .cursor_pointer()
            .hover(move |s| {
                if is_friends_active {
                    s.bg(rgb(BRAND))
                } else {
                    s.bg(rgb(BG_HOVER))
                }
            })
            .on_click(move |_, _, cx| {
                bridge_friends.update(cx, |b, cx| {
                    b.set_active_view(ActiveView::Home, cx);
                });
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(svg_icon(
                        "icons/users.svg",
                        16.0,
                        if is_friends_active {
                            rgb(TEXT_PRIMARY)
                        } else {
                            rgb(TEXT_SECONDARY)
                        },
                    ))
                    .child(
                        div()
                            .text_color(if is_friends_active {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Amigos"),
                    ),
            );

        if pending_count > 0 {
            friends_btn = friends_btn.child(pill_badge(
                pending_count.to_string(),
                DND_RED,
                TEXT_PRIMARY,
            ));
        }

        let mut list = div()
            .id("dm-list-scroll")
            .w_full()
            .flex_1()
            .overflow_y_scroll()
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(friends_btn)
            .child(
                div()
                    .mt(px(12.0))
                    .mb(px(4.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .child("MENSAGENS DIRETAS"),
                    )
                    .child(
                        div()
                            .id("dm-create-group-btn")
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(move |_, _, cx| {
                                bridge_create_group.update(cx, |b, cx| {
                                    b.open_modal(ActiveModal::CreateDMGroup, cx);
                                });
                            })
                            .child(svg_icon("icons/plus.svg", 14.0, rgb(TEXT_MUTED))),
                    ),
            );

        for room in dm_rooms {
            let rid = room.id.clone();
            let is_active = matches!(&active_view, ActiveView::Dm { room_id } if room_id == &rid);
            let name = room
                .recipient
                .display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&room.recipient.username)
                .to_string();
            let sub_text = if room.recipient.status != UserStatus::Offline {
                room.recipient.custom_status.clone()
            } else {
                None
            };
            let bridge_dm = self.bridge.clone();
            let bridge_ctx = self.bridge.clone();
            let recipient_for_ctx = room.recipient.clone();

            list = list.child(
                div()
                    .id(SharedString::from(format!("dm-room-{}", room.id)))
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(if is_active {
                        rgb(BG_ACTIVE)
                    } else {
                        rgba(0x00000000)
                    })
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)))
                    .on_click(move |_, _, cx| {
                        let room_id = rid.clone();
                        bridge_dm.update(cx, |b, cx| {
                            b.set_active_view(ActiveView::Dm { room_id }, cx);
                        });
                    })
                    .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        let entries = vec![
                            ContextMenuEntry::Item {
                                label: "Ver Perfil".to_string(),
                                icon: Some("icons/users.svg"),
                                destructive: false,
                                action: ContextMenuAction::OpenUserProfile(
                                    recipient_for_ctx.clone(),
                                ),
                            },
                            ContextMenuEntry::Item {
                                label: "Copiar ID".to_string(),
                                icon: Some("icons/copy.svg"),
                                destructive: false,
                                action: ContextMenuAction::CopyText(recipient_for_ctx.id.clone()),
                            },
                        ];
                        bridge_ctx.update(cx, |b, cx| {
                            b.open_context_menu((f32::from(pos.x), f32::from(pos.y)), entries, cx);
                        });
                    })
                    .child(avatar_circle(
                        &name,
                        room.recipient
                            .avatar_url
                            .as_deref()
                            .map(|u| resolve_media_url(&base_url, u))
                            .as_deref(),
                        32.0,
                        false,
                        Some(room.recipient.status),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(if is_active {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_xs()
                                    .child(
                                        sub_text.unwrap_or_else(|| {
                                            status_label(room.recipient.status).to_string()
                                        }),
                                    ),
                            ),
                    ),
            );
        }

        if !dm_groups.is_empty() {
            list = list.child(
                div()
                    .mt(px(12.0))
                    .mb(px(4.0))
                    .px(px(8.0))
                    .text_color(rgb(TEXT_MUTED))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .child("GRUPOS"),
            );

            for group in dm_groups {
                let gid = group.id.clone();
                let gid_ctx = group.id.clone();
                let is_active =
                    matches!(&active_view, ActiveView::DmGroup { group_id } if group_id == &gid);
                let label = group.name.clone().unwrap_or_else(|| {
                    let names: Vec<_> = group
                        .members
                        .iter()
                        .take(3)
                        .map(|m| m.display_name.as_deref().unwrap_or(&m.username))
                        .collect();
                    if names.is_empty() {
                        "Grupo DM".to_string()
                    } else {
                        names.join(", ")
                    }
                });
                let member_count = group.members.len();
                let bridge_grp = self.bridge.clone();
                let bridge_ctx = self.bridge.clone();

                list = list.child(
                    div()
                        .id(SharedString::from(format!("dm-group-{}", group.id)))
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(if is_active {
                            rgb(BG_ACTIVE)
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_HOVER)))
                        .on_click(move |_, _, cx| {
                            let group_id = gid.clone();
                            bridge_grp.update(cx, |b, cx| {
                                b.set_active_view(ActiveView::DmGroup { group_id }, cx);
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            let entries = vec![ContextMenuEntry::Item {
                                label: "Copiar ID do Grupo".to_string(),
                                icon: Some("icons/copy.svg"),
                                destructive: false,
                                action: ContextMenuAction::CopyText(gid_ctx.clone()),
                            }];
                            bridge_ctx.update(cx, |b, cx| {
                                b.open_context_menu(
                                    (f32::from(pos.x), f32::from(pos.y)),
                                    entries,
                                    cx,
                                );
                            });
                        })
                        .child(avatar_circle(
                            &label,
                            group
                                .icon_url
                                .as_deref()
                                .map(|u| resolve_media_url(&base_url, u))
                                .as_deref(),
                            32.0,
                            false,
                            None,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(if is_active {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_MUTED))
                                        .text_xs()
                                        .child(format!("{member_count} membros")),
                                ),
                        ),
                );
            }
        }

        div()
            .w_full()
            .flex_1()
            .bg(rgb(BG_DARKER))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(list)
    }
}

// ============================================================================
// MemberList (Hoisted Roles / Online / Offline; also supports DM Groups)
// ============================================================================

pub struct MemberList {
    bridge: Entity<AppBridge>,
    _sub: Subscription,
}

impl MemberList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self { bridge, _sub: sub }
    }

    fn parse_hex_color(raw: &str) -> Option<u32> {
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

    fn resolve_member_roles(member: &User, role_map: &HashMap<&str, &Role>) -> Vec<Role> {
        member
            .roles
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|r| {
                role_map
                    .get(r.id.as_str())
                    .copied()
                    .cloned()
                    .unwrap_or_else(|| r.clone())
            })
            .filter(|r| r.name != "@everyone")
            .collect()
    }

    fn member_role_color(roles: &[Role]) -> Option<u32> {
        let mut sorted: Vec<&Role> = roles.iter().collect();
        sorted.sort_by(|a, b| b.position.cmp(&a.position));
        sorted
            .into_iter()
            .find_map(|r| Self::parse_hex_color(&r.color))
    }

    fn render_section_header(title: String, top_margin: f32) -> Div {
        div()
            .mt(px(top_margin))
            .px(px(8.0))
            .pb(px(4.0))
            .text_color(rgb(TEXT_MUTED))
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .child(title)
    }

    fn render_dm_group_members(
        &self,
        group: DMGroup,
        speaking_ids: &[String],
        base_url: &str,
        self_user_id: Option<&str>,
    ) -> AnyElement {
        let mut online: Vec<User> = Vec::new();
        let mut offline: Vec<User> = Vec::new();
        for m in group.members {
            if m.status == UserStatus::Offline {
                offline.push(m);
            } else {
                online.push(m);
            }
        }

        let mut container = div()
            .id("member-list-scroll")
            .w_full()
            .h_full()
            .bg(rgb(BG_DARKER))
            .border_l_1()
            .border_color(rgba(BORDER_SUBTLE))
            .px(px(10.0))
            .py(px(14.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.0));

        if !online.is_empty() {
            container = container.child(Self::render_section_header(
                format!("DISPONÍVEL — {}", online.len()),
                0.0,
            ));
            for m in online {
                let is_speaking = speaking_ids.iter().any(|id| id == &m.id);
                let is_owner = group.owner_id == m.id;
                container = container.child(self.render_member_row(
                    m,
                    None,
                    self_user_id,
                    is_owner,
                    None,
                    is_speaking,
                    false,
                    base_url,
                ));
            }
        }

        if !offline.is_empty() {
            container = container.child(Self::render_section_header(
                format!("OFFLINE — {}", offline.len()),
                12.0,
            ));
            for m in offline {
                let is_owner = group.owner_id == m.id;
                container = container.child(self.render_member_row(
                    m,
                    None,
                    self_user_id,
                    is_owner,
                    None,
                    false,
                    true,
                    base_url,
                ));
            }
        }

        container.into_any_element()
    }
}

impl Render for MemberList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (active_view, guild_opt, dm_groups, speaking_ids, base_url, self_user_id) = {
            let b = self.bridge.read(cx);
            (
                b.active_view.clone(),
                b.active_guild().cloned(),
                b.snapshot.dm_groups.clone(),
                b.speaking_user_ids.clone(),
                b.base_url.clone(),
                b.snapshot.current_user.as_ref().map(|u| u.id.clone()),
            )
        };

        if let ActiveView::DmGroup { group_id } = active_view {
            if let Some(group) = dm_groups.into_iter().find(|g| g.id == group_id) {
                return self.render_dm_group_members(
                    group,
                    &speaking_ids,
                    &base_url,
                    self_user_id.as_deref(),
                );
            }
            return div()
                .w_full()
                .h_full()
                .bg(rgb(BG_DARKER))
                .into_any_element();
        }

        let Some(guild) = guild_opt else {
            return div()
                .w_full()
                .h_full()
                .bg(rgb(BG_DARKER))
                .into_any_element();
        };

        let mut role_map: HashMap<&str, &Role> = HashMap::new();
        for r in &guild.roles {
            role_map.entry(r.id.as_str()).or_insert(r);
        }

        let mut hoisted_roles: Vec<&Role> = role_map
            .values()
            .copied()
            .filter(|r| r.hoist.unwrap_or(false) && r.name != "@everyone")
            .collect();
        hoisted_roles.sort_by(|a, b| b.position.cmp(&a.position));

        let mut hoisted_buckets: HashMap<&str, Vec<(User, Option<u32>)>> = HashMap::new();
        let mut general_online: Vec<(User, Option<u32>)> = Vec::new();
        let mut offline: Vec<(User, Option<u32>)> = Vec::new();

        for member in &guild.members {
            let resolved_roles = Self::resolve_member_roles(member, &role_map);
            let name_color = Self::member_role_color(&resolved_roles);
            if member.status == UserStatus::Offline {
                offline.push((member.clone(), name_color));
                continue;
            }
            let top_hoisted = resolved_roles
                .iter()
                .filter(|r| r.hoist.unwrap_or(false))
                .max_by_key(|r| r.position);
            if let Some(hr) = top_hoisted {
                if let Some(role_ref) = role_map.get(hr.id.as_str()) {
                    hoisted_buckets
                        .entry(role_ref.id.as_str())
                        .or_default()
                        .push((member.clone(), name_color));
                    continue;
                }
            }
            general_online.push((member.clone(), name_color));
        }

        let mut container = div()
            .id("member-list-scroll")
            .w_full()
            .h_full()
            .bg(rgb(BG_DARKER))
            .border_l_1()
            .border_color(rgba(BORDER_SUBTLE))
            .px(px(10.0))
            .py(px(14.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.0));

        let mut has_previous_section = false;

        for role in hoisted_roles {
            let Some(members_in_role) = hoisted_buckets.remove(role.id.as_str()) else {
                continue;
            };
            if members_in_role.is_empty() {
                continue;
            }
            container = container.child(Self::render_section_header(
                format!("{} — {}", role.name.to_uppercase(), members_in_role.len()),
                if has_previous_section { 12.0 } else { 0.0 },
            ));
            has_previous_section = true;

            for (m, name_color) in members_in_role {
                let is_speaking = speaking_ids.iter().any(|id| id == &m.id);
                let is_owner = guild.owner_id == m.id;
                container = container.child(self.render_member_row(
                    m,
                    Some(&guild.id),
                    self_user_id.as_deref(),
                    is_owner,
                    name_color,
                    is_speaking,
                    false,
                    &base_url,
                ));
            }
        }

        if !general_online.is_empty() {
            container = container.child(Self::render_section_header(
                format!("DISPONÍVEL — {}", general_online.len()),
                if has_previous_section { 12.0 } else { 0.0 },
            ));
            has_previous_section = true;
            for (m, name_color) in general_online {
                let is_speaking = speaking_ids.iter().any(|id| id == &m.id);
                let is_owner = guild.owner_id == m.id;
                container = container.child(self.render_member_row(
                    m,
                    Some(&guild.id),
                    self_user_id.as_deref(),
                    is_owner,
                    name_color,
                    is_speaking,
                    false,
                    &base_url,
                ));
            }
        }

        if !offline.is_empty() {
            container = container.child(Self::render_section_header(
                format!("OFFLINE — {}", offline.len()),
                if has_previous_section { 12.0 } else { 0.0 },
            ));
            for (m, name_color) in offline {
                let is_owner = guild.owner_id == m.id;
                container = container.child(self.render_member_row(
                    m,
                    Some(&guild.id),
                    self_user_id.as_deref(),
                    is_owner,
                    name_color,
                    false,
                    true,
                    &base_url,
                ));
            }
        }

        container.into_any_element()
    }
}

impl MemberList {
    #[allow(clippy::too_many_arguments)]
    fn render_member_row(
        &self,
        member: User,
        guild_id: Option<&str>,
        self_user_id: Option<&str>,
        is_owner: bool,
        name_color: Option<u32>,
        is_speaking: bool,
        is_offline: bool,
        base_url: &str,
    ) -> impl IntoElement {
        let name = member
            .display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&member.username)
            .to_string();

        let is_muted = member
            .muted_until
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let is_self = self_user_id == Some(member.id.as_str());

        // Requirement: hide custom_status (and custom_activity) when offline/invisible!
        let subtitle: Option<String> = if is_offline {
            None
        } else if let Some(ref act) = member.custom_activity {
            Some(format!("Jogando {}", act.name))
        } else {
            member
                .custom_status
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };

        let bridge_profile = self.bridge.clone();
        let bridge_ctx = self.bridge.clone();
        let member_for_click = member.clone();
        let member_for_ctx = member.clone();
        let guild_id_owned = guild_id.map(str::to_string);

        let display_color = if is_offline {
            rgb(TEXT_MUTED)
        } else if let Some(hex) = name_color {
            rgb(hex)
        } else {
            rgb(TEXT_PRIMARY)
        };

        let mut name_row = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .overflow_hidden()
            .child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(display_color)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name.clone()),
            );

        if is_owner {
            name_row = name_row.child(svg_icon("icons/crown.svg", 12.0, rgb(IDLE_YELLOW)));
        }
        if is_muted {
            name_row = name_row.child(svg_icon("icons/volume-x.svg", 12.0, rgb(DND_RED)));
        }

        let mut text_col = div().flex_1().overflow_hidden().flex().flex_col().child(name_row);

        if let Some(sub) = subtitle {
            text_col = text_col.child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child(sub),
            );
        }

        div()
            .id(SharedString::from(format!("member-row-{}", member.id)))
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .opacity(if is_offline { 0.55 } else { 1.0 })
            .flex()
            .items_center()
            .gap(px(10.0))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_HOVER)))
            .on_click(move |ev, _, cx| {
                let user = member_for_click.clone();
                let pos = ev.position();
                bridge_profile.update(cx, |b, cx| {
                    b.open_user_profile(user, Some((f32::from(pos.x), f32::from(pos.y))), cx);
                });
            })
            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let mut entries = vec![
                    ContextMenuEntry::Item {
                        label: "Ver Perfil".to_string(),
                        icon: Some("icons/users.svg"),
                        destructive: false,
                        action: ContextMenuAction::OpenUserProfile(member_for_ctx.clone()),
                    },
                    ContextMenuEntry::Item {
                        label: "Enviar Mensagem".to_string(),
                        icon: Some("icons/message-square.svg"),
                        destructive: false,
                        action: ContextMenuAction::OpenDmWithUser(member_for_ctx.id.clone()),
                    },
                ];

                if let Some(ref gid) = guild_id_owned {
                    if !is_self {
                        entries.push(ContextMenuEntry::Separator);
                        entries.push(ContextMenuEntry::Item {
                            label: "Silenciar (5 min)".to_string(),
                            icon: Some("icons/volume-x.svg"),
                            destructive: false,
                            action: ContextMenuAction::MuteMember {
                                guild_id: gid.clone(),
                                user_id: member_for_ctx.id.clone(),
                                duration_secs: 300,
                            },
                        });
                        entries.push(ContextMenuEntry::Item {
                            label: "Expulsar".to_string(),
                            icon: Some("icons/x.svg"),
                            destructive: true,
                            action: ContextMenuAction::KickMember {
                                guild_id: gid.clone(),
                                user_id: member_for_ctx.id.clone(),
                            },
                        });
                        entries.push(ContextMenuEntry::Item {
                            label: "Banir".to_string(),
                            icon: Some("icons/trash-2.svg"),
                            destructive: true,
                            action: ContextMenuAction::BanMember {
                                guild_id: gid.clone(),
                                user_id: member_for_ctx.id.clone(),
                            },
                        });
                    }
                }

                entries.push(ContextMenuEntry::Separator);
                entries.push(ContextMenuEntry::Item {
                    label: "Copiar ID".to_string(),
                    icon: Some("icons/copy.svg"),
                    destructive: false,
                    action: ContextMenuAction::CopyText(member_for_ctx.id.clone()),
                });

                bridge_ctx.update(cx, |b, cx| {
                    b.open_context_menu((f32::from(pos.x), f32::from(pos.y)), entries, cx);
                });
            })
            .child(avatar_circle(
                &name,
                member
                    .avatar_url
                    .as_deref()
                    .map(|u| resolve_media_url(base_url, u))
                    .as_deref(),
                32.0,
                is_speaking,
                Some(member.status),
            ))
            .child(text_col)
    }
}

// ============================================================================
// UserBar (Avatar w/ speaking ring, Game Activity w/ gray elapsed, Voice bar)
// ============================================================================

pub struct UserBar {
    bridge: Entity<AppBridge>,
    show_status_menu: bool,
    _sub: Subscription,
    _activity_timer: Option<Task<()>>,
}

impl UserBar {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |this, _, cx| {
            this.sync_activity_timer(cx);
            cx.notify();
        });
        let mut bar = Self {
            bridge,
            show_status_menu: false,
            _sub: sub,
            _activity_timer: None,
        };
        bar.sync_activity_timer(cx);
        bar
    }

    fn set_user_status(&mut self, status: UserStatus, cx: &mut Context<Self>) {
        self.show_status_menu = false;
        let (core, rt) = self.bridge.update(cx, |b, cx| {
            if let Some(ref mut user) = b.snapshot.current_user {
                user.status = status;
            }
            cx.notify();
            (Arc::clone(&b.core), b.rt.clone())
        });

        let task = rt.spawn(async move {
            core.update_presence(Some(status), None, None)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            match task.await {
                Ok(Ok(_)) => {
                    let _ = this.update(cx, |bar, cx| {
                        bar.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    });
                }
                Ok(Err(err)) => tracing::warn!("set_user_status failed: {err}"),
                Err(err) => tracing::warn!("set_user_status join failed: {err}"),
            }
        })
        .detach();
    }

    fn has_active_activity(bridge: &AppBridge) -> bool {
        bridge.detected_activity.is_some()
            || bridge
                .snapshot
                .current_user
                .as_ref()
                .and_then(|u| u.custom_activity.as_ref())
                .is_some()
    }

    fn sync_activity_timer(&mut self, cx: &mut Context<Self>) {
        let active = Self::has_active_activity(self.bridge.read(cx));
        if active && self._activity_timer.is_none() {
            let task = cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_secs(1))
                    .await;
                let keep_going = this
                    .update(cx, |bar, cx| {
                        let still_active = Self::has_active_activity(bar.bridge.read(cx));
                        if !still_active {
                            bar._activity_timer = None;
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            });
            self._activity_timer = Some(task);
        } else if !active {
            self._activity_timer = None;
        }
    }

    fn format_elapsed(start_ms_or_sec: u64) -> String {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let start_secs = if start_ms_or_sec > 1_000_000_000_000 {
            start_ms_or_sec / 1000
        } else {
            start_ms_or_sec
        };
        let elapsed = now_secs.saturating_sub(start_secs);
        let hours = elapsed / 3600;
        let mins = (elapsed % 3600) / 60;
        let secs = elapsed % 60;
        if hours > 0 {
            format!("{hours:02}:{mins:02}:{secs:02}")
        } else {
            format!("{mins:02}:{secs:02}")
        }
    }

    fn voice_channel_label(bridge: &AppBridge, channel_id: &str) -> String {
        for g in &bridge.snapshot.guilds {
            if let Some(ch) = g.channels.iter().find(|c| c.id == channel_id) {
                return format!("{} / {}", ch.name, g.name);
            }
        }
        "Canal de Voz".to_string()
    }
}

impl Render for UserBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            user_opt,
            active_voice_id,
            voice_label,
            voice_error,
            muted,
            deafened,
            cam_on,
            screenshare_on,
            activity_info,
            is_speaking,
            base_url,
        ) = {
            let b = self.bridge.read(cx);
            let user_opt = b.snapshot.current_user.clone();
            let is_speaking = user_opt
                .as_ref()
                .map(|u| b.is_user_speaking(&u.id))
                .unwrap_or(false);
            let voice_label = b
                .snapshot
                .active_voice_channel_id
                .as_deref()
                .map(|cid| Self::voice_channel_label(b, cid));

            let activity_info: Option<(String, Option<String>)> = if let Some(ref det) = b.detected_activity {
                Some((
                    det.name.clone(),
                    Some(Self::format_elapsed(det.start_time)),
                ))
            } else if let Some(ref u) = user_opt {
                u.custom_activity.as_ref().map(|act| {
                    let elapsed = act
                        .start_time
                        .filter(|&t| t > 0)
                        .map(|t| Self::format_elapsed(t as u64));
                    (act.name.clone(), elapsed)
                })
            } else {
                None
            };

            (
                user_opt,
                b.snapshot.active_voice_channel_id.clone(),
                voice_label,
                b.voice_error.clone(),
                b.snapshot.voice_muted,
                b.snapshot.voice_deafened,
                b.voice_camera_on,
                b.snapshot.voice_screensharing,
                activity_info,
                is_speaking,
                b.base_url.clone(),
            )
        };

        let mut card = div()
            .mx(px(6.0))
            .mb(px(6.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARKEST))
            .border_1()
            .border_color(rgba(0xffffff0f))
            .overflow_hidden()
            .flex()
            .flex_col();

        if let Some(err) = voice_error {
            let bridge_clear = self.bridge.clone();
            card = card.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(6.0))
                    .bg(rgba(0xda373c22))
                    .border_b_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_color(rgb(DND_RED))
                            .text_xs()
                            .child(err),
                    )
                    .child(
                        div()
                            .id("userbar-voice-err-dismiss")
                            .p(px(2.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(move |_, _, cx| {
                                bridge_clear.update(cx, |b, cx| {
                                    b.voice_error = None;
                                    cx.notify();
                                });
                            })
                            .child(svg_icon("icons/x.svg", 12.0, rgb(TEXT_SECONDARY))),
                    ),
            );
        }

        // 1. Voice connection bar
        if active_voice_id.is_some() {
            let bridge_cam = self.bridge.clone();
            let bridge_screen = self.bridge.clone();
            let bridge_disc = self.bridge.clone();
            let next_cam = !cam_on;

            card = card.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(rgba(0xffffff0f))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_color(rgb(SPEAKING_GREEN))
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Voz Conectada"),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_size(px(11.0))
                                    .child(voice_label.unwrap_or_default()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(
                                svg_icon_button(
                                    "voice-cam-btn",
                                    if cam_on {
                                        "icons/video.svg"
                                    } else {
                                        "icons/video-off.svg"
                                    },
                                    cam_on,
                                    false,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_cam.update(cx, |b, cx| {
                                        b.toggle_camera(next_cam, cx);
                                    });
                                }),
                            )
                            .child(
                                svg_icon_button(
                                    "voice-screen-btn",
                                    "icons/monitor.svg",
                                    screenshare_on,
                                    false,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_screen.update(cx, |b, cx| {
                                        b.open_modal(ActiveModal::ScreenShare, cx);
                                    });
                                }),
                            )
                            .child(
                                svg_icon_button(
                                    "voice-disc-btn",
                                    "icons/phone-off.svg",
                                    false,
                                    true,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_disc.update(cx, |b, cx| {
                                        b.leave_voice(cx);
                                    });
                                }),
                            ),
                    ),
            );
        }

        // 2. Game activity preview bar (with GRAY elapsed time)
        if let Some((game_name, elapsed_opt)) = activity_info {
            let mut act_row = div()
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(rgba(0xffffff0f))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_1()
                        .overflow_hidden()
                        .child(svg_icon("icons/gamepad-2.svg", 13.0, rgb(TEXT_SECONDARY)))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(rgb(TEXT_SECONDARY))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("Jogando {game_name}")),
                        ),
                );

            if let Some(elapsed) = elapsed_opt {
                act_row = act_row.child(
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .text_size(px(11.0))
                        .flex_shrink_0()
                        .child(elapsed),
                );
            }

            card = card.child(act_row);
        }

        // 3. Quick status popover menu + local user row
        if let Some(user) = user_opt {
            if self.show_status_menu {
                let mut status_menu = div()
                    .w_full()
                    .p(px(6.0))
                    .border_b_1()
                    .border_color(rgba(0xffffff0f))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .text_color(rgb(TEXT_MUTED))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .child("DEFINIR STATUS"),
                    );

                let status_options = [
                    (UserStatus::Online, "Disponível", "status-opt-online"),
                    (UserStatus::Idle, "Ausente", "status-opt-idle"),
                    (UserStatus::Dnd, "Não Perturbe", "status-opt-dnd"),
                    (UserStatus::Offline, "Invisível", "status-opt-offline"),
                ];

                for (st, label, btn_id) in status_options {
                    let is_current = user.status == st;
                    let mut row = div()
                        .id(btn_id)
                        .w_full()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(if is_current {
                            rgb(BG_ACTIVE)
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_user_status(st, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(status_color(st)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(label),
                                ),
                        );

                    if is_current {
                        row = row.child(svg_icon("icons/check.svg", 13.0, rgb(BRAND)));
                    }

                    status_menu = status_menu.child(row);
                }

                let bridge_profile = self.bridge.clone();
                let user_for_profile = user.clone();
                status_menu = status_menu
                    .child(
                        div()
                            .w_full()
                            .h(px(1.0))
                            .my(px(2.0))
                            .bg(rgba(0xffffff0f)),
                    )
                    .child(
                        div()
                            .id("userbar-view-profile-btn")
                            .w_full()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                this.show_status_menu = false;
                                let u = user_for_profile.clone();
                                let pos = ev.position();
                                bridge_profile.update(cx, |b, cx| {
                                    b.open_user_profile(
                                        u,
                                        Some((f32::from(pos.x), f32::from(pos.y))),
                                        cx,
                                    );
                                });
                                cx.notify();
                            }))
                            .child(svg_icon("icons/users.svg", 13.0, rgb(TEXT_SECONDARY)))
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Ver Perfil"),
                            ),
                    );

                card = card.child(status_menu);
            }

            let display = user
                .display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&user.username)
                .to_string();
            let sub_status = if user.status != UserStatus::Offline {
                user.custom_status
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| status_label(user.status).to_string())
            } else {
                status_label(user.status).to_string()
            };

            let bridge_mute = self.bridge.clone();
            let bridge_deaf = self.bridge.clone();
            let bridge_settings = self.bridge.clone();

            card = card.child(
                div()
                    .w_full()
                    .h(px(54.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("userbar-profile-btn")
                            .flex_1()
                            .px(px(4.0))
                            .py(px(4.0))
                            .rounded(px(8.0))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_status_menu = !this.show_status_menu;
                                cx.notify();
                            }))
                            .child(avatar_circle(
                                &display,
                                user.avatar_url
                                    .as_deref()
                                    .map(|u| resolve_media_url(&base_url, u))
                                    .as_deref(),
                                34.0,
                                is_speaking,
                                Some(user.status),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(display),
                                    )
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_size(px(11.0))
                                            .child(sub_status),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(
                                svg_icon_button(
                                    "userbar-mute-btn",
                                    if muted {
                                        "icons/mic-off.svg"
                                    } else {
                                        "icons/mic.svg"
                                    },
                                    false,
                                    muted,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_mute.update(cx, |b, cx| b.toggle_mute(cx));
                                }),
                            )
                            .child(
                                svg_icon_button(
                                    "userbar-deaf-btn",
                                    if deafened {
                                        "icons/headphone-off.svg"
                                    } else {
                                        "icons/headphones.svg"
                                    },
                                    false,
                                    deafened,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_deaf.update(cx, |b, cx| b.toggle_deafen(cx));
                                }),
                            )
                            .child(
                                svg_icon_button(
                                    "userbar-settings-btn",
                                    "icons/settings.svg",
                                    false,
                                    false,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_settings.update(cx, |b, cx| {
                                        b.open_modal(ActiveModal::Settings, cx);
                                    });
                                }),
                            ),
                    ),
            );
        }

        div().w_full().flex_shrink_0().child(card)
    }
}
