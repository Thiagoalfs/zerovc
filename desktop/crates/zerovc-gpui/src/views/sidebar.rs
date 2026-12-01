use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    div, img, px, rgb, rgba, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Subscription, Task, Window,
};
use zerovc_core::types::{Channel, ChannelType, Guild, User, UserStatus, VoiceSession};

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::theme::{
    avatar_accent, avatar_circle, icon_button, initials_for, pill_badge, resolve_media_url,
    status_label, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST, BG_HOVER, BG_USER_BAR,
    BORDER_SUBTLE, BRAND, DND_RED, SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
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
        let (guilds, active_view, selected_guild_id, base_url) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.guilds.clone(),
                b.active_view.clone(),
                b.selected_guild_id.clone(),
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
                "DM",
                None,
                is_home_active,
                if is_home_active { BRAND } else { BG_DARK },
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
                initials,
                resolved_icon.as_deref(),
                is_active,
                accent,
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
                .text_color(rgb(SPEAKING_GREEN))
                .text_xl()
                .font_weight(FontWeight::BOLD)
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| {
                    s.bg(rgb(SPEAKING_GREEN))
                        .text_color(rgb(TEXT_PRIMARY))
                        .rounded(px(16.0))
                })
                .on_click(move |_, _, cx| {
                    bridge_create.update(cx, |b, cx| {
                        b.open_modal(ActiveModal::CreateServer, cx);
                    });
                })
                .child("+"),
        )
    }
}

fn render_rail_item(
    id: impl Into<gpui::ElementId>,
    fallback_label: impl Into<SharedString>,
    icon_url: Option<&str>,
    is_active: bool,
    bg_hex: u32,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    let label = fallback_label.into();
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
        .child(label);

    if let Some(url) = icon_url.map(str::trim).filter(|u| !u.is_empty()) {
        icon_box = icon_box.child(
            img(url.to_string())
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Cover),
        );
    }

    let mut row = div()
        .w_full()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(icon_box);

    if is_active {
        row = row.child(
            div()
                .absolute()
                .left(px(0.0))
                .w(px(4.0))
                .h(px(32.0))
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
    _sub: Subscription,
}

impl ChannelList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self { bridge, _sub: sub }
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

        let header = div()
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        icon_button("ch-invite-btn", "👤+", false, false).on_click(
                            move |_, _, cx| {
                                bridge_invite.update(cx, |b, cx| {
                                    b.open_modal(ActiveModal::Invite, cx);
                                });
                            },
                        ),
                    )
                    .child(
                        icon_button("ch-add-btn", "+", false, false).on_click(move |_, _, cx| {
                            bridge_create_ch.update(cx, |b, cx| {
                                b.open_modal(ActiveModal::CreateChannel, cx);
                            });
                        }),
                    )
                    .child(
                        icon_button("ch-srv-settings-btn", "⚙", false, false).on_click(
                            move |_, _, cx| {
                                bridge_settings.update(cx, |b, cx| {
                                    b.open_modal(ActiveModal::ServerSettings, cx);
                                });
                            },
                        ),
                    ),
            );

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
            body = body.child(
                div()
                    .mt(px(12.0))
                    .mb(px(4.0))
                    .px(px(8.0))
                    .text_color(rgb(TEXT_MUTED))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .child(cat.name.to_uppercase()),
            );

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

        let guild_id = guild.id.clone();
        let channel_id = channel.id.clone();
        let bridge_click = self.bridge.clone();

        let prefix = if is_voice { "🔊" } else { "#" };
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .flex_1()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_color(if is_selected && is_voice {
                                rgb(SPEAKING_GREEN)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .text_sm()
                            .child(prefix),
                    )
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
                    ),
            );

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
                    state_icons = state_icons.child(
                        div()
                            .text_color(rgb(DND_RED))
                            .text_xs()
                            .child("🔇"),
                    );
                }
                if vs.is_deafened || vs.server_deafened.unwrap_or(false) {
                    state_icons = state_icons.child(
                        div()
                            .text_color(rgb(DND_RED))
                            .text_xs()
                            .child("🔕"),
                    );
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
            .rounded(px(6.0))
            .bg(if is_friends_active {
                rgb(BG_ACTIVE)
            } else {
                rgba(0x00000000)
            })
            .flex()
            .items_center()
            .justify_between()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_HOVER)))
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
                    .child(div().text_sm().child("👥"))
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
                    .text_color(rgb(TEXT_MUTED))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .child("MENSAGENS DIRETAS"),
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
// MemberList (Online / Offline sections; hides custom_status when offline!)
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
}

