use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, Context, ElementId, Entity, EventEmitter, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Task,
    Window,
};
use zerovc_core::types::Attachment;
use zerovc_media::{decode_wav, VoiceNotePlayer, VoiceNoteRecorder};

use crate::bridge::AppBridge;
use crate::theme::{DND_RED, SPEAKING_GREEN};

const WAVEFORM_BAR_COUNT: usize = 24;

static WAV_CACHE: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();

pub fn cache_voice_note_bytes(url: &str, bytes: Vec<u8>) {
    if url.is_empty() || bytes.is_empty() {
        return;
    }
    let cache = WAV_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 64 {
            guard.clear();
        }
        guard.insert(url.to_string(), bytes);
    }
}

pub fn get_cached_voice_note_bytes(url: &str) -> Option<Vec<u8>> {
    let cache = WAV_CACHE.get()?;
    cache.lock().ok().and_then(|g| g.get(url).cloned())
}

pub fn format_duration_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

#[derive(Debug, Clone)]
pub enum VoiceNoteRecorderEvent {
    Recorded {
        wav_bytes: Vec<u8>,
        duration_ms: u64,
    },
    Cancelled,
    Error(String),
}

pub struct VoiceNoteRecorderState {
    bridge: Entity<AppBridge>,
    rt: tokio::runtime::Handle,
    recorder: Option<VoiceNoteRecorder>,
    is_starting: bool,
    is_stopping: bool,
    is_recording: bool,
    start_generation: u64,
    peak_level: f32,
    elapsed_ms: u64,
    error: Option<String>,
    _poll_task: Option<Task<()>>,
}

impl EventEmitter<VoiceNoteRecorderEvent> for VoiceNoteRecorderState {}

impl VoiceNoteRecorderState {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let rt = bridge.read(cx).rt.clone();
        Self {
            bridge,
            rt,
            recorder: None,
            is_starting: false,
            is_stopping: false,
            is_recording: false,
            start_generation: 0,
            peak_level: 0.0,
            elapsed_ms: 0,
            error: None,
            _poll_task: None,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.is_recording
    }

    #[allow(dead_code)]
    pub fn peak_level(&self) -> f32 {
        self.peak_level
    }

    #[allow(dead_code)]
    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed_ms
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.is_recording || self.is_starting || self.is_stopping {
            return;
        }
        let device_id = {
            let raw = &self.bridge.read(cx).snapshot.settings.audio_input_device_id;
            if raw.trim().is_empty() {
                None
            } else {
                Some(raw.clone())
            }
        };

        self.is_starting = true;
        self.error = None;
        self.start_generation = self.start_generation.wrapping_add(1);
        let gen = self.start_generation;
        cx.notify();

