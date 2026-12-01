use gpui::{
    div, px, rgb, rgba, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window,
    WindowControlArea,
};

use crate::bridge::{ActiveView, AppBridge};
use crate::theme::{
    pill_badge, BG_DARKEST, BG_HOVER, BORDER_SUBTLE, BRAND, DND_RED, SPEAKING_GREEN,
    STREAMER_PURPLE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

pub struct TitleBar {
    bridge: Entity<AppBridge>,
    _sub: Subscription,
}

impl TitleBar {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self { bridge, _sub: sub }
    }

    fn context_subtitle(bridge: &AppBridge) -> Option<String> {
        match &bridge.active_view {
            ActiveView::Home => bridge.snapshot.current_user.as_ref().map(|_| "Amigos".to_string()),
            ActiveView::GuildChannel {
                guild_id,
                channel_id,
            } => {
                let guild = bridge.snapshot.guilds.iter().find(|g| &g.id == guild_id)?;
                let ch_name = guild
                    .channels
                    .iter()
                    .find(|c| &c.id == channel_id)
                    .map(|c| format!("#{}", c.name));
                Some(match ch_name {
                    Some(ch) => format!("{}  •  {}", guild.name, ch),
                    None => guild.name.clone(),
                })
            }
            ActiveView::Dm { room_id } => bridge
                .snapshot
                .dm_rooms
                .iter()
                .find(|r| &r.id == room_id)
                .map(|r| {
                    let name = r
                        .recipient
                        .display_name
                        .as_deref()
                        .unwrap_or(&r.recipient.username);
                    format!("@{name}")
                }),
            ActiveView::DmGroup { group_id } => bridge
                .snapshot
                .dm_groups
                .iter()
                .find(|g| &g.id == group_id)
                .map(|g| g.name.clone().unwrap_or_else(|| "Grupo DM".to_string())),
            ActiveView::VoiceStage => Some("Palco de Voz".to_string()),
        }
    }
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (is_streamer, update_available, is_updating, update_progress, update_error, subtitle) = {
            let b = self.bridge.read(cx);
            (
                b.is_streamer_mode(),
                b.update_available.clone(),
                b.is_updating,
                b.update_progress,
                b.update_error.clone(),
                Self::context_subtitle(b),
            )
        };
        let is_maximized = window.is_maximized();
        let bridge_for_update = self.bridge.clone();

        let mut left = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pl(px(12.0))
            .child(
                div()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded(px(4.0))
                    .bg(rgb(BRAND))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_size(px(9.0))
                    .font_weight(FontWeight::BOLD)
                    .child("Z"),
            )
            .child(
                div()
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("ZeroVC"),
            );

        if let Some(sub) = subtitle {
            left = left.child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child(format!("— {sub}")),
            );
        }

        let mut right = div().flex().items_center().gap(px(6.0)).h_full();

        if is_streamer {
            right = right.child(pill_badge("Modo Streamer", STREAMER_PURPLE, TEXT_PRIMARY));
        }

        if let Some(update) = update_available {
            let (label, badge_bg) = if is_updating {
                let text = match update_progress {
                    Some(p) if p.installing => "Instalando atualização...".to_string(),
                    Some(p) if p.percent > 0.0 => format!("Atualizando {:.0}%...", p.percent),
                    _ => "Baixando atualização...".to_string(),
                };
                (text, BRAND)
            } else if let Some(ref err) = update_error {
                let short_err: String = err.chars().take(36).collect();
                (
                    format!("Erro ao atualizar ({short_err}) • Tentar"),
                    DND_RED,
                )
            } else {
                (
                    format!("Atualização disponível v{}", update.version),
                    SPEAKING_GREEN,
                )
            };

            let mut btn = div()
                .id("titlebar-update-btn")
                .child(pill_badge(label, badge_bg, TEXT_PRIMARY));
            if !is_updating {
                btn = btn
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        bridge_for_update.update(cx, |b, cx| {
                            b.apply_available_update(cx);
                        });
                    });
            }
            right = right.child(btn);
        } else if let Some(err) = update_error {
            let short_err: String = err.chars().take(40).collect();
            right = right.child(pill_badge(
                format!("Erro atualização: {short_err}"),
                DND_RED,
                TEXT_PRIMARY,
            ));
        }

        let win_controls = div()
            .flex()
            .items_center()
            .h_full()
            .child(
                div()
                    .id("win-min-btn")
                    .window_control_area(WindowControlArea::Min)
                    .w(px(42.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_xs()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                    .on_click(|_, window, _| {
                        window.minimize_window();
                    })
                    .child("─"),
            )
            .child(
                div()
                    .id("win-max-btn")
                    .window_control_area(WindowControlArea::Max)
                    .w(px(42.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_xs()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                    .on_click(|_, window, _| {
                        window.zoom_window();
                    })
                    .child(if is_maximized { "❐" } else { "□" }),
            )
            .child(
                div()
                    .id("win-close-btn")
                    .window_control_area(WindowControlArea::Close)
                    .w(px(44.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_xs()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                    .on_click(|_, window, _| {
                        window.remove_window();
                    })
                    .child("✕"),
            );

        right = right.child(win_controls);

        div()
            .w_full()
            .h(px(32.0))
            .bg(rgb(BG_DARKEST))
            .border_b_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(left)
            .child(
                div()
                    .id("titlebar-drag-area")
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_move();
                    }),
            )
            .child(right)
    }
}
