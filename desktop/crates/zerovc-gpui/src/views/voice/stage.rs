use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, AppContext, ClickEvent, Context, Div, Entity, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Subscription, Task, Window,
};
use zerovc_core::events::CoreEvent;
use zerovc_core::types::{User, VoiceJoinResponse};
use zerovc_media::{AudioInputConfig, BridgeParticipant, MediaEvent};

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::theme::{
    avatar_circle, icon_circle_button, pill_badge, resolve_media_url, svg_icon, svg_icon_button,
    BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND,
    BRAND_HOVER, DND_RED, SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::video::VideoSurfaceView;

#[derive(Debug, Clone)]
struct StageParticipant {
    user_id: String,
    display_name: String,
    avatar_url: Option<String>,
    is_local: bool,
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

fn build_stage_participants(
    bridge: &AppBridge,
    live_participants: &[BridgeParticipant],
    deafened_identities: &[String],
) -> Vec<StageParticipant> {
    let local_user = bridge.snapshot.current_user.as_ref();
    let local_id = local_user.map(|u| u.id.as_str()).unwrap_or("");
    let active_channel_id = bridge.snapshot.active_voice_channel_id.as_deref();

    let mut sessions_by_uid = HashMap::new();
    if let Some(cid) = active_channel_id {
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

        by_uid.insert(
            uid.clone(),
            StageParticipant {
                user_id: uid.clone(),
                display_name: name,
                avatar_url,
                is_local,
                is_speaking: bridge.is_user_speaking(uid),
                is_muted,
                is_deafened,
                is_camera_on: if is_local { bridge.voice_camera_on } else { false },
                is_screensharing: if is_local {
                    bridge.snapshot.voice_screensharing || vs.is_screensharing
                } else {
                    vs.is_screensharing
                },
                has_screen_audio: false,
            },
        );
    }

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
            entry.is_speaking = entry.is_speaking || lp.is_speaking;
            if is_local {
                entry.is_camera_on = bridge.voice_camera_on || lp.is_camera_enabled;
                entry.is_screensharing =
                    entry.is_screensharing || lp.is_screen_share_enabled;
            } else {
                entry.is_camera_on = lp.is_camera_enabled;
                entry.is_screensharing = entry.is_screensharing || lp.is_screen_share_enabled;
                entry.is_muted = entry.is_muted || !lp.is_microphone_enabled;
            }
            if lp.has_screen_share_audio {
                entry.has_screen_audio = true;
            }
        }
    }

    if let Some(me) = local_user {
        if active_channel_id.is_some() && !by_uid.contains_key(&me.id) {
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
            by_uid.insert(
                me.id.clone(),
                StageParticipant {
                    user_id: me.id.clone(),
                    display_name,
                    avatar_url,
                    is_local: true,
                    is_speaking: bridge.is_user_speaking(&me.id),
                    is_muted: bridge.snapshot.voice_muted,
                    is_deafened: bridge.snapshot.voice_deafened,
                    is_camera_on: bridge.voice_camera_on,
                    is_screensharing: bridge.snapshot.voice_screensharing,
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
    if let Some(ref cid) = bridge.snapshot.active_voice_channel_id {
        for g in &bridge.snapshot.guilds {
            if let Some(ch) = g.channels.iter().find(|c| &c.id == cid) {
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
            .bg(rgb(BG_DARKER))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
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
                            .text_color(rgb(TEXT_PRIMARY))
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
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .text_xs()
                                    .child("Volume do Participante"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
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
                    .border_color(rgba(BORDER_SUBTLE))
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
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .text_xs()
                                    .child("Volume da Transmissão"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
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
            .bg(rgb(BG_DARKEST))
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
                            rgb(BRAND)
                        }
                    } else {
                        rgb(BG_ACTIVE)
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
            .bg(rgb(BG_ACTIVE))
            .text_color(rgb(TEXT_PRIMARY))
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_HOVER)))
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
        has_spotlight: bool,
        is_fullscreen: bool,
        cx: &mut Context<V>,
        on_set_screenshare_menu: impl Fn(&mut V, bool, &mut Context<V>) + Clone + 'static,
        on_toggle_fullscreen: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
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
                icon_circle_button("voicebar-screenshare", "icons/monitor.svg", screensharing, false)
                    .when(screensharing, |d| {
                        d.bg(rgb(SPEAKING_GREEN)).hover(|s| s.opacity(0.9))
                    })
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
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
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
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                on_ss_switch(this, false, cx);
                                bridge_ss_switch.update(cx, |b, cx| {
                                    b.open_modal(ActiveModal::ScreenShare, cx);
                                });
                            }))
                            .child(svg_icon("icons/monitor.svg", 14.0, rgb(TEXT_PRIMARY)))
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
                                let (media, rt) = {
                                    let b = bridge_ss_stop.read(cx);
                                    (Arc::clone(&b.media), b.rt.clone())
                                };
                                let b_refresh = bridge_ss_stop.clone();
                                let task = rt.spawn(async move {
                                    media.stop_screen_share(true).await;
                                });
                                cx.spawn(async move |_, cx| {
                                    let _ = task.await;
                                    let _ = b_refresh.update(cx, |b, cx| b.refresh_snapshot(cx));
                                })
                                .detach();
                            }))
                            .child(svg_icon("icons/x.svg", 14.0, rgb(DND_RED)))
                            .child("Parar compartilhamento"),
                    ),
            );
        }

        let mut bar = div()
            .px(px(14.0))
            .py(px(8.0))
            .rounded(px(999.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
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
            .child(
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
                .when(camera_on, |d| {
                    d.bg(rgb(BRAND)).hover(|s| s.bg(rgb(BRAND_HOVER)))
                })
                .on_click(move |_, _, cx| {
                    bridge_cam.update(cx, |b, cx| b.toggle_camera(!camera_on, cx));
                }),
            )
            .child(screenshare_wrap);

        if has_spotlight {
            bar = bar.child(
                icon_circle_button(
                    "voicebar-fullscreen",
                    if is_fullscreen {
                        "icons/minimize-2.svg"
                    } else {
                        "icons/maximize-2.svg"
                    },
                    is_fullscreen,
                    false,
                )
                .when(is_fullscreen, |d| {
                    d.bg(rgb(BRAND)).hover(|s| s.bg(rgb(BRAND_HOVER)))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    on_toggle_fullscreen(this, window, cx);
                })),
            );
        }

        bar.child(
            icon_circle_button("voicebar-disconnect", "icons/phone-off.svg", false, true).on_click(
                move |_, _, cx| {
                    bridge_disc.update(cx, |b, cx| {
                        b.leave_voice(cx);
                    });
                },
            ),
        )
    }
}

