use gpui::{
    div, img, px, rgb, rgba, svg, AnyElement, Context, Div, ElementId, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit,
    ParentElement, Rgba, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled,
    StyledImage, Svg,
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
    pub is_light: bool,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::from_settings("dark", "indigo", false)
    }
}

thread_local! {
    static ACTIVE_PALETTE: std::cell::Cell<ThemePalette> =
        std::cell::Cell::new(ThemePalette::default());
}

/// Updates the active UI thread palette whenever user theme/accent/contrast changes.
pub fn set_active_palette(palette: ThemePalette) {
    ACTIVE_PALETTE.with(|cell| cell.set(palette));
}

/// Returns the currently active theme palette for shared UI components and views.
pub fn active_palette() -> ThemePalette {
    ACTIVE_PALETTE.with(|cell| cell.get())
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
            is_light: theme == "light",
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

/// Converts a URL or `data:image/<fmt>;base64,...` URI into a GPUI `ImageSource`
/// plus intrinsic `(width, height)` when available directly from a decoded `data:` header.
/// Decoded `data:image/` payloads are cached in memory by hash so re-renders never re-decode.
pub fn image_source_with_dimensions_for_url(
    url: &str,
) -> (gpui::ImageSource, Option<(u32, u32)>) {
    if let Some(rest) = url.trim().strip_prefix("data:image/") {
        if let Some((meta, b64)) = rest.split_once(";base64,") {
            use std::collections::hash_map::DefaultHasher;
            use std::collections::HashMap;
            use std::hash::{Hash, Hasher};
            use std::sync::{Arc, Mutex, OnceLock};

            type CachedDataImage = (Arc<gpui::Image>, Option<(u32, u32)>);
            static DATA_IMG_CACHE: OnceLock<Mutex<HashMap<u64, CachedDataImage>>> = OnceLock::new();

            let mut hasher = DefaultHasher::new();
            url.hash(&mut hasher);
            let key = hasher.finish();

            let cache = DATA_IMG_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
            if let Ok(guard) = cache.lock() {
                if let Some((existing, dims)) = guard.get(&key) {
                    return (gpui::ImageSource::Image(Arc::clone(existing)), *dims);
                }
            }

            let fmt_lower = meta.split(';').next().unwrap_or("png").to_ascii_lowercase();
            let format = match fmt_lower.as_str() {
                "png" => gpui::ImageFormat::Png,
                "jpeg" | "jpg" => gpui::ImageFormat::Jpeg,
                "webp" => gpui::ImageFormat::Webp,
                "gif" => gpui::ImageFormat::Gif,
                "bmp" => gpui::ImageFormat::Bmp,
                "svg+xml" => gpui::ImageFormat::Svg,
                _ => gpui::ImageFormat::Png,
            };

            let clean_b64: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
            use base64::Engine as _;
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(clean_b64) {
                let dims = image::ImageReader::new(std::io::Cursor::new(&bytes))
                    .with_guessed_format()
                    .ok()
                    .and_then(|reader| reader.into_dimensions().ok());
                let decoded = Arc::new(gpui::Image::from_bytes(format, bytes));
                if let Ok(mut guard) = cache.lock() {
                    if guard.len() > 128 {
                        guard.clear();
                    }
                    guard.insert(key, (Arc::clone(&decoded), dims));
                }
                return (gpui::ImageSource::Image(decoded), dims);
            }
        }
    }
    (gpui::ImageSource::from(url.to_string()), None)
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

pub fn avatar_uri_for_size(resolved_url: &str, size_px: f32) -> String {
    let target: u32 = if size_px <= 24.0 {
        48
    } else if size_px <= 44.0 {
        64
    } else if size_px <= 88.0 {
        160
    } else {
        256
    };
    let sep = if resolved_url.contains('?') { '&' } else { '?' };
    format!("{resolved_url}{sep}__zvc_avatar={target}")
}

/// Appends an internal `__zvc_crop=WxH` hint so `CoreHttpClient` center-crops and Lanczos3-scales
/// rectangular images (such as profile banners) to match the container aspect ratio, allowing
/// GPUI's `rounded_t(...)` + `ObjectFit::Fill` to clip corners cleanly without stretching.
pub fn banner_uri_for_size(resolved_url: &str, width_px: f32, height_px: f32) -> String {
    let w = ((width_px * 2.0).round() as u32).clamp(64, 1600);
    let h = ((height_px * 2.0).round() as u32).clamp(32, 800);
    let sep = if resolved_url.contains('?') { '&' } else { '?' };
    format!("{resolved_url}{sep}__zvc_crop={w}x{h}")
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

    let inner = if let Some(url) = avatar_url.map(str::trim).filter(|u| !u.is_empty()) {
        let resolved = resolve_media_url(zerovc_core::api::DEFAULT_SERVER_URL, url);
        let sized_uri = avatar_uri_for_size(&resolved, size_px);
        let fallback_initials = initials.clone();
        div()
            .size_full()
            .rounded_full()
            .overflow_hidden()
            .relative()
            .child(
                img(sized_uri)
                    .size_full()
                    .rounded_full()
                    // GPUI 0.2.2 clamps corner_radii to the post-ObjectFit quad size, so
                    // ObjectFit::Cover on non-square avatars pushes rounded corners outside the
                    // rectangular overflow_hidden clip and yields a square image. Fill keeps the
                    // image quad equal to the circular bounds.
                    .object_fit(ObjectFit::Fill)
                    // Render initials only as fallback (loading/error) so parent opacity (e.g.
                    // offline member rows) or transparent PNGs never bleed the letter through.
                    .with_fallback(move || {
                        div()
                            .size_full()
                            .rounded_full()
                            .bg(rgb(accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_size(px(font_size))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(fallback_initials.clone()),
                            )
                            .into_any_element()
                    }),
            )
    } else {
        div()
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
            )
    };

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
                .border_color(rgb(active_palette().bg_darker)),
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

/// Returns the Twemoji 72x72 PNG URL for a Unicode emoji sequence, or `None` for plain ASCII.
pub fn twemoji_url(emoji: &str) -> Option<String> {
    let trimmed = emoji.trim();
    if trimmed.is_empty() || trimmed.is_ascii() {
        return None;
    }
    let has_zwj = trimmed.contains('\u{200D}');
    let mut parts: Vec<String> = Vec::new();
    for ch in trimmed.chars() {
        if ch.is_whitespace() || (!has_zwj && ch == '\u{FE0F}') {
            continue;
        }
        parts.push(format!("{:x}", ch as u32));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!(
        "https://cdn.jsdelivr.net/gh/jdecked/twemoji@15.1.0/assets/72x72/{}.png",
        parts.join("-")
    ))
}

/// Renders a Unicode emoji as a crisp colored Twemoji PNG, falling back to the emoji font glyph.
pub fn render_unicode_emoji(emoji: &str, size_px: f32) -> AnyElement {
    let fallback_text = emoji.to_string();
    if let Some(url) = twemoji_url(emoji) {
        img(url)
            .size(px(size_px))
            .object_fit(ObjectFit::Contain)
            .flex_shrink_0()
            .with_fallback(move || {
                div()
                    .font_family(emoji_font_family())
                    .text_size(px(size_px))
                    .line_height(px(size_px))
                    .child(fallback_text.clone())
                    .into_any_element()
            })
            .into_any_element()
    } else {
        div()
            .font_family(emoji_font_family())
            .text_size(px(size_px))
            .line_height(px(size_px))
            .child(fallback_text)
            .into_any_element()
    }
}

fn is_unicode_emoji_base(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x1F000..=0x1FAFF
            | 0x2600..=0x27BF
            | 0x231A..=0x231B
            | 0x23E9..=0x23FA
            | 0x25AA..=0x25FE
            | 0x2B05..=0x2B55
            | 0x203C
            | 0x2049
            | 0x2122
            | 0x2139
            | 0x2194..=0x21AA
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
    )
}

fn is_regional_indicator(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

fn is_skin_tone_modifier(c: char) -> bool {
    matches!(c as u32, 0x1F3FB..=0x1F3FF)
}

/// Splits text into `(is_emoji, slice)` chunks, grouping VS-16, skin tone, flag pairs, and ZWJ sequences.
pub fn split_text_and_emojis(text: &str) -> Vec<(bool, &str)> {
    if text.is_empty() || text.is_ascii() {
        return vec![(false, text)];
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    if !chars.iter().any(|(_, c)| is_unicode_emoji_base(*c)) {
        return vec![(false, text)];
    }

    let mut out: Vec<(bool, &str)> = Vec::new();
    let mut text_start = 0usize;
    let mut i = 0usize;

    while i < chars.len() {
        let (byte_pos, ch) = chars[i];
        if is_unicode_emoji_base(ch) {
            if byte_pos > text_start {
                out.push((false, &text[text_start..byte_pos]));
            }
            let emoji_start = byte_pos;
            let mut j = i + 1;

            // Flag pair (two regional indicators)
            if is_regional_indicator(ch)
                && j < chars.len()
                && is_regional_indicator(chars[j].1)
            {
                j += 1;
            }

            // Consume trailing modifiers / VS-16 / keycap / ZWJ chains
            while j < chars.len() {
                let next = chars[j].1;
                if next == '\u{FE0F}' || next == '\u{20E3}' || is_skin_tone_modifier(next) {
                    j += 1;
                } else if next == '\u{200D}' && j + 1 < chars.len() {
                    j += 2;
                } else {
                    break;
                }
            }

            let emoji_end = if j < chars.len() {
                chars[j].0
            } else {
                text.len()
            };
            out.push((true, &text[emoji_start..emoji_end]));
            text_start = emoji_end;
            i = j;
        } else {
            i += 1;
        }
    }

    if text_start < text.len() {
        out.push((false, &text[text_start..]));
    }
    out
}

/// Renders plain text with inline Unicode emojis drawn as colored Twemoji PNGs.
pub fn render_text_with_emojis(text: &str, emoji_px: f32) -> AnyElement {
    let parts = split_text_and_emojis(text);
    if parts.len() == 1 && !parts[0].0 {
        return div().child(text.to_string()).into_any_element();
    }

    let render_line = |line: &str| {
        let chunks = split_text_and_emojis(line);
        let mut row = div().flex().flex_wrap().items_center();
        for (is_emoji, chunk) in chunks {
            if is_emoji {
                row = row.child(render_unicode_emoji(chunk, emoji_px));
            } else if !chunk.is_empty() {
                row = row.child(chunk.to_string());
            }
        }
        row.into_any_element()
    };

    if text.contains('\n') {
        let mut col = div().w_full().flex().flex_col();
        for line in text.split('\n') {
            col = col.child(render_line(line));
        }
        col.into_any_element()
    } else {
        render_line(text)
    }
}

/// Renders a thin, Discord-style vertical overlay scrollbar thumb for a GPUI `ScrollHandle`.
/// Place as a sibling inside the `.relative()` parent wrapping the `.overflow_y_scroll()` container.
pub fn render_vertical_scrollbar(handle: &ScrollHandle) -> Option<Div> {
    let max_y = f32::from(handle.max_offset().height);
    let view_h = f32::from(handle.bounds().size.height);
    if max_y <= 1.0 || view_h <= 1.0 {
        return None;
    }
    let pad = 4.0_f32;
    let track_h = (view_h - pad * 2.0).max(1.0);
    let content_h = view_h + max_y;
    let thumb_h = ((view_h / content_h) * track_h).clamp(28.0, track_h);
    let scroll_y = (-f32::from(handle.offset().y)).clamp(0.0, max_y);
    let thumb_y = pad + (scroll_y / max_y) * (track_h - thumb_h);

    Some(
        div()
            .absolute()
            .top(px(thumb_y))
            .right(px(3.0))
            .w(px(5.0))
            .h(px(thumb_h))
            .rounded_full()
            .bg(rgba(0xffffff38)),
    )
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VerticalScrollbarState {
    drag: Option<(f32, f32)>,
    hovered: bool,
}

impl VerticalScrollbarState {
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn end_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }

    pub fn apply_drag(&self, handle: &ScrollHandle, mouse_y: f32) -> bool {
        let Some((start_mouse_y, start_scroll_y)) = self.drag else {
            return false;
        };
        let max_y = f32::from(handle.max_offset().height);
        let view_h = f32::from(handle.bounds().size.height);
        if max_y <= 1.0 || view_h <= 1.0 {
            return false;
        }
        let pad = 4.0_f32;
        let track_h = (view_h - pad * 2.0).max(1.0);
        let content_h = view_h + max_y;
        let thumb_h = ((view_h / content_h) * track_h).clamp(28.0, track_h);
        let travel = (track_h - thumb_h).max(1.0);
        let dy = mouse_y - start_mouse_y;
        let next_scroll = (start_scroll_y + dy * (max_y / travel)).clamp(0.0, max_y);
        handle.set_offset(gpui::point(px(0.0), px(-next_scroll)));
        true
    }
}

/// Frame-rate independent smooth vertical scroller for GPUI `ScrollHandle` containers.
/// Intercepts discrete mouse-wheel ticks (cancelling GPUI's instant jump) and eases
/// exponentially toward the target offset using `cx.on_next_frame`.
#[derive(Debug, Default)]
pub struct SmoothScroller {
    target_y: f32,
    current_y: f32,
    remaining_list_dy: f32,
    animating: bool,
    last_frame: Option<std::time::Instant>,
}

impl SmoothScroller {
    pub fn cancel(&mut self) {
        self.animating = false;
        self.remaining_list_dy = 0.0;
        self.last_frame = None;
    }

    pub fn step_list(&mut self, dt_secs: f32) -> (f32, bool) {
        let alpha = 1.0 - (-16.0 * dt_secs.clamp(0.001, 0.05)).exp();
        let step = self.remaining_list_dy * alpha;
        self.remaining_list_dy -= step;
        if self.remaining_list_dy.abs() < 0.5 {
            let final_step = step + self.remaining_list_dy;
            self.remaining_list_dy = 0.0;
            self.animating = false;
            self.last_frame = None;
            (final_step, false)
        } else {
            (step, true)
        }
    }

    pub fn handle_list_wheel<V: 'static>(
        this: &mut V,
        event: &gpui::ScrollWheelEvent,
        window: &mut gpui::Window,
        cx: &mut Context<V>,
        scroller_mut: fn(&mut V) -> &mut SmoothScroller,
        list_ref: fn(&V) -> &gpui::ListState,
        on_step: Option<fn(&mut V, &mut Context<V>)>,
    ) {
        // Must match GPUI List::paint's px(20.0) line height so undoing the instant jump is exact.
        let delta_y = f32::from(event.delta.pixel_delta(px(20.0)).y);
        if delta_y.abs() < 0.01 {
            return;
        }

        if matches!(event.delta, gpui::ScrollDelta::Pixels(_)) && delta_y.abs() < 24.0 {
            scroller_mut(this).cancel();
            if let Some(cb) = on_step {
                cb(this, cx);
            }
            cx.notify();
            return;
        }

        // Undo GPUI List::paint's instant scroll (which moved by -delta_y), clamped to valid bounds
        // so scroll_by never overshoots past item_count when List::paint already clamped at bottom/top.
        let list = list_ref(this);
        let max_y = f32::from(list.max_offset_for_scrollbar().height).max(0.0);
        let cur_y = (-f32::from(list.scroll_px_offset_for_scrollbar().y)).clamp(0.0, max_y);
        let clamped_undo = delta_y.clamp(-cur_y, max_y - cur_y);
        if clamped_undo.abs() > 0.01 {
            list.scroll_by(px(clamped_undo));
        }

        let should_schedule = {
            let scroller = scroller_mut(this);
            scroller.remaining_list_dy += -delta_y;
            if scroller.remaining_list_dy.abs() < 0.5 {
                scroller.remaining_list_dy = 0.0;
                scroller.animating = false;
                scroller.last_frame = None;
                false
            } else {
                let was_animating = scroller.animating;
                scroller.animating = true;
                if !was_animating {
                    scroller.last_frame = Some(std::time::Instant::now());
                }
                !was_animating
            }
        };

        if let Some(cb) = on_step {
            cb(this, cx);
        }
        cx.notify();

        if should_schedule {
            Self::schedule_list_frame(window, cx, scroller_mut, list_ref, on_step);
        }
    }

    fn schedule_list_frame<V: 'static>(
        window: &mut gpui::Window,
        cx: &mut Context<V>,
        scroller_mut: fn(&mut V) -> &mut SmoothScroller,
        list_ref: fn(&V) -> &gpui::ListState,
        on_step: Option<fn(&mut V, &mut Context<V>)>,
    ) {
        cx.on_next_frame(window, move |this, window, cx| {
            let (step_dy, keep_going) = {
                let scroller = scroller_mut(this);
                if !scroller.animating {
                    return;
                }
                let now = std::time::Instant::now();
                let dt = scroller
                    .last_frame
                    .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
                    .unwrap_or(1.0 / 60.0);
                scroller.last_frame = Some(now);
                scroller.step_list(dt)
            };

            if step_dy.abs() > 0.001 {
                let list = list_ref(this);
                let max_y = f32::from(list.max_offset_for_scrollbar().height).max(0.0);
                let cur_y = (-f32::from(list.scroll_px_offset_for_scrollbar().y)).clamp(0.0, max_y);
                let clamped_step = step_dy.clamp(-cur_y, max_y - cur_y);
                if clamped_step.abs() > 0.001 {
                    list.scroll_by(px(clamped_step));
                } else {
                    scroller_mut(this).cancel();
                    if let Some(cb) = on_step {
                        cb(this, cx);
                    }
                    cx.notify();
                    return;
                }
            }
            if let Some(cb) = on_step {
                cb(this, cx);
            }
            cx.notify();

            if keep_going {
                Self::schedule_list_frame(window, cx, scroller_mut, list_ref, on_step);
            }
        });
    }

    pub fn step(&mut self, dt_secs: f32, max_y: f32) -> (f32, bool) {
        let clamped_max = max_y.max(0.0);
        self.target_y = self.target_y.clamp(-clamped_max, 0.0);
        self.current_y = self.current_y.clamp(-clamped_max, 0.0);
        // Exponential ease-out (~16/s -> crisp ~140ms settle across 60–240Hz displays).
        let alpha = 1.0 - (-16.0 * dt_secs.clamp(0.001, 0.05)).exp();
        self.current_y += (self.target_y - self.current_y) * alpha;
        if (self.target_y - self.current_y).abs() < 0.5 {
            self.current_y = self.target_y;
            self.animating = false;
            self.last_frame = None;
            (self.current_y, false)
        } else {
            (self.current_y, true)
        }
    }

    pub fn handle_wheel<V: 'static>(
        this: &mut V,
        event: &gpui::ScrollWheelEvent,
        window: &mut gpui::Window,
        cx: &mut Context<V>,
        scroller_mut: fn(&mut V) -> &mut SmoothScroller,
        handle_ref: fn(&V) -> &ScrollHandle,
        on_step: Option<fn(&mut V, &mut Context<V>)>,
    ) {
        let max_y = f32::from(handle_ref(this).max_offset().height).max(0.0);
        if max_y <= 0.5 {
            scroller_mut(this).cancel();
            return;
        }

        let delta_y = f32::from(event.delta.pixel_delta(window.line_height()).y);
        if delta_y.abs() < 0.01 {
            return;
        }

        // Precision trackpads already emit small per-frame pixel deltas; leave them direct.
        if matches!(event.delta, gpui::ScrollDelta::Pixels(_)) && delta_y.abs() < 24.0 {
            scroller_mut(this).cancel();
            if let Some(cb) = on_step {
                cb(this, cx);
            }
            cx.notify();
            return;
        }

        // GPUI's built-in `overflow_y_scroll` listener runs in reverse Bubble order right
        // before `.on_scroll_wheel`, so `offset().y` already includes `delta_y`.
        let cur_offset = handle_ref(this).offset();
        let after_y = f32::from(cur_offset.y);
        let should_schedule = {
            let scroller = scroller_mut(this);
            if !scroller.animating {
                let before_y = (after_y - delta_y).clamp(-max_y, 0.0);
                scroller.current_y = before_y;
                scroller.target_y = (before_y + delta_y).clamp(-max_y, 0.0);
            } else {
                scroller.target_y = (scroller.target_y + delta_y).clamp(-max_y, 0.0);
            }

            if (scroller.target_y - scroller.current_y).abs() < 0.5 {
                scroller.current_y = scroller.target_y;
                scroller.animating = false;
                scroller.last_frame = None;
                false
            } else {
                let was_animating = scroller.animating;
                scroller.animating = true;
                if !was_animating {
                    scroller.last_frame = Some(std::time::Instant::now());
                }
                !was_animating
            }
        };

        let restored_y = scroller_mut(this).current_y;
        handle_ref(this).set_offset(gpui::point(cur_offset.x, px(restored_y)));
        if let Some(cb) = on_step {
            cb(this, cx);
        }
        cx.notify();

        if should_schedule {
            Self::schedule_frame(window, cx, scroller_mut, handle_ref, on_step);
        }
    }

    fn schedule_frame<V: 'static>(
        window: &mut gpui::Window,
        cx: &mut Context<V>,
        scroller_mut: fn(&mut V) -> &mut SmoothScroller,
        handle_ref: fn(&V) -> &ScrollHandle,
        on_step: Option<fn(&mut V, &mut Context<V>)>,
    ) {
        cx.on_next_frame(window, move |this, window, cx| {
            let max_y = f32::from(handle_ref(this).max_offset().height).max(0.0);
            let (next_y, keep_going) = {
                let scroller = scroller_mut(this);
                if !scroller.animating {
                    return;
                }
                let now = std::time::Instant::now();
                let dt = scroller
                    .last_frame
                    .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
                    .unwrap_or(1.0 / 60.0);
                scroller.last_frame = Some(now);
                scroller.step(dt, max_y)
            };

            let cur_x = handle_ref(this).offset().x;
            handle_ref(this).set_offset(gpui::point(cur_x, px(next_y)));
            if let Some(cb) = on_step {
                cb(this, cx);
            }
            cx.notify();

            if keep_going {
                Self::schedule_frame(window, cx, scroller_mut, handle_ref, on_step);
            }
        });
    }
}

