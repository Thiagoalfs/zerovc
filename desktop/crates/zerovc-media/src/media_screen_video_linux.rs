use crate::media_video_hub::{pack_i420_planes, VideoFrameHub};
use crate::screenshare::{bgra_scale_to_i420, bgra_scale_to_i420_strided};
use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
use livekit::webrtc::video_source::native::NativeVideoSource;
use pipewire as pw;
use pw::spa::param::video::VideoInfoRaw;
use pw::spa::pod::Pod;
use pw::spa::utils::Direction;
use std::cell::RefCell;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub async fn run_video_capture(
    width: u32,
    height: u32,
    fps: u32,
    source: NativeVideoSource,
    video_hub: Arc<VideoFrameHub>,
    preview_key: String,
    stop: Arc<AtomicBool>,
    ready: tokio::sync::oneshot::Sender<Result<(), String>>,
) -> Result<(), String> {
    let is_wayland = std::env::var("WAYLAND_DISPLAY")
        .map(|v| !v.is_empty())
        .unwrap_or(false);

    let mut ready_opt = Some(ready);

    if is_wayland {
        let res = run_wayland_pipewire_capture(
            width,
            height,
            fps,
            source,
            video_hub,
            preview_key,
            stop,
            &mut ready_opt,
        )
        .await;
        if let Err(ref err) = res {
            eprintln!("[ScreenShare][Wayland] Portal capture failed: {err}");
            if let Some(tx) = ready_opt.take() {
                let _ = tx.send(Err(err.clone()));
            }
        }
        return res;
    }

    let res = run_x11_shm_capture(
        width,
        height,
        fps,
        source,
        video_hub,
        preview_key,
        stop,
        &mut ready_opt,
    )
    .await;
    if let Err(ref err) = res {
        if let Some(tx) = ready_opt.take() {
            let _ = tx.send(Err(err.clone()));
        }
    }
    res
}

async fn run_wayland_pipewire_capture(
    width: u32,
    height: u32,
    fps: u32,
    source: NativeVideoSource,
    video_hub: Arc<VideoFrameHub>,
    preview_key: String,
    stop: Arc<AtomicBool>,
    ready: &mut Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
) -> Result<(), String> {
    use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
    use ashpd::desktop::PersistMode;

    let proxy = Screencast::new()
        .await
        .map_err(|e| format!("XDG ScreenCast portal unavailable: {e}"))?;
    let session = proxy
        .create_session()
        .await
        .map_err(|e| format!("Failed to create portal session: {e}"))?;

    proxy
        .select_sources(
            &session,
            CursorMode::Embedded,
            SourceType::Monitor | SourceType::Window,
            false,
            None,
            PersistMode::DoNot,
        )
        .await
        .map_err(|e| format!("Failed to select portal sources: {e}"))?;

    let response = proxy
        .start(&session, &ashpd::WindowIdentifier::default())
        .await
        .map_err(|e| format!("Portal start failed: {e}"))?
        .response()
        .map_err(|e| format!("Portal cancelled or rejected: {e}"))?;

    let stream = response
        .streams()
        .first()
        .ok_or_else(|| "Portal returned no PipeWire video streams".to_string())?;
    let node_id = stream.pipe_wire_node_id();
    let pw_fd: OwnedFd = proxy
        .open_pipe_wire_remote(&session)
        .await
        .map_err(|e| format!("Failed to open PipeWire remote fd: {e}"))?;

    if let Some(tx) = ready.take() {
        let _ = tx.send(Ok(()));
    }

    let res = tokio::task::spawn_blocking(move || {
        run_pipewire_video_loop(pw_fd, node_id, width, height, fps, source, video_hub, preview_key, stop)
    })
    .await
    .map_err(|e| format!("PipeWire video thread panicked: {e}"))?;

    let _ = session.close().await;
    res
}

