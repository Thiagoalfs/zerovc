use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, App, ElementId, Entity, FontStyle, FontWeight, HighlightStyle,
    Hsla, InteractiveElement, IntoElement, ObjectFit, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, StyledText, UnderlineStyle, Window,
};
use zerovc_core::types::{Attachment, Message, User};

use crate::theme::{
    avatar_circle, BG_ACTIVE, BG_DARK, BG_DARKER, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND,
    DND_RED, IDLE_YELLOW, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

use super::voice_note::VoiceNotePlayerView;

#[derive(Debug, Clone)]
pub enum MessageAction {
    Reply(Message),
    OpenReactionPicker(String),
    ToggleReaction { message_id: String, emoji: String },
    TogglePin(String),
    StartEdit(Message),
    Delete(String),
    OpenProfile(User),
}

#[derive(IntoElement)]
pub struct MessageItemView {
    pub message: Message,
    pub current_user_id: String,
    pub is_speaking: bool,
    pub grouped_with_prev: bool,
    pub reactions_enabled: bool,
    pub voice_players: Vec<(String, Entity<VoiceNotePlayerView>)>,
    pub on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)>,
}

impl MessageItemView {
    pub fn is_audio_attachment(att: &Attachment) -> bool {
        let ct = att.content_type.to_lowercase();
        let name = att.filename.to_lowercase();
        let url = att.url.to_lowercase();
        ct.starts_with("audio/")
            || name.ends_with(".wav")
            || name.ends_with(".mp3")
            || name.ends_with(".ogg")
            || name.ends_with(".m4a")
            || name.ends_with(".webm")
            || url.ends_with(".wav")
            || url.ends_with(".mp3")
            || url.ends_with(".ogg")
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
        let author_name = author
            .display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&author.username)
            .to_string();
        let timestamp = format_timestamp(&msg.created_at);
        let group_name: SharedString = SharedString::from(format!("msg-row-{}", msg_id));
        let row_id: ElementId = SharedString::from(format!("msg-item-{}", msg_id)).into();

        let standalone_gif_url = detect_standalone_gif_url(&msg.content);
        let highlights = build_message_highlights(&msg.content);

        let on_action_profile = Rc::clone(&self.on_action);
        let author_for_avatar = author.clone();
        let on_action_name = Rc::clone(&self.on_action);
        let author_for_name = author.clone();

        let mut body_col = div().flex_1().min_w_0().flex().flex_col().gap(px(4.0));

