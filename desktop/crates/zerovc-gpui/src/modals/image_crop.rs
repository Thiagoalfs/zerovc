use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement, ScrollDelta,
    ScrollWheelEvent, StatefulInteractiveElement, Styled, StyledImage, Window,
};
use image::imageops::FilterType;
use image::ImageFormat;

use crate::theme::{svg_icon, DND_RED};

/// Crop target type matching the Tauri/Web `ImageCropModal` (`CropType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum CropKind {
    Avatar,
    Banner,
    GuildIcon,
    GuildBanner,
    GroupIcon,
}

impl CropKind {
    pub fn is_banner(self) -> bool {
        matches!(self, Self::Banner | Self::GuildBanner)
    }

    pub fn default_title(self) -> &'static str {
        match self {
            Self::Avatar => "Enquadrar foto de perfil",
            Self::Banner => "Enquadrar banner de perfil",
            Self::GuildIcon => "Enquadrar ícone do servidor",
            Self::GuildBanner => "Enquadrar banner do servidor",
            Self::GroupIcon => "Enquadrar ícone do grupo",
        }
    }

    /// Viewport dimensions in logical pixels (matching Tauri: 480x192 for banners, 280x280 for 1:1).
    pub fn viewport_size(self) -> (f32, f32) {
        if self.is_banner() {
            (480.0, 192.0)
        } else {
            (280.0, 280.0)
        }
    }

    /// Output dimensions (1200x480 for banners, 512x512 for avatars/icons).
    pub fn output_size(self) -> (u32, u32) {
        if self.is_banner() {
            (1200, 480)
        } else {
            (512, 512)
        }
    }
}

/// Result produced when the user confirms a crop in [`render_image_crop_overlay`].
#[derive(Debug, Clone)]
pub struct ImageCropResult {
    pub png_bytes: Vec<u8>,
    pub mime_type: &'static str,
    pub extension: &'static str,
    pub temp_path: PathBuf,
    #[allow(dead_code)]
    pub width: u32,
    #[allow(dead_code)]
    pub height: u32,
}

impl ImageCropResult {
    pub fn filename(&self, stem: &str) -> String {
        format!("{stem}.{}", self.extension)
    }
}

fn is_gif_file(path: &Path) -> bool {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
    {
        return true;
    }
    if let Ok(mut f) = std::fs::File::open(path) {
        use std::io::Read;
        let mut hdr = [0u8; 6];
        if f.read_exact(&mut hdr).is_ok() {
            return &hdr == b"GIF87a" || &hdr == b"GIF89a";
        }
    }
    false
}

/// Reusable state for interactive image cropping (zoom, slider, wheel, pan, 90° rotation, GIF preservation).
#[derive(Debug, Clone)]
pub struct ImageCropState {
    pub source_path: PathBuf,
    pub preview_path: PathBuf,
    pub kind: CropKind,
    pub title: String,
    pub is_animated_gif: bool,
    pub zoom: f32,
    pub rotation: u16,
    pub offset_x: f32,
    pub offset_y: f32,
    pub natural_width: u32,
    pub natural_height: u32,
    pub load_error: Option<String>,
    is_dragging: bool,
    drag_start_x: f32,
    drag_start_y: f32,
    drag_origin_x: f32,
    drag_origin_y: f32,
    is_sliding_zoom: bool,
    slider_drag_start_x: f32,
    slider_drag_origin_zoom: f32,
}

impl ImageCropState {
    pub fn for_kind(path: PathBuf, kind: CropKind) -> Self {
        let is_animated_gif = is_gif_file(&path);
        let (natural_width, natural_height, load_error) = match image::image_dimensions(&path) {
            Ok((w, h)) if w > 0 && h > 0 => (w, h, None),
            Ok(_) => (1, 1, Some("Imagem com dimensões inválidas.".to_string())),
            Err(err) => match image::open(&path) {
                Ok(img) => (img.width().max(1), img.height().max(1), None),
                Err(_) => (1, 1, Some(format!("Falha ao carregar imagem: {err}"))),
            },
        };

        Self {
            preview_path: path.clone(),
            source_path: path,
            kind,
            title: kind.default_title().to_string(),
            is_animated_gif,
            zoom: 1.0,
            rotation: 0,
            offset_x: 0.0,
            offset_y: 0.0,
            natural_width,
            natural_height,
            load_error,
            is_dragging: false,
            drag_start_x: 0.0,
            drag_start_y: 0.0,
            drag_origin_x: 0.0,
            drag_origin_y: 0.0,
            is_sliding_zoom: false,
            slider_drag_start_x: 0.0,
            slider_drag_origin_zoom: 1.0,
        }
    }

