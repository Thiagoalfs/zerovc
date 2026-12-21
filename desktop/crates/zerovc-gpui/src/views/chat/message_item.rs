use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, AnyElement, App, Element, ElementId, Entity, FontStyle,
    FontWeight, HighlightStyle, Hsla, InteractiveElement, InteractiveText, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, StrikethroughStyle,
    Styled, StyledImage, StyledText, UnderlineStyle, Window,
};
use zerovc_core::types::{Attachment, LinkPreview, Message, MessageEmbed, User};

use crate::theme::{avatar_circle, emoji_font_family, image_source_with_dimensions_for_url, render_unicode_emoji, resolve_media_url, split_text_and_emojis, svg_icon, DND_RED, IDLE_YELLOW};
use crate::views::text_input::TextInput;

use super::markdown::{
    classify_gif_or_video_url, is_jumboji_only, parse_message_blocks, InlineSegment, MediaUrlKind,
    MentionKind, MessageBlock,
};
pub use super::time::{format_relative_timestamp, format_timestamp};
use super::video_player::VideoPlayerView;
use super::voice_note::VoiceNotePlayerView;

#[derive(Debug, Clone)]
pub enum MessageAction {
    Reply(Message),
    ToggleQuickReact(String),
    OpenReactionPicker(String),
    ToggleReaction { message_id: String, emoji: String },
    TogglePin(String),
    StartEdit(Message),
    SaveInlineEdit {
        message_id: String,
        content: String,
    },
    CancelInlineEdit,
    Delete(String),
    OpenProfile(User),
    OpenAuthorContextMenu {
        user: User,
        position: (f32, f32),
    },
    OpenLightbox(String),
    OpenEncryptedAttachment(Attachment),
    OpenUrl(String),
    CopyText(String),
    ToggleSpoiler {
        message_id: String,
        spoiler_id: usize,
    },
    NavigateChannel(String),
    JumpToMessage(String),
    ToggleFavoriteGif {
        gif_url: String,
        preview_url: Option<String>,
        title: Option<String>,
    },
    RequestE2eeKey(Message),
    SetHoveredMessage {
        message_id: String,
        hovered: bool,
    },
    OpenContextMenu {
        message: Message,
        position: (f32, f32),
    },
    TextSelectionChanged,
}

#[derive(Debug, Clone, Default)]
pub struct MessageTextSelection {
    pub text_id: String,
    pub text: String,
    pub anchor: usize,
    pub head: usize,
    pub dragging: bool,
}

impl MessageTextSelection {
    pub fn selected_range(&self, id: &str) -> Option<Range<usize>> {
        if self.text_id != id || self.anchor == self.head {
            return None;
        }
        let lo = self.anchor.min(self.head).min(self.text.len());
        let hi = self.anchor.max(self.head).min(self.text.len());
        if lo < hi && self.text.is_char_boundary(lo) && self.text.is_char_boundary(hi) {
            Some(lo..hi)
        } else {
            None
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        let range = self.selected_range(&self.text_id)?;
        self.text.get(range)
    }

    pub fn clear(&mut self) -> bool {
        let had = !self.text_id.is_empty() || self.anchor != self.head || self.dragging;
        self.text_id.clear();
        self.text.clear();
        self.anchor = 0;
        self.head = 0;
        self.dragging = false;
        had
    }
}

#[derive(Clone)]
pub struct InlineEditProps {
    pub input: Entity<TextInput>,
}

#[derive(Debug, Clone)]
pub struct MentionUserInfo {
    pub user: User,
    pub display_name: String,
    pub role_color: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct MentionRoleInfo {
    pub name: String,
    pub color: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct MentionChannelInfo {
    pub id: String,
    pub name: String,
    pub is_voice: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MessageMentionContext {
    pub users_by_key: HashMap<String, MentionUserInfo>,
    pub roles_by_key: HashMap<String, MentionRoleInfo>,
    pub channels_by_key: HashMap<String, MentionChannelInfo>,
    pub current_user_id: String,
    pub current_username_lower: String,
    pub current_display_name_lower: Option<String>,
    pub current_user_role_keys: HashSet<String>,
}

#[derive(IntoElement)]
pub struct MessageItemView {
    pub message: Message,
    pub current_user_id: String,
    pub base_url: String,
    pub custom_emojis: Rc<HashMap<String, String>>,
    pub mention_ctx: Rc<MessageMentionContext>,
    pub author_role_color: Option<u32>,
    pub reply_author_role_color: Option<u32>,
    pub censor_usernames: bool,
    pub is_highlighted: bool,
    pub revealed_spoilers: HashSet<usize>,
    pub link_previews: Vec<LinkPreview>,
    pub favorite_gif_urls: Rc<HashSet<String>>,
    pub autoplay_gifs: bool,
    pub key_request_feedback: Option<String>,
    pub can_pin: bool,
    pub can_delete: bool,
    pub is_speaking: bool,
    pub grouped_with_prev: bool,
    pub compact_density: bool,
    pub reactions_enabled: bool,
    pub show_quick_react: bool,
    pub is_hovered: bool,
    pub cached_blocks: Option<Rc<Vec<MessageBlock>>>,
    pub cached_header_ts: Option<String>,
    pub cached_gutter_ts: Option<String>,
    pub inline_edit: Option<InlineEditProps>,
    pub voice_players: Vec<(String, Entity<VoiceNotePlayerView>)>,
    pub video_players: Vec<(String, Entity<VideoPlayerView>)>,
    pub text_selection: Rc<RefCell<MessageTextSelection>>,
    pub on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
}

impl MessageItemView {
    pub fn is_video_attachment(att: &Attachment) -> bool {
        let ct = att.content_type.to_lowercase();
        if ct.starts_with("audio/") {
            return false;
        }
        let name = att.filename.to_lowercase();
        let url = att.url.to_lowercase();
        let clean_url = url.split('?').next().unwrap_or(&url);
        ct.starts_with("video/")
            || name.ends_with(".mp4")
            || name.ends_with(".webm")
            || name.ends_with(".mov")
            || name.ends_with(".mkv")
            || name.ends_with(".m4v")
            || clean_url.ends_with(".mp4")
            || clean_url.ends_with(".webm")
            || clean_url.ends_with(".mov")
            || clean_url.ends_with(".mkv")
            || clean_url.ends_with(".m4v")
    }

    pub fn is_audio_attachment(att: &Attachment) -> bool {
        let ct = att.content_type.to_lowercase();
        if ct.starts_with("video/") {
            return false;
        }
        let name = att.filename.to_lowercase();
        let url = att.url.to_lowercase();
        let clean_url = url.split('?').next().unwrap_or(&url);
        ct.starts_with("audio/")
            || name.ends_with(".wav")
            || name.ends_with(".mp3")
            || name.ends_with(".ogg")
            || name.ends_with(".m4a")
            || name.ends_with(".webm")
            || clean_url.ends_with(".wav")
            || clean_url.ends_with(".mp3")
            || clean_url.ends_with(".ogg")
    }

    pub fn is_image_attachment(att: &Attachment) -> bool {
        let ct = att.content_type.to_lowercase();
        let name = att.filename.to_lowercase();
        let url = att.url.to_lowercase();
        ct.starts_with("image/")
            || name.ends_with(".png")
            || name.ends_with(".jpg")
            || name.ends_with(".jpeg")
            || name.ends_with(".gif")
            || name.ends_with(".webp")
            || url.ends_with(".png")
            || url.ends_with(".jpg")
            || url.ends_with(".jpeg")
            || url.ends_with(".gif")
            || url.ends_with(".webp")
    }
}

#[derive(Debug, Clone)]
pub struct E2eeAttachmentParams {
    pub attachment_id: String,
    pub key: String,
    pub iv: String,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub enum DecryptedAttachmentState {
    Loading,
    Ready(PathBuf),
    Failed(String),
}

static E2EE_ATTACHMENT_CACHE: OnceLock<Mutex<HashMap<String, DecryptedAttachmentState>>> =
    OnceLock::new();

#[derive(Debug, Clone)]
pub enum VideoPreviewState {
    Loading,
    Ready {
        thumb_path: PathBuf,
        width: u32,
        height: u32,
    },
    Failed,
}

static VIDEO_PREVIEW_CACHE: OnceLock<Mutex<HashMap<String, VideoPreviewState>>> = OnceLock::new();

pub fn get_video_preview_state(key: &str) -> Option<VideoPreviewState> {
    let cache = VIDEO_PREVIEW_CACHE.get()?;
    cache.lock().ok().and_then(|g| g.get(key).cloned())
}

pub fn set_video_preview_state(key: &str, state: VideoPreviewState) {
    if key.is_empty() {
        return;
    }
    let cache = VIDEO_PREVIEW_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 128 {
            guard.clear();
        }
        guard.insert(key.to_string(), state);
    }
}

fn encode_fragment_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '+' => out.push_str("%2B"),
            '/' => out.push_str("%2F"),
            '=' => out.push_str("%3D"),
            '&' => out.push_str("%26"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            _ => out.push(ch),
        }
    }
    out
}

fn decode_fragment_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val as char);
                    i += 3;
                    continue;
                }
            }
        }
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub fn encode_e2ee_attachment_url(base_url: &str, key: &str, iv: &str, sha256: &str) -> String {
    let clean_base = base_url.trim().split('#').next().unwrap_or("");
    if clean_base.is_empty() || key.trim().is_empty() || iv.trim().is_empty() {
        return base_url.trim().to_string();
    }
    format!(
        "{}#e2ee_key={}&e2ee_iv={}&e2ee_sha256={}",
        clean_base,
        encode_fragment_component(key.trim()),
        encode_fragment_component(iv.trim()),
        sha256.trim().to_ascii_lowercase(),
    )
}

pub fn parse_e2ee_attachment(url: &str) -> Option<E2eeAttachmentParams> {
    let trimmed = url.trim();
    let idx = trimmed.find("/e2ee/attachments/")?;
    let rest = &trimmed[idx + "/e2ee/attachments/".len()..];
    let attachment_id = rest.split(['?', '#']).next().unwrap_or("").trim();
    if attachment_id.is_empty() {
        return None;
    }
    let fragment = trimmed.split_once('#')?.1;
    let mut key = None;
    let mut iv = None;
    let mut sha256 = None;
    for pair in fragment.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        match k {
            "e2ee_key" => key = Some(decode_fragment_component(v)),
            "e2ee_iv" => iv = Some(decode_fragment_component(v)),
            "e2ee_sha256" => sha256 = Some(v.trim().to_ascii_lowercase()),
            _ => {}
        }
    }
    let key = key.filter(|s| !s.is_empty())?;
    let iv = iv.filter(|s| !s.is_empty())?;
    let sha256 = sha256.filter(|s| !s.is_empty())?;
    Some(E2eeAttachmentParams {
        attachment_id: attachment_id.to_string(),
        key,
        iv,
        sha256,
    })
}

pub fn get_decrypted_attachment_state(url: &str) -> Option<DecryptedAttachmentState> {
    let cache = E2EE_ATTACHMENT_CACHE.get()?;
    cache.lock().ok().and_then(|g| g.get(url).cloned())
}

pub fn set_decrypted_attachment_state(url: &str, state: DecryptedAttachmentState) {
    if url.is_empty() {
        return;
    }
    let cache = E2EE_ATTACHMENT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 128 {
            guard.clear();
        }
        guard.insert(url.to_string(), state);
    }
}

pub fn cache_decrypted_attachment_bytes(
    url: &str,
    attachment_id: &str,
    filename: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("zerovc-e2ee-cache");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Falha ao criar cache local: {e}"))?;

    let safe_id: String = attachment_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    let safe_id = if safe_id.is_empty() {
        "e2ee".to_string()
    } else {
        safe_id
    };
    let safe_name: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let safe_name = safe_name.trim_matches('.').to_string();
    let safe_name = if safe_name.is_empty() {
        "anexo".to_string()
    } else {
        safe_name
    };

    let path = dir.join(format!("{safe_id}_{safe_name}"));
    let already_written = std::fs::metadata(&path)
        .map(|m| m.is_file() && m.len() == bytes.len() as u64)
        .unwrap_or(false);
    if !already_written {
        std::fs::write(&path, bytes).map_err(|e| format!("Falha ao gravar arquivo decifrado: {e}"))?;
    }
    set_decrypted_attachment_state(url, DecryptedAttachmentState::Ready(path.clone()));
    Ok(path)
}

