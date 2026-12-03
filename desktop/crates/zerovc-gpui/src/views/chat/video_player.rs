use std::collections::hash_map::DefaultHasher;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    div, img, px, rgb, rgba, App, Context, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    ObjectFit, ParentElement, Render, RenderImage, SharedString, StatefulInteractiveElement,
    Styled, StyledImage, Subscription, Task, Window,
};
use smallvec::{smallvec, SmallVec};
use tokio::io::AsyncReadExt;
use zerovc_core::crypto::decrypt_attachment;
use zerovc_media::VoiceNotePlayer;

use crate::bridge::{ActiveModal, AppBridge};
use crate::theme::{resolve_media_url, svg_icon};

use super::message_item::{
    cache_decrypted_attachment_bytes, fit_image_size, get_decrypted_attachment_state,
    get_video_preview_state, parse_e2ee_attachment, DecryptedAttachmentState, VideoPreviewState,
};
use super::voice_note::format_duration_ms;

const MAX_INLINE_W: f32 = 420.0;
const MAX_INLINE_H: f32 = 320.0;
const MIN_INLINE_W: f32 = 220.0;
const CONTROLS_IDLE_HIDE_SECS: u64 = 2;
const GPU_RETIRE_DELAY_FRAMES: u64 = 3;
const RELEASE_DROP_DELAY: Duration = Duration::from_millis(150);

#[derive(Debug, Clone)]
struct PreparedVideo {
    local_path: PathBuf,
    audio_wav: Option<Vec<u8>>,
    width: u32,
    height: u32,
    fps: f64,
    duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlaybackState {
    Idle,
    Loading,
    Playing,
    Paused,
    Ended,
}

#[derive(Clone)]
struct PlaybackFrameUpdate {
    frame: Arc<RenderImage>,
    position_ms: u64,
}

pub struct VideoPlayerView {
    bridge: Entity<AppBridge>,
    rt: tokio::runtime::Handle,
    raw_url: String,
    preview_key: String,
    filename: String,
    is_e2ee: bool,
    state: PlaybackState,
    prepared: Option<PreparedVideo>,
    audio_player: Option<VoiceNotePlayer>,
    muted: bool,
    volume: f32,
    dragging_volume: bool,
    position_ms: u64,
    duration_ms: u64,
    error: Option<String>,
    current_frame: Option<Arc<RenderImage>>,
    paint_generation: u64,
    retired_frames: VecDeque<(u64, Arc<RenderImage>)>,
    is_hovered: bool,
    controls_visible: bool,
    volume_slider_open: bool,
    volume_btn_hovered: bool,
    volume_popup_hovered: bool,
    volume_close_gen: u64,
    hide_generation: u64,
    play_generation: u64,
    _hide_task: Option<Task<()>>,
    _vol_close_task: Option<Task<()>>,
    _prepare_task: Option<Task<()>>,
    _pump_task: Option<Task<()>>,
    _decoder_handle: Option<tokio::task::JoinHandle<()>>,
    _release_sub: Subscription,
}

impl VideoPlayerView {
    pub fn new(
        bridge: Entity<AppBridge>,
        raw_url: String,
        preview_key: String,
        filename: String,
        _size: u64,
        is_e2ee: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let rt = bridge.read(cx).rt.clone();
        let release_sub = cx.on_release(|this: &mut Self, cx| {
            this.stop_decoder();
            if let Some(player) = this.audio_player.take() {
                player.stop();
            }
            this.drop_all_images_in_app(cx);
        });
        Self {
            bridge,
            rt,
            raw_url,
            preview_key,
            filename,
            is_e2ee,
            state: PlaybackState::Idle,
            prepared: None,
            audio_player: None,
            muted: false,
            volume: 1.0,
            dragging_volume: false,
            position_ms: 0,
            duration_ms: 0,
            error: None,
            current_frame: None,
            paint_generation: 0,
            retired_frames: VecDeque::new(),
            is_hovered: false,
            controls_visible: true,
            volume_slider_open: false,
            volume_btn_hovered: false,
            volume_popup_hovered: false,
            volume_close_gen: 0,
            hide_generation: 0,
            play_generation: 0,
            _hide_task: None,
            _vol_close_task: None,
            _prepare_task: None,
            _pump_task: None,
            _decoder_handle: None,
            _release_sub: release_sub,
        }
    }