    pub fn viewport_size(&self) -> (f32, f32) {
        self.kind.viewport_size()
    }

    pub fn output_size(&self) -> (u32, u32) {
        self.kind.output_size()
    }

    fn effective_dimensions(&self) -> (f32, f32) {
        let nw = self.natural_width.max(1) as f32;
        let nh = self.natural_height.max(1) as f32;
        if (self.rotation / 90) % 2 != 0 {
            (nh, nw)
        } else {
            (nw, nh)
        }
    }

    /// Base scale factor so the image covers the crop viewport at `zoom = 1.0`.
    pub fn cover_scale(&self) -> f32 {
        let (vw, vh) = self.viewport_size();
        let (eff_w, eff_h) = self.effective_dimensions();
        (vw / eff_w).max(vh / eff_h)
    }

    /// Maximum allowed pan offset so image edges never pull inside the crop frame.
    pub fn max_pan(&self) -> (f32, f32) {
        let (vw, vh) = self.viewport_size();
        let (eff_w, eff_h) = self.effective_dimensions();
        let scale = self.cover_scale() * self.zoom;
        let rendered_w = eff_w * scale;
        let rendered_h = eff_h * scale;
        (
            ((rendered_w - vw) / 2.0).max(0.0),
            ((rendered_h - vh) / 2.0).max(0.0),
        )
    }

    pub fn clamp_pan(&mut self) {
        let (max_x, max_y) = self.max_pan();
        self.offset_x = self.offset_x.clamp(-max_x, max_x);
        self.offset_y = self.offset_y.clamp(-max_y, max_y);
    }

    pub fn set_zoom(&mut self, next_zoom: f32) {
        self.zoom = next_zoom.clamp(1.0, 3.0);
        self.clamp_pan();
    }

