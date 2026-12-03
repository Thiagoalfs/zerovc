use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, point, px, rgb, rgba, AnyElement, AppContext, BoxShadow, ClickEvent, Context, Div,
    Entity, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
};
use zerovc_core::events::CoreEvent;
use zerovc_core::types::{User, VoiceJoinResponse};
use zerovc_media::{AudioInputConfig, BridgeParticipant, MediaEvent};

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::modals::context_menu::{ContextMenuAction, ContextMenuEntry};
use crate::permissions::{can_moderate_member, BAN_MEMBERS, KICK_MEMBERS, MUTE_MEMBERS};
use crate::theme::{
    avatar_accent, avatar_circle, icon_circle_button, pill_badge, resolve_media_url, svg_icon,
    svg_icon_button, ThemePalette, DND_RED, IDLE_YELLOW, SPEAKING_GREEN,
};
use crate::video::VideoSurfaceView;

#[derive(Debug, Clone)]
struct StageParticipant {
    user_id: String,
    display_name: String,
    avatar_url: Option<String>,
    is_local: bool,
    is_connecting: bool,
    is_speaking: bool,
    is_muted: bool,
    is_deafened: bool,
    is_camera_on: bool,
    is_screensharing: bool,
    has_screen_audio: bool,
}

fn strip_screenshare_prefix(identity: &str) -> &str {
    identity.strip_prefix("screenshare:").unwrap_or(identity)
}

/// Computes a subtle deterministic dark card tint from a user seed.
fn card_tint_bg(seed: &str) -> u32 {
    let accent = avatar_accent(seed);
    let r = ((accent >> 16) & 0xFF) as f32;
    let g = ((accent >> 8) & 0xFF) as f32;
    let b = (accent & 0xFF) as f32;
    // Blend 16% accent with 84% #131518 so cards look distinct yet subtle.
    let mix = |c: f32, base: f32| -> u32 { (c * 0.16 + base * 0.84).round().clamp(0.0, 255.0) as u32 };
    (mix(r, 0x13 as f32) << 16) | (mix(g, 0x15 as f32) << 8) | mix(b, 0x18 as f32)
}

fn find_user_in_bridge(bridge: &AppBridge, user_id: &str) -> Option<User> {
    if let Some(ref me) = bridge.snapshot.current_user {
        if me.id == user_id {
            return Some(me.clone());
        }
    }
    for g in &bridge.snapshot.guilds {
        if let Some(m) = g.members.iter().find(|m| m.id == user_id) {
            return Some(m.clone());
        }
    }
    for r in &bridge.snapshot.dm_rooms {
        if r.recipient.id == user_id {
            return Some(r.recipient.clone());
        }
    }
    for dg in &bridge.snapshot.dm_groups {
        if let Some(m) = dg.members.iter().find(|m| m.id == user_id) {
            return Some(m.clone());
        }
    }
    for list in bridge.snapshot.voice_states_by_channel.values() {
        if let Some(vs) = list.iter().find(|vs| vs.user_id == user_id) {
            return Some(vs.user.clone());
        }
    }
    None
}

fn active_voice_guild_id(bridge: &AppBridge) -> Option<String> {
    let cid = bridge.voice_target_channel_id()?;
    bridge
        .snapshot
        .guilds
        .iter()
        .find(|g| g.channels.iter().any(|c| c.id == cid))
        .map(|g| g.id.clone())
}

fn connecting_channel_label(bridge: &AppBridge) -> Option<String> {
    let cid = bridge.voice_connecting_channel_id.as_deref()?;
    for g in &bridge.snapshot.guilds {
        if let Some(ch) = g.channels.iter().find(|c| c.id == cid) {
            return Some(format!("{} — {}", ch.name, g.name));
        }
    }
    Some("Canal de voz".to_string())
}

fn build_stage_participants(
    bridge: &AppBridge,
    live_participants: &[BridgeParticipant],
    deafened_identities: &[String],
) -> Vec<StageParticipant> {
    let local_user = bridge.snapshot.current_user.as_ref();
    let local_id = local_user.map(|u| u.id.as_str()).unwrap_or("");
    let target_channel_id = bridge.voice_target_channel_id();
    let is_voice_connecting = bridge.is_voice_connecting();

    let mut sessions_by_uid = HashMap::new();
    if let Some(cid) = target_channel_id {
        if let Some(list) = bridge.snapshot.voice_states_by_channel.get(cid) {
            for vs in list {
                sessions_by_uid.insert(vs.user_id.clone(), vs.clone());
            }
        } else {
            for g in &bridge.snapshot.guilds {
                if let Some(ch) = g.channels.iter().find(|c| c.id == cid) {
                    if let Some(ref list) = ch.voice_sessions {
                        for vs in list {
                            sessions_by_uid.insert(vs.user_id.clone(), vs.clone());
                        }
                    }
                    break;
                }
            }
        }
    }

    let mut by_uid: HashMap<String, StageParticipant> = HashMap::new();

    for (uid, vs) in &sessions_by_uid {
        let is_local = uid == local_id;
        let is_connecting = is_local && is_voice_connecting;
        let name = vs
            .user
            .display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&vs.user.username)
            .to_string();
        let avatar_url = vs
            .user
            .avatar_url
            .as_deref()
            .map(|u| resolve_media_url(&bridge.base_url, u))
            .filter(|s| !s.is_empty());

        let is_muted = if is_local {
            bridge.snapshot.voice_muted || vs.server_muted.unwrap_or(false)
        } else {
            vs.is_muted || vs.server_muted.unwrap_or(false)
        };
        let is_deafened = if is_local {
            bridge.snapshot.voice_deafened || vs.server_deafened.unwrap_or(false)
        } else {
            vs.is_deafened
                || vs.server_deafened.unwrap_or(false)
                || deafened_identities.iter().any(|id| id == uid)
        };

        let is_speaking =
            !is_connecting && !is_muted && !is_deafened && bridge.is_user_speaking(uid);

        by_uid.insert(
            uid.clone(),
            StageParticipant {
                user_id: uid.clone(),
                display_name: name,
                avatar_url,
                is_local,
                is_connecting,
                is_speaking,
                is_muted,
                is_deafened,
                is_camera_on: if is_local && !is_connecting {
                    bridge.voice_camera_on
                } else {
                    false
                },
                is_screensharing: if is_local {
                    !is_connecting && (bridge.snapshot.voice_screensharing || vs.is_screensharing)
                } else {
                    vs.is_screensharing
                },
                has_screen_audio: false,
            },
        );
    }

    if !is_voice_connecting {
        for lp in live_participants {
            let owner = strip_screenshare_prefix(&lp.identity).to_string();
            let is_screenshare_bot = lp.identity.starts_with("screenshare:");
            let is_local = lp.is_local || (!local_id.is_empty() && owner == local_id);

            let entry = by_uid.entry(owner.clone()).or_insert_with(|| {
                let fallback_user = bridge
                    .snapshot
                    .guilds
                    .iter()
                    .flat_map(|g| g.members.iter())
                    .find(|m| m.id == owner);
                let display_name = if let Some(u) = fallback_user {
                    u.display_name
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&u.username)
                        .to_string()
                } else if !lp.name.trim().is_empty() {
                    lp.name.clone()
                } else {
                    owner.clone()
                };
                let avatar_url = fallback_user
                    .and_then(|u| u.avatar_url.as_deref())
                    .map(|u| resolve_media_url(&bridge.base_url, u))
                    .filter(|s| !s.is_empty());

                StageParticipant {
                    user_id: owner.clone(),
                    display_name,
                    avatar_url,
                    is_local,
                    is_connecting: false,
                    is_speaking: bridge.is_user_speaking(&owner) || lp.is_speaking,
                    is_muted: !lp.is_microphone_enabled,
                    is_deafened: deafened_identities.iter().any(|id| id == &owner),
                    is_camera_on: false,
                    is_screensharing: false,
                    has_screen_audio: false,
                }
            });

            if is_screenshare_bot {
                if lp.is_screen_share_enabled {
                    entry.is_screensharing = true;
                }
                if lp.has_screen_share_audio {
                    entry.has_screen_audio = true;
                }
            } else {
                let raw_speaking = entry.is_speaking || lp.is_speaking;
                if is_local {
                    entry.is_camera_on = bridge.voice_camera_on || lp.is_camera_enabled;
                    entry.is_screensharing =
                        entry.is_screensharing || lp.is_screen_share_enabled;
                } else {
                    entry.is_camera_on = lp.is_camera_enabled;
                    entry.is_screensharing = entry.is_screensharing || lp.is_screen_share_enabled;
                    entry.is_muted = entry.is_muted || !lp.is_microphone_enabled;
                }
                entry.is_speaking = raw_speaking && !entry.is_muted && !entry.is_deafened;
                if lp.has_screen_share_audio {
                    entry.has_screen_audio = true;
                }
            }
        }
    }

    if let Some(me) = local_user {
        if target_channel_id.is_some() && !by_uid.contains_key(&me.id) {
            let display_name = me
                .display_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&me.username)
                .to_string();
            let avatar_url = me
                .avatar_url
                .as_deref()
                .map(|u| resolve_media_url(&bridge.base_url, u))
                .filter(|s| !s.is_empty());
            let muted = bridge.snapshot.voice_muted;
            let deafened = bridge.snapshot.voice_deafened;
            by_uid.insert(
                me.id.clone(),
                StageParticipant {
                    user_id: me.id.clone(),
                    display_name,
                    avatar_url,
                    is_local: true,
                    is_connecting: is_voice_connecting,
                    is_speaking: !is_voice_connecting
                        && !muted
                        && !deafened
                        && bridge.is_user_speaking(&me.id),
                    is_muted: muted,
                    is_deafened: deafened,
                    is_camera_on: !is_voice_connecting && bridge.voice_camera_on,
                    is_screensharing: !is_voice_connecting && bridge.snapshot.voice_screensharing,
                    has_screen_audio: false,
                },
            );
        }
    }

    let mut list: Vec<StageParticipant> = by_uid.into_values().collect();
    list.sort_by(|a, b| {
        b.is_local
            .cmp(&a.is_local)
            .then_with(|| b.is_screensharing.cmp(&a.is_screensharing))
            .then_with(|| b.is_camera_on.cmp(&a.is_camera_on))
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
    });
    list
}

