use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use zerovc_core::types::{Channel, ChannelType, Message, User};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedSearchQuery {
    pub from_authors: Vec<String>,
    pub in_channels: Vec<String>,
    pub has_types: Vec<String>,
    pub mentions_users: Vec<String>,
    pub is_pinned: Option<bool>,
    pub before_date: Option<NaiveDate>,
    pub after_date: Option<NaiveDate>,
    pub during_date: Option<String>,
    pub free_text: String,
    pub raw_query: String,
}

impl ParsedSearchQuery {
    pub fn has_any_filter(&self) -> bool {
        !self.from_authors.is_empty()
            || !self.in_channels.is_empty()
            || !self.has_types.is_empty()
            || !self.mentions_users.is_empty()
            || self.is_pinned.is_some()
            || self.before_date.is_some()
            || self.after_date.is_some()
            || self.during_date.is_some()
            || !self.free_text.is_empty()
    }

    pub fn active_filter_count(&self) -> usize {
        self.from_authors.len()
            + self.in_channels.len()
            + self.has_types.len()
            + self.mentions_users.len()
            + usize::from(self.is_pinned.is_some())
            + usize::from(self.before_date.is_some())
            + usize::from(self.after_date.is_some())
            + usize::from(self.during_date.is_some())
    }
}

/// Tokenizes a search query while keeping `"..."` and `'...'` segments intact.
fn tokenize_query(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in query.chars() {
        match quote {
            Some(q) => {
                current.push(ch);
                if ch == q {
                    quote = None;
                }
            }
            None => {
                if ch.is_whitespace() {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else {
                    if ch == '"' || ch == '\'' {
                        quote = Some(ch);
                    }
                    current.push(ch);
                }
            }
        }
    }

    if !current.is_empty() {
        tokens.push(current);
    }

    tokens
}

fn clean_tag_value(val: &str) -> String {
    let trimmed = val.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].trim().to_string()
    } else {
        trimmed.trim_matches(['"', '\'']).trim().to_string()
    }
}

fn normalize_has_type(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let normalized = match raw {
        "imagem" | "image" | "foto" | "photo" | "img" => "image",
        "video" | "vídeo" | "vid" => "video",
        "audio" | "áudio" | "voz" | "sound" | "som" | "voice" => "audio",
        "arquivo" | "file" | "documento" | "doc" | "anexo" | "attachment" => "file",
        "link" | "url" | "site" => "link",
        "reacao" | "reação" | "reaction" | "react" => "reaction",
        "fixado" | "pinned" | "pin" => "pinned",
        other => other,
    };
    Some(normalized.to_string())
}

fn parse_filter_date(val: &str) -> Option<NaiveDate> {
    if val.is_empty() {
        return None;
    }
    NaiveDate::parse_from_str(val, "%Y-%m-%d")
        .ok()
        .or_else(|| {
            DateTime::parse_from_rfc3339(val)
                .ok()
                .map(|dt| dt.with_timezone(&Utc).date_naive())
        })
}