    pub fn rotate_cw(&mut self) {
        self.rotation = (self.rotation + 90) % 360;
        self.rebuild_rotated_preview();
        self.clamp_pan();
    }

    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.rotation = 0;
        self.offset_x = 0.0;
        self.offset_y = 0.0;
        self.preview_path = self.source_path.clone();
    }

    fn rebuild_rotated_preview(&mut self) {
        if self.rotation == 0 {
            self.preview_path = self.source_path.clone();
            return;
        }
        let Ok(img) = image::open(&self.source_path) else {
            return;
        };
        let rotated = match self.rotation {
            90 => img.rotate90(),
            180 => img.rotate180(),
            270 => img.rotate270(),
            _ => img,
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_path = std::env::temp_dir().join(format!(
            "zerovc_crop_rot{}_{ts}.png",
            self.rotation
        ));
        if rotated.save_with_format(&temp_path, ImageFormat::Png).is_ok() {
            self.preview_path = temp_path;
        }
    }

    pub fn begin_drag(&mut self, pointer_x: f32, pointer_y: f32) {
        self.is_dragging = true;
        self.drag_start_x = pointer_x;
        self.drag_start_y = pointer_y;
        self.drag_origin_x = self.offset_x;
        self.drag_origin_y = self.offset_y;
    }

    pub fn update_drag(&mut self, pointer_x: f32, pointer_y: f32) -> bool {
        if !self.is_dragging {
            return false;
        }
        self.offset_x = self.drag_origin_x + (pointer_x - self.drag_start_x);
        self.offset_y = self.drag_origin_y + (pointer_y - self.drag_start_y);
        self.clamp_pan();
        true
    }

    pub fn end_drag(&mut self) {
        self.is_dragging = false;
    }

    pub fn begin_zoom_slide(&mut self, pointer_x: f32) {
        self.is_sliding_zoom = true;
        self.slider_drag_start_x = pointer_x;
        self.slider_drag_origin_zoom = self.zoom;
    }

    pub fn update_zoom_slide(&mut self, pointer_x: f32, track_width: f32) -> bool {
        if !self.is_sliding_zoom || track_width <= 1.0 {
            return false;
        }
        let delta_ratio = (pointer_x - self.slider_drag_start_x) / track_width;
        self.set_zoom(self.slider_drag_origin_zoom + delta_ratio * 2.0);
        true
    }

    pub fn end_zoom_slide(&mut self) {
        self.is_sliding_zoom = false;
    }

    /// Crops, rotates, and resizes the source image according to current `zoom`, `rotation`,
    /// and `offset_x`/`offset_y`. Animated GIFs are preserved intact just like in Tauri.
    pub fn apply_crop(&self) -> Result<ImageCropResult, String> {
        if self.is_animated_gif {
            let gif_bytes = std::fs::read(&self.source_path)
                .map_err(|e| format!("Falha ao ler GIF: {e}"))?;
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let temp_path = std::env::temp_dir().join(format!("zerovc_crop_{ts}.gif"));
            std::fs::write(&temp_path, &gif_bytes)
                .map_err(|e| format!("Falha ao salvar preview temporário: {e}"))?;
            return Ok(ImageCropResult {
                png_bytes: gif_bytes,
                mime_type: "image/gif",
                extension: "gif",
                temp_path,
                width: self.natural_width,
                height: self.natural_height,
            });
        }

        let raw_img = image::open(&self.source_path)
            .map_err(|e| format!("Falha ao abrir imagem para recorte: {e}"))?;

        let img = match self.rotation {
            90 => raw_img.rotate90(),
            180 => raw_img.rotate180(),
            270 => raw_img.rotate270(),
            _ => raw_img,
        };

        let img_w = img.width().max(1);
        let img_h = img.height().max(1);

        let (vw, vh) = self.viewport_size();
        let scale = (vw / img_w as f32).max(vh / img_h as f32) * self.zoom;

        let crop_w = (vw / scale).round().clamp(1.0, img_w as f32) as u32;
        let crop_h = (vh / scale).round().clamp(1.0, img_h as f32) as u32;

        let center_x = (img_w as f32 / 2.0) - (self.offset_x / scale);
        let center_y = (img_h as f32 / 2.0) - (self.offset_y / scale);

        let max_x = img_w.saturating_sub(crop_w) as f32;
        let max_y = img_h.saturating_sub(crop_h) as f32;
        let crop_x = (center_x - crop_w as f32 / 2.0).round().clamp(0.0, max_x) as u32;
        let crop_y = (center_y - crop_h as f32 / 2.0).round().clamp(0.0, max_y) as u32;

        let cropped = img.crop_imm(crop_x, crop_y, crop_w, crop_h);
        let (out_w, out_h) = self.output_size();
        let resized = cropped.resize_exact(out_w, out_h, FilterType::Lanczos3);

        let mut png_bytes = Vec::new();
        resized
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .map_err(|e| format!("Falha ao codificar PNG: {e}"))?;

        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_path = std::env::temp_dir().join(format!("zerovc_crop_{ts}.png"));
        std::fs::write(&temp_path, &png_bytes)
            .map_err(|e| format!("Falha ao salvar preview temporário: {e}"))?;

        Ok(ImageCropResult {
            png_bytes,
            mime_type: "image/png",
            extension: "png",
            temp_path,
            width: out_w,
            height: out_h,
        })
    }
}