        // Header line (unless compactly grouped with previous message by same author)
        if !self.grouped_with_prev {
            let mut header_row = div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .child(
                    div()
                        .id(SharedString::from(format!("msg-author-{}", msg_id)))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .hover(|s| s.underline())
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            (on_action_name)(
                                MessageAction::OpenProfile(author_for_name.clone()),
                                window,
                                cx,
                            );
                        })
                        .child(author_name),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(timestamp.clone()),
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
                        .text_xs()
                        .text_color(rgb(IDLE_YELLOW))
                        .child("📌 Fixada"),
                );
            }
            if msg.encrypted {
                header_row = header_row.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("🔒"),
                );
            }
            body_col = body_col.child(header_row);
        }

        // Message text body
        if !msg.content.trim().is_empty() && standalone_gif_url.is_none() {
            let text_el = if highlights.is_empty() {
                div()
                    .text_sm()
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(msg.content.clone())
            } else {
                div().text_sm().text_color(rgb(TEXT_PRIMARY)).child(
                    StyledText::new(msg.content.clone()).with_highlights(highlights),
                )
            };

            if self.grouped_with_prev && msg.is_edited {
                body_col = body_col.child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(6.0))
                        .child(text_el)
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("(editado)"),
                        ),
                );
            } else {
                body_col = body_col.child(text_el);
            }
        }

        // Standalone GIF URL inline preview
        if let Some(gif_url) = standalone_gif_url {
            body_col = body_col.child(
                div()
                    .mt(px(2.0))
                    .max_w(px(320.0))
                    .max_h(px(240.0))
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .child(img(gif_url).max_w(px(320.0)).max_h(px(240.0)).object_fit(ObjectFit::Contain)),
            );
        }

        // Attachments
        if !msg.attachments.is_empty() {
            let mut att_col = div().mt(px(4.0)).flex().flex_col().gap(px(6.0));
            for (idx, att) in msg.attachments.iter().enumerate() {
                if Self::is_audio_attachment(att) {
                    if let Some((_, player_entity)) =
                        self.voice_players.iter().find(|(u, _)| u == &att.url)
                    {
                        att_col = att_col.child(player_entity.clone());
                    } else {
                        att_col = att_col.child(render_file_pill(att, idx, &msg_id));
                    }
                } else if Self::is_image_attachment(att) {
                    att_col = att_col.child(
                        div()
                            .max_w(px(360.0))
                            .rounded(px(8.0))
                            .overflow_hidden()
                            .bg(rgb(BG_DARKER))
                            .border_1()
                            .border_color(rgba(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .child(
                                img(att.url.clone())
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
                    att_col = att_col.child(render_file_pill(att, idx, &msg_id));
                }
            }
            body_col = body_col.child(att_col);
        }

        // Embeds
        for embed in &msg.embeds {
            let accent_color = embed
                .color
                .as_deref()
                .and_then(parse_hex_color)
                .unwrap_or(BRAND);
            let mut card = div()
                .mt(px(4.0))
                .max_w(px(440.0))
                .pl(px(10.0))
                .pr(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(rgb(BG_DARKER))
                .border_l(px(4.0))
                .border_color(rgb(accent_color))
                .flex()
                .flex_col()
                .gap(px(4.0));
            if let Some(ref title) = embed.title {
                card = card.child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(title.clone()),
                );
            }
            if let Some(ref desc) = embed.description {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(desc.clone()),
                );
            }
            if let Some(ref media) = embed.image {
                card = card.child(
                    img(media.url.clone())
                        .max_w(px(360.0))
                        .max_h(px(200.0))
                        .rounded(px(6.0))
                        .object_fit(ObjectFit::Contain),
                );
            }
            body_col = body_col.child(card);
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
                        .child(reaction.emoji.clone())
                        .child(reaction.count.to_string()),
                );
            }
            body_col = body_col.child(react_row);
        }

        // Hover inline action bar
        let action_bar = build_action_bar(
            &msg,
            is_own,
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
            .py(px(if self.grouped_with_prev { 2.0 } else { 6.0 }))
            .hover(|s| s.bg(rgba(0xffffff08)))
            .flex()
            .flex_col()
            .gap(px(3.0));

        // Reply preview bar
        if let Some(ref reply) = msg.reply_to {
            let reply_author = reply
                .author
                .display_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&reply.author.username);
            let snippet = truncate_chars(&reply.content, 80);
            outer = outer.child(
                div()
                    .pl(px(16.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(div().w(px(14.0)).h(px(8.0)).border_l_2().border_t_2().border_color(rgb(BG_ACTIVE)).rounded_tl(px(4.0)))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(format!("@{reply_author}")),
                    )
                    .child(div().truncate().child(if snippet.is_empty() {
                        "[anexo]".to_string()
                    } else {
                        snippet
                    })),
            );
        }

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
                        .child(timestamp),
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

        outer
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(12.0))
                    .child(left_gutter)
                    .child(body_col),
            )
            .child(action_bar)
    }
}

fn build_action_bar(
    msg: &Message,
    is_own: bool,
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
        for (i, quick) in ["👍", "❤️", "😂"].iter().enumerate() {
            let emoji = (*quick).to_string();
            let mid = msg_id.clone();
            let cb = Rc::clone(&on_action);
            let bid: ElementId =
                SharedString::from(format!("act-qreact-{}-{i}", msg_id)).into();
            bar = bar.child(action_btn(bid, *quick, false).on_click(move |_, window, cx| {
                (cb)(
                    MessageAction::ToggleReaction {
                        message_id: mid.clone(),
                        emoji: emoji.clone(),
                    },
                    window,
                    cx,
                );
            }));
        }

        let mid = msg_id.clone();
        let cb = Rc::clone(&on_action);
        let bid: ElementId = SharedString::from(format!("act-react-{}", msg_id)).into();
        bar = bar.child(action_btn(bid, "☺", false).on_click(move |_, window, cx| {
            (cb)(MessageAction::OpenReactionPicker(mid.clone()), window, cx);
        }));
    }

    // Reply
    {
        let m = msg.clone();
        let cb = Rc::clone(&on_action);
        let bid: ElementId = SharedString::from(format!("act-reply-{}", msg_id)).into();
        bar = bar.child(action_btn(bid, "↩", false).on_click(move |_, window, cx| {
            (cb)(MessageAction::Reply(m.clone()), window, cx);
        }));
    }

    // Pin / Unpin
    {
        let mid = msg_id.clone();
        let cb = Rc::clone(&on_action);
        let bid: ElementId = SharedString::from(format!("act-pin-{}", msg_id)).into();
        bar = bar.child(action_btn(bid, "📌", false).on_click(move |_, window, cx| {
            (cb)(MessageAction::TogglePin(mid.clone()), window, cx);
        }));
    }

    // Edit & Delete for own messages
    if is_own {
        let m_edit = msg.clone();
        let cb_edit = Rc::clone(&on_action);
        let edit_id: ElementId = SharedString::from(format!("act-edit-{}", msg_id)).into();
        bar = bar.child(action_btn(edit_id, "✎", false).on_click(move |_, window, cx| {
            (cb_edit)(MessageAction::StartEdit(m_edit.clone()), window, cx);
        }));

        let mid_del = msg_id.clone();
        let cb_del = Rc::clone(&on_action);
        let del_id: ElementId = SharedString::from(format!("act-del-{}", msg_id)).into();
        bar = bar.child(action_btn(del_id, "🗑", true).on_click(move |_, window, cx| {
            (cb_del)(MessageAction::Delete(mid_del.clone()), window, cx);
        }));
    }

    bar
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