fn active_voice_title(bridge: &AppBridge) -> String {
    if let Some(cid) = bridge.voice_target_channel_id() {
        for g in &bridge.snapshot.guilds {
            if let Some(ch) = g.channels.iter().find(|c| c.id == cid) {
                return format!("{} — {}", ch.name, g.name);
            }
        }
        return "Chamada de Voz".to_string();
    }
    "Palco de Voz".to_string()
}

// ============================================================================
// ParticipantVolumePopover
// ============================================================================

pub struct ParticipantVolumePopover;

impl ParticipantVolumePopover {
    pub fn render<V: 'static>(
        target_user_id: String,
        target_name: String,
        user_volume: f32,
        stream_volume: Option<f32>,
        bridge: Entity<AppBridge>,
        cx: &mut Context<V>,
        on_user_vol_change: impl Fn(&mut V, String, f32, &mut Context<V>) + Clone + 'static,
        on_stream_vol_change: impl Fn(&mut V, String, f32, &mut Context<V>) + Clone + 'static,
        on_close: impl Fn(&mut V, &mut Context<V>) + 'static,
    ) -> Stateful<Div> {
        let user_pct = (user_volume * 100.0).round() as i32;
        let uid_minus = target_user_id.clone();
        let uid_plus = target_user_id.clone();
        let uid_mute = target_user_id.clone();
        let uid_reset = target_user_id.clone();

        let on_u_minus = on_user_vol_change.clone();
        let on_u_plus = on_user_vol_change.clone();
        let on_u_mute = on_user_vol_change.clone();
        let on_u_reset = on_user_vol_change.clone();

        let b_minus = bridge.clone();
        let b_plus = bridge.clone();
        let b_mute = bridge.clone();
        let b_reset = bridge.clone();

        let mut card = div()
            .id("participant-volume-popover")
            .w(px(276.0))
            .p(px(14.0))
            .rounded(px(10.0))
            .bg(rgb(crate::theme::active_palette().bg_darker))
            .border_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("Áudio: {target_name}")),
                    )
                    .child(
                        svg_icon_button("vol-popover-close", "icons/x.svg", false, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                on_close(this, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_color(rgb(crate::theme::active_palette().text_secondary))
                                    .text_xs()
                                    .child("Volume do Participante"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{user_pct}%")),
                            ),
                    )
                    .child(Self::render_slider_bar(
                        "user-vol-step",
                        user_volume,
                        target_user_id.clone(),
                        bridge.clone(),
                        false,
                        cx,
                        on_user_vol_change,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(Self::small_btn("vol-u-mute", "0%", move |this, cx| {
                                Self::apply_user_volume(&b_mute, &uid_mute, 0.0, cx);
                                on_u_mute(this, uid_mute.clone(), 0.0, cx);
                            }, cx))
                            .child(Self::small_btn("vol-u-minus", "-10%", move |this, cx| {
                                let next = (user_volume - 0.1).clamp(0.0, 2.0);
                                Self::apply_user_volume(&b_minus, &uid_minus, next, cx);
                                on_u_minus(this, uid_minus.clone(), next, cx);
                            }, cx))
                            .child(Self::small_btn("vol-u-reset", "100%", move |this, cx| {
                                Self::apply_user_volume(&b_reset, &uid_reset, 1.0, cx);
                                on_u_reset(this, uid_reset.clone(), 1.0, cx);
                            }, cx))
                            .child(Self::small_btn("vol-u-plus", "+10%", move |this, cx| {
                                let next = (user_volume + 0.1).clamp(0.0, 2.0);
                                Self::apply_user_volume(&b_plus, &uid_plus, next, cx);
                                on_u_plus(this, uid_plus.clone(), next, cx);
                            }, cx)),
                    ),
            );

        if let Some(s_vol) = stream_volume {
            let stream_pct = (s_vol * 100.0).round() as i32;
            let uid_s_mute = target_user_id.clone();
            let uid_s_reset = target_user_id.clone();
            let on_s_mute = on_stream_vol_change.clone();
            let on_s_reset = on_stream_vol_change.clone();
            let b_s_mute = bridge.clone();
            let b_s_reset = bridge.clone();

            card = card.child(
                div()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(rgba(crate::theme::active_palette().border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_color(rgb(crate::theme::active_palette().text_secondary))
                                    .text_xs()
                                    .child("Volume da Transmissão"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{stream_pct}%")),
                            ),
                    )
                    .child(Self::render_slider_bar(
                        "stream-vol-step",
                        s_vol,
                        target_user_id,
                        bridge,
                        true,
                        cx,
                        on_stream_vol_change,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(Self::small_btn("vol-s-mute", "Silenciar", move |this, cx| {
                                Self::apply_stream_volume(&b_s_mute, &uid_s_mute, 0.0, cx);
                                on_s_mute(this, uid_s_mute.clone(), 0.0, cx);
                            }, cx))
                            .child(Self::small_btn("vol-s-reset", "100%", move |this, cx| {
                                Self::apply_stream_volume(&b_s_reset, &uid_s_reset, 1.0, cx);
                                on_s_reset(this, uid_s_reset.clone(), 1.0, cx);
                            }, cx)),
                    ),
            );
        }

        card
    }

    fn render_slider_bar<V: 'static>(
        prefix: &'static str,
        current_vol: f32,
        uid: String,
        bridge: Entity<AppBridge>,
        is_stream: bool,
        cx: &mut Context<V>,
        on_change: impl Fn(&mut V, String, f32, &mut Context<V>) + Clone + 'static,
    ) -> Div {
        let active_steps = ((current_vol / 2.0) * 20.0).round().clamp(0.0, 20.0) as usize;
        let mut row = div()
            .w_full()
            .h(px(18.0))
            .p(px(2.0))
            .rounded(px(6.0))
            .bg(rgb(crate::theme::active_palette().bg_darkest))
            .flex()
            .items_center()
            .gap(px(2.0));

        for step in 1..=20 {
            let vol = (step as f32) * 0.1;
            let filled = step <= active_steps;
            let uid_c = uid.clone();
            let bridge_c = bridge.clone();
            let cb = on_change.clone();

            row = row.child(
                div()
                    .id(SharedString::from(format!("{prefix}-{step}")))
                    .flex_1()
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if filled {
                        if step > 10 {
                            rgb(SPEAKING_GREEN)
                        } else {
                            rgb(crate::theme::active_palette().brand)
                        }
                    } else {
                        rgb(crate::theme::active_palette().bg_active)
                    })
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_stream {
                            Self::apply_stream_volume(&bridge_c, &uid_c, vol, cx);
                        } else {
                            Self::apply_user_volume(&bridge_c, &uid_c, vol, cx);
                        }
                        cb(this, uid_c.clone(), vol, cx);
                    })),
            );
        }
        row
    }

    fn small_btn<V: 'static>(
        id: &'static str,
        label: &'static str,
        on_click: impl Fn(&mut V, &mut Context<V>) + 'static,
        cx: &mut Context<V>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .flex_1()
            .h(px(26.0))
            .rounded(px(6.0))
            .bg(rgb(crate::theme::active_palette().bg_active))
            .text_color(rgb(crate::theme::active_palette().text_primary))
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
            .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
            .child(label)
    }

    fn apply_user_volume<V>(bridge: &Entity<AppBridge>, uid: &str, vol: f32, cx: &mut Context<V>) {
        let (media, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.media), b.rt.clone())
        };
        let identity = uid.to_string();
        rt.spawn(async move {
            media.set_user_volume(identity, vol).await;
        });
    }

    fn apply_stream_volume<V>(bridge: &Entity<AppBridge>, uid: &str, vol: f32, cx: &mut Context<V>) {
        let (media, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.media), b.rt.clone())
        };
        let identity = uid.to_string();
        rt.spawn(async move {
            media.set_stream_volume(identity, vol).await;
        });
    }
}

// ============================================================================
// VoiceControlBar
// ============================================================================

pub struct VoiceControlBar;