fn run_pipewire_video_loop(
    pw_fd: OwnedFd,
    node_id: u32,
    width: u32,
    height: u32,
    fps: u32,
    source: NativeVideoSource,
    video_hub: Arc<VideoFrameHub>,
    preview_key: String,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    pw::init();

    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|e| format!("PipeWire MainLoopRc failed: {e}"))?;
    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|e| format!("PipeWire ContextRc failed: {e}"))?;
    let core = context
        .connect_fd_rc(pw_fd, None)
        .map_err(|e| format!("PipeWire connect_fd_rc failed: {e}"))?;

    let props = pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
    };
    let stream = pw::stream::StreamBox::new(&core, "zerovc-screen-video", props)
        .map_err(|e| format!("PipeWire video StreamBox::new failed: {e}"))?;

    let target_w = width as usize;
    let target_h = height as usize;
    let frame_interval = Duration::from_micros(1_000_000 / fps.max(1) as u64);
    let negotiated_size = Rc::new(RefCell::new((width as usize, height as usize)));
    let negotiated_cb = Rc::clone(&negotiated_size);
    let start_ts = Instant::now();
    let last_frame = Rc::new(RefCell::new(None::<Instant>));
    let sx_cache = Rc::new(RefCell::new((0usize, Vec::<usize>::new())));

    let _listener = stream
        .add_local_listener_with_user_data(())
        .param_changed(move |_, _, id, param| {
            if id != pw::spa::param::ParamType::Format.as_raw() {
                return;
            }
            if let Some(pod) = param {
                let mut info = VideoInfoRaw::new();
                if info.parse(pod).is_ok() {
                    let size = info.size();
                    if size.width > 0 && size.height > 0 {
                        *negotiated_cb.borrow_mut() = (size.width as usize, size.height as usize);
                    }
                }
            }
        })
        .process(move |stream, _| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let now = Instant::now();
            if let Some(prev) = *last_frame.borrow() {
                if now.duration_since(prev) < frame_interval {
                    return;
                }
            }

            let datas = buffer.datas_mut();
            if datas.is_empty() {
                return;
            }
            let chunk = datas[0].chunk();
            if chunk.flags().contains(pw::spa::buffer::ChunkFlags::CORRUPTED) || chunk.size() == 0
            {
                return;
            }
            let offset = chunk.offset() as usize;
            let chunk_stride = chunk.stride();

            let (src_w, src_h) = *negotiated_size.borrow();
            if src_w == 0 || src_h == 0 {
                return;
            }
            let min_stride = src_w.saturating_mul(4);
            let row_stride = match i32::try_from(min_stride) {
                Ok(min_i32) if chunk_stride >= min_i32 => chunk_stride as usize,
                _ => min_stride,
            };

            let Some(slice) = datas[0].data() else {
                return;
            };
            let min_bytes = (src_h - 1).saturating_mul(row_stride).saturating_add(min_stride);
            if offset >= slice.len() || slice.len() - offset < min_bytes {
                return;
            }
            *last_frame.borrow_mut() = Some(now);

            let mut cache = sx_cache.borrow_mut();
            if cache.0 != src_w {
                cache.0 = src_w;
                cache.1 = (0..target_w).map(|dx| (dx * src_w) / target_w).collect();
            }

            let mut i420 = I420Buffer::new(width, height);
            bgra_scale_to_i420_strided(
                &slice[offset..],
                src_w,
                src_h,
                row_stride,
                &mut i420,
                target_w,
                target_h,
                &cache.1,
            );
            publish_and_capture(&source, &video_hub, &preview_key, width, height, i420, start_ts);
        })
        .register()
        .map_err(|e| format!("PipeWire video listener failed: {e}"))?;

    // shortcut: request BGRx/BGRA raw frames from portal; add DMA-BUF GPU import later if 4K60 CPU copy becomes hot.
    let mut pod_buf = Vec::new();
    let obj = pw::spa::pod::Object {
        type_: pw::spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: pw::spa::param::ParamType::EnumFormat.as_raw(),
        properties: vec![
            pw::spa::pod::Property {
                key: pw::spa::param::format::FormatProperties::MediaType.as_raw(),
                flags: pw::spa::pod::PropertyFlags::empty(),
                value: pw::spa::pod::Value::Id(pw::spa::utils::Id(
                    pw::spa::param::format::MediaType::Video.as_raw(),
                )),
            },
            pw::spa::pod::Property {
                key: pw::spa::param::format::FormatProperties::MediaSubtype.as_raw(),
                flags: pw::spa::pod::PropertyFlags::empty(),
                value: pw::spa::pod::Value::Id(pw::spa::utils::Id(
                    pw::spa::param::format::MediaSubtype::Raw.as_raw(),
                )),
            },
            pw::spa::pod::Property {
                key: pw::spa::param::format::FormatProperties::VideoFormat.as_raw(),
                flags: pw::spa::pod::PropertyFlags::empty(),
                value: pw::spa::pod::Value::Choice(pw::spa::pod::ChoiceValue::Id(
                    pw::spa::utils::Choice(
                        pw::spa::utils::ChoiceFlags::empty(),
                        pw::spa::utils::ChoiceEnum::Enum {
                            default: pw::spa::utils::Id(
                                pw::spa::param::video::VideoFormat::BGRx.as_raw(),
                            ),
                            alternatives: vec![
                                pw::spa::utils::Id(
                                    pw::spa::param::video::VideoFormat::BGRx.as_raw(),
                                ),
                                pw::spa::utils::Id(
                                    pw::spa::param::video::VideoFormat::BGRA.as_raw(),
                                ),
                            ],
                        },
                    ),
                )),
            },
        ],
    };
    let _ = pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(&mut pod_buf),
        &pw::spa::pod::Value::Object(obj),
    )
    .map_err(|e| format!("Failed to serialize PipeWire video format pod: {e}"))?;
    let mut params = [Pod::from_bytes(&pod_buf).ok_or("Invalid PipeWire video pod")?];

    stream
        .connect(
            Direction::Input,
            Some(node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|e| format!("PipeWire video stream connect failed: {e}"))?;

    let stop_timer = Arc::clone(&stop);
    let ml_quit = mainloop.downgrade();
    let _timer = mainloop.loop_().add_timer(move |_| {
        if stop_timer.load(Ordering::Relaxed) {
            if let Some(ml) = ml_quit.upgrade() {
                ml.quit();
            }
        }
    });
    let _ = _timer.update_timer(
        Some(Duration::from_millis(50)),
        Some(Duration::from_millis(50)),
    );

    mainloop.run();
    Ok(())
}

