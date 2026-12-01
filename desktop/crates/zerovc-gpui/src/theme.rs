use gpui::{
    div, img, px, rgb, rgba, Div, ElementId, FontWeight, InteractiveElement, KeyDownEvent,
    ObjectFit, ParentElement, Rgba, SharedString, Stateful, Styled, StyledImage,
};
use zerovc_core::types::UserStatus;

// ZeroVC Dark Palette
pub const BG_DARKEST: u32 = 0x111214;
pub const BG_DARKER: u32 = 0x1e1f22;
pub const BG_DARK: u32 = 0x2b2d31;
pub const BG_ELEVATED: u32 = 0x313338;
pub const BG_HOVER: u32 = 0x35373c;
pub const BG_ACTIVE: u32 = 0x404249;
pub const BG_USER_BAR: u32 = 0x232428;

pub const BRAND: u32 = 0x5865f2;
pub const BRAND_HOVER: u32 = 0x4752c4;
pub const SPEAKING_GREEN: u32 = 0x23a55a;
pub const IDLE_YELLOW: u32 = 0xf0b232;
pub const DND_RED: u32 = 0xda373c;
pub const OFFLINE_GRAY: u32 = 0x80848e;
pub const STREAMER_PURPLE: u32 = 0x593695;

pub const TEXT_PRIMARY: u32 = 0xf2f3f5;
pub const TEXT_SECONDARY: u32 = 0xb5bac1;
pub const TEXT_MUTED: u32 = 0x949ba4;
pub const BORDER_SUBTLE: u32 = 0xffffff14;

const AVATAR_PALETTE: &[u32] = &[
    0x5865f2, 0x23a55a, 0xe67e22, 0xe91e63, 0x9b59b6, 0x1abc9c, 0x3498db,
];

pub fn status_color(status: UserStatus) -> Rgba {
    match status {
        UserStatus::Online => rgb(SPEAKING_GREEN),
        UserStatus::Idle => rgb(IDLE_YELLOW),
        UserStatus::Dnd => rgb(DND_RED),
        UserStatus::Offline => rgb(OFFLINE_GRAY),
    }
}

pub fn status_label(status: UserStatus) -> &'static str {
    match status {
        UserStatus::Online => "Disponível",
        UserStatus::Idle => "Ausente",
        UserStatus::Dnd => "Não perturbe",
        UserStatus::Offline => "Offline",
    }
}

pub fn initials_for(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "?".to_string();
    }
    let mut parts = trimmed.split_whitespace();
    let first = parts.next().and_then(|s| s.chars().next());
    let second = parts.next().and_then(|s| s.chars().next());
    match (first, second) {
        (Some(a), Some(b)) => format!("{}{}", a.to_uppercase(), b.to_uppercase()),
        (Some(a), None) => a.to_uppercase().to_string(),
        _ => "?".to_string(),
    }
}

pub fn avatar_accent(name: &str) -> u32 {
    let hash = name
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    AVATAR_PALETTE[hash % AVATAR_PALETTE.len()]
}

/// Resolves relative media URLs (`/assets/...`, `/uploads/...`) against `base_url`
/// (falling back to `DEFAULT_SERVER_URL`), leaving absolute URLs untouched.
pub fn resolve_media_url(base_url: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("file://")
    {
        return trimmed.to_string();
    }
    let base = base_url.trim().trim_end_matches('/');
    let base = if base.is_empty() {
        zerovc_core::api::DEFAULT_SERVER_URL
    } else {
        base
    };
    if trimmed.starts_with("//") {
        let scheme = base.split("://").next().unwrap_or("https");
        return format!("{scheme}:{trimmed}");
    }
    if trimmed.starts_with('/') {
        format!("{base}{trimmed}")
    } else {
        format!("{base}/{trimmed}")
    }
}