impl VoiceControlBar {
    #[allow(clippy::too_many_arguments)]
    pub fn render<V: 'static>(
        bridge: Entity<AppBridge>,
        muted: bool,
        deafened: bool,
        camera_on: bool,
        screensharing: bool,
        show_screenshare_menu: bool,
        watching_remote_screen: bool,
        cx: &mut Context<V>,
        on_set_screenshare_menu: impl Fn(&mut V, bool, &mut Context<V>) + Clone + 'static,
        on_stop_watching: impl Fn(&mut V, &mut Context<V>) + 'static,
    ) -> Div {
        let bridge_mute = bridge.clone();
        let bridge_deaf = bridge.clone();
        let bridge_cam = bridge.clone();
        let bridge_screen_open = bridge.clone();
        let bridge_ss_switch = bridge.clone();
        let bridge_ss_stop = bridge.clone();
        let bridge_disc = bridge.clone();

        let on_ss_btn = on_set_screenshare_menu.clone();
        let on_ss_switch = on_set_screenshare_menu.clone();
        let on_ss_stop = on_set_screenshare_menu;

        let mut screenshare_wrap = div()
            .relative()
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .relative()
                    .child(
                        icon_circle_button("voicebar-screenshare", "icons/monitor.svg", true, false)
                            .when(screensharing, |d| d.bg(rgb(SPEAKING_GREEN)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if screensharing {
                                    on_ss_btn(this, !show_screenshare_menu, cx);
                                } else {
                                    on_ss_btn(this, false, cx);
                                    bridge_screen_open.update(cx, |b, cx| {
                                        b.open_modal(ActiveModal::ScreenShare, cx);
                                    });
                                }
                            })),
                    )
                    .when(screensharing, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(2.0))
                                .right(px(2.0))
                                .w(px(14.0))
                                .h(px(14.0))
                                .rounded_full()
                                .bg(rgb(crate::theme::active_palette().bg_darkest))
                                .border_1()
                                .border_color(rgba(crate::theme::active_palette().border_subtle))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(svg_icon(
                                    "icons/chevron-up.svg",
                                    9.0,
                                    rgb(crate::theme::active_palette().text_primary),
                                )),
                        )
                    }),
            );

        if screensharing && show_screenshare_menu {
            screenshare_wrap = screenshare_wrap.child(
                div()
                    .id("voicebar-screenshare-menu")
                    .absolute()
                    .bottom(px(48.0))
                    .left(px(-78.0))
                    .w(px(196.0))
                    .p(px(6.0))
                    .rounded(px(10.0))
                    .bg(rgb(crate::theme::active_palette().bg_darker))
                    .border_1()
                    .border_color(rgba(crate::theme::active_palette().border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("voicebar-ss-switch")
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                on_ss_switch(this, false, cx);
                                bridge_ss_switch.update(cx, |b, cx| {
                                    b.open_modal(ActiveModal::ScreenShare, cx);
                                });
                            }))
                            .child(svg_icon("icons/monitor.svg", 14.0, rgb(crate::theme::active_palette().text_primary)))
                            .child("Trocar tela"),
                    )
                    .child(
                        div()
                            .id("voicebar-ss-stop")
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_color(rgb(DND_RED))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba((DND_RED << 8) | 0x22)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                on_ss_stop(this, false, cx);
                                bridge_ss_stop.update(cx, |b, cx| b.stop_screen_share(cx));
                            }))
                            .child(svg_icon("icons/x.svg", 14.0, rgb(DND_RED)))
                            .child("Parar compartilhamento"),
                    ),
            );
        }

        let bar = div()
            .px(px(14.0))
            .py(px(8.0))
            .rounded(px(999.0))
            .bg(rgb(crate::theme::active_palette().bg_dark))
            .border_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                icon_circle_button(
                    "voicebar-mute",
                    if muted {
                        "icons/mic-off.svg"
                    } else {
                        "icons/mic.svg"
                    },
                    !muted,
                    muted,
                )
                .on_click(move |_, _, cx| {
                    bridge_mute.update(cx, |b, cx| b.toggle_mute(cx));
                }),
            )
            .child(
                icon_circle_button(
                    "voicebar-deaf",
                    if deafened {
                        "icons/headphone-off.svg"
                    } else {
                        "icons/headphones.svg"
                    },
                    !deafened,
                    deafened,
                )
                .on_click(move |_, _, cx| {
                    bridge_deaf.update(cx, |b, cx| b.toggle_deafen(cx));
                }),
            )
            .child({
                let has_camera = bridge_cam.read(cx).has_camera;
                let can_cam = has_camera || camera_on;
                icon_circle_button(
                    "voicebar-camera",
                    if camera_on {
                        "icons/video.svg"
                    } else {
                        "icons/video-off.svg"
                    },
                    camera_on,
                    false,
                )
                .when(camera_on, |d| d.bg(rgb(SPEAKING_GREEN)))
                .when(!can_cam, |d| d.opacity(0.45).cursor_not_allowed())
                .when(can_cam, |d| {
                    d.on_click(move |_, _, cx| {
                        bridge_cam.update(cx, |b, cx| b.toggle_camera(!camera_on, cx));
                    })
                })
            })
            .child(screenshare_wrap);

        if watching_remote_screen {
            bar.child(
                icon_circle_button("voicebar-stop-watching", "icons/monitor-off.svg", false, true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_stop_watching(this, cx);
                    })),
            )
        } else {
            bar.child(
                icon_circle_button("voicebar-disconnect", "icons/phone-off.svg", false, true)
                    .on_click(move |_, _, cx| {
                        bridge_disc.update(cx, |b, cx| {
                            b.leave_voice(cx);
                        });
                    }),
            )
        }
    }
}

// ============================================================================
// FullscreenVideoOverlay
// ============================================================================

pub struct FullscreenVideoOverlay;

impl FullscreenVideoOverlay {
    #[allow(clippy::too_many_arguments)]
    pub fn render<V: 'static>(
        title: String,
        streamer_name: String,
        streamer_avatar: Option<String>,
        has_volume: bool,
        controls_visible: bool,
        surface: Entity<VideoSurfaceView>,
        control_bar: Div,
        cx: &mut Context<V>,
        on_mouse_move: impl Fn(&mut V, &mut Context<V>) + 'static,
        on_open_volume: impl Fn(&mut V, (f32, f32), &mut Context<V>) + 'static,
        on_stop_watching: impl Fn(&mut V, &mut Context<V>) + 'static,
        on_exit_fullscreen: impl Fn(&mut V, &mut Context<V>) + Clone + 'static,
    ) -> Stateful<Div> {
        let on_exit_btn = on_exit_fullscreen.clone();
        let on_exit_dbl = on_exit_fullscreen;

        let mut overlay = div()
            .id("voice-fullscreen-overlay")
            .relative()
            .size_full()
            .bg(rgb(0x000000))
            .overflow_hidden()
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                on_mouse_move(this, cx);
            }))
            .child(
                div()
                    .id("fullscreen-video-surface")
                    .size_full()
                    .bg(rgb(0x000000))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.click_count() >= 2 {
                            on_exit_dbl(this, cx);
                        }
                    }))
                    .child(surface),
            );

        if controls_visible {
            let mut right_actions = div().flex().items_center().gap(px(8.0));

            if has_volume {
                right_actions = right_actions.child(
                    div()
                        .id("fullscreen-vol-btn")
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(rgba(0x1e2024e0))
                        .border_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let pos = ev.position();
                            on_open_volume(this, (f32::from(pos.x), f32::from(pos.y)), cx);
                        }))
                        .child(svg_icon("icons/volume.svg", 14.0, rgb(crate::theme::active_palette().text_primary)))
                        .child("Volume"),
                );
            }

            right_actions = right_actions
                .child(
                    div()
                        .id("fullscreen-stop-watching-btn")
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(rgba(0xda373ce6))
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            on_stop_watching(this, cx);
                        }))
                        .child(svg_icon("icons/eye-off.svg", 14.0, rgb(crate::theme::active_palette().text_primary)))
                        .child("Parar de Ver"),
                )
                .child(
                    div()
                        .id("fullscreen-exit-btn")
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(rgba(0x1e2024e0))
                        .border_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            on_exit_btn(this, cx);
                        }))
                        .child(svg_icon("icons/minimize-2.svg", 14.0, rgb(crate::theme::active_palette().text_primary)))
                        .child("Sair da Tela Cheia (Esc)"),
                );

            overlay = overlay
                .child(
                    div()
                        .absolute()
                        .top(px(14.0))
                        .left(px(16.0))
                        .right(px(16.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(px(12.0))
                        .bg(rgba(0x0d0e11d9))
                        .border_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(avatar_circle(
                                    &streamer_name,
                                    streamer_avatar.as_deref(),
                                    28.0,
                                    false,
                                    None,
                                ))
                                .child(pill_badge("AO VIVO", DND_RED, crate::theme::active_palette().text_primary))
                                .child(
                                    div()
                                        .text_color(rgb(crate::theme::active_palette().text_primary))
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(title),
                                ),
                        )
                        .child(right_actions),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(20.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(control_bar),
                );
        }

        overlay
    }
}

// ============================================================================
// VoiceStageView (Participant Grid + Spotlight + Volume Popover + Fullscreen)
// ============================================================================

pub struct VoiceStageView {
    bridge: Entity<AppBridge>,
    live_participants: Vec<BridgeParticipant>,
    deafened_identities: Vec<String>,
    video_surfaces: HashMap<String, Entity<VideoSurfaceView>>,
    spotlight_stream_key: Option<String>,
    auto_spotlighted_local_screen: bool,
    is_fullscreen: bool,
    fs_controls_visible: bool,
    fs_hide_task: Option<Task<()>>,
    strip_collapsed: bool,
    show_screenshare_menu: bool,
    volume_popover_user_id: Option<String>,
    volume_anchor: Option<(f32, f32)>,
    user_volumes: HashMap<String, f32>,
    stream_volumes: HashMap<String, f32>,
    focus_handle: FocusHandle,
    window_active: bool,
    _sub: Subscription,
    _window_activation_sub: Option<Subscription>,
    _media_task: Task<()>,
}

