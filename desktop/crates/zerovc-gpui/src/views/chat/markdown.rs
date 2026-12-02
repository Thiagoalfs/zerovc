use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageBlock {
    CodeBlock { lang: Option<String>, code: String },
    Paragraph(Vec<InlineSegment>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentionKind {
    Everyone,
    Here,
    User(String),
    Role(String),
    Channel(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSegment {
    Text {
        text: String,
        bold: bool,
        italic: bool,
        strikethrough: bool,
        code: bool,
    },
    Link {
        label: String,
        url: String,
    },
    Spoiler {
        id: usize,
        text: String,
    },
    CustomEmoji {
        name: String,
        url: Option<String>,
    },
    Mention(MentionKind),
    InlineAttachmentUrl(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaUrlKind {
    DirectGif,
    DirectImage,
    DirectVideo,
    DirectAudio,
    AttachmentFile,
    SmartGifTenor,
    SmartGifGiphy,
    SmartGifKlipy,
    YouTube,
}

#[derive(Debug, Clone, Copy, Default)]
struct TextStyle {
    bold: bool,
    italic: bool,
    strikethrough: bool,
}

/// Parses a chat message into top-level blocks (`CodeBlock` and `Paragraph`).
pub fn parse_message_blocks(content: &str) -> Vec<MessageBlock> {
    if content.is_empty() {
        return Vec::new();
    }

    let mut blocks = Vec::new();
    let mut spoiler_counter = 0usize;
    let mut text_start = 0usize;
    let mut idx = 0usize;
    let len = content.len();

    while idx < len {
        if content[idx..].starts_with("```") {
            let before = &content[text_start..idx];
            push_paragraph_if_nonempty(&mut blocks, before, &mut spoiler_counter);

            let fence_body_start = idx + 3;
            let after_fence = &content[fence_body_start..];
            let (lang, code_start_rel) = if let Some(nl) = after_fence.find('\n') {
                let first_line = after_fence[..nl].trim();
                if is_valid_code_lang(first_line) {
                    let lang = if first_line.is_empty() {
                        None
                    } else {
                        Some(first_line.to_string())
                    };
                    (lang, nl + 1)
                } else {
                    (None, 0)
                }
            } else {
                (None, 0)
            };

            let code_start = fence_body_start + code_start_rel;
            if let Some(close_rel) = content[code_start..].find("```") {
                let code_end = code_start + close_rel;
                let mut code = content[code_start..code_end].to_string();
                if code.ends_with('\n') {
                    code.pop();
                }
                blocks.push(MessageBlock::CodeBlock { lang, code });
                idx = code_end + 3;
                // Skip a single newline immediately following the closing fence.
                if content[idx..].starts_with("\r\n") {
                    idx += 2;
                } else if content[idx..].starts_with('\n') {
                    idx += 1;
                }
                text_start = idx;
                continue;
            } else {
                // Unclosed code fence: consume until EOF.
                let mut code = content[code_start..].to_string();
                if code.ends_with('\n') {
                    code.pop();
                }
                blocks.push(MessageBlock::CodeBlock { lang, code });
                text_start = len;
                break;
            }
        }

        let ch = content[idx..].chars().next().unwrap();
        idx += ch.len_utf8();
    }

    if text_start < len {
        push_paragraph_if_nonempty(&mut blocks, &content[text_start..], &mut spoiler_counter);
    }

    blocks
}

fn is_valid_code_lang(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '#'))
}

fn push_paragraph_if_nonempty(
    blocks: &mut Vec<MessageBlock>,
    raw_text: &str,
    spoiler_counter: &mut usize,
) {
    let trimmed = raw_text.trim_matches(|c| c == '\r' || c == '\n');
    if trimmed.is_empty() {
        return;
    }
    let mut segments = Vec::new();
    parse_inline_into(trimmed, TextStyle::default(), spoiler_counter, &mut segments);
    if !segments.is_empty() {
        blocks.push(MessageBlock::Paragraph(segments));
    }
}

fn push_text_segment(
    out: &mut Vec<InlineSegment>,
    text: &str,
    style: TextStyle,
    code: bool,
) {
    if text.is_empty() {
        return;
    }
    if let Some(InlineSegment::Text {
        text: prev_text,
        bold,
        italic,
        strikethrough,
        code: prev_code,
    }) = out.last_mut()
    {
        if *bold == style.bold
            && *italic == style.italic
            && *strikethrough == style.strikethrough
            && *prev_code == code
        {
            prev_text.push_str(text);
            return;
        }
    }
    out.push(InlineSegment::Text {
        text: text.to_string(),
        bold: style.bold,
        italic: style.italic,
        strikethrough: style.strikethrough,
        code,
    });
}

fn parse_inline_into(
    text: &str,
    style: TextStyle,
    spoiler_counter: &mut usize,
    out: &mut Vec<InlineSegment>,
) {
    let len = text.len();
    let mut i = 0usize;

    while i < len {
        let rest = &text[i..];

        // 1. Spoiler: ||text||
        if rest.starts_with("||") {
            if let Some(rel_end) = rest[2..].find("||") {
                let inner = &rest[2..2 + rel_end];
                if !inner.is_empty() {
                    let id = *spoiler_counter;
                    *spoiler_counter += 1;
                    out.push(InlineSegment::Spoiler {
                        id,
                        text: inner.to_string(),
                    });
                    i += 2 + rel_end + 2;
                    continue;
                }
            }
        }

        // 2. Inline code: `code`
        if rest.starts_with('`') {
            if let Some(rel_end) = rest[1..].find('`') {
                let inner = &rest[1..1 + rel_end];
                if !inner.is_empty() && !inner.contains('\n') {
                    push_text_segment(out, inner, style, true);
                    i += 1 + rel_end + 1;
                    continue;
                }
            }
        }

        // 3. Custom emoji tag: <:name:url> or <a:name:url>
        if rest.starts_with("<:") || rest.starts_with("<a:") {
            if let Some((name, url, consumed)) = parse_custom_emoji_tag(rest) {
                out.push(InlineSegment::CustomEmoji {
                    name,
                    url: Some(url),
                });
                i += consumed;
                continue;
            }
        }

        // 4. Discord-style angle-bracket mentions: <@id>, <@!id>, <@&id>, <#id>
        if rest.starts_with("<@") || rest.starts_with("<#") {
            if let Some((mention, consumed)) = parse_angle_mention(rest) {
                out.push(InlineSegment::Mention(mention));
                i += consumed;
                continue;
            }
        }

        // 5. Markdown link: [label](url)
        if rest.starts_with('[') {
            if let Some((label, url, consumed)) = parse_markdown_link(rest) {
                if is_safe_link_url(&url) {
                    out.push(InlineSegment::Link { label, url });
                    i += consumed;
                    continue;
                }
            }
        }

        // 6. Bold: **text**
        if rest.starts_with("**")
            && !rest[2..].starts_with('*')
            && !rest[2..].chars().next().is_some_and(char::is_whitespace)
        {
            if let Some(rel_end) = find_closing_marker(&rest[2..], "**") {
                let inner = &rest[2..2 + rel_end];
                if !inner.is_empty()
                    && !inner.contains('\n')
                    && !inner.chars().next_back().is_some_and(char::is_whitespace)
                {
                    let nested_style = TextStyle {
                        bold: true,
                        ..style
                    };
                    parse_inline_into(inner, nested_style, spoiler_counter, out);
                    i += 2 + rel_end + 2;
                    continue;
                }
            }
        }

        // 7. Strikethrough: ~~text~~
        if rest.starts_with("~~")
            && !rest[2..].chars().next().is_some_and(char::is_whitespace)
        {
            if let Some(rel_end) = rest[2..].find("~~") {
                let inner = &rest[2..2 + rel_end];
                if !inner.is_empty()
                    && !inner.contains('\n')
                    && !inner.chars().next_back().is_some_and(char::is_whitespace)
                {
                    let nested_style = TextStyle {
                        strikethrough: true,
                        ..style
                    };
                    parse_inline_into(inner, nested_style, spoiler_counter, out);
                    i += 2 + rel_end + 2;
                    continue;
                }
            }
        }

        // 8. Italic: *text* or _text_
        if (rest.starts_with('*') && !rest.starts_with("**")) || rest.starts_with('_') {
            let marker = rest.as_bytes()[0] as char;
            let prev_char = text[..i].chars().next_back();
            let valid_underscore_start = marker != '_'
                || prev_char.is_none_or(|c| !c.is_alphanumeric());
            if valid_underscore_start
                && !rest[1..].chars().next().is_some_and(char::is_whitespace)
            {
                if let Some(rel_end) = find_closing_single_marker(&rest[1..], marker) {
                    let inner = &rest[1..1 + rel_end];
                    if !inner.is_empty()
                        && !inner.contains('\n')
                        && !inner.chars().next_back().is_some_and(char::is_whitespace)
                    {
                        let nested_style = TextStyle {
                            italic: true,
                            ..style
                        };
                        parse_inline_into(inner, nested_style, spoiler_counter, out);
                        i += 1 + rel_end + 1;
                        continue;
                    }
                }
            }
        }

        // 9. Bare URLs, /assets/... attachment URLs & inline data:image/... URIs
        if (rest.starts_with("https://")
            || rest.starts_with("http://")
            || rest.starts_with("/assets/user/")
            || rest.starts_with("/assets/guild/")
            || rest.starts_with("data:image/"))
            && (i == 0
                || text[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '<')))
        {
            if let Some((url, consumed)) = consume_bare_url(rest) {
                if is_media_or_attachment_url(&url) {
                    out.push(InlineSegment::InlineAttachmentUrl(url));
                } else {
                    out.push(InlineSegment::Link {
                        label: url.clone(),
                        url,
                    });
                }
                i += consumed;
                continue;
            }
        }

        // 10. Shortcode emoji: :name:
        if rest.starts_with(':') {
            let prev_char = text[..i].chars().next_back();
            if prev_char.is_none_or(|c| !c.is_alphanumeric()) {
                if let Some((name, consumed)) = parse_shortcode(rest) {
                    out.push(InlineSegment::CustomEmoji { name, url: None });
                    i += consumed;
                    continue;
                }
            }
        }

        // 11. @mention
        if rest.starts_with('@') {
            let prev_char = text[..i].chars().next_back();
            if prev_char.is_none_or(|c| !c.is_alphanumeric()) {
                if let Some((mention, consumed)) = parse_at_mention(rest) {
                    out.push(InlineSegment::Mention(mention));
                    i += consumed;
                    continue;
                }
            }
        }

        // 12. #channel
        if rest.starts_with('#') {
            let prev_char = text[..i].chars().next_back();
            if prev_char.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | ',')) {
                if let Some((channel_name, consumed)) = parse_hash_channel(rest) {
                    out.push(InlineSegment::Mention(MentionKind::Channel(channel_name)));
                    i += consumed;
                    continue;
                }
            }
        }

        let ch = rest.chars().next().unwrap();
        let mut buf = [0u8; 4];
        push_text_segment(out, ch.encode_utf8(&mut buf), style, false);
        i += ch.len_utf8();
    }
}

fn find_closing_marker(s: &str, marker: &str) -> Option<usize> {
    let mut offset = 0usize;
    while let Some(pos) = s[offset..].find(marker) {
        let abs = offset + pos;
        if !s[abs..].starts_with("***") {
            return Some(abs);
        }
        // For `***`, allow closing `**` at the end of `***` if inner is non-empty.
        if abs > 0 {
            return Some(abs);
        }
        offset = abs + 1;
    }
    None
}

fn find_closing_single_marker(s: &str, marker: char) -> Option<usize> {
    let mut i = 0usize;
    while i < s.len() {
        let ch = s[i..].chars().next()?;
        if ch == marker {
            // Avoid matching `**` when looking for single `*`, unless preceded by non-`*`.
            if marker == '*' && s[i..].starts_with("**") {
                if let Some(rel) = s[i + 2..].find('*') {
                    i += 2 + rel;
                    continue;
                }
                return None;
            }
            if marker == '_' {
                let next_char = s[i + 1..].chars().next();
                if next_char.is_some_and(|c| c.is_alphanumeric()) {
                    i += 1;
                    continue;
                }
            }
            return Some(i);
        }
        i += ch.len_utf8();
    }
    None
}

fn parse_custom_emoji_tag(s: &str) -> Option<(String, String, usize)> {
    let prefix_len = if s.starts_with("<a:") {
        3
    } else if s.starts_with("<:") {
        2
    } else {
        return None;
    };
    let close = s.find('>')?;
    let body = &s[prefix_len..close];
    let colon = body.find(':')?;
    let name = &body[..colon];
    let url = &body[colon + 1..];
    if name.is_empty()
        || url.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-'))
    {
        return None;
    }
    Some((name.to_string(), url.to_string(), close + 1))
}

fn parse_angle_mention(s: &str) -> Option<(MentionKind, usize)> {
    let close = s.find('>')?;
    let inner = &s[1..close];
    let mention = if let Some(id) = inner.strip_prefix("@&") {
        if !is_valid_id(id) {
            return None;
        }
        MentionKind::Role(id.to_string())
    } else if let Some(id) = inner.strip_prefix("@!") {
        if !is_valid_id(id) {
            return None;
        }
        MentionKind::User(id.to_string())
    } else if let Some(id) = inner.strip_prefix('@') {
        if !is_valid_id(id) {
            return None;
        }
        MentionKind::User(id.to_string())
    } else if let Some(id) = inner.strip_prefix('#') {
        if !is_valid_id(id) {
            return None;
        }
        MentionKind::Channel(id.to_string())
    } else {
        return None;
    };
    Some((mention, close + 1))
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

fn parse_markdown_link(s: &str) -> Option<(String, String, usize)> {
    if !s.starts_with('[') {
        return None;
    }
    let close_bracket = s[1..].find(']')? + 1;
    let label = &s[1..close_bracket];
    if label.is_empty() || label.contains('\n') {
        return None;
    }
    let after_bracket = &s[close_bracket + 1..];
    if !after_bracket.starts_with('(') {
        return None;
    }
    let close_paren = after_bracket[1..].find(')')? + 1;
    let url = after_bracket[1..close_paren].trim();
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c == '<') {
        return None;
    }
    let total_consumed = close_bracket + 1 + close_paren + 1;
    Some((label.to_string(), url.to_string(), total_consumed))
}

fn is_safe_link_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("blob:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("file:")
    {
        return false;
    }
    lower.starts_with("http://") || lower.starts_with("https://") || url.starts_with("/assets/")
}

fn consume_bare_url(s: &str) -> Option<(String, usize)> {
    let mut end = 0usize;
    for ch in s.chars() {
        if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | ')') {
            break;
        }
        end += ch.len_utf8();
    }
    while end > 0 {
        let last = s[..end].chars().next_back()?;
        if matches!(last, '.' | ',' | ':' | ';' | ']' | '!' | '?') {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    let url = &s[..end];
    if url.len() <= 8 && (url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    if url.is_empty() {
        return None;
    }
    Some((url.to_string(), end))
}

fn parse_shortcode(s: &str) -> Option<(String, usize)> {
    let rest = s.strip_prefix(':')?;
    let mut end = 0usize;
    for ch in rest.chars() {
        if ch == ':' {
            if end == 0 {
                return None;
            }
            return Some((rest[..end].to_string(), 1 + end + 1));
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '+' | '-') {
            end += ch.len_utf8();
        } else {
            return None;
        }
    }
    None
}

fn parse_at_mention(s: &str) -> Option<(MentionKind, usize)> {
    let rest = s.strip_prefix('@')?;
    let mut end = 0usize;
    for ch in rest.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    // Trim trailing dots so `@user.` doesn't include sentence punctuation.
    while end > 0 && rest.as_bytes()[end - 1] == b'.' {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    let name = &rest[..end];
    let kind = match name {
        "everyone" => MentionKind::Everyone,
        "here" => MentionKind::Here,
        _ => MentionKind::User(name.to_string()),
    };
    Some((kind, 1 + end))
}

fn parse_hash_channel(s: &str) -> Option<(String, usize)> {
    let rest = s.strip_prefix('#')?;
    let mut end = 0usize;
    for ch in rest.chars() {
        if ch.is_alphanumeric() || matches!(ch, '_' | '-') {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    Some((rest[..end].to_string(), 1 + end))
}

/// Classifies a URL as a direct media asset, attachment file, smart GIF provider, or YouTube link.
pub fn classify_gif_or_video_url(url: &str) -> Option<MediaUrlKind> {
    let lower = url.trim().to_ascii_lowercase();
    let clean = lower.split('?').next().unwrap_or(&lower);

    let is_voice_msg = clean.contains("voice-message")
        || clean.contains("voice_message")
        || clean.contains("/audio/")
        || lower.contains("voice=1");

    if is_voice_msg
        || clean.ends_with(".mp3")
        || clean.ends_with(".wav")
        || clean.ends_with(".m4a")
        || clean.ends_with(".aac")
        || clean.ends_with(".flac")
        || clean.ends_with(".ogg")
    {
        return Some(MediaUrlKind::DirectAudio);
    }

    if clean.ends_with(".mp4")
        || clean.ends_with(".webm")
        || clean.ends_with(".mov")
        || clean.ends_with(".mkv")
        || clean.ends_with(".m4v")
    {
        return Some(MediaUrlKind::DirectVideo);
    }

    let is_direct_gif_host = lower.contains("media.tenor.com")
        || lower.contains("c.tenor.com")
        || lower.contains("media.giphy.com")
        || lower.contains("i.giphy.com")
        || lower.contains("static.klipy.co")
        || lower.contains("static.klipy.com")
        || lower.contains("static2.klipy.com");

    if clean.ends_with(".gif") || is_direct_gif_host {
        return Some(MediaUrlKind::DirectGif);
    }

    if clean.ends_with(".png")
        || clean.ends_with(".jpg")
        || clean.ends_with(".jpeg")
        || clean.ends_with(".webp")
        || clean.ends_with(".svg")
        || clean.ends_with(".bmp")
        || clean.ends_with(".avif")
        || lower.starts_with("data:image/")
        || is_user_or_guild_image_asset(clean)
    {
        return Some(MediaUrlKind::DirectImage);
    }

    if clean.contains("/assets/user/att_") {
        return Some(MediaUrlKind::AttachmentFile);
    }

    if lower.contains("tenor.com/view/") || lower.contains("tenor.com/") {
        return Some(MediaUrlKind::SmartGifTenor);
    }
    if lower.contains("klipy.co/") || lower.contains("klipy.com/") {
        return Some(MediaUrlKind::SmartGifKlipy);
    }
    if lower.contains("giphy.com/gifs/") || lower.contains("giphy.com/clips/") {
        return Some(MediaUrlKind::SmartGifGiphy);
    }
    if lower.contains("youtube.com/watch")
        || lower.contains("youtube.com/shorts/")
        || lower.contains("youtu.be/")
    {
        return Some(MediaUrlKind::YouTube);
    }

    None
}

fn is_user_or_guild_image_asset(clean_lower: &str) -> bool {
    (clean_lower.contains("/assets/user/") || clean_lower.contains("/assets/guild/"))
        && (clean_lower.contains("avatar_")
            || clean_lower.contains("icon_")
            || clean_lower.contains("banner_"))
}

/// Returns `true` if the URL points to a direct image/video/audio/attachment asset
/// that should render inline rather than as a plain text hyperlink.
pub fn is_media_or_attachment_url(url: &str) -> bool {
    matches!(
        classify_gif_or_video_url(url),
        Some(
            MediaUrlKind::DirectGif
                | MediaUrlKind::DirectImage
                | MediaUrlKind::DirectVideo
                | MediaUrlKind::DirectAudio
                | MediaUrlKind::AttachmentFile
        )
    )
}

/// Returns `true` when the message contains only 1 to 27 emojis (Unicode emojis and/or
/// custom emojis `<:name:url>` / `<a:name:url>` / known `:shortcode:`), with no regular text.
pub fn is_jumboji_only(content: &str, known_emoji_names: &HashSet<&str>) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return false;
    }

    let known_lower: HashSet<String> = known_emoji_names
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    let mut count = 0usize;
    let mut i = 0usize;
    let len = trimmed.len();

    while i < len {
        let rest = &trimmed[i..];

        // Skip whitespace between emojis.
        if let Some(ch) = rest.chars().next() {
            if ch.is_whitespace() {
                i += ch.len_utf8();
                continue;
            }
        }

        // Custom emoji tag <:name:url> or <a:name:url>
        if rest.starts_with("<:") || rest.starts_with("<a:") {
            if let Some((_name, _url, consumed)) = parse_custom_emoji_tag(rest) {
                count += 1;
                if count > 27 {
                    return false;
                }
                i += consumed;
                continue;
            }
            return false;
        }

        // Known :shortcode:
        if rest.starts_with(':') {
            if let Some((name, consumed)) = parse_shortcode(rest) {
                if known_lower.contains(&name.to_ascii_lowercase()) {
                    count += 1;
                    if count > 27 {
                        return false;
                    }
                    i += consumed;
                    continue;
                }
            }
            return false;
        }

        // Standard Unicode emoji (including ZWJ / skin-tone / variation selector sequences)
        if let Some(consumed) = consume_unicode_emoji(rest) {
            count += 1;
            if count > 27 {
                return false;
            }
            i += consumed;
            continue;
        }

        return false;
    }

    (1..=27).contains(&count)
}

fn is_emoji_base_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x00A9
            | 0x00AE
            | 0x203C
            | 0x2049
            | 0x2122
            | 0x2139
            | 0x2194..=0x21AA
            | 0x231A..=0x23FA
            | 0x24C2
            | 0x25AA..=0x25FE
            | 0x2600..=0x27BF
            | 0x2934..=0x2935
            | 0x2B05..=0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0x1F004
            | 0x1F0CF
            | 0x1F170..=0x1F251
            | 0x1F300..=0x1F5FF
            | 0x1F600..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F7E0..=0x1F7EB
            | 0x1F900..=0x1F9FF
            | 0x1FA70..=0x1FAFF
    )
}

fn is_regional_indicator(ch: char) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&(ch as u32))
}

