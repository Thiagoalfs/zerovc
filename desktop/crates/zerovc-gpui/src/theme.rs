use gpui::{
    div, img, px, rgb, rgba, svg, Div, ElementId, FontWeight, InteractiveElement, KeyDownEvent,
    ObjectFit, ParentElement, Rgba, SharedString, Stateful, Styled, StyledImage, Svg,
};
use zerovc_core::types::UserStatus;

// ZeroVC Dark Palette (aligned with client/src/stores/settingsStore.ts)
pub const BG_DARKEST: u32 = 0x1e1f22;
pub const BG_DARKER: u32 = 0x2b2d31;
pub const BG_DARK: u32 = 0x313338;
pub const BG_ELEVATED: u32 = 0x383a40;
pub const BG_HOVER: u32 = 0x35373c;
pub const BG_ACTIVE: u32 = 0x404249;

pub const BRAND: u32 = 0x5865f2;
pub const BRAND_HOVER: u32 = 0x4752c4;
pub const SPEAKING_GREEN: u32 = 0x23a55a;
pub const IDLE_YELLOW: u32 = 0xf0b232;
pub const DND_RED: u32 = 0xf23f43;
pub const OFFLINE_GRAY: u32 = 0x80848e;
pub const STREAMER_PURPLE: u32 = 0x593695;

pub const TEXT_PRIMARY: u32 = 0xf2f3f5;
pub const TEXT_SECONDARY: u32 = 0xb5bac1;
pub const TEXT_MUTED: u32 = 0x949ba4;
pub const BORDER_SUBTLE: u32 = 0x00000033;

/// Dynamic color palette resolved from user theme, accent, and high-contrast settings.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ThemePalette {
    pub bg_darkest: u32,
    pub bg_darker: u32,
    pub bg_dark: u32,
    pub bg_elevated: u32,
    pub bg_hover: u32,
    pub bg_active: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub brand: u32,
    pub brand_hover: u32,
    pub border_subtle: u32,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::from_settings("dark", "indigo", false)
    }
}

impl ThemePalette {
    /// Resolves a palette from Electron-compatible theme (`dark`/`oled`/`light`),
    /// accent (`indigo`/`purple`/`emerald`/`rose`/`cyan`/`amber`), and `high_contrast`.
    pub fn from_settings(theme: &str, accent: &str, high_contrast: bool) -> Self {
        let (
            bg_darkest,
            bg_darker,
            bg_dark,
            bg_elevated,
            bg_hover,
            bg_active,
            text_primary,
            text_secondary,
            text_muted,
        ) = match theme {
            "oled" => (
                0x000000,
                0x0a0a0a,
                0x121212,
                0x1c1c1c,
                0x1a1a1a,
                0x262626,
                TEXT_PRIMARY,
                TEXT_SECONDARY,
                TEXT_MUTED,
            ),
            "light" => (
                0xe3e5e8,
                0xf2f3f5,
                0xffffff,
                0xebedef,
                0xe1e3e6,
                0xd4d7dc,
                0x060607,
                0x4e5058,
                0x6d6f78,
            ),
            _ => (
                BG_DARKEST,
                BG_DARKER,
                BG_DARK,
                BG_ELEVATED,
                BG_HOVER,
                BG_ACTIVE,
                TEXT_PRIMARY,
                TEXT_SECONDARY,
                TEXT_MUTED,
            ),
        };

        let (brand, brand_hover) = match accent {
            "purple" => (0xa855f7, 0x9333ea),
            "emerald" => (0x10b981, 0x059669),
            "rose" => (0xf43f5e, 0xe11d48),
            "cyan" => (0x06b6d4, 0x0891b2),
            "amber" => (0xf59e0b, 0xd97706),
            _ => (BRAND, BRAND_HOVER),
        };

        let border_subtle = if high_contrast {
            if theme == "light" {
                0x00000040
            } else {
                0xffffff40
            }
        } else if theme == "oled" {
            0xffffff14
        } else {
            BORDER_SUBTLE
        };

        Self {
            bg_darkest,
            bg_darker,
            bg_dark,
            bg_elevated,
            bg_hover,
            bg_active,
            text_primary,
            text_secondary,
            text_muted,
            brand,
            brand_hover,
            border_subtle,
        }
    }
}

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

/// Platform emoji font family that GPUI 0.2.2 can rasterize reliably.
/// On Linux, `Noto Emoji` (standard TTF) avoids blank glyphs from COLRv1 `Noto Color Emoji`.
pub fn emoji_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Apple Color Emoji"
    }
    #[cfg(target_os = "windows")]
    {
        "Segoe UI Emoji"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Noto Emoji"
    }
}

/// Builds a crisp vector SVG icon from `EmbeddedAssets`.
pub fn svg_icon(path: &'static str, size_px: f32, color: Rgba) -> Svg {
    svg()
        .path(path)
        .size(px(size_px))
        .text_color(color)
        .flex_shrink_0()
}

fn button_colors(active: bool, danger: bool) -> (Rgba, Rgba, Rgba) {
    let bg = if danger {
        rgba((DND_RED << 8) | 0x2e)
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
        rgba((DND_RED << 8) | 0x44)
    } else {
        rgb(BG_HOVER)
    };
    (bg, text, hover_bg)
}