impl RenderOnce for MessageItemView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let msg = self.message;
        let msg_id = msg.id.clone();
        let is_own = !self.current_user_id.is_empty() && msg.author_id == self.current_user_id;
        let author = msg.author.clone();
        let raw_author_name = author
            .display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&author.username);
        let author_name = if self.censor_usernames {
            censor_username(raw_author_name)
        } else {
            raw_author_name.to_string()
        };
        let is_bot = author.is_bot.unwrap_or(false);
        let author_color = self.author_role_color.unwrap_or(crate::theme::active_palette().text_primary);
        let header_timestamp = self
            .cached_header_ts
            .unwrap_or_else(|| format_relative_timestamp(&msg.created_at));
        let gutter_timestamp = self
            .cached_gutter_ts
            .unwrap_or_else(|| format_timestamp(&msg.created_at));
        let group_name: SharedString = SharedString::from(format!("msg-row-{}", msg_id));
        let row_id: ElementId = SharedString::from(format!("msg-item-{}", msg_id)).into();

        let is_decrypting = msg.encrypted && msg.decryption_status.as_deref() == Some("decrypting");
        let is_undecryptable = msg.encrypted
            && !is_decrypting
            && msg.attachments.is_empty()
            && (msg.content.trim().is_empty()
                || matches!(
                    msg.decryption_status.as_deref(),
                    Some("failed" | "unavailable")
                ));

        let parsed_blocks: Option<Rc<Vec<MessageBlock>>> =
            if !is_decrypting && !is_undecryptable && !msg.content.trim().is_empty() {
                Some(
                    self.cached_blocks
                        .unwrap_or_else(|| Rc::new(parse_message_blocks(&msg.content))),
                )
            } else {
                None
            };
        let self_mentioned = parsed_blocks
            .as_deref()
            .is_some_and(|blocks| is_self_mentioned(blocks, &self.mention_ctx));

        let on_action_profile = Rc::clone(&self.on_action);
        let author_for_avatar = author.clone();
        let on_action_avatar_ctx = Rc::clone(&self.on_action);
        let author_for_avatar_ctx = author.clone();
        let on_action_name = Rc::clone(&self.on_action);
        let author_for_name = author.clone();
        let on_action_name_ctx = Rc::clone(&self.on_action);
        let author_for_name_ctx = author.clone();
        let on_action_ctx = Rc::clone(&self.on_action);
        let msg_for_ctx = msg.clone();
        let is_editing = self.inline_edit.is_some();

        let mut body_col = div().flex_1().min_w_0().flex().flex_col().gap(px(1.0));

        // Header line (unless compactly grouped with previous message by same author or in compact IRC mode)
        if !self.grouped_with_prev && !self.compact_density {
            let mut header_row = div()
                .flex()
                .items_baseline()
                .line_height(px(18.0))
                .gap(px(6.0))
                .child(
                    div()
                        .id(SharedString::from(format!("msg-author-{}", msg_id)))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(author_color))
                        .hover(|s| s.underline())
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            (on_action_name)(
                                MessageAction::OpenProfile(author_for_name.clone()),
                                window,
                                cx,
                            );
                        })
                        .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                            cx.stop_propagation();
                            (on_action_name_ctx)(
                                MessageAction::OpenAuthorContextMenu {
                                    user: author_for_name_ctx.clone(),
                                    position: (f32::from(ev.position.x), f32::from(ev.position.y)),
                                },
                                window,
                                cx,
                            );
                        })
                        .child(author_name.clone()),
                );

            if is_bot {
                header_row = header_row.child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(rgb(crate::theme::active_palette().brand))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0xffffff))
                        .child("BOT"),
                );
            }

            header_row = header_row.child(
                div()
                    .text_xs()
                    .text_color(rgb(crate::theme::active_palette().text_muted))
                    .child(header_timestamp),
            );

            if msg.is_edited {
                header_row = header_row.child(
                    div()
                        .text_xs()
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child("(editado)"),
                );
            }
            if msg.is_pinned {
                header_row = header_row.child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(rgba(0xf0b23226))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_xs()
                        .text_color(rgb(IDLE_YELLOW))
                        .child(svg_icon("icons/pin.svg", 11.0, rgb(IDLE_YELLOW)))
                        .child("Fixada"),
                );
            }
            body_col = body_col.child(header_row);
        }

        // Message text body (or inline edit box, or E2EE decryption status / unavailable notice)
        if let Some(edit) = self.inline_edit {
            body_col = body_col.child(build_inline_edit_box(
                &msg_id,
                edit,
                Rc::clone(&self.on_action),
            ));
        } else if is_decrypting {
            body_col = body_col.child(
                div()
                    .py(px(2.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs()
                    .italic()
                    .text_color(rgb(crate::theme::active_palette().text_muted))
                    .child(div().size(px(6.0)).rounded_full().bg(rgb(crate::theme::active_palette().brand)))
                    .child("Decifrando mensagem..."),
            );
        } else if is_undecryptable {
            let feedback_label = self
                .key_request_feedback
                .clone()
                .unwrap_or_else(|| "Solicitar chave".to_string());
            let req_msg = msg.clone();
            let on_req_key = Rc::clone(&self.on_action);
            let req_id: ElementId = SharedString::from(format!("e2ee-req-{}", msg_id)).into();
            body_col = body_col.child(
                div()
                    .mt(px(2.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .bg(rgba(0xda373c1a))
                    .border_1()
                    .border_color(rgba(0xda373c44))
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.0))
                    .text_xs()
                    .text_color(rgb(DND_RED))
                    .child(svg_icon("icons/lock.svg", 14.0, rgb(DND_RED)))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Mensagem criptografada indisponível"),
                    )
                    .child(
                        div()
                            .id(req_id)
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(rgba(0xda373c2e))
                            .hover(|s| s.bg(rgba(0xda373c4d)))
                            .text_color(rgb(0xfca5a5))
                            .cursor_pointer()
                            .on_click(move |_, window, cx| {
                                (on_req_key)(
                                    MessageAction::RequestE2eeKey(req_msg.clone()),
                                    window,
                                    cx,
                                );
                            })
                            .child(feedback_label),
                    ),
            );
        } else if let Some(blocks) = parsed_blocks {
            let known_emoji_names: HashSet<&str> =
                self.custom_emojis.keys().map(String::as_str).collect();
            let is_jumboji = is_jumboji_only(&msg.content, &known_emoji_names);

            let mut content_col = div().w_full().min_w_0().flex().flex_col().gap(px(4.0));
            for (b_idx, block) in blocks.iter().cloned().enumerate() {
                match block {
                    MessageBlock::CodeBlock { lang, code } => {
                        let copy_id: ElementId =
                            SharedString::from(format!("code-copy-{msg_id}-{b_idx}")).into();
                        let code_for_copy = code.clone();
                        let on_copy = Rc::clone(&self.on_action);
                        let lang_label = lang.unwrap_or_else(|| "texto".to_string());

                        let code_card = div()
                            .w_full()
                            .max_w(px(580.0))
                            .rounded(px(8.0))
                            .overflow_hidden()
                            .bg(rgb(0x0d1016))
                            .border_1()
                            .border_color(rgba(crate::theme::active_palette().border_subtle))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .bg(rgba(0xffffff06))
                                    .border_b_1()
                                    .border_color(rgba(crate::theme::active_palette().border_subtle))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family("monospace")
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(crate::theme::active_palette().text_muted))
                                            .child(lang_label),
                                    )
                                    .child(
                                        div()
                                            .id(copy_id)
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .text_size(px(11.0))
                                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                                            .on_click(move |_, window, cx| {
                                                (on_copy)(
                                                    MessageAction::CopyText(code_for_copy.clone()),
                                                    window,
                                                    cx,
                                                );
                                            })
                                            .child(svg_icon("icons/copy.svg", 11.0, rgb(crate::theme::active_palette().text_secondary)))
                                            .child("Copiar"),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(12.0))
                                    .py(px(10.0))
                                    .font_family("monospace")
                                    .text_xs()
                                    .text_color(rgb(0xe5e7eb))
                                    .child(code),
                            );
                        content_col = content_col.child(code_card);
                    }
                    MessageBlock::Paragraph(segments) => {
                        content_col = content_col.child(render_paragraph_segments(
                            segments,
                            &msg_id,
                            b_idx,
                            &self.base_url,
                            &self.custom_emojis,
                            &self.mention_ctx,
                            &self.revealed_spoilers,
                            self.censor_usernames,
                            &self.favorite_gif_urls,
                            self.autoplay_gifs,
                            is_jumboji,
                            &self.voice_players,
                            &self.video_players,
                            &self.text_selection,
                            &self.on_action,
                            window,
                            cx,
                        ));
                    }
                }
            }

            if self.grouped_with_prev && msg.is_edited {
                content_col = content_col.child(
                    div()
                        .text_xs()
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child("(editado)"),
                );
            }
            body_col = body_col.child(content_col);
        }

        // Attachments
        if !msg.attachments.is_empty() {
            let mut att_col = div().mt(px(4.0)).flex().flex_col().items_start().gap(px(6.0));
            for (idx, att) in msg.attachments.iter().enumerate() {
                let is_e2ee_att = parse_e2ee_attachment(&att.url).is_some();
                let open_action = if is_e2ee_att {
                    MessageAction::OpenEncryptedAttachment(att.clone())
                } else {
                    MessageAction::OpenUrl(resolve_media_url(&self.base_url, &att.url))
                };
                if Self::is_video_attachment(att) {
                    let preview_key = if is_e2ee_att {
                        att.url.clone()
                    } else {
                        resolve_media_url(&self.base_url, &att.url)
                    };
                    if let Some((_, player_entity)) = self
                        .video_players
                        .iter()
                        .find(|(u, _)| u == &att.url || u == &preview_key)
                    {
                        att_col = att_col.child(player_entity.clone());
                    } else {
                        att_col = att_col.child(render_video_card(
                            &preview_key,
                            &att.filename,
                            att.size,
                            open_action,
                            format!("att-vid-{msg_id}-{idx}"),
                            Rc::clone(&self.on_action),
                        ));
                    }
                } else if Self::is_audio_attachment(att) {
                    if let Some((_, player_entity)) =
                        self.voice_players.iter().find(|(u, _)| u == &att.url)
                    {
                        att_col = att_col.child(player_entity.clone());
                    } else {
                        att_col = att_col.child(render_file_pill(
                            &att.filename,
                            att.size,
                            open_action,
                            format!("att-file-{msg_id}-{idx}"),
                            Rc::clone(&self.on_action),
                        ));
                    }
                } else if Self::is_image_attachment(att) {
                    let img_id: ElementId =
                        SharedString::from(format!("att-img-{msg_id}-{idx}")).into();
                    if is_e2ee_att {
                        let cached_state = get_decrypted_attachment_state(&att.url);
                        match cached_state {
                            Some(DecryptedAttachmentState::Ready(path)) => {
                                let att_click = att.clone();
                                let on_action_img = Rc::clone(&self.on_action);
                                att_col = att_col.child(
                                    div()
                                        .id(img_id)
                                        .max_w_full()
                                        .rounded(px(8.0))
                                        .overflow_hidden()
                                        .bg(rgb(crate::theme::active_palette().bg_darker))
                                        .border_1()
                                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                                        .flex()
                                        .flex_col()
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            (on_action_img)(
                                                MessageAction::OpenEncryptedAttachment(
                                                    att_click.clone(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        })
                                        .child(
                                            div().flex().justify_center().child(fitted_img(
                                                gpui::ImageSource::from(path),
                                                None,
                                                360.0,
                                                300.0,
                                                window,
                                                cx,
                                            )),
                                        )
                                        .child(
                                            div()
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .text_xs()
                                                .text_color(rgb(crate::theme::active_palette().text_muted))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(att.filename.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .child(format_bytes(att.size)),
                                                ),
                                        ),
                                );
                            }
                            Some(DecryptedAttachmentState::Failed(err)) => {
                                let att_click = att.clone();
                                let on_action_img = Rc::clone(&self.on_action);
                                let err_label = if err.trim().is_empty() {
                                    "Falha ao decifrar · clique para tentar novamente".to_string()
                                } else {
                                    format!("Falha ao decifrar: {err} · tentar novamente")
                                };
                                att_col = att_col.child(
                                    div()
                                        .id(img_id)
                                        .w(px(300.0))
                                        .max_w_full()
                                        .px(px(12.0))
                                        .py(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(0xda373c1a))
                                        .border_1()
                                        .border_color(rgba(0xda373c44))
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            (on_action_img)(
                                                MessageAction::OpenEncryptedAttachment(
                                                    att_click.clone(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(svg_icon("icons/lock.svg", 14.0, rgb(DND_RED)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(crate::theme::active_palette().text_primary))
                                                        .truncate()
                                                        .child(att.filename.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(DND_RED))
                                                        .child(err_label),
                                                ),
                                        ),
                                );
                            }
                            Some(DecryptedAttachmentState::Loading) | None => {
                                att_col = att_col.child(
                                    div()
                                        .id(img_id)
                                        .w(px(280.0))
                                        .max_w_full()
                                        .px(px(12.0))
                                        .py(px(12.0))
                                        .rounded(px(8.0))
                                        .bg(rgb(crate::theme::active_palette().bg_darker))
                                        .border_1()
                                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(svg_icon("icons/lock.svg", 14.0, rgb(crate::theme::active_palette().text_muted)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(crate::theme::active_palette().text_primary))
                                                        .truncate()
                                                        .child(att.filename.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(crate::theme::active_palette().text_muted))
                                                        .child("Decifrando imagem..."),
                                                ),
                                        ),
                                );
                            }
                        }
                    } else if att.url.contains("/e2ee/attachments/") {
                        att_col = att_col.child(render_file_pill(
                            &att.filename,
                            att.size,
                            open_action,
                            format!("att-file-{msg_id}-{idx}"),
                            Rc::clone(&self.on_action),
                        ));
                    } else {
                        let img_url = resolve_media_url(&self.base_url, &att.url);
                        let (img_source, img_dims) =
                            image_source_with_dimensions_for_url(&img_url);
                        let click_url = img_url.clone();
                        let on_action_img = Rc::clone(&self.on_action);
                        att_col = att_col.child(
                            div()
                                .id(img_id)
                                .max_w_full()
                                .rounded(px(8.0))
                                .overflow_hidden()
                                .bg(rgb(crate::theme::active_palette().bg_darker))
                                .border_1()
                                .border_color(rgba(crate::theme::active_palette().border_subtle))
                                .flex()
                                .flex_col()
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    (on_action_img)(
                                        MessageAction::OpenLightbox(click_url.clone()),
                                        window,
                                        cx,
                                    );
                                })
                                .child(
                                    div().flex().justify_center().child(
                                        ChatAnimatedImg::new(
                                            format!("att-anim-{msg_id}-{idx}"),
                                            img_source,
                                            img_dims,
                                            360.0,
                                            300.0,
                                            self.autoplay_gifs,
                                        ),
                                    ),
                                )
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .text_xs()
                                        .text_color(rgb(crate::theme::active_palette().text_muted))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .child(att.filename.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .child(format_bytes(att.size)),
                                        ),
                                ),
                        );
                    }
                } else {
                    att_col = att_col.child(render_file_pill(
                        &att.filename,
                        att.size,
                        open_action,
                        format!("att-file-{msg_id}-{idx}"),
                        Rc::clone(&self.on_action),
                    ));
                }
            }
            body_col = body_col.child(att_col);
        }

        // Embeds & Link Previews (deduplicated against embed URLs, stacked cleanly with gap)
        let embed_urls: HashSet<&str> = msg
            .embeds
            .iter()
            .filter_map(|e| e.url.as_deref())
            .collect();
        let mut embed_cards: Vec<AnyElement> = Vec::new();
        for (e_idx, embed) in msg.embeds.iter().enumerate() {
            embed_cards.push(render_embed_card(
                embed,
                &msg_id,
                e_idx,
                &self.base_url,
                &self.on_action,
                window,
                cx,
            ));
        }
        for (p_idx, preview) in self.link_previews.iter().enumerate() {
            if embed_urls.contains(preview.url.as_str()) {
                continue;
            }
            if let Some(card) = render_link_preview_card(
                preview,
                &msg_id,
                p_idx,
                &self.base_url,
                &self.favorite_gif_urls,
                self.autoplay_gifs,
                &self.on_action,
                window,
                cx,
            ) {
                embed_cards.push(card);
            }
        }
        if !embed_cards.is_empty() {
            let mut embeds_col = div()
                .w_full()
                .min_w_0()
                .mt(px(4.0))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(6.0));
            for card in embed_cards {
                embeds_col = embeds_col.child(card);
            }
            body_col = body_col.child(embeds_col);
        }

        // Reactions row
        if !msg.reactions.is_empty() {
            let mut react_row = div().mt(px(4.0)).flex().flex_wrap().gap(px(4.0));
            for (idx, reaction) in msg.reactions.iter().enumerate() {
                let reacted_by_me = !self.current_user_id.is_empty()
                    && reaction.user_ids.iter().any(|u| u == &self.current_user_id);
                let emoji = reaction.emoji.clone();
                let mid = msg_id.clone();
                let on_react = Rc::clone(&self.on_action);
                let pill_id: ElementId =
                    SharedString::from(format!("react-{}-{idx}", msg_id)).into();
                let reactions_enabled = self.reactions_enabled;

                react_row = react_row.child(
                    div()
                        .id(pill_id)
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded_full()
                        .bg(if reacted_by_me {
                            rgba(0x5865f233)
                        } else {
                            rgb(crate::theme::active_palette().bg_elevated).into()
                        })
                        .border_1()
                        .border_color(if reacted_by_me {
                            rgb(crate::theme::active_palette().brand).into()
                        } else {
                            rgba(crate::theme::active_palette().border_subtle)
                        })
                        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_xs()
                        .text_color(if reacted_by_me {
                            rgb(crate::theme::active_palette().text_primary)
                        } else {
                            rgb(crate::theme::active_palette().text_secondary)
                        })
                        .when(reactions_enabled, |el| {
                            el.cursor_pointer().on_click(move |_, window, cx| {
                                (on_react)(
                                    MessageAction::ToggleReaction {
                                        message_id: mid.clone(),
                                        emoji: emoji.clone(),
                                    },
                                    window,
                                    cx,
                                );
                            })
                        })
                        .child(render_unicode_emoji(&reaction.emoji, 15.0))
                        .child(reaction.count.to_string()),
                );
            }
            body_col = body_col.child(react_row);
        }

        // Hover inline action bar: only mount when this row is hovered or its quick-react popover is open,
        // avoiding ~250 hidden SVG/button elements across a 50-message chat on every frame.
        let show_action_bar = self.is_hovered || self.show_quick_react;
        let action_bar = if show_action_bar {
            Some(build_action_bar(
                &msg,
                is_own,
                self.can_pin,
                self.can_delete,
                self.reactions_enabled,
                Rc::clone(&self.on_action),
            ))
        } else {
            None
        };

        let on_action_hover = Rc::clone(&self.on_action);
        let msg_id_hover = msg_id.clone();

        let mut outer = div()
            .id(row_id)
            .group(group_name)
            .relative()
            .w_full()
            .px(px(16.0))
            .when(self.compact_density || self.grouped_with_prev, |el| {
                el.py(px(3.0))
            })
            .when(!self.compact_density && !self.grouped_with_prev, |el| {
                el.py(px(4.0))
            })
            .when(self.is_highlighted, |el| {
                el.border_l_2()
                    .border_color(rgb(crate::theme::active_palette().brand))
                    .bg(rgba(0x5865f226))
            })
            .when(!self.is_highlighted && is_editing, |el| {
                el.bg(rgba(0x5865f21a))
            })
            .when(!self.is_highlighted && !is_editing && self_mentioned, |el| {
                el.border_l_2()
                    .border_color(rgb(0xf59e0b))
                    .bg(rgba(0xf59e0b18))
            })
            .hover(|s| s.bg(rgba(0xffffff08)))
            .on_hover(move |hovered, window, cx| {
                (on_action_hover)(
                    MessageAction::SetHoveredMessage {
                        message_id: msg_id_hover.clone(),
                        hovered: *hovered,
                    },
                    window,
                    cx,
                );
            })
            .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                cx.stop_propagation();
                (on_action_ctx)(
                    MessageAction::OpenContextMenu {
                        message: msg_for_ctx.clone(),
                        position: (f32::from(ev.position.x), f32::from(ev.position.y)),
                    },
                    window,
                    cx,
                );
            })
            .flex()
            .flex_col()
            .gap(px(3.0));

        // Reply preview bar
        if let Some(ref reply) = msg.reply_to {
            let raw_reply_author = reply
                .author
                .display_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&reply.author.username);
            let reply_author_display = if self.censor_usernames {
                censor_username(raw_reply_author)
            } else {
                raw_reply_author.to_string()
            };
            let reply_avatar_url = reply.author.avatar_url.as_deref().or_else(|| {
                self.mention_ctx
                    .users_by_key
                    .get(&reply.author.id.to_ascii_lowercase())
                    .and_then(|u| u.user.avatar_url.as_deref())
            });
            let reply_color = self.reply_author_role_color.unwrap_or(crate::theme::active_palette().text_secondary);
            let snippet = truncate_chars(&reply.content, 80);

            let reply_bar_id: ElementId =
                SharedString::from(format!("reply-jump-{}", msg_id)).into();
            let reply_author_id: ElementId =
                SharedString::from(format!("reply-author-{}", msg_id)).into();
            let jump_id = reply.id.clone();
            let on_jump = Rc::clone(&self.on_action);
            let reply_user = reply.author.clone();
            let on_reply_profile = Rc::clone(&self.on_action);

            outer = outer.child(
                div()
                    .id(reply_bar_id)
                    .pl(px(16.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs()
                    .text_color(rgb(crate::theme::active_palette().text_muted))
                    .hover(|s| s.text_color(rgb(crate::theme::active_palette().text_secondary)))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        (on_jump)(MessageAction::JumpToMessage(jump_id.clone()), window, cx);
                    })
                    .child(
                        div()
                            .w(px(14.0))
                            .h(px(8.0))
                            .border_l_2()
                            .border_t_2()
                            .border_color(rgb(crate::theme::active_palette().bg_active))
                            .rounded_tl(px(4.0)),
                    )
                    .child(avatar_circle(
                        raw_reply_author,
                        reply_avatar_url,
                        16.0,
                        false,
                        None,
                    ))
                    .child(
                        div()
                            .id(reply_author_id)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(reply_color))
                            .hover(|s| s.underline())
                            .cursor_pointer()
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                (on_reply_profile)(
                                    MessageAction::OpenProfile(reply_user.clone()),
                                    window,
                                    cx,
                                );
                            })
                            .child(format!("@{reply_author_display}")),
                    )
                    .child(div().truncate().child(if snippet.is_empty() {
                        "[anexo]".to_string()
                    } else {
                        snippet
                    })),
            );
        }

        if self.compact_density {
            let on_action_compact_name = Rc::clone(&self.on_action);
            let author_for_compact_name = author.clone();
            let on_action_compact_ctx = Rc::clone(&self.on_action);
            let author_for_compact_ctx = author.clone();

            let mut prefix_row = div()
                .flex_shrink_0()
                .flex()
                .items_baseline()
                .gap(px(5.0))
                .child(
                    div()
                        .font_family("monospace")
                        .text_size(px(11.0))
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child(format!("[{gutter_timestamp}]")),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("msg-author-{}", msg_id)))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(author_color))
                        .hover(|s| s.underline())
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            (on_action_compact_name)(
                                MessageAction::OpenProfile(author_for_compact_name.clone()),
                                window,
                                cx,
                            );
                        })
                        .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                            cx.stop_propagation();
                            (on_action_compact_ctx)(
                                MessageAction::OpenAuthorContextMenu {
                                    user: author_for_compact_ctx.clone(),
                                    position: (f32::from(ev.position.x), f32::from(ev.position.y)),
                                },
                                window,
                                cx,
                            );
                        })
                        .child(format!("{author_name}:")),
                );

            if is_bot {
                prefix_row = prefix_row.child(
                    div()
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(rgb(crate::theme::active_palette().brand))
                        .text_size(px(9.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0xffffff))
                        .child("BOT"),
                );
            }
            if msg.is_edited {
                prefix_row = prefix_row.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child("(editado)"),
                );
            }
            if msg.is_pinned {
                prefix_row = prefix_row.child(svg_icon("icons/pin.svg", 10.0, rgb(IDLE_YELLOW)));
            }

            outer = outer.child(
                div()
                    .w_full()
                    .flex()
                    .items_baseline()
                    .gap(px(6.0))
                    .child(prefix_row)
                    .child(body_col),
            );
        } else {
            let left_gutter = if self.grouped_with_prev {
                div()
                    .w(px(40.0))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .pr(px(4.0))
                    .pt(px(2.0))
                    .child(
                        div()
                            .opacity(0.0)
                            .group_hover(SharedString::from(format!("msg-row-{}", msg_id)), |s| {
                                s.opacity(1.0)
                            })
                            .text_size(px(10.0))
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .child(gutter_timestamp),
                    )
                    .into_any_element()
            } else {
                let av_id: ElementId = SharedString::from(format!("msg-av-{}", msg_id)).into();
                div()
                    .id(av_id)
                    .w(px(40.0))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        (on_action_profile)(
                            MessageAction::OpenProfile(author_for_avatar.clone()),
                            window,
                            cx,
                        );
                    })
                    .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                        cx.stop_propagation();
                        (on_action_avatar_ctx)(
                            MessageAction::OpenAuthorContextMenu {
                                user: author_for_avatar_ctx.clone(),
                                position: (f32::from(ev.position.x), f32::from(ev.position.y)),
                            },
                            window,
                            cx,
                        );
                    })
                    .child(avatar_circle(
                        author
                            .display_name
                            .as_deref()
                            .unwrap_or(&author.username),
                        author.avatar_url.as_deref(),
                        38.0,
                        self.is_speaking,
                        Some(author.status),
                    ))
                    .into_any_element()
            };

            outer = outer.child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(12.0))
                    .child(left_gutter)
                    .child(body_col),
            );
        }

        let row = outer
            .when_some(action_bar, |el, bar| el.child(bar))
            .when(self.show_quick_react && self.reactions_enabled, |el| {
                el.child(build_quick_react_popover(
                    &msg_id,
                    Rc::clone(&self.on_action),
                ))
            });

        div()
            .w_full()
            .when(!self.compact_density && !self.grouped_with_prev, |el| {
                el.pt(px(10.0))
            })
            .child(row)
    }
}

