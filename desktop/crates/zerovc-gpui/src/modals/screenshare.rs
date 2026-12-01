use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, App, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ObjectFit, ParentElement, Render, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Subscription, Window,
};
use smallvec::{smallvec, SmallVec};
use zerovc_media::screenshare::{get_screen_sources, NativeScreenShareOptions, ScreenSource};

use crate::bridge::AppBridge;
use crate::theme::{
    pill_badge, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE,
    BRAND, BRAND_HOVER, DND_RED, SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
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

struct LoadedSource {
    source: ScreenSource,
    thumbnail: Option<Arc<RenderImage>>,
}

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

    let mut out = Vec::with_capacity((input.len() * 3) / 4);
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
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
            out.push((buf[2] << 6) | buf[3]);
            len = 0;
        }
    }

    match len {
        2 => {
            out.push((buf[0] << 2) | (buf[1] >> 4));
        }
        3 => {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
        }
        1 => return None,
        _ => {}
    }
    Some(out)
}

fn decode_bmp_to_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    if bytes.len() < 54 || &bytes[0..2] != b"BM" {
        return None;
    }
    let data_offset = u32::from_le_bytes(bytes[10..14].try_into().ok()?) as usize;
    let width = i32::from_le_bytes(bytes[18..22].try_into().ok()?);
    let height_signed = i32::from_le_bytes(bytes[22..26].try_into().ok()?);
    let bpp = u16::from_le_bytes(bytes[28..30].try_into().ok()?);
    let compression = u32::from_le_bytes(bytes[30..34].try_into().ok()?);

    if width <= 0 || height_signed == 0 || compression != 0 || (bpp != 24 && bpp != 32) {
        return None;
    }

    let top_down = height_signed < 0;
    let height = height_signed.unsigned_abs();
    let w = width as usize;
    let h = height as usize;
    let bpp_bytes = (bpp / 8) as usize;
    let stride = (w.checked_mul(bpp_bytes)? + 3) & !3;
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
        }
    }

    let img_buf = image::RgbaImage::from_raw(width as u32, height, bgra)?;
    let frames: SmallVec<[image::Frame; 1]> = smallvec![image::Frame::new(img_buf)];
    Some(Arc::new(RenderImage::new(frames)))
}

fn decode_thumbnail_data_url(data_url: &str) -> Option<Arc<RenderImage>> {
    let trimmed = data_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (_, b64) = trimmed.split_once(";base64,")?;
    let raw = decode_base64(b64)?;

    if trimmed.starts_with("data:image/bmp") || raw.starts_with(b"BM") {
        return decode_bmp_to_render_image(&raw);
    }

    let mut rgba = image::load_from_memory(&raw).ok()?.into_rgba8();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let frames: SmallVec<[image::Frame; 1]> = smallvec![image::Frame::new(rgba)];
    Some(Arc::new(RenderImage::new(frames)))
}

pub struct ScreenShareModal {
    bridge: Entity<AppBridge>,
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

impl ScreenShareModal {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let release_sub = cx.on_release(|this, cx| {
            this.drop_all_thumbnails_in_app(cx);
        });

        let mut modal = Self {
            bridge,
            sources: Vec::new(),
            thumbnails: HashMap::new(),
            stale_thumbnails: Vec::new(),
            active_tab: SourceTab::All,
            selected_source_id: None,
            resolution: ShareResolution::P720,
            fps: 30,
            include_audio: true,
            is_loading: true,
            is_starting: false,
            error_message: None,
            _release_sub: release_sub,
        };
        modal.reload_sources(cx);
        modal
    }