fn is_skin_tone_modifier(ch: char) -> bool {
    (0x1F3FB..=0x1F3FF).contains(&(ch as u32))
}

fn consume_unicode_emoji(s: &str) -> Option<usize> {
    let mut chars = s.chars();
    let first = chars.next()?;

    // Regional indicator flag pair (e.g. 🇧🇷)
    if is_regional_indicator(first) {
        let mut consumed = first.len_utf8();
        if let Some(second) = chars.next() {
            if is_regional_indicator(second) {
                consumed += second.len_utf8();
                return Some(consumed);
            }
        }
        return None;
    }

    // Keycap sequence (e.g. 1️⃣, #️⃣, *️⃣)
    if first.is_ascii_digit() || matches!(first, '#' | '*') {
        let mut consumed = first.len_utf8();
        let rest = &s[consumed..];
        let mut has_vs = false;
        let mut after = rest;
        if let Some(ch) = after.chars().next() {
            if ch == '\u{FE0F}' {
                consumed += ch.len_utf8();
                after = &s[consumed..];
                has_vs = true;
            }
        }
        if let Some(ch) = after.chars().next() {
            if ch == '\u{20E3}' {
                let _ = has_vs;
                consumed += ch.len_utf8();
                return Some(consumed);
            }
        }
        return None;
    }

    if !is_emoji_base_char(first) {
        return None;
    }

    let mut consumed = first.len_utf8();
    loop {
        let rest = &s[consumed..];
        let Some(next) = rest.chars().next() else {
            break;
        };
        if matches!(next, '\u{FE0E}' | '\u{FE0F}') || is_skin_tone_modifier(next) {
            consumed += next.len_utf8();
            continue;
        }
        if next == '\u{200D}' {
            let after_zwj = &s[consumed + next.len_utf8()..];
            if let Some(joined) = after_zwj.chars().next() {
                if is_emoji_base_char(joined) || is_regional_indicator(joined) {
                    consumed += next.len_utf8() + joined.len_utf8();
                    continue;
                }
            }
        }
        break;
    }

    Some(consumed)
}