impl Render for MemberList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (guild_opt, speaking_ids, base_url) = {
            let b = self.bridge.read(cx);
            (
                b.active_guild().cloned(),
                b.speaking_user_ids.clone(),
                b.base_url.clone(),
            )
        };

        let Some(guild) = guild_opt else {
            return div()
                .w_full()
                .h_full()
                .bg(rgb(BG_DARKER))
                .into_any_element();
        };

        let mut online: Vec<User> = Vec::new();
        let mut offline: Vec<User> = Vec::new();
        for member in guild.members {
            if member.status == UserStatus::Offline {
                offline.push(member);
            } else {
                online.push(member);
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
            container = container.child(
                div()
                    .px(px(8.0))
                    .pb(px(4.0))
                    .text_color(rgb(TEXT_MUTED))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("DISPONÍVEL — {}", online.len())),
            );
            for m in online {
                let is_speaking = speaking_ids.iter().any(|id| id == &m.id);
                container = container.child(self.render_member_row(m, is_speaking, false, &base_url));
            }
        }

        if !offline.is_empty() {
            container = container.child(
                div()
                    .mt(px(12.0))
                    .px(px(8.0))
                    .pb(px(4.0))
                    .text_color(rgb(TEXT_MUTED))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("OFFLINE — {}", offline.len())),
            );
            for m in offline {
                container = container.child(self.render_member_row(m, false, true, &base_url));
            }
        }

        container.into_any_element()
    }
}

impl MemberList {
    fn render_member_row(
        &self,
        member: User,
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
        let member_for_click = member.clone();

        let mut text_col = div().flex_1().overflow_hidden().flex().flex_col().child(
            div()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(if is_offline {
                    rgb(TEXT_MUTED)
                } else {
                    rgb(TEXT_PRIMARY)
                })
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(name.clone()),
        );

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
            .on_click(move |_, _, cx| {
                let user = member_for_click.clone();
                bridge_profile.update(cx, |b, cx| {
                    b.open_modal(ActiveModal::UserProfile(user), cx);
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
            _sub: sub,
            _activity_timer: None,
        };
        bar.sync_activity_timer(cx);
        bar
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

        let mut wrapper = div()
            .w_full()
            .bg(rgb(BG_USER_BAR))
            .border_t_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .flex_shrink_0();

        if let Some(err) = voice_error {
            let bridge_clear = self.bridge.clone();
            wrapper = wrapper.child(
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
                            .px(px(4.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                            .on_click(move |_, _, cx| {
                                bridge_clear.update(cx, |b, cx| {
                                    b.voice_error = None;
                                    cx.notify();
                                });
                            })
                            .child("✕"),
                    ),
            );
        }

        // 1. Voice connection bar
        if active_voice_id.is_some() {
            let bridge_cam = self.bridge.clone();
            let bridge_screen = self.bridge.clone();
            let bridge_disc = self.bridge.clone();
            let next_cam = !cam_on;

            wrapper = wrapper.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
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
                                icon_button("voice-cam-btn", "📷", cam_on, false).on_click(
                                    move |_, _, cx| {
                                        bridge_cam.update(cx, |b, cx| {
                                            b.toggle_camera(next_cam, cx);
                                        });
                                    },
                                ),
                            )
                            .child(
                                icon_button("voice-screen-btn", "🖥", screenshare_on, false)
                                    .on_click(move |_, _, cx| {
                                        bridge_screen.update(cx, |b, cx| {
                                            b.open_modal(ActiveModal::ScreenShare, cx);
                                        });
                                    }),
                            )
                            .child(
                                icon_button("voice-disc-btn", "📞", false, true).on_click(
                                    move |_, _, cx| {
                                        bridge_disc.update(cx, |b, cx| {
                                            b.leave_voice(cx);
                                        });
                                    },
                                ),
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
                .bg(rgb(BG_DARKEST))
                .border_b_1()
                .border_color(rgba(BORDER_SUBTLE))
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
                        .child(div().text_xs().child("🎮"))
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

            wrapper = wrapper.child(act_row);
        }

        // 3. Local user avatar (with green speaking ring when speaking) + mic/deafen/settings
        if let Some(user) = user_opt {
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
            let bridge_profile = self.bridge.clone();
            let user_for_profile = user.clone();

            wrapper = wrapper.child(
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
                            .rounded(px(6.0))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(move |_, _, cx| {
                                let u = user_for_profile.clone();
                                bridge_profile.update(cx, |b, cx| {
                                    b.open_modal(ActiveModal::UserProfile(u), cx);
                                });
                            })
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
                                icon_button(
                                    "userbar-mute-btn",
                                    if muted { "🔇" } else { "🎤" },
                                    false,
                                    muted,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_mute.update(cx, |b, cx| b.toggle_mute(cx));
                                }),
                            )
                            .child(
                                icon_button(
                                    "userbar-deaf-btn",
                                    if deafened { "🔕" } else { "🎧" },
                                    false,
                                    deafened,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_deaf.update(cx, |b, cx| b.toggle_deafen(cx));
                                }),
                            )
                            .child(
                                icon_button("userbar-settings-btn", "⚙", false, false).on_click(
                                    move |_, _, cx| {
                                        bridge_settings.update(cx, |b, cx| {
                                            b.open_modal(ActiveModal::Settings, cx);
                                        });
                                    },
                                ),
                            ),
                    ),
            );
        }

        wrapper
    }
}