/// Builds a compact interactive SVG icon button for toolbars and user controls.
pub fn svg_icon_button(
    id: impl Into<ElementId>,
    icon_path: &'static str,
    active: bool,
    danger: bool,
) -> Stateful<Div> {
    let (bg, text, hover_bg) = button_colors(active, danger);

    div()
        .id(id)
        .w(px(30.0))
        .h(px(30.0))
        .rounded(px(6.0))
        .bg(bg)
        .text_color(text)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(rgb(TEXT_PRIMARY)))
        .child(svg_icon(icon_path, 16.0, text))
}

/// Builds a 40px circular interactive SVG icon button for voice/call controls and modal close buttons.
pub fn icon_circle_button(
    id: impl Into<ElementId>,
    icon_path: &'static str,
    active: bool,
    danger: bool,
) -> Stateful<Div> {
    let bg = if danger {
        rgb(DND_RED)
    } else if active {
        rgb(BG_ACTIVE)
    } else {
        rgb(BG_ELEVATED)
    };
    let text = if danger || active {
        rgb(TEXT_PRIMARY)
    } else {
        rgb(TEXT_SECONDARY)
    };
    let hover_bg = if danger {
        rgba((DND_RED << 8) | 0xd9)
    } else {
        rgb(BG_HOVER)
    };

    div()
        .id(id)
        .w(px(40.0))
        .h(px(40.0))
        .rounded_full()
        .bg(bg)
        .text_color(text)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(rgb(TEXT_PRIMARY)))
        .child(svg_icon(icon_path, 18.0, text))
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

fn delete_last_word(buf: &mut String) {
    while buf.chars().last().is_some_and(char::is_whitespace) {
        buf.pop();
    }
    while buf.chars().last().is_some_and(|c| !c.is_whitespace()) {
        buf.pop();
    }
}

fn push_filtered_text(buf: &mut String, text: &str, max_len: usize) {
    let mut count = buf.chars().count();
    for ch in text.chars() {
        if count >= max_len {
            break;
        }
        if !ch.is_control() {
            buf.push(ch);
            count += 1;
        }
    }
}

/// Applies single-line text input key events including `Ctrl+Backspace` word-delete;
/// returns `true` if Enter was pressed.
pub fn handle_text_input_key(buf: &mut String, ev: &KeyDownEvent) -> bool {
    handle_text_input_key_with_clipboard(buf, ev, usize::MAX, None)
}

/// Applies single-line text input key events with `Ctrl+V`/`Cmd+V` clipboard paste,
/// `Ctrl+Backspace` word-delete, and a `max_len` character cap; returns `true` if Enter was pressed.
pub fn handle_text_input_key_with_clipboard(
    buf: &mut String,
    ev: &KeyDownEvent,
    max_len: usize,
    clipboard_text: Option<&str>,
) -> bool {
    let key = ev.keystroke.key.as_str();
    let mods = &ev.keystroke.modifiers;
    if key == "enter" {
        return true;
    }
    if key == "backspace" {
        if mods.control || mods.platform {
            delete_last_word(buf);
        } else {
            buf.pop();
        }
        return false;
    }
    if key == "escape" {
        buf.clear();
        return false;
    }
    if (mods.control || mods.platform) && !mods.alt && key.eq_ignore_ascii_case("v") {
        if let Some(text) = clipboard_text {
            push_filtered_text(buf, text, max_len);
        }
        return false;
    }
    if mods.control || mods.alt || mods.platform {
        return false;
    }
    if let Some(ch_str) = ev.keystroke.key_char.as_deref() {
        push_filtered_text(buf, ch_str, max_len);
    } else if key.chars().count() == 1 {
        push_filtered_text(buf, key, max_len);
    } else if key == "space" {
        push_filtered_text(buf, " ", max_len);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_palette_matches_settings_variants() {
        let dark = ThemePalette::from_settings("dark", "indigo", false);
        assert_eq!(dark.bg_darkest, 0x1e1f22);
        assert_eq!(dark.brand, 0x5865f2);
        assert_eq!(dark.border_subtle, 0x00000033);

        let oled = ThemePalette::from_settings("oled", "emerald", true);
        assert_eq!(oled.bg_darkest, 0x000000);
        assert_eq!(oled.brand, 0x10b981);
        assert_eq!(oled.border_subtle, 0xffffff40);

        let light = ThemePalette::from_settings("light", "rose", true);
        assert_eq!(light.bg_dark, 0xffffff);
        assert_eq!(light.text_primary, 0x060607);
        assert_eq!(light.brand, 0xf43f5e);
        assert_eq!(light.border_subtle, 0x00000040);
    }

    #[test]
    fn text_helpers_handle_word_delete_and_paste_cap() {
        let mut s = String::from("hello world  ");
        delete_last_word(&mut s);
        assert_eq!(s, "hello ");

        push_filtered_text(&mut s, "abc\ndef", 9);
        assert_eq!(s, "hello abc");
    }
}
