use futures_util::StreamExt;
use livekit::webrtc::video_frame::VideoBuffer;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use livekit::webrtc::video_track::RtcVideoTrack;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tokio::sync::watch;

/// Decoded RGBA8888 video frame ready for direct GPU upload in `zerovc-gpui`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct StreamChannel {
    tx: watch::Sender<Option<Arc<RgbaFrame>>>,
    last_publish_ms: AtomicU64,
}

impl StreamChannel {
    fn new() -> Self {
        let (tx, _rx) = watch::channel(None);
        Self {
            tx,
            last_publish_ms: AtomicU64::new(0),
        }
    }
}

/// Fast BT.709 limited-range I420 -> RGBA8888 conversion.
pub fn i420_to_rgba(y: &[u8], u: &[u8], v: &[u8], width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    if y.len() < w * h || u.len() < cw * ch || v.len() < cw * ch {
        return Vec::new();
    }

    let mut rgba = vec![255_u8; w * h * 4];
    let pairs = w / 2;
    let has_odd_tail = (w & 1) != 0;

    for py in 0..h {
        let y_row = &y[py * w..(py + 1) * w];
        let uv_off = (py / 2) * cw;
        let u_row = &u[uv_off..uv_off + cw];
        let v_row = &v[uv_off..uv_off + cw];
        let dst_row = &mut rgba[py * w * 4..(py + 1) * w * 4];

        for cx in 0..pairs {
            let d = u_row[cx] as i32 - 128;
            let e = v_row[cx] as i32 - 128;
            let r_off = 459 * e + 128;
            let g_off = -55 * d - 136 * e + 128;
            let b_off = 541 * d + 128;

            let px = cx * 2;
            let c0 = 298 * (y_row[px] as i32 - 16);
            let out0 = &mut dst_row[px * 4..px * 4 + 4];
            out0[0] = ((c0 + r_off) >> 8).clamp(0, 255) as u8;
            out0[1] = ((c0 + g_off) >> 8).clamp(0, 255) as u8;
            out0[2] = ((c0 + b_off) >> 8).clamp(0, 255) as u8;

            let c1 = 298 * (y_row[px + 1] as i32 - 16);
            let out1 = &mut dst_row[(px + 1) * 4..(px + 1) * 4 + 4];
            out1[0] = ((c1 + r_off) >> 8).clamp(0, 255) as u8;
            out1[1] = ((c1 + g_off) >> 8).clamp(0, 255) as u8;
            out1[2] = ((c1 + b_off) >> 8).clamp(0, 255) as u8;
        }

        if has_odd_tail {
            let px = pairs * 2;
            let d = u_row[pairs] as i32 - 128;
            let e = v_row[pairs] as i32 - 128;
            let c = 298 * (y_row[px] as i32 - 16);
            let out = &mut dst_row[px * 4..px * 4 + 4];
            out[0] = ((c + 459 * e + 128) >> 8).clamp(0, 255) as u8;
            out[1] = ((c - 55 * d - 136 * e + 128) >> 8).clamp(0, 255) as u8;
            out[2] = ((c + 541 * d + 128) >> 8).clamp(0, 255) as u8;
        }
    }

    rgba
}

/// Zero-HTTP in-memory 60fps RGBA frame hub backed by `tokio::sync::watch`
/// (single-slot backpressure: newest frame wins, zero frame queue buildup).
#[derive(Clone)]
pub struct VideoFrameHub {
    epoch: Instant,
    stop_tx: watch::Sender<bool>,
    channels: Arc<RwLock<HashMap<String, Arc<StreamChannel>>>>,
    remote_tasks: Arc<RwLock<HashMap<String, watch::Sender<bool>>>>,
}

impl Default for VideoFrameHub {
    fn default() -> Self {
        Self::new()
    }
}