// ============================================================================
// FullscreenVideoOverlay
// ============================================================================

pub struct FullscreenVideoOverlay;

impl FullscreenVideoOverlay {
    pub fn render<V: 'static>(
        title: String,
        surface: Entity<VideoSurfaceView>,
        control_bar: Div,
        cx: &mut Context<V>,
        on_exit_fullscreen: impl Fn(&mut V, &mut Context<V>) + Clone + 'static,
    ) -> Stateful<Div> {
        let on_exit_btn = on_exit_fullscreen.clone();
        let on_exit_dbl = on_exit_fullscreen;

        div()
            .id("voice-fullscreen-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(BG_DARKEST))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .h(px(48.0))
                    .px(px(16.0))
                    .bg(rgba(0x111214cc))
                    .border_b_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(pill_badge("AO VIVO", DND_RED, TEXT_PRIMARY))
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .id("fullscreen-exit-btn")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_ACTIVE))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                on_exit_btn(this, cx);
                            }))
                            .child(svg_icon("icons/minimize-2.svg", 14.0, rgb(TEXT_PRIMARY)))
                            .child("Sair da Tela Cheia (Esc)"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .relative()
                    .child(
                        div()
                            .id("fullscreen-video-surface")
                            .size_full()
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                if ev.click_count() >= 2 {
                                    on_exit_dbl(this, cx);
                                }
                            }))
                            .child(surface),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(18.0))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(control_bar),
                    ),
            )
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
    is_fullscreen: bool,
    show_screenshare_menu: bool,
    volume_popover_user_id: Option<String>,
    user_volumes: HashMap<String, f32>,
    stream_volumes: HashMap<String, f32>,
    focus_handle: FocusHandle,
    _sub: Subscription,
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

        let sub = cx.observe(&bridge, |this, _, cx| {
            this.sync_video_surfaces(cx);
            cx.notify();
        });

        let mut view = Self {
            bridge,
            live_participants: Vec::new(),
            deafened_identities: Vec::new(),
            video_surfaces: HashMap::new(),
            spotlight_stream_key: None,
            is_fullscreen: false,
            show_screenshare_menu: false,
            volume_popover_user_id: None,
            user_volumes: HashMap::new(),
            stream_volumes: HashMap::new(),
            focus_handle: cx.focus_handle(),
            _sub: sub,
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
                self.is_fullscreen = false;
                self.show_screenshare_menu = false;
                self.volume_popover_user_id = None;
            }
            MediaEvent::TrackUpdated | MediaEvent::NativeScreenShareEvent { .. } => {}
            _ => return,
        }
        self.sync_video_surfaces(cx);
        cx.notify();
    }

    fn current_participants(&self, cx: &Context<Self>) -> Vec<StageParticipant> {
        let b = self.bridge.read(cx);
        build_stage_participants(b, &self.live_participants, &self.deafened_identities)
    }

    fn sync_video_surfaces(&mut self, cx: &mut Context<Self>) {
        let on_stage = matches!(self.bridge.read(cx).active_view, ActiveView::VoiceStage);
        let participants = self.current_participants(cx);
        let mut available_keys: HashSet<String> = HashSet::new();
        let mut surface_keys: HashSet<String> = HashSet::new();

        for p in &participants {
            if p.is_camera_on {
                let cam_key = format!("{}:camera", p.user_id);
                available_keys.insert(cam_key.clone());
                if on_stage {
                    surface_keys.insert(cam_key);
                }
            }
            if p.is_screensharing {
                available_keys.insert(format!("{}:screen_share", p.user_id));
            }
        }

        if let Some(ref spotlight) = self.spotlight_stream_key {
            if !available_keys.contains(spotlight) {
                self.set_stream_subscription(spotlight, false, cx);
                self.spotlight_stream_key = None;
                self.is_fullscreen = false;
            } else if on_stage {
                // Only create/retain :screen_share surfaces when spotlighted on VoiceStage.
                surface_keys.insert(spotlight.clone());
            }
        }

        self.video_surfaces.retain(|k, _| surface_keys.contains(k));
        for key in surface_keys {
            if !self.video_surfaces.contains_key(&key) {
                let bridge = self.bridge.clone();
                let key_clone = key.clone();
                let entity = cx.new(|cx| VideoSurfaceView::new(bridge, key_clone, cx));
                self.video_surfaces.insert(key, entity);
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
        self.is_fullscreen = false;
        self.sync_video_surfaces(cx);
        cx.notify();
    }

    fn render_participant_card(
        &self,
        p: &StageParticipant,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let card_w = if compact { 184.0 } else { 272.0 };
        let card_h = if compact { 112.0 } else { 186.0 };
        let avatar_sz = if compact { 44.0 } else { 72.0 };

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
            rgba(BORDER_SUBTLE)
        };

        let spotlight_target = if p.is_screensharing {
            Some(screen_key.clone())
        } else if p.is_camera_on {
            Some(cam_key.clone())
        } else {
            None
        };

        let mut card = div()
            .id(SharedString::from(format!("voice-card-{}", p.user_id)))
            .relative()
            .w(px(card_w))
            .h(px(card_h))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_2()
            .border_color(border_col)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();

        if let Some(target_key) = spotlight_target {
            card = card.cursor_pointer().on_click(cx.listener(
                move |this, ev: &ClickEvent, window, cx| {
                    this.spotlight_stream(target_key.clone(), cx);
                    if ev.click_count() >= 2 {
                        this.is_fullscreen = !this.is_fullscreen;
                        if this.is_fullscreen {
                            window.focus(&this.focus_handle);
                        }
                        cx.notify();
                    }
                },
            ));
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

        // Top badges (LIVE screenshare / camera / watch button)
        if p.is_screensharing || p.is_camera_on {
            let mut top_row = div()
                .absolute()
                .top(px(8.0))
                .left(px(8.0))
                .right(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0));

            let mut left_badges = div().flex().items_center().gap(px(4.0));
            if p.is_screensharing {
                left_badges = left_badges.child(pill_badge("AO VIVO", DND_RED, TEXT_PRIMARY));
            }
            if p.is_camera_on {
                left_badges = left_badges.child(pill_badge("CAM", SPEAKING_GREEN, TEXT_PRIMARY));
            }
            top_row = top_row.child(left_badges);

            if p.is_screensharing && !compact {
                let sk = screen_key;
                top_row = top_row.child(
                    div()
                        .id(SharedString::from(format!("watch-screen-{}", p.user_id)))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(rgb(BRAND))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BRAND_HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.spotlight_stream(sk.clone(), cx);
                        }))
                        .child("Assistir Tela"),
                );
            }

            card = card.child(top_row);
        }

        // Bottom info + status badges + per-participant volume trigger
        let mut status_badges = div().flex().items_center().gap(px(4.0));
        if p.is_muted {
            status_badges = status_badges.child(svg_icon("icons/mic-off.svg", 13.0, rgb(DND_RED)));
        }
        if p.is_deafened {
            status_badges =
                status_badges.child(svg_icon("icons/headphone-off.svg", 13.0, rgb(DND_RED)));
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
                        rgb(BRAND)
                    } else {
                        rgba(0x111214aa)
                    })
                    .text_color(rgb(TEXT_PRIMARY))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.volume_popover_user_id.as_deref() == Some(uid_vol.as_str()) {
                            this.volume_popover_user_id = None;
                        } else {
                            this.volume_popover_user_id = Some(uid_vol.clone());
                        }
                        cx.notify();
                    }))
                    .child(svg_icon("icons/volume.svg", 13.0, rgb(TEXT_PRIMARY))),
            );
        }

        let name_label = if p.is_local {
            format!("{} (Você)", p.display_name)
        } else {
            p.display_name.clone()
        };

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
                        .text_color(rgb(TEXT_PRIMARY))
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
}

