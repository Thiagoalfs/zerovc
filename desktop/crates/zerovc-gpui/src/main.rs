#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod assets;
mod bridge;
mod dropdown;
mod modals;
pub mod permissions;
mod theme;
mod tray;
mod video;
mod views;

use std::future::Future;
use std::io::Cursor;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui::http_client::{
    anyhow, http, AsyncBody, HttpClient, Method, Request, Response, Result as HttpResult,
    StatusCode, Url,
};
use gpui::{
    px, size, App, AppContext, Application, Entity, TitlebarOptions, WindowBounds,
    WindowDecorations, WindowHandle, WindowOptions,
};
use zerovc_core::state::CoreEngine;
use zerovc_core::storage::{default_app_data_dir, APP_IDENTIFIER};
use zerovc_core::updater;
use zerovc_media::{start_background_monitor, MediaBridge, ProcessMonitorState};

struct CoreHttpClient {
    core: Arc<CoreEngine>,
    rt: tokio::runtime::Handle,
    user_agent: http::HeaderValue,
}

impl CoreHttpClient {
    fn new(core: Arc<CoreEngine>, rt: tokio::runtime::Handle) -> Self {
        Self {
            core,
            rt,
            user_agent: http::HeaderValue::from_static("ZeroVC-Desktop/2.0.0"),
        }
    }
}

impl HttpClient for CoreHttpClient {
    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    fn user_agent(&self) -> Option<&http::HeaderValue> {
        Some(&self.user_agent)
    }

    fn send(
        &self,
        req: Request<AsyncBody>,
    ) -> Pin<Box<dyn Future<Output = HttpResult<Response<AsyncBody>>> + Send + 'static>> {
        if *req.method() != Method::GET {
            let method = req.method().clone();
            return Box::pin(async move {
                Err(anyhow!("CoreHttpClient only supports GET requests, got {method}"))
            });
        }

        let raw_uri = req.uri().to_string();
        let (clean_uri, crop_target) = strip_image_crop_param(&raw_uri);
        let url = self.core.api().resolve_asset_url(&clean_uri);
        let core = Arc::clone(&self.core);
        let join = self.rt.spawn(async move {
            let mut raw = core.api().fetch_asset_bytes(&url).await?;
            if let Some((target_w, target_h)) = crop_target {
                if raw.status == 200 && !raw.body.is_empty() {
                    let body = std::mem::take(&mut raw.body);
                    let is_gif = body.starts_with(b"GIF8");
                    let processed = tokio::task::spawn_blocking(move || {
                        if is_gif {
                            downscale_cover_crop_gif(&body, target_w, target_h).unwrap_or(body)
                        } else {
                            downscale_cover_crop(&body, target_w, target_h).unwrap_or(body)
                        }
                    })
                    .await;
                    if let Ok(bytes) = processed {
                        let new_ct = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                            Some("image/png")
                        } else if bytes.starts_with(b"GIF8") {
                            Some("image/gif")
                        } else {
                            None
                        };
                        raw.body = bytes;
                        if let Some(ct) = new_ct {
                            raw.headers.retain(|(k, _)| {
                                !k.eq_ignore_ascii_case("content-type")
                                    && !k.eq_ignore_ascii_case("content-length")
                            });
                            raw.headers
                                .push(("content-type".to_string(), ct.to_string()));
                        }
                    }
                }
            }
            Ok::<_, String>(raw)
        });

        Box::pin(async move {
            let raw = join
                .await
                .map_err(|e| anyhow!("Asset fetch task failed: {e}"))?
                .map_err(|e| anyhow!("{e}"))?;

            let status = StatusCode::from_u16(raw.status)
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let mut builder = Response::builder().status(status);
            for (name, value) in raw.headers {
                if let (Ok(h_name), Ok(h_val)) = (
                    http::header::HeaderName::from_bytes(name.as_bytes()),
                    http::HeaderValue::from_str(&value),
                ) {
                    builder = builder.header(h_name, h_val);
                }
            }

            builder
                .body(AsyncBody::from(raw.body))
                .map_err(|e| anyhow!("Failed to construct HTTP response: {e}"))
        })
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }
}

