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
                .map(|g| {
                    CenterTitle::Plain(g.name.clone().unwrap_or_else(|| "Grupo DM".to_string()))
                }),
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
            can_back,
            can_forward,
            inbox_open,
            in_chat_view,
        ) = {
            let b = self.bridge.read(cx);
            let in_chat = matches!(
                b.active_view,
                ActiveView::GuildChannel { .. } | ActiveView::Dm { .. } | ActiveView::DmGroup { .. }
            );
            (
                b.palette(),
                b.update_available.clone(),
                b.is_updating,
                b.update_progress,
                b.update_error.clone(),
                b.update_status.clone(),
                Self::center_title(b),
                b.can_nav_back(),
                b.can_nav_forward(),
                b.inbox_open,
                in_chat,
            )
        };
        let is_maximized = window.is_maximized();
        let bridge_for_back = self.bridge.clone();
        let bridge_for_forward = self.bridge.clone();
        let bridge_for_search = self.bridge.clone();
        let bridge_for_update = self.bridge.clone();
        let bridge_for_inbox = self.bridge.clone();
        let bridge_for_help = self.bridge.clone();
        let bridge_for_close = self.bridge.clone();

        let mut back_btn = div()
            .id("titlebar-back-btn")
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .child(svg_icon(
                "icons/arrow-left.svg",
                15.0,
                rgb(if can_back {
                    palette.text_secondary
                } else {
                    palette.text_muted
                }),
            ));
        if can_back {
            back_btn = back_btn
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(palette.bg_hover)))
                .on_click(move |_, _, cx| {
                    bridge_for_back.update(cx, |b, cx| b.nav_back(cx));
                });
        } else {
            back_btn = back_btn.opacity(0.4);
        }

        let mut forward_btn = div()
            .id("titlebar-forward-btn")
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .child(svg_icon(
                "icons/arrow-right.svg",
                15.0,
                rgb(if can_forward {
                    palette.text_secondary
                } else {
                    palette.text_muted
                }),
            ));
        if can_forward {
            forward_btn = forward_btn
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(palette.bg_hover)))
                .on_click(move |_, _, cx| {
                    bridge_for_forward.update(cx, |b, cx| b.nav_forward(cx));
                });
        } else {
            forward_btn = forward_btn.opacity(0.4);
        }

        let search_btn = div()
            .id("titlebar-search-btn")
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(palette.bg_hover)))
            .on_click(move |_, _, cx| {
                bridge_for_search.update(cx, |b, cx| {
                    if in_chat_view {
                        b.trigger_chat_search(cx);
                    } else {
                        b.set_active_view(ActiveView::Home, cx);
                    }
                });
            })
            .child(svg_icon(
                "icons/search.svg",
                15.0,
                rgb(palette.text_secondary),
            ));

        let left = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .pl(px(8.0))
            .flex_shrink_0()
            .child(back_btn)
            .child(forward_btn)
            .child(search_btn);

        let mut right = div().flex().items_center().gap(px(4.0)).h_full();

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
                btn = btn.cursor_pointer().on_click(move |_, _, cx| {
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

        let mut inbox_btn = div()
            .id("titlebar-inbox-btn")
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(palette.bg_hover)))
            .on_click(move |_, _, cx| {
                bridge_for_inbox.update(cx, |b, cx| b.toggle_inbox(cx));
            })
            .child(svg_icon(
                "icons/inbox.svg",
                15.0,
                rgb(if inbox_open {
                    palette.text_primary
                } else {
                    palette.text_secondary
                }),
            ));
        if inbox_open {
            inbox_btn = inbox_btn.bg(rgb(palette.bg_hover));
        }

        let help_btn = div()
            .id("titlebar-help-btn")
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(palette.bg_hover)))
            .on_click(move |_, _, cx| {
                bridge_for_help.update(cx, |b, cx| b.open_help_modal(cx));
            })
            .child(svg_icon(
                "icons/help-circle.svg",
                15.0,
                rgb(palette.text_secondary),
            ));

        let divider = div()
            .w(px(1.0))
            .h(px(16.0))
            .bg(rgba(palette.border_subtle))
            .mx(px(4.0))
            .flex_shrink_0();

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

        right = right
            .flex_shrink_0()
            .child(inbox_btn)
            .child(help_btn)
            .child(divider)
            .child(win_controls);

        let drag_area = div()
            .id("titlebar-drag-area")
            .flex_1()
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            });

        let mut center_overlay = div()
            .absolute()
            .inset_0()
            .px(px(220.0))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0));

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
                center_overlay = center_overlay.child(badge).child(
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
                center_overlay = center_overlay.child(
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
            .relative()
            .w_full()
            .h(px(36.0))
            .bg(rgb(palette.bg_darkest))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(center_overlay)
            .child(left)
            .child(drag_area)
            .child(right)
    }
}
