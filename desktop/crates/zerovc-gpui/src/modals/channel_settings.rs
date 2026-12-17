use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, App, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window,
};
use serde_json::json;
use zerovc_core::types::{ChannelPermissionOverwrite, ChannelType, Role};

use crate::bridge::AppBridge;
use crate::modals::context_menu::ContextMenuAction;
use crate::modals::unsaved_bar::{render_unsaved_changes_bar, UnsavedGuard};
use crate::permissions::{
    can_edit_role, parse_role_color, sort_roles_by_hierarchy, ATTACH_FILES, CONNECT_VOICE,
    CREATE_INSTANT_INVITE, DEAFEN_VOICE, MANAGE_CHANNELS, MANAGE_MESSAGES, MOVE_MEMBERS,
    MUTE_VOICE, SEND_MESSAGES, SPEAK_VOICE, STREAM_VOICE, VIEW_CHANNEL,
};
use crate::theme::{
    handle_text_input_key_with_clipboard, svg_icon, DND_RED, SPEAKING_GREEN,
};

const SLOWMODE_PRESETS: &[(i32, &str)] = &[
    (0, "Desativado"),
    (5, "5s"),
    (10, "10s"),
    (15, "15s"),
    (30, "30s"),
    (60, "1m"),
    (120, "2m"),
    (300, "5m"),
    (600, "10m"),
    (900, "15m"),
    (1800, "30m"),
    (3600, "1h"),
    (7200, "2h"),
    (21600, "6h"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PermChannelScope {
    All,
    Text,
    Voice,
}

const CHANNEL_PERMISSIONS: &[(u64, &str, &str, PermChannelScope)] = &[
    (
        VIEW_CHANNEL,
        "Ver Canal",
        "Permite visualizar este canal na lista.",
        PermChannelScope::All,
    ),
    (
        SEND_MESSAGES,
        "Enviar Mensagens",
        "Permite enviar mensagens de texto neste canal.",
        PermChannelScope::Text,
    ),
    (
        MANAGE_MESSAGES,
        "Gerenciar Mensagens",
        "Permite apagar ou fixar mensagens de outros membros.",
        PermChannelScope::Text,
    ),
    (
        ATTACH_FILES,
        "Anexar Arquivos",
        "Permite enviar imagens, vídeos e arquivos.",
        PermChannelScope::Text,
    ),
    (
        CONNECT_VOICE,
        "Conectar em Voz",
        "Permite entrar neste canal de voz.",
        PermChannelScope::Voice,
    ),
    (
        SPEAK_VOICE,
        "Falar na Chamada",
        "Permite transmitir áudio do microfone.",
        PermChannelScope::Voice,
    ),
    (
        STREAM_VOICE,
        "Compartilhar Tela / Vídeo",
        "Permite transmitir tela ou câmera.",
        PermChannelScope::Voice,
    ),
    (
        MUTE_VOICE,
        "Silenciar Membros",
        "Permite mutar outros membros na chamada.",
        PermChannelScope::Voice,
    ),
    (
        DEAFEN_VOICE,
        "Ensurdecer Membros",
        "Permite ensurdecer outros membros na chamada.",
        PermChannelScope::Voice,
    ),
    (
        MOVE_MEMBERS,
        "Mover Membros",
        "Permite mover membros entre canais de voz.",
        PermChannelScope::Voice,
    ),
    (
        MANAGE_CHANNELS,
        "Gerenciar Canal",
        "Permite editar nome, tópico e permissões do canal.",
        PermChannelScope::All,
    ),
    (
        CREATE_INSTANT_INVITE,
        "Criar Convites",
        "Permite criar links de convite para este canal.",
        PermChannelScope::All,
    ),
];

fn normalize_channel_name(raw: &str, channel_type: ChannelType) -> String {
    let trimmed = raw.trim();
    if channel_type == ChannelType::Category {
        trimmed.to_string()
    } else {
        trimmed
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChannelSettingsTab {
    Overview,
    Permissions,
}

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
    active_tab: ChannelSettingsTab,
    name_input: String,
    topic_input: String,
    slowmode_seconds: i32,
    is_private: bool,
    overwrites: HashMap<String, (i64, i64)>,
    selected_role_id: Option<String>,
    // Original snapshot for unsaved-changes detection & revert
    orig_name: String,
    orig_topic: String,
    orig_slowmode_seconds: i32,
    orig_is_private: bool,
    orig_overwrites: HashMap<String, (i64, i64)>,
    unsaved_guard: UnsavedGuard,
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
        let mut overwrites: HashMap<String, (i64, i64)> = HashMap::new();
        let mut selected_role_id: Option<String> = None;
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
                    if let Some(ows) = &ch.permission_overwrites {
                        for ow in ows {
                            if ow.allow != 0 || ow.deny != 0 {
                                overwrites.insert(ow.role_id.clone(), (ow.allow, ow.deny));
                            }
                        }
                    }
                    let mut roles = guild.roles.clone();
                    sort_roles_by_hierarchy(&mut roles);
                    selected_role_id = roles
                        .iter()
                        .find(|r| r.name == "@everyone")
                        .or_else(|| roles.first())
                        .map(|r| r.id.clone());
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
            active_tab: ChannelSettingsTab::Overview,
            orig_name: name_input.clone(),
            orig_topic: topic_input.clone(),
            orig_slowmode_seconds: slowmode_seconds,
            orig_is_private: is_private,
            orig_overwrites: overwrites.clone(),
            name_input,
            topic_input,
            slowmode_seconds,
            is_private,
            overwrites,
            selected_role_id,
            unsaved_guard: UnsavedGuard::new(),
            is_saving: false,
            error: None,
            active_field: ActiveField::None,
            card_focus: cx.focus_handle(),
            name_focus: cx.focus_handle(),
            topic_focus: cx.focus_handle(),
        }
    }

    pub fn has_unsaved_changes(&self, _cx: &Context<Self>) -> bool {
        if !self.found {
            return false;
        }
        let is_text = self.channel_type == ChannelType::Text;
        if normalize_channel_name(&self.name_input, self.channel_type) != self.orig_name.trim() {
            return true;
        }
        if is_text && self.topic_input.trim() != self.orig_topic.trim() {
            return true;
        }
        if is_text && self.slowmode_seconds != self.orig_slowmode_seconds {
            return true;
        }
        if self.is_private != self.orig_is_private {
            return true;
        }

        // Compare non-zero permission overwrites
        for (rid, &(allow, deny)) in &self.overwrites {
            if allow == 0 && deny == 0 {
                continue;
            }
            let &(orig_allow, orig_deny) = self.orig_overwrites.get(rid).unwrap_or(&(0, 0));
            if allow != orig_allow || deny != orig_deny {
                return true;
            }
        }
        for (rid, &(orig_allow, orig_deny)) in &self.orig_overwrites {
            if orig_allow == 0 && orig_deny == 0 {
                continue;
            }
            let &(allow, deny) = self.overwrites.get(rid).unwrap_or(&(0, 0));
            if allow != orig_allow || deny != orig_deny {
                return true;
            }
        }

        false
    }

    pub fn attempt_close(&mut self, cx: &mut Context<Self>) {
        if self.has_unsaved_changes(cx) {
            self.unsaved_guard.trigger_shake(cx);
            return;
        }
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }

    fn revert_changes(&mut self, cx: &mut Context<Self>) {
        self.name_input = self.orig_name.clone();
        self.topic_input = self.orig_topic.clone();
        self.slowmode_seconds = self.orig_slowmode_seconds;
        self.is_private = self.orig_is_private;
        self.overwrites = self.orig_overwrites.clone();
        self.error = None;
        cx.notify();
    }

    fn guild_roles(&self, cx: &App) -> Vec<Role> {
        let b = self.bridge.read(cx);
        let mut roles = b
            .snapshot
            .guilds
            .iter()
            .find(|g| g.id == self.guild_id)
            .map(|g| g.roles.clone())
            .unwrap_or_default();
        sort_roles_by_hierarchy(&mut roles);
        roles
    }

    fn current_guild_and_user(&self, cx: &App) -> Option<(zerovc_core::types::Guild, String)> {
        let b = self.bridge.read(cx);
        let my_id = b.snapshot.current_user.as_ref()?.id.clone();
        let guild = b
            .snapshot
            .guilds
            .iter()
            .find(|g| g.id == self.guild_id)?
            .clone();
        Some((guild, my_id))
    }

    fn can_edit_role_overwrite(&self, role_id: &str, cx: &App) -> bool {
        let Some((guild, my_id)) = self.current_guild_and_user(cx) else {
            return false;
        };
        let Some(role) = guild.roles.iter().find(|r| r.id == role_id) else {
            return false;
        };
        can_edit_role(&guild, &my_id, role)
    }

    /// Tri-state overwrite: `-1` = Deny, `0` = Inherit, `1` = Allow.
    fn set_overwrite_state(&mut self, role_id: &str, flag: u64, state: i8, cx: &mut Context<Self>) {
        if !self.can_edit_role_overwrite(role_id, cx) {
            return;
        }
        let bit = flag as i64;
        let entry = self.overwrites.entry(role_id.to_string()).or_insert((0, 0));
        match state {
            -1 => {
                entry.1 |= bit;
                entry.0 &= !bit;
            }
            1 => {
                entry.0 |= bit;
                entry.1 &= !bit;
            }
            _ => {
                entry.0 &= !bit;
                entry.1 &= !bit;
            }
        }
        if entry.0 == 0 && entry.1 == 0 {
            self.overwrites.remove(role_id);
        }
        cx.notify();
    }

    fn reset_role_overwrites(&mut self, role_id: &str, cx: &mut Context<Self>) {
        if !self.can_edit_role_overwrite(role_id, cx) {
            return;
        }
        self.overwrites.remove(role_id);
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.is_saving || !self.found {
            return;
        }
        let name = normalize_channel_name(&self.name_input, self.channel_type);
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

        let ow_vec: Vec<ChannelPermissionOverwrite> = self
            .overwrites
            .iter()
            .filter(|(_, (allow, deny))| *allow != 0 || *deny != 0)
            .map(|(role_id, (allow, deny))| ChannelPermissionOverwrite {
                channel_id: self.channel_id.clone(),
                role_id: role_id.clone(),
                allow: *allow,
                deny: *deny,
            })
            .collect();

        let is_text = self.channel_type == ChannelType::Text;
        let patch = if is_text {
            json!({
                "name": name,
                "topic": self.topic_input.trim(),
                "slowmode_seconds": self.slowmode_seconds,
                "is_private": self.is_private,
                "permission_overwrites": ow_vec,
            })
        } else {
            json!({
                "name": name,
                "is_private": self.is_private,
                "permission_overwrites": ow_vec,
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
                        let saved_name = normalize_channel_name(&modal.name_input, modal.channel_type);
                        modal.name_input = saved_name.clone();
                        modal.orig_name = saved_name;
                        modal.orig_topic = modal.topic_input.trim().to_string();
                        modal.orig_slowmode_seconds = modal.slowmode_seconds;
                        modal.orig_is_private = modal.is_private;
                        modal.orig_overwrites = modal
                            .overwrites
                            .iter()
                            .filter(|(_, (a, d))| *a != 0 || *d != 0)
                            .map(|(k, v)| (k.clone(), *v))
                            .collect();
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
        let palette = self.bridge.read(cx).palette();
        let has_unsaved = self.has_unsaved_changes(cx);
        let is_text = self.channel_type == ChannelType::Text;
        let name_focused =
            self.name_focus.is_focused(window) && self.active_field == ActiveField::Name;
        let topic_focused =
            self.topic_focus.is_focused(window) && self.active_field == ActiveField::Topic;

        let border_color = if palette.is_light {
            rgba(palette.border_subtle)
        } else {
            rgba(0xffffff18)
        };

        let header = div()
            .px(px(20.0))
            .py(px(14.0))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(svg_icon(
                        "icons/settings.svg",
                        18.0,
                        rgb(palette.text_secondary),
                    ))
                    .child(
                        div()
                            .text_color(rgb(palette.text_primary))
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
                    .hover(|s| s.bg(rgb(palette.bg_hover)))
                    .on_click(cx.listener(|this, _, _, cx| this.attempt_close(cx)))
                    .child(svg_icon("icons/x.svg", 16.0, rgb(palette.text_muted))),
            );

        let custom_ow_count = self
            .overwrites
            .values()
            .filter(|(a, d)| *a != 0 || *d != 0)
            .count();

        let tab_bar = div()
            .px(px(20.0))
            .bg(rgb(palette.bg_darker))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .id("channel-tab-overview")
                    .px(px(12.0))
                    .py(px(10.0))
                    .border_b_2()
                    .border_color(if self.active_tab == ChannelSettingsTab::Overview {
                        rgb(palette.brand)
                    } else {
                        rgba(0x00000000)
                    })
                    .text_color(if self.active_tab == ChannelSettingsTab::Overview {
                        rgb(palette.text_primary)
                    } else {
                        rgb(palette.text_muted)
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(palette.text_primary)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = ChannelSettingsTab::Overview;
                        cx.notify();
                    }))
                    .child("Visão Geral"),
            )
            .child(
                div()
                    .id("channel-tab-permissions")
                    .px(px(12.0))
                    .py(px(10.0))
                    .border_b_2()
                    .border_color(if self.active_tab == ChannelSettingsTab::Permissions {
                        rgb(palette.brand)
                    } else {
                        rgba(0x00000000)
                    })
                    .text_color(if self.active_tab == ChannelSettingsTab::Permissions {
                        rgb(palette.text_primary)
                    } else {
                        rgb(palette.text_muted)
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(palette.text_primary)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = ChannelSettingsTab::Permissions;
                        cx.notify();
                    }))
                    .child("Permissões")
                    .when(custom_ow_count > 0, |d| {
                        d.child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(rgb(palette.brand))
                                .text_color(rgb(0xffffff))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::BOLD)
                                .child(format!("{custom_ow_count}")),
                        )
                    }),
            );

        let mut body = div()
            .id("channel-settings-body-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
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
        } else if self.active_tab == ChannelSettingsTab::Overview {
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
                            .text_color(rgb(palette.text_muted))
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
                            .bg(rgb(palette.bg_darkest))
                            .border_1()
                            .border_color(if name_focused {
                                rgb(palette.brand)
                            } else {
                                rgba(palette.border_subtle)
                            })
                            .flex()
                            .items_center()
                            .text_sm()
                            .text_color(if self.name_input.is_empty() {
                                rgb(palette.text_muted)
                            } else {
                                rgb(palette.text_primary)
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
                                    cx.stop_propagation();
                                    this.attempt_close(cx);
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
                                .text_color(rgb(palette.text_muted))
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
                                .bg(rgb(palette.bg_darkest))
                                .border_1()
                                .border_color(if topic_focused {
                                    rgb(palette.brand)
                                } else {
                                    rgba(palette.border_subtle)
                                })
                                .flex()
                                .items_center()
                                .text_sm()
                                .text_color(if self.topic_input.is_empty() {
                                    rgb(palette.text_muted)
                                } else {
                                    rgb(palette.text_primary)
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
                                        cx.stop_propagation();
                                        this.attempt_close(cx);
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

                // Slowmode presets (até 6h)
                let mut presets_row = div().flex().flex_wrap().gap(px(6.0));
                for (secs, label) in SLOWMODE_PRESETS {
                    let secs_val = *secs;
                    let active = self.slowmode_seconds == secs_val;
                    presets_row = presets_row.child(
                        div()
                            .id(SharedString::from(format!("channel-slowmode-{secs_val}")))
                            .px(px(11.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(if active {
                                rgb(palette.brand)
                            } else {
                                rgb(palette.bg_darker)
                            })
                            .border_1()
                            .border_color(if active {
                                rgb(palette.brand)
                            } else {
                                rgba(palette.border_subtle)
                            })
                            .text_color(if active {
                                rgb(0xffffff)
                            } else {
                                rgb(palette.text_primary)
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .when(!active, |d| d.hover(|s| s.bg(rgb(palette.bg_hover))))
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
                                .text_color(rgb(palette.text_muted))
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
                    .bg(rgb(palette.bg_darker))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(svg_icon(
                                        "icons/lock.svg",
                                        14.0,
                                        rgb(palette.text_secondary),
                                    ))
                                    .child(
                                        div()
                                            .text_color(rgb(palette.text_primary))
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("Canal Privado"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.text_muted))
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
                                rgb(palette.bg_active)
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
                                    .bg(rgb(0xffffff)),
                            ),
                    ),
            );
        } else {
            // Aba Permissões
            let guild_and_user = self.current_guild_and_user(cx);
            let roles = self.guild_roles(cx);
            let selected_role = self
                .selected_role_id
                .as_ref()
                .and_then(|id| roles.iter().find(|r| &r.id == id))
                .or_else(|| roles.first())
                .cloned();

            let mut roles_col = div()
                .w(px(200.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .pb(px(4.0))
                        .text_color(rgb(palette.text_muted))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .child("CARGOS"),
                );

            for role in &roles {
                let is_selected = selected_role
                    .as_ref()
                    .is_some_and(|sr| sr.id == role.id);
                let has_custom = self
                    .overwrites
                    .get(&role.id)
                    .is_some_and(|(a, d)| *a != 0 || *d != 0);
                let can_edit_this = guild_and_user
                    .as_ref()
                    .is_some_and(|(g, uid)| can_edit_role(g, uid, role));
                let role_color = parse_role_color(&role.color).unwrap_or(palette.text_muted);
                let rid = role.id.clone();

                roles_col = roles_col.child(
                    div()
                        .id(SharedString::from(format!("ch-perm-role-{}", role.id)))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(if is_selected {
                            rgb(palette.bg_active)
                        } else {
                            rgb(palette.bg_darker)
                        })
                        .border_1()
                        .border_color(if is_selected {
                            rgb(palette.brand)
                        } else {
                            rgba(palette.border_subtle)
                        })
                        .when(!can_edit_this && !is_selected, |d| d.opacity(0.65))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.bg_hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_role_id = Some(rid.clone());
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(10.0))
                                        .h(px(10.0))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(rgb(role_color)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(palette.text_primary))
                                        .text_xs()
                                        .font_weight(if is_selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .truncate()
                                        .child(role.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .when(!can_edit_this, |d| {
                                    d.child(svg_icon(
                                        "icons/lock.svg",
                                        11.0,
                                        rgb(palette.text_muted),
                                    ))
                                })
                                .when(has_custom, |d| {
                                    d.child(
                                        div()
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(palette.brand)),
                                    )
                                }),
                        ),
                );
            }

            let mut perms_col = div().flex_1().min_w_0().flex().flex_col().gap(px(8.0));
            if let Some(role) = selected_role {
                let (allow, deny) = self
                    .overwrites
                    .get(&role.id)
                    .copied()
                    .unwrap_or((0, 0));
                let has_custom = allow != 0 || deny != 0;
                let can_edit_selected = guild_and_user
                    .as_ref()
                    .is_some_and(|(g, uid)| can_edit_role(g, uid, &role));
                let rid_reset = role.id.clone();

                perms_col = perms_col.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_color(rgb(palette.text_primary))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .child(format!("PERMISSÕES: {}", role.name)),
                        )
                        .when(has_custom && can_edit_selected, |d| {
                            d.child(
                                div()
                                    .id("ch-perm-reset-role")
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(palette.bg_elevated))
                                    .text_color(rgb(palette.text_secondary))
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(rgb(palette.bg_hover))
                                            .text_color(rgb(palette.text_primary))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.reset_role_overwrites(&rid_reset, cx);
                                    }))
                                    .child("Redefinir"),
                            )
                        }),
                );

                if !can_edit_selected {
                    perms_col = perms_col.child(
                        div()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(rgba(0xf0b2321f))
                            .border_1()
                            .border_color(rgba(0xf0b23244))
                            .text_color(rgb(palette.text_secondary))
                            .text_xs()
                            .child("Você não pode editar permissões de um cargo igual ou superior ao seu na hierarquia."),
                    );
                }

                for &(flag, label, desc, scope) in CHANNEL_PERMISSIONS {
                    let visible = match scope {
                        PermChannelScope::All => true,
                        PermChannelScope::Text => {
                            self.channel_type == ChannelType::Text
                                || self.channel_type == ChannelType::Category
                        }
                        PermChannelScope::Voice => {
                            self.channel_type == ChannelType::Voice
                                || self.channel_type == ChannelType::Category
                        }
                    };
                    if !visible {
                        continue;
                    }

                    let bit = flag as i64;
                    let state: i8 = if (deny & bit) != 0 {
                        -1
                    } else if (allow & bit) != 0 {
                        1
                    } else {
                        0
                    };
                    let rid_d = role.id.clone();
                    let rid_i = role.id.clone();
                    let rid_a = role.id.clone();

                    perms_col = perms_col.child(
                        div()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(rgb(palette.bg_darker))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_color(rgb(palette.text_primary))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(palette.text_muted))
                                            .text_size(px(11.0))
                                            .child(desc),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .rounded(px(6.0))
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(rgba(palette.border_subtle))
                                    .when(!can_edit_selected, |d| d.opacity(0.5))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "ch-ow-deny-{}-{}",
                                                role.id, flag
                                            )))
                                            .w(px(28.0))
                                            .h(px(26.0))
                                            .bg(if state == -1 {
                                                rgb(DND_RED)
                                            } else {
                                                rgb(palette.bg_darkest)
                                            })
                                            .text_color(if state == -1 {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(palette.text_muted)
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(can_edit_selected, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| {
                                                        if state == -1 {
                                                            s
                                                        } else {
                                                            s.bg(rgb(palette.bg_hover))
                                                        }
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.set_overwrite_state(
                                                            &rid_d, flag, -1, cx,
                                                        );
                                                    }))
                                            })
                                            .child("✕"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "ch-ow-inherit-{}-{}",
                                                role.id, flag
                                            )))
                                            .w(px(28.0))
                                            .h(px(26.0))
                                            .bg(if state == 0 {
                                                rgb(palette.bg_active)
                                            } else {
                                                rgb(palette.bg_darkest)
                                            })
                                            .text_color(if state == 0 {
                                                rgb(palette.text_primary)
                                            } else {
                                                rgb(palette.text_muted)
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(can_edit_selected, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| {
                                                        if state == 0 {
                                                            s
                                                        } else {
                                                            s.bg(rgb(palette.bg_hover))
                                                        }
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.set_overwrite_state(
                                                            &rid_i, flag, 0, cx,
                                                        );
                                                    }))
                                            })
                                            .child("/"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "ch-ow-allow-{}-{}",
                                                role.id, flag
                                            )))
                                            .w(px(28.0))
                                            .h(px(26.0))
                                            .bg(if state == 1 {
                                                rgb(SPEAKING_GREEN)
                                            } else {
                                                rgb(palette.bg_darkest)
                                            })
                                            .text_color(if state == 1 {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(palette.text_muted)
                                            })
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(can_edit_selected, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| {
                                                        if state == 1 {
                                                            s
                                                        } else {
                                                            s.bg(rgb(palette.bg_hover))
                                                        }
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.set_overwrite_state(
                                                            &rid_a, flag, 1, cx,
                                                        );
                                                    }))
                                            })
                                            .child("✓"),
                                    ),
                            ),
                    );
                }
            } else {
                perms_col = perms_col.child(
                    div()
                        .text_color(rgb(palette.text_muted))
                        .text_xs()
                        .child("Nenhum cargo disponível neste servidor."),
                );
            }

            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(16.0))
                    .child(roles_col)
                    .child(perms_col),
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
            .when(has_unsaved, |d| d.pb(px(76.0)))
            .bg(rgb(palette.bg_darker))
            .border_t_1()
            .border_color(rgba(palette.border_subtle))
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
                            .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(0xffffff)))
                            .on_click(cx.listener(|this, _, _, cx| this.request_delete(cx)))
                    })
                    .child(svg_icon("icons/trash-2.svg", 13.0, rgb(DND_RED)))
                    .child("Excluir Canal"),
            );

        let mut card = div()
            .id("channel-settings-modal-card")
            .track_focus(&self.card_focus)
            .relative()
            .w(px(680.0))
            .max_h(px(620.0))
            .bg(rgb(palette.bg_dark))
            .rounded(px(12.0))
            .border_1()
            .border_color(border_color)
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.attempt_close(cx);
                }
            }))
            .child(header)
            .child(tab_bar)
            .child(body)
            .child(footer);

        if has_unsaved {
            card = card.child(render_unsaved_changes_bar(
                &self.unsaved_guard,
                self.is_saving,
                |this, _, cx| this.revert_changes(cx),
                |this, _, cx| this.save(cx),
                cx,
            ));
        }

        card
    }
}
