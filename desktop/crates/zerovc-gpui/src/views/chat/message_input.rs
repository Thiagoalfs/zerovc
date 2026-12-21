use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, Bounds, ClipboardEntry, ClipboardItem, Context, ElementId,
    Entity, EventEmitter, FocusHandle, Focusable, FontWeight, ImageFormat, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, PathPromptOptions, Pixels, Point, Render, ShapedLine, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, TextRun, Window,
};
use zerovc_core::types::{Message, User};

use crate::bridge::{ActiveView, AppBridge};
use crate::permissions::{
    channel_permissions, ADMINISTRATOR, ATTACH_FILES, MANAGE_MESSAGES, SEND_MESSAGES,
};
use crate::theme::{
    avatar_circle, render_text_with_emojis, svg_icon, TextInputOutcome, TextInputState, DND_RED,
    IDLE_YELLOW,
};

use super::emoji_gif_picker::PickerTab;
use super::voice_note::{VoiceNoteRecorderEvent, VoiceNoteRecorderState};

const MAX_MESSAGE_CHARS: usize = 2000;
const MAX_STAGED_FILES: usize = 4;
const MAX_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;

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
    SendAttachment {
        path: PathBuf,
        reply_to_id: Option<String>,
    },
    EditLastMessage,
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

#[derive(Debug, Clone)]
struct ComposerAccess {
    channel_id: Option<String>,
    can_send: bool,
    can_attach: bool,
    slowmode_seconds: u64,
    is_slowmode_immune: bool,
    blocked_placeholder: Option<String>,
}

impl Default for ComposerAccess {
    fn default() -> Self {
        Self {
            channel_id: None,
            can_send: true,
            can_attach: true,
            slowmode_seconds: 0,
            is_slowmode_immune: false,
            blocked_placeholder: None,
        }
    }
}

fn is_muted_until_active(muted_until: Option<&str>) -> bool {
    let Some(raw) = muted_until.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    chrono::DateTime::parse_from_rfc3339(raw)
        .is_ok_and(|dt| dt.with_timezone(&chrono::Utc) > chrono::Utc::now())
}

fn path_filename(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("anexo")
        .to_string()
}

fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn filter_regular_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|p| p.is_file()).cloned().collect()
}

fn stage_paths_into(staged_files: &mut Vec<PathBuf>, paths: Vec<PathBuf>) -> Option<String> {
    let mut error = None;
    for path in paths {
        if staged_files.len() >= MAX_STAGED_FILES {
            error = Some(format!("Máximo de {MAX_STAGED_FILES} anexos por mensagem."));
            break;
        }
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_ATTACHMENT_BYTES => {
                error = Some(format!(
                    "{} excede o limite de 20 MB.",
                    path_filename(&path)
                ));
            }
            Ok(_) => staged_files.push(path),
            Err(err) => {
                error = Some(format!("Erro ao ler {}: {err}", path_filename(&path)));
            }
        }
    }
    error
}

struct ComposerLineLayout {
    start: usize,
    end: usize,
    bounds: Bounds<Pixels>,
    shaped: ShapedLine,
}