    fn drop_all_thumbnails_in_app(&mut self, cx: &mut App) {
        for img_arc in self.stale_thumbnails.drain(..) {
            cx.drop_image(img_arc, None);
        }
        for (_, img_arc) in self.thumbnails.drain() {
            cx.drop_image(img_arc, None);
        }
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

        let (width, height, bitrate) = self.resolution.dimensions_and_bitrate();
        let fps = self.fps;
        let include_audio = self.include_audio;

        self.is_starting = true;
        self.error_message = None;
        cx.notify();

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

    fn render_tab_btn(&self, id: &'static str, label: &'static str, tab: SourceTab, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_tab == tab;
        div()
            .id(id)
            .px(px(12.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .bg(if active { rgb(BRAND) } else { rgb(BG_ELEVATED) })
            .text_color(if active {
                rgb(TEXT_PRIMARY)
            } else {
                rgb(TEXT_SECONDARY)
            })
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| s.bg(if active { rgb(BRAND_HOVER) } else { rgb(BG_HOVER) }))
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

    fn render_resolution_btn(&self, id: &'static str, res: ShareResolution, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.resolution == res;
        div()
            .id(id)
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(if active { rgb(BRAND) } else { rgb(BG_DARKEST) })
            .border_1()
            .border_color(if active {
                rgb(BRAND)
            } else {
                rgba(BORDER_SUBTLE)
            })
            .text_color(rgb(TEXT_PRIMARY))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| s.bg(if active { rgb(BRAND_HOVER) } else { rgb(BG_HOVER) }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.resolution = res;
                cx.notify();
            }))
            .child(res.label())
    }

    fn render_fps_btn(&self, id: &'static str, fps_val: u32, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.fps == fps_val;
        div()
            .id(id)
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(if active { rgb(BRAND) } else { rgb(BG_DARKEST) })
            .border_1()
            .border_color(if active {
                rgb(BRAND)
            } else {
                rgba(BORDER_SUBTLE)
            })
            .text_color(rgb(TEXT_PRIMARY))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| s.bg(if active { rgb(BRAND_HOVER) } else { rgb(BG_HOVER) }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.fps = fps_val;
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

        let filtered = self.filtered_sources();
        let bridge_close = self.bridge.clone();
        let bridge_cancel = self.bridge.clone();

        let mut sources_grid = div()
            .id("screenshare-sources-scroll")
            .w_full()
            .h(px(276.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(rgb(BG_DARKEST))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap(px(10.0));

        if self.is_loading {
            sources_grid = sources_grid.items_center().justify_center().child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Carregando telas e janelas..."),
            );
        } else if filtered.is_empty() {
            sources_grid = sources_grid.items_center().justify_center().child(
                div()
                    .text_color(rgb(TEXT_MUTED))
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
                        .bg(rgb(BG_DARKEST))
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
                        .bg(rgb(BG_DARKER))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(4.0))
                        .child(div().text_lg().child(if is_screen { "🖥" } else { "🪟" }))
                        .child(pill_badge(
                            if is_screen { "Tela" } else { "Janela" },
                            BG_ACTIVE,
                            TEXT_SECONDARY,
                        ))
                };

                sources_grid = sources_grid.child(
                    div()
                        .id(SharedString::from(format!("screenshare-src-{}", src.id)))
                        .w(px(184.0))
                        .p(px(8.0))
                        .rounded(px(8.0))
                        .bg(if is_selected {
                            rgb(BG_ACTIVE)
                        } else {
                            rgb(BG_DARK)
                        })
                        .border_2()
                        .border_color(if is_selected {
                            rgb(BRAND)
                        } else {
                            rgba(BORDER_SUBTLE)
                        })
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_HOVER)))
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
                                .child(
                                    div()
                                        .text_xs()
                                        .child(if is_screen { "🖥" } else { "🪟" }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(src.name.clone()),
                                ),
                        ),
                );
            }
        }

        let mut modal = div()
            .id("screenshare-modal-card")
            .w(px(640.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                            .child(div().text_base().child("🖥"))
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Compartilhar Tela"),
                            ),
                    )
                    .child(
                        div()
                            .id("screenshare-modal-close-x")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(move |_, _, cx| {
                                bridge_close.update(cx, |b, cx| b.close_modal(cx));
                            })
                            .child("✕"),
                    ),
            )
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
                            .child(self.render_tab_btn("ss-tab-all", "Todas", SourceTab::All, cx))
                            .child(self.render_tab_btn(
                                "ss-tab-screens",
                                "Telas",
                                SourceTab::Screens,
                                cx,
                            ))
                            .child(self.render_tab_btn(
                                "ss-tab-windows",
                                "Janelas",
                                SourceTab::Windows,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id("ss-refresh-sources")
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_ELEVATED))
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_sources(cx);
                            }))
                            .child("↻ Atualizar"),
                    ),
            )
            .child(sources_grid)
            .child(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("Resolução:"),
                                    )
                                    .child(self.render_resolution_btn(
                                        "ss-res-480",
                                        ShareResolution::P480,
                                        cx,
                                    ))
                                    .child(self.render_resolution_btn(
                                        "ss-res-720",
                                        ShareResolution::P720,
                                        cx,
                                    ))
                                    .child(self.render_resolution_btn(
                                        "ss-res-1080",
                                        ShareResolution::P1080,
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
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("FPS:"),
                                    )
                                    .child(self.render_fps_btn("ss-fps-15", 15, cx))
                                    .child(self.render_fps_btn("ss-fps-30", 30, cx))
                                    .child(self.render_fps_btn("ss-fps-60", 60, cx)),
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
                            .bg(rgb(BG_DARKEST))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.include_audio = !this.include_audio;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Compartilhar Áudio"),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_size(px(11.0))
                                            .child("Capturar áudio do sistema ou aplicativo selecionado"),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(38.0))
                                    .h(px(22.0))
                                    .p(px(2.0))
                                    .rounded_full()
                                    .bg(if self.include_audio {
                                        rgb(SPEAKING_GREEN)
                                    } else {
                                        rgb(BG_ACTIVE)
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
                                            .bg(rgb(TEXT_PRIMARY)),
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
                        .bg(rgb(BG_ELEVATED))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_HOVER)))
                        .on_click(move |_, _, cx| {
                            bridge_cancel.update(cx, |b, cx| b.close_modal(cx));
                        })
                        .child("Cancelar"),
                )
                .child(
                    div()
                        .id("ss-start-btn")
                        .h(px(36.0))
                        .px(px(18.0))
                        .rounded(px(8.0))
                        .bg(rgb(BRAND))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .opacity(if start_disabled { 0.55 } else { 1.0 })
                        .hover(|s| s.bg(rgb(BRAND_HOVER)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_share(cx);
                        }))
                        .child(if self.is_starting {
                            "Iniciando..."
                        } else {
                            "Iniciar transmissão"
                        }),
                ),
        )
    }
}