    fn stop_decoder(&mut self) {
        self._pump_task = None;
        if let Some(handle) = self._decoder_handle.take() {
            handle.abort();
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.play_generation = self.play_generation.wrapping_add(1);
        self._prepare_task = None;
        self._hide_task = None;
        self.stop_decoder();
        if let Some(player) = self.audio_player.take() {
            player.stop();
        }
        self.state = PlaybackState::Idle;
        self.position_ms = 0;
        self.controls_visible = true;
        cx.notify();
    }

    fn bump_controls_activity(&mut self, cx: &mut Context<Self>) {
        let was_hidden = !self.controls_visible;
        self.controls_visible = true;
        self.hide_generation = self.hide_generation.wrapping_add(1);
        let gen = self.hide_generation;

        if self.state == PlaybackState::Playing {
            self._hide_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(CONTROLS_IDLE_HIDE_SECS))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    if view.hide_generation == gen
                        && view.state == PlaybackState::Playing
                        && !view.volume_slider_open
                    {
                        view.controls_visible = false;
                        cx.notify();
                    }
                });
            }));
        } else {
            self._hide_task = None;
        }

        if was_hidden {
            cx.notify();
        }
    }

    fn open_volume_slider(&mut self, cx: &mut Context<Self>) {
        self.volume_close_gen = self.volume_close_gen.wrapping_add(1);
        self._vol_close_task = None;
        self.volume_slider_open = true;
        self.controls_visible = true;
        self._hide_task = None;
        cx.notify();
    }

    fn schedule_volume_slider_close(&mut self, cx: &mut Context<Self>) {
        if self.volume_btn_hovered || self.volume_popup_hovered || self.dragging_volume {
            return;
        }
        self.volume_close_gen = self.volume_close_gen.wrapping_add(1);
        let gen = self.volume_close_gen;
        self._vol_close_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(260))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.volume_close_gen == gen
                    && !view.volume_btn_hovered
                    && !view.volume_popup_hovered
                    && !view.dragging_volume
                {
                    view.volume_slider_open = false;
                    if view.state == PlaybackState::Playing {
                        if view.is_hovered {
                            view.bump_controls_activity(cx);
                        } else {
                            view.controls_visible = false;
                        }
                    }
                    cx.notify();
                }
            });
        }));
    }

    fn set_next_frame(&mut self, next: Arc<RenderImage>, position_ms: u64, cx: &mut Context<Self>) {
        if let Some(old) = self.current_frame.take() {
            self.retired_frames.push_back((self.paint_generation, old));
        }
        self.current_frame = Some(next);
        self.position_ms = position_ms.min(self.duration_ms.max(position_ms));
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

    fn toggle_play(&mut self, cx: &mut Context<Self>) {
        match self.state {
            PlaybackState::Loading => {}
            PlaybackState::Playing => {
                self.pause(cx);
            }
            PlaybackState::Paused => {
                let start_ms = self.position_ms;
                self.start_playback_at(start_ms, cx);
            }
            PlaybackState::Idle | PlaybackState::Ended => {
                if self.prepared.is_some() {
                    self.start_playback_at(0, cx);
                } else {
                    self.prepare_and_play(cx);
                }
            }
        }
    }

    fn pause(&mut self, cx: &mut Context<Self>) {
        self.play_generation = self.play_generation.wrapping_add(1);
        self._hide_task = None;
        self.stop_decoder();
        if let Some(ref player) = self.audio_player {
            if !self.muted {
                self.position_ms = player.position_ms().min(self.duration_ms.max(self.position_ms));
            }
            player.pause();
        }
        self.state = PlaybackState::Paused;
        self.controls_visible = true;
        cx.notify();
    }

    fn effective_volume(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.volume.clamp(0.0, 1.0)
        }
    }

    fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        let clamped = volume.clamp(0.0, 1.0);
        self.volume = clamped;
        self.muted = clamped <= 0.001;
        if let Some(ref player) = self.audio_player {
            player.set_volume(self.effective_volume());
            if self.muted {
                player.pause();
            } else if self.state == PlaybackState::Playing && !player.is_playing() {
                if self.duration_ms > 0 {
                    let ratio = (self.position_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0);
                    player.seek(ratio);
                }
                player.play();
            }
        }
        cx.notify();
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.muted {
            self.muted = false;
            if self.volume <= 0.01 {
                self.volume = 0.7;
            }
        } else {
            self.muted = true;
        }
        if let Some(ref player) = self.audio_player {
            player.set_volume(self.effective_volume());
            if self.muted {
                player.pause();
            } else if self.state == PlaybackState::Playing {
                if self.duration_ms > 0 {
                    let ratio = (self.position_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0);
                    player.seek(ratio);
                }
                player.play();
            }
        }
        cx.notify();
    }

    fn toggle_fullscreen(&mut self, cx: &mut Context<Self>) {
        let is_open = self.is_me_fullscreen(cx);
        let me = cx.entity();
        self.bridge.update(cx, |b, cx| {
            if is_open {
                b.close_modal(cx);
            } else {
                b.open_modal(ActiveModal::VideoFullscreen(me), cx);
            }
        });
    }

    fn is_me_fullscreen(&self, cx: &Context<Self>) -> bool {
        let me = cx.entity();
        matches!(
            &self.bridge.read(cx).active_modal,
            Some(ActiveModal::VideoFullscreen(e)) if *e == me
        )
    }

    fn seek_to_ratio(&mut self, ratio: f32, cx: &mut Context<Self>) {
        let clamped = ratio.clamp(0.0, 1.0);
        if self.duration_ms == 0 || self.prepared.is_none() {
            return;
        }
        let target_ms = (self.duration_ms as f32 * clamped) as u64;
        self.position_ms = target_ms;
        if let Some(ref player) = self.audio_player {
            player.seek(clamped);
        }
        if self.state == PlaybackState::Playing || self.state == PlaybackState::Ended {
            self.start_playback_at(target_ms, cx);
        } else {
            cx.notify();
        }
    }

    fn prepare_and_play(&mut self, cx: &mut Context<Self>) {
        self.state = PlaybackState::Loading;
        self.error = None;
        self.controls_visible = true;
        self.play_generation = self.play_generation.wrapping_add(1);
        let gen = self.play_generation;
        cx.notify();

        let (core, base_url, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.base_url.clone(), b.rt.clone())
        };
        let raw_url = self.raw_url.clone();
        let preview_key = self.preview_key.clone();
        let filename = self.filename.clone();
        let is_e2ee = self.is_e2ee;

        let prep_handle = rt.spawn(async move {
            let local_path = if is_e2ee {
                if let Some(DecryptedAttachmentState::Ready(p)) =
                    get_decrypted_attachment_state(&raw_url)
                {
                    if p.is_file() {
                        p
                    } else {
                        let params = parse_e2ee_attachment(&raw_url)
                            .ok_or_else(|| "Chave E2EE indisponível".to_string())?;
                        let ciphertext = core
                            .api()
                            .e2ee_download_attachment(&params.attachment_id)
                            .await
                            .map_err(|e| e.to_string())?;
                        let plaintext = decrypt_attachment(
                            &ciphertext,
                            &params.key,
                            &params.iv,
                            &params.sha256,
                        )
                        .map_err(|e| e.to_string())?;
                        cache_decrypted_attachment_bytes(
                            &raw_url,
                            &params.attachment_id,
                            &filename,
                            &plaintext,
                        )?
                    }
                } else {
                    let params = parse_e2ee_attachment(&raw_url)
                        .ok_or_else(|| "Chave E2EE indisponível".to_string())?;
                    let ciphertext = core
                        .api()
                        .e2ee_download_attachment(&params.attachment_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    let plaintext = decrypt_attachment(
                        &ciphertext,
                        &params.key,
                        &params.iv,
                        &params.sha256,
                    )
                    .map_err(|e| e.to_string())?;
                    cache_decrypted_attachment_bytes(
                        &raw_url,
                        &params.attachment_id,
                        &filename,
                        &plaintext,
                    )?
                }
            } else {
                download_or_get_cached_video(&core, &base_url, &raw_url, &preview_key, &filename)
                    .await?
            };

            prepare_local_video(&local_path, &preview_key).await
        });

        self._prepare_task = Some(cx.spawn(async move |this, cx| {
            let res = prep_handle.await;
            let _ = this.update(cx, |view, cx| {
                if view.play_generation != gen {
                    return;
                }
                match res {
                    Ok(Ok(prepared)) => {
                        view.duration_ms = prepared.duration_ms;
                        view.prepared = Some(prepared);
                        view.start_playback_at(0, cx);
                    }
                    Ok(Err(err)) => {
                        view.state = PlaybackState::Idle;
                        view.error = Some(err);
                        cx.notify();
                    }
                    Err(err) => {
                        view.state = PlaybackState::Idle;
                        view.error = Some(format!("Erro ao preparar vídeo: {err}"));
                        cx.notify();
                    }
                }
            });
        }));
    }

    fn start_playback_at(&mut self, start_ms: u64, cx: &mut Context<Self>) {
        let Some(prepared) = self.prepared.clone() else {
            return;
        };

        self.stop_decoder();
        self.play_generation = self.play_generation.wrapping_add(1);
        let gen = self.play_generation;
        self.error = None;
        self.state = PlaybackState::Playing;
        self.position_ms = start_ms;

        if self.is_hovered {
            self.bump_controls_activity(cx);
        } else {
            self.controls_visible = false;
        }

        // Setup or seek audio track if present
        if let Some(ref wav_bytes) = prepared.audio_wav {
            if self.audio_player.is_none() {
                let raw_dev = self
                    .bridge
                    .read(cx)
                    .snapshot
                    .settings
                    .audio_output_device_id
                    .clone();
                let output_device =
                    if raw_dev.trim().is_empty() || raw_dev.eq_ignore_ascii_case("default") {
                        None
                    } else {
                        Some(raw_dev)
                    };
                if let Ok(player) = VoiceNotePlayer::load_and_play(wav_bytes, output_device) {
                    player.set_volume(self.effective_volume());
                    if self.muted {
                        player.pause();
                    }
                    self.audio_player = Some(player);
                }
            }
            if let Some(ref player) = self.audio_player {
                let ratio = if prepared.duration_ms > 0 {
                    (start_ms as f32 / prepared.duration_ms as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                player.set_volume(self.effective_volume());
                player.seek(ratio);
                if self.muted {
                    player.pause();
                } else {
                    player.play();
                }
            }
        }

        let (disp_w, disp_h) = fit_image_size(
            prepared.width as f32,
            prepared.height as f32,
            960.0,
            720.0,
        );
        // Even dimensions for ffmpeg scale; high enough to stay crisp in fullscreen too
        let decode_w = ((disp_w.min(960.0) as u32) & !1).max(2);
        let decode_h = ((disp_h.min(720.0) as u32) & !1).max(2);
        let fps = prepared.fps.clamp(10.0, 30.0);
        let frame_bytes = (decode_w as usize) * (decode_h as usize) * 4;
        let local_path = prepared.local_path.clone();

        let (frame_tx, mut frame_rx) =
            tokio::sync::watch::channel::<Option<PlaybackFrameUpdate>>(None);

        let decoder_handle = self.rt.spawn(async move {
            let start_secs = start_ms as f64 / 1000.0;
            let vf = format!("fps={fps:.3},scale={decode_w}:{decode_h}");
            let mut cmd = tokio::process::Command::new("ffmpeg");
            cmd.args(["-nostdin", "-loglevel", "error"]);
            if start_ms > 0 {
                cmd.args(["-ss", &format!("{start_secs:.3}")]);
            }
            cmd.arg("-i")
                .arg(&local_path)
                .args(["-an", "-vf", &vf, "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true);

            let Ok(mut child) = cmd.spawn() else {
                return;
            };
            let Some(mut stdout) = child.stdout.take() else {
                return;
            };

            let started_at = Instant::now();
            let frame_duration_ms = 1000.0 / fps;
            let mut frame_idx: u64 = 0;

            loop {
                let mut buf = vec![0u8; frame_bytes];
                if stdout.read_exact(&mut buf).await.is_err() {
                    break;
                }

                let target_elapsed_ms = (frame_idx as f64 * frame_duration_ms) as u64;
                let actual_elapsed_ms = started_at.elapsed().as_millis() as u64;
                if target_elapsed_ms > actual_elapsed_ms + 2 {
                    tokio::time::sleep(Duration::from_millis(
                        target_elapsed_ms - actual_elapsed_ms,
                    ))
                    .await;
                } else if actual_elapsed_ms > target_elapsed_ms + (frame_duration_ms as u64 * 2) {
                    frame_idx += 1;
                    continue;
                }

                if let Some(img_buf) = image::RgbaImage::from_raw(decode_w, decode_h, buf) {
                    let frames: SmallVec<[image::Frame; 1]> = smallvec![image::Frame::new(img_buf)];
                    let render_img = Arc::new(RenderImage::new(frames));
                    let pos_ms = start_ms.saturating_add(target_elapsed_ms);
                    if frame_tx
                        .send(Some(PlaybackFrameUpdate {
                            frame: render_img,
                            position_ms: pos_ms,
                        }))
                        .is_err()
                    {
                        break;
                    }
                }
                frame_idx += 1;
            }

            let _ = child.kill().await;
        });

        self._decoder_handle = Some(decoder_handle);

        self._pump_task = Some(cx.spawn(async move |this, cx| {
            while frame_rx.changed().await.is_ok() {
                let update = frame_rx.borrow_and_update().clone();
                if let Some(PlaybackFrameUpdate { frame, position_ms }) = update {
                    let keep = this
                        .update(cx, |view, cx| {
                            if view.play_generation != gen {
                                return false;
                            }
                            view.set_next_frame(frame, position_ms, cx);
                            true
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
            }
            let _ = this.update(cx, |view, cx| {
                if view.play_generation != gen {
                    return;
                }
                if view.state == PlaybackState::Playing {
                    if let Some(ref player) = view.audio_player {
                        player.pause();
                    }
                    if view.duration_ms > 0 {
                        view.position_ms = view.duration_ms;
                    }
                    view.state = PlaybackState::Ended;
                    view.controls_visible = true;
                    view._hide_task = None;
                    cx.notify();
                }
            });
        }));

        cx.notify();
    }

    fn display_dimensions(&self, max_w: f32, max_h: f32) -> (f32, f32) {
        if let Some(ref prep) = self.prepared {
            return fit_image_size(prep.width as f32, prep.height as f32, max_w, max_h);
        }
        if let Some(VideoPreviewState::Ready { width, height, .. }) =
            get_video_preview_state(&self.preview_key)
        {
            return fit_image_size(width as f32, height as f32, max_w, max_h);
        }
        fit_image_size(16.0, 9.0, max_w.min(340.0), max_h.min(192.0))
    }

    fn display_filename(&self) -> String {
        let trimmed = self.filename.trim();
        if trimmed.is_empty() {
            return "Vídeo".to_string();
        }
        trimmed.replace('+', " ")
    }

    /// Renders the video surface + transparent auto-hiding overlays.
    /// Used both inline (inside `MessageItem`) and inside `VideoFullscreenModal`.
    pub(crate) fn render_player_surface(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        fullscreen: bool,
    ) -> gpui::AnyElement {
        self.paint_generation = self.paint_generation.wrapping_add(1);
        while let Some((retired_gen, _)) = self.retired_frames.front() {
            if self.paint_generation.wrapping_sub(*retired_gen) >= GPU_RETIRE_DELAY_FRAMES {
                if let Some((_, old)) = self.retired_frames.pop_front() {
                    let _ = window.drop_image(old);
                }
            } else {
                break;
            }
        }

        let (max_w, max_h) = if fullscreen {
            let vp = window.viewport_size();
            let vw = (f32::from(vp.width) * 0.88).max(480.0);
            let vh = (f32::from(vp.height) * 0.82).max(320.0);
            (vw, vh)
        } else {
            (MAX_INLINE_W, MAX_INLINE_H)
        };

        let (fw, fh) = self.display_dimensions(max_w, max_h);
        let box_w = if fullscreen { fw } else { fw.max(MIN_INLINE_W) };
        let box_h = fh;

        let label = self.display_filename();
        let preview_state = get_video_preview_state(&self.preview_key);

        let is_playing = self.state == PlaybackState::Playing;
        let is_loading = self.state == PlaybackState::Loading;
        let show_overlay = !is_playing || self.controls_visible || self.volume_slider_open;

        let progress = if self.duration_ms > 0 {
            (self.position_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let time_label = if self.duration_ms > 0 {
            format!(
                "{} / {}",
                format_duration_ms(self.position_ms),
                format_duration_ms(self.duration_ms)
            )
        } else {
            format_duration_ms(self.position_ms)
        };
        let eff_vol = self.effective_volume();
        let id_prefix = if fullscreen { "vid-fs" } else { "vid-in" };

        let stage_id: ElementId =
            SharedString::from(format!("{id_prefix}-stage-{}", self.preview_key)).into();
        let play_btn_id: ElementId =
            SharedString::from(format!("{id_prefix}-play-{}", self.preview_key)).into();
        let vol_wrap_id: ElementId =
            SharedString::from(format!("{id_prefix}-volwrap-{}", self.preview_key)).into();
        let mute_btn_id: ElementId =
            SharedString::from(format!("{id_prefix}-mute-{}", self.preview_key)).into();
        let fs_btn_id: ElementId =
            SharedString::from(format!("{id_prefix}-fs-{}", self.preview_key)).into();

        let mut stage = div()
            .id(stage_id)
            .w(px(box_w))
            .h(px(box_h))
            .max_w_full()
            .rounded(px(8.0))
            .overflow_hidden()
            .bg(rgba(0x000000cc))
            .border_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.is_hovered = *hovered;
                if *hovered {
                    this.bump_controls_activity(cx);
                } else {
                    this.volume_btn_hovered = false;
                    this.volume_popup_hovered = false;
                    this.volume_slider_open = false;
                    this.dragging_volume = false;
                    this._vol_close_task = None;
                    if this.state == PlaybackState::Playing {
                        this.controls_visible = false;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                this.is_hovered = true;
                this.bump_controls_activity(cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.dragging_volume = false;
                }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_play(cx);
            }));

        if let Some(ref frame) = self.current_frame {
            stage = stage.child(
                img(Arc::clone(frame))
                    .w(px(fw))
                    .h(px(fh))
                    .object_fit(ObjectFit::Contain),
            );
        } else if let Some(VideoPreviewState::Ready { thumb_path, .. }) = preview_state {
            stage = stage.child(
                img(gpui::ImageSource::from(thumb_path))
                    .w(px(fw))
                    .h(px(fh))
                    .object_fit(ObjectFit::Contain),
            );
        }

        // Center play/loading indicator when not actively playing
        if !is_playing {
            stage = stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x00000028))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(48.0))
                            .rounded_full()
                            .bg(rgba(0x000000aa))
                            .border_1()
                            .border_color(rgba(0xffffff38))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(18.0))
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .child(if is_loading { "…" } else { "▶" }),
                    ),
            );
        }

        // Top-left filename overlay (replaces "VÍDEO" badge)
        if show_overlay {
            stage = stage.child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .left(px(8.0))
                    .max_w(px((box_w - 24.0).max(80.0)))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgba(0x00000077))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .truncate()
                    .child(if is_loading {
                        format!("Carregando {label}...")
                    } else {
                        label
                    }),
            );
        }

        // Error toast inside video if loading failed
        if let Some(ref err) = self.error {
            stage = stage.child(
                div()
                    .absolute()
                    .top(px(36.0))
                    .left(px(8.0))
                    .right(px(8.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(rgba(0x7f1d1dcc))
                    .text_size(px(11.0))
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .child(err.clone()),
            );
        }

        // Transparent bottom overlay controls (Play, Seek bar, Time, Volume + vertical slider, Fullscreen)
        if show_overlay {
            // 20 fine clickable seek segments so clicking anywhere on the bar jumps accurately
            let mut seek_track = div()
                .flex_1()
                .h(px(16.0))
                .relative()
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(rgba(0xffffff33))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(progress))
                                .bg(rgb(crate::theme::active_palette().brand)),
                        ),
                );

            let mut seek_hits = div().absolute().inset_0().flex().items_center();
            for step in 0..20usize {
                let ratio = (step as f32 + 0.5) / 20.0;
                let seg_id: ElementId = SharedString::from(format!(
                    "{id_prefix}-seek-{step}-{}",
                    self.preview_key
                ))
                .into();
                seek_hits = seek_hits.child(
                    div()
                        .id(seg_id)
                        .flex_1()
                        .h_full()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.seek_to_ratio(ratio, cx);
                        })),
                );
            }
            seek_track = seek_track.child(seek_hits);

            // Volume button + hover vertical slider popup
            let mut vol_wrap = div()
                .id(vol_wrap_id)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id(mute_btn_id)
                        .size(px(24.0))
                        .rounded(px(5.0))
                        .hover(|s| s.bg(rgba(0xffffff22)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            this.volume_btn_hovered = *hovered;
                            if *hovered {
                                this.open_volume_slider(cx);
                            } else {
                                this.schedule_volume_slider_close(cx);
                            }
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_mute(cx);
                        }))
                        .child(svg_icon(
                            if self.muted || eff_vol <= 0.001 {
                                "icons/volume-x.svg"
                            } else {
                                "icons/volume.svg"
                            },
                            14.0,
                            rgb(crate::theme::active_palette().text_primary),
                        )),
                );

            if self.volume_slider_open {
                // Vertical slider popup with overlapping bottom hit bridge + independent on_hover
                let mut slider_hits = div()
                    .w(px(20.0))
                    .h(px(68.0))
                    .relative()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(
                        // Background track + filled level from bottom
                        div()
                            .absolute()
                            .top(px(2.0))
                            .bottom(px(2.0))
                            .w(px(4.0))
                            .rounded_full()
                            .bg(rgba(0xffffff33))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .child(
                                div()
                                    .w_full()
                                    .h(gpui::relative(eff_vol))
                                    .bg(rgb(crate::theme::active_palette().brand)),
                            ),
                    );

                // 11 interactive vertical steps from 1.0 (top) down to 0.0 (bottom)
                let mut step_col = div().absolute().inset_0().flex().flex_col();
                for idx in 0..=10usize {
                    let level = (10 - idx) as f32 / 10.0;
                    let vstep_id: ElementId = SharedString::from(format!(
                        "{id_prefix}-vstep-{idx}-{}",
                        self.preview_key
                    ))
                    .into();
                    step_col = step_col.child(
                        div()
                            .id(vstep_id)
                            .flex_1()
                            .w_full()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.dragging_volume = true;
                                    this.set_volume(level, cx);
                                }),
                            )
                            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                                if this.dragging_volume {
                                    cx.stop_propagation();
                                    this.set_volume(level, cx);
                                }
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.dragging_volume = false;
                                this.set_volume(level, cx);
                            })),
                    );
                }
                slider_hits = slider_hits.child(step_col);

                vol_wrap = vol_wrap.child(
                    div()
                        .id(SharedString::from(format!(
                            "{id_prefix}-volpop-{}",
                            self.preview_key
                        )))
                        .absolute()
                        .bottom(px(20.0))
                        .left(px(-3.0))
                        .pb(px(10.0))
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            this.volume_popup_hovered = *hovered;
                            if *hovered {
                                this.open_volume_slider(cx);
                            } else {
                                this.dragging_volume = false;
                                this.schedule_volume_slider_close(cx);
                            }
                        }))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .w(px(30.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(rgba(0x111214dd))
                                .border_1()
                                .border_color(rgba(0xffffff22))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .child(slider_hits),
                        ),
                );
            }

            // Fullscreen toggle button (to the right of volume)
            let fs_btn = div()
                .id(fs_btn_id)
                .size(px(24.0))
                .rounded(px(5.0))
                .hover(|s| s.bg(rgba(0xffffff22)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_fullscreen(cx);
                }))
                .child(svg_icon(
                    if fullscreen {
                        "icons/minimize-2.svg"
                    } else {
                        "icons/maximize-2.svg"
                    },
                    13.0,
                    rgb(crate::theme::active_palette().text_primary),
                ));

            let controls_bar = div()
                .id(SharedString::from(format!(
                    "{id_prefix}-ctrl-{}",
                    self.preview_key
                )))
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .px(px(8.0))
                .py(px(6.0))
                .bg(rgba(0x00000066))
                .flex()
                .items_center()
                .gap(px(8.0))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id(play_btn_id)
                        .size(px(24.0))
                        .rounded(px(5.0))
                        .hover(|s| s.bg(rgba(0xffffff22)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .text_color(rgb(crate::theme::active_palette().text_primary))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_play(cx);
                        }))
                        .child(if is_playing { "❚❚" } else { "▶" }),
                )
                .child(seek_track)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.0))
                        .text_color(rgba(0xffffffdd))
                        .child(time_label),
                )
                .child(vol_wrap)
                .child(fs_btn);

            stage = stage.child(controls_bar);
        }

        stage.into_any_element()
    }
}