fn build_action_bar(
    msg: &Message,
    is_own: bool,
    can_pin: bool,
    can_delete: bool,
    reactions_enabled: bool,
    on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> impl IntoElement {
    let msg_id = msg.id.clone();

    let mut bar = div()
        .absolute()
        .top(px(-10.0))
        .right(px(16.0))
        .px(px(4.0))
        .py(px(2.0))
        .rounded(px(6.0))
        .bg(rgb(crate::theme::active_palette().bg_dark))
        .border_1()
        .border_color(rgba(crate::theme::active_palette().border_subtle))
        .shadow_md()
        .flex()
        .items_center()
        .gap(px(2.0));

    if reactions_enabled {
        let mid = msg_id.clone();
        let cb = Rc::clone(&on_action);
        let bid: ElementId = SharedString::from(format!("act-react-{}", msg_id)).into();
        bar = bar.child(
            action_svg_btn(bid, "icons/smile.svg", None, false).on_click(move |_, window, cx| {
                cx.stop_propagation();
                (cb)(MessageAction::ToggleQuickReact(mid.clone()), window, cx);
            }),
        );
    }

    // Reply
    {
        let m = msg.clone();
        let cb = Rc::clone(&on_action);
        let bid: ElementId = SharedString::from(format!("act-reply-{}", msg_id)).into();
        bar = bar.child(
            action_svg_btn(bid, "icons/reply.svg", None, false).on_click(move |_, window, cx| {
                (cb)(MessageAction::Reply(m.clone()), window, cx);
            }),
        );
    }

    // Pin / Unpin (only when allowed)
    if can_pin {
        let mid = msg_id.clone();
        let cb = Rc::clone(&on_action);
        let bid: ElementId = SharedString::from(format!("act-pin-{}", msg_id)).into();
        bar = bar.child(
            action_svg_btn(
                bid,
                "icons/pin.svg",
                msg.is_pinned.then_some(IDLE_YELLOW),
                false,
            )
            .on_click(move |_, window, cx| {
                (cb)(MessageAction::TogglePin(mid.clone()), window, cx);
            }),
        );
    }

    // Edit for own messages
    if is_own {
        let m_edit = msg.clone();
        let cb_edit = Rc::clone(&on_action);
        let edit_id: ElementId = SharedString::from(format!("act-edit-{}", msg_id)).into();
        bar = bar.child(
            action_svg_btn(edit_id, "icons/pencil.svg", None, false).on_click(
                move |_, window, cx| {
                    (cb_edit)(MessageAction::StartEdit(m_edit.clone()), window, cx);
                },
            ),
        );
    }

    // Delete for own messages or moderators with MANAGE_MESSAGES
    if can_delete {
        let mid_del = msg_id.clone();
        let cb_del = Rc::clone(&on_action);
        let del_id: ElementId = SharedString::from(format!("act-del-{}", msg_id)).into();
        bar = bar.child(
            action_svg_btn(del_id, "icons/trash-2.svg", None, true).on_click(
                move |_, window, cx| {
                    (cb_del)(MessageAction::Delete(mid_del.clone()), window, cx);
                },
            ),
        );
    }

    bar
}

fn build_quick_react_popover(
    msg_id: &str,
    on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> impl IntoElement {
    const QUICK_EMOJIS: &[&str] = &["👍", "❤️", "🔥", "😂", "🎉", "👀", "✨", "💀"];
    let mut pop = div()
        .id(SharedString::from(format!("quick-react-pop-{msg_id}")))
        .absolute()
        .top(px(-42.0))
        .right(px(16.0))
        .px(px(6.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .bg(rgb(crate::theme::active_palette().bg_dark))
        .border_1()
        .border_color(rgba(crate::theme::active_palette().border_subtle))
        .shadow_lg()
        .flex()
        .items_center()
        .gap(px(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    for (i, emoji) in QUICK_EMOJIS.iter().enumerate() {
        let mid = msg_id.to_string();
        let em = (*emoji).to_string();
        let cb = Rc::clone(&on_action);
        pop = pop.child(
            div()
                .id(SharedString::from(format!("qreact-pop-{msg_id}-{i}")))
                .w(px(26.0))
                .h(px(26.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    (cb)(
                        MessageAction::ToggleReaction {
                            message_id: mid.clone(),
                            emoji: em.clone(),
                        },
                        window,
                        cx,
                    );
                })
                .child(render_unicode_emoji(*emoji, 16.0)),
        );
    }

    let mid_more = msg_id.to_string();
    let cb_more = Rc::clone(&on_action);
    pop = pop.child(
        action_svg_btn(
            SharedString::from(format!("qreact-pop-more-{msg_id}")),
            "icons/plus.svg",
            None,
            false,
        )
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            (cb_more)(MessageAction::OpenReactionPicker(mid_more.clone()), window, cx);
        }),
    );

    pop
}

fn build_inline_edit_box(
    msg_id: &str,
    edit: InlineEditProps,
    on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> impl IntoElement {
    let input_for_save = edit.input.clone();
    let msg_id_save = msg_id.to_string();
    let on_cancel = Rc::clone(&on_action);
    let on_save = Rc::clone(&on_action);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(edit.input)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child("Esc para cancelar • Enter para salvar"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("inline-edit-cancel-{msg_id}")))
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(rgb(crate::theme::active_palette().bg_hover))
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_active)))
                                .text_xs()
                                .text_color(rgb(crate::theme::active_palette().text_secondary))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    (on_cancel)(MessageAction::CancelInlineEdit, window, cx);
                                })
                                .child("Cancelar"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("inline-edit-save-{msg_id}")))
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(rgb(crate::theme::active_palette().brand))
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    let content = input_for_save.read(cx).content();
                                    (on_save)(
                                        MessageAction::SaveInlineEdit {
                                            message_id: msg_id_save.clone(),
                                            content,
                                        },
                                        window,
                                        cx,
                                    );
                                })
                                .child("Salvar"),
                        ),
                ),
        )
}