        let task = self
            .rt
            .spawn_blocking(move || VoiceNoteRecorder::start(device_id));

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |state, cx| {
                if state.start_generation != gen || !state.is_starting {
                    if let Ok(Ok(rec)) = res {
                        state.rt.spawn_blocking(move || {
                            let _ = rec.stop();
                            drop(rec);
                        });
                    }
                    return;
                }
                state.is_starting = false;
                match res {
                    Ok(Ok(rec)) => {
                        state.recorder = Some(rec);
                        state.is_recording = true;
                        state.peak_level = 0.0;
                        state.elapsed_ms = 0;
                        state.error = None;
                        state.start_poll_loop(cx);
                        cx.notify();
                    }
                    Ok(Err(err)) => {
                        state.is_recording = false;
                        state.error = Some(err.clone());
                        cx.emit(VoiceNoteRecorderEvent::Error(err));
                        cx.notify();
                    }
                    Err(err) => {
                        let msg = format!("Erro interno ao iniciar gravação: {err}");
                        state.is_recording = false;
                        state.error = Some(msg.clone());
                        cx.emit(VoiceNoteRecorderEvent::Error(msg));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn stop_and_emit(&mut self, cx: &mut Context<Self>) {
        self._poll_task = None;
        if self.is_stopping {
            return;
        }
        let Some(rec) = self.recorder.take() else {
            self.is_recording = false;
            return;
        };
        self.is_stopping = true;
        self.is_recording = false;
        self.peak_level = 0.0;
        self.elapsed_ms = 0;
        self.error = None;
        cx.notify();

        let task = self.rt.spawn_blocking(move || {
            let duration_ms = rec.elapsed_ms();
            let wav_bytes = rec.stop();
            drop(rec);
            (wav_bytes, duration_ms)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |state, cx| {
                state.is_stopping = false;
                match res {
                    Ok((wav_bytes, duration_ms)) => {
                        cx.emit(VoiceNoteRecorderEvent::Recorded {
                            wav_bytes,
                            duration_ms,
                        });
                    }
                    Err(err) => {
                        let msg = format!("Erro interno ao finalizar gravação: {err}");
                        state.error = Some(msg.clone());
                        cx.emit(VoiceNoteRecorderEvent::Error(msg));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self._poll_task = None;
        self.start_generation = self.start_generation.wrapping_add(1);
        self.is_starting = false;
        self.is_recording = false;
        self.peak_level = 0.0;
        self.elapsed_ms = 0;
        self.error = None;
        if let Some(rec) = self.recorder.take() {
            self.rt.spawn_blocking(move || {
                let _ = rec.stop();
                drop(rec);
            });
        }
        cx.emit(VoiceNoteRecorderEvent::Cancelled);
        cx.notify();
    }

    fn start_poll_loop(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;

            let Ok(keep_going) = this.update(cx, |state, cx| {
                let Some(rec) = state.recorder.as_ref() else {
                    state.is_recording = false;
                    return false;
                };
                state.peak_level = rec.peak_level();
                state.elapsed_ms = rec.elapsed_ms();
                let still_rec = rec.is_recording();
                if !still_rec && state.is_recording {
                    // Max 5-minute limit reached automatically inside VoiceNoteRecorder.
                    state.stop_and_emit(cx);
                    return false;
                }
                cx.notify();
                still_rec
            }) else {
                break;
            };

            if !keep_going {
                break;
            }
        });
        self._poll_task = Some(task);
    }
}

impl Drop for VoiceNoteRecorderState {
    fn drop(&mut self) {
        if let Some(rec) = self.recorder.take() {
            self.rt.spawn_blocking(move || {
                let _ = rec.stop();
                drop(rec);
            });
        }
    }
}

impl Render for VoiceNoteRecorderState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let level = self.peak_level.clamp(0.0, 1.0);
        let elapsed = format_duration_ms(self.elapsed_ms);
        let meter_bars = 16usize;

        div()
            .w_full()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(rgb(crate::theme::active_palette().bg_darker))
            .border_1()
            .border_color(rgba(0xda373c55))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(rgb(DND_RED)))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .child("Gravando"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                            .child(elapsed),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb(crate::theme::active_palette().bg_elevated))
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .children((0..meter_bars).map(|idx| {
                        let threshold = (idx as f32 + 0.5) / meter_bars as f32;
                        let active = level >= threshold * 0.65;
                        let height_px = if active {
                            6.0 + (level * 12.0)
                        } else {
                            4.0
                        };
                        let bar_color = if !active {
                            crate::theme::active_palette().bg_active
                        } else if idx > 12 {
                            DND_RED
                        } else {
                            SPEAKING_GREEN
                        };
                        div()
                            .flex_1()
                            .h(px(height_px.min(18.0)))
                            .rounded(px(2.0))
                            .bg(rgb(bar_color))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("voice-rec-cancel")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(rgb(crate::theme::active_palette().bg_elevated))
                            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                            .text_xs()
                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel(cx);
                            }))
                            .child("Cancelar"),
                    )
                    .child(
                        div()
                            .id("voice-rec-send")
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(rgb(crate::theme::active_palette().brand))
                            .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stop_and_emit(cx);
                            }))
                            .child("Enviar"),
                    ),
            )
    }
}