impl Render for VideoPlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_me_fullscreen(cx) {
            let (fw, fh) = self.display_dimensions(MAX_INLINE_W, MAX_INLINE_H);
            let box_w = fw.max(MIN_INLINE_W);
            return div()
                .w(px(box_w))
                .h(px(fh))
                .max_w_full()
                .rounded(px(8.0))
                .bg(rgb(crate::theme::active_palette().bg_darker))
                .border_1()
                .border_color(rgba(crate::theme::active_palette().border_subtle))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .child(svg_icon("icons/maximize-2.svg", 18.0, rgb(crate::theme::active_palette().text_muted)))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(crate::theme::active_palette().text_muted))
                        .child("Reproduzindo em tela cheia"),
                )
                .into_any_element();
        }

        self.render_player_surface(window, cx, false)
    }
}

/// Fullscreen modal wrapper rendering the live `Entity<VideoPlayerView>` without interrupting playback.
pub struct VideoFullscreenModal {
    bridge: Entity<AppBridge>,
    player: Entity<VideoPlayerView>,
    focus: FocusHandle,
    _player_obs: Subscription,
}

impl Focusable for VideoFullscreenModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl VideoFullscreenModal {
    pub fn new(
        bridge: Entity<AppBridge>,
        player: Entity<VideoPlayerView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let player_obs = cx.observe(&player, |_, _, cx| cx.notify());
        Self {
            bridge,
            player,
            focus: cx.focus_handle(),
            _player_obs: player_obs,
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }
}

impl Render for VideoFullscreenModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = self
            .player
            .update(cx, |p, cx| p.render_player_surface(window, cx, true));