fn action_svg_btn(
    id: impl Into<ElementId>,
    icon_path: &'static str,
    color_override: Option<u32>,
    danger: bool,
) -> gpui::Stateful<gpui::Div> {
    let icon_color = rgb(color_override.unwrap_or(if danger { DND_RED } else { crate::theme::active_palette().text_secondary }));
    div()
        .id(id)
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
        .cursor_pointer()
        .child(svg_icon(icon_path, 14.0, icon_color))
}

fn render_file_pill(
    filename: &str,
    size: u64,
    click_action: MessageAction,
    id_str: String,
    on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> AnyElement {
    let pid: ElementId = SharedString::from(id_str).into();
    let label = if filename.trim().is_empty() {
        "Anexo".to_string()
    } else {
        filename.to_string()
    };
    let size_str = format_bytes(size);

    div()
        .id(pid)
        .w(px(300.0))
        .max_w_full()
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(rgb(crate::theme::active_palette().bg_darker))
        .border_1()
        .border_color(rgba(crate::theme::active_palette().border_subtle))
        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_elevated)))
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            (on_action)(click_action.clone(), window, cx);
        })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(svg_icon("icons/paperclip.svg", 14.0, rgb(crate::theme::active_palette().text_muted)))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .truncate()
                        .child(label),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .when(!size_str.is_empty(), |el| {
                    el.child(div().text_xs().text_color(rgb(crate::theme::active_palette().text_muted)).child(size_str))
                })
                .child(svg_icon("icons/external-link.svg", 12.0, rgb(crate::theme::active_palette().text_muted))),
        )
        .into_any_element()
}

