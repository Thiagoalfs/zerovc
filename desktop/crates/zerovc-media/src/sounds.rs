use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat};

use crate::media_audio_out::select_output_device;

const IDLE_STREAM_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ACTIVE_CLIPS: usize = 8;
const SOFT_CLIP_GAIN: f32 = 1.0;

/// Notification and feedback sound effects synthesized in-memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationSound {
    Message,
    Mention,
    JoinVoice,
    LeaveVoice,
    UserJoinCall,
    UserLeaveCall,
    StartStream,
    StopStream,
    Mute,
    Unmute,
    Deafen,
    Undeafen,
}

#[derive(Debug, Clone, Copy)]
enum Waveform {
    Sine,
    Triangle,
}

#[inline]
fn sample_waveform(waveform: Waveform, phase: f32) -> f32 {
    match waveform {
        Waveform::Sine => phase.sin(),
        Waveform::Triangle => {
            let t = (phase / (2.0 * PI) + 0.25).rem_euclid(1.0);
            4.0 * (t - 0.5).abs() - 1.0
        }
    }
}

/// Renders a single frequency-swept tone with linear attack + exponential decay into `out`.
#[allow(clippy::too_many_arguments)]
fn mix_swept_tone(
    out: &mut [f32],
    sample_rate: u32,
    waveform: Waveform,
    start_s: f32,
    duration_s: f32,
    freq_start: f32,
    freq_end: f32,
    freq_ramp_s: f32,
    attack_s: f32,
    peak_gain: f32,
) {
    let sr = sample_rate.max(1) as f32;
    let start_idx = (start_s * sr).round() as usize;
    let len = (duration_s * sr).round() as usize;
    if len == 0 || start_idx >= out.len() {
        return;
    }
    let end_idx = (start_idx + len).min(out.len());
    let mut phase = 0.0_f32;
    let tail_fade_s = 0.004_f32.min(duration_s * 0.25);

    for (offset, dst) in out[start_idx..end_idx].iter_mut().enumerate() {
        let t = offset as f32 / sr;

        let freq = if freq_ramp_s <= 0.0 || (freq_end - freq_start).abs() < 1e-3 {
            freq_start
        } else {
            let u = (t / freq_ramp_s).clamp(0.0, 1.0);
            freq_start * (freq_end / freq_start).powf(u)
        };

        let env = if attack_s > 0.0 && t < attack_s {
            (t / attack_s) * peak_gain
        } else {
            let decay_span = (duration_s - attack_s).max(0.001);
            let u = ((t - attack_s) / decay_span).clamp(0.0, 1.0);
            peak_gain * (0.001_f32 / peak_gain.max(0.002)).powf(u)
        };

        let edge_fade = if tail_fade_s > 0.0 && t > duration_s - tail_fade_s {
            ((duration_s - t) / tail_fade_s).clamp(0.0, 1.0)
        } else {
            1.0
        };

        *dst += sample_waveform(waveform, phase) * env * edge_fade;
        phase = (phase + 2.0 * PI * freq / sr).rem_euclid(2.0 * PI);
    }
}

/// Renders a stepped-frequency tone (e.g., two-tone mention bell) with continuous phase.
#[allow(clippy::too_many_arguments)]
fn mix_stepped_bell(
    out: &mut [f32],
    sample_rate: u32,
    duration_s: f32,
    step_s: f32,
    freq1: f32,
    freq2: f32,
    peak_gain: f32,
) {
    let sr = sample_rate.max(1) as f32;
    let len = (duration_s * sr).round() as usize;
    if len == 0 || out.is_empty() {
        return;
    }
    let end_idx = len.min(out.len());
    let mut phase = 0.0_f32;
    let attack_s = 0.003_f32;
    let tail_fade_s = 0.005_f32;

    for (idx, dst) in out[..end_idx].iter_mut().enumerate() {
        let t = idx as f32 / sr;
        let freq = if t < step_s { freq1 } else { freq2 };

        let env = if t < attack_s {
            (t / attack_s) * peak_gain
        } else {
            let u = ((t - attack_s) / (duration_s - attack_s).max(0.001)).clamp(0.0, 1.0);
            peak_gain * (0.001_f32 / peak_gain.max(0.002)).powf(u)
        };

        let edge_fade = if t > duration_s - tail_fade_s {
            ((duration_s - t) / tail_fade_s).clamp(0.0, 1.0)
        } else {
            1.0
        };

        *dst += phase.sin() * env * edge_fade;
        phase = (phase + 2.0 * PI * freq / sr).rem_euclid(2.0 * PI);
    }
}

