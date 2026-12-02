use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, AnyElement, App, ElementId, Entity, FocusHandle, FontStyle,
    FontWeight, HighlightStyle, Hsla, InteractiveElement, InteractiveText, IntoElement,
    KeyDownEvent, MouseButton, ObjectFit, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, StrikethroughStyle, Styled, StyledImage, StyledText,
    UnderlineStyle, Window,
};
use zerovc_core::types::{Attachment, LinkPreview, Message, MessageEmbed, User};

use crate::theme::{
    avatar_circle, emoji_font_family, handle_text_input_key_with_clipboard, resolve_media_url,
    svg_icon, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE,
    BRAND, BRAND_HOVER, DND_RED, IDLE_YELLOW, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

use super::markdown::{
    classify_gif_or_video_url, is_jumboji_only, parse_message_blocks, InlineSegment, MediaUrlKind,
    MentionKind, MessageBlock,
};
pub use super::time::{format_relative_timestamp, format_timestamp};
use super::voice_note::VoiceNotePlayerView;

#[derive(Debug, Clone)]
pub enum MessageAction {
    Reply(Message),
    ToggleQuickReact(String),
    OpenReactionPicker(String),
    ToggleReaction { message_id: String, emoji: String },
    TogglePin(String),
    StartEdit(Message),
    UpdateInlineEditDraft(String),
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
    OpenContextMenu {
        message: Message,
        position: (f32, f32),
    },
}

#[derive(Clone)]
pub struct InlineEditProps {
    pub draft: String,
    pub focus_handle: FocusHandle,
    pub is_focused: bool,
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
    pub key_request_feedback: Option<String>,
    pub can_pin: bool,
    pub can_delete: bool,
    pub is_speaking: bool,
    pub grouped_with_prev: bool,
    pub compact_density: bool,
    pub reactions_enabled: bool,
    pub show_quick_react: bool,
    pub inline_edit: Option<InlineEditProps>,
    pub voice_players: Vec<(String, Entity<VoiceNotePlayerView>)>,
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

impl RenderOnce for MessageItemView {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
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
        let author_color = self.author_role_color.unwrap_or(TEXT_PRIMARY);
        let header_timestamp = format_relative_timestamp(&msg.created_at);
        let gutter_timestamp = format_timestamp(&msg.created_at);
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

        let parsed_blocks = if !is_decrypting && !is_undecryptable && !msg.content.trim().is_empty()
        {
            Some(parse_message_blocks(&msg.content))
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

        let mut body_col = div().flex_1().min_w_0().flex().flex_col().gap(px(4.0));

        // Header line (unless compactly grouped with previous message by same author or in compact IRC mode)
        if !self.grouped_with_prev && !self.compact_density {
            let mut header_row = div()
                .flex()
                .items_baseline()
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
                        .bg(rgb(BRAND))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0xffffff))
                        .child("BOT"),
                );
            }

            header_row = header_row.child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(header_timestamp),
            );

            if msg.is_edited {
                header_row = header_row.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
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
            if msg.encrypted {
                header_row = header_row.child(
                    div()
                        .flex()
                        .items_center()
                        .child(svg_icon("icons/lock.svg", 12.0, rgb(TEXT_MUTED))),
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
                    .text_color(rgb(TEXT_MUTED))
                    .child(div().size(px(6.0)).rounded_full().bg(rgb(BRAND)))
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
            for (b_idx, block) in blocks.into_iter().enumerate() {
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
                            .border_color(rgba(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .bg(rgba(0xffffff06))
                                    .border_b_1()
                                    .border_color(rgba(BORDER_SUBTLE))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family("monospace")
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(lang_label),
                                    )
                                    .child(
                                        div()
                                            .id(copy_id)
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .hover(|s| s.bg(rgb(BG_HOVER)))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .on_click(move |_, window, cx| {
                                                (on_copy)(
                                                    MessageAction::CopyText(code_for_copy.clone()),
                                                    window,
                                                    cx,
                                                );
                                            })
                                            .child(svg_icon("icons/copy.svg", 11.0, rgb(TEXT_SECONDARY)))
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
                            is_jumboji,
                            &self.voice_players,
                            &self.on_action,
                        ));
                    }
                }
            }

            if self.grouped_with_prev && msg.is_edited {
                content_col = content_col.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("(editado)"),
                );
            }
            body_col = body_col.child(content_col);
        }

        // Attachments
        if !msg.attachments.is_empty() {
            let mut att_col = div().mt(px(4.0)).flex().flex_col().gap(px(6.0));
            for (idx, att) in msg.attachments.iter().enumerate() {
                if Self::is_video_attachment(att) {
                    let video_url = resolve_media_url(&self.base_url, &att.url);
                    att_col = att_col.child(render_video_card(
                        &att.filename,
                        att.size,
                        video_url,
                        format!("att-vid-{msg_id}-{idx}"),
                        Rc::clone(&self.on_action),
                    ));
                } else if Self::is_audio_attachment(att) {
                    if let Some((_, player_entity)) =
                        self.voice_players.iter().find(|(u, _)| u == &att.url)
                    {
                        att_col = att_col.child(player_entity.clone());
                    } else {
                        let resolved = resolve_media_url(&self.base_url, &att.url);
                        att_col = att_col.child(render_file_pill(
                            &att.filename,
                            att.size,
                            resolved,
                            format!("att-file-{msg_id}-{idx}"),
                            Rc::clone(&self.on_action),
                        ));
                    }
                } else if Self::is_image_attachment(att) {
                    let img_url = resolve_media_url(&self.base_url, &att.url);
                    let click_url = img_url.clone();
                    let on_action_img = Rc::clone(&self.on_action);
                    let img_id: ElementId =
                        SharedString::from(format!("att-img-{msg_id}-{idx}")).into();
                    att_col = att_col.child(
                        div()
                            .id(img_id)
                            .max_w(px(360.0))
                            .rounded(px(8.0))
                            .overflow_hidden()
                            .bg(rgb(BG_DARKER))
                            .border_1()
                            .border_color(rgba(BORDER_SUBTLE))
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
                                img(img_url)
                                    .max_w(px(360.0))
                                    .max_h(px(260.0))
                                    .object_fit(ObjectFit::Contain),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(att.filename.clone())
                                    .child(format_bytes(att.size)),
                            ),
                    );
                } else {
                    let resolved = resolve_media_url(&self.base_url, &att.url);
                    att_col = att_col.child(render_file_pill(
                        &att.filename,
                        att.size,
                        resolved,
                        format!("att-file-{msg_id}-{idx}"),
                        Rc::clone(&self.on_action),
                    ));
                }
            }
            body_col = body_col.child(att_col);
        }

        // Embeds
        for (e_idx, embed) in msg.embeds.iter().enumerate() {
            body_col = body_col.child(render_embed_card(
                embed,
                &msg_id,
                e_idx,
                &self.base_url,
                &self.on_action,
            ));
        }

        // Link Previews (OpenGraph, YouTube, SmartGif)
        for (p_idx, preview) in self.link_previews.iter().enumerate() {
            if let Some(card) = render_link_preview_card(
                preview,
                &msg_id,
                p_idx,
                &self.base_url,
                &self.favorite_gif_urls,
                &self.on_action,
            ) {
                body_col = body_col.child(card);
            }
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
                            rgb(BG_ELEVATED).into()
                        })
                        .border_1()
                        .border_color(if reacted_by_me {
                            rgb(BRAND).into()
                        } else {
                            rgba(BORDER_SUBTLE)
                        })
                        .hover(|s| s.bg(rgb(BG_HOVER)))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_xs()
                        .text_color(if reacted_by_me {
                            rgb(TEXT_PRIMARY)
                        } else {
                            rgb(TEXT_SECONDARY)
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
                        .child(
                            div()
                                .font_family(crate::theme::emoji_font_family())
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(reaction.emoji.clone()),
                        )
                        .child(reaction.count.to_string()),
                );
            }
            body_col = body_col.child(react_row);
        }

        // Hover inline action bar
        let action_bar = build_action_bar(
            &msg,
            is_own,
            self.can_pin,
            self.can_delete,
            self.reactions_enabled,
            group_name.clone(),
            Rc::clone(&self.on_action),
        );

        let mut outer = div()
            .id(row_id)
            .group(group_name)
            .relative()
            .w_full()
            .px(px(16.0))
            .py(px(if self.compact_density || self.grouped_with_prev {
                2.0
            } else {
                6.0
            }))
            .when(self.is_highlighted, |el| {
                el.border_l_2()
                    .border_color(rgb(BRAND))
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
            let reply_color = self.reply_author_role_color.unwrap_or(TEXT_SECONDARY);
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
                    .text_color(rgb(TEXT_MUTED))
                    .hover(|s| s.text_color(rgb(TEXT_SECONDARY)))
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
                            .border_color(rgb(BG_ACTIVE))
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
                        .text_color(rgb(TEXT_MUTED))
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
                        .bg(rgb(BRAND))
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
                        .text_color(rgb(TEXT_MUTED))
                        .child("(editado)"),
                );
            }
            if msg.is_pinned {
                prefix_row = prefix_row.child(svg_icon("icons/pin.svg", 10.0, rgb(IDLE_YELLOW)));
            }
            if msg.encrypted {
                prefix_row = prefix_row.child(svg_icon("icons/lock.svg", 10.0, rgb(TEXT_MUTED)));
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
                            .text_color(rgb(TEXT_MUTED))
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

        outer
            .child(action_bar)
            .when(self.show_quick_react && self.reactions_enabled, |el| {
                el.child(build_quick_react_popover(
                    &msg_id,
                    Rc::clone(&self.on_action),
                ))
            })
    }
}