        div()
            .id("video-fullscreen-modal")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                } else if ev.keystroke.key == "space" {
                    this.player.update(cx, |p, cx| p.toggle_play(cx));
                }
            }))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(surface)
    }
}

async fn download_or_get_cached_video(
    core: &zerovc_core::state::CoreEngine,
    base_url: &str,
    raw_url: &str,
    cache_key: &str,
    filename: &str,
) -> Result<PathBuf, String> {
    let cache_dir = std::env::temp_dir().join("zerovc-gpui-video-cache");
    std::fs::create_dir_all(&cache_dir).map_err(|e| e.to_string())?;

    let mut hasher = DefaultHasher::new();
    cache_key.hash(&mut hasher);
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 6 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("mp4");
    let local_path = cache_dir.join(format!("{:016x}.{ext}", hasher.finish()));

    if std::fs::metadata(&local_path)
        .map(|m| m.len() > 0)
        .unwrap_or(false)
    {
        return Ok(local_path);
    }

    let resolved = resolve_media_url(base_url, raw_url);
    let resp = core.api().fetch_asset_bytes(&resolved).await?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("Falha ao baixar vídeo (HTTP {})", resp.status));
    }
    if resp.body.is_empty() {
        return Err("Vídeo vazio".to_string());
    }

    let tmp_path = local_path.with_extension("part");
    std::fs::write(&tmp_path, &resp.body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp_path, &local_path).map_err(|e| e.to_string())?;
    Ok(local_path)
}

