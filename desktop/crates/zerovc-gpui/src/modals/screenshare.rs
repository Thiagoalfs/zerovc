use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, App, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ObjectFit, ParentElement, Render,
    RenderImage, SharedString, StatefulInteractiveElement, Styled, StyledImage, Subscription,
    Window,
};
use smallvec::{smallvec, SmallVec};
use zerovc_media::screenshare::{get_screen_sources, NativeScreenShareOptions, ScreenSource};

use crate::bridge::AppBridge;
use crate::theme::{
    pill_badge, svg_icon, svg_icon_button, ThemePalette, DND_RED, SPEAKING_GREEN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceTab {
    All,
    Screens,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShareResolution {
    P480,
    P720,
    P1080,
}

impl ShareResolution {
    fn label(self) -> &'static str {
        match self {
            Self::P480 => "480p",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
        }
    }

    fn dimensions_and_bitrate(self) -> (u32, u32, u64) {
        match self {
            Self::P480 => (854, 480, 1_500_000),
            Self::P720 => (1280, 720, 3_500_000),
            Self::P1080 => (1920, 1080, 6_000_000),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SavedSharePrefs {
    resolution: ShareResolution,
    fps: u32,
    include_audio: bool,
}

static LAST_SHARE_PREFS: Mutex<SavedSharePrefs> = Mutex::new(SavedSharePrefs {
    resolution: ShareResolution::P720,
    fps: 30,
    include_audio: true,
});

fn load_share_prefs() -> SavedSharePrefs {
    LAST_SHARE_PREFS
        .lock()
        .map(|g| *g)
        .unwrap_or(SavedSharePrefs {
            resolution: ShareResolution::P720,
            fps: 30,
            include_audio: true,
        })
}

fn save_share_prefs(resolution: ShareResolution, fps: u32, include_audio: bool) {
    if let Ok(mut g) = LAST_SHARE_PREFS.lock() {
        *g = SavedSharePrefs {
            resolution,
            fps,
            include_audio,
        };
    }
}

struct LoadedSource {
    source: ScreenSource,
    thumbnail: Option<Arc<RenderImage>>,
}

const MAX_THUMBNAIL_BYTES: usize = 4 * 1024 * 1024;
const MAX_THUMBNAIL_DIM: u32 = 2048;

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    if input.len() > MAX_THUMBNAIL_BYTES * 2 {
        return None;
    }
    let cap = input.len().checked_mul(3)? / 4;
    let mut out = Vec::with_capacity(cap.min(MAX_THUMBNAIL_BYTES));
    let mut buf = [0u8; 4];
    let mut len = 0usize;

    for &byte in input.as_bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            break;
        }
        buf[len] = val(byte)?;
        len += 1;
        if len == 4 {
            if out.len() + 3 > MAX_THUMBNAIL_BYTES {
                return None;
            }
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
            out.push((buf[2] << 6) | buf[3]);
            len = 0;
        }
    }

    match len {
        2 => {
            if out.len() + 1 > MAX_THUMBNAIL_BYTES {
                return None;
            }
            out.push((buf[0] << 2) | (buf[1] >> 4));
        }
        3 => {
            if out.len() + 2 > MAX_THUMBNAIL_BYTES {
                return None;
            }
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
        }
        1 => return None,
        _ => {}
    }
    Some(out)
}

fn decode_bmp_to_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    if bytes.len() < 54 || bytes.len() > MAX_THUMBNAIL_BYTES || &bytes[0..2] != b"BM" {
        return None;
    }
    let data_offset = u32::from_le_bytes(bytes[10..14].try_into().ok()?) as usize;
    if data_offset < 54 {
        return None;
    }
    let width = i32::from_le_bytes(bytes[18..22].try_into().ok()?);
    let height_signed = i32::from_le_bytes(bytes[22..26].try_into().ok()?);
    let bpp = u16::from_le_bytes(bytes[28..30].try_into().ok()?);
    let compression = u32::from_le_bytes(bytes[30..34].try_into().ok()?);

    if width <= 0 || height_signed == 0 || compression != 0 || (bpp != 24 && bpp != 32) {
        return None;
    }

    let top_down = height_signed < 0;
    let height = height_signed.unsigned_abs();
    if (width as u32) > MAX_THUMBNAIL_DIM || height > MAX_THUMBNAIL_DIM {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let bpp_bytes = (bpp / 8) as usize;
    let stride = w.checked_mul(bpp_bytes)?.checked_add(3)? & !3;
    let required = data_offset.checked_add(stride.checked_mul(h)?)?;
    if bytes.len() < required {
        return None;
    }

    let mut bgra = vec![255u8; w.checked_mul(h)?.checked_mul(4)?];
    for y in 0..h {
        let src_y = if top_down { y } else { h - 1 - y };
        let src_start = data_offset + src_y * stride;
        let src_row = &bytes[src_start..src_start + w * bpp_bytes];
        let dst_row = &mut bgra[y * w * 4..(y + 1) * w * 4];
        if bpp == 24 {
            for x in 0..w {
                dst_row[x * 4] = src_row[x * 3];
                dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                dst_row[x * 4 + 2] = src_row[x * 3 + 2];
                dst_row[x * 4 + 3] = 255;
            }
        } else {
            dst_row.copy_from_slice(src_row);
            // Windows BGRX thumbnails leave alpha = 0; normalize BI_RGB alpha to opaque.
            for x in 0..w {
                dst_row[x * 4 + 3] = 255;
            }
        }
    }

    let img_buf = image::RgbaImage::from_raw(width as u32, height, bgra)?;
    let frames: SmallVec<[image::Frame; 1]> = smallvec![image::Frame::new(img_buf)];
    Some(Arc::new(RenderImage::new(frames)))
}

fn decode_thumbnail_data_url(data_url: &str) -> Option<Arc<RenderImage>> {
    let trimmed = data_url.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_THUMBNAIL_BYTES * 2 {
        return None;
    }
    let (_, b64) = trimmed.split_once(";base64,")?;
    let raw = decode_base64(b64)?;
    if raw.len() > MAX_THUMBNAIL_BYTES {
        return None;
    }

    if trimmed.starts_with("data:image/bmp") || raw.starts_with(b"BM") {
        return decode_bmp_to_render_image(&raw);
    }

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_THUMBNAIL_DIM);
    limits.max_image_height = Some(MAX_THUMBNAIL_DIM);
    limits.max_alloc = Some((MAX_THUMBNAIL_DIM as u64) * (MAX_THUMBNAIL_DIM as u64) * 4 * 2);

    let mut reader = image::ImageReader::new(std::io::Cursor::new(&raw))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let mut rgba = reader.decode().ok()?.into_rgba8();
    if rgba.width() > MAX_THUMBNAIL_DIM || rgba.height() > MAX_THUMBNAIL_DIM {
        return None;
    }
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let frames: SmallVec<[image::Frame; 1]> = smallvec![image::Frame::new(rgba)];
    Some(Arc::new(RenderImage::new(frames)))
}

