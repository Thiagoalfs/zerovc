use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    div, img, rgb, App, Context, Entity, IntoElement, ObjectFit, ParentElement, Render,
    RenderImage, Styled, StyledImage, Subscription, Task, Window,
};
use smallvec::{smallvec, SmallVec};
use zerovc_media::RgbaFrame;

use crate::bridge::AppBridge;


const FRAME_MIN_INTERVAL: Duration = Duration::from_millis(33); // ~30fps UI preview cap
const MAX_PREVIEW_WIDTH: u32 = 960;
const RETRY_SUBSCRIBE_DELAY: Duration = Duration::from_millis(250);
/// Number of subsequent `render()` frames to wait before calling `window.drop_image`
/// on a retired `RenderImage`. GPUI's `BladeRenderer::draw` keeps the previous frame
/// in flight on Vulkan (`last_sync_point`), so dropping an atlas page immediately on
/// the next frame destroys an in-flight `VkImage` (`VK_ERROR_DEVICE_LOST`).
const GPU_RETIRE_DELAY_FRAMES: u64 = 3;
const RELEASE_DROP_DELAY: Duration = Duration::from_millis(150);

fn drain_ready_retired<T>(
    queue: &mut VecDeque<(u64, T)>,
    current_gen: u64,
    delay_frames: u64,
) -> Vec<T> {
    let mut ready = Vec::new();
    while let Some((retired_gen, _)) = queue.front() {
        if current_gen.wrapping_sub(*retired_gen) >= delay_frames {
            if let Some((_, item)) = queue.pop_front() {
                ready.push(item);
            }
        } else {
            break;
        }
    }
    ready
}

/// Converts a decoded `RgbaFrame` (RGBA8888) into a GPU-ready `RenderImage` (BGRA8888),
/// downscaling oversized frames in a single pass so GPUI's texture atlas stays fast and fluid.
fn rgba_frame_to_render_image(frame: &RgbaFrame) -> Option<Arc<RenderImage>> {
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let expected = src_w.checked_mul(src_h)?.checked_mul(4)?;
    if frame.rgba.len() < expected {
        return None;
    }

    let (dst_w, dst_h, bgra) = if frame.width > MAX_PREVIEW_WIDTH {
        let dw = MAX_PREVIEW_WIDTH as usize;
        let dh = ((src_h * dw) / src_w).max(1);
        let mut out = vec![0u8; dw * dh * 4];
        let src = &frame.rgba[..expected];
        for y in 0..dh {
            let sy = (y * src_h) / dh;
            let src_row = sy * src_w * 4;
            let dst_row = y * dw * 4;
            for x in 0..dw {
                let sx = (x * src_w) / dw;
                let si = src_row + sx * 4;
                let di = dst_row + x * 4;
                out[di] = src[si + 2];
                out[di + 1] = src[si + 1];
                out[di + 2] = src[si];
                out[di + 3] = src[si + 3];
            }
        }
        (dw as u32, dh as u32, out)
    } else {
        let mut out = frame.rgba[..expected].to_vec();
        for pixel in out.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        (frame.width, frame.height, out)
    };

    let img_buf = image::RgbaImage::from_raw(dst_w, dst_h, bgra)?;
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
    paused: Arc<AtomicBool>,
    pause_notify: Arc<tokio::sync::Notify>,
    frame_painted: Arc<tokio::sync::Notify>,
    current_frame: Option<Arc<RenderImage>>,
    paint_generation: u64,
    retired_frames: VecDeque<(u64, Arc<RenderImage>)>,
    _pump_task: Task<()>,
    _release_sub: Subscription,
}