/// Renders the interactive image-crop modal overlay matching Tauri's `ImageCropModal`:
/// - Live pan/zoom/rotate preview with dimmed outer area + white framing border
/// - Mouse wheel zoom + interactive zoom slider + `-`/`+` buttons
/// - `Girar 90°`, `Redefinir`, percentage indicator
/// - Footer with `Cancelar` and `Aplicar`
pub fn render_image_crop_overlay<V: 'static>(
    state: &ImageCropState,
    get_state: impl Fn(&mut V) -> Option<&mut ImageCropState> + Clone + 'static,
    on_cancel: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    on_apply: impl Fn(&mut V, ImageCropResult, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let on_cancel = Rc::new(on_cancel);
    let on_apply = Rc::new(on_apply);

    let (vw, vh) = state.viewport_size();
    let container_w = if state.kind.is_banner() {
        vw + 32.0
    } else {
        vw + 64.0
    };
    let container_h = vh + 64.0;
    let pad_x = (container_w - vw) / 2.0;
    let pad_y = (container_h - vh) / 2.0;

    let (eff_w, eff_h) = state.effective_dimensions();
    let scale = state.cover_scale() * state.zoom;
    let rendered_w = eff_w * scale;
    let rendered_h = eff_h * scale;
    let img_left = (container_w - rendered_w) / 2.0 + state.offset_x;
    let img_top = (container_h - rendered_h) / 2.0 + state.offset_y;

    let modal_w = (container_w + 48.0).max(460.0);
    let slider_track_w = (modal_w - 48.0 - 16.0 - 64.0 - 24.0).max(180.0);
    let zoom_ratio = ((state.zoom - 1.0) / 2.0).clamp(0.0, 1.0);
    let fill_w = (slider_track_w * zoom_ratio).clamp(0.0, slider_track_w);
    let thumb_left = (fill_w - 8.0).clamp(0.0, (slider_track_w - 16.0).max(0.0));

    let get_drag_start = get_state.clone();
    let get_drag_move = get_state.clone();
    let get_drag_end = get_state.clone();
    let get_drag_end_out = get_state.clone();
    let get_wheel = get_state.clone();
    let get_zoom_out = get_state.clone();
    let get_zoom_in = get_state.clone();
    let get_slide_start = get_state.clone();
    let get_slide_move = get_state.clone();
    let get_slide_end = get_state.clone();
    let get_slide_end_out = get_state.clone();
    let get_rotate = get_state.clone();
    let get_reset = get_state.clone();
    let get_apply = get_state;

    let mut preview_box = div()
        .id("image-crop-viewport")
        .relative()
        .w(px(container_w))
        .h(px(container_h))
        .overflow_hidden()
        .rounded(px(12.0))
        .bg(rgba(0x000000b3))
        .border_1()
        .border_color(rgba(0xffffff1a))
        .cursor_grab()
        .on_scroll_wheel(cx.listener(move |view, ev: &ScrollWheelEvent, _, cx| {
            cx.stop_propagation();
            let delta_y = match ev.delta {
                ScrollDelta::Pixels(p) => f32::from(p.y) * -0.0015,
                ScrollDelta::Lines(l) => l.y * -0.10,
            };
            if let Some(st) = get_wheel(view) {
                st.set_zoom(st.zoom + delta_y);
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if let Some(st) = get_drag_start(view) {
                    st.begin_drag(f32::from(ev.position.x), f32::from(ev.position.y));
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(move |view, ev: &MouseMoveEvent, _, cx| {
            if let Some(st) = get_drag_move(view) {
                if st.update_drag(f32::from(ev.position.x), f32::from(ev.position.y)) {
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                if let Some(st) = get_drag_end(view) {
                    st.end_drag();
                    cx.notify();
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                if let Some(st) = get_drag_end_out(view) {
                    if st.is_dragging {
                        st.end_drag();
                        cx.notify();
                    }
                }
            }),
        );

    if state.load_error.is_none() {
        preview_box = preview_box.child(
            div()
                .absolute()
                .left(px(img_left))
                .top(px(img_top))
                .w(px(rendered_w))
                .h(px(rendered_h))
                .child(
                    img(state.preview_path.clone())
                        .size_full()
                        .object_fit(ObjectFit::Fill),
                ),
        );
    }

    // Dimmed outer mask bars around the crop frame (rgba(0, 0, 0, 0.6))
    let mask_color = rgba(0x00000099);
    preview_box = preview_box
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(pad_y))
                .bg(mask_color),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(pad_y))
                .bg(mask_color),
        )
        .child(
            div()
                .absolute()
                .top(px(pad_y))
                .left_0()
                .w(px(pad_x))
                .h(px(vh))
                .bg(mask_color),
        )
        .child(
            div()
                .absolute()
                .top(px(pad_y))
                .right_0()
                .w(px(pad_x))
                .h(px(vh))
                .bg(mask_color),
        );

    // Crisp white framing guide matching Tauri's exact border radii
    let mut frame_guide = div()
        .absolute()
        .left(px(pad_x))
        .top(px(pad_y))
        .w(px(vw))
        .h(px(vh))
        .border_2()
        .border_color(rgb(0xffffff));

    frame_guide = match state.kind {
        CropKind::Avatar => frame_guide.rounded_full(),
        CropKind::GuildIcon | CropKind::GroupIcon => frame_guide.rounded(px(28.0)),
        CropKind::Banner | CropKind::GuildBanner => frame_guide.rounded(px(16.0)),
    };

    preview_box = preview_box.child(frame_guide);

    let zoom_pct = format!("{}%", (state.zoom * 100.0).round() as i32);
    let cancel_backdrop = Rc::clone(&on_cancel);
    let cancel_close_btn = Rc::clone(&on_cancel);
    let cancel_footer_btn = Rc::clone(&on_cancel);
    let apply_btn_cb = Rc::clone(&on_apply);
    let has_error = state.load_error.is_some();

    let zoom_slider = div()
        .id("image-crop-zoom-slider")
        .relative()
        .w(px(slider_track_w))
        .h(px(24.0))
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if let Some(st) = get_slide_start(view) {
                    st.begin_zoom_slide(f32::from(ev.position.x));
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(move |view, ev: &MouseMoveEvent, _, cx| {
            if let Some(st) = get_slide_move(view) {
                if st.update_zoom_slide(f32::from(ev.position.x), slider_track_w) {
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                if let Some(st) = get_slide_end(view) {
                    st.end_zoom_slide();
                    cx.notify();
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                if let Some(st) = get_slide_end_out(view) {
                    if st.is_sliding_zoom {
                        st.end_zoom_slide();
                        cx.notify();
                    }
                }
            }),
        )
        .child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded_full()
                .bg(rgb(crate::theme::active_palette().bg_active))
                .overflow_hidden()
                .child(div().w(px(fill_w)).h_full().bg(rgb(crate::theme::active_palette().brand))),
        )
        .child(
            div()
                .absolute()
                .left(px(thumb_left))
                .w(px(16.0))
                .h(px(16.0))
                .rounded_full()
                .bg(rgb(0xffffff))
                .border_2()
                .border_color(rgb(crate::theme::active_palette().brand))
                .shadow_sm(),
        );

    div()
        .id("image-crop-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x000000b3))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                cancel_backdrop(view, window, cx);
            }),
        )
        .child(
            div()
                .w(px(modal_w))
                .rounded(px(12.0))
                .bg(rgb(crate::theme::active_palette().bg_darkest))
                .border_1()
                .border_color(rgba(0xffffff1a))
                .shadow_lg()
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Header
                .child(
                    div()
                        .px(px(20.0))
                        .py(px(14.0))
                        .border_b_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_color(rgb(crate::theme::active_palette().text_primary))
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .child(state.title.clone()),
                        )
                        .child(
                            div()
                                .id("image-crop-close")
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded_full()
                                .bg(rgb(crate::theme::active_palette().bg_elevated))
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(svg_icon("icons/x.svg", 14.0, rgb(crate::theme::active_palette().text_secondary)))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    cancel_close_btn(view, window, cx);
                                })),
                        ),
                )
                // Body
                .child(
                    div()
                        .p(px(20.0))
                        .bg(rgb(crate::theme::active_palette().bg_darker))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(16.0))
                        .child(preview_box)
                        .when_some(state.load_error.clone(), |el, err| {
                            el.child(
                                div()
                                    .text_color(rgb(DND_RED))
                                    .text_size(px(12.0))
                                    .child(err),
                            )
                        })
                        // Controls Bar (Zoom slider + Rotate + Reset + %)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(12.0))
                                // Zoom Slider Row
                                .child(
                                    div()
                                        .w_full()
                                        .px(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(10.0))
                                        .child(
                                            div()
                                                .id("image-crop-zoom-out")
                                                .w(px(28.0))
                                                .h(px(28.0))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(rgb(crate::theme::active_palette().bg_elevated))
                                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(svg_icon(
                                                    "icons/zoom-out.svg",
                                                    14.0,
                                                    rgb(crate::theme::active_palette().text_primary),
                                                ))
                                                .on_click(cx.listener(move |view, _, _, cx| {
                                                    if let Some(st) = get_zoom_out(view) {
                                                        st.set_zoom(st.zoom - 0.15);
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                        .child(zoom_slider)
                                        .child(
                                            div()
                                                .id("image-crop-zoom-in")
                                                .w(px(28.0))
                                                .h(px(28.0))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(rgb(crate::theme::active_palette().bg_elevated))
                                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(svg_icon(
                                                    "icons/zoom-in.svg",
                                                    14.0,
                                                    rgb(crate::theme::active_palette().text_primary),
                                                ))
                                                .on_click(cx.listener(move |view, _, _, cx| {
                                                    if let Some(st) = get_zoom_in(view) {
                                                        st.set_zoom(st.zoom + 0.15);
                                                        cx.notify();
                                                    }
                                                })),
                                        ),
                                )
                                // Extra Action Buttons Row (Girar 90°, Redefinir, Zoom %)
                                .child(
                                    div()
                                        .w_full()
                                        .pt(px(10.0))
                                        .border_t_1()
                                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .when(!state.is_animated_gif, |row| {
                                                    row.child(
                                                        div()
                                                            .id("image-crop-rotate")
                                                            .px(px(10.0))
                                                            .py(px(6.0))
                                                            .rounded(px(6.0))
                                                            .bg(rgb(crate::theme::active_palette().bg_dark))
                                                            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_active)))
                                                            .cursor_pointer()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .child(svg_icon(
                                                                "icons/rotate-cw.svg",
                                                                13.0,
                                                                rgb(crate::theme::active_palette().text_secondary),
                                                            ))
                                                            .child("Girar 90°")
                                                            .on_click(cx.listener(
                                                                move |view, _, _, cx| {
                                                                    if let Some(st) =
                                                                        get_rotate(view)
                                                                    {
                                                                        st.rotate_cw();
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id("image-crop-reset")
                                                        .px(px(10.0))
                                                        .py(px(6.0))
                                                        .rounded(px(6.0))
                                                        .bg(rgb(crate::theme::active_palette().bg_dark))
                                                        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_active)))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .text_color(rgb(crate::theme::active_palette().text_secondary))
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(svg_icon(
                                                            "icons/rotate-ccw.svg",
                                                            13.0,
                                                            rgb(crate::theme::active_palette().text_secondary),
                                                        ))
                                                        .child("Redefinir")
                                                        .on_click(cx.listener(
                                                            move |view, _, _, cx| {
                                                                if let Some(st) = get_reset(view) {
                                                                    st.reset();
                                                                    cx.notify();
                                                                }
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(crate::theme::active_palette().text_muted))
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(if state.is_animated_gif {
                                                    "GIF animado preservado".to_string()
                                                } else {
                                                    zoom_pct
                                                }),
                                        ),
                                ),
                        ),
                )
                // Footer
                .child(
                    div()
                        .px(px(20.0))
                        .py(px(14.0))
                        .bg(rgb(crate::theme::active_palette().bg_darkest))
                        .border_t_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .id("image-crop-cancel")
                                .px(px(14.0))
                                .py(px(8.0))
                                .rounded(px(6.0))
                                .bg(rgb(crate::theme::active_palette().bg_elevated))
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                .cursor_pointer()
                                .text_color(rgb(crate::theme::active_palette().text_primary))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Cancelar")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    cancel_footer_btn(view, window, cx);
                                })),
                        )
                        .child({
                            let mut apply_btn = div()
                                .id("image-crop-apply")
                                .px(px(16.0))
                                .py(px(8.0))
                                .rounded(px(6.0))
                                .bg(rgb(crate::theme::active_palette().brand))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_color(rgb(0xffffff))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(svg_icon("icons/check.svg", 14.0, rgb(0xffffff)))
                                .child("Aplicar");

                            if has_error {
                                apply_btn = apply_btn.opacity(0.5).cursor_default();
                            } else {
                                apply_btn = apply_btn
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        let crop_res =
                                            get_apply(view).map(|st| st.apply_crop());
                                        match crop_res {
                                            Some(Ok(result)) => {
                                                apply_btn_cb(view, result, window, cx);
                                            }
                                            Some(Err(err)) => {
                                                if let Some(st) = get_apply(view) {
                                                    st.load_error = Some(err);
                                                    cx.notify();
                                                }
                                            }
                                            None => {}
                                        }
                                    }));
                            }
                            apply_btn
                        }),
                ),
        )
        .into_any_element()
}