async fn prepare_local_video(local_path: &Path, cache_key: &str) -> Result<PreparedVideo, String> {
    let (width, height, fps, duration_ms, has_audio) = probe_video_metadata(local_path).await?;

    let audio_wav = if has_audio {
        extract_audio_wav(local_path, cache_key).await.ok()
    } else {
        None
    };

    Ok(PreparedVideo {
        local_path: local_path.to_path_buf(),
        audio_wav,
        width,
        height,
        fps,
        duration_ms,
    })
}

async fn probe_video_metadata(path: &Path) -> Result<(u32, u32, f64, u64, bool), String> {
    let output = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_streams",
                "-show_format",
            ])
            .arg(path)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "Timeout ao inspecionar vídeo".to_string())?
    .map_err(|e| format!("ffprobe indisponível: {e}"))?;

    if !output.status.success() {
        return Err("Falha ao ler metadados do vídeo".to_string());
    }

    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;

    let mut width = 640u32;
    let mut height = 360u32;
    let mut fps = 24.0f64;
    let mut has_audio = false;
    let mut duration_secs: f64 = json
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);

    if let Some(streams) = json.get("streams").and_then(|s| s.as_array()) {
        for s in streams {
            match s.get("codec_type").and_then(|v| v.as_str()) {
                Some("video") => {
                    if let Some(w) = s.get("width").and_then(|v| v.as_u64()) {
                        width = (w as u32).max(16);
                    }
                    if let Some(h) = s.get("height").and_then(|v| v.as_u64()) {
                        height = (h as u32).max(16);
                    }
                    if let Some(rate) = s
                        .get("avg_frame_rate")
                        .or_else(|| s.get("r_frame_rate"))
                        .and_then(|v| v.as_str())
                    {
                        if let Some(parsed) = parse_fps_fraction(rate) {
                            if parsed.is_finite() && parsed > 1.0 && parsed <= 120.0 {
                                fps = parsed;
                            }
                        }
                    }
                    if duration_secs <= 0.0 {
                        if let Some(d) = s
                            .get("duration")
                            .and_then(|v| v.as_str())
                            .and_then(|v| v.parse::<f64>().ok())
                        {
                            duration_secs = d;
                        }
                    }
                }
                Some("audio") => {
                    has_audio = true;
                }
                _ => {}
            }
        }
    }

    let duration_ms = (duration_secs.max(0.0) * 1000.0).round() as u64;
    Ok((width, height, fps, duration_ms, has_audio))
}