fn build_action_bar(
    msg: &Message,
    is_own: bool,
    can_pin: bool,
    can_delete: bool,
    reactions_enabled: bool,
    group_name: SharedString,
    on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> impl IntoElement {
    let msg_id = msg.id.clone();

    let mut bar = div()
        .opacity(0.0)
        .group_hover(group_name, |s| s.opacity(1.0))
        .absolute()
        .top(px(-10.0))
        .right(px(16.0))
        .px(px(4.0))
        .py(px(2.0))
        .rounded(px(6.0))
        .bg(rgb(BG_DARK))
        .border_1()
        .border_color(rgba(BORDER_SUBTLE))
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
        .bg(rgb(BG_DARK))
        .border_1()
        .border_color(rgba(BORDER_SUBTLE))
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
            action_btn(
                SharedString::from(format!("qreact-pop-{msg_id}-{i}")),
                *emoji,
                false,
            )
            .font_family(emoji_font_family())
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
            }),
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
    let focus_for_click = edit.focus_handle.clone();
    let draft_for_key = edit.draft.clone();
    let draft_for_save = edit.draft.clone();
    let msg_id_key = msg_id.to_string();
    let msg_id_save = msg_id.to_string();
    let on_key = Rc::clone(&on_action);
    let on_cancel = Rc::clone(&on_action);
    let on_save = Rc::clone(&on_action);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .id(SharedString::from(format!("inline-edit-input-{msg_id}")))
                .track_focus(&edit.focus_handle)
                .w_full()
                .min_h(px(36.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(rgb(BG_DARKEST))
                .border_1()
                .border_color(if edit.is_focused {
                    rgb(BRAND)
                } else {
                    rgba(BORDER_SUBTLE)
                })
                .text_sm()
                .text_color(if edit.draft.is_empty() {
                    rgb(TEXT_MUTED)
                } else {
                    rgb(TEXT_PRIMARY)
                })
                .cursor_text()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, _| {
                    window.focus(&focus_for_click);
                })
                .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                    cx.stop_propagation();
                    let key = ev.keystroke.key.as_str();
                    if key == "escape" {
                        (on_key)(MessageAction::CancelInlineEdit, window, cx);
                        return;
                    }
                    if key == "enter" && ev.keystroke.modifiers.shift {
                        let mut next = draft_for_key.clone();
                        if next.chars().count() < 2000 {
                            next.push('\n');
                            (on_key)(MessageAction::UpdateInlineEditDraft(next), window, cx);
                        }
                        return;
                    }
                    if key == "enter" {
                        (on_key)(
                            MessageAction::SaveInlineEdit {
                                message_id: msg_id_key.clone(),
                                content: draft_for_key.clone(),
                            },
                            window,
                            cx,
                        );
                        return;
                    }
                    let mut next = draft_for_key.clone();
                    let clipboard_text = cx.read_from_clipboard().and_then(|item| item.text());
                    let _ = handle_text_input_key_with_clipboard(
                        &mut next,
                        ev,
                        2000,
                        clipboard_text.as_deref(),
                    );
                    (on_key)(MessageAction::UpdateInlineEditDraft(next), window, cx);
                })
                .child(if edit.draft.is_empty() {
                    "Digite a mensagem editada...".to_string()
                } else {
                    edit.draft
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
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
                                .bg(rgb(BG_HOVER))
                                .hover(|s| s.bg(rgb(BG_ACTIVE)))
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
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
                                .bg(rgb(BRAND))
                                .hover(|s| s.bg(rgb(BRAND_HOVER)))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    (on_save)(
                                        MessageAction::SaveInlineEdit {
                                            message_id: msg_id_save.clone(),
                                            content: draft_for_save.clone(),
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

fn action_btn(
    id: impl Into<ElementId>,
    label: &'static str,
    danger: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .text_color(rgb(if danger { DND_RED } else { TEXT_SECONDARY }))
        .hover(move |s| {
            s.bg(rgb(BG_HOVER))
                .text_color(rgb(if danger { DND_RED } else { TEXT_PRIMARY }))
        })
        .cursor_pointer()
        .child(label)
}

fn action_svg_btn(
    id: impl Into<ElementId>,
    icon_path: &'static str,
    color_override: Option<u32>,
    danger: bool,
) -> gpui::Stateful<gpui::Div> {
    let icon_color = rgb(color_override.unwrap_or(if danger { DND_RED } else { TEXT_SECONDARY }));
    div()
        .id(id)
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(rgb(BG_HOVER)))
        .cursor_pointer()
        .child(svg_icon(icon_path, 14.0, icon_color))
}

fn render_file_pill(
    filename: &str,
    size: u64,
    resolved_url: String,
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
        .bg(rgb(BG_DARKER))
        .border_1()
        .border_color(rgba(BORDER_SUBTLE))
        .hover(|s| s.bg(rgb(BG_ELEVATED)))
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            (on_action)(MessageAction::OpenUrl(resolved_url.clone()), window, cx);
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
                .child(svg_icon("icons/paperclip.svg", 14.0, rgb(TEXT_MUTED)))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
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
                    el.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(size_str))
                })
                .child(svg_icon("icons/external-link.svg", 12.0, rgb(TEXT_MUTED))),
        )
        .into_any_element()
}

