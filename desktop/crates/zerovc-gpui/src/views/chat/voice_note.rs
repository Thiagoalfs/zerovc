use std::collections::HashMap;
use std::path::Path;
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
use crate::theme::{
    BG_ACTIVE, BG_DARKER, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND, BRAND_HOVER, DND_RED,
    SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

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
    recorder: Option<VoiceNoteRecorder>,
    is_recording: bool,
    peak_level: f32,
    elapsed_ms: u64,
    error: Option<String>,
    _poll_task: Option<Task<()>>,
}

impl EventEmitter<VoiceNoteRecorderEvent> for VoiceNoteRecorderState {}

impl VoiceNoteRecorderState {
    pub fn new(bridge: Entity<AppBridge>, _cx: &mut Context<Self>) -> Self {
        Self {
            bridge,
            recorder: None,
            is_recording: false,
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
        if self.is_recording {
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

        match VoiceNoteRecorder::start(device_id) {
            Ok(rec) => {
                self.recorder = Some(rec);
                self.is_recording = true;
                self.peak_level = 0.0;
                self.elapsed_ms = 0;
                self.error = None;
                self.start_poll_loop(cx);
                cx.notify();
            }
            Err(err) => {
                self.is_recording = false;
                self.error = Some(err.clone());
                cx.emit(VoiceNoteRecorderEvent::Error(err));
                cx.notify();
            }
        }
    }

    pub fn stop_and_emit(&mut self, cx: &mut Context<Self>) {
        self._poll_task = None;
        let Some(rec) = self.recorder.take() else {
            self.is_recording = false;
            return;
        };
        let duration_ms = rec.elapsed_ms();
        let wav_bytes = rec.stop();
        self.is_recording = false;
        self.peak_level = 0.0;
        self.elapsed_ms = 0;
        self.error = None;
        cx.emit(VoiceNoteRecorderEvent::Recorded {
            wav_bytes,
            duration_ms,
        });
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self._poll_task = None;
        self.recorder.take();
        self.is_recording = false;
        self.peak_level = 0.0;
        self.elapsed_ms = 0;
        self.error = None;
        cx.emit(VoiceNoteRecorderEvent::Cancelled);
        cx.notify();
    }

    fn start_poll_loop(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;

            let keep_going = this
                .update(cx, |state, cx| {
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
                })
                .unwrap_or(false);

            if !keep_going {
                break;
            }
        });
        self._poll_task = Some(task);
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
            .bg(rgb(BG_DARKER))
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
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("Gravando"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(elapsed),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb(BG_ELEVATED))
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
                            BG_ACTIVE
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
                            .bg(rgb(BG_ELEVATED))
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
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
                            .bg(rgb(BRAND))
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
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
    attachment: Attachment,
    wav_bytes: Option<Vec<u8>>,
    player: Option<VoiceNotePlayer>,
    is_playing: bool,
    is_loading: bool,
    progress: f32,
    position_ms: u64,
    duration_ms: u64,
    error: Option<String>,
    waveform_bars: Vec<f32>,
    _poll_task: Option<Task<()>>,
}

impl VoiceNotePlayerView {
    pub fn new(bridge: Entity<AppBridge>, attachment: Attachment, _cx: &mut Context<Self>) -> Self {
        let mut wav_bytes = get_cached_voice_note_bytes(&attachment.url);
        if wav_bytes.is_none() {
            let candidate = attachment.url.trim_start_matches("file://");
            if !candidate.is_empty() && Path::new(candidate).is_file() {
                wav_bytes = std::fs::read(candidate).ok();
            }
        }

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
            attachment,
            wav_bytes,
            player: None,
            is_playing: false,
            is_loading: false,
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

        // Check E2EE attachment endpoint via CoreEngine ApiClient.
        if let Some(e2ee_id) = extract_e2ee_attachment_id(&self.attachment.url) {
            self.is_loading = true;
            self.error = None;
            cx.notify();

            let (core, rt) = {
                let b = self.bridge.read(cx);
                (Arc::clone(&b.core), b.rt.clone())
            };
            let url_key = self.attachment.url.clone();
            let task = rt.spawn(async move {
                core.api()
                    .e2ee_download_attachment(&e2ee_id)
                    .await
                    .map_err(|e| e.to_string())
            });

            cx.spawn(async move |this, cx| {
                let res = task.await;
                let _ = this.update(cx, |view, cx| {
                    view.is_loading = false;
                    match res {
                        Ok(Ok(bytes)) => {
                            cache_voice_note_bytes(&url_key, bytes.clone());
                            view.set_wav_bytes(bytes.clone(), cx);
                            view.start_playback_from_bytes(bytes, cx);
                        }
                        Ok(Err(err)) => {
                            view.error = Some(format!("Erro ao baixar áudio: {err}"));
                            cx.notify();
                        }
                        Err(err) => {
                            view.error = Some(format!("Erro interno: {err}"));
                            cx.notify();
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

    fn start_playback_from_bytes(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let output_device = {
            let raw = &self.bridge.read(cx).snapshot.settings.audio_output_device_id;
            if raw.trim().is_empty() {
                None
            } else {
                Some(raw.clone())
            }
        };

        match VoiceNotePlayer::load_and_play(&bytes, output_device) {
            Ok(player) => {
                self.duration_ms = player.duration_ms();
                self.position_ms = player.position_ms();
                self.progress = player.progress();
                self.is_playing = player.is_playing();
                self.error = None;
                self.player = Some(player);
                self.start_poll_loop(cx);
                cx.notify();
            }
            Err(err) => {
                self.error = Some(err);
                self.is_playing = false;
                cx.notify();
            }
        }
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

            let keep_going = this
                .update(cx, |view, cx| {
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
                })
                .unwrap_or(false);

            if !keep_going {
                break;
            }
        });
        self._poll_task = Some(task);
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
            .bg(rgb(BG_DARKER))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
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
                            .bg(rgb(BRAND))
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT_PRIMARY))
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
                                            .bg(rgb(if played { BRAND } else { BG_ACTIVE })),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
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