impl Focusable for VoiceStageView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl VoiceStageView {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let (media, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.media), b.rt.clone())
        };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<MediaEvent>();
        rt.spawn(async move {
            let mut ev_rx = media.subscribe_events();
            loop {
                if tx.is_closed() {
                    break;
                }
                match ev_rx.recv().await {
                    Ok(ev) => {
                        if matches!(
                            ev,
                            MediaEvent::ParticipantsChanged(_)
                                | MediaEvent::DeafenedChanged(_)
                                | MediaEvent::TrackUpdated
                                | MediaEvent::Disconnected { .. }
                                | MediaEvent::NativeScreenShareEvent { .. }
                        ) && tx.send(ev).is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let media_task = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                if this
                    .update(cx, |stage, cx| {
                        stage.apply_media_event(ev, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let sub = cx.observe(&bridge, |this, b, cx| {
            let pending_vol = b.update(cx, |b, _| b.pending_volume_popover.take());
            if let Some((uid, pos)) = pending_vol {
                this.volume_popover_user_id = Some(uid);
                this.volume_anchor = Some(pos);
            }
            let bridge_fs = b.read(cx).voice_fullscreen;
            if this.is_fullscreen != bridge_fs {
                this.is_fullscreen = bridge_fs;
                if !bridge_fs {
                    this.fs_hide_task = None;
                    this.fs_controls_visible = true;
                }
            }
            this.sync_video_surfaces(cx);
            cx.notify();
        });

        let mut view = Self {
            bridge,
            live_participants: Vec::new(),
            deafened_identities: Vec::new(),
            video_surfaces: HashMap::new(),
            spotlight_stream_key: None,
            auto_spotlighted_local_screen: false,
            is_fullscreen: false,
            fs_controls_visible: true,
            fs_hide_task: None,
            strip_collapsed: false,
            show_screenshare_menu: false,
            volume_popover_user_id: None,
            volume_anchor: None,
            user_volumes: HashMap::new(),
            stream_volumes: HashMap::new(),
            focus_handle: cx.focus_handle(),
            window_active: true,
            _sub: sub,
            _window_activation_sub: None,
            _media_task: media_task,
        };
        view.sync_video_surfaces(cx);
        view
    }

    fn apply_media_event(&mut self, ev: MediaEvent, cx: &mut Context<Self>) {
        match ev {
            MediaEvent::ParticipantsChanged(list) => {
                self.live_participants = list;
            }
            MediaEvent::DeafenedChanged(ids) => {
                self.deafened_identities = ids;
            }
            MediaEvent::Disconnected { .. } => {
                self.live_participants.clear();
                self.deafened_identities.clear();
                self.spotlight_stream_key = None;
                self.auto_spotlighted_local_screen = false;
                self.set_fullscreen(false, None, cx);
                self.show_screenshare_menu = false;
                self.volume_popover_user_id = None;
                self.volume_anchor = None;
                self.strip_collapsed = false;
            }
            MediaEvent::TrackUpdated => {}
            MediaEvent::NativeScreenShareEvent { event } => {
                if event == "stopped" {
                    self.bridge
                        .update(cx, |b, cx| b.sync_screen_share_stopped(cx));
                }
            }
            _ => return,
        }
        self.sync_video_surfaces(cx);
        cx.notify();
    }

    fn current_participants(&self, cx: &Context<Self>) -> Vec<StageParticipant> {
        let b = self.bridge.read(cx);
        build_stage_participants(b, &self.live_participants, &self.deafened_identities)
    }

    fn set_fullscreen(
        &mut self,
        active: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.is_fullscreen = active;
        self.bridge.update(cx, |b, cx| {
            b.set_voice_fullscreen(active, cx);
        });
        if active {
            if let Some(w) = window {
                w.focus(&self.focus_handle);
            }
            self.reset_fs_hide_timer(cx);
        } else {
            self.fs_hide_task = None;
            self.fs_controls_visible = true;
        }
    }

    fn reset_fs_hide_timer(&mut self, cx: &mut Context<Self>) {
        let was_hidden = !self.fs_controls_visible;
        self.fs_controls_visible = true;
        if was_hidden {
            cx.notify();
        }
        self.fs_hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |stage, cx| {
                if stage.is_fullscreen && stage.volume_popover_user_id.is_none() {
                    stage.fs_controls_visible = false;
                    cx.notify();
                }
            });
        }));
    }

    fn sync_video_surfaces(&mut self, cx: &mut Context<Self>) {
        let (on_stage, voice_fs) = {
            let b = self.bridge.read(cx);
            (
                matches!(b.active_view, ActiveView::VoiceStage),
                b.voice_fullscreen,
            )
        };
        let active_on_stage = on_stage || voice_fs;
        let participants = self.current_participants(cx);
        let mut available_keys: HashSet<String> = HashSet::new();
        let mut surface_keys: HashSet<String> = HashSet::new();

        let mut local_screen_key: Option<String> = None;
        for p in &participants {
            if p.is_camera_on {
                let cam_key = format!("{}:camera", p.user_id);
                available_keys.insert(cam_key.clone());
                if active_on_stage {
                    surface_keys.insert(cam_key);
                }
            }
            if p.is_screensharing {
                let sk = format!("{}:screen_share", p.user_id);
                available_keys.insert(sk.clone());
                if p.is_local {
                    local_screen_key = Some(sk);
                }
            }
        }

        let mut local_screen_key_for_pause: Option<String> = None;
        // Instantly open local screen share preview when the local user starts sharing.
        if let Some(local_sk) = local_screen_key {
            local_screen_key_for_pause = Some(local_sk.clone());
            if !self.auto_spotlighted_local_screen {
                self.auto_spotlighted_local_screen = true;
                self.spotlight_stream_key = Some(local_sk);
            }
        } else {
            self.auto_spotlighted_local_screen = false;
        }

        if let Some(ref spotlight) = self.spotlight_stream_key {
            if !available_keys.contains(spotlight) {
                self.set_stream_subscription(spotlight, false, cx);
                self.spotlight_stream_key = None;
                if self.is_fullscreen {
                    self.set_fullscreen(false, None, cx);
                }
            } else if active_on_stage {
                // Only create/retain :screen_share surfaces when spotlighted on VoiceStage.
                surface_keys.insert(spotlight.clone());
            }
        }

        self.video_surfaces.retain(|k, _| surface_keys.contains(k));
        let window_active = self.window_active;
        for key in surface_keys {
            if !self.video_surfaces.contains_key(&key) {
                let bridge = self.bridge.clone();
                let key_clone = key.clone();
                let is_local_screen = local_screen_key_for_pause.as_deref() == Some(key.as_str());
                let entity = cx.new(|cx| {
                    let mut surf = VideoSurfaceView::new(bridge, key_clone, cx);
                    if is_local_screen && !window_active {
                        surf.set_paused(true, cx);
                    }
                    surf
                });
                self.video_surfaces.insert(key, entity);
            }
        }
    }

    fn update_local_screen_pause(&self, paused: bool, cx: &mut Context<Self>) {
        let participants = self.current_participants(cx);
        if let Some(local_p) = participants.iter().find(|p| p.is_local && p.is_screensharing) {
            let local_sk = format!("{}:screen_share", local_p.user_id);
            if let Some(surface) = self.video_surfaces.get(&local_sk).cloned() {
                surface.update(cx, |s, cx| s.set_paused(paused, cx));
            }
        }
    }

    fn set_stream_subscription(&self, stream_key: &str, subscribed: bool, cx: &Context<Self>) {
        if let Some(owner) = stream_key.strip_suffix(":screen_share") {
            let (media, rt) = {
                let b = self.bridge.read(cx);
                (Arc::clone(&b.media), b.rt.clone())
            };
            let identity = owner.to_string();
            rt.spawn(async move {
                media.set_stream_subscribed(identity, subscribed).await;
            });
        }
    }

    fn spotlight_stream(&mut self, stream_key: String, cx: &mut Context<Self>) {
        if let Some(prev) = self.spotlight_stream_key.take() {
            if prev != stream_key {
                self.set_stream_subscription(&prev, false, cx);
            }
        }
        self.set_stream_subscription(&stream_key, true, cx);
        self.spotlight_stream_key = Some(stream_key);
        self.sync_video_surfaces(cx);
        cx.notify();
    }

    fn clear_spotlight(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.spotlight_stream_key.take() {
            self.set_stream_subscription(&prev, false, cx);
        }
        self.set_fullscreen(false, None, cx);
        self.sync_video_surfaces(cx);
        cx.notify();
    }

    fn render_participant_card(
        &self,
        p: &StageParticipant,
        compact: bool,
        card_size: (f32, f32),
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (card_w, card_h) = card_size;
        let avatar_sz = if compact {
            42.0
        } else {
            (card_h * 0.34).clamp(52.0, 88.0)
        };

        let cam_key = format!("{}:camera", p.user_id);
        let screen_key = format!("{}:screen_share", p.user_id);
        let cam_surface = if p.is_camera_on {
            self.video_surfaces.get(&cam_key).cloned()
        } else {
            None
        };

        let border_col = if p.is_speaking {
            rgb(SPEAKING_GREEN)
        } else {
            rgba(palette.border_subtle)
        };

        let spotlight_target = if p.is_screensharing {
            Some(screen_key.clone())
        } else if p.is_camera_on {
            Some(cam_key.clone())
        } else {
            None
        };
        let is_spotlighted = spotlight_target
            .as_deref()
            .is_some_and(|tk| self.spotlight_stream_key.as_deref() == Some(tk));

        let card_bg = if cam_surface.is_some() {
            0x000000
        } else {
            card_tint_bg(&p.user_id)
        };

        let mut card = div()
            .id(SharedString::from(format!("voice-card-{}", p.user_id)))
            .relative()
            .w(px(card_w))
            .h(px(card_h))
            .rounded(px(12.0))
            .bg(rgb(card_bg))
            .border_2()
            .border_color(border_col)
            .when(p.is_connecting, |d| d.opacity(0.5))
            .when(p.is_speaking, |d| {
                d.shadow(vec![BoxShadow {
                    color: rgba((SPEAKING_GREEN << 8) | 0x55).into(),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(14.0),
                    spread_radius: px(1.0),
                }])
            })
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();

        if let Some(target_key) = spotlight_target {
            card = card.cursor_pointer().on_click(cx.listener(
                move |this, ev: &ClickEvent, window, cx| {
                    if ev.click_count() >= 2 {
                        if this.spotlight_stream_key.as_deref() != Some(target_key.as_str()) {
                            this.spotlight_stream(target_key.clone(), cx);
                        }
                        let next_fs = !this.is_fullscreen;
                        this.set_fullscreen(next_fs, Some(window), cx);
                        cx.notify();
                    } else if this.spotlight_stream_key.as_deref() == Some(target_key.as_str()) {
                        this.clear_spotlight(cx);
                    } else {
                        this.spotlight_stream(target_key.clone(), cx);
                    }
                },
            ));
        } else if self.spotlight_stream_key.is_some() {
            card = card.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                this.clear_spotlight(cx);
            }));
        }

        // Right-click context menu for participant
        {
            let bridge_ctx = self.bridge.clone();
            let uid_ctx = p.user_id.clone();
            let uname_ctx = p.display_name.clone();
            let is_local = p.is_local;
            card = card.on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = (f32::from(ev.position.x), f32::from(ev.position.y));
                let entries = {
                    let b = bridge_ctx.read(cx);
                    let target_user = find_user_in_bridge(b, &uid_ctx).unwrap_or_else(|| User {
                        id: uid_ctx.clone(),
                        username: uname_ctx.clone(),
                        display_name: Some(uname_ctx.clone()),
                        ..Default::default()
                    });
                    let mut list = vec![
                        ContextMenuEntry::Item {
                            label: "Ver Perfil".to_string(),
                            icon: Some("icons/users.svg"),
                            destructive: false,
                            action: ContextMenuAction::OpenUserProfile(target_user),
                        },
                        ContextMenuEntry::Item {
                            label: "Enviar Mensagem".to_string(),
                            icon: Some("icons/message-square.svg"),
                            destructive: false,
                            action: ContextMenuAction::OpenDmWithUser(uid_ctx.clone()),
                        },
                    ];

                    if !is_local {
                        list.push(ContextMenuEntry::Item {
                            label: "Ajustar Volume".to_string(),
                            icon: Some("icons/volume.svg"),
                            destructive: false,
                            action: ContextMenuAction::OpenVoiceVolumePopover {
                                user_id: uid_ctx.clone(),
                                position: (pos.0.round() as i32, pos.1.round() as i32),
                            },
                        });
                    }

                    if let Some(gid) = active_voice_guild_id(b) {
                        if !is_local {
                            let actor_id = b
                                .snapshot
                                .current_user
                                .as_ref()
                                .map(|u| u.id.as_str())
                                .unwrap_or("");
                            if let Some(guild) = b.snapshot.guilds.iter().find(|g| g.id == gid) {
                                let can_mute =
                                    can_moderate_member(guild, actor_id, &uid_ctx, MUTE_MEMBERS);
                                let can_kick =
                                    can_moderate_member(guild, actor_id, &uid_ctx, KICK_MEMBERS);
                                let can_ban =
                                    can_moderate_member(guild, actor_id, &uid_ctx, BAN_MEMBERS);
                                if can_mute || can_kick || can_ban {
                                    list.push(ContextMenuEntry::Separator);
                                    if can_mute {
                                        list.push(ContextMenuEntry::Item {
                                            label: "Silenciar (5 min)".to_string(),
                                            icon: Some("icons/volume-x.svg"),
                                            destructive: false,
                                            action: ContextMenuAction::MuteMember {
                                                guild_id: gid.clone(),
                                                user_id: uid_ctx.clone(),
                                                duration_secs: 300,
                                            },
                                        });
                                    }
                                    if can_kick {
                                        list.push(ContextMenuEntry::Item {
                                            label: "Expulsar".to_string(),
                                            icon: Some("icons/x.svg"),
                                            destructive: true,
                                            action: ContextMenuAction::KickMember {
                                                guild_id: gid.clone(),
                                                user_id: uid_ctx.clone(),
                                            },
                                        });
                                    }
                                    if can_ban {
                                        list.push(ContextMenuEntry::Item {
                                            label: "Banir".to_string(),
                                            icon: Some("icons/trash-2.svg"),
                                            destructive: true,
                                            action: ContextMenuAction::BanMember {
                                                guild_id: gid,
                                                user_id: uid_ctx.clone(),
                                            },
                                        });
                                    }
                                }
                            }
                        }
                    }

                    list.push(ContextMenuEntry::Separator);
                    list.push(ContextMenuEntry::Item {
                        label: "Copiar ID".to_string(),
                        icon: Some("icons/copy.svg"),
                        destructive: false,
                        action: ContextMenuAction::CopyText(uid_ctx.clone()),
                    });
                    list
                };

                bridge_ctx.update(cx, |b, cx| {
                    b.open_context_menu(pos, entries, cx);
                });
            });
        }

        let name_label = if p.is_local {
            format!("{} (Você)", p.display_name)
        } else {
            p.display_name.clone()
        };

        // When screensharing is active, ParticipantCard shows ONLY the centered
        // "Assistir transmissão" button and the participant name at the bottom-left.
        if p.is_screensharing {
            let sk = screen_key;
            return card
                .child(
                    div()
                        .id(SharedString::from(format!("watch-screen-{}", p.user_id)))
                        .px(px(14.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(if is_spotlighted {
                            rgb(palette.brand)
                        } else {
                            rgba(0x111214e6)
                        })
                        .border_1()
                        .border_color(rgb(palette.brand))
                        .text_color(rgb(0xffffff))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.brand)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.spotlight_stream(sk.clone(), cx);
                        }))
                        .child(svg_icon("icons/monitor.svg", 14.0, rgb(0xffffff)))
                        .child("Assistir transmissão"),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(8.0))
                        .left(px(8.0))
                        .max_w(px(220.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(8.0))
                        .bg(rgba(0x111214cc))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(rgb(0xffffff))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name_label),
                );
        }

        if let Some(surface) = cam_surface {
            card = card.child(div().size_full().child(surface));
        } else {
            card = card.child(avatar_circle(
                &p.display_name,
                p.avatar_url.as_deref(),
                avatar_sz,
                p.is_speaking,
                None,
            ));
        }

        // Top badge (camera)
        if p.is_camera_on {
            card = card.child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .left(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(pill_badge("CAM", SPEAKING_GREEN, 0xffffff)),
            );
        }

        // Bottom info + status badges + per-participant volume trigger
        let mut status_badges = div().flex().items_center().gap(px(4.0));
        if p.is_deafened {
            status_badges =
                status_badges.child(svg_icon("icons/headphone-off.svg", 13.0, rgb(DND_RED)));
        } else if p.is_muted {
            status_badges = status_badges.child(svg_icon("icons/mic-off.svg", 13.0, rgb(DND_RED)));
        }
        if !p.is_local {
            let uid_vol = p.user_id.clone();
            let active_vol = self.volume_popover_user_id.as_deref() == Some(p.user_id.as_str());
            status_badges = status_badges.child(
                div()
                    .id(SharedString::from(format!("card-vol-btn-{}", p.user_id)))
                    .w(px(24.0))
                    .h(px(24.0))
                    .rounded(px(6.0))
                    .bg(if active_vol {
                        rgb(palette.brand)
                    } else {
                        rgba(0x111214aa)
                    })
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(palette.bg_hover)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position();
                        if this.volume_popover_user_id.as_deref() == Some(uid_vol.as_str()) {
                            this.volume_popover_user_id = None;
                            this.volume_anchor = None;
                        } else {
                            this.volume_popover_user_id = Some(uid_vol.clone());
                            this.volume_anchor = Some((f32::from(pos.x), f32::from(pos.y)));
                        }
                        cx.notify();
                    }))
                    .child(svg_icon("icons/volume.svg", 13.0, rgb(crate::theme::active_palette().text_primary))),
            );
        }

        card.child(
            div()
                .absolute()
                .bottom(px(8.0))
                .left(px(8.0))
                .right(px(8.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(8.0))
                .bg(rgba(0x111214cc))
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
                        .text_color(if p.is_connecting {
                            rgb(palette.text_muted)
                        } else {
                            rgb(crate::theme::active_palette().text_primary)
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name_label),
                )
                .child(status_badges),
        )
    }

    fn spotlight_owner_label(&self, stream_key: &str, participants: &[StageParticipant]) -> String {
        let uid = stream_key
            .strip_suffix(":screen_share")
            .or_else(|| stream_key.strip_suffix(":camera"))
            .unwrap_or(stream_key);
        let name = participants
            .iter()
            .find(|p| p.user_id == uid)
            .map(|p| p.display_name.as_str())
            .unwrap_or(uid);
        if stream_key.ends_with(":screen_share") {
            format!("Tela de {name}")
        } else {
            format!("Câmera de {name}")
        }
    }
    fn render_volume_popover_if_open(
        &self,
        participants: &[StageParticipant],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target_uid = self.volume_popover_user_id.as_ref()?;
        let p = participants.iter().find(|p| &p.user_id == target_uid)?;
        let user_vol = self.user_volumes.get(target_uid).copied().unwrap_or(1.0);
        let stream_vol = if p.is_screensharing || p.has_screen_audio {
            Some(self.stream_volumes.get(target_uid).copied().unwrap_or(1.0))
        } else {
            None
        };

        let popover = ParticipantVolumePopover::render(
            p.user_id.clone(),
            p.display_name.clone(),
            user_vol,
            stream_vol,
            self.bridge.clone(),
            cx,
            |this, uid, vol, cx| {
                this.user_volumes.insert(uid, vol);
                cx.notify();
            },
            |this, uid, vol, cx| {
                this.stream_volumes.insert(uid, vol);
                cx.notify();
            },
            |this, cx| {
                this.volume_popover_user_id = None;
                this.volume_anchor = None;
                cx.notify();
            },
        );

        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width).max(640.0);
        let vp_h = f32::from(vp.height).max(480.0);
        let pop_w = 276.0_f32;
        let pop_h = if stream_vol.is_some() { 230.0 } else { 155.0 };

        if let Some((ax, ay)) = self.volume_anchor {
            let left = (ax - pop_w * 0.5).clamp(16.0, (vp_w - pop_w - 16.0).max(16.0));
            let top = if ay + pop_h + 16.0 > vp_h {
                (ay - pop_h - 12.0).max(48.0)
            } else {
                (ay + 12.0).max(48.0)
            };
            Some(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .occlude()
                    .child(popover)
                    .into_any_element(),
            )
        } else {
            Some(
                div()
                    .absolute()
                    .bottom(px(76.0))
                    .right(px(24.0))
                    .occlude()
                    .child(popover)
                    .into_any_element(),
            )
        }
    }
}