/// Parses a search query string containing advanced filter tags.
/// Supports both Portuguese and English syntax (e.g. `de:` / `from:`, `tem:` / `has:`).
pub fn parse_search_query(query: &str) -> ParsedSearchQuery {
    let mut result = ParsedSearchQuery {
        raw_query: query.to_string(),
        ..Default::default()
    };

    if query.trim().is_empty() {
        return result;
    }

    let tokens = tokenize_query(query);
    let mut free_text_words = Vec::new();

    for token in tokens {
        let lower = token.to_lowercase();

        if let Some(colon_idx) = token.find(':') {
            let prefix = &lower[..=colon_idx];
            let raw_after = &token[colon_idx + 1..];

            match prefix {
                "de:" | "from:" => {
                    let val = clean_tag_value(raw_after).to_lowercase();
                    let val = val.strip_prefix('@').unwrap_or(&val).to_string();
                    if !val.is_empty() {
                        result.from_authors.push(val);
                    }
                    continue;
                }
                "em:" | "in:" => {
                    let val = clean_tag_value(raw_after).to_lowercase();
                    let val = val.strip_prefix('#').unwrap_or(&val).to_string();
                    if !val.is_empty() {
                        result.in_channels.push(val);
                    }
                    continue;
                }
                "menciona:" | "mentions:" => {
                    let val = clean_tag_value(raw_after).to_lowercase();
                    let val = val.strip_prefix('@').unwrap_or(&val).to_string();
                    if !val.is_empty() {
                        result.mentions_users.push(val);
                    }
                    continue;
                }
                "tem:" | "has:" => {
                    let raw_val = clean_tag_value(raw_after).to_lowercase();
                    if let Some(normalized) = normalize_has_type(&raw_val) {
                        result.has_types.push(normalized);
                    }
                    continue;
                }
                "fixado:" | "pinned:" => {
                    let val = clean_tag_value(raw_after).to_lowercase();
                    match val.as_str() {
                        "sim" | "true" | "1" | "yes" => result.is_pinned = Some(true),
                        "nao" | "não" | "false" | "0" | "no" => result.is_pinned = Some(false),
                        _ => {}
                    }
                    continue;
                }
                "antes:" | "before:" => {
                    let val = clean_tag_value(raw_after);
                    if let Some(date) = parse_filter_date(&val) {
                        result.before_date = Some(date);
                    }
                    continue;
                }
                "depois:" | "after:" => {
                    let val = clean_tag_value(raw_after);
                    if let Some(date) = parse_filter_date(&val) {
                        result.after_date = Some(date);
                    }
                    continue;
                }
                "durante:" | "during:" => {
                    let val = clean_tag_value(raw_after);
                    if !val.is_empty() {
                        result.during_date = Some(val);
                    }
                    continue;
                }
                _ => {}
            }
        }

        let cleaned = clean_tag_value(&token);
        if !cleaned.is_empty() {
            free_text_words.push(cleaned);
        }
    }

    result.free_text = free_text_words.join(" ").trim().to_string();
    result
}

fn has_extension(text: &str, exts: &[&str]) -> bool {
    let lower = text.to_lowercase();
    let without_query = lower.split('?').next().unwrap_or(&lower);
    exts.iter()
        .any(|ext| without_query.ends_with(&format!(".{ext}")))
}

fn contains_url_with_extension(content: &str, exts: &[&str]) -> bool {
    let lower = content.to_lowercase();
    for token in lower.split_whitespace() {
        if token.starts_with("http://") || token.starts_with("https://") {
            let trimmed = token.trim_end_matches([')', ']', ',', '.', ';']);
            if has_extension(trimmed, exts) {
                return true;
            }
        }
    }
    false
}

fn contains_markdown_image(content: &str) -> bool {
    let mut rest = content;
    while let Some(start) = rest.find("![") {
        let after_bang = &rest[start + 2..];
        if let Some(mid) = after_bang.find("](") {
            let after_mid = &after_bang[mid + 2..];
            if after_mid.contains(')') {
                return true;
            }
        }
        rest = &rest[start + 2..];
    }
    false
}

fn contains_http_link(content: &str) -> bool {
    content.split_whitespace().any(|word| {
        let lower = word.to_lowercase();
        (lower.starts_with("http://") && lower.len() > "http://".len())
            || (lower.starts_with("https://") && lower.len() > "https://".len())
    })
}