/// Extracts up to `max_urls` unique `http://`/`https://` URLs outside code blocks,
/// inline code, and custom emoji tags, excluding `/assets/user/att_*` attachments
/// and direct standalone media/GIF URLs.
pub fn extract_previewable_urls(content: &str, max_urls: usize) -> Vec<String> {
    if max_urls == 0 || content.is_empty() {
        return Vec::new();
    }

    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    let trimmed_content = content.trim();
    let standalone_gif = !trimmed_content.contains(char::is_whitespace)
        && matches!(
            classify_gif_or_video_url(trimmed_content),
            Some(MediaUrlKind::DirectGif)
        );
    if standalone_gif {
        return urls;
    }

    let blocks = parse_message_blocks(content);
    for block in blocks {
        if let MessageBlock::Paragraph(segments) = block {
            for seg in segments {
                let candidate = match seg {
                    InlineSegment::Link { url, .. } => Some(url),
                    _ => None,
                };
                if let Some(url) = candidate {
                    let lower = url.to_ascii_lowercase();
                    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                        continue;
                    }
                    if lower.contains("/assets/user/att_") || is_media_or_attachment_url(&url) {
                        continue;
                    }
                    if seen.insert(url.clone()) {
                        urls.push(url);
                        if urls.len() >= max_urls {
                            return urls;
                        }
                    }
                }
            }
        }
    }

    urls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_code_blocks_with_and_without_lang_and_eof() {
        let msg = "Antes\n```rust\nfn main() {}\n```\nMeio\n```\nplain\n```\nFim\n```py\nunclosed";
        let blocks = parse_message_blocks(msg);
        assert_eq!(
            blocks,
            vec![
                MessageBlock::Paragraph(vec![InlineSegment::Text {
                    text: "Antes".into(),
                    bold: false,
                    italic: false,
                    strikethrough: false,
                    code: false,
                }]),
                MessageBlock::CodeBlock {
                    lang: Some("rust".into()),
                    code: "fn main() {}".into(),
                },
                MessageBlock::Paragraph(vec![InlineSegment::Text {
                    text: "Meio".into(),
                    bold: false,
                    italic: false,
                    strikethrough: false,
                    code: false,
                }]),
                MessageBlock::CodeBlock {
                    lang: None,
                    code: "plain".into(),
                },
                MessageBlock::Paragraph(vec![InlineSegment::Text {
                    text: "Fim".into(),
                    bold: false,
                    italic: false,
                    strikethrough: false,
                    code: false,
                }]),
                MessageBlock::CodeBlock {
                    lang: Some("py".into()),
                    code: "unclosed".into(),
                },
            ]
        );
    }

    #[test]
    fn strips_markers_from_bold_italic_strikethrough_and_inline_code() {
        let blocks = parse_message_blocks("**bold** *italic* _under_ ~~strike~~ `code`");
        assert_eq!(blocks.len(), 1);
        let MessageBlock::Paragraph(segs) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            segs,
            &vec![
                InlineSegment::Text {
                    text: "bold".into(),
                    bold: true,
                    italic: false,
                    strikethrough: false,
                    code: false,
                },
                InlineSegment::Text {
                    text: " ".into(),
                    bold: false,
                    italic: false,
                    strikethrough: false,
                    code: false,
                },
                InlineSegment::Text {
                    text: "italic".into(),
                    bold: false,
                    italic: true,
                    strikethrough: false,
                    code: false,
                },
                InlineSegment::Text {
                    text: " ".into(),
                    bold: false,
                    italic: false,
                    strikethrough: false,
                    code: false,
                },
                InlineSegment::Text {
                    text: "under".into(),
                    bold: false,
                    italic: true,
                    strikethrough: false,
                    code: false,
                },
                InlineSegment::Text {
                    text: " ".into(),
                    bold: false,
                    italic: false,
                    strikethrough: false,
                    code: false,
                },
                InlineSegment::Text {
                    text: "strike".into(),
                    bold: false,
                    italic: false,
                    strikethrough: true,
                    code: false,
                },
                InlineSegment::Text {
                    text: " ".into(),
                    bold: false,
                    italic: false,
                    strikethrough: false,
                    code: false,
                },
                InlineSegment::Text {
                    text: "code".into(),
                    bold: false,
                    italic: false,
                    strikethrough: false,
                    code: true,
                },
            ]
        );
    }

    #[test]
    fn parses_markdown_links_and_bare_links() {
        let blocks = parse_message_blocks(
            "Veja [ZeroVC](https://zerovc.xyz) e https://example.com/path.",
        );
        let MessageBlock::Paragraph(segs) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            segs[1],
            InlineSegment::Link {
                label: "ZeroVC".into(),
                url: "https://zerovc.xyz".into(),
            }
        );
        assert_eq!(
            segs[3],
            InlineSegment::Link {
                label: "https://example.com/path".into(),
                url: "https://example.com/path".into(),
            }
        );
    }

    #[test]
    fn parses_spoilers_with_sequential_ids() {
        let blocks = parse_message_blocks("A ||segredo 1|| e ||segredo 2||");
        let MessageBlock::Paragraph(segs) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            segs[1],
            InlineSegment::Spoiler {
                id: 0,
                text: "segredo 1".into(),
            }
        );
        assert_eq!(
            segs[3],
            InlineSegment::Spoiler {
                id: 1,
                text: "segredo 2".into(),
            }
        );
    }

    #[test]
    fn parses_custom_emojis_and_shortcodes() {
        let blocks = parse_message_blocks(
            "<:pepe:https://cdn.zerovc.xyz/pepe.png> <a:dance:https://cdn.zerovc.xyz/dance.gif> :custom_smile:",
        );
        let MessageBlock::Paragraph(segs) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            segs[0],
            InlineSegment::CustomEmoji {
                name: "pepe".into(),
                url: Some("https://cdn.zerovc.xyz/pepe.png".into()),
            }
        );
        assert_eq!(
            segs[2],
            InlineSegment::CustomEmoji {
                name: "dance".into(),
                url: Some("https://cdn.zerovc.xyz/dance.gif".into()),
            }
        );
        assert_eq!(
            segs[4],
            InlineSegment::CustomEmoji {
                name: "custom_smile".into(),
                url: None,
            }
        );
    }

    #[test]
    fn parses_mentions_and_channels() {
        let blocks = parse_message_blocks(
            "@everyone @here @thiago <@123> <@&456> #geral <#789> email@test.com",
        );
        let MessageBlock::Paragraph(segs) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(segs.contains(&InlineSegment::Mention(MentionKind::Everyone)));
        assert!(segs.contains(&InlineSegment::Mention(MentionKind::Here)));
        assert!(segs.contains(&InlineSegment::Mention(MentionKind::User("thiago".into()))));
        assert!(segs.contains(&InlineSegment::Mention(MentionKind::User("123".into()))));
        assert!(segs.contains(&InlineSegment::Mention(MentionKind::Role("456".into()))));
        assert!(segs.contains(&InlineSegment::Mention(MentionKind::Channel("geral".into()))));
        assert!(segs.contains(&InlineSegment::Mention(MentionKind::Channel("789".into()))));
        assert!(segs.iter().any(|s| matches!(
            s,
            InlineSegment::Text { text, .. } if text.contains("email@test.com")
        )));
    }

    #[test]
    fn parses_inline_attachment_urls() {
        let blocks = parse_message_blocks(
            "Anexo: /assets/user/att_abc123.pdf?name=doc.pdf&size=1024",
        );
        let MessageBlock::Paragraph(segs) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            segs[1],
            InlineSegment::InlineAttachmentUrl(
                "/assets/user/att_abc123.pdf?name=doc.pdf&size=1024".into()
            )
        );
    }

    #[test]
    fn detects_jumboji_messages() {
        let known: HashSet<&str> = ["pepe", "hype"].into_iter().collect();
        assert!(is_jumboji_only("😀", &known));
        assert!(is_jumboji_only("😀😂 <:pepe:https://x/p.png> :hype:", &known));
        assert!(is_jumboji_only("👨‍👩‍👧‍👦 🇧🇷 👍🏽", &known));
        assert!(!is_jumboji_only("", &known));
        assert!(!is_jumboji_only("😀 oi", &known));
        assert!(!is_jumboji_only(":unknown:", &known));

        let twenty_seven = "😀 ".repeat(27);
        let twenty_eight = "😀 ".repeat(28);
        assert!(is_jumboji_only(&twenty_seven, &known));
        assert!(!is_jumboji_only(&twenty_eight, &known));
    }

    #[test]
    fn extracts_previewable_urls_and_classifies_media() {
        let msg = "```https://ignored.com``` `https://also-ignored.com` \
            /assets/user/att_123.zip https://media.tenor.com/abc.gif \
            https://youtu.be/dQw4w9WgXcQ https://github.com/zerovc/zerovc \
            https://example.com/1 https://example.com/2";
        let urls = extract_previewable_urls(msg, 3);
        assert_eq!(
            urls,
            vec![
                "https://youtu.be/dQw4w9WgXcQ",
                "https://github.com/zerovc/zerovc",
                "https://example.com/1",
            ]
        );
        assert_eq!(
            classify_gif_or_video_url("https://tenor.com/view/cat-123"),
            Some(MediaUrlKind::SmartGifTenor)
        );
        assert_eq!(
            classify_gif_or_video_url("https://giphy.com/gifs/abc"),
            Some(MediaUrlKind::SmartGifGiphy)
        );
        assert_eq!(
            classify_gif_or_video_url("https://klipy.com/gifs/abc"),
            Some(MediaUrlKind::SmartGifKlipy)
        );
        assert_eq!(
            classify_gif_or_video_url("https://youtube.com/watch?v=123"),
            Some(MediaUrlKind::YouTube)
        );
    }
}