impl Render for VoiceStageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._window_activation_sub.is_none() {
            self.window_active = window.is_window_active();
            self._window_activation_sub = Some(cx.observe_window_activation(
                window,
                |this, window, cx| {
                    let active = window.is_window_active();
                    this.window_active = active;
                    this.update_local_screen_pause(!active, cx);
                    cx.notify();
                },
            ));
        }

        let (
            palette,
            target_voice_id,
            voice_connecting,
            connecting_label,
            title,
            muted,
            deafened,
            camera_on,
            screensharing,
            voice_error,
            channel_list_width,
            streamer_active,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.palette(),
                b.voice_target_channel_id().map(str::to_string),
                b.is_voice_connecting(),
                connecting_channel_label(b),
                active_voice_title(b),
                b.snapshot.voice_muted,
                b.snapshot.voice_deafened,
                b.voice_camera_on,
                b.snapshot.voice_screensharing,
                b.voice_error.clone(),
                (b.snapshot.settings.channel_list_width as f32).clamp(200.0, 340.0),
                b.is_streamer_mode(),
            )
        };

        let participants = self.current_participants(cx);
        let has_spotlight = self.spotlight_stream_key.is_some();
        let watching_remote_screen = self
            .spotlight_stream_key
            .as_deref()
            .and_then(|sk| sk.strip_suffix(":screen_share"))
            .is_some_and(|owner_uid| {
                participants
                    .iter()
                    .find(|p| p.user_id == owner_uid)
                    .is_some_and(|p| !p.is_local)
            });
        if !screensharing {
            self.show_screenshare_menu = false;
        }
        let show_screenshare_menu = self.show_screenshare_menu;
        let show_control_bar =
            !voice_connecting && (target_voice_id.is_some() || !participants.is_empty());

        let mut control_bar = if show_control_bar {
            Some(VoiceControlBar::render(
                self.bridge.clone(),
                muted,
                deafened,
                camera_on,
                screensharing,
                show_screenshare_menu,
                watching_remote_screen,
                cx,
                |this, open, cx| {
                    this.show_screenshare_menu = open;
                    cx.notify();
                },
                |this, cx| {
                    this.clear_spotlight(cx);
                },
            ))
        } else {
            None
        };

        // Fullscreen video overlay mode
        if self.is_fullscreen && !voice_connecting {
            if let Some(sk) = self.spotlight_stream_key.as_ref() {
                if let Some(surface) = self.video_surfaces.get(sk).cloned() {
                    if let Some(fs_control_bar) = control_bar.take() {
                    let spotlight_title = self.spotlight_owner_label(sk, &participants);
                    let owner_uid = sk
                        .strip_suffix(":screen_share")
                        .or_else(|| sk.strip_suffix(":camera"))
                        .unwrap_or(sk.as_str())
                        .to_string();
                    let owner_part = participants.iter().find(|p| p.user_id == owner_uid);
                    let streamer_name = owner_part
                        .map(|p| p.display_name.clone())
                        .unwrap_or_else(|| owner_uid.clone());
                    let streamer_avatar = owner_part.and_then(|p| p.avatar_url.clone());
                    let has_volume = owner_part.is_some_and(|p| !p.is_local);

                    let mut fs_root = div()
                        .id("voice-stage-root-fs")
                        .track_focus(&self.focus_handle)
                        .relative()
                        .size_full()
                        .bg(rgb(0x000000))
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                            if ev.keystroke.key == "escape" {
                                if this.volume_popover_user_id.is_some() {
                                    this.volume_popover_user_id = None;
                                    this.volume_anchor = None;
                                } else if this.show_screenshare_menu {
                                    this.show_screenshare_menu = false;
                                } else {
                                    this.set_fullscreen(false, None, cx);
                                }
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            let mut changed = false;
                            if this.show_screenshare_menu {
                                this.show_screenshare_menu = false;
                                changed = true;
                            }
                            if this.volume_popover_user_id.is_some() {
                                this.volume_popover_user_id = None;
                                this.volume_anchor = None;
                                changed = true;
                            }
                            if changed {
                                cx.notify();
                            }
                        }))
                        .child(FullscreenVideoOverlay::render(
                            spotlight_title,
                            streamer_name,
                            streamer_avatar,
                            has_volume,
                            self.fs_controls_visible,
                            surface,
                            fs_control_bar,
                            cx,
                            |this, cx| {
                                this.reset_fs_hide_timer(cx);
                            },
                            move |this, pos, cx| {
                                if this.volume_popover_user_id.as_deref() == Some(owner_uid.as_str())
                                {
                                    this.volume_popover_user_id = None;
                                    this.volume_anchor = None;
                                } else {
                                    this.volume_popover_user_id = Some(owner_uid.clone());
                                    this.volume_anchor = Some(pos);
                                }
                                cx.notify();
                            },
                            |this, cx| {
                                this.clear_spotlight(cx);
                            },
                            |this, cx| {
                                this.set_fullscreen(false, None, cx);
                                cx.notify();
                            },
                        ));

                    if let Some(pop) = self.render_volume_popover_if_open(&participants, window, cx)
                    {
                        fs_root = fs_root.child(pop);
                    }

                    return fs_root;
                    }
                }
            }
        }

        // Header bar
        let mut header_actions = div().flex().items_center().gap(px(8.0));
        if let Some(ref _sk) = self.spotlight_stream_key {
            header_actions = header_actions
                .child(
                    div()
                        .id("stage-back-grid-btn")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(rgb(crate::theme::active_palette().bg_active))
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_spotlight(cx);
                        }))
                        .child("Grade"),
                )
                .child(
                    div()
                        .id("stage-fullscreen-btn")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(rgb(crate::theme::active_palette().brand))
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.set_fullscreen(true, Some(window), cx);
                            cx.notify();
                        }))
                        .child(svg_icon("icons/maximize-2.svg", 13.0, rgb(crate::theme::active_palette().text_primary)))
                        .child("Tela Cheia"),
                );
        }

        let header = div()
            .w_full()
            .h(px(48.0))
            .px(px(16.0))
            .bg(rgb(palette.bg_darker))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(svg_icon("icons/volume.svg", 16.0, rgb(palette.text_secondary)))
                    .child(
                        div()
                            .text_color(rgb(palette.text_primary))
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(pill_badge(
                        format!("{} na chamada", participants.len()),
                        palette.bg_active,
                        palette.text_secondary,
                    ))
                    .when(voice_connecting, |d| {
                        d.child(pill_badge(
                            "Conectando...",
                            palette.bg_active,
                            IDLE_YELLOW,
                        ))
                    }),
            )
            .child(header_actions);

        // Main stage body
        let stage_body: AnyElement = if target_voice_id.is_none() && participants.is_empty() {
            if voice_connecting {
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .px(px(28.0))
                            .py(px(22.0))
                            .rounded(px(14.0))
                            .bg(rgb(palette.bg_darker))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.0))
                            .child(svg_icon("icons/volume.svg", 24.0, rgb(SPEAKING_GREEN)))
                            .child(
                                div()
                                    .text_color(rgb(palette.text_primary))
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Conectando ao canal de voz..."),
                            )
                            .when_some(connecting_label, |d, lbl| {
                                d.child(
                                    div()
                                        .text_color(rgb(palette.text_muted))
                                        .text_xs()
                                        .child(lbl),
                                )
                            }),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_color(rgb(palette.text_primary))
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Você não está em um canal de voz"),
                    )
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_xs()
                            .child("Selecione um canal de voz na barra lateral para entrar."),
                    )
                    .into_any_element()
            }
        } else if let Some(ref sk) = self.spotlight_stream_key {
            let surface_opt = self.video_surfaces.get(sk).cloned();
            let spotlight_label = self.spotlight_owner_label(sk, &participants);

            let strip_collapsed = self.strip_collapsed;
            let mut strip_section = div().w_full().flex().flex_col().gap(px(4.0)).flex_shrink_0();

            strip_section = strip_section.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(4.0))
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Participantes ({})", participants.len())),
                    )
                    .child(
                        div()
                            .id("stage-strip-collapse-btn")
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(rgb(palette.bg_darker))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.strip_collapsed = !this.strip_collapsed;
                                cx.notify();
                            }))
                            .child(svg_icon(
                                if strip_collapsed {
                                    "icons/chevron-up.svg"
                                } else {
                                    "icons/chevron-down.svg"
                                },
                                12.0,
                                rgb(palette.text_secondary),
                            ))
                            .child(
                                div()
                                    .text_color(rgb(palette.text_secondary))
                                    .text_size(px(11.0))
                                    .child(if strip_collapsed { "Mostrar" } else { "Ocultar" }),
                            ),
                    ),
            );

            if !strip_collapsed {
                let mut strip = div()
                    .id("stage-spotlight-strip")
                    .w_full()
                    .h(px(120.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .overflow_x_scroll()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .flex_shrink_0();

                for p in &participants {
                    strip = strip.child(self.render_participant_card(
                        p,
                        true,
                        (192.0, 108.0),
                        palette,
                        cx,
                    ));
                }
                strip_section = strip_section.child(strip);
            }

            let spotlight_box = div()
                .id("stage-spotlight-video")
                .flex_1()
                .w_full()
                .min_h(px(220.0))
                .rounded(px(12.0))
                .bg(rgb(0x000000))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .overflow_hidden()
                .relative()
                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                    if ev.click_count() >= 2 {
                        let next = !this.is_fullscreen;
                        this.set_fullscreen(next, Some(window), cx);
                        cx.notify();
                    }
                }))
                .child(if let Some(surface) = surface_opt {
                    div().size_full().child(surface)
                } else {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(palette.text_muted))
                        .text_xs()
                        .child("Carregando transmissão...")
                })
                .child(
                    div()
                        .absolute()
                        .top(px(10.0))
                        .left(px(12.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(8.0))
                        .bg(rgba(0x111214cc))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(pill_badge("AO VIVO", DND_RED, crate::theme::active_palette().text_primary))
                        .child(
                            div()
                                .text_color(rgb(crate::theme::active_palette().text_primary))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(spotlight_label),
                        ),
                );

            div()
                .flex_1()
                .w_full()
                .p(px(16.0))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(spotlight_box)
                .child(strip_section)
                .into_any_element()
        } else {
            let vp = window.viewport_size();
            let vp_w = f32::from(vp.width).max(640.0);
            let vp_h = f32::from(vp.height).max(480.0);
            let sidebar_w = 72.0 + channel_list_width + 6.0;
            let avail_w = (vp_w - sidebar_w - 40.0).max(240.0);
            let banner_h = if streamer_active { 28.0 } else { 0.0 };
            let avail_h = (vp_h - 36.0 - 48.0 - 76.0 - banner_h - 40.0).max(160.0);

            let n = participants.len().max(1);
            let cols = match n {
                1 => 1,
                2..=4 => 2,
                5..=9 => 3,
                10..=16 => 4,
                _ => 5,
            };
            let rows = n.div_ceil(cols).max(1);
            let gap = 14.0_f32;
            let max_w_by_cols = (avail_w - gap * (cols as f32 - 1.0)) / (cols as f32);
            let max_h_by_rows = (avail_h - gap * (rows as f32 - 1.0)) / (rows as f32);
            let max_w_by_rows = max_h_by_rows * 16.0 / 9.0;
            let max_cap = if n == 1 { 640.0 } else { 480.0 };
            let card_w = max_w_by_cols.min(max_w_by_rows).clamp(160.0, max_cap).round();
            let card_h = (card_w * 9.0 / 16.0).round();

            let mut grid = div()
                .id("voice-stage-grid")
                .w_full()
                .flex_1()
                .p(px(20.0))
                .overflow_y_scroll()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .content_center()
                .gap(px(14.0));

            for p in &participants {
                grid = grid.child(self.render_participant_card(
                    p,
                    false,
                    (card_w, card_h),
                    palette,
                    cx,
                ));
            }
            grid.into_any_element()
        };

        let mut root = div()
            .id("voice-stage-root")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(rgb(palette.bg_darkest))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    if this.show_screenshare_menu {
                        this.show_screenshare_menu = false;
                        cx.notify();
                    } else if this.is_fullscreen {
                        this.set_fullscreen(false, None, cx);
                        cx.notify();
                    } else if this.volume_popover_user_id.is_some() {
                        this.volume_popover_user_id = None;
                        this.volume_anchor = None;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                let mut changed = false;
                if this.volume_popover_user_id.is_some() {
                    this.volume_popover_user_id = None;
                    this.volume_anchor = None;
                    changed = true;
                }
                if this.show_screenshare_menu {
                    this.show_screenshare_menu = false;
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            }))
            .child(header);

        if let Some(err) = voice_error {
            root = root.child(
                div()
                    .w_full()
                    .px(px(16.0))
                    .py(px(8.0))
                    .bg(rgba(0xda373c22))
                    .border_b_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err),
            );
        }

        root = root.child(stage_body);

        if let Some(bar) = control_bar {
            let is_fullscreen = self.is_fullscreen;
            let mut footer = div()
                .relative()
                .w_full()
                .py(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(bar);

            if has_spotlight {
                footer = footer.child(
                    div()
                        .id("voicebar-fullscreen")
                        .absolute()
                        .right(px(16.0))
                        .bottom(px(16.0))
                        .w(px(36.0))
                        .h(px(36.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .opacity(0.85)
                        .hover(|s| s.opacity(1.0))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let next = !this.is_fullscreen;
                            this.set_fullscreen(next, Some(window), cx);
                            cx.notify();
                        }))
                        .child(svg_icon(
                            if is_fullscreen {
                                "icons/minimize-2.svg"
                            } else {
                                "icons/maximize-2.svg"
                            },
                            18.0,
                            rgb(palette.text_primary),
                        )),
                );
            }

            root = root.child(footer);
        }

        if let Some(pop) = self.render_volume_popover_if_open(&participants, window, cx) {
            root = root.child(pop);
        }

        root
    }
}