impl Render for VoiceStageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (active_voice_id, title, muted, deafened, camera_on, screensharing, voice_error) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.active_voice_channel_id.clone(),
                active_voice_title(b),
                b.snapshot.voice_muted,
                b.snapshot.voice_deafened,
                b.voice_camera_on,
                b.snapshot.voice_screensharing,
                b.voice_error.clone(),
            )
        };

        let participants = self.current_participants(cx);
        let has_spotlight = self.spotlight_stream_key.is_some();
        if !screensharing {
            self.show_screenshare_menu = false;
        }
        let show_screenshare_menu = self.show_screenshare_menu;

        let control_bar = VoiceControlBar::render(
            self.bridge.clone(),
            muted,
            deafened,
            camera_on,
            screensharing,
            show_screenshare_menu,
            has_spotlight,
            self.is_fullscreen,
            cx,
            |this, open, cx| {
                this.show_screenshare_menu = open;
                cx.notify();
            },
            |this, window, cx| {
                this.is_fullscreen = !this.is_fullscreen;
                if this.is_fullscreen {
                    window.focus(&this.focus_handle);
                }
                cx.notify();
            },
        );

        // Fullscreen video overlay mode
        if self.is_fullscreen {
            if let Some(ref sk) = self.spotlight_stream_key {
                if let Some(surface) = self.video_surfaces.get(sk).cloned() {
                    let spotlight_title = self.spotlight_owner_label(sk, &participants);
                    return div()
                        .id("voice-stage-root-fs")
                        .track_focus(&self.focus_handle)
                        .relative()
                        .size_full()
                        .bg(rgb(BG_DARKEST))
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                            if ev.keystroke.key == "escape" {
                                if this.show_screenshare_menu {
                                    this.show_screenshare_menu = false;
                                } else {
                                    this.is_fullscreen = false;
                                }
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if this.show_screenshare_menu {
                                this.show_screenshare_menu = false;
                                cx.notify();
                            }
                        }))
                        .child(FullscreenVideoOverlay::render(
                            spotlight_title,
                            surface,
                            control_bar,
                            cx,
                            |this, cx| {
                                this.is_fullscreen = false;
                                cx.notify();
                            },
                        ));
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
                        .bg(rgb(BG_ACTIVE))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_HOVER)))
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
                        .bg(rgb(BRAND))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BRAND_HOVER)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.is_fullscreen = true;
                            window.focus(&this.focus_handle);
                            cx.notify();
                        }))
                        .child(svg_icon("icons/maximize-2.svg", 13.0, rgb(TEXT_PRIMARY)))
                        .child("Tela Cheia"),
                );
        }

        let header = div()
            .w_full()
            .h(px(48.0))
            .px(px(16.0))
            .bg(rgb(BG_DARKER))
            .border_b_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(svg_icon("icons/volume.svg", 16.0, rgb(TEXT_SECONDARY)))
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(pill_badge(
                        format!("{} na chamada", participants.len()),
                        BG_ACTIVE,
                        TEXT_SECONDARY,
                    )),
            )
            .child(header_actions);

        // Main stage body
        let stage_body: AnyElement = if active_voice_id.is_none() && participants.is_empty() {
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
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Você não está em um canal de voz"),
                )
                .child(
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .text_xs()
                        .child("Selecione um canal de voz na barra lateral para entrar."),
                )
                .into_any_element()
        } else if let Some(ref sk) = self.spotlight_stream_key {
            let surface_opt = self.video_surfaces.get(sk).cloned();
            let spotlight_label = self.spotlight_owner_label(sk, &participants);

            let mut strip = div()
                .id("stage-spotlight-strip")
                .w_full()
                .h(px(128.0))
                .px(px(12.0))
                .py(px(8.0))
                .overflow_x_scroll()
                .flex()
                .items_center()
                .gap(px(10.0))
                .flex_shrink_0();

            for p in &participants {
                strip = strip.child(self.render_participant_card(p, true, cx));
            }

            let spotlight_box = div()
                .id("stage-spotlight-video")
                .flex_1()
                .w_full()
                .min_h(px(220.0))
                .rounded(px(12.0))
                .bg(rgb(BG_DARKEST))
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
                .overflow_hidden()
                .relative()
                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                    if ev.click_count() >= 2 {
                        this.is_fullscreen = !this.is_fullscreen;
                        if this.is_fullscreen {
                            window.focus(&this.focus_handle);
                        }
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
                        .text_color(rgb(TEXT_MUTED))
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
                        .child(pill_badge("AO VIVO", DND_RED, TEXT_PRIMARY))
                        .child(
                            div()
                                .text_color(rgb(TEXT_PRIMARY))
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
                .child(strip)
                .into_any_element()
        } else {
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
                grid = grid.child(self.render_participant_card(p, false, cx));
            }
            grid.into_any_element()
        };

        let mut root = div()
            .id("voice-stage-root")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(rgb(BG_ELEVATED))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    if this.show_screenshare_menu {
                        this.show_screenshare_menu = false;
                        cx.notify();
                    } else if this.is_fullscreen {
                        this.is_fullscreen = false;
                        cx.notify();
                    } else if this.volume_popover_user_id.is_some() {
                        this.volume_popover_user_id = None;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                let mut changed = false;
                if this.volume_popover_user_id.is_some() {
                    this.volume_popover_user_id = None;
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
                    .border_color(rgba(BORDER_SUBTLE))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err),
            );
        }

        root = root.child(stage_body).child(
            div()
                .w_full()
                .py(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(control_bar),
        );

        if let Some(ref target_uid) = self.volume_popover_user_id {
            if let Some(p) = participants.iter().find(|p| &p.user_id == target_uid) {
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
                        cx.notify();
                    },
                );

                root = root.child(
                    div()
                        .absolute()
                        .bottom(px(76.0))
                        .right(px(24.0))
                        .child(popover),
                );
            }
        }

        root
    }
}