fn mix_note_sequence(
    out: &mut [f32],
    sample_rate: u32,
    waveform: Waveform,
    notes: &[f32],
    step_s: f32,
    attack_s: f32,
    note_duration_s: f32,
    peak_gain: f32,
) {
    for (i, &freq) in notes.iter().enumerate() {
        mix_swept_tone(
            out,
            sample_rate,
            waveform,
            i as f32 * step_s,
            note_duration_s,
            freq,
            freq,
            0.0,
            attack_s,
            peak_gain,
        );
    }
}

/// Synthesizes mono `f32` PCM samples in `[-1.0, 1.0]` at `sample_rate` matching the web client chimes.
/// `volume` is linear in `[0.0, 1.0]` (e.g. `sound_volume as f32 / 100.0`).
pub fn synthesize_sound(sound: NotificationSound, sample_rate: u32, volume: f32) -> Vec<f32> {
    let sr = sample_rate.max(8_000);
    let vol = if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.8
    };

    let duration_s = match sound {
        NotificationSound::Message => 0.16,
        NotificationSound::Mention => 0.36,
        NotificationSound::JoinVoice => 0.38,
        NotificationSound::LeaveVoice => 0.33,
        NotificationSound::UserJoinCall => 0.26,
        NotificationSound::UserLeaveCall => 0.23,
        NotificationSound::StartStream => 0.31,
        NotificationSound::StopStream => 0.26,
        NotificationSound::Mute | NotificationSound::Unmute => 0.10,
        NotificationSound::Deafen | NotificationSound::Undeafen => 0.13,
    };

    let total_frames = ((duration_s * sr as f32).ceil() as usize).max(1);
    let mut buf = vec![0.0_f32; total_frames];
    if vol <= 0.0001 {
        return buf;
    }

    match sound {
        NotificationSound::Message => {
            // Soft pop: A4 -> A5 over 80ms
            mix_swept_tone(
                &mut buf,
                sr,
                Waveform::Sine,
                0.0,
                0.15,
                440.0,
                880.0,
                0.08,
                0.003,
                0.18 * vol,
            );
        }
        NotificationSound::Mention => {
            // Two-tone bell: D5 -> A5
            mix_stepped_bell(&mut buf, sr, 0.35, 0.08, 587.33, 880.0, 0.26 * vol);
        }
        NotificationSound::JoinVoice => {
            // Ascending chord: A4, C#5, E5
            mix_note_sequence(
                &mut buf,
                sr,
                Waveform::Sine,
                &[440.0, 554.37, 659.25],
                0.045,
                0.02,
                0.28,
                0.22 * vol,
            );
        }
        NotificationSound::LeaveVoice => {
            // Descending chord: E5, C#5, G4
            mix_note_sequence(
                &mut buf,
                sr,
                Waveform::Sine,
                &[659.25, 554.37, 392.0],
                0.04,
                0.02,
                0.24,
                0.21 * vol,
            );
        }
        NotificationSound::UserJoinCall => {
            // Pleasant high melodic pop/chime: B4 -> E5
            mix_note_sequence(
                &mut buf,
                sr,
                Waveform::Sine,
                &[493.88, 659.25],
                0.05,
                0.015,
                0.20,
                0.20 * vol,
            );
        }
        NotificationSound::UserLeaveCall => {
            // Pleasant descending pop: E5 -> B4
            mix_note_sequence(
                &mut buf,
                sr,
                Waveform::Sine,
                &[659.25, 493.88],
                0.045,
                0.015,
                0.18,
                0.19 * vol,
            );
        }
        NotificationSound::StartStream => {
            // Crisp ascending tech harmonic: D5 -> G5 -> B5
            mix_note_sequence(
                &mut buf,
                sr,
                Waveform::Triangle,
                &[587.33, 783.99, 987.77],
                0.04,
                0.015,
                0.22,
                0.19 * vol,
            );
        }
        NotificationSound::StopStream => {
            // Crisp descending tech tone: B5 -> G5 -> D5
            mix_note_sequence(
                &mut buf,
                sr,
                Waveform::Triangle,
                &[987.77, 783.99, 587.33],
                0.035,
                0.015,
                0.18,
                0.18 * vol,
            );
        }
        NotificationSound::Mute => {
            mix_swept_tone(
                &mut buf,
                sr,
                Waveform::Sine,
                0.0,
                0.09,
                450.0,
                260.0,
                0.08,
                0.002,
                0.22 * vol,
            );
        }
        NotificationSound::Unmute => {
            mix_swept_tone(
                &mut buf,
                sr,
                Waveform::Sine,
                0.0,
                0.09,
                320.0,
                600.0,
                0.08,
                0.002,
                0.22 * vol,
            );
        }
        NotificationSound::Deafen => {
            mix_swept_tone(
                &mut buf,
                sr,
                Waveform::Triangle,
                0.0,
                0.12,
                350.0,
                160.0,
                0.11,
                0.002,
                0.24 * vol,
            );
        }
        NotificationSound::Undeafen => {
            mix_swept_tone(
                &mut buf,
                sr,
                Waveform::Triangle,
                0.0,
                0.12,
                200.0,
                480.0,
                0.11,
                0.002,
                0.24 * vol,
            );
        }
    }

    for sample in &mut buf {
        *sample = (*sample * SOFT_CLIP_GAIN).tanh();
    }
    buf
}