// ============================================================================
// VoiceFloatingPiP (Compact Picture-in-Picture when browsing text chat in call)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PipCorner {
    BottomRight,
    BottomLeft,
    TopRight,
}

impl PipCorner {
    fn next(self) -> Self {
        match self {
            Self::BottomRight => Self::BottomLeft,
            Self::BottomLeft => Self::TopRight,
            Self::TopRight => Self::BottomRight,
        }
    }
}

pub struct VoiceFloatingPiP {
    bridge: Entity<AppBridge>,
    live_participants: Vec<BridgeParticipant>,
    active_preview_key: Option<String>,
    preview_surface: Option<Entity<VideoSurfaceView>>,
    watched_remote_screenshares: HashSet<String>,
    dismissed_keys: HashSet<String>,
    is_minimized: bool,
    corner: PipCorner,
    _sub: Subscription,
    _media_task: Task<()>,
}

impl VoiceFloatingPiP {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let (media, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.media), b.rt.clone())
        };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<MediaEvent>();
        rt.spawn(async move {
            let mut ev_rx = media.subscribe_events();
            loop {
                if tx.is_closed() {
                    break;
                }
                match ev_rx.recv().await {
                    Ok(ev) => {
                        if matches!(
                            ev,
                            MediaEvent::ParticipantsChanged(_)
                                | MediaEvent::TrackUpdated
                                | MediaEvent::Disconnected { .. }
                                | MediaEvent::NativeScreenShareEvent { .. }
                        ) && tx.send(ev).is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let media_task = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                if this
                    .update(cx, |pip, cx| {
                        match ev {
                            MediaEvent::ParticipantsChanged(list) => {
                                pip.live_participants = list;
                            }
                            MediaEvent::Disconnected { .. } => {
                                pip.live_participants.clear();
                                pip.is_minimized = false;
                                pip.watched_remote_screenshares.clear();
                                pip.dismissed_keys.clear();
                            }
                            _ => {}
                        }
                        pip.sync_preview(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let sub = cx.observe(&bridge, |this, _, cx| {
            this.sync_preview(cx);
            cx.notify();
        });

        let mut pip = Self {
            bridge,
            live_participants: Vec::new(),
            active_preview_key: None,
            preview_surface: None,
            watched_remote_screenshares: HashSet::new(),
            dismissed_keys: HashSet::new(),
            is_minimized: false,
            corner: PipCorner::BottomRight,
            _sub: sub,
            _media_task: media_task,
        };
        pip.sync_preview(cx);
        pip
    }

    fn is_remote_screenshare_key(&self, key: &str, cx: &Context<Self>) -> bool {
        let Some(owner) = key.strip_suffix(":screen_share") else {
            return false;
        };
        let local_id = self
            .bridge
            .read(cx)
            .snapshot
            .current_user
            .as_ref()
            .map(|u| u.id.as_str())
            .unwrap_or("");
        owner != local_id
    }

    fn set_stream_subscribed(&self, owner: String, subscribed: bool, cx: &Context<Self>) {
        let (media, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.media), b.rt.clone())
        };
        rt.spawn(async move {
            media.set_stream_subscribed(owner, subscribed).await;
        });
    }

    fn pick_preview_stream_key(&self, cx: &Context<Self>) -> Option<String> {
        let b = self.bridge.read(cx);
        if b.snapshot.active_voice_channel_id.is_none()
            || matches!(b.active_view, ActiveView::VoiceStage)
            || b.voice_fullscreen
        {
            return None;
        }
        let participants = build_stage_participants(b, &self.live_participants, &[]);
        if let Some(p) = participants.iter().find(|p| p.is_screensharing && !p.is_local) {
            return Some(format!("{}:screen_share", p.user_id));
        }
        if let Some(p) = participants.iter().find(|p| p.is_camera_on && !p.is_local) {
            return Some(format!("{}:camera", p.user_id));
        }
        if let Some(p) = participants.iter().find(|p| p.is_screensharing) {
            return Some(format!("{}:screen_share", p.user_id));
        }
        if let Some(p) = participants.iter().find(|p| p.is_camera_on) {
            return Some(format!("{}:camera", p.user_id));
        }
        None
    }

    fn sync_preview(&mut self, cx: &mut Context<Self>) {
        let next_key = self.pick_preview_stream_key(cx);
        if next_key.is_none() {
            self.active_preview_key = None;
            self.preview_surface = None;
            return;
        }
        let key = next_key.as_deref().unwrap();
        // Clean up dismissed_keys if stream changed
        self.dismissed_keys.retain(|k| k == key);
        self.watched_remote_screenshares.retain(|k| k == key);

        let needs_surface = !self.dismissed_keys.contains(key)
            && (!self.is_remote_screenshare_key(key, cx)
                || self.watched_remote_screenshares.contains(key));

        if self.active_preview_key.as_deref() == Some(key)
            && self.preview_surface.is_some() == needs_surface
        {
            return;
        }

        self.active_preview_key = next_key.clone();
        self.preview_surface = if needs_surface {
            let bridge = self.bridge.clone();
            let k = key.to_string();
            Some(cx.new(|cx| VideoSurfaceView::new(bridge, k, cx)))
        } else {
            None
        };
    }
}

impl Render for VoiceFloatingPiP {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            palette,
            in_call,
            voice_connecting,
            on_stage,
            voice_fs,
            channel_title,
            muted,
            deafened,
            participant_count,
        ) = {
            let b = self.bridge.read(cx);
            let participants = build_stage_participants(b, &self.live_participants, &[]);
            (
                b.palette(),
                b.voice_target_channel_id().is_some(),
                b.is_voice_connecting(),
                matches!(b.active_view, ActiveView::VoiceStage),
                b.voice_fullscreen,
                active_voice_title(b),
                b.snapshot.voice_muted,
                b.snapshot.voice_deafened,
                participants.len(),
            )
        };
        let (pip_status_label, pip_status_color) = if voice_connecting {
            ("Conectando...", IDLE_YELLOW)
        } else {
            ("Voz Conectada", SPEAKING_GREEN)
        };

        let Some(ref preview_key) = self.active_preview_key.clone() else {
            return div().into_any_element();
        };
        if !in_call || on_stage || voice_fs || self.dismissed_keys.contains(preview_key) {
            return div().into_any_element();
        }

        let is_remote_ss = self.is_remote_screenshare_key(preview_key, cx);
        let is_watched_remote_ss =
            is_remote_ss && self.watched_remote_screenshares.contains(preview_key);

        let bridge_open = self.bridge.clone();
        let bridge_expand_fs = self.bridge.clone();
        let bridge_mute = self.bridge.clone();
        let bridge_deaf = self.bridge.clone();
        let bridge_disc = self.bridge.clone();

        let mut card = div()
            .id("voice-floating-pip")
            .w(px(284.0))
            .rounded(px(12.0))
            .bg(rgb(palette.bg_dark))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col();

        if !self.is_minimized {
            let mut video_box = div()
                .id("pip-video-preview")
                .relative()
                .w_full()
                .h(px(160.0))
                .bg(rgb(0x000000));

            if let Some(ref surface) = self.preview_surface {
                let b_click = self.bridge.clone();
                video_box = video_box
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        b_click.update(cx, |b, cx| {
                            b.set_active_view(ActiveView::VoiceStage, cx);
                        });
                    })
                    .child(surface.clone());
            } else if is_remote_ss && !is_watched_remote_ss {
                let key_watch = preview_key.clone();
                let owner = preview_key
                    .strip_suffix(":screen_share")
                    .unwrap_or("")
                    .to_string();
                video_box = video_box.child(
                    div()
                        .size_full()
                        .bg(rgb(palette.bg_darkest))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_color(rgb(palette.text_muted))
                                .text_xs()
                                .child("Transmissão ao vivo disponível"),
                        )
                        .child(
                            div()
                                .id("pip-watch-stream-btn")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(rgb(palette.brand))
                                .text_color(rgb(crate::theme::active_palette().text_primary))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(palette.brand_hover)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.watched_remote_screenshares.insert(key_watch.clone());
                                    if !owner.is_empty() {
                                        this.set_stream_subscribed(owner.clone(), true, cx);
                                    }
                                    this.sync_preview(cx);
                                    cx.notify();
                                }))
                                .child(svg_icon("icons/monitor.svg", 13.0, rgb(crate::theme::active_palette().text_primary)))
                                .child("Assistir Transmissão"),
                        ),
                );
            }

            // Compact overlay buttons on top-right of PiP video
            let key_stop = preview_key.clone();
            let owner_stop = preview_key
                .strip_suffix(":screen_share")
                .unwrap_or("")
                .to_string();
            video_box = video_box.child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .right(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("pip-corner-btn")
                            .w(px(24.0))
                            .h(px(24.0))
                            .rounded(px(6.0))
                            .bg(rgba(0x111214cc))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.corner = this.corner.next();
                                cx.notify();
                            }))
                            .child(svg_icon("icons/external-link.svg", 12.0, rgb(crate::theme::active_palette().text_primary))),
                    )
                    .child(
                        div()
                            .id("pip-expand-btn")
                            .w(px(24.0))
                            .h(px(24.0))
                            .rounded(px(6.0))
                            .bg(rgba(0x111214cc))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                bridge_expand_fs.update(cx, |b, cx| {
                                    b.set_active_view(ActiveView::VoiceStage, cx);
                                });
                            })
                            .child(svg_icon("icons/maximize-2.svg", 12.0, rgb(crate::theme::active_palette().text_primary))),
                    )
                    .child(
                        div()
                            .id("pip-stop-watch-btn")
                            .px(px(7.0))
                            .h(px(24.0))
                            .rounded(px(6.0))
                            .bg(rgba(0xda373ccc))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.watched_remote_screenshares.remove(&key_stop);
                                this.dismissed_keys.insert(key_stop.clone());
                                if is_remote_ss && !owner_stop.is_empty() {
                                    this.set_stream_subscribed(owner_stop.clone(), false, cx);
                                }
                                this.sync_preview(cx);
                                cx.notify();
                            }))
                            .child(svg_icon("icons/eye-off.svg", 12.0, rgb(crate::theme::active_palette().text_primary)))
                            .child(
                                div()
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Parar de Ver"),
                            ),
                    ),
            );

            card = card.child(video_box);
        }

        let is_minimized = self.is_minimized;

        card = card.child(
            div()
                .p(px(10.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .id("pip-open-stage")
                        .flex_1()
                        .overflow_hidden()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            bridge_open.update(cx, |b, cx| {
                                b.set_active_view(ActiveView::VoiceStage, cx);
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb(pip_status_color)),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(rgb(pip_status_color))
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .child(pip_status_label),
                                ),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(rgb(palette.text_muted))
                                .text_size(px(11.0))
                                .child(format!("{channel_title} • {participant_count}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            svg_icon_button(
                                "pip-minimize-btn",
                                if is_minimized {
                                    "icons/chevron-up.svg"
                                } else {
                                    "icons/chevron-down.svg"
                                },
                                false,
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.is_minimized = !this.is_minimized;
                                cx.notify();
                            })),
                        )
                        .when(!voice_connecting, |d| {
                            d.child(
                                svg_icon_button(
                                    "pip-mute-btn",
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
                                    "pip-deaf-btn",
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
                        })
                        .child(
                            svg_icon_button("pip-disc-btn", "icons/phone-off.svg", false, true)
                                .on_click(move |_, _, cx| {
                                    bridge_disc.update(cx, |b, cx| b.leave_voice(cx));
                                }),
                        ),
                ),
        );

        let mut wrapper = div().absolute().occlude();
        wrapper = match self.corner {
            PipCorner::BottomRight => wrapper.bottom(px(16.0)).right(px(16.0)),
            PipCorner::BottomLeft => wrapper.bottom(px(16.0)).left(px(330.0)),
            PipCorner::TopRight => wrapper.top(px(48.0)).right(px(16.0)),
        };
        wrapper.child(card).into_any_element()
    }
}