fn main() {
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let report = format!("ZeroVC panic: {info}\n\nBacktrace:\n{bt}\n");
        let _ = std::fs::write("/tmp/zerovc-crash.log", &report);
        eprintln!("{report}");
        prev_hook(info);
    }));

    let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
    let rt_handle = rt.handle().clone();

    let app_data_dir = default_app_data_dir();
    let core = Arc::new(
        rt.block_on(CoreEngine::new(app_data_dir.clone(), None))
            .expect("Failed to initialize CoreEngine"),
    );

    let migrated_path = app_data_dir.join("migrated_settings.json");
    if migrated_path.is_file() {
        if let Err(err) = core.store().import_migrated_settings(&migrated_path) {
            tracing::warn!("Failed to import migrated_settings.json: {err}");
        }
    }

    let media = Arc::new(MediaBridge::new());
    {
        let _rt_guard = rt.enter();
        let monitor_state = Arc::new(ProcessMonitorState::default());
        start_background_monitor(media.event_sender(), monitor_state);
    }

    let core_for_hydrate = Arc::clone(&core);
    rt_handle.spawn(async move {
        if core_for_hydrate.vault().has_token().await {
            if let Err(err) = core_for_hydrate.hydrate().await {
                tracing::warn!("Failed to restore session on startup: {err}");
                if matches!(err, zerovc_core::api::ApiError::Http { status: 401, .. }) {
                    if let Err(vault_err) = core_for_hydrate.vault().set_token(None).await {
                        tracing::warn!("Failed to clear stale auth token: {vault_err}");
                    }
                }
            }
        }
    });

    let update_task =
        rt_handle.spawn(async { updater::check_for_update(env!("CARGO_PKG_VERSION")).await });

    let http_client = Arc::new(CoreHttpClient::new(Arc::clone(&core), rt_handle.clone()));

    Application::new()
        .with_assets(assets::EmbeddedAssets)
        .with_http_client(http_client)
        .run(move |cx: &mut App| {
        #[cfg(target_os = "linux")]
        {
            for path in [
                "/usr/share/fonts/google-noto-emoji-fonts/NotoEmoji-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoEmoji-Regular.ttf",
                "/usr/share/fonts/noto/NotoEmoji-Regular.ttf",
            ] {
                if let Ok(bytes) = std::fs::read(path) {
                    let _ = cx.text_system().add_fonts(vec![std::borrow::Cow::Owned(bytes)]);
                    break;
                }
            }
        }

        let bridge = cx.new(|cx| {
            bridge::AppBridge::new(
                Arc::clone(&core),
                Arc::clone(&media),
                rt_handle.clone(),
                cx,
            )
        });

        let tray_setup = tray::TrayController::start();
        let tray_rx = match tray_setup {
            Ok((controller, rx)) => {
                bridge.update(cx, |b, _| b.set_tray(controller));
                Some(rx)
            }
            Err(err) => {
                tracing::warn!("Failed to initialize system tray: {err}");
                None
            }
        };

        let quit_requested = Arc::new(AtomicBool::new(false));
        let mut main_window = open_main_window(cx, &bridge, &quit_requested);

        if let Some(mut tray_rx) = tray_rx {
            let bridge_for_tray = bridge.clone();
            let quit_for_tray = Arc::clone(&quit_requested);
            let rt_for_tray = rt_handle.clone();
            cx.spawn(async move |cx| {
                while let Some(cmd) = tray_rx.recv().await {
                    match cmd {
                        tray::TrayCommand::Open => {
                            let _ = cx.update(|cx| {
                                restore_or_open_main_window(
                                    cx,
                                    &mut main_window,
                                    &bridge_for_tray,
                                    &quit_for_tray,
                                );
                            });
                        }
                        tray::TrayCommand::CheckUpdates => {
                            let _ = cx.update(|cx| {
                                restore_or_open_main_window(
                                    cx,
                                    &mut main_window,
                                    &bridge_for_tray,
                                    &quit_for_tray,
                                );
                                bridge_for_tray.update(cx, |b, cx| {
                                    b.check_for_updates_manual(cx);
                                });
                            });
                        }
                        tray::TrayCommand::Quit => {
                            quit_for_tray.store(true, Ordering::SeqCst);
                            let cleanup = bridge_for_tray
                                .read_with(cx, |b, _| {
                                    let has_voice = b.snapshot.active_voice_channel_id.is_some();
                                    let dm_room_id = b.active_dm_call_room_id.clone();
                                    (
                                        Arc::clone(&b.core),
                                        Arc::clone(&b.media),
                                        has_voice,
                                        dm_room_id,
                                    )
                                })
                                .ok();
                            if let Some((core, media, has_voice, dm_room_id)) = cleanup {
                                if has_voice || dm_room_id.is_some() {
                                    let _ = rt_for_tray
                                        .spawn(async move {
                                            let _ = tokio::time::timeout(
                                                std::time::Duration::from_secs(2),
                                                async {
                                                    media.disconnect().await;
                                                    if let Some(room_id) = dm_room_id {
                                                        let _ = core
                                                            .api()
                                                            .leave_dm_call(&room_id)
                                                            .await;
                                                    } else {
                                                        let _ = core.leave_voice().await;
                                                    }
                                                },
                                            )
                                            .await;
                                        })
                                        .await;
                                }
                            }
                            let _ = cx.update(|cx| cx.quit());
                            break;
                        }
                    }
                }
            })
            .detach();
        }

        let bridge_for_update = bridge.clone();
        cx.spawn(async move |cx| {
            match update_task.await {
                Ok(Ok(Some(update))) => {
                    let _ = bridge_for_update.update(cx, |b, cx| {
                        b.set_available_update(Some(update), cx);
                    });
                }
                Ok(Ok(None)) => {}
                Ok(Err(err)) => {
                    tracing::warn!("Update check failed: {err}");
                }
                Err(err) => {
                    tracing::warn!("Update check task failed: {err}");
                }
            }
        })
        .detach();

        cx.activate(true);
    });
}

