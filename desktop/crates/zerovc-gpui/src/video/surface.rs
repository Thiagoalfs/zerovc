use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    div, img, px, rgb, App, Context, Entity, IntoElement, ObjectFit, ParentElement, Render,
    RenderImage, Styled, StyledImage, Subscription, Task, Window,
};
use smallvec::{smallvec, SmallVec};
use zerovc_media::RgbaFrame;

use crate::bridge::AppBridge;
use crate::theme::{BG_DARKEST, TEXT_MUTED};

const FRAME_MIN_INTERVAL: Duration = Duration::from_millis(16); // ~60fps cap
const RETRY_SUBSCRIBE_DELAY: Duration = Duration::from_millis(250);

/// Converts a decoded `RgbaFrame` (RGBA8888) into a GPU-ready `RenderImage` (BGRA8888).
fn rgba_frame_to_render_image(frame: &RgbaFrame) -> Option<Arc<RenderImage>> {
    if frame.width == 0 || frame.height == 0 {
        return None;
    }
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)?
        .checked_mul(4)?;
    if frame.rgba.len() < expected {
        return None;
    }

    let mut bgra = frame.rgba[..expected].to_vec();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }

    let img_buf = image::RgbaImage::from_raw(frame.width, frame.height, bgra)?;
    let frames: SmallVec<[image::Frame; 1]> = smallvec![image::Frame::new(img_buf)];
    Some(Arc::new(RenderImage::new(frames)))
}

/// 60fps GPUI video renderer subscribed to `MediaBridge::subscribe_video(&stream_key)`.
///
/// Decodes and swizzles frames off the UI thread and explicitly drops replaced
/// `RenderImage` textures via `window.drop_image(...)` to prevent VRAM leaks.
pub struct VideoSurfaceView {
    _bridge: Entity<AppBridge>,
    stream_key: String,
    current_frame: Option<Arc<RenderImage>>,
    prev_frame: Option<Arc<RenderImage>>,
    extra_stale_frames: Vec<Arc<RenderImage>>,
    _pump_task: Task<()>,
    _release_sub: Subscription,
}

impl VideoSurfaceView {
    pub fn new(bridge: Entity<AppBridge>, stream_key: String, cx: &mut Context<Self>) -> Self {
        let (media, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.media), b.rt.clone())
        };

        let (frame_tx, mut frame_rx) =
            tokio::sync::watch::channel::<Option<Arc<RenderImage>>>(None);
        let key_for_task = stream_key.clone();

        rt.spawn(async move {
            'outer: loop {
                if frame_tx.is_closed() {
                    break;
                }

                let Some(mut rx) = media.subscribe_video(&key_for_task).await else {
                    if frame_tx.borrow().is_some() {
                        let _ = frame_tx.send_replace(None);
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(RETRY_SUBSCRIBE_DELAY) => continue,
                        _ = frame_tx.closed() => break 'outer,
                    }
                };

                let mut last_sent_at: Option<Instant> = None;

                // Deliver any frame already buffered in the watch channel upon subscribe.
                let initial = rx.borrow_and_update().clone();
                if let Some(ref rgba) = initial {
                    if let Some(rendered) = rgba_frame_to_render_image(rgba) {
                        let _ = frame_tx.send_replace(Some(rendered));
                        last_sent_at = Some(Instant::now());
                    }
                }

                loop {
                    let changed_res = tokio::select! {
                        res = rx.changed() => res,
                        _ = frame_tx.closed() => break 'outer,
                    };

                    if changed_res.is_err() {
                        if frame_tx.borrow().is_some() {
                            let _ = frame_tx.send_replace(None);
                        }
                        break;
                    }

                    if let Some(last) = last_sent_at {
                        let elapsed = last.elapsed();
                        if elapsed < FRAME_MIN_INTERVAL {
                            tokio::select! {
                                _ = tokio::time::sleep(FRAME_MIN_INTERVAL - elapsed) => {},
                                _ = frame_tx.closed() => break 'outer,
                            }
                        }
                    }

                    let maybe_rgba = rx.borrow_and_update().clone();
                    let next_render = maybe_rgba.as_deref().and_then(rgba_frame_to_render_image);
                    let _ = frame_tx.send_replace(next_render);
                    last_sent_at = Some(Instant::now());
                }

                tokio::select! {
                    _ = tokio::time::sleep(RETRY_SUBSCRIBE_DELAY) => {},
                    _ = frame_tx.closed() => break 'outer,
                }
            }
        });

        let pump_task = cx.spawn(async move |this, cx| {
            while frame_rx.changed().await.is_ok() {
                let next = frame_rx.borrow_and_update().clone();
                if this
                    .update(cx, |surface, cx| {
                        surface.set_next_frame(next, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let release_sub = cx.on_release(|this, cx| {
            this.drop_all_images_in_app(cx);
        });

        Self {
            _bridge: bridge,
            stream_key,
            current_frame: None,
            prev_frame: None,
            extra_stale_frames: Vec::new(),
            _pump_task: pump_task,
            _release_sub: release_sub,
        }
    }

    #[allow(dead_code)]
    pub fn stream_key(&self) -> &str {
        &self.stream_key
    }

    #[allow(dead_code)]
    pub fn has_frame(&self) -> bool {
        self.current_frame.is_some()
    }

    fn set_next_frame(&mut self, next: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if let Some(old) = self.current_frame.take() {
            if let Some(even_older) = self.prev_frame.replace(old) {
                self.extra_stale_frames.push(even_older);
            }
        }
        self.current_frame = next;
        cx.notify();
    }

    fn drop_all_images_in_app(&mut self, cx: &mut App) {
        if let Some(prev) = self.prev_frame.take() {
            cx.drop_image(prev, None);
        }
        for stale in self.extra_stale_frames.drain(..) {
            cx.drop_image(stale, None);
        }
        if let Some(curr) = self.current_frame.take() {
            cx.drop_image(curr, None);
        }
    }
}

impl Render for VideoSurfaceView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(prev) = self.prev_frame.take() {
            let _ = window.drop_image(prev);
        }
        for stale in self.extra_stale_frames.drain(..) {
            let _ = window.drop_image(stale);
        }

        if let Some(ref frame) = self.current_frame {
            div()
                .size_full()
                .bg(rgb(BG_DARKEST))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    img(Arc::clone(frame))
                        .w_full()
                        .h_full()
                        .object_fit(ObjectFit::Contain),
                )
        } else {
            div()
                .size_full()
                .bg(rgb(BG_DARKEST))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(TEXT_MUTED))
                .text_xs()
                .child("Aguardando vídeo...")
        }
    }
}