// ============================================================================
// VoiceFloatingPiP (Compact Picture-in-Picture when browsing text chat in call)
// ============================================================================

pub struct VoiceFloatingPiP {
    bridge: Entity<AppBridge>,
    live_participants: Vec<BridgeParticipant>,
    active_preview_key: Option<String>,
    preview_surface: Option<Entity<VideoSurfaceView>>,
    is_minimized: bool,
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
            is_minimized: false,
            _sub: sub,
            _media_task: media_task,
        };
        pip.sync_preview(cx);
        pip
    }

    fn pick_preview_stream_key(&self, cx: &Context<Self>) -> Option<String> {
        let b = self.bridge.read(cx);
        if b.snapshot.active_voice_channel_id.is_none()
            || matches!(b.active_view, ActiveView::VoiceStage)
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
        if next_key == self.active_preview_key {
            return;
        }
        self.active_preview_key = next_key.clone();
        self.preview_surface = next_key.map(|k| {
            let bridge = self.bridge.clone();
            cx.new(|cx| VideoSurfaceView::new(bridge, k, cx))
        });
    }
}

impl Render for VoiceFloatingPiP {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (in_call, on_stage, channel_title, muted, deafened, participant_count) = {
            let b = self.bridge.read(cx);
            let participants = build_stage_participants(b, &self.live_participants, &[]);
            (
                b.snapshot.active_voice_channel_id.is_some(),
                matches!(b.active_view, ActiveView::VoiceStage),
                active_voice_title(b),
                b.snapshot.voice_muted,
                b.snapshot.voice_deafened,
                participants.len(),
            )
        };