#[cfg(test)]
mod smooth_scroll_tests {
    use super::SmoothScroller;

    #[test]
    fn smooth_scroller_converges_and_clamps() {
        let mut s = SmoothScroller {
            target_y: -300.0,
            current_y: 0.0,
            remaining_list_dy: 0.0,
            animating: true,
            last_frame: None,
        };
        let mut frames = 0;
        let mut last_y = 0.0;
        while s.animating && frames < 120 {
            let (y, keep) = s.step(1.0 / 60.0, 200.0);
            assert!(y <= last_y);
            assert!(y >= -200.0);
            last_y = y;
            frames += 1;
            assert_eq!(keep, s.animating);
        }
        assert!(!s.animating);
        assert!((last_y - (-200.0)).abs() < 0.01);
        assert!(frames > 5 && frames < 60);
    }
}

/// Interactive vertical scrollbar supporting click-to-jump and click-and-drag scrolling.
/// Views using this should forward `on_mouse_move` (`state.apply_drag`) and `on_mouse_up` (`state.end_drag`)
/// on their root container so dragging remains smooth even if the cursor leaves the 12px track.
pub fn render_interactive_vertical_scrollbar<V: 'static>(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    state: VerticalScrollbarState,
    state_mut: fn(&mut V) -> &mut VerticalScrollbarState,
    handle_ref: fn(&V) -> &ScrollHandle,
    cx: &mut Context<V>,
) -> Option<Stateful<Div>> {
    let max_y = f32::from(handle.max_offset().height);
    let view_h = f32::from(handle.bounds().size.height);
    if max_y <= 1.0 || view_h <= 1.0 {
        return None;
    }
    let pad = 4.0_f32;
    let track_h = (view_h - pad * 2.0).max(1.0);
    let content_h = view_h + max_y;
    let thumb_h = ((view_h / content_h) * track_h).clamp(28.0, track_h);
    let scroll_y = (-f32::from(handle.offset().y)).clamp(0.0, max_y);
    let thumb_y = pad + (scroll_y / max_y) * (track_h - thumb_h);
    let origin_y = f32::from(handle.bounds().origin.y);
    let is_active = state.drag.is_some() || state.hovered;

    Some(
        div()
            .id(id)
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(12.0))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                state_mut(this).hovered = *hovered;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let mouse_y = f32::from(ev.position.y);
                    let rel_y = mouse_y - origin_y;
                    let start_scroll = if rel_y >= thumb_y && rel_y <= thumb_y + thumb_h {
                        scroll_y
                    } else {
                        let travel = (track_h - thumb_h).max(1.0);
                        let ratio = ((rel_y - pad - thumb_h / 2.0) / travel).clamp(0.0, 1.0);
                        let target_y = ratio * max_y;
                        handle_ref(this).set_offset(gpui::point(px(0.0), px(-target_y)));
                        target_y
                    };
                    state_mut(this).drag = Some((mouse_y, start_scroll));
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(thumb_y))
                    .right(px(2.0))
                    .w(px(if is_active { 7.0 } else { 5.0 }))
                    .h(px(thumb_h))
                    .rounded_full()
                    .bg(rgba(if is_active {
                        0xffffff66
                    } else {
                        0xffffff38
                    })),
            ),
    )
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
    let p = active_palette();
    let bg = if danger {
        rgba((DND_RED << 8) | 0x2e)
    } else if active {
        rgb(p.bg_active)
    } else {
        rgba(0x00000000)
    };
    let text = if danger {
        rgb(DND_RED)
    } else if active {
        rgb(p.text_primary)
    } else {
        rgb(p.text_secondary)
    };
    let hover_bg = if danger {
        rgba((DND_RED << 8) | 0x44)
    } else {
        rgb(p.bg_hover)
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
    let p = active_palette();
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
        .hover(move |s| s.bg(hover_bg).text_color(rgb(p.text_primary)))
        .child(svg_icon(icon_path, 16.0, text))
}

