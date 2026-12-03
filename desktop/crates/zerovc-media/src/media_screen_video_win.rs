use crate::media_video_hub::{pack_i420_planes, VideoFrameHub};
use crate::screenshare::bgra_scale_to_i420;
use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
use livekit::webrtc::video_source::native::NativeVideoSource;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

struct RawFrameMsg {
    bgra: Vec<u8>,
    src_w: usize,
    src_h: usize,
}

struct CaptureFlags {
    frame_tx: SyncSender<RawFrameMsg>,
    stop: Arc<AtomicBool>,
    frame_interval: Duration,
    ready: Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<Result<(), String>>>>>,
}

struct WgcHandler {
    flags: CaptureFlags,
    last_frame: Instant,
}

impl GraphicsCaptureApiHandler for WgcHandler {
    type Flags = CaptureFlags;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        if let Ok(mut guard) = ctx.flags.ready.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(Ok(()));
            }
        }
        Ok(Self {
            flags: ctx.flags,
            last_frame: Instant::now() - Duration::from_secs(1),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        capture_control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        if self.flags.stop.load(Ordering::Relaxed) {
            capture_control.stop();
            return Ok(());
        }

        let now = Instant::now();
        if now.duration_since(self.last_frame) < self.flags.frame_interval {
            return Ok(());
        }
        self.last_frame = now;

        let src_w = frame.width() as usize;
        let src_h = frame.height() as usize;
        let mut buf = frame.buffer()?;
        let bgra = buf.as_nopadding_buffer()?.to_vec();

        // Non-blocking handoff: drop frame if conversion worker is busy instead of stalling WGC
        let _ = self.flags.frame_tx.try_send(RawFrameMsg { bgra, src_w, src_h });
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.flags.stop.store(true, Ordering::Relaxed);
        Ok(())
    }
}

pub async fn run_video_capture(
    source_id: String,
    width: u32,
    height: u32,
    fps: u32,
    source: NativeVideoSource,
    video_hub: Arc<VideoFrameHub>,
    preview_key: String,
    stop: Arc<AtomicBool>,
    ready: tokio::sync::oneshot::Sender<Result<(), String>>,
) -> Result<(), String> {
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();

    // Dedicated OS thread: WGC calls RoInitialize(MTA) + CreateDispatcherQueueController,
    // which fails if run on a reused Tokio blocking thread with an existing COM/dispatcher state.
    std::thread::Builder::new()
        .name("zerovc-wgc".to_string())
        .spawn(move || {
            let (frame_tx, frame_rx) = mpsc::sync_channel::<RawFrameMsg>(1);
            let target_w = width as usize;
            let target_h = height as usize;
            let w_stop = Arc::clone(&stop);

            let worker = std::thread::spawn(move || {
                let start_ts = Instant::now();
                let mut cached_src_w = 0usize;
                let mut sx_map: Vec<usize> = Vec::new();
                while let Ok(msg) = frame_rx.recv() {
                    if w_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if msg.src_w != cached_src_w {
                        cached_src_w = msg.src_w;
                        sx_map = (0..target_w).map(|dx| (dx * msg.src_w) / target_w).collect();
                    }

                    let mut i420 = I420Buffer::new(target_w as u32, target_h as u32);
                    bgra_scale_to_i420(
                        &msg.bgra,
                        msg.src_w,
                        msg.src_h,
                        &mut i420,
                        target_w,
                        target_h,
                        &sx_map,
                    );

                    if video_hub.try_claim_publish_slot(&preview_key, 60) {
                        let (sy, su, sv) = i420.strides();
                        let (y_plane, u_plane, v_plane) = i420.data();
                        let raw = pack_i420_planes(
                            target_w,
                            target_h,
                            sy as usize,
                            su as usize,
                            sv as usize,
                            y_plane,
                            u_plane,
                            v_plane,
                        );
                        video_hub.publish_i420_claimed(&preview_key, width, height, raw);
                    }

                    source.capture_frame(&VideoFrame {
                        rotation: VideoRotation::VideoRotation0,
                        timestamp_us: start_ts.elapsed().as_micros() as i64,
                        buffer: i420,
                        frame_metadata: None,
                    });
                }
            });

            let ready_shared = Arc::new(std::sync::Mutex::new(Some(ready)));
            let flags = CaptureFlags {
                frame_tx,
                stop: Arc::clone(&stop),
                // Allow 1.5ms DWM jitter tolerance so 60Hz WGC callbacks don't drop to 30fps
                frame_interval: Duration::from_micros(1_000_000 / fps.max(1) as u64)
                    .saturating_sub(Duration::from_micros(1500)),
                ready: Arc::clone(&ready_shared),
            };

            let res = if source_id.starts_with("window:") {
                let parts: Vec<&str> = source_id.split(':').collect();
                match parts.get(1).and_then(|s| s.parse::<isize>().ok()) {
                    Some(hwnd_val) => {
                        let window = Window::from_raw_hwnd(hwnd_val as *mut std::ffi::c_void);
                        let settings = Settings::new(
                            window,
                            CursorCaptureSettings::Default,
                            DrawBorderSettings::Default,
                            SecondaryWindowSettings::Default,
                            MinimumUpdateIntervalSettings::Default,
                            DirtyRegionSettings::Default,
                            ColorFormat::Bgra8,
                            flags,
                        );
                        WgcHandler::start(settings)
                            .map_err(|e| format!("WGC window capture error: {e}"))
                    }
                    None => Err(format!("Invalid window HWND in source_id: {source_id}")),
                }
            } else {
                let monitor_idx: usize = source_id
                    .split(':')
                    .nth(1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                match Monitor::enumerate()
                    .ok()
                    .and_then(|list| list.into_iter().nth(monitor_idx))
                    .or_else(|| Monitor::primary().ok())
                {
                    Some(monitor) => {
                        let settings = Settings::new(
                            monitor,
                            CursorCaptureSettings::Default,
                            DrawBorderSettings::Default,
                            SecondaryWindowSettings::Default,
                            MinimumUpdateIntervalSettings::Default,
                            DirtyRegionSettings::Default,
                            ColorFormat::Bgra8,
                            flags,
                        );
                        WgcHandler::start(settings)
                            .map_err(|e| format!("WGC monitor capture error: {e}"))
                    }
                    None => Err("Failed to get monitor for capture".to_string()),
                }
            };

            if let Err(ref err) = res {
                if let Ok(mut guard) = ready_shared.lock() {
                    if let Some(tx) = guard.take() {
                        let _ = tx.send(Err(err.clone()));
                    }
                }
            }

            stop.store(true, Ordering::Relaxed);
            let _ = worker.join();
            let _ = done_tx.send(res);
        })
        .map_err(|e| format!("Failed to spawn WGC thread: {e}"))?;

    done_rx
        .await
        .map_err(|_| "WGC thread exited unexpectedly".to_string())?
}