fn render_video_card(
    filename: &str,
    size: u64,
    resolved_url: String,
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

    div()
        .id(vid)
        .w(px(340.0))
        .max_w_full()
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(rgb(BG_DARKER))
        .border_1()
        .border_color(rgba(BORDER_SUBTLE))
        .hover(|s| s.bg(rgb(BG_ELEVATED)))
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            (on_action)(MessageAction::OpenUrl(resolved_url.clone()), window, cx);
        })
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(110.0))
                .w_full()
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
                        .child(svg_icon("icons/video.svg", 20.0, rgb(TEXT_PRIMARY))),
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
                        .text_color(rgb(TEXT_PRIMARY))
                        .child("VÍDEO"),
                ),
        )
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
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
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
                            el.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(size_str))
                        })
                        .child(svg_icon("icons/external-link.svg", 12.0, rgb(TEXT_MUTED))),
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
    is_jumboji: bool,
    voice_players: &[(String, Entity<VoiceNotePlayerView>)],
    on_action: &Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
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
                            format!("inline-gif-{msg_id}-{block_idx}-{seg_idx}"),
                            Rc::clone(on_action),
                        ));
                    }
                    Some(MediaUrlKind::DirectImage) => {
                        let click_url = resolved.clone();
                        let cb = Rc::clone(on_action);
                        let img_id: ElementId =
                            SharedString::from(format!("inline-img-{msg_id}-{block_idx}-{seg_idx}"))
                                .into();
                        rows.push(
                            div()
                                .id(img_id)
                                .mt(px(2.0))
                                .max_w(px(320.0))
                                .max_h(px(240.0))
                                .rounded(px(8.0))
                                .overflow_hidden()
                                .bg(rgb(BG_DARKER))
                                .border_1()
                                .border_color(rgba(BORDER_SUBTLE))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    (cb)(
                                        MessageAction::OpenLightbox(click_url.clone()),
                                        window,
                                        cx,
                                    );
                                })
                                .child(
                                    img(resolved)
                                        .max_w(px(320.0))
                                        .max_h(px(240.0))
                                        .object_fit(ObjectFit::Contain),
                                )
                                .into_any_element(),
                        );
                    }
                    Some(MediaUrlKind::DirectVideo) => {
                        let name = extract_attachment_filename(&raw_url, "Vídeo");
                        rows.push(render_video_card(
                            &name,
                            0,
                            resolved,
                            format!("inline-vid-{msg_id}-{block_idx}-{seg_idx}"),
                            Rc::clone(on_action),
                        ));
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
                                resolved,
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
                            resolved,
                            format!("inline-att-{msg_id}-{block_idx}-{seg_idx}"),
                            Rc::clone(on_action),
                        ));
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