/// Builds a 40px circular interactive SVG icon button for voice/call controls and modal close buttons.
pub fn icon_circle_button(
    id: impl Into<ElementId>,
    icon_path: &'static str,
    active: bool,
    danger: bool,
) -> Stateful<Div> {
    let p = active_palette();
    let bg = if danger {
        rgb(DND_RED)
    } else if active {
        rgb(p.bg_active)
    } else {
        rgb(p.bg_elevated)
    };
    let text = if danger {
        rgb(0xffffff)
    } else if active {
        rgb(p.text_primary)
    } else {
        rgb(p.text_secondary)
    };
    let hover_bg = if danger {
        rgba((DND_RED << 8) | 0xd9)
    } else {
        rgb(p.bg_hover)
    };
    let hover_text = if danger { rgb(0xffffff) } else { rgb(p.text_primary) };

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
        .hover(move |s| s.bg(hover_bg).text_color(hover_text))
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

/// Outcome of processing a key event on [`TextInputState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputOutcome {
    Ignored,
    Changed,
    CursorMoved,
    Copy(String),
    Cut(String),
    Submit,
}

/// Cursor- and selection-aware text buffer state for rich text inputs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextInputState {
    pub text: String,
    pub cursor: usize,
    pub anchor: Option<usize>,
}