fn render_file_pill(att: &Attachment, idx: usize, msg_id: &str) -> impl IntoElement {
    let pid: ElementId = SharedString::from(format!("att-file-{msg_id}-{idx}")).into();
    div()
        .id(pid)
        .w(px(280.0))
        .max_w_full()
        .px(px(12.0))
        .py(px(8.0))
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
                .gap(px(8.0))
                .min_w_0()
                .child(div().text_sm().child("📎"))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .truncate()
                        .child(if att.filename.is_empty() {
                            "Anexo".to_string()
                        } else {
                            att.filename.clone()
                        }),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .flex_shrink_0()
                .child(format_bytes(att.size)),
        )
}

/// Computes strictly sorted, non-overlapping UTF-8 char-boundary highlight ranges
/// for inline `` `code` ``, URLs (`http://` / `https://`), and `@mentions`.
pub fn build_message_highlights(text: &str) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut raw: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    let code_style = HighlightStyle {
        color: Some(Hsla::from(rgb(0xe5e7eb))),
        background_color: Some(Hsla::from(rgb(BG_DARKER))),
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
    let mention_style = HighlightStyle {
        color: Some(Hsla::from(rgb(0xa5b4fc))),
        background_color: Some(Hsla::from(rgba(0x5865f238))),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };

    while i < len {
        // Inline `code`
        if bytes[i] == b'`' {
            if let Some(rel_end) = text[i + 1..].find('`') {
                let end = i + 1 + rel_end + 1;
                if end > i + 2 && text.is_char_boundary(i) && text.is_char_boundary(end) {
                    raw.push((i..end, code_style));
                    i = end;
                    continue;
                }
            }
            i += 1;
            continue;
        }

        // URLs
        if (text[i..].starts_with("https://") || text[i..].starts_with("http://"))
            && (i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'(')
        {
            let mut end = i;
            while end < len {
                let ch = text[end..].chars().next().unwrap();
                if ch.is_whitespace() || matches!(ch, ')' | ']' | '>' | '"' | '\'') {
                    break;
                }
                end += ch.len_utf8();
            }
            if end > i + 8 && text.is_char_boundary(i) && text.is_char_boundary(end) {
                raw.push((i..end, url_style));
                i = end;
                continue;
            }
        }

        // @mentions
        if bytes[i] == b'@'
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            let mut end = i + 1;
            while end < len {
                let b = bytes[end];
                if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') {
                    end += 1;
                } else {
                    break;
                }
            }
            if end > i + 1 && text.is_char_boundary(i) && text.is_char_boundary(end) {
                raw.push((i..end, mention_style));
                i = end;
                continue;
            }
        }

        if let Some(ch) = text[i..].chars().next() {
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    raw
}

pub fn format_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Extract HH:MM from ISO-8601 strings like "2026-12-01T14:27:22Z" or "2026-12-01 14:27:22".
    if let Some(t_idx) = trimmed.find(['T', ' ']) {
        if let Some(time_part) = trimmed.get(t_idx + 1..) {
            if time_part.is_char_boundary(5) {
                if let Some(hhmm) = time_part.get(..5) {
                    let b = hhmm.as_bytes();
                    if b[0].is_ascii_digit()
                        && b[1].is_ascii_digit()
                        && b[2] == b':'
                        && b[3].is_ascii_digit()
                        && b[4].is_ascii_digit()
                    {
                        return hhmm.to_string();
                    }
                }
            }
        }
    }
    trimmed.chars().take(16).collect()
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

fn detect_standalone_gif_url(content: &str) -> Option<String> {
    let trimmed = content.trim();
    if trimmed.contains(char::is_whitespace) {
        return None;
    }
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return None;
    }
    let lower = trimmed.to_lowercase();
    if lower.ends_with(".gif")
        || lower.contains("giphy.com/media/")
        || lower.contains("klipy")
        || lower.contains(".gif?")
    {
        Some(trimmed.to_string())
    } else {
        None
    }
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
    use super::format_timestamp;

    #[test]
    fn format_timestamp_extracts_ascii_hhmm_and_never_panics_on_utf8() {
        assert_eq!(format_timestamp("2026-12-01T14:27:22Z"), "14:27");
        assert_eq!(format_timestamp("2026-12-01 09:05:00"), "09:05");
        assert_eq!(format_timestamp(""), "");
        // Byte index 2 is ':' and byte index 5 falls inside a multibyte UTF-8 char.
        assert_eq!(format_timestamp("foo á:bá"), "foo á:bá");
        assert_eq!(format_timestamp("T á:é"), "T á:é");
        assert_eq!(format_timestamp("2026-12-01T12:3é"), "2026-12-01T12:3é");
    }
}