impl VideoFrameHub {
    pub fn new() -> Self {
        let (stop_tx, _stop_rx) = watch::channel(false);
        Self {
            epoch: Instant::now(),
            stop_tx,
            channels: Arc::new(RwLock::new(HashMap::new())),
            remote_tasks: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
        if let Ok(mut tasks) = self.remote_tasks.write() {
            for (_, tx) in tasks.drain() {
                let _ = tx.send(true);
            }
        }
    }

    #[inline]
    pub fn has_viewers(&self, stream_key: &str) -> bool {
        let Ok(map) = self.channels.read() else {
            return false;
        };
        let Some(ch) = map.get(stream_key) else {
            return false;
        };
        if ch.tx.receiver_count() > 0 {
            true
        } else {
            if ch.tx.borrow().is_some() {
                let _ = ch.tx.send_replace(None);
            }
            false
        }
    }

    /// Atomically checks viewer presence and FPS throttle BEFORE allocating/converting frames.
    /// Clears any stale buffered frame if all viewers have disconnected.
    pub fn try_claim_publish_slot(&self, stream_key: &str, max_fps: u32) -> bool {
        let Ok(map) = self.channels.read() else {
            return false;
        };
        let Some(channel) = map.get(stream_key) else {
            return false;
        };
        if channel.tx.receiver_count() == 0 {
            if channel.tx.borrow().is_some() {
                let _ = channel.tx.send_replace(None);
            }
            return false;
        }
        let min_interval_ms = if max_fps >= 60 {
            16
        } else {
            (1000 / max_fps.max(1)) as u64
        };
        let now_ms = self.epoch.elapsed().as_millis() as u64 + 1;
        let prev = channel.last_publish_ms.load(Ordering::Relaxed);
        if prev > 0 && now_ms.saturating_sub(prev) < min_interval_ms {
            return false;
        }
        channel
            .last_publish_ms
            .compare_exchange(prev, now_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }

    /// Subscribe to decoded `RgbaFrame` updates for `stream_key`.
    /// Dropping the returned receiver automatically releases the viewer slot.
    pub fn subscribe(&self, stream_key: &str) -> watch::Receiver<Option<Arc<RgbaFrame>>> {
        if let Ok(map) = self.channels.read() {
            if let Some(ch) = map.get(stream_key) {
                return ch.tx.subscribe();
            }
        }
        let mut map = self.channels.write().unwrap_or_else(|e| e.into_inner());
        let ch = map
            .entry(stream_key.to_string())
            .or_insert_with(|| Arc::new(StreamChannel::new()));
        ch.tx.subscribe()
    }

    /// Publish a tightly packed I420 frame (`width * height * 3 / 2` bytes) for `stream_key`.
    /// No-ops immediately when no viewer is subscribed. Caps at ~60fps for screen shares and ~30fps otherwise.
    pub fn publish_i420(&self, stream_key: &str, width: u32, height: u32, i420_bytes: Vec<u8>) {
        let max_fps = if stream_key.contains("screen") { 60 } else { 30 };
        self.publish_i420_with_max_fps(stream_key, width, height, i420_bytes, max_fps);
    }

    pub fn publish_i420_with_max_fps(
        &self,
        stream_key: &str,
        width: u32,
        height: u32,
        i420_bytes: Vec<u8>,
        max_fps: u32,
    ) {
        if !self.try_claim_publish_slot(stream_key, max_fps) {
            return;
        }
        self.publish_i420_claimed(stream_key, width, height, i420_bytes);
    }

    /// Converts and publishes a packed I420 frame after `try_claim_publish_slot` succeeded.
    pub fn publish_i420_claimed(
        &self,
        stream_key: &str,
        width: u32,
        height: u32,
        i420_bytes: Vec<u8>,
    ) {
        let w = width as usize;
        let h = height as usize;
        if w == 0 || h == 0 {
            return;
        }
        let cw = w.div_ceil(2);
        let ch = h.div_ceil(2);
        let y_len = w * h;
        let uv_len = cw * ch;
        let expected_len = y_len + uv_len * 2;
        if i420_bytes.len() < expected_len {
            return;
        }

        let Some(channel) = self
            .channels
            .read()
            .ok()
            .and_then(|m| m.get(stream_key).cloned())
        else {
            return;
        };
        if channel.tx.receiver_count() == 0 {
            if channel.tx.borrow().is_some() {
                let _ = channel.tx.send_replace(None);
            }
            return;
        }

        let y = &i420_bytes[..y_len];
        let u = &i420_bytes[y_len..y_len + uv_len];
        let v = &i420_bytes[y_len + uv_len..expected_len];
        let rgba = i420_to_rgba(y, u, v, width, height);

        let _ = channel
            .tx
            .send_replace(Some(Arc::new(RgbaFrame { width, height, rgba })));
    }

    /// Spawns a tokio task consuming `NativeVideoStream` and converting/publishing RGBA only when viewers are subscribed.
    pub fn attach_remote_video_track(
        &self,
        stream_key: String,
        rtc_track: RtcVideoTrack,
        max_fps: u32,
    ) {
        let (task_stop_tx, mut task_stop_rx) = watch::channel(false);
        if let Ok(mut tasks) = self.remote_tasks.write() {
            if let Some(prev) = tasks.insert(stream_key.clone(), task_stop_tx) {
                let _ = prev.send(true);
            }
        }

        let hub = self.clone();
        let mut hub_stop_rx = self.stop_tx.subscribe();
        tokio::spawn(async move {
            let mut stream = NativeVideoStream::new(rtc_track);
            loop {
                if *hub_stop_rx.borrow() || *task_stop_rx.borrow() {
                    break;
                }
                let frame = tokio::select! {
                    maybe_frame = stream.next() => match maybe_frame {
                        Some(f) => f,
                        None => break,
                    },
                    res = hub_stop_rx.changed() => {
                        if res.is_err() || *hub_stop_rx.borrow() {
                            break;
                        }
                        continue;
                    }
                    res = task_stop_rx.changed() => {
                        if res.is_err() || *task_stop_rx.borrow() {
                            break;
                        }
                        continue;
                    }
                };
                if !hub.try_claim_publish_slot(&stream_key, max_fps) {
                    continue;
                }

                let i420 = frame.buffer.to_i420();
                let w = i420.width() as usize;
                let h = i420.height() as usize;
                if w == 0 || h == 0 {
                    continue;
                }

                let (sy, su, sv) = i420.strides();
                let (y_data, u_data, v_data) = i420.data();
                let packed = pack_i420_planes(w, h, sy as usize, su as usize, sv as usize, y_data, u_data, v_data);
                hub.publish_i420_claimed(&stream_key, w as u32, h as u32, packed);
            }
            stream.close();
        });
    }

    pub fn remove_stream(&self, stream_key: &str) {
        if let Ok(mut tasks) = self.remote_tasks.write() {
            if let Some(tx) = tasks.remove(stream_key) {
                let _ = tx.send(true);
            }
        }
        if let Ok(mut channels) = self.channels.write() {
            channels.remove(stream_key);
        }
    }
}

pub fn pack_i420_planes(
    w: usize,
    h: usize,
    sy: usize,
    su: usize,
    sv: usize,
    y: &[u8],
    u: &[u8],
    v: &[u8],
) -> Vec<u8> {
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let mut out = Vec::with_capacity(w * h + cw * ch * 2);

    if sy == w && y.len() >= w * h {
        out.extend_from_slice(&y[..w * h]);
    } else {
        for row in 0..h {
            let start = row * sy;
            if start + w <= y.len() {
                out.extend_from_slice(&y[start..start + w]);
            }
        }
    }

    if su == cw && u.len() >= cw * ch {
        out.extend_from_slice(&u[..cw * ch]);
    } else {
        for row in 0..ch {
            let start = row * su;
            if start + cw <= u.len() {
                out.extend_from_slice(&u[start..start + cw]);
            }
        }
    }

    if sv == cw && v.len() >= cw * ch {
        out.extend_from_slice(&v[..cw * ch]);
    } else {
        for row in 0..ch {
            let start = row * sv;
            if start + cw <= v.len() {
                out.extend_from_slice(&v[start..start + cw]);
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_camera::rgb24_to_i420;

    #[test]
    fn i420_to_rgba_converts_white_black_and_red_bt709() {
        // White
        let y_white = [235_u8; 8];
        let u_neutral = [128_u8; 2];
        let v_neutral = [128_u8; 2];
        let rgba_white = i420_to_rgba(&y_white, &u_neutral, &v_neutral, 4, 2);
        assert_eq!(rgba_white.len(), 4 * 2 * 4);
        assert!(rgba_white.chunks_exact(4).all(|px| px == [255, 255, 255, 255]));

        // Black
        let y_black = [16_u8; 8];
        let rgba_black = i420_to_rgba(&y_black, &u_neutral, &v_neutral, 4, 2);
        assert!(rgba_black.chunks_exact(4).all(|px| px == [0, 0, 0, 255]));

        // Red roundtrip from rgb24_to_i420 -> i420_to_rgba
        let red_rgb: Vec<u8> = [255_u8, 0, 0].repeat(4 * 2);
        let red_i420 = rgb24_to_i420(&red_rgb, 4, 2);
        let rgba_red = i420_to_rgba(&red_i420[..8], &red_i420[8..10], &red_i420[10..12], 4, 2);
        for px in rgba_red.chunks_exact(4) {
            assert!(px[0] >= 250, "expected R~255, got {}", px[0]);
            assert!(px[1] <= 4, "expected G~0, got {}", px[1]);
            assert!(px[2] <= 4, "expected B~0, got {}", px[2]);
            assert_eq!(px[3], 255);
        }
    }

    #[tokio::test]
    async fn video_hub_subscribe_publish_and_backpressure_work_in_memory() {
        let hub = VideoFrameHub::new();
        let stream_key = "alice:screen_share";

        assert!(!hub.has_viewers(stream_key));

        // Publish without viewers is a no-op
        hub.publish_i420(stream_key, 4, 2, vec![235; 12]);

        let mut rx = hub.subscribe(stream_key);
        assert!(hub.has_viewers(stream_key));
        assert!(rx.borrow().is_none());

        // Publish first frame (black: Y=16, U=128, V=128)
        let mut black_i420 = vec![16_u8; 8];
        black_i420.extend_from_slice(&[128_u8; 4]);
        hub.publish_i420_with_max_fps(stream_key, 4, 2, black_i420, 60);

        rx.changed().await.unwrap();
        let frame1 = rx.borrow_and_update().clone().expect("frame1");
        assert_eq!(frame1.width, 4);
        assert_eq!(frame1.height, 2);
        assert_eq!(&frame1.rgba[..4], &[0, 0, 0, 255]);

        // Wait past 16ms throttle and publish two frames; single-slot watch keeps newest only
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let mut white_i420 = vec![235_u8; 8];
        white_i420.extend_from_slice(&[128_u8; 4]);
        hub.publish_i420_with_max_fps(stream_key, 4, 2, white_i420, 60);

        rx.changed().await.unwrap();
        let frame2 = rx.borrow_and_update().clone().expect("frame2");
        assert_eq!(&frame2.rgba[..4], &[255, 255, 255, 255]);

        // Dropping receiver drops viewer count back to zero and clears buffered frame
        drop(rx);
        assert!(!hub.has_viewers(stream_key));
        let rx_after = hub.subscribe(stream_key);
        assert!(rx_after.borrow().is_none(), "stale frame should be cleared when unviewed");
        drop(rx_after);
        hub.stop();
    }
}