fn render_video_card(
    preview_key: &str,
    filename: &str,
    size: u64,
    click_action: MessageAction,
    id_str: String,
    on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> AnyElement {
    let vid: ElementId = SharedString::from(id_str).into();
    let label = if filename.trim().is_empty() {
        "Vídeo".to_string()
    } else {
        filename.to_string()
    };
    let size_str = format_bytes(size);
    let preview_state = get_video_preview_state(preview_key);

    let (preview_area, footer_width) = match preview_state {
        Some(VideoPreviewState::Ready {
            thumb_path,
            width,
            height,
        }) => {
            let (fw, fh) = fit_image_size(width as f32, height as f32, 360.0, 300.0);
            let card_w = fw.max(180.0);
            let area = div()
                .w(px(card_w))
                .h(px(fh))
                .bg(rgba(0x00000066))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(gpui::ImageSource::from(thumb_path))
                        .w(px(fw))
                        .h(px(fh))
                        .object_fit(ObjectFit::Contain),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(46.0))
                                .rounded_full()
                                .bg(rgba(0x000000aa))
                                .border_1()
                                .border_color(rgba(0xffffff33))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(svg_icon("icons/video.svg", 20.0, rgb(crate::theme::active_palette().text_primary))),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.0))
                        .left(px(8.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(rgba(0x00000099))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .child("VÍDEO"),
                );
            (area, card_w)
        }
        other => {
            let is_loading = matches!(other, Some(VideoPreviewState::Loading));
            let area = div()
                .h(px(130.0))
                .w(px(340.0))
                .max_w_full()
                .bg(rgba(0x00000044))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(42.0))
                        .rounded_full()
                        .bg(rgba(0x5865f2cc))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(svg_icon("icons/video.svg", 20.0, rgb(crate::theme::active_palette().text_primary))),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.0))
                        .left(px(8.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(rgba(0x00000088))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .child("VÍDEO"),
                )
                .when(is_loading, |el| {
                    el.child(
                        div()
                            .absolute()
                            .bottom(px(8.0))
                            .right(px(8.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(rgba(0x00000088))
                            .text_size(px(10.0))
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .child("Carregando preview..."),
                    )
                });
            (area, 340.0)
        }
    };

    div()
        .id(vid)
        .w(px(footer_width))
        .max_w_full()
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(rgb(crate::theme::active_palette().bg_darker))
        .border_1()
        .border_color(rgba(crate::theme::active_palette().border_subtle))
        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_elevated)))
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            (on_action)(click_action.clone(), window, cx);
        })
        .flex()
        .flex_col()
        .child(preview_area)
        .child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .when(!size_str.is_empty(), |el| {
                            el.child(div().text_xs().text_color(rgb(crate::theme::active_palette().text_muted)).child(size_str))
                        })
                        .child(svg_icon("icons/external-link.svg", 12.0, rgb(crate::theme::active_palette().text_muted))),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_paragraph_segments(
    segments: Vec<InlineSegment>,
    msg_id: &str,
    block_idx: usize,
    base_url: &str,
    custom_emojis: &HashMap<String, String>,
    mention_ctx: &MessageMentionContext,
    revealed_spoilers: &HashSet<usize>,
    censor_usernames: bool,
    favorite_gif_urls: &HashSet<String>,
    autoplay_gifs: bool,
    is_jumboji: bool,
    voice_players: &[(String, Entity<VoiceNotePlayerView>)],
    video_players: &[(String, Entity<VideoPlayerView>)],
    text_selection: &Rc<RefCell<MessageTextSelection>>,
    on_action: &Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut inline_items: Vec<AnyElement> = Vec::new();
    let mut text_run: Vec<InlineSegment> = Vec::new();
    let mut run_counter = 0usize;

    let flush_text_run = |run: &mut Vec<InlineSegment>,
                          out: &mut Vec<AnyElement>,
                          counter: &mut usize| {
        if run.is_empty() {
            return;
        }
        let segs = std::mem::take(run);
        let id_str = format!("msg-txt-{msg_id}-{block_idx}-{counter}");
        *counter += 1;
        out.push(build_styled_text_element(
            segs,
            id_str,
            msg_id,
            mention_ctx,
            revealed_spoilers,
            censor_usernames,
            is_jumboji,
            text_selection,
            on_action,
        ));
    };

    let flush_inline_row = |items: &mut Vec<AnyElement>, out: &mut Vec<AnyElement>| {
        if items.is_empty() {
            return;
        }
        let taken = std::mem::take(items);
        if taken.len() == 1 && !is_jumboji {
            out.push(taken.into_iter().next().unwrap());
        } else {
            let mut row = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(if is_jumboji { 4.0 } else { 2.0 }));
            for item in taken {
                row = row.child(item);
            }
            out.push(row.into_any_element());
        }
    };

    for (seg_idx, seg) in segments.into_iter().enumerate() {
        match seg {
            InlineSegment::CustomEmoji { name, url } => {
                let resolved_url = url
                    .as_deref()
                    .map(|u| resolve_media_url(base_url, u))
                    .or_else(|| custom_emojis.get(&name.to_ascii_lowercase()).cloned());

                if let Some(emoji_url) = resolved_url {
                    flush_text_run(&mut text_run, &mut inline_items, &mut run_counter);
                    let emoji_px = if is_jumboji { 44.0 } else { 22.0 };
                    inline_items.push(
                        img(emoji_url)
                            .size(px(emoji_px))
                            .object_fit(ObjectFit::Contain)
                            .into_any_element(),
                    );
                } else {
                    text_run.push(InlineSegment::CustomEmoji { name, url: None });
                }
            }
            InlineSegment::InlineAttachmentUrl(raw_url) => {
                flush_text_run(&mut text_run, &mut inline_items, &mut run_counter);
                flush_inline_row(&mut inline_items, &mut rows);

                let resolved = resolve_media_url(base_url, &raw_url);
                match classify_gif_or_video_url(&raw_url) {
                    Some(MediaUrlKind::DirectGif) => {
                        let is_fav = favorite_gif_urls.contains(&resolved)
                            || favorite_gif_urls.contains(&raw_url);
                        rows.push(render_gif_card_with_star(
                            resolved,
                            None,
                            None,
                            is_fav,
                            autoplay_gifs,
                            format!("inline-gif-{msg_id}-{block_idx}-{seg_idx}"),
                            Rc::clone(on_action),
                            window,
                            cx,
                        ));
                    }
                    Some(MediaUrlKind::DirectImage) => {
                        let click_url = resolved.clone();
                        let (img_source, img_dims) =
                            image_source_with_dimensions_for_url(&resolved);
                        let cb = Rc::clone(on_action);
                        let img_id: ElementId =
                            SharedString::from(format!("inline-img-{msg_id}-{block_idx}-{seg_idx}"))
                                .into();
                        rows.push(
                            div()
                                .mt(px(2.0))
                                .flex()
                                .items_start()
                                .child(
                                    div()
                                        .id(img_id)
                                        .max_w_full()
                                        .rounded(px(8.0))
                                        .overflow_hidden()
                                        .bg(rgb(crate::theme::active_palette().bg_darker))
                                        .border_1()
                                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            (cb)(
                                                MessageAction::OpenLightbox(click_url.clone()),
                                                window,
                                                cx,
                                            );
                                        })
                                        .child(ChatAnimatedImg::new(
                                            format!("inline-anim-{msg_id}-{block_idx}-{seg_idx}"),
                                            img_source,
                                            img_dims,
                                            360.0,
                                            300.0,
                                            autoplay_gifs,
                                        )),
                                )
                                .into_any_element(),
                        );
                    }
                    Some(MediaUrlKind::DirectVideo) => {
                        if let Some((_, player_entity)) = video_players
                            .iter()
                            .find(|(u, _)| u == &raw_url || u == &resolved)
                        {
                            rows.push(
                                div()
                                    .mt(px(2.0))
                                    .flex()
                                    .items_start()
                                    .child(player_entity.clone())
                                    .into_any_element(),
                            );
                        } else {
                            let name = extract_attachment_filename(&raw_url, "Vídeo");
                            let preview_key = resolved.clone();
                            rows.push(
                                div()
                                    .mt(px(2.0))
                                    .flex()
                                    .items_start()
                                    .child(render_video_card(
                                        &preview_key,
                                        &name,
                                        0,
                                        MessageAction::OpenUrl(resolved),
                                        format!("inline-vid-{msg_id}-{block_idx}-{seg_idx}"),
                                        Rc::clone(on_action),
                                    ))
                                    .into_any_element(),
                            );
                        }
                    }
                    Some(MediaUrlKind::DirectAudio) => {
                        if let Some((_, player_entity)) = voice_players
                            .iter()
                            .find(|(u, _)| u == &raw_url || u == &resolved)
                        {
                            rows.push(player_entity.clone().into_any_element());
                        } else {
                            let name = extract_attachment_filename(&raw_url, "Áudio");
                            rows.push(render_file_pill(
                                &name,
                                0,
                                MessageAction::OpenUrl(resolved),
                                format!("inline-aud-{msg_id}-{block_idx}-{seg_idx}"),
                                Rc::clone(on_action),
                            ));
                        }
                    }
                    _ => {
                        let name = extract_attachment_filename(&raw_url, "Anexo");
                        rows.push(render_file_pill(
                            &name,
                            0,
                            MessageAction::OpenUrl(resolved),
                            format!("inline-att-{msg_id}-{block_idx}-{seg_idx}"),
                            Rc::clone(on_action),
                        ));
                    }
                }
            }
            InlineSegment::Text {
                text,
                bold,
                italic,
                strikethrough,
                code,
            } if !code => {
                let parts = split_text_and_emojis(&text);
                if parts.len() == 1 && !parts[0].0 {
                    text_run.push(InlineSegment::Text {
                        text,
                        bold,
                        italic,
                        strikethrough,
                        code,
                    });
                } else {
                    let emoji_px = if is_jumboji { 38.0 } else { 18.0 };
                    for (is_emoji, chunk) in parts {
                        if is_emoji {
                            flush_text_run(&mut text_run, &mut inline_items, &mut run_counter);
                            inline_items.push(render_unicode_emoji(chunk, emoji_px));
                        } else if !chunk.is_empty() && !(is_jumboji && chunk.trim().is_empty()) {
                            text_run.push(InlineSegment::Text {
                                text: chunk.to_string(),
                                bold,
                                italic,
                                strikethrough,
                                code,
                            });
                        }
                    }
                }
            }
            other => {
                text_run.push(other);
            }
        }
    }

    flush_text_run(&mut text_run, &mut inline_items, &mut run_counter);
    flush_inline_row(&mut inline_items, &mut rows);

    if rows.len() == 1 {
        rows.into_iter().next().unwrap()
    } else {
        let mut col = div().w_full().min_w_0().flex().flex_col().gap(px(4.0));
        for r in rows {
            col = col.child(r);
        }
        col.into_any_element()
    }
}

#[derive(Clone)]
enum InlineClickTarget {
    OpenUrl(String),
    ToggleSpoiler(usize),
    OpenProfile(User),
    NavigateChannel(String),
}