impl VideoSurfaceView {
    pub fn new(bridge: Entity<AppBridge>, stream_key: String, cx: &mut Context<Self>) -> Self {
        let (media, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.media), b.rt.clone())
        };

        let paused = Arc::new(AtomicBool::new(false));
        let pause_notify = Arc::new(tokio::sync::Notify::new());
        let frame_painted = Arc::new(tokio::sync::Notify::new());
        let paused_for_task = Arc::clone(&paused);
        let notify_for_task = Arc::clone(&pause_notify);
        let painted_for_task = Arc::clone(&frame_painted);

        let (frame_tx, mut frame_rx) =
            tokio::sync::watch::channel::<Option<Arc<RenderImage>>>(None);
        let key_for_task = stream_key.clone();

        rt.spawn(async move {
            'outer: loop {
                if frame_tx.is_closed() {
                    break;
                }

                if paused_for_task.load(Ordering::Relaxed) {
                    if frame_tx.borrow().is_some() {
                        let _ = frame_tx.send_replace(None);
                    }
                    tokio::select! {
                        _ = notify_for_task.notified() => continue,
                        _ = frame_tx.closed() => break 'outer,
                    }
                }

                let Some(mut rx) = media.subscribe_video(&key_for_task).await else {
                    if frame_tx.borrow().is_some() {
                        let _ = frame_tx.send_replace(None);
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(RETRY_SUBSCRIBE_DELAY) => continue,
                        _ = notify_for_task.notified() => continue,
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
                    if paused_for_task.load(Ordering::Relaxed) {
                        drop(rx);
                        if frame_tx.borrow().is_some() {
                            let _ = frame_tx.send_replace(None);
                        }
                        continue 'outer;
                    }

                    let changed_res = tokio::select! {
                        res = rx.changed() => res,
                        _ = notify_for_task.notified() => {
                            if paused_for_task.load(Ordering::Relaxed) {
                                drop(rx);
                                if frame_tx.borrow().is_some() {
                                    let _ = frame_tx.send_replace(None);
                                }
                                continue 'outer;
                            }
                            continue;
                        }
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
                                _ = notify_for_task.notified() => {
                                    if paused_for_task.load(Ordering::Relaxed) {
                                        drop(rx);
                                        if frame_tx.borrow().is_some() {
                                            let _ = frame_tx.send_replace(None);
                                        }
                                        continue 'outer;
                                    }
                                }
                                _ = frame_tx.closed() => break 'outer,
                            }
                        }
                    }

                    let maybe_rgba = rx.borrow_and_update().clone();
                    let next_render = maybe_rgba.as_deref().and_then(rgba_frame_to_render_image);
                    let sent_frame = next_render.is_some();
                    let _ = frame_tx.send_replace(next_render);
                    last_sent_at = Some(Instant::now());

                    // Paint-acknowledged backpressure: wait for GPUI to paint the frame
                    // (with a 250ms safety timeout) before decoding/uploading another texture,
                    // so video frames can never starve input events on the UI thread.
                    if sent_frame {
                        tokio::select! {
                            _ = painted_for_task.notified() => {},
                            _ = tokio::time::sleep(Duration::from_millis(250)) => {},
                            _ = notify_for_task.notified() => {},
                            _ = frame_tx.closed() => break 'outer,
                        }
                    }
                }

                tokio::select! {
                    _ = tokio::time::sleep(RETRY_SUBSCRIBE_DELAY) => {},
                    _ = notify_for_task.notified() => {},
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
            paused,
            pause_notify,
            frame_painted,
            current_frame: None,
            paint_generation: 0,
            retired_frames: VecDeque::new(),
            _pump_task: pump_task,
            _release_sub: release_sub,
        }
    }

    pub fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        let prev = self.paused.swap(paused, Ordering::Relaxed);
        if prev != paused {
            if paused {
                self.set_next_frame(None, cx);
            }
            self.pause_notify.notify_waiters();
            cx.notify();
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
            self.retired_frames.push_back((self.paint_generation, old));
        }
        self.current_frame = next;
        cx.notify();
    }

    fn drop_all_images_in_app(&mut self, cx: &mut App) {
        let mut images: Vec<Arc<RenderImage>> =
            self.retired_frames.drain(..).map(|(_, img)| img).collect();
        if let Some(curr) = self.current_frame.take() {
            images.push(curr);
        }
        if images.is_empty() {
            return;
        }
        // Defer dropping atlas textures until after the next rendered frames have
        // completed on the GPU, avoiding BladeAtlasStorage::index(None) panics and
        // VK_ERROR_DEVICE_LOST on in-flight Vulkan textures.
        cx.spawn(async move |cx| {
            cx.background_executor().timer(RELEASE_DROP_DELAY).await;
            let _ = cx.update(|cx| {
                for img in images {
                    cx.drop_image(img, None);
                }
            });
        })
        .detach();
    }
}

impl Render for VideoSurfaceView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.paint_generation = self.paint_generation.wrapping_add(1);
        for old in drain_ready_retired(
            &mut self.retired_frames,
            self.paint_generation,
            GPU_RETIRE_DELAY_FRAMES,
        ) {
            let _ = window.drop_image(old);
        }
        self.frame_painted.notify_one();

        if self.paused.load(Ordering::Relaxed) {
            div()
                .size_full()
                .bg(rgb(crate::theme::active_palette().bg_darkest))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(crate::theme::active_palette().text_muted))
                .text_xs()
                .child("Preview pausado (janela em segundo plano)")
        } else if let Some(ref frame) = self.current_frame {
            div()
                .size_full()
                .bg(rgb(crate::theme::active_palette().bg_darkest))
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
                .bg(rgb(crate::theme::active_palette().bg_darkest))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(crate::theme::active_palette().text_muted))
                .text_xs()
                .child("Aguardando vídeo...")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_images_wait_for_gpu_flight_delay_before_drop() {
        let mut q: VecDeque<(u64, &'static str)> = VecDeque::new();
        // Frame 1 rendered at gen 1, retired before gen 2.
        q.push_back((1, "frame-1"));
        assert!(drain_ready_retired(&mut q, 2, GPU_RETIRE_DELAY_FRAMES).is_empty());
        assert!(drain_ready_retired(&mut q, 3, GPU_RETIRE_DELAY_FRAMES).is_empty());

        // Frame 2 retired at gen 2.
        q.push_back((2, "frame-2"));
        // At gen 4 (4 - 1 == 3), only frame-1 is safe to drop.
        assert_eq!(
            drain_ready_retired(&mut q, 4, GPU_RETIRE_DELAY_FRAMES),
            vec!["frame-1"]
        );
        assert_eq!(q.len(), 1);

        // At gen 5 (5 - 2 == 3), frame-2 is safe to drop.
        assert_eq!(
            drain_ready_retired(&mut q, 5, GPU_RETIRE_DELAY_FRAMES),
            vec!["frame-2"]
        );
        assert!(q.is_empty());
    }

    #[test]
    fn rgba_frame_to_render_image_downscales_oversized_and_rejects_invalid() {
        let invalid = RgbaFrame {
            width: 0,
            height: 10,
            rgba: vec![],
        };
        assert!(rgba_frame_to_render_image(&invalid).is_none());

        let short = RgbaFrame {
            width: 10,
            height: 10,
            rgba: vec![0u8; 10],
        };
        assert!(rgba_frame_to_render_image(&short).is_none());

        // 1920x1080 should downscale to 960x540
        let hd = RgbaFrame {
            width: 1920,
            height: 1080,
            rgba: vec![255u8; 1920 * 1080 * 4],
        };
        let rendered = rgba_frame_to_render_image(&hd).expect("valid HD frame");
        let sz = rendered.size(0);
        assert_eq!(u32::from(sz.width), MAX_PREVIEW_WIDTH);
        assert_eq!(u32::from(sz.height), 540);
    }
}