/// Builds a circular avatar with optional 2px `#23a55a` speaking ring and optional status indicator dot.
pub fn avatar_circle(
    name: &str,
    avatar_url: Option<&str>,
    size_px: f32,
    is_speaking: bool,
    status: Option<UserStatus>,
) -> Div {
    let initials = initials_for(name);
    let accent = avatar_accent(name);
    let font_size = (size_px * 0.38).max(10.0);

    let mut inner = div()
        .size_full()
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(accent))
        .flex()
        .items_center()
        .justify_center()
        .relative()
        .child(
            div()
                .text_color(rgb(TEXT_PRIMARY))
                .text_size(px(font_size))
                .font_weight(FontWeight::SEMIBOLD)
                .child(initials),
        );

    if let Some(url) = avatar_url.map(str::trim).filter(|u| !u.is_empty()) {
        let resolved = resolve_media_url(zerovc_core::api::DEFAULT_SERVER_URL, url);
        inner = inner.child(
            img(resolved)
                .absolute()
                .inset_0()
                .size_full()
                .rounded_full()
                .object_fit(ObjectFit::Cover),
        );
    }

    let mut outer = div()
        .relative()
        .w(px(size_px))
        .h(px(size_px))
        .rounded_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(inner);

    if is_speaking {
        outer = outer.border_2().border_color(rgb(SPEAKING_GREEN));
    }

    if let Some(st) = status {
        let dot_size = (size_px * 0.34).clamp(8.0, 14.0);
        outer = outer.child(
            div()
                .absolute()
                .bottom(px(-1.0))
                .right(px(-1.0))
                .w(px(dot_size))
                .h(px(dot_size))
                .rounded_full()
                .bg(status_color(st))
                .border_2()
                .border_color(rgb(BG_DARKER)),
        );
    }

    outer
}

/// Builds a compact interactive icon button for toolbars and user controls.
pub fn icon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    danger: bool,
) -> Stateful<Div> {
    let bg = if danger {
        rgba(0xda373c2e)
    } else if active {
        rgb(BG_ACTIVE)
    } else {
        rgba(0x00000000)
    };
    let text = if danger {
        rgb(DND_RED)
    } else if active {
        rgb(TEXT_PRIMARY)
    } else {
        rgb(TEXT_SECONDARY)
    };
    let hover_bg = if danger {
        rgba(0xda373c44)
    } else {
        rgb(BG_HOVER)
    };

    div()
        .id(id)
        .w(px(30.0))
        .h(px(30.0))
        .rounded(px(6.0))
        .bg(bg)
        .text_color(text)
        .text_sm()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(rgb(TEXT_PRIMARY)))
        .child(label.into())
}

/// Builds a rounded pill badge for status tags, counts, and streamer/update indicators.
pub fn pill_badge(label: impl Into<SharedString>, bg_hex: u32, text_hex: u32) -> Div {
    div()
        .px(px(8.0))
        .py(px(2.0))
        .rounded_full()
        .bg(rgb(bg_hex))
        .text_color(rgb(text_hex))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(label.into())
}

/// Applies simple single-line text input key events; returns `true` if Enter was pressed.
pub fn handle_text_input_key(buf: &mut String, ev: &KeyDownEvent) -> bool {
    let key = ev.keystroke.key.as_str();
    if key == "enter" {
        return true;
    }
    if key == "backspace" {
        buf.pop();
        return false;
    }
    if key == "escape" {
        buf.clear();
        return false;
    }
    if ev.keystroke.modifiers.control
        || ev.keystroke.modifiers.alt
        || ev.keystroke.modifiers.platform
    {
        return false;
    }
    if let Some(ch_str) = ev.keystroke.key_char.as_deref() {
        for ch in ch_str.chars() {
            if !ch.is_control() {
                buf.push(ch);
            }
        }
    } else if key.chars().count() == 1 {
        if let Some(ch) = key.chars().next() {
            if !ch.is_control() {
                buf.push(ch);
            }
        }
    } else if key == "space" {
        buf.push(' ');
    }
    false
}