fn clamp_to_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn prev_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = clamp_to_boundary(text, idx);
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = clamp_to_boundary(text, idx);
    if i >= text.len() {
        return text.len();
    }
    i += 1;
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn prev_word_boundary(text: &str, idx: usize) -> usize {
    let mut i = clamp_to_boundary(text, idx);
    while i > 0 {
        let prev = prev_char_boundary(text, i);
        if text[prev..i].chars().next().is_some_and(char::is_whitespace) {
            i = prev;
        } else {
            break;
        }
    }
    while i > 0 {
        let prev = prev_char_boundary(text, i);
        if text[prev..i].chars().next().is_some_and(|c| !c.is_whitespace()) {
            i = prev;
        } else {
            break;
        }
    }
    i
}

fn next_word_boundary(text: &str, idx: usize) -> usize {
    let mut i = clamp_to_boundary(text, idx);
    let len = text.len();
    while i < len {
        let next = next_char_boundary(text, i);
        if text[i..next].chars().next().is_some_and(char::is_whitespace) {
            i = next;
        } else {
            break;
        }
    }
    while i < len {
        let next = next_char_boundary(text, i);
        if text[i..next].chars().next().is_some_and(|c| !c.is_whitespace()) {
            i = next;
        } else {
            break;
        }
    }
    i
}