fn parse_message_timestamp(created_at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(created_at)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn parse_message_date(created_at: &str) -> Option<NaiveDate> {
    parse_message_timestamp(created_at)
        .map(|dt| dt.date_naive())
        .or_else(|| NaiveDate::parse_from_str(created_at, "%Y-%m-%d").ok())
}

/// Filters a slice of messages based on the parsed search query.
pub fn filter_messages(
    messages: &[Message],
    parsed: &ParsedSearchQuery,
    channel_names: Option<&HashMap<String, String>>,
) -> Vec<Message> {
    if messages.is_empty() {
        return Vec::new();
    }

    if !parsed.has_any_filter() {
        return messages.to_vec();
    }

    let free_text_lower = parsed.free_text.to_lowercase();

    messages
        .iter()
        .filter(|msg| {
            // 1. Author Filter
            if !parsed.from_authors.is_empty() {
                let author_username = msg.author.username.to_lowercase();
                let author_display = msg
                    .author
                    .display_name
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase();
                let matches_author = parsed.from_authors.iter().any(|target| {
                    author_username.contains(target) || author_display.contains(target)
                });
                if !matches_author {
                    return false;
                }
            }

            // 2. Channel Filter
            if !parsed.in_channels.is_empty() {
                let channel_name = channel_names.and_then(|map| {
                    msg.channel_id
                        .as_deref()
                        .and_then(|id| map.get(id))
                        .map(|name| name.to_lowercase())
                });
                let matches_channel = match channel_name {
                    Some(name) => parsed
                        .in_channels
                        .iter()
                        .any(|target| name.contains(target)),
                    None => false,
                };
                if !matches_channel {
                    return false;
                }
            }

            // 3. Mentions Filter
            if !parsed.mentions_users.is_empty() {
                let content_lower = msg.content.to_lowercase();
                let matches_mention = parsed.mentions_users.iter().any(|target| {
                    content_lower.contains(&format!("@{target}")) || content_lower.contains(target)
                });
                if !matches_mention {
                    return false;
                }
            }

            // 4. Has Attachment / Media Filter
            if !parsed.has_types.is_empty() {
                for has_type in &parsed.has_types {
                    match has_type.as_str() {
                        "image" => {
                            let has_img_attachment = msg.attachments.iter().any(|a| {
                                a.content_type.starts_with("image/")
                                    || has_extension(
                                        &a.url,
                                        &["png", "jpg", "jpeg", "gif", "webp", "svg"],
                                    )
                                    || has_extension(
                                        &a.filename,
                                        &["png", "jpg", "jpeg", "gif", "webp", "svg"],
                                    )
                            });
                            let has_img_markdown = contains_markdown_image(&msg.content)
                                || contains_url_with_extension(
                                    &msg.content,
                                    &["png", "jpg", "jpeg", "gif", "webp"],
                                );
                            if !has_img_attachment && !has_img_markdown {
                                return false;
                            }
                        }
                        "video" => {
                            let has_vid_attachment = msg.attachments.iter().any(|a| {
                                a.content_type.starts_with("video/")
                                    || has_extension(&a.url, &["mp4", "webm", "mov", "m4v"])
                                    || has_extension(&a.filename, &["mp4", "webm", "mov", "m4v"])
                            });
                            let content_lower = msg.content.to_lowercase();
                            let has_vid_url =
                                contains_url_with_extension(&msg.content, &["mp4", "webm", "mov"])
                                    || content_lower.contains("youtube.com")
                                    || content_lower.contains("youtu.be");
                            if !has_vid_attachment && !has_vid_url {
                                return false;
                            }
                        }
                        "audio" => {
                            let has_audio = msg.attachments.iter().any(|a| {
                                a.content_type.starts_with("audio/")
                                    || has_extension(
                                        &a.filename,
                                        &["mp3", "wav", "ogg", "m4a", "webm"],
                                    )
                            }) || msg.content.starts_with("[Áudio]");
                            if !has_audio {
                                return false;
                            }
                        }
                        "file" => {
                            if msg.attachments.is_empty() {
                                return false;
                            }
                        }
                        "link" => {
                            if !contains_http_link(&msg.content) {
                                return false;
                            }
                        }
                        "reaction" => {
                            if msg.reactions.is_empty() {
                                return false;
                            }
                        }
                        "pinned" => {
                            if !msg.is_pinned {
                                return false;
                            }
                        }
                        _ => {}
                    }
                }
            }

            // 5. Pinned Filter
            if let Some(expected_pinned) = parsed.is_pinned {
                if msg.is_pinned != expected_pinned {
                    return false;
                }
            }

            // 6. Date Filters
            if parsed.before_date.is_some()
                || parsed.after_date.is_some()
                || parsed.during_date.is_some()
            {
                if let Some(msg_date) = parse_message_date(&msg.created_at) {
                    if let Some(before) = parsed.before_date {
                        if msg_date >= before {
                            return false;
                        }
                    }
                    if let Some(after) = parsed.after_date {
                        if msg_date <= after {
                            return false;
                        }
                    }
                    if let Some(ref during) = parsed.during_date {
                        let iso = msg_date.format("%Y-%m-%d").to_string();
                        if &iso != during {
                            return false;
                        }
                    }
                }
            }

            // 7. Free text query
            if !free_text_lower.is_empty() {
                let content_lower = msg.content.to_lowercase();
                let author_display = msg
                    .author
                    .display_name
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase();
                let author_username = msg.author.username.to_lowercase();
                let match_content = content_lower.contains(&free_text_lower);
                let match_author = author_display.contains(&free_text_lower)
                    || author_username.contains(&free_text_lower);
                if !match_content && !match_author {
                    return false;
                }
            }

            true
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchSortOption {
    Newest,
    Oldest,
    Relevant,
}

impl SearchSortOption {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            SearchSortOption::Newest => "Mais recentes",
            SearchSortOption::Oldest => "Mais antigas",
            SearchSortOption::Relevant => "Mais relevantes",
        }
    }
}

fn timestamp_millis(created_at: &str) -> i64 {
    parse_message_timestamp(created_at)
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

fn score_message(msg: &Message, parsed: &ParsedSearchQuery) -> i64 {
    let mut score: i64 = 0;
    let content = msg.content.to_lowercase();
    let author_u = msg.author.username.to_lowercase();
    let author_d = msg
        .author
        .display_name
        .as_deref()
        .unwrap_or("")
        .to_lowercase();
    let free_text = parsed.free_text.to_lowercase();
    let free_text = free_text.trim();

    if !free_text.is_empty() {
        if content.contains(free_text) {
            score += 50;
            if content == free_text {
                score += 50;
            }
        }
        for word in free_text.split_whitespace() {
            if content.contains(word) {
                score += 10;
            }
            if author_u.contains(word) || author_d.contains(word) {
                score += 15;
            }
        }
    }

    for author in &parsed.from_authors {
        let a = author.to_lowercase();
        if author_u == a || author_d == a {
            score += 30;
        }
    }

    for mention in &parsed.mentions_users {
        let m = mention.to_lowercase();
        if content.contains(&format!("@{m}")) {
            score += 25;
        }
    }

    if msg.is_pinned {
        score += 5;
    }

    if !msg.attachments.is_empty() {
        score += 5;
    }

    score
}

/// Sorts filtered search results according to the selected option.
pub fn sort_filtered_messages(
    mut messages: Vec<Message>,
    sort: SearchSortOption,
    parsed: &ParsedSearchQuery,
) -> Vec<Message> {
    if messages.len() <= 1 {
        return messages;
    }

    match sort {
        SearchSortOption::Newest => {
            messages.sort_by(|a, b| {
                timestamp_millis(&b.created_at).cmp(&timestamp_millis(&a.created_at))
            });
        }
        SearchSortOption::Oldest => {
            messages.sort_by(|a, b| {
                timestamp_millis(&a.created_at).cmp(&timestamp_millis(&b.created_at))
            });
        }
        SearchSortOption::Relevant => {
            messages.sort_by(|a, b| {
                let score_a = score_message(a, parsed);
                let score_b = score_message(b, parsed);
                score_b
                    .cmp(&score_a)
                    .then_with(|| timestamp_millis(&b.created_at).cmp(&timestamp_millis(&a.created_at)))
            });
        }
    }

    messages
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSuggestion {
    pub label: String,
    pub detail: String,
    pub insert_token: String,
    pub appends_space: bool,
}

fn format_token_value(prefix: &str, value: &str) -> String {
    if value.contains(' ') {
        format!("{prefix}\"{value}\"")
    } else {
        format!("{prefix}{value}")
    }
}

/// Computes autocomplete suggestions for the active trailing token in `query`.
pub fn compute_search_suggestions(
    query: &str,
    members: &[User],
    channels: &[Channel],
    is_guild: bool,
) -> Vec<SearchSuggestion> {
    let trailing_whitespace = query.ends_with(char::is_whitespace);
    let last_token = if trailing_whitespace {
        ""
    } else {
        query.split_whitespace().last().unwrap_or("")
    };
    let lower = last_token.to_lowercase();

    if let Some(colon_idx) = last_token.find(':') {
        let prefix_lower = &lower[..=colon_idx];
        let prefix_exact = &last_token[..=colon_idx];
        let raw_val = &last_token[colon_idx + 1..];

        match prefix_lower {
            "de:" | "from:" | "menciona:" | "mentions:" => {
                let filter_val = raw_val.trim_start_matches('@').to_lowercase();
                return members
                    .iter()
                    .filter(|m| {
                        if filter_val.is_empty() {
                            return true;
                        }
                        let u = m.username.to_lowercase();
                        let d = m
                            .display_name
                            .as_deref()
                            .unwrap_or("")
                            .to_lowercase();
                        u.contains(&filter_val) || d.contains(&filter_val)
                    })
                    .take(6)
                    .map(|m| SearchSuggestion {
                        label: m
                            .display_name
                            .clone()
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| m.username.clone()),
                        detail: format!("@{}", m.username),
                        insert_token: format_token_value(prefix_exact, &m.username),
                        appends_space: true,
                    })
                    .collect();
            }
            "em:" | "in:" if is_guild => {
                let filter_val = raw_val.trim_start_matches('#').to_lowercase();
                return channels
                    .iter()
                    .filter(|c| c.channel_type == ChannelType::Text)
                    .filter(|c| {
                        filter_val.is_empty() || c.name.to_lowercase().contains(&filter_val)
                    })
                    .take(6)
                    .map(|c| SearchSuggestion {
                        label: format!("#{}", c.name),
                        detail: c
                            .topic
                            .clone()
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| "Canal de texto".to_string()),
                        insert_token: format_token_value(prefix_exact, &c.name),
                        appends_space: true,
                    })
                    .collect();
            }
            "tem:" | "has:" => {
                let filter_val = raw_val.to_lowercase();
                let options = [
                    ("imagem", "Fotos, GIFs e imagens"),
                    ("video", "Vídeos MP4, WebM e links de vídeo"),
                    ("audio", "Mensagens de voz e áudios"),
                    ("arquivo", "Documentos e anexos em geral"),
                    ("link", "Mensagens contendo links externos"),
                    ("reacao", "Mensagens com reações de emoji"),
                    ("fixado", "Mensagens fixadas"),
                ];
                return options
                    .into_iter()
                    .filter(|(val, _)| filter_val.is_empty() || val.contains(&filter_val))
                    .map(|(val, desc)| SearchSuggestion {
                        label: val.to_string(),
                        detail: desc.to_string(),
                        insert_token: format!("{prefix_exact}{val}"),
                        appends_space: true,
                    })
                    .collect();
            }
            "fixado:" | "pinned:" => {
                let filter_val = raw_val.to_lowercase();
                let options = [
                    ("sim", "Somente mensagens fixadas"),
                    ("nao", "Somente mensagens não fixadas"),
                ];
                return options
                    .into_iter()
                    .filter(|(val, _)| filter_val.is_empty() || val.contains(&filter_val))
                    .map(|(val, desc)| SearchSuggestion {
                        label: val.to_string(),
                        detail: desc.to_string(),
                        insert_token: format!("{prefix_exact}{val}"),
                        appends_space: true,
                    })
                    .collect();
            }
            _ => return Vec::new(),
        }
    }

    let mut prefixes = vec![
        ("de:", "De um usuário específico (usuário)"),
    ];
    if is_guild {
        prefixes.push(("em:", "Enviada em um canal específico (canal)"));
    }
    prefixes.extend([
        ("tem:", "Inclui um tipo de dado (imagem, video, link, arquivo)"),
        ("menciona:", "Menciona um usuário específico (usuário)"),
        ("fixado:", "Mensagens fixadas (sim ou nao)"),
        ("antes:", "Antes de uma data (AAAA-MM-DD)"),
        ("depois:", "Depois de uma data (AAAA-MM-DD)"),
        ("durante:", "Em uma data específica (AAAA-MM-DD)"),
    ]);

    prefixes
        .into_iter()
        .filter(|(tag, _)| lower.is_empty() || tag.starts_with(&lower))
        .map(|(tag, detail)| SearchSuggestion {
            label: tag.to_string(),
            detail: detail.to_string(),
            insert_token: tag.to_string(),
            appends_space: false,
        })
        .collect()
}

/// Applies a selected suggestion to the current query, replacing the active trailing token.
pub fn apply_search_suggestion(query: &str, suggestion: &SearchSuggestion) -> String {
    let trimmed_end = query.trim_end();
    let mut new_query = if trimmed_end.is_empty() {
        suggestion.insert_token.clone()
    } else if query.ends_with(char::is_whitespace) {
        format!("{trimmed_end} {}", suggestion.insert_token)
    } else {
        match trimmed_end.rfind(char::is_whitespace) {
            Some(idx) => {
                let prefix = trimmed_end[..idx].trim_end();
                if prefix.is_empty() {
                    suggestion.insert_token.clone()
                } else {
                    format!("{prefix} {}", suggestion.insert_token)
                }
            }
            None => suggestion.insert_token.clone(),
        }
    };

    if suggestion.appends_space {
        new_query.push(' ');
    }

    new_query
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_user(id: &str, username: &str, display_name: Option<&str>) -> User {
        User {
            id: id.to_string(),
            username: username.to_string(),
            display_name: display_name.map(|s| s.to_string()),
            ..Default::default()
        }
    }

    fn make_message(
        id: &str,
        author: User,
        content: &str,
        created_at: &str,
    ) -> Message {
        Message {
            id: id.to_string(),
            author_id: author.id.clone(),
            author,
            content: content.to_string(),
            created_at: created_at.to_string(),
            ..Default::default()
        }
    }

    fn make_channel(id: &str, name: &str, channel_type: ChannelType) -> Channel {
        Channel {
            id: id.to_string(),
            guild_id: "g1".to_string(),
            name: name.to_string(),
            channel_type,
            ..Default::default()
        }
    }

    #[test]
    fn parse_empty_and_free_text() {
        let empty = parse_search_query("   ");
        assert!(!empty.has_any_filter());
        assert_eq!(empty.active_filter_count(), 0);
        assert_eq!(empty.free_text, "");

        let text = parse_search_query("hello \"world peace\" 'test'");
        assert!(text.has_any_filter());
        assert_eq!(text.active_filter_count(), 0);
        assert_eq!(text.free_text, "hello world peace test");
    }

    #[test]
    fn parse_pt_and_en_prefixes_and_quotes() {
        let q = "de:@Alice from:\"Bob Smith\" em:#geral in:random menciona:@carol mentions:dave tem:imagem has:vídeo fixado:sim antes:2025-05-01 after:2025-01-01 durante:2025-03-15 rust gpui";
        let parsed = parse_search_query(q);

        assert_eq!(parsed.from_authors, vec!["alice", "bob smith"]);
        assert_eq!(parsed.in_channels, vec!["geral", "random"]);
        assert_eq!(parsed.mentions_users, vec!["carol", "dave"]);
        assert_eq!(parsed.has_types, vec!["image", "video"]);
        assert_eq!(parsed.is_pinned, Some(true));
        assert_eq!(
            parsed.before_date,
            Some(NaiveDate::from_ymd_opt(2025, 5, 1).unwrap())
        );
        assert_eq!(
            parsed.after_date,
            Some(NaiveDate::from_ymd_opt(2025, 1, 1).unwrap())
        );
        assert_eq!(parsed.during_date.as_deref(), Some("2025-03-15"));
        assert_eq!(parsed.free_text, "rust gpui");
        assert_eq!(parsed.active_filter_count(), 12);
    }

    #[test]
    fn parse_has_type_normalization() {
        let parsed = parse_search_query(
            "tem:foto tem:áudio tem:anexo tem:url tem:reação tem:pin",
        );
        assert_eq!(
            parsed.has_types,
            vec!["image", "audio", "file", "link", "reaction", "pinned"]
        );
    }

    #[test]
    fn filter_messages_by_author_channel_media_pinned_and_dates() {
        let alice = make_user("u1", "alice", Some("Alice Silva"));
        let bob = make_user("u2", "bob", None);

        let mut m1 = make_message("m1", alice.clone(), "Check https://example.com @bob", "2025-03-15T14:00:00Z");
        m1.channel_id = Some("c1".to_string());
        m1.is_pinned = true;

        let mut m2 = make_message("m2", bob.clone(), "Plain message", "2025-03-10T10:00:00Z");
        m2.channel_id = Some("c2".to_string());

        let messages = vec![m1.clone(), m2.clone()];
        let mut channels = HashMap::new();
        channels.insert("c1".to_string(), "geral".to_string());
        channels.insert("c2".to_string(), "off-topic".to_string());

        let parsed = parse_search_query("de:alice em:geral tem:link menciona:bob fixado:sim durante:2025-03-15");
        let filtered = filter_messages(&messages, &parsed, Some(&channels));
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "m1");

        let after_parsed = parse_search_query("depois:2025-03-10");
        let after_filtered = filter_messages(&messages, &after_parsed, Some(&channels));
        assert_eq!(after_filtered.len(), 1);
        assert_eq!(after_filtered[0].id, "m1");

        let before_parsed = parse_search_query("antes:2025-03-15");
        let before_filtered = filter_messages(&messages, &before_parsed, Some(&channels));
        assert_eq!(before_filtered.len(), 1);
        assert_eq!(before_filtered[0].id, "m2");
    }

    #[test]
    fn sort_messages_newest_oldest_relevant() {
        let alice = make_user("u1", "alice", Some("Alice"));
        let m_old = make_message("1", alice.clone(), "rust", "2025-01-01T10:00:00Z");
        let m_mid = make_message("2", alice.clone(), "hello world", "2025-02-01T10:00:00Z");
        let m_new = make_message("3", alice.clone(), "rust is great", "2025-03-01T10:00:00Z");

        let parsed = parse_search_query("rust");
        let list = vec![m_old.clone(), m_mid.clone(), m_new.clone()];

        let newest = sort_filtered_messages(list.clone(), SearchSortOption::Newest, &parsed);
        assert_eq!(newest.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["3", "2", "1"]);

        let oldest = sort_filtered_messages(list.clone(), SearchSortOption::Oldest, &parsed);
        assert_eq!(oldest.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["1", "2", "3"]);

        let relevant = sort_filtered_messages(list, SearchSortOption::Relevant, &parsed);
        // Exact match "rust" (id 1) scores 50+50+10=110 vs "rust is great" (id 3) 50+10=60
        assert_eq!(relevant.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["1", "3", "2"]);
        assert_eq!(SearchSortOption::Relevant.label(), "Mais relevantes");
    }

    #[test]
    fn suggestions_and_apply_work() {
        let members = vec![
            make_user("u1", "alice", Some("Alice Silva")),
            make_user("u2", "bob smith", None),
        ];
        let channels = vec![
            make_channel("c1", "geral", ChannelType::Text),
            make_channel("c2", "voz", ChannelType::Voice),
        ];

        // Root prefixes in guild vs DM
        let guild_root = compute_search_suggestions("", &members, &channels, true);
        assert!(guild_root.iter().any(|s| s.insert_token == "em:"));
        let dm_root = compute_search_suggestions("", &members, &channels, false);
        assert!(!dm_root.iter().any(|s| s.insert_token == "em:"));

        // Typing partial prefix
        let partial = compute_search_suggestions("hello d", &members, &channels, true);
        assert!(partial.iter().any(|s| s.insert_token == "de:"));
        assert!(partial.iter().any(|s| s.insert_token == "depois:"));
        assert!(partial.iter().any(|s| s.insert_token == "durante:"));

        // Author suggestions
        let author_sugs = compute_search_suggestions("de:bo", &members, &channels, true);
        assert_eq!(author_sugs.len(), 1);
        assert_eq!(author_sugs[0].insert_token, "de:\"bob smith\"");
        assert!(author_sugs[0].appends_space);
        assert_eq!(
            apply_search_suggestion("de:bo", &author_sugs[0]),
            "de:\"bob smith\" "
        );

        // Channel suggestions only include text channels when is_guild is true
        let chan_sugs = compute_search_suggestions("em:", &members, &channels, true);
        assert_eq!(chan_sugs.len(), 1);
        assert_eq!(chan_sugs[0].insert_token, "em:geral");

        // Has & pinned suggestions
        let has_sugs = compute_search_suggestions("tem:im", &members, &channels, false);
        assert_eq!(has_sugs.len(), 1);
        assert_eq!(has_sugs[0].insert_token, "tem:imagem");

        let pin_sugs = compute_search_suggestions("fixado:", &members, &channels, false);
        assert_eq!(pin_sugs.len(), 2);
    }
}