fn word_bounds_at(text: &str, byte_idx: usize) -> Range<usize> {
    let idx = byte_idx.min(text.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut start = idx;
    for (pos, ch) in text[..idx].char_indices().rev() {
        if is_word(ch) {
            start = pos;
        } else {
            break;
        }
    }
    let mut end = idx;
    for (rel, ch) in text[idx..].char_indices() {
        if is_word(ch) {
            end = idx + rel + ch.len_utf8();
        } else {
            break;
        }
    }
    start..end
}

fn merge_selection_highlight(
    mut highlights: Vec<(Range<usize>, HighlightStyle)>,
    sel: Range<usize>,
    sel_bg: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if sel.start >= sel.end {
        return highlights;
    }
    highlights.sort_by_key(|(r, _)| r.start);
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::with_capacity(highlights.len() + 2);
    let mut cursor = sel.start;

    for (r, style) in highlights {
        if r.end <= sel.start || r.start >= sel.end {
            if r.start >= sel.end && cursor < sel.end {
                out.push((
                    cursor..sel.end,
                    HighlightStyle {
                        background_color: Some(sel_bg),
                        ..Default::default()
                    },
                ));
                cursor = sel.end;
            }
            out.push((r, style));
            continue;
        }
        if r.start < sel.start {
            out.push((r.start..sel.start, style));
        }
        let ov_start = r.start.max(sel.start);
        let ov_end = r.end.min(sel.end);
        if cursor < ov_start {
            out.push((
                cursor..ov_start,
                HighlightStyle {
                    background_color: Some(sel_bg),
                    ..Default::default()
                },
            ));
        }
        if ov_start < ov_end {
            let mut merged = style;
            merged.background_color = Some(sel_bg);
            out.push((ov_start..ov_end, merged));
            cursor = ov_end;
        }
        if r.end > sel.end {
            out.push((sel.end..r.end, style));
        }
    }

    if cursor < sel.end {
        out.push((
            cursor..sel.end,
            HighlightStyle {
                background_color: Some(sel_bg),
                ..Default::default()
            },
        ));
    }

    out.sort_by_key(|(r, _)| r.start);
    out
}

#[allow(clippy::too_many_arguments)]
fn build_styled_text_element(
    segments: Vec<InlineSegment>,
    id_str: String,
    msg_id: &str,
    mention_ctx: &MessageMentionContext,
    revealed_spoilers: &HashSet<usize>,
    censor_usernames: bool,
    is_jumboji: bool,
    text_selection: &Rc<RefCell<MessageTextSelection>>,
    on_action: &Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> AnyElement {
    let code_style = HighlightStyle {
        color: Some(Hsla::from(rgb(0xe5e7eb))),
        background_color: Some(Hsla::from(rgb(0x0d1016))),
        font_style: Some(FontStyle::Normal),
        ..Default::default()
    };
    let link_hsla = Hsla::from(rgb(0x60a5fa));
    let url_style = HighlightStyle {
        color: Some(link_hsla),
        underline: Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(link_hsla),
            wavy: false,
        }),
        ..Default::default()
    };
    let spoiler_hidden_style = HighlightStyle {
        color: Some(Hsla::transparent_black()),
        background_color: Some(Hsla::from(rgb(0x14171f))),
        ..Default::default()
    };
    let spoiler_revealed_style = HighlightStyle {
        color: Some(Hsla::from(rgb(crate::theme::active_palette().text_primary))),
        background_color: Some(Hsla::from(rgba(0xffffff1a))),
        ..Default::default()
    };

    let mut text_buf = String::new();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut click_targets: Vec<(Range<usize>, InlineClickTarget)> = Vec::new();

    for seg in segments {
        match seg {
            InlineSegment::Text {
                text,
                bold,
                italic,
                strikethrough,
                code,
            } => {
                let start = text_buf.len();
                text_buf.push_str(&text);
                let end = text_buf.len();
                if end > start && (bold || italic || strikethrough || code) {
                    if code {
                        highlights.push((start..end, code_style));
                    } else {
                        let style = HighlightStyle {
                            color: strikethrough.then_some(Hsla::from(rgb(crate::theme::active_palette().text_muted))),
                            font_weight: bold.then_some(FontWeight::BOLD),
                            font_style: italic.then_some(FontStyle::Italic),
                            strikethrough: strikethrough.then_some(StrikethroughStyle {
                                thickness: px(1.0),
                                color: Some(Hsla::from(rgb(crate::theme::active_palette().text_muted))),
                            }),
                            ..Default::default()
                        };
                        highlights.push((start..end, style));
                    }
                }
            }
            InlineSegment::Link { label, url } => {
                let start = text_buf.len();
                text_buf.push_str(&label);
                let end = text_buf.len();
                if end > start {
                    highlights.push((start..end, url_style));
                    click_targets.push((start..end, InlineClickTarget::OpenUrl(url)));
                }
            }
            InlineSegment::Spoiler { id, text } => {
                let start = text_buf.len();
                text_buf.push_str(&text);
                let end = text_buf.len();
                if end > start {
                    let style = if revealed_spoilers.contains(&id) {
                        spoiler_revealed_style
                    } else {
                        spoiler_hidden_style
                    };
                    highlights.push((start..end, style));
                    click_targets.push((start..end, InlineClickTarget::ToggleSpoiler(id)));
                }
            }
            InlineSegment::Mention(kind) => {
                let (formatted, fg_hex, bg_rgba, click_target) = match kind {
                    MentionKind::Everyone => (
                        "@everyone".to_string(),
                        0xfbbf24u32,
                        0xf59e0b2eu32,
                        None,
                    ),
                    MentionKind::Here => (
                        "@here".to_string(),
                        0xfbbf24u32,
                        0xf59e0b2eu32,
                        None,
                    ),
                    MentionKind::User(u) => {
                        let key = u.to_ascii_lowercase();
                        if let Some(info) = mention_ctx.users_by_key.get(&key) {
                            let name = if censor_usernames {
                                censor_username(&info.display_name)
                            } else {
                                info.display_name.clone()
                            };
                            let fg = info.role_color.unwrap_or(0xa5b4fc);
                            let bg = (fg << 8) | 0x2e;
                            (
                                format!("@{name}"),
                                fg,
                                bg,
                                Some(InlineClickTarget::OpenProfile(info.user.clone())),
                            )
                        } else {
                            let name = if censor_usernames {
                                censor_username(&u)
                            } else {
                                u
                            };
                            (format!("@{name}"), 0xa5b4fc, 0x5865f238, None)
                        }
                    }
                    MentionKind::Role(r) => {
                        let key = r.to_ascii_lowercase();
                        if let Some(info) = mention_ctx.roles_by_key.get(&key) {
                            let fg = info.color.unwrap_or(0xa5b4fc);
                            let bg = (fg << 8) | 0x2e;
                            (format!("@{}", info.name), fg, bg, None)
                        } else {
                            (format!("@{r}"), 0xa5b4fc, 0x5865f238, None)
                        }
                    }
                    MentionKind::Channel(c) => {
                        let key = c.to_ascii_lowercase();
                        if let Some(info) = mention_ctx.channels_by_key.get(&key) {
                            let label = if info.is_voice {
                                format!("🔊 {}", info.name)
                            } else {
                                format!("#{}", info.name)
                            };
                            (
                                label,
                                0x93c5fd,
                                0x3b82f629,
                                Some(InlineClickTarget::NavigateChannel(info.id.clone())),
                            )
                        } else {
                            (format!("#{c}"), 0x93c5fd, 0x3b82f629, None)
                        }
                    }
                };
                let start = text_buf.len();
                text_buf.push_str(&formatted);
                let end = text_buf.len();
                if end > start {
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(Hsla::from(rgb(fg_hex))),
                            background_color: Some(Hsla::from(rgba(bg_rgba))),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    ));
                    if let Some(target) = click_target {
                        click_targets.push((start..end, target));
                    }
                }
            }
            InlineSegment::CustomEmoji { name, .. } => {
                text_buf.push(':');
                text_buf.push_str(&name);
                text_buf.push(':');
            }
            InlineSegment::InlineAttachmentUrl(url) => {
                text_buf.push_str(&url);
            }
        }
    }

    let sel_range = text_selection.borrow().selected_range(&id_str);
    let final_highlights = if let Some(sr) = sel_range {
        merge_selection_highlight(highlights, sr, Hsla::from(rgba(0x5865f270)))
    } else {
        highlights
    };

    let styled = if final_highlights.is_empty() {
        StyledText::new(text_buf.clone())
    } else {
        StyledText::new(text_buf.clone()).with_highlights(final_highlights)
    };
    let layout = styled.layout().clone();

    let sel_down = Rc::clone(text_selection);
    let sel_move = Rc::clone(text_selection);
    let sel_up = Rc::clone(text_selection);
    let layout_down = layout.clone();
    let layout_move = layout;
    let id_down = id_str.clone();
    let id_move = id_str.clone();
    let text_down = text_buf.clone();
    let cb_down = Rc::clone(on_action);
    let cb_move = Rc::clone(on_action);

    let mut container = if is_jumboji {
        div()
            .text_size(px(36.0))
            .line_height(px(44.0))
            .font_family(emoji_font_family())
            .text_color(rgb(crate::theme::active_palette().text_primary))
    } else {
        div()
            .min_w_0()
            .text_sm()
            .line_height(px(19.0))
            .text_color(rgb(crate::theme::active_palette().text_primary))
    }
    .cursor_text()
    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        let idx = layout_down
            .index_for_position(ev.position)
            .unwrap_or_else(|i| i)
            .min(text_down.len());
        {
            let mut s = sel_down.borrow_mut();
            s.text_id = id_down.clone();
            s.text = text_down.clone();
            if ev.click_count >= 3 {
                s.anchor = 0;
                s.head = text_down.len();
                s.dragging = false;
            } else if ev.click_count == 2 {
                let wb = word_bounds_at(&text_down, idx);
                s.anchor = wb.start;
                s.head = wb.end;
                s.dragging = false;
            } else {
                s.anchor = idx;
                s.head = idx;
                s.dragging = true;
            }
        }
        (cb_down)(MessageAction::TextSelectionChanged, window, cx);
    })
    .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
        let changed = {
            let mut s = sel_move.borrow_mut();
            if s.dragging && s.text_id == id_move {
                let idx = layout_move
                    .index_for_position(ev.position)
                    .unwrap_or_else(|i| i)
                    .min(s.text.len());
                if s.head != idx {
                    s.head = idx;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if changed {
            (cb_move)(MessageAction::TextSelectionChanged, window, cx);
        }
    })
    .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, _| {
        sel_up.borrow_mut().dragging = false;
    });

    if click_targets.is_empty() {
        container = container.child(styled);
    } else {
        let (ranges, targets): (Vec<Range<usize>>, Vec<InlineClickTarget>) =
            click_targets.into_iter().unzip();
        let text_id: ElementId = SharedString::from(id_str).into();
        let cb = Rc::clone(on_action);
        let msg_id_owned = msg_id.to_string();
        container = container.child(InteractiveText::new(text_id, styled).on_click(
            ranges,
            move |range_ix, window, cx| {
                if let Some(target) = targets.get(range_ix) {
                    let action = match target {
                        InlineClickTarget::OpenUrl(url) => MessageAction::OpenUrl(url.clone()),
                        InlineClickTarget::ToggleSpoiler(spoiler_id) => {
                            MessageAction::ToggleSpoiler {
                                message_id: msg_id_owned.clone(),
                                spoiler_id: *spoiler_id,
                            }
                        }
                        InlineClickTarget::OpenProfile(user) => {
                            MessageAction::OpenProfile(user.clone())
                        }
                        InlineClickTarget::NavigateChannel(channel_id) => {
                            MessageAction::NavigateChannel(channel_id.clone())
                        }
                    };
                    (cb)(action, window, cx);
                }
            },
        ));
    }

    container.into_any_element()
}

pub(crate) fn extract_attachment_filename(raw_url: &str, fallback: &str) -> String {
    if let Some((_, query)) = raw_url.split_once('?') {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "name" && !v.trim().is_empty() {
                    return v.replace("%20", " ");
                }
            }
        }
    }
    let clean = raw_url.split('?').next().unwrap_or(raw_url);
    if let Some(last) = clean.rsplit('/').next() {
        if !last.trim().is_empty() {
            return last.to_string();
        }
    }
    fallback.to_string()
}

/// Computes display `(width, height)` preserving the image's aspect ratio
/// without upscaling past its intrinsic size and without exceeding `(max_w, max_h)`.
pub(crate) fn fit_image_size(img_w: f32, img_h: f32, max_w: f32, max_h: f32) -> (f32, f32) {
    if img_w <= 0.0 || img_h <= 0.0 || max_w <= 0.0 || max_h <= 0.0 {
        return (max_w.max(1.0), max_h.max(1.0));
    }
    let scale = (max_w / img_w).min(max_h / img_h).min(1.0);
    (
        (img_w * scale).round().max(1.0),
        (img_h * scale).round().max(1.0),
    )
}