#[allow(clippy::too_many_arguments)]
fn build_styled_text_element(
    segments: Vec<InlineSegment>,
    id_str: String,
    msg_id: &str,
    mention_ctx: &MessageMentionContext,
    revealed_spoilers: &HashSet<usize>,
    censor_usernames: bool,
    is_jumboji: bool,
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
        color: Some(Hsla::from(rgb(TEXT_PRIMARY))),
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
                            color: strikethrough.then_some(Hsla::from(rgb(TEXT_MUTED))),
                            font_weight: bold.then_some(FontWeight::BOLD),
                            font_style: italic.then_some(FontStyle::Italic),
                            strikethrough: strikethrough.then_some(StrikethroughStyle {
                                thickness: px(1.0),
                                color: Some(Hsla::from(rgb(TEXT_MUTED))),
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

    let mut container = if is_jumboji {
        div()
            .text_size(px(36.0))
            .line_height(px(44.0))
            .font_family(emoji_font_family())
            .text_color(rgb(TEXT_PRIMARY))
    } else {
        div().min_w_0().text_sm().text_color(rgb(TEXT_PRIMARY))
    };

    if highlights.is_empty() {
        container = container.child(text_buf);
    } else if click_targets.is_empty() {
        container = container.child(StyledText::new(text_buf).with_highlights(highlights));
    } else {
        let (ranges, targets): (Vec<Range<usize>>, Vec<InlineClickTarget>) =
            click_targets.into_iter().unzip();
        let text_id: ElementId = SharedString::from(id_str).into();
        let cb = Rc::clone(on_action);
        let msg_id_owned = msg_id.to_string();
        container = container.child(
            InteractiveText::new(text_id, StyledText::new(text_buf).with_highlights(highlights))
                .on_click(ranges, move |range_ix, window, cx| {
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
                }),
        );
    }

    container.into_any_element()
}

fn extract_attachment_filename(raw_url: &str, fallback: &str) -> String {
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

fn render_gif_card_with_star(
    gif_url: String,
    preview_url: Option<String>,
    title: Option<String>,
    is_favorite: bool,
    id_str: String,
    on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> AnyElement {
    let container_id: ElementId = SharedString::from(format!("{id_str}-box")).into();
    let star_id: ElementId = SharedString::from(format!("{id_str}-star")).into();
    let click_url = gif_url.clone();
    let star_gif_url = gif_url.clone();
    let cb_img = Rc::clone(&on_action);
    let cb_star = Rc::clone(&on_action);

    div()
        .id(container_id)
        .relative()
        .mt(px(2.0))
        .max_w(px(320.0))
        .max_h(px(240.0))
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(rgb(BG_DARKER))
        .border_1()
        .border_color(rgba(BORDER_SUBTLE))
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            (cb_img)(
                MessageAction::OpenLightbox(click_url.clone()),
                window,
                cx,
            );
        })
        .child(
            img(gif_url)
                .max_w(px(320.0))
                .max_h(px(240.0))
                .object_fit(ObjectFit::Contain),
        )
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
                    rgb(if is_favorite { 0xfacc15 } else { TEXT_MUTED }),
                )),
        )
        .into_any_element()
}