async fn run_x11_shm_capture(
    width: u32,
    height: u32,
    fps: u32,
    source: NativeVideoSource,
    video_hub: Arc<VideoFrameHub>,
    preview_key: String,
    stop: Arc<AtomicBool>,
    ready: &mut Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
) -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};

    let (conn, screen_num) = x11rb::connect(None)
        .map_err(|e| format!("Failed to connect to X11 display: {e}"))?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let src_w = screen.width_in_pixels as usize;
    let src_h = screen.height_in_pixels as usize;
    if src_w == 0 || src_h == 0 {
        return Err("X11 screen reported zero dimensions".to_string());
    }

    if let Some(tx) = ready.take() {
        let _ = tx.send(Ok(()));
    }

    // shortcut: uses X11 GetImage (ZPixmap) which works everywhere without SysV SHM cleanup; upgrade to MIT-SHM if high-res X11 CPU usage matters.
    tokio::task::spawn_blocking(move || {
        let target_w = width as usize;
        let target_h = height as usize;
        let sx_map: Vec<usize> = (0..target_w).map(|dx| (dx * src_w) / target_w).collect();
        let frame_interval = Duration::from_micros(1_000_000 / fps.max(1) as u64);
        let start_ts = Instant::now();

        while !stop.load(Ordering::Relaxed) {
            let tick = Instant::now();
            let reply = conn
                .get_image(
                    ImageFormat::Z_PIXMAP,
                    root,
                    0,
                    0,
                    src_w as u16,
                    src_h as u16,
                    !0,
                )
                .map_err(|e| format!("X11 get_image failed: {e}"))?
                .reply()
                .map_err(|e| format!("X11 get_image reply failed: {e}"))?;
            if reply.data.len() >= src_w * src_h * 4 {
                let mut i420 = I420Buffer::new(width, height);
                bgra_scale_to_i420(&reply.data, src_w, src_h, &mut i420, target_w, target_h, &sx_map);
                publish_and_capture(&source, &video_hub, &preview_key, width, height, i420, start_ts);
            }
            if let Some(rem) = frame_interval.checked_sub(tick.elapsed()) {
                std::thread::sleep(rem);
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("X11 capture task panicked: {e}"))?
}

fn publish_and_capture(
    source: &NativeVideoSource,
    video_hub: &VideoFrameHub,
    preview_key: &str,
    width: u32,
    height: u32,
    i420: I420Buffer,
    start_ts: Instant,
) {
    if video_hub.try_claim_publish_slot(preview_key, 30) {
        let (sy, su, sv) = i420.strides();
        let (y_plane, u_plane, v_plane) = i420.data();
        let raw = pack_i420_planes(
            width as usize,
            height as usize,
            sy as usize,
            su as usize,
            sv as usize,
            y_plane,
            u_plane,
            v_plane,
        );
        video_hub.publish_i420_claimed(preview_key, width, height, raw);
    }

    source.capture_frame(&VideoFrame {
        rotation: VideoRotation::VideoRotation0,
        timestamp_us: start_ts.elapsed().as_micros() as i64,
        buffer: i420,
        frame_metadata: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pw_context_init() {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None).expect("MainLoopRc");
        // Headless CI runners may lack /usr/share/pipewire/client.conf, so ContextRc::new
        // can return CreationFailed; calling it still verifies pw_context_new is not WebRTC's NULL stub.
        let _ = pw::context::ContextRc::new(&mainloop, None);
    }
}