pub struct VoiceNotePlayerView {
    bridge: Entity<AppBridge>,
    rt: tokio::runtime::Handle,
    attachment: Attachment,
    wav_bytes: Option<Vec<u8>>,
    player: Option<VoiceNotePlayer>,
    is_playing: bool,
    is_loading: bool,
    play_generation: u64,
    progress: f32,
    position_ms: u64,
    duration_ms: u64,
    error: Option<String>,
    waveform_bars: Vec<f32>,
    _poll_task: Option<Task<()>>,
}

impl VoiceNotePlayerView {
    pub fn new(bridge: Entity<AppBridge>, attachment: Attachment, cx: &mut Context<Self>) -> Self {
        let rt = bridge.read(cx).rt.clone();
        let wav_bytes = get_cached_voice_note_bytes(&attachment.url);

        let mut duration_ms = 0u64;
        let waveform_bars = if let Some(ref bytes) = wav_bytes {
            if let Ok(decoded) = decode_wav(bytes) {
                let total_frames =
                    decoded.samples.len() / (decoded.channels.max(1) as usize);
                duration_ms =
                    (total_frames as u64 * 1000) / decoded.sample_rate.max(1) as u64;
                compute_waveform_from_pcm(&decoded.samples, WAVEFORM_BAR_COUNT)
            } else {
                seeded_waveform(&attachment.url, WAVEFORM_BAR_COUNT)
            }
        } else {
            seeded_waveform(&attachment.url, WAVEFORM_BAR_COUNT)
        };

        Self {
            bridge,
            rt,
            attachment,
            wav_bytes,
            player: None,
            is_playing: false,
            is_loading: false,
            play_generation: 0,
            progress: 0.0,
            position_ms: 0,
            duration_ms,
            error: None,
            waveform_bars,
            _poll_task: None,
        }
    }

    pub fn set_wav_bytes(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if let Ok(decoded) = decode_wav(&bytes) {
            let total_frames = decoded.samples.len() / (decoded.channels.max(1) as usize);
            self.duration_ms = (total_frames as u64 * 1000) / decoded.sample_rate.max(1) as u64;
            self.waveform_bars = compute_waveform_from_pcm(&decoded.samples, WAVEFORM_BAR_COUNT);
        }
        cache_voice_note_bytes(&self.attachment.url, bytes.clone());
        self.wav_bytes = Some(bytes);
        self.error = None;
        cx.notify();
    }

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.is_loading {
            return;
        }

        if let Some(ref player) = self.player {
            if player.is_playing() {
                player.pause();
                self.is_playing = false;
                self._poll_task = None;
            } else {
                player.play();
                self.is_playing = true;
                self.start_poll_loop(cx);
            }
            cx.notify();
            return;
        }

        if let Some(ref bytes) = self.wav_bytes {
            self.start_playback_from_bytes(bytes.clone(), cx);
            return;
        }

        // Download E2EE or remote HTTP(S) audio attachment when not in local WAV_CACHE.
        let e2ee_id = extract_e2ee_attachment_id(&self.attachment.url);
        let trimmed_url = self.attachment.url.trim().to_string();
        let is_remote_http = trimmed_url.starts_with("http://")
            || trimmed_url.starts_with("https://")
            || trimmed_url.starts_with('/');