/// Builds a GPUI `img` element sized to its intrinsic aspect ratio within `(max_w, max_h)`.
/// Uses `known_dims` (for decoded `data:` images) or queries GPUI's `ImgResourceLoader` cache.
fn fitted_img(
    source: gpui::ImageSource,
    known_dims: Option<(u32, u32)>,
    max_w: f32,
    max_h: f32,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Img {
    let dims = known_dims.or_else(|| match &source {
        gpui::ImageSource::Resource(resource) => window
            .use_asset::<gpui::ImgResourceLoader>(resource, cx)
            .and_then(|res| res.ok())
            .map(|render_img| {
                let sz = render_img.size(0);
                (u32::from(sz.width), u32::from(sz.height))
            }),
        gpui::ImageSource::Render(render_img) => {
            let sz = render_img.size(0);
            Some((u32::from(sz.width), u32::from(sz.height)))
        }
        _ => None,
    });

    if let Some((w, h)) = dims {
        let (fw, fh) = fit_image_size(w as f32, h as f32, max_w, max_h);
        img(source)
            .w(px(fw))
            .h(px(fh))
            .object_fit(ObjectFit::Contain)
    } else {
        img(source)
            .max_w(px(max_w))
            .max_h(px(max_h))
            .object_fit(ObjectFit::Contain)
    }
}

/// Chat-only animated image element.
/// Advances GIF/WebP frames and schedules redraws ONLY inside `paint`, so off-screen
/// messages (even under `ListState::measure_all`) and views outside ChatView never animate.
struct ChatAnimatedImg {
    id: ElementId,
    source: gpui::ImageSource,
    known_dims: Option<(u32, u32)>,
    max_w: f32,
    max_h: f32,
    autoplay: bool,
}

#[derive(Default)]
struct ChatAnimatedImgState {
    frame_index: usize,
    last_frame_time: Option<std::time::Instant>,
    was_animating: bool,
    decoded_data: Option<Arc<gpui::RenderImage>>,
}

impl ChatAnimatedImg {
    fn new(
        id: String,
        source: gpui::ImageSource,
        known_dims: Option<(u32, u32)>,
        max_w: f32,
        max_h: f32,
        autoplay: bool,
    ) -> Self {
        Self {
            id: SharedString::from(id).into(),
            source,
            known_dims,
            max_w,
            max_h,
            autoplay,
        }
    }

    fn resolve_data(
        source: &gpui::ImageSource,
        state: Option<&mut ChatAnimatedImgState>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<gpui::RenderImage>> {
        match source {
            gpui::ImageSource::Resource(resource) => window
                .use_asset::<gpui::ImgResourceLoader>(resource, cx)
                .and_then(|res| res.ok()),
            gpui::ImageSource::Render(render_img) => Some(Arc::clone(render_img)),
            gpui::ImageSource::Image(img) => {
                if let Some(st) = state {
                    if let Some(existing) = &st.decoded_data {
                        return Some(Arc::clone(existing));
                    }
                    let decoded = img.to_image_data(cx.svg_renderer()).ok();
                    st.decoded_data = decoded.clone();
                    decoded
                } else {
                    img.to_image_data(cx.svg_renderer()).ok()
                }
            }
            _ => None,
        }
    }
}

impl IntoElement for ChatAnimatedImg {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ChatAnimatedImg {
    type RequestLayoutState = Option<Arc<gpui::RenderImage>>;
    type PrepaintState = Option<gpui::Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let data = window.with_optional_element_state(global_id, |state, window| {
            let mut st = state.map(|opt| opt.unwrap_or_else(ChatAnimatedImgState::default));
            let data = Self::resolve_data(&self.source, st.as_mut(), window, cx);
            (data, st)
        });

        let dims = self.known_dims.or_else(|| {
            data.as_ref().map(|render_img| {
                let sz = render_img.size(0);
                (u32::from(sz.width), u32::from(sz.height))
            })
        });

        let mut style = gpui::Style::default();
        if let Some((w, h)) = dims {
            let (fw, fh) = fit_image_size(w as f32, h as f32, self.max_w, self.max_h);
            style.size.width = px(fw).into();
            style.size.height = px(fh).into();
        } else {
            style.max_size.width = px(self.max_w).into();
            style.max_size.height = px(self.max_h).into();
        }

        let layout_id = window.request_layout(style, [], cx);
        (layout_id, data)
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        data: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        if data.is_some() {
            Some(window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal))
        } else {
            None
        }
    }

    fn paint(
        &mut self,
        global_id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        data: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let Some(render_img) = data.clone() else {
            return;
        };

        let frame_count = render_img.frame_count();
        let is_hovered = hitbox
            .as_ref()
            .is_some_and(|hb| hb.is_hovered(window));
        let should_animate = frame_count > 1 && (self.autoplay || is_hovered);

        let frame_index = window.with_optional_element_state(global_id, |state, window| {
            let mut st = state.map(|opt| opt.unwrap_or_else(ChatAnimatedImgState::default));
            let current_frame = if let Some(s) = st.as_mut() {
                if should_animate {
                    let now = std::time::Instant::now();
                    if !s.was_animating {
                        s.last_frame_time = Some(now);
                        s.was_animating = true;
                    } else if let Some(last) = s.last_frame_time {
                        let elapsed = now.saturating_duration_since(last);
                        let raw_delay = std::time::Duration::from(render_img.delay(s.frame_index));
                        let delay = raw_delay.max(std::time::Duration::from_millis(20));
                        if elapsed >= delay {
                            s.frame_index = (s.frame_index + 1) % frame_count;
                            s.last_frame_time = Some(now);
                        }
                    } else {
                        s.last_frame_time = Some(now);
                    }
                    window.request_animation_frame();
                    s.frame_index % frame_count
                } else {
                    s.frame_index = 0;
                    s.last_frame_time = None;
                    s.was_animating = false;
                    0
                }
            } else {
                0
            };
            (current_frame, st)
        });

        let img_bounds = gpui::ObjectFit::Contain.get_bounds(bounds, render_img.size(frame_index));
        let _ = window.paint_image(
            img_bounds,
            gpui::Corners::default(),
            render_img,
            frame_index,
            false,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_gif_card_with_star(
    gif_url: String,
    preview_url: Option<String>,
    title: Option<String>,
    is_favorite: bool,
    autoplay_gifs: bool,
    id_str: String,
    on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    let container_id: ElementId = SharedString::from(format!("{id_str}-box")).into();
    let star_id: ElementId = SharedString::from(format!("{id_str}-star")).into();
    let click_url = gif_url.clone();
    let star_gif_url = gif_url.clone();
    let (gif_source, gif_dims) = image_source_with_dimensions_for_url(&gif_url);
    let cb_img = Rc::clone(&on_action);
    let cb_star = Rc::clone(&on_action);

    div()
        .mt(px(2.0))
        .flex()
        .items_start()
        .child(
            div()
                .id(container_id)
                .relative()
                .max_w_full()
                .rounded(px(8.0))
                .overflow_hidden()
                .bg(rgb(crate::theme::active_palette().bg_darker))
                .border_1()
                .border_color(rgba(crate::theme::active_palette().border_subtle))
                .hover(|s| s)
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    (cb_img)(
                        MessageAction::OpenLightbox(click_url.clone()),
                        window,
                        cx,
                    );
                })
                .child(ChatAnimatedImg::new(
                    format!("{id_str}-anim"),
                    gif_source,
                    gif_dims,
                    360.0,
                    300.0,
                    autoplay_gifs,
                ))
                .when(!autoplay_gifs, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(6.0))
                            .left(px(6.0))
                            .px(px(5.0))
                            .py(px(1.5))
                            .rounded(px(4.0))
                            .bg(rgba(0x111214cc))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .child("GIF"),
                    )
                })
                .child(
                    div()
                        .id(star_id)
                        .absolute()
                        .top(px(6.0))
                        .right(px(6.0))
                        .size(px(26.0))
                        .rounded(px(6.0))
                        .bg(rgba(0x00000099))
                        .hover(|s| s.bg(rgba(0x000000cc)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            (cb_star)(
                                MessageAction::ToggleFavoriteGif {
                                    gif_url: star_gif_url.clone(),
                                    preview_url: preview_url.clone(),
                                    title: title.clone(),
                                },
                                window,
                                cx,
                            );
                        })
                        .child(svg_icon(
                            "icons/star.svg",
                            14.0,
                            rgb(if is_favorite { 0xfacc15 } else { crate::theme::active_palette().text_muted }),
                        )),
                ),
        )
        .into_any_element()
}