fn render_embed_card(
    embed: &MessageEmbed,
    msg_id: &str,
    e_idx: usize,
    base_url: &str,
    on_action: &Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
) -> AnyElement {
    let accent_color = embed
        .color
        .as_deref()
        .and_then(parse_hex_color)
        .unwrap_or(BRAND);

    let mut card = div()
        .mt(px(4.0))
        .max_w(px(480.0))
        .min_w(px(240.0))
        .pl(px(12.0))
        .pr(px(14.0))
        .py(px(10.0))
        .rounded(px(8.0))
        .bg(rgb(BG_DARKER))
        .border_1()
        .border_color(rgba(BORDER_SUBTLE))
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
                    .text_color(rgb(TEXT_PRIMARY))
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
                    .text_color(rgb(TEXT_PRIMARY))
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
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(title.clone()),
            );
        }
    }

    if let Some(ref desc) = embed.description {
        left_col = left_col.child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_SECONDARY))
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
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(field.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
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
                    .border_color(rgba(BORDER_SUBTLE))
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
                div()
                    .id(img_id)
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
                    .child(
                        img(img_url)
                            .max_w(px(400.0))
                            .max_h(px(280.0))
                            .rounded(px(6.0))
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        }
    }

    // Footer + timestamp
    if embed.footer.is_some() || embed.timestamp.is_some() {
        let mut footer_row = div()
            .pt(px(4.0))
            .border_t_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(11.0))
            .text_color(rgb(TEXT_MUTED));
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

fn render_link_preview_card(
    preview: &LinkPreview,
    msg_id: &str,
    p_idx: usize,
    base_url: &str,
    favorite_gif_urls: &HashSet<String>,
    on_action: &Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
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
                format!("smart-gif-{msg_id}-{p_idx}"),
                Rc::clone(on_action),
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
                .mt(px(4.0))
                .max_w(px(400.0))
                .pl(px(10.0))
                .pr(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(rgb(BG_DARKER))
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
                .border_l(px(4.0))
                .border_color(rgb(0xff0000))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_MUTED))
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
                        .bg(rgb(BG_DARKEST))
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
                .unwrap_or(BRAND);
            let mut card = div()
                .mt(px(4.0))
                .max_w(px(420.0))
                .pl(px(10.0))
                .pr(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(rgb(BG_DARKER))
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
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
                            .text_color(rgb(TEXT_MUTED))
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
                            .text_color(rgb(TEXT_SECONDARY))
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
                        div()
                            .id(iid)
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
                            .child(
                                img(img_url)
                                    .max_w(px(380.0))
                                    .max_h(px(200.0))
                                    .rounded(px(6.0))
                                    .object_fit(ObjectFit::Contain),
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

fn format_bytes(bytes: u64) -> String {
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
}