fn parse_fps_fraction(raw: &str) -> Option<f64> {
    if let Some((num, den)) = raw.split_once('/') {
        let n: f64 = num.trim().parse().ok()?;
        let d: f64 = den.trim().parse().ok()?;
        if d > 0.0 {
            Some(n / d)
        } else {
            None
        }
    } else {
        raw.trim().parse().ok()
    }
}

async fn extract_audio_wav(local_path: &Path, cache_key: &str) -> Result<Vec<u8>, String> {
    let cache_dir = std::env::temp_dir().join("zerovc-gpui-video-cache");
    std::fs::create_dir_all(&cache_dir).map_err(|e| e.to_string())?;

    let mut hasher = DefaultHasher::new();
    cache_key.hash(&mut hasher);
    let wav_path = cache_dir.join(format!("{:016x}.wav", hasher.finish()));

    if std::fs::metadata(&wav_path)
        .map(|m| m.len() > 44)
        .unwrap_or(false)
    {
        return std::fs::read(&wav_path).map_err(|e| e.to_string());
    }

    let status = tokio::time::timeout(
        Duration::from_secs(20),
        tokio::process::Command::new("ffmpeg")
            .args(["-y", "-nostdin", "-loglevel", "error", "-i"])
            .arg(local_path)
            .args([
                "-vn",
                "-t",
                "299",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-f",
                "wav",
            ])
            .arg(&wav_path)
            .kill_on_drop(true)
            .status(),
    )
    .await
    .map_err(|_| "Timeout ao extrair áudio".to_string())?
    .map_err(|e| e.to_string())?;

    if !status.success() {
        return Err("Falha ao extrair trilha de áudio".to_string());
    }
    std::fs::read(&wav_path).map_err(|e| e.to_string())
}