fn clamp_to_char_boundary(text: &str, offset: usize) -> usize {
    let mut i = offset.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn word_range_at(text: &str, offset: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let clamped = clamp_to_char_boundary(text, offset);
    let target_is_word = text[clamped..]
        .chars()
        .next()
        .or_else(|| text[..clamped].chars().next_back())
        .is_some_and(is_word_char);

    let mut start = clamped;
    for (idx, ch) in text[..clamped].char_indices().rev() {
        if is_word_char(ch) != target_is_word {
            break;
        }
        start = idx;
    }

    let mut end = clamped;
    for (idx, ch) in text[clamped..].char_indices() {
        if is_word_char(ch) != target_is_word {
            break;
        }
        end = clamped + idx + ch.len_utf8();
    }

    (start, end)
}

fn line_range_at(text: &str, offset: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let clamped = clamp_to_char_boundary(text, offset);
    let start = text[..clamped].rfind('\n').map_or(0, |i| i + 1);
    let end = text[clamped..].find('\n').map_or(text.len(), |i| clamped + i);
    (start, end)
}

fn caret_indicator() -> gpui::Div {
    div()
        .w(px(1.5))
        .h(px(16.0))
        .bg(rgb(crate::theme::active_palette().text_primary))
        .flex_shrink_0()
}

pub struct MessageInputView {
    bridge: Entity<AppBridge>,
    recorder: Entity<VoiceNoteRecorderState>,
    input: TextInputState,
    placeholder: String,
    replying_to: Option<Message>,
    editing_message: Option<Message>,
    staged_files: Vec<PathBuf>,
    attachment_error: Option<String>,
    focus_handle: FocusHandle,
    selected_suggestion_idx: usize,
    last_typing_sent: Option<Instant>,
    last_sent_at: HashMap<String, Instant>,
    slowmode_timer: Option<Task<()>>,
    picker_open: bool,
    last_lines: Rc<RefCell<Vec<Option<ComposerLineLayout>>>>,
    is_selecting: bool,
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
                let access = this.composer_access(cx);
                let reply_to_id = this.replying_to.take().map(|m| m.id);
                cx.emit(ComposerEvent::SendVoiceNote {
                    wav_bytes: wav_bytes.clone(),
                    duration_ms: *duration_ms,
                    reply_to_id,
                });
                this.record_send(&access, cx);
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
            input: TextInputState::default(),
            placeholder: "Conversar...".to_string(),
            replying_to: None,
            editing_message: None,
            staged_files: Vec::new(),
            attachment_error: None,
            focus_handle: cx.focus_handle(),
            selected_suggestion_idx: 0,
            last_typing_sent: None,
            last_sent_at: HashMap::new(),
            slowmode_timer: None,
            picker_open: false,
            last_lines: Rc::new(RefCell::new(Vec::new())),
            is_selecting: false,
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
            self.input.set_text(m.content.clone());
        } else if self.editing_message.is_some() {
            self.input.clear();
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
            self.input.clear();
        }
        cx.notify();
    }

    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.input.insert_str(text, MAX_MESSAGE_CHARS, true) {
            cx.notify();
        }
    }

    fn composer_access(&self, cx: &gpui::App) -> ComposerAccess {
        let b = self.bridge.read(cx);
        let ActiveView::GuildChannel {
            guild_id,
            channel_id,
        } = &b.active_view
        else {
            return ComposerAccess::default();
        };

        let Some(guild) = b.snapshot.guilds.iter().find(|g| &g.id == guild_id) else {
            return ComposerAccess {
                channel_id: Some(channel_id.clone()),
                ..Default::default()
            };
        };
        let Some(channel) = guild.channels.iter().find(|c| &c.id == channel_id) else {
            return ComposerAccess {
                channel_id: Some(channel_id.clone()),
                ..Default::default()
            };
        };

        let slowmode_seconds = channel.slowmode_seconds.unwrap_or(0).max(0) as u64;
        let Some(user_id) = b.snapshot.current_user.as_ref().map(|u| u.id.as_str()) else {
            return ComposerAccess {
                channel_id: Some(channel_id.clone()),
                slowmode_seconds,
                ..Default::default()
            };
        };

        let is_muted = guild
            .members
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(user_id))
            .is_some_and(|m| is_muted_until_active(m.muted_until.as_deref()));

        let perms = channel_permissions(guild, channel, user_id);
        let has_send_perm = (perms & SEND_MESSAGES) != 0;
        let has_attach_perm = (perms & ATTACH_FILES) != 0;
        let is_slowmode_immune = (perms & (ADMINISTRATOR | MANAGE_MESSAGES)) != 0;

        if is_muted {
            ComposerAccess {
                channel_id: Some(channel_id.clone()),
                can_send: false,
                can_attach: false,
                slowmode_seconds,
                is_slowmode_immune,
                blocked_placeholder: Some("Você está silenciado neste servidor.".to_string()),
            }
        } else if !has_send_perm {
            ComposerAccess {
                channel_id: Some(channel_id.clone()),
                can_send: false,
                can_attach: false,
                slowmode_seconds,
                is_slowmode_immune,
                blocked_placeholder: Some(
                    "Você não tem permissão para enviar mensagens neste canal.".to_string(),
                ),
            }
        } else {
            ComposerAccess {
                channel_id: Some(channel_id.clone()),
                can_send: true,
                can_attach: has_attach_perm,
                slowmode_seconds,
                is_slowmode_immune,
                blocked_placeholder: None,
            }
        }
    }

    fn slowmode_remaining_secs(&self, access: &ComposerAccess) -> u64 {
        if access.slowmode_seconds == 0 || access.is_slowmode_immune {
            return 0;
        }
        let Some(cid) = access.channel_id.as_deref() else {
            return 0;
        };
        let Some(last) = self.last_sent_at.get(cid) else {
            return 0;
        };
        let cooldown = Duration::from_secs(access.slowmode_seconds);
        let elapsed = last.elapsed();
        if elapsed < cooldown {
            (cooldown - elapsed).as_secs_f64().ceil() as u64
        } else {
            0
        }
    }

    fn record_send(&mut self, access: &ComposerAccess, cx: &mut Context<Self>) {
        if access.slowmode_seconds == 0 || access.is_slowmode_immune {
            return;
        }
        let Some(cid) = access.channel_id.as_ref() else {
            return;
        };
        let channel_id = cid.clone();
        let slowmode_secs = access.slowmode_seconds;
        self.last_sent_at.insert(channel_id.clone(), Instant::now());
        self.slowmode_timer = Some(cx.spawn(async move |this, cx| {
            let cooldown = Duration::from_secs(slowmode_secs);
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let mut keep_going = false;
                let res = this.update(cx, |view, cx| {
                    if let Some(last) = view.last_sent_at.get(&channel_id) {
                        if last.elapsed() < cooldown {
                            keep_going = true;
                        } else {
                            view.last_sent_at.remove(&channel_id);
                        }
                    }
                    cx.notify();
                });
                if res.is_err() || !keep_going {
                    break;
                }
            }
        }));
    }

    fn stage_paths(&mut self, paths: Vec<PathBuf>) {
        self.attachment_error = stage_paths_into(&mut self.staged_files, paths);
    }

    pub fn add_external_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let regular_files = filter_regular_files(paths);
        if regular_files.is_empty() {
            return;
        }
        let access = self.composer_access(cx);
        if !access.can_send || !access.can_attach {
            self.attachment_error =
                Some("Sem permissão para enviar arquivos neste canal.".to_string());
            cx.notify();
            return;
        }
        self.stage_paths(regular_files);
        cx.notify();
    }

    fn try_paste_clipboard_image(&mut self, item: &ClipboardItem, can_attach: bool) -> bool {
        let Some(img) = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::Image(img) => Some(img),
            ClipboardEntry::String(_) => None,
        }) else {
            return false;
        };

        if !can_attach {
            self.attachment_error =
                Some("Sem permissão para enviar arquivos neste canal.".to_string());
            return true;
        }
        if self.staged_files.len() >= MAX_STAGED_FILES {
            self.attachment_error =
                Some(format!("Máximo de {MAX_STAGED_FILES} anexos por mensagem."));
            return true;
        }

        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let temp_path = std::env::temp_dir().join(format!("zerovc-clipboard-{ts}.png"));

        let write_result: Result<(), String> = if img.format == ImageFormat::Png {
            if img.bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
                Err("Imagem da área de transferência excede o limite de 20 MB.".to_string())
            } else {
                std::fs::write(&temp_path, &img.bytes).map_err(|e| e.to_string())
            }
        } else {
            image::load_from_memory(&img.bytes)
                .map_err(|e| e.to_string())
                .and_then(|decoded| decoded.save(&temp_path).map_err(|e| e.to_string()))
        };

        match write_result {
            Ok(()) => self.stage_paths(vec![temp_path]),
            Err(err) => {
                let _ = std::fs::remove_file(&temp_path);
                self.attachment_error = Some(format!("Falha ao colar imagem: {err}"));
            }
        }
        true
    }

    fn slash_suggestions(&self, is_guild: bool) -> Vec<&'static SlashCommandDef> {
        if self.editing_message.is_some() {
            return Vec::new();
        }
        let trimmed = self.input.text.trim_start();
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
        let cursor = self.input.cursor.min(self.input.text.len());
        let before_cursor = &self.input.text[..cursor];
        let Some(at_pos) = before_cursor.rfind('@') else {
            return Vec::new();
        };
        let after = &before_cursor[at_pos + 1..];
        if after.contains(char::is_whitespace) {
            return Vec::new();
        }
        if at_pos > 0 {
            let prev = before_cursor[..at_pos].chars().next_back();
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
        self.input.set_text(format!("/{name} "));
        self.selected_suggestion_idx = 0;
        cx.notify();
    }

    fn accept_mention_suggestion(&mut self, username: &str, cx: &mut Context<Self>) {
        let cursor = self.input.cursor.min(self.input.text.len());
        let Some(at_pos) = self.input.text[..cursor].rfind('@') else {
            return;
        };
        let replacement = format!("@{username} ");
        self.input.text.replace_range(at_pos..cursor, &replacement);
        self.input.cursor = at_pos + replacement.len();
        self.input.anchor = None;
        self.selected_suggestion_idx = 0;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let access = self.composer_access(cx);
        if !access.can_send {
            return;
        }
        let remaining = self.slowmode_remaining_secs(&access);
        if remaining > 0 {
            self.attachment_error = Some(format!(
                "Modo lento ativo: aguarde {remaining}s para enviar."
            ));
            cx.notify();
            return;
        }

        let trimmed = self.input.text.trim().to_string();
        if let Some(editing) = self.editing_message.as_ref() {
            if trimmed.is_empty() {
                return;
            }
            let message_id = editing.id.clone();
            self.editing_message = None;
            self.input.clear();
            cx.emit(ComposerEvent::SaveEdit {
                message_id,
                content: trimmed,
            });
            cx.notify();
            return;
        }

        let has_files = !self.staged_files.is_empty();
        if trimmed.is_empty() && !has_files {
            return;
        }

        if !has_files {
            if let Some(rest) = trimmed.strip_prefix('/') {
                let mut parts = rest.splitn(2, char::is_whitespace);
                let name = parts.next().unwrap_or("").trim().to_lowercase();
                let args = parts.next().unwrap_or("").trim().to_string();
                if SLASH_COMMANDS.iter().any(|c| c.name == name) {
                    self.input.clear();
                    self.replying_to = None;
                    cx.emit(ComposerEvent::SlashCommand { name, args });
                    self.record_send(&access, cx);
                    cx.notify();
                    return;
                }
            }
        }

        let mut reply_to_id = self.replying_to.take().map(|m| m.id);
        let files: Vec<PathBuf> = self.staged_files.drain(..).collect();
        self.attachment_error = None;
        for path in files {
            cx.emit(ComposerEvent::SendAttachment {
                path,
                reply_to_id: reply_to_id.take(),
            });
        }
        if !trimmed.is_empty() {
            self.input.clear();
            cx.emit(ComposerEvent::SendMessage {
                content: trimmed,
                reply_to_id,
                is_tts: false,
            });
        }
        self.record_send(&access, cx);
        cx.notify();
    }

    fn pick_and_send_attachment(&mut self, cx: &mut Context<Self>) {
        let access = self.composer_access(cx);
        if !access.can_send || !access.can_attach {
            self.attachment_error =
                Some("Sem permissão para enviar arquivos neste canal.".to_string());
            cx.notify();
            return;
        }

        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Selecionar anexos (até 4)".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if !paths.is_empty() {
                    let _ = this.update(cx, |view, cx| {
                        view.stage_paths(paths);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;
        let access = self.composer_access(cx);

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

        if !access.can_send {
            return;
        }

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

        if key == "up" {
            if !slash_items.is_empty() || !mention_items.is_empty() {
                let total = slash_items.len().max(mention_items.len());
                if total > 0 {
                    self.selected_suggestion_idx =
                        (self.selected_suggestion_idx + total - 1) % total;
                    cx.notify();
                }
                return;
            }
            if self.input.is_empty() && self.editing_message.is_none() {
                cx.emit(ComposerEvent::EditLastMessage);
                return;
            }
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

        if key == "enter" && !mods.shift {
            if !slash_items.is_empty() && !self.input.text.contains(' ') {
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

        let clipboard_item = cx.read_from_clipboard();
        if (mods.control || mods.platform)
            && !mods.alt
            && !mods.shift
            && key.eq_ignore_ascii_case("v")
        {
            if let Some(ref item) = clipboard_item {
                if self.try_paste_clipboard_image(item, access.can_attach) {
                    cx.notify();
                    return;
                }
            }
        }

        let prev_len = self.input.text.len();
        let clipboard_text = clipboard_item.and_then(|item| item.text());
        match self.input.handle_key(
            ev,
            MAX_MESSAGE_CHARS,
            true,
            clipboard_text.as_deref(),
        ) {
            TextInputOutcome::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            TextInputOutcome::Cut(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.selected_suggestion_idx = 0;
            }
            TextInputOutcome::Changed => {
                self.selected_suggestion_idx = 0;
                if self.input.text.len() > prev_len
                    && !self.input.text.trim_start().starts_with('/')
                {
                    let should_emit = self
                        .last_typing_sent
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
                    if should_emit {
                        self.last_typing_sent = Some(Instant::now());
                        cx.emit(ComposerEvent::Typing);
                    }
                }
            }
            TextInputOutcome::CursorMoved
            | TextInputOutcome::Submit
            | TextInputOutcome::Ignored => {}
        }
        cx.notify();
    }

    fn index_for_mouse_position(&self, pos: Point<Pixels>) -> usize {
        if self.input.text.is_empty() {
            return 0;
        }
        let layouts = self.last_lines.borrow();
        let valid: Vec<&ComposerLineLayout> = layouts.iter().filter_map(|l| l.as_ref()).collect();
        if valid.is_empty() {
            return clamp_to_char_boundary(&self.input.text, self.input.cursor);
        }
        let chosen = if pos.y < valid[0].bounds.top() {
            valid[0]
        } else if pos.y > valid[valid.len() - 1].bounds.bottom() {
            valid[valid.len() - 1]
        } else {
            valid
                .iter()
                .copied()
                .find(|l| pos.y >= l.bounds.top() && pos.y <= l.bounds.bottom())
                .unwrap_or_else(|| {
                    let py = f32::from(pos.y);
                    valid
                        .iter()
                        .copied()
                        .min_by(|a, b| {
                            let da = (f32::from(a.bounds.center().y) - py).abs();
                            let db = (f32::from(b.bounds.center().y) - py).abs();
                            da.total_cmp(&db)
                        })
                        .unwrap()
                })
        };
        let rel_x = pos.x - chosen.bounds.left();
        let rel_idx = chosen.shaped.closest_index_for_x(rel_x);
        clamp_to_char_boundary(&self.input.text, (chosen.start + rel_idx).min(chosen.end))
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.composer_access(cx).can_send {
            return;
        }
        window.focus(&self.focus_handle);
        let idx = self.index_for_mouse_position(event.position);
        match event.click_count {
            3.. => {
                self.is_selecting = false;
                let (start, end) = line_range_at(&self.input.text, idx);
                self.input.anchor = Some(start);
                self.input.cursor = end;
            }
            2 => {
                self.is_selecting = false;
                let (start, end) = word_range_at(&self.input.text, idx);
                self.input.anchor = Some(start);
                self.input.cursor = end;
            }
            _ => {
                self.is_selecting = true;
                if event.modifiers.shift {
                    if self.input.anchor.is_none() {
                        self.input.anchor = Some(self.input.cursor);
                    }
                    self.input.cursor = idx;
                } else {
                    self.input.cursor = idx;
                    self.input.anchor = None;
                }
            }
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.is_selecting {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.is_selecting = false;
            return;
        }
        let idx = self.index_for_mouse_position(event.position);
        if self.input.anchor.is_none() {
            self.input.anchor = Some(self.input.cursor);
        }
        if self.input.cursor != idx {
            self.input.cursor = idx;
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent) {
        self.is_selecting = false;
    }

    fn render_composer_content(
        &self,
        is_focused: bool,
        blocked_placeholder: Option<&str>,
    ) -> AnyElement {
        if let Some(blocked) = blocked_placeholder {
            self.last_lines.borrow_mut().clear();
            return div()
                .w_full()
                .min_h(px(20.0))
                .flex()
                .items_center()
                .text_color(rgb(crate::theme::active_palette().text_muted))
                .child(blocked.to_string())
                .into_any_element();
        }

        if self.input.is_empty() {
            self.last_lines.borrow_mut().clear();
            return div()
                .w_full()
                .min_h(px(20.0))
                .flex()
                .items_center()
                .when(is_focused, |d| d.child(caret_indicator()))
                .child(
                    div()
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child(self.placeholder.clone()),
                )
                .into_any_element();
        }

        let sel = self.input.selection_range();
        let line_strs: Vec<&str> = self.input.text.split('\n').collect();
        {
            let mut layouts = self.last_lines.borrow_mut();
            layouts.clear();
            layouts.resize_with(line_strs.len(), || None);
        }

        let mut rows: Vec<AnyElement> = Vec::with_capacity(line_strs.len());
        let mut line_start = 0usize;

        for (line_idx, line) in line_strs.into_iter().enumerate() {
            let line_end = line_start + line.len();
            let cursor_rel = if is_focused
                && self.input.cursor >= line_start
                && self.input.cursor <= line_end
            {
                Some(self.input.cursor - line_start)
            } else {
                None
            };
            let sel_rel = sel.and_then(|(s, e)| {
                let os = s.max(line_start);
                let oe = e.min(line_end);
                (os < oe).then_some((os - line_start, oe - line_start))
            });

            let lines_ref = self.last_lines.clone();
            let line_owned = line.to_string();
            let layout_canvas = gpui::canvas(
                move |bounds, window, _| {
                    let style = window.text_style();
                    let font_size = style.font_size.to_pixels(window.rem_size());
                    let runs = if line_owned.is_empty() {
                        Vec::new()
                    } else {
                        vec![TextRun {
                            len: line_owned.len(),
                            font: style.font(),
                            color: style.color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }]
                    };
                    let shaped = window.text_system().shape_line(
                        SharedString::from(line_owned.clone()),
                        font_size,
                        &runs,
                        None,
                    );
                    let mut layouts = lines_ref.borrow_mut();
                    if line_idx < layouts.len() {
                        layouts[line_idx] = Some(ComposerLineLayout {
                            start: line_start,
                            end: line_end,
                            bounds,
                            shaped,
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0();

            if cursor_rel.is_none() && sel_rel.is_none() {
                let row = div()
                    .relative()
                    .w_full()
                    .min_h(px(20.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .child(layout_canvas)
                    .when(!line.is_empty(), |d| {
                        d.child(render_text_with_emojis(line, 18.0))
                    });
                rows.push(row.into_any_element());
            } else {
                let mut pts = vec![0usize, line.len()];
                if let Some(c) = cursor_rel {
                    pts.push(c);
                }
                if let Some((s, e)) = sel_rel {
                    pts.push(s);
                    pts.push(e);
                }
                pts.sort_unstable();
                pts.dedup();

                let mut row = div()
                    .relative()
                    .w_full()
                    .min_h(px(20.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .child(layout_canvas);
                if line.is_empty() {
                    if cursor_rel == Some(0) {
                        row = row.child(caret_indicator());
                    }
                } else {
                    for pair in pts.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        if cursor_rel == Some(a) {
                            row = row.child(caret_indicator());
                        }
                        if a < b {
                            let seg = render_text_with_emojis(&line[a..b], 18.0);
                            let is_selected = sel_rel.is_some_and(|(s, e)| a >= s && b <= e);
                            if is_selected {
                                row = row.child(
                                    div().bg(rgba(0x5865f266)).rounded(px(2.0)).child(seg),
                                );
                            } else {
                                row = row.child(seg);
                            }
                        }
                    }
                    if cursor_rel == Some(line.len()) {
                        row = row.child(caret_indicator());
                    }
                }
                rows.push(row.into_any_element());
            }

            line_start = line_end + 1;
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children(rows)
            .into_any_element()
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
        let access = self.composer_access(cx);
        let slowmode_remaining = self.slowmode_remaining_secs(&access);

        let slash_items = if access.can_send {
            self.slash_suggestions(is_guild)
        } else {
            Vec::new()
        };
        let mention_items = if access.can_send && slash_items.is_empty() {
            self.mention_suggestions(cx)
        } else {
            Vec::new()
        };
        let char_count = self.input.char_count();
        let rec_error = self.recorder.read(cx).error().map(str::to_string);
        let attach_error = self.attachment_error.clone();
        let staged_pills: Vec<(usize, String, String)> = self
            .staged_files
            .iter()
            .enumerate()
            .map(|(idx, path)| {
                let name = path_filename(path);
                let size = std::fs::metadata(path)
                    .map(|m| format_file_size(m.len()))
                    .unwrap_or_else(|_| "—".to_string());
                (idx, name, size)
            })
            .collect();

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
                        .bg(rgb(crate::theme::active_palette().bg_darker))
                        .border_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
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
                                .text_color(rgb(crate::theme::active_palette().text_muted))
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
                                .bg(rgb(if is_sel { crate::theme::active_palette().bg_active } else { crate::theme::active_palette().bg_darker }))
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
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
                                                .text_color(rgb(crate::theme::active_palette().text_primary))
                                                .child(cmd.syntax),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(crate::theme::active_palette().text_muted))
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
                        .bg(rgb(crate::theme::active_palette().bg_darker))
                        .border_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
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
                                .bg(rgb(if is_sel { crate::theme::active_palette().bg_active } else { crate::theme::active_palette().bg_darker }))
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.accept_mention_suggestion(&uname, cx);
                                    this.focus(window);
                                }))
                                .child(avatar_circle(
                                    &dname,
                                    user.avatar_url.as_deref(),
                                    24.0,
                                    false,
                                    Some(user.status),
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(crate::theme::active_palette().text_primary))
                                        .child(dname),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(crate::theme::active_palette().text_muted))
                                        .child(format!("@{}", user.username)),
                                )
                        })),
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
            .when_some(attach_error, |el, err| {
                el.child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(rgba(0xda373c22))
                        .text_xs()
                        .text_color(rgb(DND_RED))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(err)
                        .child(
                            div()
                                .id("dismiss-attach-err")
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.attachment_error = None;
                                    cx.notify();
                                }))
                                .child(svg_icon("icons/x.svg", 12.0, rgb(DND_RED))),
                        ),
                )
            })
            // Staged attachment preview pills
            .when(!staged_pills.is_empty(), |el| {
                el.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(staged_pills.into_iter().map(|(idx, name, size)| {
                            div()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(8.0))
                                .bg(rgb(crate::theme::active_palette().bg_darker))
                                .border_1()
                                .border_color(rgba(crate::theme::active_palette().border_subtle))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(svg_icon("icons/paperclip.svg", 13.0, rgb(crate::theme::active_palette().text_secondary)))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(crate::theme::active_palette().text_primary))
                                        .max_w(px(160.0))
                                        .truncate()
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(crate::theme::active_palette().text_muted))
                                        .child(size),
                                )
                                .child(
                                    div()
                                        .id(("remove-staged-file", idx))
                                        .w(px(18.0))
                                        .h(px(18.0))
                                        .rounded(px(4.0))
                                        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if idx < this.staged_files.len() {
                                                this.staged_files.remove(idx);
                                                this.attachment_error = None;
                                                cx.notify();
                                            }
                                        }))
                                        .child(svg_icon("icons/x.svg", 12.0, rgb(crate::theme::active_palette().text_muted))),
                                )
                        })),
                )
            })
            // Either active voice recorder bar OR reply/edit banner flush onto pill input
            .when(is_recording, |el| el.child(self.recorder.clone()))
            .when(!is_recording, |el| {
                let can_submit_content = !self.input.text.trim().is_empty()
                    || !self.staged_files.is_empty()
                    || self.editing_message.is_some();
                let has_banner = self.replying_to.is_some() || self.editing_message.is_some();
                let composer_content = self.render_composer_content(
                    is_focused && access.can_send,
                    access.blocked_placeholder.as_deref(),
                );
                el.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .when_some(self.replying_to.clone(), |col, reply| {
                            let author = reply
                                .author
                                .display_name
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or(&reply.author.username)
                                .to_string();
                            col.child(
                                div()
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded_t(px(12.0))
                                    .rounded_b(px(0.0))
                                    .bg(rgb(crate::theme::active_palette().bg_darker))
                                    .border_1()
                                    .border_b_0()
                                    .border_color(rgba(crate::theme::active_palette().border_subtle))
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
                                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                                            .child(svg_icon(
                                                "icons/reply.svg",
                                                13.0,
                                                rgb(crate::theme::active_palette().text_secondary),
                                            ))
                                            .child("Respondendo a")
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                                    .child(format!("@{author}")),
                                            )
                                            .child(
                                                div()
                                                    .text_color(rgb(crate::theme::active_palette().text_muted))
                                                    .truncate()
                                                    .child(reply.content.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("cancel-reply-btn")
                                            .w(px(22.0))
                                            .h(px(22.0))
                                            .rounded(px(4.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.set_replying_to(None, Some(window), cx);
                                            }))
                                            .child(svg_icon(
                                                "icons/x.svg",
                                                13.0,
                                                rgb(crate::theme::active_palette().text_muted),
                                            )),
                                    ),
                            )
                        })
                        .when_some(self.editing_message.clone(), |col, _| {
                            col.child(
                                div()
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded_t(px(12.0))
                                    .rounded_b(px(0.0))
                                    .bg(rgba(0x5865f224))
                                    .border_1()
                                    .border_b_0()
                                    .border_color(rgb(crate::theme::active_palette().brand))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(crate::theme::active_palette().text_primary))
                                            .child(svg_icon(
                                                "icons/pencil.svg",
                                                13.0,
                                                rgb(crate::theme::active_palette().text_primary),
                                            ))
                                            .child(
                                                "Editando mensagem  •  Enter para salvar, Esc para cancelar",
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("cancel-edit-btn")
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                                            .hover(|s| {
                                                s.bg(rgb(crate::theme::active_palette().bg_hover)).text_color(rgb(crate::theme::active_palette().text_primary))
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.set_editing(None, Some(window), cx);
                                            }))
                                            .child("Cancelar"),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .min_h(px(46.0))
                                .px(px(12.0))
                                .py(px(6.0))
                                .when(has_banner, |d| d.rounded_t(px(0.0)).rounded_b(px(14.0)))
                                .when(!has_banner, |d| d.rounded(px(14.0)))
                                .bg(rgb(crate::theme::active_palette().bg_darker))
                                .when(!access.can_send, |d| d.opacity(0.65))
                                .border_1()
                                .border_color(if is_focused && access.can_send {
                                    rgba(0x5865f280)
                                } else {
                                    rgba(0xffffff12)
                                })
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                // Left attach icon (opens OS file picker, or lock when blocked)
                                .child(
                                    div()
                                        .id("composer-attach-btn")
                                        .w(px(30.0))
                                        .h(px(30.0))
                                        .rounded_full()
                                        .when(access.can_send && access.can_attach, |d| {
                                            d.hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.pick_and_send_attachment(cx);
                                                }))
                                        })
                                        .when(!access.can_send || !access.can_attach, |d| {
                                            d.opacity(0.45)
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(svg_icon(
                                            if access.can_send {
                                                "icons/plus-circle.svg"
                                            } else {
                                                "icons/lock.svg"
                                            },
                                            19.0,
                                            rgb(crate::theme::active_palette().text_muted),
                                        )),
                                )
                                // Text input area
                                .child(
                                    div()
                                        .id("composer-text-field")
                                        .track_focus(&self.focus_handle)
                                        .flex_1()
                                        .min_w_0()
                                        .min_h(px(28.0))
                                        .px(px(4.0))
                                        .py(px(4.0))
                                        .flex()
                                        .items_center()
                                        .text_sm()
                                        .text_color(if !access.can_send || self.input.is_empty() {
                                            rgb(crate::theme::active_palette().text_muted)
                                        } else {
                                            rgb(crate::theme::active_palette().text_primary)
                                        })
                                        .when(access.can_send, |d| d.cursor_text())
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, ev, window, cx| {
                                                this.on_mouse_down(ev, window, cx);
                                            }),
                                        )
                                        .on_mouse_move(cx.listener(|this, ev, _, cx| {
                                            this.on_mouse_move(ev, cx);
                                        }))
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(|this, ev, _, _| {
                                                this.on_mouse_up(ev);
                                            }),
                                        )
                                        .on_mouse_up_out(
                                            MouseButton::Left,
                                            cx.listener(|this, ev, _, _| {
                                                this.on_mouse_up(ev);
                                            }),
                                        )
                                        .on_key_down(cx.listener(|this, ev, _, cx| {
                                            this.handle_key_down(ev, cx);
                                        }))
                                        .child(composer_content),
                                )
                                // Character count near limit
                                .when(access.can_send && char_count >= 1600, |row| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(if char_count >= 1950 {
                                                DND_RED
                                            } else {
                                                crate::theme::active_palette().text_muted
                                            }))
                                            .child(format!("{char_count}/{MAX_MESSAGE_CHARS}")),
                                    )
                                })
                                // Emoji Picker Toggle (Lucide Smile)
                                .child(
                                    div()
                                        .id("composer-emoji-btn")
                                        .w(px(30.0))
                                        .h(px(30.0))
                                        .rounded(px(6.0))
                                        .when(access.can_send, |d| {
                                            d.hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|_, _, _, cx| {
                                                    cx.emit(ComposerEvent::TogglePicker(
                                                        PickerTab::Emojis,
                                                    ));
                                                }))
                                        })
                                        .when(!access.can_send, |d| d.opacity(0.4))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(svg_icon("icons/smile.svg", 19.0, rgb(crate::theme::active_palette().text_muted))),
                                )
                                // GIF Picker Toggle (clean borderless label)
                                .child(
                                    div()
                                        .id("composer-gif-btn")
                                        .px(px(6.0))
                                        .h(px(30.0))
                                        .rounded(px(6.0))
                                        .when(self.picker_open && access.can_send, |d| {
                                            d.bg(rgb(crate::theme::active_palette().bg_active))
                                        })
                                        .when(access.can_send, |d| {
                                            d.hover(|s| {
                                                s.bg(rgb(crate::theme::active_palette().bg_hover)).text_color(rgb(crate::theme::active_palette().text_primary))
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(ComposerEvent::TogglePicker(
                                                    PickerTab::Gifs,
                                                ));
                                            }))
                                        })
                                        .when(!access.can_send, |d| d.opacity(0.4))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(crate::theme::active_palette().text_muted))
                                        .child("GIF"),
                                )
                                // Voice Note Recorder when empty, Send button (or slowmode countdown) when ready
                                .when(!can_submit_content, |row| {
                                    row.child(
                                        div()
                                            .id("composer-voice-btn")
                                            .w(px(30.0))
                                            .h(px(30.0))
                                            .rounded(px(6.0))
                                            .when(access.can_send, |d| {
                                                d.hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.recorder.update(cx, |rec, cx| {
                                                            rec.start(cx);
                                                        });
                                                    }))
                                            })
                                            .when(!access.can_send, |d| d.opacity(0.4))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(svg_icon(
                                                "icons/mic.svg",
                                                19.0,
                                                rgb(crate::theme::active_palette().text_muted),
                                            )),
                                    )
                                })
                                .when(can_submit_content && access.can_send, |row| {
                                    if slowmode_remaining > 0 {
                                        row.child(
                                            div()
                                                .id("composer-slowmode-btn")
                                                .px(px(8.0))
                                                .h(px(30.0))
                                                .rounded(px(8.0))
                                                .bg(rgb(crate::theme::active_palette().bg_active))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(IDLE_YELLOW))
                                                .child(format!("{slowmode_remaining}s")),
                                        )
                                    } else {
                                        row.child(
                                            div()
                                                .id("composer-send-btn")
                                                .w(px(30.0))
                                                .h(px(30.0))
                                                .rounded(px(8.0))
                                                .bg(rgb(crate::theme::active_palette().brand))
                                                .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.submit(cx);
                                                }))
                                                .child(svg_icon(
                                                    "icons/send.svg",
                                                    16.0,
                                                    rgb(crate::theme::active_palette().text_primary),
                                                )),
                                        )
                                    }
                                }),
                        ),
                )
            })
            // Slowmode status row
            .when(access.slowmode_seconds > 0 && access.can_send, |el| {
                let text = if slowmode_remaining > 0 {
                    format!("Modo lento: aguarde {slowmode_remaining}s")
                } else if access.is_slowmode_immune {
                    format!("Modo lento: {}s (Imune)", access.slowmode_seconds)
                } else {
                    format!("Modo lento: {}s", access.slowmode_seconds)
                };
                el.child(
                    div()
                        .w_full()
                        .px(px(6.0))
                        .flex()
                        .justify_end()
                        .text_xs()
                        .text_color(rgb(if slowmode_remaining > 0 {
                            IDLE_YELLOW
                        } else {
                            crate::theme::active_palette().text_muted
                        }))
                        .child(text),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_regular_files_ignores_directories_and_missing_paths() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("zerovc-drop-test-{ts}"));
        let sub_dir = root.join("nested-dir");
        let file_path = root.join("sample.txt");
        let missing_path = root.join("missing.txt");

        std::fs::create_dir_all(&sub_dir).unwrap();
        std::fs::write(&file_path, b"hello").unwrap();

        let filtered = filter_regular_files(&[sub_dir.clone(), file_path.clone(), missing_path]);
        assert_eq!(filtered, vec![file_path]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_paths_into_enforces_max_staged_files_limit() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("zerovc-stage-test-{ts}"));
        std::fs::create_dir_all(&root).unwrap();

        let mut paths = Vec::new();
        for i in 0..=MAX_STAGED_FILES {
            let p = root.join(format!("file-{i}.txt"));
            std::fs::write(&p, b"ok").unwrap();
            paths.push(p);
        }

        let mut staged = Vec::new();
        let err = stage_paths_into(&mut staged, paths);
        assert_eq!(staged.len(), MAX_STAGED_FILES);
        assert!(err.is_some());

        let _ = std::fs::remove_dir_all(&root);
    }
}