impl TextInputState {
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.anchor = None;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = None;
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = clamp_to_boundary(&self.text, self.anchor?);
        let cursor = clamp_to_boundary(&self.text, self.cursor);
        if anchor == cursor {
            None
        } else {
            Some((anchor.min(cursor), anchor.max(cursor)))
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection_range().map(|(s, e)| &self.text[s..e])
    }

    pub fn delete_selection(&mut self) -> bool {
        if let Some((start, end)) = self.selection_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.anchor = None;
            true
        } else {
            self.anchor = None;
            false
        }
    }

    pub fn insert_str(&mut self, s: &str, max_len: usize, allow_multiline: bool) -> bool {
        self.cursor = clamp_to_boundary(&self.text, self.cursor);
        self.anchor = self.anchor.map(|a| clamp_to_boundary(&self.text, a));

        let sel = self.selection_range();
        let sel_chars = sel
            .map(|(start, end)| self.text[start..end].chars().count())
            .unwrap_or(0);
        let base_chars = self.text.chars().count().saturating_sub(sel_chars);
        let remaining = max_len.saturating_sub(base_chars);

        let mut filtered = String::new();
        let mut added = 0usize;
        for ch in s.chars() {
            if added >= remaining {
                break;
            }
            if !ch.is_control() || (allow_multiline && ch == '\n') {
                filtered.push(ch);
                added += 1;
            }
        }

        if filtered.is_empty() {
            return false;
        }

        if let Some((start, end)) = sel {
            self.text.replace_range(start..end, &filtered);
            self.cursor = start + filtered.len();
            self.anchor = None;
        } else {
            self.text.insert_str(self.cursor, &filtered);
            self.cursor += filtered.len();
        }
        true
    }

    fn move_cursor(&mut self, target: usize, extend_selection: bool) -> TextInputOutcome {
        let old_cursor = self.cursor;
        let old_anchor = self.anchor;
        if extend_selection {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = clamp_to_boundary(&self.text, target);
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else {
            self.cursor = clamp_to_boundary(&self.text, target);
            self.anchor = None;
        }
        if self.cursor != old_cursor || self.anchor != old_anchor {
            TextInputOutcome::CursorMoved
        } else {
            TextInputOutcome::Ignored
        }
    }

    pub fn handle_key(
        &mut self,
        ev: &KeyDownEvent,
        max_len: usize,
        allow_multiline: bool,
        clipboard_text: Option<&str>,
    ) -> TextInputOutcome {
        self.cursor = clamp_to_boundary(&self.text, self.cursor);
        self.anchor = self.anchor.map(|a| clamp_to_boundary(&self.text, a));

        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;
        let ctrl_or_cmd = mods.control || mods.platform;

        if key == "enter" {
            if allow_multiline && mods.shift {
                return if self.insert_str("\n", max_len, true) {
                    TextInputOutcome::Changed
                } else {
                    TextInputOutcome::Ignored
                };
            }
            return TextInputOutcome::Submit;
        }

        if key == "escape" {
            return TextInputOutcome::Ignored;
        }

        if ctrl_or_cmd && !mods.alt && !mods.shift {
            if key.eq_ignore_ascii_case("a") {
                let old = (self.cursor, self.anchor);
                if self.text.is_empty() {
                    self.anchor = None;
                    self.cursor = 0;
                } else {
                    self.anchor = Some(0);
                    self.cursor = self.text.len();
                }
                return if (self.cursor, self.anchor) != old {
                    TextInputOutcome::CursorMoved
                } else {
                    TextInputOutcome::Ignored
                };
            }
            if key.eq_ignore_ascii_case("c") {
                return self
                    .selected_text()
                    .map(|s| TextInputOutcome::Copy(s.to_string()))
                    .unwrap_or(TextInputOutcome::Ignored);
            }
            if key.eq_ignore_ascii_case("x") {
                if let Some(sel) = self.selected_text().map(str::to_string) {
                    self.delete_selection();
                    return TextInputOutcome::Cut(sel);
                }
                return TextInputOutcome::Ignored;
            }
            if key.eq_ignore_ascii_case("v") {
                if let Some(clip) = clipboard_text {
                    if self.insert_str(clip, max_len, allow_multiline) {
                        return TextInputOutcome::Changed;
                    }
                }
                return TextInputOutcome::Ignored;
            }
        }

        match key {
            "left" if !mods.alt => {
                if !mods.shift && !ctrl_or_cmd {
                    if let Some((start, _)) = self.selection_range() {
                        return self.move_cursor(start, false);
                    }
                }
                let target = if ctrl_or_cmd {
                    prev_word_boundary(&self.text, self.cursor)
                } else {
                    prev_char_boundary(&self.text, self.cursor)
                };
                return self.move_cursor(target, mods.shift);
            }
            "right" if !mods.alt => {
                if !mods.shift && !ctrl_or_cmd {
                    if let Some((_, end)) = self.selection_range() {
                        return self.move_cursor(end, false);
                    }
                }
                let target = if ctrl_or_cmd {
                    next_word_boundary(&self.text, self.cursor)
                } else {
                    next_char_boundary(&self.text, self.cursor)
                };
                return self.move_cursor(target, mods.shift);
            }
            "home" if !mods.alt && !ctrl_or_cmd => {
                return self.move_cursor(0, mods.shift);
            }
            "end" if !mods.alt && !ctrl_or_cmd => {
                return self.move_cursor(self.text.len(), mods.shift);
            }
            "backspace" => {
                if self.delete_selection() {
                    return TextInputOutcome::Changed;
                }
                if self.cursor > 0 {
                    let prev = if ctrl_or_cmd {
                        prev_word_boundary(&self.text, self.cursor)
                    } else {
                        prev_char_boundary(&self.text, self.cursor)
                    };
                    self.text.replace_range(prev..self.cursor, "");
                    self.cursor = prev;
                    self.anchor = None;
                    return TextInputOutcome::Changed;
                }
                return TextInputOutcome::Ignored;
            }
            "delete" => {
                if self.delete_selection() {
                    return TextInputOutcome::Changed;
                }
                if self.cursor < self.text.len() {
                    let next = if ctrl_or_cmd {
                        next_word_boundary(&self.text, self.cursor)
                    } else {
                        next_char_boundary(&self.text, self.cursor)
                    };
                    self.text.replace_range(self.cursor..next, "");
                    self.anchor = None;
                    return TextInputOutcome::Changed;
                }
                return TextInputOutcome::Ignored;
            }
            _ => {}
        }

        if mods.control || mods.alt || mods.platform {
            return TextInputOutcome::Ignored;
        }

        let typed = if let Some(ch_str) = ev.keystroke.key_char.as_deref() {
            Some(ch_str)
        } else if key.chars().count() == 1 {
            Some(key)
        } else if key == "space" {
            Some(" ")
        } else {
            None
        };

        if let Some(s) = typed {
            if self.insert_str(s, max_len, allow_multiline) {
                return TextInputOutcome::Changed;
            }
        }
        TextInputOutcome::Ignored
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
        assert!(!dark.is_light);

        let oled = ThemePalette::from_settings("oled", "emerald", true);
        assert_eq!(oled.bg_darkest, 0x000000);
        assert_eq!(oled.brand, 0x10b981);
        assert_eq!(oled.border_subtle, 0xffffff40);
        assert!(!oled.is_light);

        let light = ThemePalette::from_settings("light", "rose", true);
        assert_eq!(light.bg_dark, 0xffffff);
        assert_eq!(light.text_primary, 0x060607);
        assert_eq!(light.brand, 0xf43f5e);
        assert_eq!(light.border_subtle, 0x00000040);
        assert!(light.is_light);
    }

    #[test]
    fn text_helpers_handle_word_delete_and_paste_cap() {
        let mut s = String::from("hello world  ");
        delete_last_word(&mut s);
        assert_eq!(s, "hello ");

        push_filtered_text(&mut s, "abc\ndef", 9);
        assert_eq!(s, "hello abc");
    }

    fn key_ev(key: &str, key_char: Option<&str>, ctrl: bool, shift: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: gpui::Keystroke {
                modifiers: gpui::Modifiers {
                    control: ctrl,
                    shift,
                    ..Default::default()
                },
                key: key.to_string(),
                key_char: key_char.map(str::to_string),
            },
            is_held: false,
        }
    }

    #[test]
    fn text_input_state_supports_arrows_middle_insert_and_deletions() {
        let mut state = TextInputState::default();
        for ch in ["h", "e", "l", "o"] {
            assert_eq!(
                state.handle_key(&key_ev(ch, Some(ch), false, false), 100, true, None),
                TextInputOutcome::Changed
            );
        }
        assert_eq!(state.text, "helo");
        assert_eq!(state.cursor, 4);

        // Move left once and insert 'l' in the middle -> "hello"
        assert_eq!(
            state.handle_key(&key_ev("left", None, false, false), 100, true, None),
            TextInputOutcome::CursorMoved
        );
        assert_eq!(state.cursor, 3);
        assert_eq!(
            state.handle_key(&key_ev("l", Some("l"), false, false), 100, true, None),
            TextInputOutcome::Changed
        );
        assert_eq!(state.text, "hello");
        assert_eq!(state.cursor, 4);

        // Home, right, delete 'e', end
        state.handle_key(&key_ev("home", None, false, false), 100, true, None);
        assert_eq!(state.cursor, 0);
        state.handle_key(&key_ev("right", None, false, false), 100, true, None);
        assert_eq!(state.cursor, 1);
        assert_eq!(
            state.handle_key(&key_ev("delete", None, false, false), 100, true, None),
            TextInputOutcome::Changed
        );
        assert_eq!(state.text, "hllo");
        state.handle_key(&key_ev("end", None, false, false), 100, true, None);
        assert_eq!(state.cursor, 4);

        // Backspace and Ctrl+Backspace
        state.set_text("alpha beta  ");
        assert_eq!(
            state.handle_key(&key_ev("backspace", None, true, false), 100, true, None),
            TextInputOutcome::Changed
        );
        assert_eq!(state.text, "alpha ");
        assert_eq!(
            state.handle_key(&key_ev("backspace", None, false, false), 100, true, None),
            TextInputOutcome::Changed
        );
        assert_eq!(state.text, "alpha");
    }

    #[test]
    fn text_input_state_supports_selection_replace_and_clipboard_shortcuts() {
        let mut state = TextInputState::default();
        state.set_text("olá mundo");

        // Shift+Left across multibyte char and ASCII
        for _ in 0..5 {
            state.handle_key(&key_ev("left", None, false, true), 100, true, None);
        }
        assert_eq!(state.selected_text(), Some("mundo"));

        // Ctrl+C copies selection without modifying text
        assert_eq!(
            state.handle_key(&key_ev("c", None, true, false), 100, true, None),
            TextInputOutcome::Copy("mundo".to_string())
        );
        assert_eq!(state.text, "olá mundo");

        // Typing replaces active selection
        assert_eq!(
            state.handle_key(&key_ev("t", Some("t"), false, false), 100, true, None),
            TextInputOutcome::Changed
        );
        assert_eq!(state.text, "olá t");
        assert_eq!(state.anchor, None);

        // Ctrl+A selects all, Ctrl+X cuts all
        assert_eq!(
            state.handle_key(&key_ev("a", None, true, false), 100, true, None),
            TextInputOutcome::CursorMoved
        );
        assert_eq!(state.selected_text(), Some("olá t"));
        assert_eq!(
            state.handle_key(&key_ev("x", None, true, false), 100, true, None),
            TextInputOutcome::Cut("olá t".to_string())
        );
        assert_eq!(state.text, "");
        assert_eq!(state.cursor, 0);

        // Multiline paste when allow_multiline=true vs stripped when false
        assert_eq!(
            state.handle_key(
                &key_ev("v", None, true, false),
                100,
                true,
                Some("linha 1\r\nlinha 2")
            ),
            TextInputOutcome::Changed
        );
        assert_eq!(state.text, "linha 1\nlinha 2");

        state.clear();
        assert_eq!(
            state.handle_key(
                &key_ev("v", None, true, false),
                100,
                false,
                Some("linha 1\nlinha 2")
            ),
            TextInputOutcome::Changed
        );
        assert_eq!(state.text, "linha 1linha 2");
    }
}