// ============================================================================
// IncomingCallOverlay (Ringing DM / Group Call Notification)
// ============================================================================

#[derive(Debug, Clone)]
struct IncomingCallState {
    room_id: String,
    caller: User,
}

pub struct IncomingCallOverlay {
    bridge: Entity<AppBridge>,
    incoming: Option<IncomingCallState>,
    is_responding: bool,
    needs_focus: bool,
    focus_handle: FocusHandle,
    _sub: Subscription,
    _core_task: Task<()>,
}

impl Focusable for IncomingCallOverlay {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl IncomingCallOverlay {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let (core, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<CoreEvent>();
        rt.spawn(async move {
            let mut core_rx = core.subscribe();
            loop {
                if tx.is_closed() {
                    break;
                }
                match core_rx.recv().await {
                    Ok(ev) => {
                        if matches!(
                            ev,
                            CoreEvent::CallIncoming { .. } | CoreEvent::CallEnded { .. }
                        ) && tx.send(ev).is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let core_task = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                if this
                    .update(cx, |overlay, cx| {
                        overlay.handle_core_event(ev, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let sub = cx.observe(&bridge, |this, b, cx| {
            if b.read(cx).snapshot.active_voice_channel_id.is_some() && this.incoming.is_some() {
                this.incoming = None;
                this.is_responding = false;
                this.needs_focus = false;
                cx.notify();
            }
        });

        Self {
            bridge,
            incoming: None,
            is_responding: false,
            needs_focus: false,
            focus_handle: cx.focus_handle(),
            _sub: sub,
            _core_task: core_task,
        }
    }

    fn handle_core_event(&mut self, ev: CoreEvent, cx: &mut Context<Self>) {
        match ev {
            CoreEvent::CallIncoming { payload } => {
                let room_id = payload
                    .get("room_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let caller = payload
                    .get("caller")
                    .and_then(|v| serde_json::from_value::<User>(v.clone()).ok());
                if !room_id.is_empty() {
                    if let Some(caller) = caller {
                        self.incoming = Some(IncomingCallState { room_id, caller });
                        self.is_responding = false;
                        self.needs_focus = true;
                        cx.notify();
                    }
                }
            }
            CoreEvent::CallEnded { payload, .. } => {
                let ended_room = payload
                    .get("room_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if let Some(ref cur) = self.incoming {
                    if ended_room.is_empty() || ended_room == cur.room_id {
                        self.incoming = None;
                        self.is_responding = false;
                        self.needs_focus = false;
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
    }

    fn accept_call(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.incoming.clone() else {
            return;
        };
        if self.is_responding {
            return;
        }
        self.is_responding = true;
        cx.notify();

        let (core, media, rt, settings) = {
            let b = self.bridge.read(cx);
            (
                Arc::clone(&b.core),
                Arc::clone(&b.media),
                b.rt.clone(),
                b.snapshot.settings.clone(),
            )
        };
        let room_id = call.room_id.clone();

        let task = rt.spawn(async move {
            let join_resp: VoiceJoinResponse = core
                .api()
                .accept_dm_call(&room_id)
                .await
                .map_err(|e| e.to_string())?;

            let audio_cfg = AudioInputConfig {
                mode: settings.audio_processing_mode,
                rnnoise_level: settings.rnnoise_level,
                vad_auto_sensitivity: settings.vad_auto_sensitivity,
                vad_sensitivity: settings.vad_sensitivity,
                vad_hangover: settings.vad_hangover as u64,
                echo_cancellation: settings.echo_cancellation,
                noise_suppression: settings.noise_suppression,
                auto_gain_control: settings.auto_gain_control,
                volume: settings.input_volume as f32,
            };
            let in_dev = if settings.audio_input_device_id.is_empty() {
                None
            } else {
                Some(settings.audio_input_device_id)
            };
            let out_dev = if settings.audio_output_device_id.is_empty() {
                None
            } else {
                Some(settings.audio_output_device_id)
            };

            media
                .connect(
                    join_resp.livekit_url,
                    join_resp.token,
                    true,
                    join_resp.e2ee_enabled.unwrap_or(false),
                    audio_cfg,
                    in_dev,
                    out_dev,
                )
                .await?;
            Ok::<String, String>(room_id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |overlay, cx| {
                overlay.is_responding = false;
                match res {
                    Ok(Ok(room_id)) => {
                        overlay.incoming = None;
                        overlay.bridge.update(cx, |b, cx| {
                            b.set_active_dm_call_room_id(Some(room_id.clone()), cx);
                            b.set_active_view(ActiveView::Dm { room_id }, cx);
                            b.refresh_snapshot(cx);
                        });
                    }
                    Ok(Err(err)) => {
                        overlay.bridge.update(cx, |b, cx| {
                            b.voice_error = Some(err);
                            cx.notify();
                        });
                    }
                    Err(join_err) => {
                        overlay.bridge.update(cx, |b, cx| {
                            b.voice_error = Some(format!("Erro ao atender chamada: {join_err}"));
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reject_call(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.incoming.take() else {
            return;
        };
        self.is_responding = false;
        self.needs_focus = false;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        rt.spawn(async move {
            let _ = core.api().reject_dm_call(&call.room_id).await;
        });
    }
}

impl Render for IncomingCallOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ref call) = self.incoming else {
            return div().into_any_element();
        };

        if self.needs_focus {
            self.needs_focus = false;
            window.focus(&self.focus_handle);
        }

        let (palette, base_url) = {
            let b = self.bridge.read(cx);
            (b.palette(), b.base_url.clone())
        };
        let caller_name = call
            .caller
            .display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&call.caller.username)
            .to_string();
        let avatar_url = call
            .caller
            .avatar_url
            .as_deref()
            .map(|u| resolve_media_url(&base_url, u))
            .filter(|s| !s.is_empty());
        let disabled = self.is_responding;

        div()
            .id("incoming-call-overlay")
            .track_focus(&self.focus_handle)
            .w(px(360.0))
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(12.0))
            .bg(rgb(palette.bg_darkest))
            .border_2()
            .border_color(rgb(palette.brand))
            .shadow_lg()
            .occlude()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.reject_call(cx);
                }
            }))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(avatar_circle(
                        &caller_name,
                        avatar_url.as_deref(),
                        52.0,
                        true,
                        None,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_color(rgb(palette.brand))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child(if disabled {
                                        "CONECTANDO..."
                                    } else {
                                        "CHAMADA RECEBIDA"
                                    }),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(rgb(palette.text_primary))
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child(caller_name),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .flex_shrink_0()
                    .child(
                        icon_circle_button("incoming-call-reject", "icons/phone-off.svg", false, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reject_call(cx);
                            })),
                    )
                    .child(
                        icon_circle_button("incoming-call-accept", "icons/phone.svg", true, false)
                            .bg(rgb(SPEAKING_GREEN))
                            .opacity(if disabled { 0.6 } else { 1.0 })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.accept_call(cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}