struct ActiveClip {
    samples: Vec<f32>,
    cursor: usize,
}

#[derive(Default)]
struct ClipQueue {
    clips: VecDeque<ActiveClip>,
}

impl ClipQueue {
    fn push(&mut self, samples: Vec<f32>) {
        if self.clips.len() >= MAX_ACTIVE_CLIPS {
            self.clips.pop_front();
        }
        self.clips.push_back(ActiveClip { samples, cursor: 0 });
    }

    fn clear(&mut self) {
        self.clips.clear();
    }

    /// Mixes active mono clips into `mono_out`. Returns `true` if any samples were produced.
    fn mix_mono(&mut self, mono_out: &mut [f32]) -> bool {
        mono_out.fill(0.0);
        if self.clips.is_empty() {
            return false;
        }

        let mut any = false;
        for clip in &mut self.clips {
            let remaining = clip.samples.len().saturating_sub(clip.cursor);
            let take = remaining.min(mono_out.len());
            if take > 0 {
                any = true;
                for (dst, &src) in mono_out[..take]
                    .iter_mut()
                    .zip(&clip.samples[clip.cursor..clip.cursor + take])
                {
                    *dst += src;
                }
                clip.cursor += take;
            }
        }
        self.clips.retain(|c| c.cursor < c.samples.len());

        for s in mono_out.iter_mut() {
            *s = s.tanh();
        }
        any
    }
}

enum SoundCommand {
    Play {
        sound: NotificationSound,
        volume_pct: u32,
        device_id: Option<String>,
    },
    Shutdown,
}

struct OpenOutput {
    _stream: cpal::Stream,
    sample_rate: u32,
    device_id: Option<String>,
    broken: Arc<AtomicBool>,
}

/// Non-blocking, thread-safe notification sound player backed by a dedicated `cpal` worker thread.
pub struct SoundPlayer {
    tx: mpsc::Sender<SoundCommand>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for SoundPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundPlayer {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<SoundCommand>();
        let worker = std::thread::Builder::new()
            .name("zerovc-sfx".to_string())
            .spawn(move || run_sound_worker(rx))
            .ok();

        if worker.is_none() {
            tracing::warn!("[SoundPlayer] Failed to spawn dedicated sound worker thread");
        }

        Self {
            tx,
            worker: Mutex::new(worker),
        }
    }

    /// Enqueues a notification sound for immediate non-blocking playback.
    pub fn play(&self, sound: NotificationSound, volume_pct: u32, device_id: Option<String>) {
        let normalized_dev = device_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "default");
        let _ = self.tx.send(SoundCommand::Play {
            sound,
            volume_pct: volume_pct.min(100),
            device_id: normalized_dev,
        });
    }
}