pub struct ScreenShareModal {
    bridge: Entity<AppBridge>,
    modal_focus: FocusHandle,
    sources: Vec<ScreenSource>,
    thumbnails: HashMap<String, Arc<RenderImage>>,
    stale_thumbnails: Vec<Arc<RenderImage>>,
    active_tab: SourceTab,
    selected_source_id: Option<String>,
    resolution: ShareResolution,
    fps: u32,
    include_audio: bool,
    is_loading: bool,
    is_starting: bool,
    error_message: Option<String>,
    _release_sub: Subscription,
}

impl Focusable for ScreenShareModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.modal_focus.clone()
    }
}

impl ScreenShareModal {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let release_sub = cx.on_release(|this, cx| {
            this.drop_all_thumbnails_in_app(cx);
        });
        let prefs = load_share_prefs();

        let mut modal = Self {
            bridge,
            modal_focus: cx.focus_handle(),
            sources: Vec::new(),
            thumbnails: HashMap::new(),
            stale_thumbnails: Vec::new(),
            active_tab: SourceTab::All,
            selected_source_id: None,
            resolution: prefs.resolution,
            fps: prefs.fps,
            include_audio: prefs.include_audio,
            is_loading: true,
            is_starting: false,
            error_message: None,
            _release_sub: release_sub,
        };
        modal.reload_sources(cx);
        modal
    }

    fn is_wayland_portal_mode(&self) -> bool {
        !self.is_loading
            && self
                .sources
                .iter()
                .any(|s| s.id == "screen:wayland-portal" || s.id.contains("wayland-portal"))
    }

    fn drop_all_thumbnails_in_app(&mut self, cx: &mut App) {
        let mut images: Vec<Arc<RenderImage>> = self.stale_thumbnails.drain(..).collect();
        images.extend(self.thumbnails.drain().map(|(_, img)| img));
        if images.is_empty() {
            return;
        }
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            let _ = cx.update(|cx| {
                for img_arc in images {
                    cx.drop_image(img_arc, None);
                }
            });
        })
        .detach();
    }

    fn reload_sources(&mut self, cx: &mut Context<Self>) {
        self.is_loading = true;
        self.error_message = None;
        cx.notify();

        let rt = self.bridge.read(cx).rt.clone();
        let task = rt.spawn(async move {
            let raw_sources = get_screen_sources(None).await;
            tokio::task::spawn_blocking(move || {
                raw_sources
                    .into_iter()
                    .map(|source| {
                        let thumbnail = decode_thumbnail_data_url(&source.thumbnail);
                        LoadedSource { source, thumbnail }
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default()
        });

        cx.spawn(async move |this, cx| {
            let loaded = task.await.unwrap_or_default();
            let _ = this.update(cx, |modal, cx| {
                for (_, old) in modal.thumbnails.drain() {
                    modal.stale_thumbnails.push(old);
                }
                modal.sources.clear();
                for item in loaded {
                    if let Some(thumb) = item.thumbnail {
                        modal.thumbnails.insert(item.source.id.clone(), thumb);
                    }
                    modal.sources.push(item.source);
                }

                let selected_still_exists = modal
                    .selected_source_id
                    .as_ref()
                    .map(|id| modal.sources.iter().any(|s| &s.id == id))
                    .unwrap_or(false);
                if !selected_still_exists {
                    modal.selected_source_id = modal.sources.first().map(|s| s.id.clone());
                }

                modal.is_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn filtered_sources(&self) -> Vec<&ScreenSource> {
        self.sources
            .iter()
            .filter(|s| match self.active_tab {
                SourceTab::All => true,
                SourceTab::Screens => s.id.starts_with("screen:"),
                SourceTab::Windows => !s.id.starts_with("screen:"),
            })
            .collect()
    }

    fn start_share(&mut self, cx: &mut Context<Self>) {
        if self.is_starting {
            return;
        }
        let Some(source_id) = self.selected_source_id.clone() else {
            self.error_message = Some("Selecione uma tela ou janela para transmitir.".to_string());
            cx.notify();
            return;
        };

        let is_wayland_portal =
            source_id == "screen:wayland-portal" || source_id.contains("wayland-portal");
        let (width, height, bitrate) = self.resolution.dimensions_and_bitrate();
        let fps = self.fps;
        let include_audio = self.include_audio;
        save_share_prefs(self.resolution, fps, include_audio);

        let (media, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.media), b.rt.clone())
        };

        let task = rt.spawn(async move {
            media
                .start_screen_share(NativeScreenShareOptions {
                    url: String::new(),
                    token: String::new(),
                    source_id,
                    width,
                    height,
                    fps,
                    bitrate,
                    include_audio,
                    e2ee: None,
                })
                .await
        });

        if is_wayland_portal {
            let bridge = self.bridge.clone();
            let core = self.bridge.read(cx).core.clone();
            let rt_state = self.bridge.read(cx).rt.clone();
            cx.spawn(async move |_, cx| {
                let res = task.await;
                match res {
                    Ok(out) if out.success => {
                        let _ = rt_state
                            .spawn(async move {
                                let _ = core.update_voice_state(None, None, Some(true)).await;
                            })
                            .await;
                        let _ = bridge.update(cx, |b, cx| {
                            b.voice_error = None;
                            b.refresh_snapshot(cx);
                        });
                    }
                    Ok(out) => {
                        let err = out.error.unwrap_or_default();
                        let cancelled = err.to_ascii_lowercase().contains("cancel");
                        let _ = bridge.update(cx, |b, cx| {
                            if !cancelled && !err.is_empty() {
                                b.voice_error = Some(err);
                            }
                            b.refresh_snapshot(cx);
                        });
                    }
                    Err(join_err) => {
                        let _ = bridge.update(cx, |b, cx| {
                            b.voice_error =
                                Some(format!("Erro ao iniciar transmissão: {join_err}"));
                            cx.notify();
                        });
                    }
                }
            })
            .detach();
            self.bridge.update(cx, |b, cx| b.close_modal(cx));
            return;
        }

        self.is_starting = true;
        self.error_message = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_starting = false;
                match res {
                    Ok(out) if out.success => {
                        modal.bridge.update(cx, |b, cx| {
                            b.refresh_snapshot(cx);
                            b.close_modal(cx);
                        });
                    }
                    Ok(out) => {
                        modal.error_message = Some(
                            out.error
                                .unwrap_or_else(|| "Não foi possível iniciar a transmissão.".to_string()),
                        );
                    }
                    Err(join_err) => {
                        modal.error_message =
                            Some(format!("Erro ao iniciar transmissão: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_tab_btn(
        &self,
        id: &'static str,
        label: &'static str,
        tab: SourceTab,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_tab == tab;
        div()
            .id(id)
            .px(px(12.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .bg(if active {
                rgb(palette.brand)
            } else {
                rgb(palette.bg_elevated)
            })
            .text_color(if active {
                rgb(0xffffff)
            } else {
                rgb(palette.text_secondary)
            })
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| {
                s.bg(if active {
                    rgb(palette.brand_hover)
                } else {
                    rgb(palette.bg_hover)
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.active_tab = tab;
                let filtered = this.filtered_sources();
                if !this
                    .selected_source_id
                    .as_ref()
                    .map(|sid| filtered.iter().any(|s| &s.id == sid))
                    .unwrap_or(false)
                {
                    this.selected_source_id = filtered.first().map(|s| s.id.clone());
                }
                cx.notify();
            }))
            .child(label)
    }

    fn render_resolution_btn(
        &self,
        id: &'static str,
        res: ShareResolution,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.resolution == res;
        div()
            .id(id)
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(if active {
                rgb(palette.brand)
            } else {
                rgb(palette.bg_darkest)
            })
            .border_1()
            .border_color(if active {
                rgb(palette.brand)
            } else {
                rgba(palette.border_subtle)
            })
            .text_color(if active {
                rgb(0xffffff)
            } else {
                rgb(palette.text_primary)
            })
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| {
                s.bg(if active {
                    rgb(palette.brand_hover)
                } else {
                    rgb(palette.bg_hover)
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.resolution = res;
                save_share_prefs(this.resolution, this.fps, this.include_audio);
                cx.notify();
            }))
            .child(res.label())
    }

    fn render_fps_btn(
        &self,
        id: &'static str,
        fps_val: u32,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.fps == fps_val;
        div()
            .id(id)
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(if active {
                rgb(palette.brand)
            } else {
                rgb(palette.bg_darkest)
            })
            .border_1()
            .border_color(if active {
                rgb(palette.brand)
            } else {
                rgba(palette.border_subtle)
            })
            .text_color(if active {
                rgb(0xffffff)
            } else {
                rgb(palette.text_primary)
            })
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| {
                s.bg(if active {
                    rgb(palette.brand_hover)
                } else {
                    rgb(palette.bg_hover)
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.fps = fps_val;
                save_share_prefs(this.resolution, this.fps, this.include_audio);
                cx.notify();
            }))
            .child(format!("{fps_val} FPS"))
    }
}

impl Render for ScreenShareModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for stale in self.stale_thumbnails.drain(..) {
            let _ = window.drop_image(stale);
        }

        let palette = self.bridge.read(cx).palette();
        let wayland_portal = self.is_wayland_portal_mode();
        let filtered = self.filtered_sources();
        let bridge_close = self.bridge.clone();
        let bridge_cancel = self.bridge.clone();

        let mut modal = div()
            .id("screenshare-modal-card")
            .track_focus(&self.modal_focus)
            .w(px(if wayland_portal { 560.0 } else { 640.0 }))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(rgb(palette.bg_dark))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.modal_focus);
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.bridge.update(cx, |b, cx| b.close_modal(cx));
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(svg_icon("icons/monitor.svg", 18.0, rgb(palette.text_primary)))
                            .child(
                                div()
                                    .text_color(rgb(palette.text_primary))
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .child(if wayland_portal {
                                        "Configurar transmissão (Portal do Sistema)"
                                    } else {
                                        "Compartilhar Tela"
                                    }),
                            ),
                    )
                    .child(
                        svg_icon_button("screenshare-modal-close-x", "icons/x.svg", false, false)
                            .on_click(move |_, _, cx| {
                                bridge_close.update(cx, |b, cx| b.close_modal(cx));
                            }),
                    ),
            );

        if wayland_portal {
            modal = modal.child(
                div()
                    .w_full()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(rgb(palette.bg_darker))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .w(px(38.0))
                            .h(px(38.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .bg(rgb(palette.bg_elevated))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(svg_icon("icons/monitor.svg", 18.0, rgb(palette.brand))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .text_color(rgb(palette.text_primary))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Seleção via Portal do Sistema (Wayland)"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_color(rgb(palette.text_muted))
                                    .text_size(px(11.0))
                                    .child("Ajuste resolução, FPS e áudio abaixo. Ao confirmar, o seletor nativo do sistema será aberto."),
                            ),
                    ),
            );
        } else {
            let mut sources_grid = div()
                .id("screenshare-sources-scroll")
                .w_full()
                .h(px(276.0))
                .p(px(10.0))
                .rounded(px(10.0))
                .bg(rgb(palette.bg_darkest))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .overflow_y_scroll()
                .flex()
                .flex_wrap()
                .gap(px(10.0));

            if self.is_loading {
                sources_grid = sources_grid.items_center().justify_center().child(
                    div()
                        .text_color(rgb(palette.text_muted))
                        .text_sm()
                        .child("Carregando telas e janelas..."),
                );
            } else if filtered.is_empty() {
                sources_grid = sources_grid.items_center().justify_center().child(
                    div()
                        .text_color(rgb(palette.text_muted))
                        .text_sm()
                        .child("Nenhuma fonte encontrada nesta categoria."),
                );
            } else {
                for src in filtered {
                    let is_selected = self.selected_source_id.as_deref() == Some(src.id.as_str());
                    let is_screen = src.id.starts_with("screen:");
                    let sid = src.id.clone();
                    let thumb = self.thumbnails.get(&src.id).cloned();

                    let preview = if let Some(render_img) = thumb {
                        div()
                            .w_full()
                            .h(px(92.0))
                            .rounded(px(6.0))
                            .bg(rgb(palette.bg_darkest))
                            .overflow_hidden()
                            .child(
                                img(render_img)
                                    .w_full()
                                    .h_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                    } else {
                        div()
                            .w_full()
                            .h(px(92.0))
                            .rounded(px(6.0))
                            .bg(rgb(palette.bg_darker))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .child(svg_icon(
                                if is_screen {
                                    "icons/monitor.svg"
                                } else {
                                    "icons/square.svg"
                                },
                                24.0,
                                rgb(palette.text_muted),
                            ))
                            .child(pill_badge(
                                if is_screen { "Tela" } else { "Janela" },
                                palette.bg_active,
                                palette.text_secondary,
                            ))
                    }
                    .relative()
                    .when(is_selected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(6.0))
                                .right(px(6.0))
                                .w(px(20.0))
                                .h(px(20.0))
                                .rounded_full()
                                .bg(rgb(palette.brand))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(svg_icon("icons/check.svg", 12.0, rgb(0xffffff))),
                        )
                    });

                    sources_grid = sources_grid.child(
                        div()
                            .id(SharedString::from(format!("screenshare-src-{}", src.id)))
                            .w(px(184.0))
                            .p(px(8.0))
                            .rounded(px(8.0))
                            .bg(if is_selected {
                                rgb(palette.bg_active)
                            } else {
                                rgb(palette.bg_dark)
                            })
                            .border_2()
                            .border_color(if is_selected {
                                rgb(palette.brand)
                            } else {
                                rgba(palette.border_subtle)
                            })
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.bg_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_source_id = Some(sid.clone());
                                this.error_message = None;
                                cx.notify();
                            }))
                            .child(preview)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(svg_icon(
                                        if is_screen {
                                            "icons/monitor.svg"
                                        } else {
                                            "icons/square.svg"
                                        },
                                        13.0,
                                        rgb(palette.text_secondary),
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(rgb(palette.text_primary))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(src.name.clone()),
                                    ),
                            ),
                    );
                }
            }

            modal = modal
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(self.render_tab_btn(
                                    "ss-tab-all",
                                    "Todas",
                                    SourceTab::All,
                                    palette,
                                    cx,
                                ))
                                .child(self.render_tab_btn(
                                    "ss-tab-screens",
                                    "Telas",
                                    SourceTab::Screens,
                                    palette,
                                    cx,
                                ))
                                .child(self.render_tab_btn(
                                    "ss-tab-windows",
                                    "Janelas",
                                    SourceTab::Windows,
                                    palette,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .id("ss-refresh-sources")
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(rgb(palette.bg_elevated))
                                .text_color(rgb(palette.text_secondary))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(rgb(palette.bg_hover))
                                        .text_color(rgb(palette.text_primary))
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reload_sources(cx);
                                }))
                                .child(svg_icon(
                                    "icons/refresh-cw.svg",
                                    13.0,
                                    rgb(palette.text_secondary),
                                ))
                                .child("Atualizar"),
                        ),
                )
                .child(sources_grid);
        }

        modal = modal.child(
            div()
                .w_full()
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(rgb(palette.bg_darker))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_color(rgb(palette.text_secondary))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child("Resolução:"),
                                )
                                .child(self.render_resolution_btn(
                                    "ss-res-480",
                                    ShareResolution::P480,
                                    palette,
                                    cx,
                                ))
                                .child(self.render_resolution_btn(
                                    "ss-res-720",
                                    ShareResolution::P720,
                                    palette,
                                    cx,
                                ))
                                .child(self.render_resolution_btn(
                                    "ss-res-1080",
                                    ShareResolution::P1080,
                                    palette,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_color(rgb(palette.text_secondary))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child("FPS:"),
                                )
                                .child(self.render_fps_btn("ss-fps-15", 15, palette, cx))
                                .child(self.render_fps_btn("ss-fps-30", 30, palette, cx))
                                .child(self.render_fps_btn("ss-fps-60", 60, palette, cx)),
                        ),
                )
                .child(
                    div()
                        .id("ss-include-audio-toggle")
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(rgb(palette.bg_darkest))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.bg_hover)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.include_audio = !this.include_audio;
                            save_share_prefs(this.resolution, this.fps, this.include_audio);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_color(rgb(palette.text_primary))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Compartilhar Áudio"),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(palette.text_muted))
                                        .text_size(px(11.0))
                                        .child("Capturar áudio do sistema ou aplicativo selecionado"),
                                ),
                        )
                        .child(
                            div()
                                .w(px(38.0))
                                .h(px(22.0))
                                .flex_shrink_0()
                                .p(px(2.0))
                                .rounded_full()
                                .bg(if self.include_audio {
                                    rgb(SPEAKING_GREEN)
                                } else {
                                    rgb(palette.bg_active)
                                })
                                .flex()
                                .items_center()
                                .justify_end()
                                .when(!self.include_audio, |d| d.justify_start())
                                .child(
                                    div()
                                        .w(px(18.0))
                                        .h(px(18.0))
                                        .rounded_full()
                                        .bg(rgb(0xffffff)),
                                ),
                        ),
                ),
        );

        if let Some(ref err) = self.error_message {
            modal = modal.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err.clone()),
            );
        }

        let start_disabled = self.is_starting || self.selected_source_id.is_none();

        let mut start_btn = div()
            .id("ss-start-btn")
            .h(px(36.0))
            .px(px(18.0))
            .rounded(px(8.0))
            .bg(rgb(palette.brand))
            .text_color(rgb(0xffffff))
            .text_xs()
            .font_weight(FontWeight::BOLD)
            .flex()
            .items_center()
            .justify_center()
            .child(if self.is_starting {
                "Iniciando..."
            } else if wayland_portal {
                "Compartilhar tela"
            } else {
                "Iniciar transmissão"
            });

        if start_disabled {
            start_btn = start_btn.opacity(0.55).cursor_default();
        } else {
            start_btn = start_btn
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.brand_hover)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_share(cx);
                }));
        }

        modal.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(10.0))
                .child(
                    div()
                        .id("ss-cancel-btn")
                        .h(px(36.0))
                        .px(px(16.0))
                        .rounded(px(8.0))
                        .bg(rgb(palette.bg_elevated))
                        .text_color(rgb(palette.text_primary))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.bg_hover)))
                        .on_click(move |_, _, cx| {
                            bridge_cancel.update(cx, |b, cx| b.close_modal(cx));
                        })
                        .child("Cancelar"),
                )
                .child(start_btn),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bmp(width: i32, height: i32, bpp: u16, data_offset: u32, pixels: &[u8]) -> Vec<u8> {
        let mut buf = vec![0u8; 54.max(data_offset as usize) + pixels.len()];
        buf[0..2].copy_from_slice(b"BM");
        buf[10..14].copy_from_slice(&data_offset.to_le_bytes());
        buf[14..18].copy_from_slice(&40u32.to_le_bytes());
        buf[18..22].copy_from_slice(&width.to_le_bytes());
        buf[22..26].copy_from_slice(&height.to_le_bytes());
        buf[26..28].copy_from_slice(&1u16.to_le_bytes());
        buf[28..30].copy_from_slice(&bpp.to_le_bytes());
        if (data_offset as usize) >= 54 {
            buf[data_offset as usize..data_offset as usize + pixels.len()].copy_from_slice(pixels);
        }
        buf
    }

    #[test]
    fn rejects_oversized_and_malformed_bmp() {
        // data_offset < 54
        assert!(decode_bmp_to_render_image(&make_bmp(1, 1, 32, 10, &[0, 0, 0, 0])).is_none());
        // dimensions > MAX_THUMBNAIL_DIM
        assert!(decode_bmp_to_render_image(&make_bmp(2049, 1, 32, 54, &[0; 2049 * 4])).is_none());
        assert!(decode_bmp_to_render_image(&make_bmp(1, i32::MIN, 32, 54, &[0; 4])).is_none());
        // truncated pixel data
        assert!(decode_bmp_to_render_image(&make_bmp(2, 2, 32, 54, &[0; 8])).is_none());
        // raw byte size > MAX_THUMBNAIL_BYTES
        let mut oversized = make_bmp(1, 1, 32, 54, &[0; 4]);
        oversized.resize(MAX_THUMBNAIL_BYTES + 1, 0);
        assert!(decode_bmp_to_render_image(&oversized).is_none());
        // oversized base64 decode
        let huge_b64 = "AAAA".repeat((MAX_THUMBNAIL_BYTES / 3) + 2);
        assert!(decode_base64(&huge_b64).is_none());
    }

    #[test]
    fn normalizes_32bit_bmp_alpha() {
        // 2x1 top-down 32-bit BI_RGB BMP with alpha=0 (Windows BGRX format)
        let bmp = make_bmp(2, -1, 32, 54, &[10, 20, 30, 0, 40, 50, 60, 0]);
        let img = decode_bmp_to_render_image(&bmp).expect("valid 32-bit BMP");
        assert_eq!(
            img.as_bytes(0),
            Some(&[10, 20, 30, 255, 40, 50, 60, 255][..])
        );
    }
}