fn render_embed_card(
    embed: &MessageEmbed,
    msg_id: &str,
    e_idx: usize,
    base_url: &str,
    on_action: &Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let accent_color = embed
        .color
        .as_deref()
        .and_then(parse_hex_color)
        .unwrap_or(crate::theme::active_palette().brand);

    let mut card = div()
        .w_full()
        .max_w(px(480.0))
        .min_w(px(240.0))
        .flex_shrink_0()
        .overflow_hidden()
        .pl(px(12.0))
        .pr(px(14.0))
        .py(px(10.0))
        .rounded(px(8.0))
        .bg(rgb(crate::theme::active_palette().bg_darker))
        .border_l(px(4.0))
        .border_color(rgb(accent_color))
        .flex()
        .flex_col()
        .gap(px(8.0));

    // Author row
    if let Some(ref author) = embed.author {
        let mut author_row = div().flex().items_center().gap(px(6.0));
        if let Some(ref icon_url) = author.icon_url {
            if is_safe_http_url(icon_url) {
                author_row = author_row.child(
                    img(resolve_media_url(base_url, icon_url))
                        .size(px(18.0))
                        .rounded_full()
                        .object_fit(ObjectFit::Cover),
                );
            }
        }
        if let Some(ref url) = author.url.as_deref().filter(|u| is_safe_http_url(u)) {
            let url_owned = (*url).to_string();
            let cb = Rc::clone(on_action);
            let aid: ElementId = SharedString::from(format!("emb-auth-{msg_id}-{e_idx}")).into();
            author_row = author_row.child(
                div()
                    .id(aid)
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .hover(|s| s.underline())
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        (cb)(MessageAction::OpenUrl(url_owned.clone()), window, cx);
                    })
                    .child(author.name.clone()),
            );
        } else {
            author_row = author_row.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .child(author.name.clone()),
            );
        }
        card = card.child(author_row);
    }

    // Main content + optional right-side thumbnail
    let mut left_col = div().flex_1().min_w_0().flex().flex_col().gap(px(6.0));
    if let Some(ref title) = embed.title {
        if let Some(url) = embed.url.as_deref().filter(|u| is_safe_http_url(u)) {
            let url_owned = url.to_string();
            let cb = Rc::clone(on_action);
            let tid: ElementId = SharedString::from(format!("emb-title-{msg_id}-{e_idx}")).into();
            left_col = left_col.child(
                div()
                    .id(tid)
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0x93c5fd))
                    .hover(|s| s.underline())
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        (cb)(MessageAction::OpenUrl(url_owned.clone()), window, cx);
                    })
                    .child(title.clone()),
            );
        } else {
            left_col = left_col.child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .child(title.clone()),
            );
        }
    }

    if let Some(ref desc) = embed.description {
        left_col = left_col.child(
            div()
                .text_xs()
                .text_color(rgb(crate::theme::active_palette().text_secondary))
                .child(desc.clone()),
        );
    }

    if let Some(ref fields) = embed.fields {
        if !fields.is_empty() {
            let mut field_rows: Vec<AnyElement> = Vec::new();
            let mut inline_row: Vec<AnyElement> = Vec::new();
            let flush_inline_fields =
                |row_items: &mut Vec<AnyElement>, rows: &mut Vec<AnyElement>| {
                    if row_items.is_empty() {
                        return;
                    }
                    let taken = std::mem::take(row_items);
                    let mut r = div().w_full().flex().gap(px(10.0));
                    for item in taken {
                        r = r.child(item);
                    }
                    rows.push(r.into_any_element());
                };

            for field in fields {
                let field_el = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .child(field.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                            .child(field.value.clone()),
                    )
                    .into_any_element();

                if field.inline.unwrap_or(false) {
                    inline_row.push(field_el);
                    if inline_row.len() >= 2 {
                        flush_inline_fields(&mut inline_row, &mut field_rows);
                    }
                } else {
                    flush_inline_fields(&mut inline_row, &mut field_rows);
                    field_rows.push(field_el);
                }
            }
            flush_inline_fields(&mut inline_row, &mut field_rows);
            let mut fields_col = div().pt(px(2.0)).flex().flex_col().gap(px(6.0));
            for r in field_rows {
                fields_col = fields_col.child(r);
            }
            left_col = left_col.child(fields_col);
        }
    }

    let mut main_row = div()
        .w_full()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(12.0))
        .child(left_col);

    if let Some(ref thumb) = embed.thumbnail {
        if !thumb.url.trim().is_empty() {
            let thumb_url = resolve_media_url(base_url, &thumb.url);
            let click_url = thumb_url.clone();
            let cb = Rc::clone(on_action);
            let thumb_id: ElementId =
                SharedString::from(format!("emb-thumb-{msg_id}-{e_idx}")).into();
            main_row = main_row.child(
                div()
                    .id(thumb_id)
                    .max_w(px(80.0))
                    .max_h(px(80.0))
                    .size(px(80.0))
                    .flex_shrink_0()
                    .rounded(px(6.0))
                    .overflow_hidden()
                    .bg(rgba(0x00000044))
                    .border_1()
                    .border_color(rgba(crate::theme::active_palette().border_subtle))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        (cb)(
                            MessageAction::OpenLightbox(click_url.clone()),
                            window,
                            cx,
                        );
                    })
                    .child(
                        img(thumb_url)
                            .size(px(80.0))
                            .object_fit(ObjectFit::Cover),
                    ),
            );
        }
    }
    card = card.child(main_row);

    // Large image
    if let Some(ref media) = embed.image {
        if !media.url.trim().is_empty() {
            let img_url = resolve_media_url(base_url, &media.url);
            let click_url = img_url.clone();
            let cb = Rc::clone(on_action);
            let img_id: ElementId =
                SharedString::from(format!("emb-img-{msg_id}-{e_idx}")).into();
            card = card.child(
                div().w_full().flex().items_start().child(
                    div()
                        .id(img_id)
                        .max_w(px(400.0))
                        .max_h(px(300.0))
                        .flex_shrink_0()
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .bg(rgba(0x00000033))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            (cb)(
                                MessageAction::OpenLightbox(click_url.clone()),
                                window,
                                cx,
                            );
                        })
                        .child({
                            let (src, dims) = image_source_with_dimensions_for_url(&img_url);
                            fitted_img(src, dims, 400.0, 300.0, window, cx).rounded(px(6.0))
                        }),
                ),
            );
        }
    }

    // Footer + timestamp
    if embed.footer.is_some() || embed.timestamp.is_some() {
        let mut footer_row = div()
            .pt(px(4.0))
            .border_t_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(11.0))
            .text_color(rgb(crate::theme::active_palette().text_muted));
        if let Some(ref footer) = embed.footer {
            if let Some(ref icon_url) = footer.icon_url {
                if !icon_url.trim().is_empty() {
                    footer_row = footer_row.child(
                        img(resolve_media_url(base_url, icon_url))
                            .size(px(14.0))
                            .rounded_full()
                            .object_fit(ObjectFit::Cover),
                    );
                }
            }
            if !footer.text.is_empty() {
                footer_row = footer_row.child(footer.text.clone());
            }
        }
        if let Some(ref ts) = embed.timestamp {
            if embed.footer.as_ref().is_some_and(|f| !f.text.is_empty()) {
                footer_row = footer_row.child("•");
            }
            footer_row = footer_row.child(format_relative_timestamp(ts));
        }
        card = card.child(footer_row);
    }

    card.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_link_preview_card(
    preview: &LinkPreview,
    msg_id: &str,
    p_idx: usize,
    base_url: &str,
    favorite_gif_urls: &HashSet<String>,
    autoplay_gifs: bool,
    on_action: &Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let kind = classify_gif_or_video_url(&preview.url);
    match kind {
        Some(
            MediaUrlKind::SmartGifTenor | MediaUrlKind::SmartGifGiphy | MediaUrlKind::SmartGifKlipy,
        ) => {
            let media_raw = preview
                .image_url
                .as_deref()
                .or(preview.video_url.as_deref())
                .filter(|s| !s.trim().is_empty())?;
            let media_url = resolve_media_url(base_url, media_raw);
            let is_fav = favorite_gif_urls.contains(&media_url)
                || favorite_gif_urls.contains(media_raw)
                || favorite_gif_urls.contains(&preview.url);
            Some(render_gif_card_with_star(
                media_url.clone(),
                preview
                    .image_url
                    .as_deref()
                    .map(|u| resolve_media_url(base_url, u)),
                preview.title.clone(),
                is_fav,
                autoplay_gifs,
                format!("smart-gif-{msg_id}-{p_idx}"),
                Rc::clone(on_action),
                window,
                cx,
            ))
        }
        Some(MediaUrlKind::YouTube) => {
            let thumb_url = preview
                .image_url
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|u| resolve_media_url(base_url, u))
                .or_else(|| {
                    youtube_video_id(&preview.url)
                        .map(|id| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"))
                });
            let url_for_title = preview.url.clone();
            let url_for_thumb = preview.url.clone();
            let cb_title = Rc::clone(on_action);
            let cb_thumb = Rc::clone(on_action);
            let title_id: ElementId =
                SharedString::from(format!("yt-title-{msg_id}-{p_idx}")).into();
            let thumb_id: ElementId =
                SharedString::from(format!("yt-thumb-{msg_id}-{p_idx}")).into();

            let mut card = div()
                .w_full()
                .max_w(px(400.0))
                .flex_shrink_0()
                .overflow_hidden()
                .pl(px(10.0))
                .pr(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(rgb(crate::theme::active_palette().bg_darker))
                .border_l(px(4.0))
                .border_color(rgb(0xff0000))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child(
                            preview
                                .site_name
                                .clone()
                                .unwrap_or_else(|| "YouTube".to_string()),
                        ),
                );

            if let Some(ref title) = preview.title {
                card = card.child(
                    div()
                        .id(title_id)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0x60a5fa))
                        .hover(|s| s.underline())
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            (cb_title)(MessageAction::OpenUrl(url_for_title.clone()), window, cx);
                        })
                        .child(title.clone()),
                );
            }

            if let Some(t_url) = thumb_url {
                card = card.child(
                    div()
                        .id(thumb_id)
                        .relative()
                        .w_full()
                        .h(px(200.0))
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .bg(rgb(crate::theme::active_palette().bg_darkest))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            (cb_thumb)(MessageAction::OpenUrl(url_for_thumb.clone()), window, cx);
                        })
                        .child(
                            img(t_url)
                                .size_full()
                                .object_fit(ObjectFit::Cover),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba(0x00000033))
                                .child(
                                    div()
                                        .size(px(48.0))
                                        .rounded_full()
                                        .bg(rgba(0xff0000dd))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_base()
                                        .text_color(rgb(0xffffff))
                                        .child("▶"),
                                ),
                        ),
                );
            }

            Some(card.into_any_element())
        }
        _ => {
            if preview.title.is_none()
                && preview.description.is_none()
                && preview.image_url.is_none()
            {
                return None;
            }
            let accent = preview
                .theme_color
                .as_deref()
                .and_then(parse_hex_color)
                .unwrap_or(crate::theme::active_palette().brand);
            let mut card = div()
                .w_full()
                .max_w(px(420.0))
                .flex_shrink_0()
                .overflow_hidden()
                .pl(px(10.0))
                .pr(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(rgb(crate::theme::active_palette().bg_darker))
                .border_l(px(4.0))
                .border_color(rgb(accent))
                .flex()
                .flex_col()
                .gap(px(5.0));

            if let Some(ref site) = preview.site_name {
                if !site.trim().is_empty() {
                    card = card.child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .child(site.clone()),
                    );
                }
            }
            if let Some(ref title) = preview.title {
                let url_owned = preview.url.clone();
                let cb = Rc::clone(on_action);
                let tid: ElementId =
                    SharedString::from(format!("lp-title-{msg_id}-{p_idx}")).into();
                card = card.child(
                    div()
                        .id(tid)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0x60a5fa))
                        .hover(|s| s.underline())
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            (cb)(MessageAction::OpenUrl(url_owned.clone()), window, cx);
                        })
                        .child(title.clone()),
                );
            }
            if let Some(ref desc) = preview.description {
                if !desc.trim().is_empty() {
                    card = card.child(
                        div()
                            .text_xs()
                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                            .child(desc.clone()),
                    );
                }
            }
            if let Some(ref img_raw) = preview.image_url {
                if !img_raw.trim().is_empty() {
                    let img_url = resolve_media_url(base_url, img_raw);
                    let click_url = img_url.clone();
                    let cb = Rc::clone(on_action);
                    let iid: ElementId =
                        SharedString::from(format!("lp-img-{msg_id}-{p_idx}")).into();
                    card = card.child(
                        div().w_full().flex().items_start().child(
                            div()
                                .id(iid)
                                .max_w(px(380.0))
                                .max_h(px(220.0))
                                .flex_shrink_0()
                                .rounded(px(6.0))
                                .overflow_hidden()
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    (cb)(
                                        MessageAction::OpenLightbox(click_url.clone()),
                                        window,
                                        cx,
                                    );
                                })
                                .child({
                                    let (src, dims) =
                                        image_source_with_dimensions_for_url(&img_url);
                                    fitted_img(src, dims, 380.0, 220.0, window, cx)
                                        .rounded(px(6.0))
                                }),
                        ),
                    );
                }
            }
            Some(card.into_any_element())
        }
    }
}

fn is_self_mentioned(blocks: &[MessageBlock], ctx: &MessageMentionContext) -> bool {
    for block in blocks {
        let MessageBlock::Paragraph(segments) = block else {
            continue;
        };
        for seg in segments {
            let InlineSegment::Mention(kind) = seg else {
                continue;
            };
            match kind {
                MentionKind::Everyone | MentionKind::Here => return true,
                MentionKind::User(key) => {
                    let lower = key.to_ascii_lowercase();
                    if (!ctx.current_user_id.is_empty()
                        && key.eq_ignore_ascii_case(&ctx.current_user_id))
                        || (!ctx.current_username_lower.is_empty()
                            && lower == ctx.current_username_lower)
                        || ctx.current_display_name_lower.as_deref() == Some(lower.as_str())
                        || ctx
                            .users_by_key
                            .get(&lower)
                            .is_some_and(|u| u.user.id == ctx.current_user_id)
                    {
                        return true;
                    }
                }
                MentionKind::Role(key) => {
                    if ctx.current_user_role_keys.contains(&key.to_ascii_lowercase()) {
                        return true;
                    }
                }
                MentionKind::Channel(_) => {}
            }
        }
    }
    false
}

pub fn censor_username(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let prefix: String = trimmed.chars().take(3).collect();
    format!("{prefix}...")
}

pub fn youtube_video_id(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if let Some((_, rest)) = trimmed.split_once("youtu.be/") {
        let id = rest.split(['?', '&', '/', '#']).next()?;
        return (!id.is_empty()).then(|| id.to_string());
    }
    if let Some((_, rest)) = trimmed.split_once("/shorts/") {
        let id = rest.split(['?', '&', '/', '#']).next()?;
        return (!id.is_empty()).then(|| id.to_string());
    }
    if let Some((_, query)) = trimmed.split_once('?') {
        for pair in query.split('&') {
            if let Some(("v", val)) = pair.split_once('=') {
                let id = val.split('#').next().unwrap_or(val);
                if !id.is_empty() {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

fn is_safe_http_url(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in input.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn parse_hex_color(raw: &str) -> Option<u32> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() == 6 {
        u32::from_str_radix(hex, 16).ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::markdown::parse_message_blocks;

    #[test]
    fn censor_username_masks_after_three_chars() {
        assert_eq!(censor_username("Thiago"), "Thi...");
        assert_eq!(censor_username("Al"), "Al...");
        assert_eq!(censor_username(""), "");
    }

    #[test]
    fn youtube_video_id_extracts_watch_shorts_and_shortlinks() {
        assert_eq!(
            youtube_video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=10"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            youtube_video_id("https://youtu.be/abc123XYZ?si=foo"),
            Some("abc123XYZ".to_string())
        );
        assert_eq!(
            youtube_video_id("https://youtube.com/shorts/short99"),
            Some("short99".to_string())
        );
    }

    #[test]
    fn self_mention_detects_everyone_user_and_role() {
        let mut ctx = MessageMentionContext {
            current_user_id: "u1".into(),
            current_username_lower: "alice".into(),
            current_display_name_lower: Some("alice display".into()),
            ..Default::default()
        };
        ctx.current_user_role_keys.insert("r1".into());
        ctx.current_user_role_keys.insert("mods".into());

        assert!(is_self_mentioned(&parse_message_blocks("olá @everyone"), &ctx));
        assert!(is_self_mentioned(&parse_message_blocks("oi <@u1>"), &ctx));
        assert!(is_self_mentioned(&parse_message_blocks("oi @alice"), &ctx));
        assert!(is_self_mentioned(&parse_message_blocks("atenção <@&r1>"), &ctx));
        assert!(!is_self_mentioned(&parse_message_blocks("oi @bob <#c1>"), &ctx));
    }

    #[test]
    fn fit_image_size_preserves_aspect_ratio_within_limits_without_upscaling() {
        // Small image stays at intrinsic size
        assert_eq!(fit_image_size(120.0, 90.0, 360.0, 300.0), (120.0, 90.0));
        // Square image larger than max_h scales by max_h
        assert_eq!(fit_image_size(500.0, 500.0, 360.0, 300.0), (300.0, 300.0));
        // Wide landscape scales by max_w
        assert_eq!(fit_image_size(1920.0, 1080.0, 360.0, 300.0), (360.0, 203.0));
        // Tall portrait scales by max_h
        assert_eq!(fit_image_size(720.0, 1280.0, 360.0, 300.0), (169.0, 300.0));
    }
}
