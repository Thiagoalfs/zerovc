use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, App, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window,
};
use serde_json::json;
use zerovc_core::types::ChannelType;

use crate::bridge::AppBridge;
use crate::modals::context_menu::ContextMenuAction;
use crate::theme::{
    handle_text_input_key_with_clipboard, svg_icon, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST,
    BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND, BRAND_HOVER, DND_RED, SPEAKING_GREEN, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};

const SLOWMODE_PRESETS: &[(i32, &str)] = &[
    (0, "Desativado"),
    (5, "5s"),
    (10, "10s"),
    (30, "30s"),
    (60, "1m"),
    (300, "5m"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveField {
    None,
    Name,
    Topic,
}

pub struct ChannelSettingsModal {
    bridge: Entity<AppBridge>,
    channel_id: String,
    guild_id: String,
    channel_type: ChannelType,
    found: bool,
    name_input: String,
    topic_input: String,
    slowmode_seconds: i32,
    is_private: bool,
    is_saving: bool,
    error: Option<String>,
    active_field: ActiveField,
    card_focus: FocusHandle,
    name_focus: FocusHandle,
    topic_focus: FocusHandle,
}

impl Focusable for ChannelSettingsModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.card_focus.clone()
    }
}

impl ChannelSettingsModal {
    pub fn new(bridge: Entity<AppBridge>, channel_id: String, cx: &mut Context<Self>) -> Self {
        let mut guild_id = String::new();
        let mut channel_type = ChannelType::Text;
        let mut name_input = String::new();
        let mut topic_input = String::new();
        let mut slowmode_seconds = 0;
        let mut is_private = false;
        let mut found = false;

        {
            let b = bridge.read(cx);
            for guild in &b.snapshot.guilds {
                if let Some(ch) = guild.channels.iter().find(|c| c.id == channel_id) {
                    guild_id = if ch.guild_id.is_empty() {
                        guild.id.clone()
                    } else {
                        ch.guild_id.clone()
                    };
                    channel_type = ch.channel_type;
                    name_input = ch.name.clone();
                    topic_input = ch.topic.clone().unwrap_or_default();
                    slowmode_seconds = ch.slowmode_seconds.unwrap_or(0);
                    is_private = ch.is_private.unwrap_or(false);
                    found = true;
                    break;
                }
            }
        }

        Self {
            bridge,
            channel_id,
            guild_id,
            channel_type,
            found,
            name_input,
            topic_input,
            slowmode_seconds,
            is_private,
            is_saving: false,
            error: None,
            active_field: ActiveField::None,
            card_focus: cx.focus_handle(),
            name_focus: cx.focus_handle(),
            topic_focus: cx.focus_handle(),
        }
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.is_saving || !self.found {
            return;
        }
        let name = self.name_input.trim().to_string();
        if name.is_empty() {
            self.error = Some("Informe o nome do canal.".to_string());
            cx.notify();
            return;
        }

        self.is_saving = true;
        self.error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let is_text = self.channel_type == ChannelType::Text;
        let patch = if is_text {
            json!({
                "name": name,
                "topic": self.topic_input.trim(),
                "slowmode_seconds": self.slowmode_seconds,
                "is_private": self.is_private,
            })
        } else {
            json!({
                "name": name,
                "is_private": self.is_private,
            })
        };

        let channel_id = self.channel_id.clone();
        let guild_id = self.guild_id.clone();

        let task = rt.spawn(async move {
            core.api()
                .update_channel(&channel_id, &patch)
                .await
                .map_err(|e| e.to_string())?;
            if !guild_id.is_empty() {
                let _ = core.fetch_guild_details(&guild_id).await;
            } else {
                let _ = core.hydrate().await;
            }
            Ok::<(), String>(())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_saving = false;
                match res {
                    Ok(Ok(())) => {
                        modal.bridge.update(cx, |b, cx| {
                            b.refresh_snapshot(cx);
                            b.close_modal(cx);
                        });
                    }
                    Ok(Err(err)) => {
                        modal.error = Some(err);
                        cx.notify();
                    }
                    Err(err) => {
                        modal.error = Some(err.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn request_delete(&self, cx: &mut Context<Self>) {
        if !self.found {
            return;
        }
        let gid = self.guild_id.clone();
        let cid = self.channel_id.clone();
        let display_name = self.name_input.trim().to_string();
        let label = if display_name.is_empty() {
            "este canal".to_string()
        } else {
            format!("#{display_name}")
        };
        self.bridge.update(cx, |b, cx| {
            b.open_global_confirm(
                "Excluir Canal",
                format!("Tem certeza que deseja excluir {label}? Esta ação não pode ser desfeita."),
                "Excluir Canal",
                true,
                ContextMenuAction::DeleteChannel {
                    guild_id: gid,
                    channel_id: cid,
                },
                cx,
            );
        });
    }
}

impl Render for ChannelSettingsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_text = self.channel_type == ChannelType::Text;
        let name_focused =
            self.name_focus.is_focused(window) && self.active_field == ActiveField::Name;
        let topic_focused =
            self.topic_focus.is_focused(window) && self.active_field == ActiveField::Topic;

        let header = div()
            .px(px(20.0))
            .py(px(16.0))
            .border_b_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(svg_icon("icons/settings.svg", 18.0, rgb(TEXT_SECONDARY)))
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("Configurações do Canal"),
                    ),
            )
            .child(
                div()
                    .id("channel-settings-close")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .child(svg_icon("icons/x.svg", 16.0, rgb(TEXT_MUTED))),
            );

        let mut body = div()
            .p(px(20.0))
            .flex()
            .flex_col()
            .gap(px(16.0));

        if !self.found {
            body = body.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child("Canal não encontrado."),
            );
        } else {
            // Nome do canal
            let name_display = if self.name_input.is_empty() {
                "nome-do-canal".to_string()
            } else {
                self.name_input.clone()
            };
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child("NOME DO CANAL"),
                    )
                    .child(
                        div()
                            .id("channel-settings-name-input")
                            .track_focus(&self.name_focus)
                            .h(px(38.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
                            .border_1()
                            .border_color(if name_focused {
                                rgb(BRAND)
                            } else {
                                rgba(BORDER_SUBTLE)
                            })
                            .flex()
                            .items_center()
                            .text_sm()
                            .text_color(if self.name_input.is_empty() {
                                rgb(TEXT_MUTED)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .overflow_hidden()
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.active_field = ActiveField::Name;
                                    window.focus(&this.name_focus);
                                    cx.notify();
                                }),
                            )
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                if ev.keystroke.key == "escape" {
                                    this.close(cx);
                                    return;
                                }
                                let clipboard_text =
                                    cx.read_from_clipboard().and_then(|item| item.text());
                                if handle_text_input_key_with_clipboard(
                                    &mut this.name_input,
                                    ev,
                                    100,
                                    clipboard_text.as_deref(),
                                ) {
                                    this.save(cx);
                                } else {
                                    cx.notify();
                                }
                            }))
                            .child(name_display),
                    ),
            );

            // Tópico do canal (apenas texto)
            if is_text {
                let topic_display = if self.topic_input.is_empty() {
                    "Sobre o que é este canal?".to_string()
                } else {
                    self.topic_input.clone()
                };
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_color(rgb(TEXT_MUTED))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .child("TÓPICO DO CANAL"),
                        )
                        .child(
                            div()
                                .id("channel-settings-topic-input")
                                .track_focus(&self.topic_focus)
                                .h(px(38.0))
                                .px(px(12.0))
                                .rounded(px(8.0))
                                .bg(rgb(BG_DARKEST))
                                .border_1()
                                .border_color(if topic_focused {
                                    rgb(BRAND)
                                } else {
                                    rgba(BORDER_SUBTLE)
                                })
                                .flex()
                                .items_center()
                                .text_sm()
                                .text_color(if self.topic_input.is_empty() {
                                    rgb(TEXT_MUTED)
                                } else {
                                    rgb(TEXT_PRIMARY)
                                })
                                .overflow_hidden()
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.active_field = ActiveField::Topic;
                                        window.focus(&this.topic_focus);
                                        cx.notify();
                                    }),
                                )
                                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                    if ev.keystroke.key == "escape" {
                                        this.close(cx);
                                        return;
                                    }
                                    let clipboard_text =
                                        cx.read_from_clipboard().and_then(|item| item.text());
                                    if handle_text_input_key_with_clipboard(
                                        &mut this.topic_input,
                                        ev,
                                        1024,
                                        clipboard_text.as_deref(),
                                    ) {
                                        this.save(cx);
                                    } else {
                                        cx.notify();
                                    }
                                }))
                                .child(topic_display),
                        ),
                );

                // Slowmode presets
                let mut presets_row = div().flex().flex_wrap().gap(px(6.0));
                for (secs, label) in SLOWMODE_PRESETS {
                    let secs_val = *secs;
                    let active = self.slowmode_seconds == secs_val;
                    presets_row = presets_row.child(
                        div()
                            .id(SharedString::from(format!("channel-slowmode-{secs_val}")))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(if active {
                                rgb(BRAND)
                            } else {
                                rgb(BG_DARKER)
                            })
                            .border_1()
                            .border_color(if active {
                                rgb(BRAND)
                            } else {
                                rgba(BORDER_SUBTLE)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .when(!active, |d| d.hover(|s| s.bg(rgb(BG_HOVER))))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.slowmode_seconds = secs_val;
                                cx.notify();
                            }))
                            .child(*label),
                    );
                }

                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_color(rgb(TEXT_MUTED))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .child("MODO LENTO (SLOWMODE)"),
                        )
                        .child(presets_row),
                );
            }

            // Toggle Canal Privado
            let checked = self.is_private;
            body = body.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(svg_icon("icons/lock.svg", 14.0, rgb(TEXT_SECONDARY)))
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("Canal Privado"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_xs()
                                    .child("Apenas membros e cargos selecionados poderão ver este canal."),
                            ),
                    )
                    .child(
                        div()
                            .id("channel-settings-private-toggle")
                            .w(px(44.0))
                            .h(px(24.0))
                            .p(px(2.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(if checked {
                                rgb(SPEAKING_GREEN)
                            } else {
                                rgb(BG_ACTIVE)
                            })
                            .flex()
                            .items_center()
                            .justify_end()
                            .when(!checked, |d| d.justify_start())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.is_private = !this.is_private;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded_full()
                                    .bg(rgb(TEXT_PRIMARY)),
                            ),
                    ),
            );
        }

        if let Some(err) = &self.error {
            body = body.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err.clone()),
            );
        }

        let footer = div()
            .px(px(20.0))
            .py(px(14.0))
            .bg(rgb(BG_DARKER))
            .border_t_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .id("channel-settings-delete")
                    .h(px(34.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgba(0xf23f4324))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when(self.found, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| this.request_delete(cx)))
                    })
                    .child(svg_icon("icons/trash-2.svg", 13.0, rgb(DND_RED)))
                    .child("Excluir Canal"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("channel-settings-cancel")
                            .h(px(34.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_ELEVATED))
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                            .child("Cancelar"),
                    )
                    .child(
                        div()
                            .id("channel-settings-save")
                            .h(px(34.0))
                            .px(px(16.0))
                            .rounded(px(8.0))
                            .bg(rgb(BRAND))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(self.found && !self.is_saving, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgb(BRAND_HOVER)))
                                    .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                            })
                            .when(!self.found || self.is_saving, |d| d.opacity(0.6))
                            .child(if self.is_saving {
                                "Salvando..."
                            } else {
                                "Salvar Alterações"
                            }),
                    ),
            );

        div()
            .id("channel-settings-modal-card")
            .track_focus(&self.card_focus)
            .w(px(520.0))
            .bg(rgb(BG_DARK))
            .rounded(px(12.0))
            .border_1()
            .border_color(rgba(0xffffff18))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(header)
            .child(body)
            .child(footer)
    }
}
