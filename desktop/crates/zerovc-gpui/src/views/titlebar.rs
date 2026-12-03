use gpui::{
    div, img, px, rgb, rgba, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ObjectFit, ParentElement, Render, StatefulInteractiveElement, Styled, StyledImage,
    Subscription, Window, WindowControlArea,
};

use crate::bridge::{ActiveView, AppBridge};
use crate::theme::{
    initials_for, pill_badge, resolve_media_url, svg_icon, DND_RED, SPEAKING_GREEN,
};

enum CenterTitle {
    Guild {
        initial: String,
        icon_url: Option<String>,
        label: String,
    },
    Plain(String),
}

pub struct TitleBar {
    bridge: Entity<AppBridge>,
    _sub: Subscription,
}

impl TitleBar {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self { bridge, _sub: sub }
    }

    fn center_title(bridge: &AppBridge) -> Option<CenterTitle> {
        match &bridge.active_view {
            ActiveView::Home => bridge
                .snapshot
                .current_user
                .as_ref()
                .map(|_| CenterTitle::Plain("Amigos".to_string())),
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
                let label = match ch_name {
                    Some(ch) => format!("{}  •  {}", guild.name, ch),
                    None => guild.name.clone(),
                };
                let icon_url = guild
                    .icon_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .map(|u| resolve_media_url(&bridge.base_url, u));
                let initial = initials_for(&guild.name)
                    .chars()
                    .next()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "?".to_string());
                Some(CenterTitle::Guild {
                    initial,
                    icon_url,
                    label,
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
                    CenterTitle::Plain(format!("@{name}"))
                }),
            ActiveView::DmGroup { group_id } => bridge
                .snapshot
                .dm_groups
                .iter()
                .find(|g| &g.id == group_id)
                .map(|g| CenterTitle::Plain(g.name.clone().unwrap_or_else(|| "Grupo DM".to_string()))),
            ActiveView::VoiceStage => Some(CenterTitle::Plain("Palco de Voz".to_string())),
        }
    }
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            palette,
            update_available,
            is_updating,
            update_progress,
            update_error,
            update_status,
            center_title,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.palette(),
                b.update_available.clone(),
                b.is_updating,
                b.update_progress,
                b.update_error.clone(),
                b.update_status.clone(),
                Self::center_title(b),
            )
        };
        let is_maximized = window.is_maximized();
        let bridge_for_update = self.bridge.clone();
        let bridge_for_close = self.bridge.clone();

        let left = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pl(px(12.0))
            .flex_shrink_0()
            .child(svg_icon("icons/zerovc-logo.svg", 16.0, rgb(palette.brand)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_color(rgb(palette.text_primary))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("ZeroVC"),
                    )
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_xs()
                            .child(format!("(v{})", env!("CARGO_PKG_VERSION"))),
                    ),
            );

        let mut right = div().flex().items_center().gap(px(6.0)).h_full();

        if let Some(update) = update_available {
            let (label, badge_bg) = if is_updating {
                let text = match update_progress {
                    Some(p) if p.installing => "Instalando atualização...".to_string(),
                    Some(p) if p.percent > 0.0 => format!("Atualizando {:.0}%...", p.percent),
                    _ => "Baixando atualização...".to_string(),
                };
                (text, palette.brand)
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
                .child(pill_badge(label, badge_bg, palette.text_primary));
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
                palette.text_primary,
            ));
        } else if let Some(status) = update_status {
            right = right.child(pill_badge(
                status,
                palette.bg_hover,
                palette.text_secondary,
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
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(palette.bg_hover)))
                    .on_click(|_, window, _| {
                        window.minimize_window();
                    })
                    .child(svg_icon("icons/minus.svg", 14.0, rgb(palette.text_secondary))),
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
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(palette.bg_hover)))
                    .on_click(|_, window, _| {
                        window.zoom_window();
                    })
                    .child(svg_icon(
                        if is_maximized {
                            "icons/copy.svg"
                        } else {
                            "icons/square.svg"
                        },
                        12.0,
                        rgb(palette.text_secondary),
                    )),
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
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(DND_RED)))
                    .on_click(move |_, window, cx| {
                        if bridge_for_close.read(cx).snapshot.settings.minimize_to_tray {
                            window.minimize_window();
                        } else {
                            window.remove_window();
                        }
                    })
                    .child(svg_icon("icons/x.svg", 14.0, rgb(palette.text_secondary))),
            );

        right = right.flex_shrink_0().child(win_controls);

        let mut drag_area = div()
            .id("titlebar-drag-area")
            .flex_1()
            .h_full()
            .px(px(12.0))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            });

        match center_title {
            Some(CenterTitle::Guild {
                initial,
                icon_url,
                label,
            }) => {
                let badge = if let Some(url) = icon_url {
                    div()
                        .w(px(16.0))
                        .h(px(16.0))
                        .rounded_full()
                        .overflow_hidden()
                        .flex_shrink_0()
                        .child(
                            img(url)
                                .size_full()
                                .rounded_full()
                                .object_fit(ObjectFit::Cover),
                        )
                } else {
                    div()
                        .w(px(16.0))
                        .h(px(16.0))
                        .rounded_full()
                        .bg(rgba((palette.brand << 8) | 0x4d))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(palette.text_primary))
                        .text_size(px(9.0))
                        .font_weight(FontWeight::BOLD)
                        .child(initial)
                };
                drag_area = drag_area.child(badge).child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(rgb(palette.text_secondary))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                );
            }
            Some(CenterTitle::Plain(label)) => {
                drag_area = drag_area.child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(rgb(palette.text_muted))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                );
            }
            None => {}
        }

        div()
            .w_full()
            .h(px(32.0))
            .bg(rgb(palette.bg_darkest))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(left)
            .child(drag_area)
            .child(right)
    }
}