fn restore_or_open_main_window(
    cx: &mut App,
    main_window: &mut WindowHandle<views::shell::MainShell>,
    bridge: &Entity<bridge::AppBridge>,
    quit_requested: &Arc<AtomicBool>,
) {
    if cx.windows().is_empty()
        || main_window
            .update(cx, |_, window, _| window.activate_window())
            .is_err()
    {
        *main_window = open_main_window(cx, bridge, quit_requested);
    }
    cx.activate(true);
}

fn open_main_window(
    cx: &mut App,
    bridge: &Entity<bridge::AppBridge>,
    quit_requested: &Arc<AtomicBool>,
) -> WindowHandle<views::shell::MainShell> {
    let bounds = WindowBounds::centered(size(px(1280.0), px(800.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some("ZeroVC".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_min_size: Some(size(px(940.0), px(560.0))),
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some(APP_IDENTIFIER.to_string()),
        ..Default::default()
    };

    let bridge_clone = bridge.clone();
    let quit_clone = Arc::clone(quit_requested);
    cx.open_window(options, move |window, cx| {
        let bridge_for_close = bridge_clone.clone();
        let quit_for_close = Arc::clone(&quit_clone);
        window.on_window_should_close(cx, move |window, cx| {
            if !quit_for_close.load(Ordering::SeqCst)
                && bridge_for_close.read(cx).snapshot.settings.minimize_to_tray
            {
                window.minimize_window();
                return false;
            }
            true
        });
        cx.new(|cx| views::shell::MainShell::new(bridge_clone, cx))
    })
    .expect("Failed to open ZeroVC main window")
}

fn strip_image_crop_param(uri: &str) -> (String, Option<(u32, u32)>) {
    let Some((base, query)) = uri.split_once('?') else {
        return (uri.to_string(), None);
    };
    let mut target: Option<(u32, u32)> = None;
    let mut kept = Vec::new();
    for pair in query.split('&') {
        if let Some(val) = pair.strip_prefix("__zvc_avatar=") {
            if let Ok(px) = val.parse::<u32>() {
                let s = px.clamp(32, 512);
                target = Some((s, s));
            }
        } else if let Some(val) = pair.strip_prefix("__zvc_crop=") {
            if let Some((ws, hs)) = val.split_once('x') {
                if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                    target = Some((w.clamp(32, 1600), h.clamp(32, 800)));
                }
            }
        } else if !pair.is_empty() {
            kept.push(pair);
        }
    }
    if target.is_none() {
        return (uri.to_string(), None);
    }
    if kept.is_empty() {
        (base.to_string(), target)
    } else {
        (format!("{base}?{}", kept.join("&")), target)
    }
}

/// Center-crops an image to the exact `target_w:target_h` aspect ratio (like CSS `object-fit: cover`)
/// and downscales with Lanczos3 so GPUI's bilinear atlas sampler renders crisp images and
/// `rounded_*` corners clip cleanly with `ObjectFit::Fill`.
fn downscale_cover_crop(bytes: &[u8], target_w: u32, target_h: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 || target_w == 0 || target_h == 0 {
        return None;
    }
    let src_ratio = w as f64 / h as f64;
    let dst_ratio = target_w as f64 / target_h as f64;
    let (crop_w, crop_h) = if src_ratio > dst_ratio {
        let cw = ((h as f64 * dst_ratio).round() as u32).clamp(1, w);
        (cw, h)
    } else {
        let ch = ((w as f64 / dst_ratio).round() as u32).clamp(1, h);
        (w, ch)
    };
    let mut cropped = if crop_w != w || crop_h != h {
        let x = (w - crop_w) / 2;
        let y = (h - crop_h) / 2;
        img.crop_imm(x, y, crop_w, crop_h)
    } else {
        img
    };
    if crop_w > target_w || crop_h > target_h {
        cropped = cropped.resize_exact(
            target_w,
            target_h,
            image::imageops::FilterType::Lanczos3,
        );
    } else if crop_w == w && crop_h == h {
        return None;
    }
    let mut out = Cursor::new(Vec::new());
    cropped.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Center-crops and downscales animated GIFs frame-by-frame to `target_w:target_h` so non-square
/// GIF avatars/banners never stretch under `ObjectFit::Fill` while keeping animation intact.
fn downscale_cover_crop_gif(bytes: &[u8], target_w: u32, target_h: u32) -> Option<Vec<u8>> {
    use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
    use image::{AnimationDecoder, Frame};

    let decoder = GifDecoder::new(Cursor::new(bytes)).ok()?;
    let frames = decoder.into_frames().collect_frames().ok()?;
    if frames.len() <= 1 {
        return downscale_cover_crop(bytes, target_w, target_h);
    }

    let first = frames[0].buffer();
    let (w, h) = (first.width(), first.height());
    if w == 0 || h == 0 || target_w == 0 || target_h == 0 {
        return None;
    }

    let src_ratio = w as f64 / h as f64;
    let dst_ratio = target_w as f64 / target_h as f64;
    let (crop_w, crop_h) = if src_ratio > dst_ratio {
        (((h as f64 * dst_ratio).round() as u32).clamp(1, w), h)
    } else {
        (w, ((w as f64 / dst_ratio).round() as u32).clamp(1, h))
    };

    let needs_crop = crop_w != w || crop_h != h;
    let needs_resize = crop_w > target_w || crop_h > target_h;
    if !needs_crop && !needs_resize {
        return None;
    }

    let out_w = crop_w.min(target_w);
    let out_h = crop_h.min(target_h);
    let crop_x = (w - crop_w) / 2;
    let crop_y = (h - crop_h) / 2;

    let mut out = Vec::new();
    {
        let mut encoder = GifEncoder::new_with_speed(&mut out, 10);
        encoder.set_repeat(Repeat::Infinite).ok()?;
        for frame in frames {
            let delay = frame.delay();
            let buf = frame.into_buffer();
            let cropped = if needs_crop {
                image::imageops::crop_imm(&buf, crop_x, crop_y, crop_w, crop_h).to_image()
            } else {
                buf
            };
            let resized = if needs_resize {
                image::imageops::resize(&cropped, out_w, out_h, image::imageops::FilterType::Triangle)
            } else {
                cropped
            };
            encoder
                .encode_frame(Frame::from_parts(resized, 0, 0, delay))
                .ok()?;
        }
    }
    Some(out)
}

#[cfg(test)]
mod avatar_resample_tests {
    use super::*;

    #[test]
    fn strip_image_crop_param_cleans_only_internal_params() {
        assert_eq!(
            strip_image_crop_param("https://zerovc.app/assets/a.png?__zvc_avatar=64"),
            ("https://zerovc.app/assets/a.png".to_string(), Some((64, 64)))
        );
        assert_eq!(
            strip_image_crop_param("https://zerovc.app/assets/b.png?v=2&__zvc_crop=680x220&x=1"),
            (
                "https://zerovc.app/assets/b.png?v=2&x=1".to_string(),
                Some((680, 220))
            )
        );
        assert_eq!(
            strip_image_crop_param("https://zerovc.app/assets/a.png?v=2"),
            ("https://zerovc.app/assets/a.png?v=2".to_string(), None)
        );
    }

    #[test]
    fn downscale_cover_crop_center_crops_and_resizes() {
        let wide = image::DynamicImage::new_rgba8(200, 100);
        let mut buf = Cursor::new(Vec::new());
        wide.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let res = downscale_cover_crop(&buf.into_inner(), 64, 64).expect("should resample");
        let decoded = image::load_from_memory(&res).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (64, 64));
    }
}