        if !in_call || on_stage {
            return div().into_any_element();
        }

        let bridge_open = self.bridge.clone();
        let bridge_mute = self.bridge.clone();
        let bridge_deaf = self.bridge.clone();
        let bridge_disc = self.bridge.clone();

        let mut card = div()
            .id("voice-floating-pip")
            .w(px(276.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .overflow_hidden()
            .flex()
            .flex_col();

        if !self.is_minimized {
            if let Some(ref surface) = self.preview_surface {
                let b_click = self.bridge.clone();
                card = card.child(
                    div()
                        .id("pip-video-preview")
                        .w_full()
                        .h(px(142.0))
                        .bg(rgb(BG_DARKEST))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            b_click.update(cx, |b, cx| {
                                b.set_active_view(ActiveView::VoiceStage, cx);
                            });
                        })
                        .child(surface.clone()),
                );
            }
        }

        let has_preview = self.preview_surface.is_some();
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
                                        .bg(rgb(SPEAKING_GREEN)),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(rgb(SPEAKING_GREEN))
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .child("Voz Conectada"),
                                ),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(rgb(TEXT_MUTED))
                                .text_size(px(11.0))
                                .child(format!("{channel_title} • {participant_count}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .when(has_preview, |d| {
                            d.child(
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
                        })
                        .child(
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
                        .child(
                            svg_icon_button("pip-disc-btn", "icons/phone-off.svg", false, true)
                                .on_click(move |_, _, cx| {
                                    bridge_disc.update(cx, |b, cx| b.leave_voice(cx));
                                }),
                        ),
                ),
        );

        card.into_any_element()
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

        let base_url = self.bridge.read(cx).base_url.clone();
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
            .w(px(320.0))
            .p(px(16.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_2()
            .border_color(rgb(SPEAKING_GREEN))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.reject_call(cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(avatar_circle(
                        &caller_name,
                        avatar_url.as_deref(),
                        44.0,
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
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child(caller_name),
                            )
                            .child(
                                div()
                                    .text_color(rgb(SPEAKING_GREEN))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(if disabled {
                                        "Conectando..."
                                    } else {
                                        "Chamada de voz recebida..."
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(16.0))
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
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.accept_call(cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}