impl Drop for SoundPlayer {
    fn drop(&mut self) {
        let _ = self.tx.send(SoundCommand::Shutdown);
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

fn run_sound_worker(rx: mpsc::Receiver<SoundCommand>) {
    let queue = Arc::new(Mutex::new(ClipQueue::default()));
    let has_active = Arc::new(AtomicBool::new(false));
    let mut open_out: Option<OpenOutput> = None;
    let mut last_active_at = Instant::now();
    let mut logged_open_err = false;

    loop {
        let cmd = if open_out.is_some() {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            }
        };

        if let Some(ref out) = open_out {
            if out.broken.load(Ordering::Relaxed) {
                open_out = None;
            }
        }

        if let Some(cmd) = cmd {
            match cmd {
                SoundCommand::Shutdown => break,
                SoundCommand::Play {
                    sound,
                    volume_pct,
                    device_id,
                } => {
                    if volume_pct == 0 {
                        continue;
                    }
                    let needs_reopen = match open_out {
                        None => true,
                        Some(ref out) => out.device_id != device_id,
                    };
                    if needs_reopen {
                        open_out = None;
                        if let Ok(mut q) = queue.lock() {
                            q.clear();
                        }
                        match open_output_stream(
                            device_id.as_deref(),
                            Arc::clone(&queue),
                            Arc::clone(&has_active),
                        ) {
                            Ok(out) => {
                                logged_open_err = false;
                                open_out = Some(out);
                            }
                            Err(err) => {
                                if !logged_open_err {
                                    tracing::warn!(
                                        "[SoundPlayer] Failed to open audio output for notification sounds: {err}"
                                    );
                                    logged_open_err = true;
                                }
                                continue;
                            }
                        }
                    }

                    if let Some(ref out) = open_out {
                        let vol = (volume_pct as f32 / 100.0).clamp(0.0, 1.0);
                        let samples = synthesize_sound(sound, out.sample_rate, vol);
                        if let Ok(mut q) = queue.lock() {
                            q.push(samples);
                            has_active.store(true, Ordering::Relaxed);
                            last_active_at = Instant::now();
                        }
                    }
                }
            }
        } else if open_out.is_some() {
            if has_active.load(Ordering::Relaxed) {
                last_active_at = Instant::now();
            } else if last_active_at.elapsed() >= IDLE_STREAM_TIMEOUT {
                open_out = None;
            }
        }
    }

    drop(open_out);
}

fn open_output_stream(
    device_id: Option<&str>,
    queue: Arc<Mutex<ClipQueue>>,
    has_active: Arc<AtomicBool>,
) -> Result<OpenOutput, String> {
    let host = cpal::default_host();
    match open_output_on_device(&host, device_id, Arc::clone(&queue), Arc::clone(&has_active)) {
        Ok(out) => Ok(out),
        Err(first_err) => {
            if device_id.is_some() {
                tracing::warn!(
                    "[SoundPlayer] Output device {:?} failed ({first_err}); retrying default device",
                    device_id
                );
                open_output_on_device(&host, None, queue, has_active)
            } else {
                Err(first_err)
            }
        }
    }
}

fn open_output_on_device(
    host: &cpal::Host,
    device_id: Option<&str>,
    queue: Arc<Mutex<ClipQueue>>,
    has_active: Arc<AtomicBool>,
) -> Result<OpenOutput, String> {
    let device = select_output_device(host, device_id)?;
    let supported_cfg = device
        .default_output_config()
        .map_err(|e| format!("Failed to read default output config: {e}"))?;

    let sample_rate = supported_cfg.sample_rate().0.max(8_000);
    let out_channels = supported_cfg.channels().max(1) as usize;
    let sample_format = supported_cfg.sample_format();
    let stream_config: cpal::StreamConfig = supported_cfg.into();

    let broken = Arc::new(AtomicBool::new(false));
    let err_broken = Arc::clone(&broken);
    let err_cb = move |err| {
        tracing::warn!("[SoundPlayer] cpal output stream error: {err}");
        err_broken.store(true, Ordering::Relaxed);
    };

    let mut scratch_mono = Vec::<f32>::with_capacity(2048);
    let stream = match sample_format {
        SampleFormat::F32 => {
            let q = Arc::clone(&queue);
            let active = Arc::clone(&has_active);
            device.build_output_stream(
                &stream_config,
                move |data: &mut [f32], _| {
                    write_sfx_output(data, out_channels, &q, &active, &mut scratch_mono);
                },
                err_cb,
                None,
            )
        }
        SampleFormat::I16 => {
            let q = Arc::clone(&queue);
            let active = Arc::clone(&has_active);
            device.build_output_stream(
                &stream_config,
                move |data: &mut [i16], _| {
                    write_sfx_output(data, out_channels, &q, &active, &mut scratch_mono);
                },
                err_cb,
                None,
            )
        }
        SampleFormat::U16 => {
            let q = Arc::clone(&queue);
            let active = Arc::clone(&has_active);
            device.build_output_stream(
                &stream_config,
                move |data: &mut [u16], _| {
                    write_sfx_output(data, out_channels, &q, &active, &mut scratch_mono);
                },
                err_cb,
                None,
            )
        }
        SampleFormat::I32 => {
            let q = Arc::clone(&queue);
            let active = Arc::clone(&has_active);
            device.build_output_stream(
                &stream_config,
                move |data: &mut [i32], _| {
                    write_sfx_output(data, out_channels, &q, &active, &mut scratch_mono);
                },
                err_cb,
                None,
            )
        }
        SampleFormat::F64 => {
            let q = Arc::clone(&queue);
            let active = Arc::clone(&has_active);
            device.build_output_stream(
                &stream_config,
                move |data: &mut [f64], _| {
                    write_sfx_output(data, out_channels, &q, &active, &mut scratch_mono);
                },
                err_cb,
                None,
            )
        }
        other => {
            return Err(format!("Unsupported output sample format: {other:?}"));
        }
    }
    .map_err(|e| format!("Failed to build output stream: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Failed to start output stream: {e}"))?;

    Ok(OpenOutput {
        _stream: stream,
        sample_rate,
        device_id: device_id.map(str::to_string),
        broken,
    })
}

fn write_sfx_output<T>(
    out: &mut [T],
    out_channels: usize,
    queue: &Mutex<ClipQueue>,
    has_active: &AtomicBool,
    scratch_mono: &mut Vec<f32>,
) where
    T: Sample + FromSample<f32>,
{
    let ch = out_channels.max(1);
    let num_frames = out.len() / ch;
    if num_frames == 0 {
        return;
    }

    if scratch_mono.len() < num_frames {
        scratch_mono.resize(num_frames, 0.0);
    }
    let mono_slice = &mut scratch_mono[..num_frames];

    let produced = if let Ok(mut guard) = queue.try_lock() {
        let any = guard.mix_mono(mono_slice);
        has_active.store(any || !guard.clips.is_empty(), Ordering::Relaxed);
        any
    } else {
        mono_slice.fill(0.0);
        false
    };

    if !produced {
        let zero = T::from_sample(0.0);
        for dst in out.iter_mut() {
            *dst = zero;
        }
        return;
    }

    if ch == 1 {
        for (dst, &s) in out.iter_mut().zip(mono_slice.iter()) {
            *dst = T::from_sample(s);
        }
    } else {
        for (frame, &s) in out.chunks_exact_mut(ch).zip(mono_slice.iter()) {
            let sample = T::from_sample(s);
            for dst in frame.iter_mut() {
                *dst = sample;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_SOUNDS: [NotificationSound; 12] = [
        NotificationSound::Message,
        NotificationSound::Mention,
        NotificationSound::JoinVoice,
        NotificationSound::LeaveVoice,
        NotificationSound::UserJoinCall,
        NotificationSound::UserLeaveCall,
        NotificationSound::StartStream,
        NotificationSound::StopStream,
        NotificationSound::Mute,
        NotificationSound::Unmute,
        NotificationSound::Deafen,
        NotificationSound::Undeafen,
    ];

    #[test]
    fn synthesize_all_sounds_valid_bounded_and_audible() {
        for sound in ALL_SOUNDS {
            let pcm = synthesize_sound(sound, 48_000, 0.8);
            assert!(!pcm.is_empty(), "empty buffer for {sound:?}");
            let mut max_abs = 0.0_f32;
            for &s in &pcm {
                assert!(s.is_finite(), "non-finite sample in {sound:?}");
                assert!(s.abs() <= 1.0, "out-of-range sample {s} in {sound:?}");
                max_abs = max_abs.max(s.abs());
            }
            assert!(
                max_abs > 0.05,
                "expected audible signal for {sound:?}, got max_abs={max_abs}"
            );
            // Smooth end boundary (no sudden cut click)
            assert!(
                pcm.last().copied().unwrap_or(0.0).abs() < 0.02,
                "expected smooth tail for {sound:?}"
            );
        }
    }

    #[test]
    fn synthesize_zero_volume_produces_silence() {
        for sound in ALL_SOUNDS {
            let pcm = synthesize_sound(sound, 44_100, 0.0);
            assert!(pcm.iter().all(|&s| s == 0.0));
        }
    }

    #[test]
    fn clip_queue_mixes_and_drains_cleanly() {
        let mut q = ClipQueue::default();
        q.push(vec![0.25, 0.5, 0.25]);
        q.push(vec![0.25, 0.25]);

        let mut out = [0.0_f32; 2];
        assert!(q.mix_mono(&mut out));
        assert!((out[0] - 0.5_f32.tanh()).abs() < 1e-5);
        assert!((out[1] - 0.75_f32.tanh()).abs() < 1e-5);

        let mut out2 = [0.0_f32; 2];
        assert!(q.mix_mono(&mut out2));
        assert!((out2[0] - 0.25_f32.tanh()).abs() < 1e-5);
        assert_eq!(out2[1], 0.0);

        assert!(!q.mix_mono(&mut out2));
    }

    #[test]
    fn sound_player_play_is_nonblocking_and_drops_cleanly() {
        let player = SoundPlayer::new();
        let start = Instant::now();
        player.play(NotificationSound::Message, 0, None);
        assert!(start.elapsed() < Duration::from_millis(50));
        drop(player);
    }
}