        if e2ee_id.is_some() || is_remote_http {
            self.is_loading = true;
            self.error = None;
            self.play_generation = self.play_generation.wrapping_add(1);
            let gen = self.play_generation;
            cx.notify();

            let core = Arc::clone(&self.bridge.read(cx).core);
            let url_key = self.attachment.url.clone();
            let task = self.rt.spawn(async move {
                if let Some(id) = e2ee_id {
                    core.api()
                        .e2ee_download_attachment(&id)
                        .await
                        .map_err(|e| e.to_string())
                } else {
                    let resp = core.api().fetch_asset_bytes(&trimmed_url).await?;
                    if (200..300).contains(&resp.status) {
                        Ok(resp.body)
                    } else {
                        Err(format!("HTTP {}", resp.status))
                    }
                }
            });

            cx.spawn(async move |this, cx| {
                let res = task.await;
                let _ = this.update(cx, |view, cx| {
                    let still_current = view.play_generation == gen && view.is_loading;
                    view.is_loading = false;
                    match res {
                        Ok(Ok(bytes)) => {
                            cache_voice_note_bytes(&url_key, bytes.clone());
                            view.set_wav_bytes(bytes.clone(), cx);
                            if still_current {
                                view.start_playback_from_bytes(bytes, cx);
                            }
                        }
                        Ok(Err(err)) => {
                            if still_current {
                                view.error = Some(format!("Erro ao baixar áudio: {err}"));
                                cx.notify();
                            }
                        }
                        Err(err) => {
                            if still_current {
                                view.error = Some(format!("Erro interno: {err}"));
                                cx.notify();
                            }
                        }
                    }
                });
            })
            .detach();
            return;
        }

        self.error = Some("Áudio remoto indisponível no cache local.".to_string());
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self._poll_task = None;
        self.play_generation = self.play_generation.wrapping_add(1);
        self.is_loading = false;
        self.is_playing = false;
        self.progress = 0.0;
        self.position_ms = 0;
        if let Some(player) = self.player.take() {
            self.rt.spawn_blocking(move || {
                player.stop();
                drop(player);
            });
        }
        cx.notify();
    }

    fn start_playback_from_bytes(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.is_loading {
            return;
        }
        let output_device = {
            let raw = &self.bridge.read(cx).snapshot.settings.audio_output_device_id;
            if raw.trim().is_empty() {
                None
            } else {
                Some(raw.clone())
            }
        };

        self.is_loading = true;
        self.error = None;
        self.play_generation = self.play_generation.wrapping_add(1);
        let gen = self.play_generation;
        cx.notify();

        let task = self
            .rt
            .spawn_blocking(move || VoiceNotePlayer::load_and_play(&bytes, output_device));

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                if view.play_generation != gen || !view.is_loading {
                    if let Ok(Ok(player)) = res {
                        view.rt.spawn_blocking(move || {
                            player.stop();
                            drop(player);
                        });
                    }
                    return;
                }
                view.is_loading = false;
                match res {
                    Ok(Ok(player)) => {
                        view.duration_ms = player.duration_ms();
                        view.position_ms = player.position_ms();
                        view.progress = player.progress();
                        view.is_playing = player.is_playing();
                        view.error = None;
                        if let Some(prev) = view.player.replace(player) {
                            view.rt.spawn_blocking(move || {
                                prev.stop();
                                drop(prev);
                            });
                        }
                        view.start_poll_loop(cx);
                        cx.notify();
                    }
                    Ok(Err(err)) => {
                        view.error = Some(err);
                        view.is_playing = false;
                        cx.notify();
                    }
                    Err(err) => {
                        view.error = Some(format!("Erro interno de áudio: {err}"));
                        view.is_playing = false;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn seek_to(&mut self, ratio: f32, cx: &mut Context<Self>) {
        let clamped = ratio.clamp(0.0, 1.0);
        if let Some(ref player) = self.player {
            player.seek(clamped);
            self.progress = player.progress();
            self.position_ms = player.position_ms();
            cx.notify();
        }
    }

    fn start_poll_loop(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;

            let Ok(keep_going) = this.update(cx, |view, cx| {
                let Some(ref player) = view.player else {
                    view.is_playing = false;
                    return false;
                };
                view.progress = player.progress();
                view.position_ms = player.position_ms();
                view.duration_ms = player.duration_ms();
                view.is_playing = player.is_playing();
                cx.notify();
                view.is_playing
            }) else {
                break;
            };

            if !keep_going {
                break;
            }
        });
        self._poll_task = Some(task);
    }
}

