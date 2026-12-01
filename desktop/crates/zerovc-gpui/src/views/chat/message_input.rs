use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
};
use zerovc_core::types::{Message, User};

use crate::bridge::{ActiveView, AppBridge};
use crate::theme::{
    handle_text_input_key, BG_ACTIVE, BG_DARK, BG_DARKER, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE,
    BRAND, BRAND_HOVER, DND_RED, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

use super::emoji_gif_picker::PickerTab;
use super::voice_note::{VoiceNoteRecorderEvent, VoiceNoteRecorderState};

const MAX_MESSAGE_CHARS: usize = 2000;

#[derive(Debug, Clone)]
pub enum ComposerEvent {
    SendMessage {
        content: String,
        reply_to_id: Option<String>,
        is_tts: bool,
    },
    SaveEdit {
        message_id: String,
        content: String,
    },
    SlashCommand {
        name: String,
        args: String,
    },
    TogglePicker(PickerTab),
    SendVoiceNote {
        wav_bytes: Vec<u8>,
        duration_ms: u64,
        reply_to_id: Option<String>,
    },
    Typing,
}

#[derive(Debug, Clone)]
struct SlashCommandDef {
    name: &'static str,
    syntax: &'static str,
    description: &'static str,
    guild_only: bool,
}

const SLASH_COMMANDS: &[SlashCommandDef] = &[
    SlashCommandDef {
        name: "clear",
        syntax: "/clear <quantidade>",
        description: "Apaga mensagens recentes do canal (1 a 100)",
        guild_only: true,
    },
    SlashCommandDef {
        name: "nick",
        syntax: "/nick <novo_apelido>",
        description: "Altera seu nome de exibição atual",
        guild_only: false,
    },
    SlashCommandDef {
        name: "tts",
        syntax: "/tts <mensagem>",
        description: "Envia uma mensagem com leitura em voz alta (TTS)",
        guild_only: true,
    },
    SlashCommandDef {
        name: "server",
        syntax: "/server <info|icon>",
        description: "Exibe informações ou ícone do servidor atual",
        guild_only: true,
    },
    SlashCommandDef {
        name: "user",
        syntax: "/user <info|icon> [@usuario]",
        description: "Consulta perfil ou avatar de um usuário",
        guild_only: false,
    },
    SlashCommandDef {
        name: "kick",
        syntax: "/kick @usuario [motivo]",
        description: "Expulsa um membro do servidor",
        guild_only: true,
    },
    SlashCommandDef {
        name: "ban",
        syntax: "/ban @usuario [motivo]",
        description: "Bane um membro do servidor",
        guild_only: true,
    },
];

pub struct MessageInputView {
    bridge: Entity<AppBridge>,
    recorder: Entity<VoiceNoteRecorderState>,
    content: String,
    placeholder: String,
    replying_to: Option<Message>,
    editing_message: Option<Message>,
    focus_handle: FocusHandle,
    selected_suggestion_idx: usize,
    last_typing_sent: Option<Instant>,
    picker_open: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for MessageInputView {}

impl Focusable for MessageInputView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MessageInputView {
    pub fn new(
        bridge: Entity<AppBridge>,
        recorder: Entity<VoiceNoteRecorderState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let bridge_sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        let rec_obs = cx.observe(&recorder, |_, _, cx| cx.notify());
        let rec_sub = cx.subscribe(&recorder, |this, _, ev, cx| match ev {
            VoiceNoteRecorderEvent::Recorded {
                wav_bytes,
                duration_ms,
            } => {
                let reply_to_id = this.replying_to.take().map(|m| m.id);
                cx.emit(ComposerEvent::SendVoiceNote {
                    wav_bytes: wav_bytes.clone(),
                    duration_ms: *duration_ms,
                    reply_to_id,
                });
                cx.notify();
            }
            VoiceNoteRecorderEvent::Cancelled => {
                cx.notify();
            }
            VoiceNoteRecorderEvent::Error(err) => {
                tracing::warn!("VoiceNoteRecorder error: {err}");
                cx.notify();
            }
        });

        Self {
            bridge,
            recorder,
            content: String::new(),
            placeholder: "Conversar...".to_string(),
            replying_to: None,
            editing_message: None,
            focus_handle: cx.focus_handle(),
            selected_suggestion_idx: 0,
            last_typing_sent: None,
            picker_open: false,
            _subs: vec![bridge_sub, rec_obs, rec_sub],
        }
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus_handle);
    }

    pub fn set_placeholder(&mut self, placeholder: String, cx: &mut Context<Self>) {
        self.placeholder = placeholder;
        cx.notify();
    }

    pub fn set_picker_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.picker_open = open;
        cx.notify();
    }

    pub fn set_replying_to(
        &mut self,
        msg: Option<Message>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.editing_message = None;
        self.replying_to = msg;
        if let Some(w) = window {
            w.focus(&self.focus_handle);
        }
        cx.notify();
    }

    pub fn set_editing(
        &mut self,
        msg: Option<Message>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.replying_to = None;
        if let Some(ref m) = msg {
            self.content = m.content.clone();
        } else if self.editing_message.is_some() {
            self.content.clear();
        }
        self.editing_message = msg;
        if let Some(w) = window {
            w.focus(&self.focus_handle);
        }
        cx.notify();
    }

    pub fn clear_modes(&mut self, cx: &mut Context<Self>) {
        self.replying_to = None;
        if self.editing_message.take().is_some() {
            self.content.clear();
        }
        cx.notify();
    }

    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.content.chars().count() + text.chars().count() <= MAX_MESSAGE_CHARS {
            self.content.push_str(text);
            cx.notify();
        }
    }

    fn slash_suggestions(&self, is_guild: bool) -> Vec<&'static SlashCommandDef> {
        if self.editing_message.is_some() {
            return Vec::new();
        }
        let trimmed = self.content.trim_start();
        if !trimmed.starts_with('/') || trimmed.contains(' ') {
            return Vec::new();
        }
        let prefix = trimmed.trim_start_matches('/').to_lowercase();
        SLASH_COMMANDS
            .iter()
            .filter(|cmd| (!cmd.guild_only || is_guild) && cmd.name.starts_with(&prefix))
            .collect()
    }

    fn mention_suggestions(&self, cx: &gpui::App) -> Vec<User> {
        let Some(at_pos) = self.content.rfind('@') else {
            return Vec::new();
        };
        let after = &self.content[at_pos + 1..];
        if after.contains(char::is_whitespace) {
            return Vec::new();
        }
        if at_pos > 0 {
            let prev = self.content[..at_pos].chars().next_back();
            if prev.is_some_and(|c| c.is_alphanumeric()) {
                return Vec::new();
            }
        }
        let query = after.to_lowercase();
        let b = self.bridge.read(cx);
        let mut users: Vec<User> = match &b.active_view {
            ActiveView::GuildChannel { guild_id, .. } => b
                .snapshot
                .guilds
                .iter()
                .find(|g| &g.id == guild_id)
                .map(|g| g.members.clone())
                .unwrap_or_default(),
            ActiveView::Dm { room_id } => b
                .snapshot
                .dm_rooms
                .iter()
                .find(|r| &r.id == room_id)
                .map(|r| vec![r.recipient.clone()])
                .unwrap_or_default(),
            ActiveView::DmGroup { group_id } => b
                .snapshot
                .dm_groups
                .iter()
                .find(|g| &g.id == group_id)
                .map(|g| g.members.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        users.retain(|u| {
            let dn = u.display_name.as_deref().unwrap_or("");
            query.is_empty()
                || u.username.to_lowercase().contains(&query)
                || dn.to_lowercase().contains(&query)
        });
        users.truncate(6);
        users
    }

    fn accept_slash_suggestion(&mut self, name: &str, cx: &mut Context<Self>) {
        self.content = format!("/{name} ");
        self.selected_suggestion_idx = 0;
        cx.notify();
    }

    fn accept_mention_suggestion(&mut self, username: &str, cx: &mut Context<Self>) {
        if let Some(at_pos) = self.content.rfind('@') {
            self.content.truncate(at_pos);
            self.content.push('@');
            self.content.push_str(username);
            self.content.push(' ');
            self.selected_suggestion_idx = 0;
            cx.notify();
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let trimmed = self.content.trim().to_string();
        if trimmed.is_empty() {
            return;
        }

        if let Some(editing) = self.editing_message.take() {
            self.content.clear();
            cx.emit(ComposerEvent::SaveEdit {
                message_id: editing.id,
                content: trimmed,
            });
            cx.notify();
            return;
        }

        if let Some(rest) = trimmed.strip_prefix('/') {
            let mut parts = rest.splitn(2, char::is_whitespace);
            let name = parts.next().unwrap_or("").trim().to_lowercase();
            let args = parts.next().unwrap_or("").trim().to_string();
            if SLASH_COMMANDS.iter().any(|c| c.name == name) {
                self.content.clear();
                self.replying_to = None;
                cx.emit(ComposerEvent::SlashCommand { name, args });
                cx.notify();
                return;
            }
        }

        let reply_to_id = self.replying_to.take().map(|m| m.id);
        self.content.clear();
        cx.emit(ComposerEvent::SendMessage {
            content: trimmed,
            reply_to_id,
            is_tts: false,
        });
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let is_guild = matches!(
            self.bridge.read(cx).active_view,
            ActiveView::GuildChannel { .. }
        );
        let slash_items = self.slash_suggestions(is_guild);
        let mention_items = if slash_items.is_empty() {
            self.mention_suggestions(cx)
        } else {
            Vec::new()
        };

        if key == "escape" {
            if self.editing_message.is_some() {
                self.set_editing(None, None, cx);
                return;
            }
            if self.replying_to.is_some() {
                self.set_replying_to(None, None, cx);
                return;
            }
            return;
        }

        if key == "up" && (!slash_items.is_empty() || !mention_items.is_empty()) {
            let total = slash_items.len().max(mention_items.len());
            if total > 0 {
                self.selected_suggestion_idx =
                    (self.selected_suggestion_idx + total - 1) % total;
                cx.notify();
            }
            return;
        }

        if key == "down" && (!slash_items.is_empty() || !mention_items.is_empty()) {
            let total = slash_items.len().max(mention_items.len());
            if total > 0 {
                self.selected_suggestion_idx = (self.selected_suggestion_idx + 1) % total;
                cx.notify();
            }
            return;
        }

        if key == "tab" {
            if !slash_items.is_empty() {
                let idx = self.selected_suggestion_idx.min(slash_items.len() - 1);
                let name = slash_items[idx].name;
                self.accept_slash_suggestion(name, cx);
                return;
            }
            if !mention_items.is_empty() {
                let idx = self.selected_suggestion_idx.min(mention_items.len() - 1);
                let uname = mention_items[idx].username.clone();
                self.accept_mention_suggestion(&uname, cx);
                return;
            }
        }

        if key == "enter" && ev.keystroke.modifiers.shift {
            if self.content.chars().count() < MAX_MESSAGE_CHARS {
                self.content.push('\n');
                cx.notify();
            }
            return;
        }

        if key == "enter" {
            if !slash_items.is_empty() && !self.content.contains(' ') {
                let idx = self.selected_suggestion_idx.min(slash_items.len() - 1);
                let cmd = slash_items[idx];
                if cmd.name == "server" || cmd.name == "user" {
                    self.accept_slash_suggestion(cmd.name, cx);
                    return;
                }
            }
            self.submit(cx);
            return;
        }

        let prev_len = self.content.len();
        let _ = handle_text_input_key(&mut self.content, ev);
        if self.content.chars().count() > MAX_MESSAGE_CHARS {
            self.content = self.content.chars().take(MAX_MESSAGE_CHARS).collect();
        }
        self.selected_suggestion_idx = 0;

        if self.content.len() > prev_len && !self.content.trim_start().starts_with('/') {
            let should_emit = self
                .last_typing_sent
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(3));
            if should_emit {
                self.last_typing_sent = Some(Instant::now());
                cx.emit(ComposerEvent::Typing);
            }
        }
        cx.notify();
    }
}

impl Render for MessageInputView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let is_recording = self.recorder.read(cx).is_recording();
        let is_guild = matches!(
            self.bridge.read(cx).active_view,
            ActiveView::GuildChannel { .. }
        );

        let slash_items = self.slash_suggestions(is_guild);
        let mention_items = if slash_items.is_empty() {
            self.mention_suggestions(cx)
        } else {
            Vec::new()
        };
        let char_count = self.content.chars().count();
        let rec_error = self.recorder.read(cx).error().map(str::to_string);

        div()
            .w_full()
            .px(px(16.0))
            .pb(px(14.0))
            .pt(px(4.0))
            .relative()
            .flex()
            .flex_col()
            .gap(px(6.0))
            // Slash command autocomplete popup
            .when(!slash_items.is_empty(), |el| {
                let selected = self.selected_suggestion_idx.min(slash_items.len() - 1);
                el.child(
                    div()
                        .w_full()
                        .rounded(px(8.0))
                        .bg(rgb(BG_DARKER))
                        .border_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .shadow_lg()
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(3.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_MUTED))
                                .child("Comandos rápidos (Tab para completar)"),
                        )
                        .children(slash_items.iter().enumerate().map(|(idx, cmd)| {
                            let is_sel = idx == selected;
                            let name = cmd.name;
                            let sid: ElementId =
                                SharedString::from(format!("slash-item-{name}")).into();
                            div()
                                .id(sid)
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(rgb(if is_sel { BG_ACTIVE } else { BG_DARKER }))
                                .hover(|s| s.bg(rgb(BG_HOVER)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.accept_slash_suggestion(name, cx);
                                    this.focus(window);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(cmd.syntax),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(cmd.description),
                                        ),
                                )
                        })),
                )
            })
            // @mention autocomplete popup
            .when(!mention_items.is_empty(), |el| {
                let selected = self.selected_suggestion_idx.min(mention_items.len() - 1);
                el.child(
                    div()
                        .w_full()
                        .rounded(px(8.0))
                        .bg(rgb(BG_DARKER))
                        .border_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .shadow_lg()
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(mention_items.iter().enumerate().map(|(idx, user)| {
                            let is_sel = idx == selected;
                            let uname = user.username.clone();
                            let dname = user
                                .display_name
                                .as_deref()
                                .unwrap_or(&user.username)
                                .to_string();
                            let mid: ElementId =
                                SharedString::from(format!("mention-sug-{}", user.id)).into();
                            div()
                                .id(mid)
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(rgb(if is_sel { BG_ACTIVE } else { BG_DARKER }))
                                .hover(|s| s.bg(rgb(BG_HOVER)))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.accept_mention_suggestion(&uname, cx);
                                    this.focus(window);
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(dname),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!("@{}", user.username)),
                                )
                        })),
                )
            })
            // Reply or Edit context banner
            .when_some(self.replying_to.clone(), |el, reply| {
                let author = reply
                    .author
                    .display_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&reply.author.username)
                    .to_string();
                el.child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(rgb(BG_DARKER))
                        .border_1()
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
                                .min_w_0()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child("↩ Respondendo a")
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(format!("@{author}")),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_MUTED))
                                        .truncate()
                                        .child(reply.content.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id("cancel-reply-btn")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_replying_to(None, Some(window), cx);
                                }))
                                .child("✕"),
                        ),
                )
            })
            .when_some(self.editing_message.clone(), |el, _| {
                el.child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(rgba(0x5865f224))
                        .border_1()
                        .border_color(rgb(BRAND))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child("✎ Editando mensagem  •  Enter para salvar, Esc para cancelar"),
                        )
                        .child(
                            div()
                                .id("cancel-edit-btn")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_editing(None, Some(window), cx);
                                }))
                                .child("Cancelar"),
                        ),
                )
            })
            .when_some(rec_error, |el, err| {
                el.child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(rgba(0xda373c22))
                        .text_xs()
                        .text_color(rgb(DND_RED))
                        .child(format!("Microfone: {err}")),
                )
            })
            // Either active voice recorder bar OR text composer bar
            .when(is_recording, |el| el.child(self.recorder.clone()))
            .when(!is_recording, |el| {
                el.child(
                    div()
                        .w_full()
                        .min_h(px(44.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(10.0))
                        .bg(rgb(BG_ELEVATED))
                        .border_1()
                        .border_color(if is_focused {
                            rgb(BRAND)
                        } else {
                            rgba(BORDER_SUBTLE)
                        })
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        // Text input area
                        .child(
                            div()
                                .id("composer-text-field")
                                .track_focus(&self.focus_handle)
                                .flex_1()
                                .min_h(px(28.0))
                                .px(px(6.0))
                                .py(px(4.0))
                                .flex()
                                .items_center()
                                .text_sm()
                                .text_color(if self.content.is_empty() {
                                    rgb(TEXT_MUTED)
                                } else {
                                    rgb(TEXT_PRIMARY)
                                })
                                .cursor_text()
                                .on_click(cx.listener(|this, _, window, _| {
                                    this.focus(window);
                                }))
                                .on_key_down(cx.listener(|this, ev, _, cx| {
                                    this.handle_key_down(ev, cx);
                                }))
                                .child(if self.content.is_empty() {
                                    self.placeholder.clone()
                                } else {
                                    self.content.clone()
                                }),
                        )
                        // Character count near limit
                        .when(char_count >= 1600, |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(if char_count >= 1950 {
                                        DND_RED
                                    } else {
                                        TEXT_MUTED
                                    }))
                                    .child(format!("{char_count}/{MAX_MESSAGE_CHARS}")),
                            )
                        })
                        // GIF Picker Toggle
                        .child(
                            div()
                                .id("composer-gif-btn")
                                .px(px(7.0))
                                .h(px(30.0))
                                .rounded(px(6.0))
                                .bg(rgb(if self.picker_open {
                                    BG_ACTIVE
                                } else {
                                    BG_DARK
                                }))
                                .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(TEXT_SECONDARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(ComposerEvent::TogglePicker(PickerTab::Gifs));
                                }))
                                .child("GIF"),
                        )
                        // Emoji Picker Toggle
                        .child(
                            div()
                                .id("composer-emoji-btn")
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(6.0))
                                .hover(|s| s.bg(rgb(BG_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_base()
                                .cursor_pointer()
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(ComposerEvent::TogglePicker(PickerTab::Emojis));
                                }))
                                .child("😀"),
                        )
                        // Voice Note Recorder Toggle
                        .child(
                            div()
                                .id("composer-voice-btn")
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(6.0))
                                .hover(|s| s.bg(rgb(BG_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_sm()
                                .text_color(rgb(TEXT_SECONDARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.recorder.update(cx, |rec, cx| {
                                        rec.start(cx);
                                    });
                                }))
                                .child("🎤"),
                        )
                        // Send button
                        .child(
                            div()
                                .id("composer-send-btn")
                                .px(px(12.0))
                                .h(px(30.0))
                                .rounded(px(6.0))
                                .bg(rgb(if self.content.trim().is_empty() {
                                    BG_ACTIVE
                                } else {
                                    BRAND
                                }))
                                .hover(|s| s.bg(rgb(BRAND_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit(cx);
                                }))
                                .child(if self.editing_message.is_some() {
                                    "Salvar"
                                } else {
                                    "Enviar"
                                }),
                        ),
                )
            })
    }
}