impl Drop for VoiceNotePlayerView {
    fn drop(&mut self) {
        if let Some(player) = self.player.take() {
            self.rt.spawn_blocking(move || {
                player.stop();
                drop(player);
            });
        }
    }
}

impl Render for VoiceNotePlayerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let play_icon = if self.is_loading {
            "…"
        } else if self.is_playing {
            "⏸"
        } else {
            "▶"
        };

        let time_label = if self.duration_ms > 0 {
            if self.is_playing || self.position_ms > 0 {
                format!(
                    "{} / {}",
                    format_duration_ms(self.position_ms),
                    format_duration_ms(self.duration_ms)
                )
            } else {
                format_duration_ms(self.duration_ms)
            }
        } else if !self.attachment.filename.is_empty() {
            self.attachment.filename.clone()
        } else {
            "Nota de voz".to_string()
        };

        let progress = self.progress;
        let bar_count = self.waveform_bars.len().max(1);
        let player_id: ElementId = SharedString::from(format!("vn-play-{}", self.attachment.url)).into();

        div()
            .w(px(300.0))
            .max_w_full()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(10.0))
            .bg(rgb(crate::theme::active_palette().bg_darker))
            .border_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .id(player_id)
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded_full()
                            .bg(rgb(crate::theme::active_palette().brand))
                            .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_play(cx);
                            }))
                            .child(play_icon),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(26.0))
                            .flex()
                            .items_center()
                            .gap(px(2.5))
                            .children(self.waveform_bars.iter().enumerate().map(|(i, amp)| {
                                let ratio = (i as f32 + 0.5) / bar_count as f32;
                                let played = ratio <= progress && (self.is_playing || progress > 0.0);
                                let height = 4.0 + (amp * 18.0);
                                let bar_id: ElementId = SharedString::from(format!(
                                    "vn-bar-{}-{i}",
                                    self.attachment.url
                                ))
                                .into();
                                div()
                                    .id(bar_id)
                                    .flex_1()
                                    .h(px(24.0))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.seek_to(ratio, cx);
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(height.min(22.0)))
                                            .rounded(px(2.0))
                                            .bg(rgb(if played { crate::theme::active_palette().brand } else { crate::theme::active_palette().bg_active })),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .flex_shrink_0()
                            .child(time_label),
                    ),
            )
            .when_some(self.error.clone(), |el, err| {
                el.child(div().text_xs().text_color(rgb(DND_RED)).child(err))
            })
    }
}

fn extract_e2ee_attachment_id(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("e2ee:") {
        if !rest.is_empty() {
            return Some(rest.to_string());
        }
    }
    if let Some(idx) = trimmed.find("/e2ee/attachments/") {
        let rest = &trimmed[idx + "/e2ee/attachments/".len()..];
        let id = rest.split(['?', '#']).next().unwrap_or("").trim();
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    None
}

fn seeded_waveform(seed_str: &str, count: usize) -> Vec<f32> {
    let mut h: u32 = 2166136261;
    for b in seed_str.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    (0..count)
        .map(|i| {
            h ^= (i as u32).wrapping_add(0x9e3779b9);
            h = h.wrapping_mul(16777619);
            let norm = (h % 100) as f32 / 100.0;
            0.2 + norm * 0.8
        })
        .collect()
}

fn compute_waveform_from_pcm(samples: &[i16], count: usize) -> Vec<f32> {
    if samples.is_empty() || count == 0 {
        return vec![0.3; count];
    }
    let chunk = (samples.len() / count).max(1);
    let mut bars = Vec::with_capacity(count);
    for i in 0..count {
        let start = i * chunk;
        if start >= samples.len() {
            bars.push(0.2);
            continue;
        }
        let end = ((i + 1) * chunk).min(samples.len());
        let peak = samples[start..end]
            .iter()
            .map(|&s| (s as i32).abs() as f32 / 32768.0)
            .fold(0.0f32, f32::max);
        bars.push(peak.clamp(0.15, 1.0));
    }
    bars
}
