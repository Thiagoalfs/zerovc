use crate::media_audio_in::{
    push_interleaved_to_mono, select_input_device, LinearResampler, TARGET_SAMPLE_RATE,
};
use crate::media_audio_out::select_output_device;
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

/// Maximum voice note length: 5 minutes @ 48kHz mono.
pub const MAX_VOICE_NOTE_SECS: usize = 5 * 60;
pub const MAX_VOICE_NOTE_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * MAX_VOICE_NOTE_SECS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedWav {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

/// Encode signed 16-bit PCM samples into a standard RIFF/WAVE byte buffer.
pub fn encode_wav_i16(samples: &[i16], sample_rate: u32, channels: u16) -> Vec<u8> {
    let ch = channels.max(1);
    let rate = sample_rate.max(1);
    let data_bytes = (samples.len() * 2) as u32;
    let byte_rate = rate.saturating_mul(ch as u32).saturating_mul(2);
    let block_align = ch.saturating_mul(2);

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32.saturating_add(data_bytes)).to_le_bytes());
    out.extend_from_slice(b"WAVE");

    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&ch.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());

    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Decode a RIFF/WAVE byte buffer (16-bit PCM or 32-bit IEEE float) into `DecodedWav`.
pub fn decode_wav(bytes: &[u8]) -> Result<DecodedWav, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Invalid WAV header".to_string());
    }

    let mut pos = 12usize;
    let mut fmt_info: Option<(u16, u16, u32, u16)> = None;
    let mut data_slice: Option<&[u8]> = None;

    while pos.saturating_add(8) <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let payload_start = pos.saturating_add(8);
        let payload_end = payload_start.saturating_add(chunk_size).min(bytes.len());
        let payload = &bytes[payload_start..payload_end];

        if chunk_id == b"fmt " {
            if payload.len() < 16 {
                return Err("Truncated WAV fmt chunk".to_string());
            }
            let audio_format = u16::from_le_bytes([payload[0], payload[1]]);
            let channels = u16::from_le_bytes([payload[2], payload[3]]);
            let sample_rate = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
            let bits_per_sample = u16::from_le_bytes([payload[14], payload[15]]);
            fmt_info = Some((audio_format, channels, sample_rate, bits_per_sample));
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
            break;
        }

        // RIFF chunks are word-aligned (padded to even size)
        pos = payload_start
            .saturating_add(chunk_size)
            .saturating_add(chunk_size & 1);
    }

    let (audio_format, channels, sample_rate, bits_per_sample) =
        fmt_info.ok_or_else(|| "WAV missing fmt chunk".to_string())?;
    if channels == 0 || channels > 8 {
        return Err(format!("Unsupported WAV channel count: {channels}"));
    }
    if !(4_000..=192_000).contains(&sample_rate) {
        return Err(format!("Unsupported WAV sample rate: {sample_rate}"));
    }
    let raw_data = data_slice.ok_or_else(|| "WAV missing data chunk".to_string())?;

    let bytes_per_sample = match (audio_format, bits_per_sample) {
        (1, 16) => 2usize,
        (3, 32) => 4usize,
        _ => {
            return Err(format!(
                "Unsupported WAV format={audio_format}, bits={bits_per_sample}"
            ))
        }
    };
    let frame_bytes = (channels as usize).saturating_mul(bytes_per_sample);
    let frame_count = raw_data.len() / frame_bytes;
    if frame_count > MAX_VOICE_NOTE_SAMPLES {
        return Err("WAV exceeds maximum 5-minute voice note duration".to_string());
    }

    let samples = match (audio_format, bits_per_sample) {
        (1, 16) => raw_data
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect(),
        (3, 32) => raw_data
            .chunks_exact(4)
            .map(|c| {
                let f = f32::from_le_bytes([c[0], c[1], c[2], c[3]]).clamp(-1.0, 1.0);
                (f * 32767.0) as i16
            })
            .collect(),
        _ => unreachable!(),
    };

    Ok(DecodedWav {
        sample_rate,
        channels,
        samples,
    })
}

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt().clamp(0.0, 1.0)
}

/// Captures mono 48kHz PCM microphone audio into an in-memory WAV buffer (max 5 minutes),
/// exposing lock-free live RMS peak levels.
pub struct VoiceNoteRecorder {
    stop_flag: Arc<AtomicBool>,
    is_recording: Arc<AtomicBool>,
    peak_bits: Arc<AtomicU32>,
    sample_count: Arc<AtomicU64>,
    samples: Arc<Mutex<Vec<i16>>>,
    worker_thread: Mutex<Option<JoinHandle<()>>>,
}

impl VoiceNoteRecorder {
    pub fn start(device_id: Option<String>) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = select_input_device(&host, device_id.as_deref())?;
        let supported_cfg = device
            .default_input_config()
            .map_err(|e| format!("Failed to read default input config: {e}"))?;

        let src_rate = supported_cfg.sample_rate().0;
        let src_channels = supported_cfg.channels().max(1) as usize;
        let sample_format = supported_cfg.sample_format();
        let stream_config: cpal::StreamConfig = supported_cfg.into();

        let stop_flag = Arc::new(AtomicBool::new(false));
        let is_recording = Arc::new(AtomicBool::new(true));
        let peak_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let sample_count = Arc::new(AtomicU64::new(0));
        let samples = Arc::new(Mutex::new(Vec::with_capacity(TARGET_SAMPLE_RATE as usize * 10)));

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let (audio_tx, audio_rx) = mpsc::sync_channel::<Vec<f32>>(64);

        let w_stop = Arc::clone(&stop_flag);
        let w_rec = Arc::clone(&is_recording);
        let w_peak = Arc::clone(&peak_bits);
        let w_count = Arc::clone(&sample_count);
        let w_samples = Arc::clone(&samples);

        let worker_thread = std::thread::Builder::new()
            .name("zerovc-voice-note-rec".to_string())
            .spawn(move || {
                let err_cb = |err| {
                    eprintln!("[VoiceNoteRecorder] cpal stream error: {err}");
                };
                let stream_res = match sample_format {
                    SampleFormat::F32 => {
                        let tx = audio_tx.clone();
                        device.build_input_stream(
                            &stream_config,
                            move |data: &[f32], _| push_interleaved_to_mono(data, src_channels, &tx),
                            err_cb,
                            None,
                        )
                    }
                    SampleFormat::I16 => {
                        let tx = audio_tx.clone();
                        device.build_input_stream(
                            &stream_config,
                            move |data: &[i16], _| push_interleaved_to_mono(data, src_channels, &tx),
                            err_cb,
                            None,
                        )
                    }
                    SampleFormat::U16 => {
                        let tx = audio_tx.clone();
                        device.build_input_stream(
                            &stream_config,
                            move |data: &[u16], _| push_interleaved_to_mono(data, src_channels, &tx),
                            err_cb,
                            None,
                        )
                    }
                    other => {
                        let _ = ready_tx.send(Err(format!(
                            "Unsupported input sample format: {other:?}"
                        )));
                        return;
                    }
                };

                let stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("Failed to build input stream: {e}")));
                        return;
                    }
                };
                if let Err(e) = stream.play() {
                    let _ = ready_tx.send(Err(format!("Failed to start input stream: {e}")));
                    return;
                }
                let _ = ready_tx.send(Ok(()));

                let mut resampler = LinearResampler::new(src_rate, TARGET_SAMPLE_RATE);
                let mut resampled = Vec::<f32>::with_capacity(2048);

                while !w_stop.load(Ordering::Relaxed) {
                    match audio_rx.recv_timeout(std::time::Duration::from_millis(25)) {
                        Ok(mono) => {
                            let rms = compute_rms(&mono);
                            w_peak.store(rms.to_bits(), Ordering::Relaxed);

                            resampled.clear();
                            resampler.process(&mono, &mut resampled);

                            if let Ok(mut buf) = w_samples.lock() {
                                let remaining = MAX_VOICE_NOTE_SAMPLES.saturating_sub(buf.len());
                                if remaining == 0 {
                                    w_stop.store(true, Ordering::Relaxed);
                                    break;
                                }
                                let take = resampled.len().min(remaining);
                                buf.extend(
                                    resampled[..take]
                                        .iter()
                                        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16),
                                );
                                w_count.store(buf.len() as u64, Ordering::Relaxed);
                                if buf.len() >= MAX_VOICE_NOTE_SAMPLES {
                                    w_stop.store(true, Ordering::Relaxed);
                                    break;
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }

                w_rec.store(false, Ordering::Relaxed);
                w_peak.store(0.0_f32.to_bits(), Ordering::Relaxed);
                drop(stream);
            })
            .map_err(|e| format!("Failed to spawn voice note recorder thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop_flag,
                is_recording,
                peak_bits,
                sample_count,
                samples,
                worker_thread: Mutex::new(Some(worker_thread)),
            }),
            Ok(Err(e)) => {
                stop_flag.store(true, Ordering::Relaxed);
                is_recording.store(false, Ordering::Relaxed);
                let _ = worker_thread.join();
                Err(e)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::Relaxed);
                is_recording.store(false, Ordering::Relaxed);
                let _ = worker_thread.join();
                Err("Voice note recorder exited before initialization".to_string())
            }
        }
    }

    pub fn peak_level(&self) -> f32 {
        f32::from_bits(self.peak_bits.load(Ordering::Relaxed))
    }

    pub fn is_recording(&self) -> bool {
        self.is_recording.load(Ordering::Relaxed)
    }

    pub fn elapsed_ms(&self) -> u64 {
        (self.sample_count.load(Ordering::Relaxed) * 1000) / TARGET_SAMPLE_RATE as u64
    }

    pub fn stop(&self) -> Vec<u8> {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.is_recording.store(false, Ordering::Relaxed);
        if let Ok(mut guard) = self.worker_thread.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
        let pcm = self.samples.lock().map(|g| g.clone()).unwrap_or_default();
        encode_wav_i16(&pcm, TARGET_SAMPLE_RATE, 1)
    }
}

impl Drop for VoiceNoteRecorder {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.worker_thread.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

/// Native `cpal` WAV playback player supporting play / pause / stop and progress tracking.
pub struct VoiceNotePlayer {
    stop_flag: Arc<AtomicBool>,
    is_playing: Arc<AtomicBool>,
    cursor_frame: Arc<AtomicUsize>,
    gain_bits: Arc<AtomicU32>,
    total_frames: usize,
    output_sample_rate: u32,
    worker_thread: Mutex<Option<JoinHandle<()>>>,
}

fn prepare_playback_mono(wav: &DecodedWav, out_rate: u32) -> Result<Vec<f32>, String> {
    if !(4_000..=192_000).contains(&wav.sample_rate) || wav.channels == 0 || wav.channels > 8 {
        return Err("Invalid WAV stream parameters".to_string());
    }
    let mono_f32: Vec<f32> = if wav.channels == 1 {
        wav.samples.iter().map(|&s| s.to_sample::<f32>()).collect()
    } else {
        let ch = wav.channels as usize;
        wav.samples
            .chunks_exact(ch)
            .map(|frame| {
                let sum: f32 = frame.iter().map(|&s| s.to_sample::<f32>()).sum();
                sum / ch as f32
            })
            .collect()
    };

    let expected_len = ((mono_f32.len() as u128).saturating_mul(out_rate.max(1) as u128))
        / (wav.sample_rate as u128);
    if expected_len > MAX_VOICE_NOTE_SAMPLES as u128 {
        return Err("Resampled WAV exceeds maximum 5-minute voice note duration".to_string());
    }

    let mut resampler = LinearResampler::new(wav.sample_rate, out_rate);
    let mut playback_mono = Vec::with_capacity((expected_len as usize).saturating_add(16));
    resampler.process(&mono_f32, &mut playback_mono);
    if playback_mono.len() > MAX_VOICE_NOTE_SAMPLES {
        return Err("Resampled WAV exceeds maximum 5-minute voice note duration".to_string());
    }
    Ok(playback_mono)
}

impl VoiceNotePlayer {
    pub fn load_and_play(wav_bytes: &[u8], device_id: Option<String>) -> Result<Self, String> {
        let wav = decode_wav(wav_bytes)?;
        let host = cpal::default_host();
        let device = select_output_device(&host, device_id.as_deref())?;
        let supported_cfg = device
            .default_output_config()
            .map_err(|e| format!("Failed to read default output config: {e}"))?;

        let out_rate = supported_cfg.sample_rate().0;
        let out_channels = supported_cfg.channels().max(1) as usize;
        let sample_format = supported_cfg.sample_format();
        let stream_config: cpal::StreamConfig = supported_cfg.into();

        let playback_mono = prepare_playback_mono(&wav, out_rate)?;
        let total_frames = playback_mono.len();
        let samples = Arc::new(playback_mono);

        let stop_flag = Arc::new(AtomicBool::new(false));
        let is_playing = Arc::new(AtomicBool::new(true));
        let cursor_frame = Arc::new(AtomicUsize::new(0));
        let gain_bits = Arc::new(AtomicU32::new(1.0_f32.to_bits()));

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let t_stop = Arc::clone(&stop_flag);
        let t_play = Arc::clone(&is_playing);
        let t_cursor = Arc::clone(&cursor_frame);
        let t_gain = Arc::clone(&gain_bits);
        let t_samples = Arc::clone(&samples);

        let worker_thread = std::thread::Builder::new()
            .name("zerovc-voice-note-play".to_string())
            .spawn(move || {
                let err_cb = |err| {
                    eprintln!("[VoiceNotePlayer] cpal stream error: {err}");
                };

                let stream_res = match sample_format {
                    SampleFormat::F32 => {
                        let p = Arc::clone(&t_play);
                        let c = Arc::clone(&t_cursor);
                        let g = Arc::clone(&t_gain);
                        let s = Arc::clone(&t_samples);
                        device.build_output_stream(
                            &stream_config,
                            move |data: &mut [f32], _| {
                                write_playback(data, out_channels, &s, &c, &p, &g)
                            },
                            err_cb,
                            None,
                        )
                    }
                    SampleFormat::I16 => {
                        let p = Arc::clone(&t_play);
                        let c = Arc::clone(&t_cursor);
                        let g = Arc::clone(&t_gain);
                        let s = Arc::clone(&t_samples);
                        device.build_output_stream(
                            &stream_config,
                            move |data: &mut [i16], _| {
                                write_playback(data, out_channels, &s, &c, &p, &g)
                            },
                            err_cb,
                            None,
                        )
                    }
                    SampleFormat::U16 => {
                        let p = Arc::clone(&t_play);
                        let c = Arc::clone(&t_cursor);
                        let g = Arc::clone(&t_gain);
                        let s = Arc::clone(&t_samples);
                        device.build_output_stream(
                            &stream_config,
                            move |data: &mut [u16], _| {
                                write_playback(data, out_channels, &s, &c, &p, &g)
                            },
                            err_cb,
                            None,
                        )
                    }
                    other => {
                        let _ = ready_tx.send(Err(format!(
                            "Unsupported output sample format: {other:?}"
                        )));
                        return;
                    }
                };

                let stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("Failed to build output stream: {e}")));
                        return;
                    }
                };
                if let Err(e) = stream.play() {
                    let _ = ready_tx.send(Err(format!("Failed to start output stream: {e}")));
                    return;
                }
                let _ = ready_tx.send(Ok(()));

                while !t_stop.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
                drop(stream);
            })
            .map_err(|e| format!("Failed to spawn voice note player thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop_flag,
                is_playing,
                cursor_frame,
                gain_bits,
                total_frames,
                output_sample_rate: out_rate,
                worker_thread: Mutex::new(Some(worker_thread)),
            }),
            Ok(Err(e)) => {
                stop_flag.store(true, Ordering::Relaxed);
                is_playing.store(false, Ordering::Relaxed);
                let _ = worker_thread.join();
                Err(e)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::Relaxed);
                is_playing.store(false, Ordering::Relaxed);
                let _ = worker_thread.join();
                Err("Voice note player exited before initialization".to_string())
            }
        }
    }

    pub fn play(&self) {
        if self.cursor_frame.load(Ordering::Relaxed) >= self.total_frames {
            self.cursor_frame.store(0, Ordering::Relaxed);
        }
        self.is_playing.store(true, Ordering::Relaxed);
    }

    pub fn pause(&self) {
        self.is_playing.store(false, Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.is_playing.store(false, Ordering::Relaxed);
        self.cursor_frame.store(0, Ordering::Relaxed);
    }

    pub fn seek(&self, progress: f32) {
        let clamped = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target = ((self.total_frames as f32) * clamped) as usize;
        self.cursor_frame
            .store(target.min(self.total_frames), Ordering::Relaxed);
    }

    pub fn set_volume(&self, volume: f32) {
        let clamped = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.gain_bits.store(clamped.to_bits(), Ordering::Relaxed);
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::Relaxed)
    }

    pub fn progress(&self) -> f32 {
        if self.total_frames == 0 {
            return 0.0;
        }
        (self.cursor_frame.load(Ordering::Relaxed) as f32 / self.total_frames as f32).clamp(0.0, 1.0)
    }

    pub fn duration_ms(&self) -> u64 {
        (self.total_frames as u64 * 1000) / self.output_sample_rate.max(1) as u64
    }

    pub fn position_ms(&self) -> u64 {
        (self.cursor_frame.load(Ordering::Relaxed) as u64 * 1000)
            / self.output_sample_rate.max(1) as u64
    }
}

impl Drop for VoiceNotePlayer {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.worker_thread.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

fn write_playback<T>(
    out: &mut [T],
    out_channels: usize,
    samples: &[f32],
    cursor_frame: &AtomicUsize,
    is_playing: &AtomicBool,
    gain_bits: &AtomicU32,
) where
    T: Sample + FromSample<f32>,
{
    let ch = out_channels.max(1);
    if !is_playing.load(Ordering::Relaxed) || samples.is_empty() {
        for dst in out.iter_mut() {
            *dst = T::from_sample(0.0);
        }
        return;
    }

    let gain = f32::from_bits(gain_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
    let mut pos = cursor_frame.load(Ordering::Relaxed);
    for frame in out.chunks_exact_mut(ch) {
        let sample = if pos < samples.len() {
            let s = samples[pos] * gain;
            pos += 1;
            s
        } else {
            is_playing.store(false, Ordering::Relaxed);
            0.0
        };
        let encoded = T::from_sample(sample);
        for dst in frame {
            *dst = encoded;
        }
    }
    cursor_frame.store(pos.min(samples.len()), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_encode_and_decode_roundtrip_pcm16() {
        let samples = vec![0i16, 16384, -16384, 32767, -32768, 42];
        let wav = encode_wav_i16(&samples, 48_000, 1);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + samples.len() * 2);

        let decoded = decode_wav(&wav).expect("valid WAV");
        assert_eq!(decoded.sample_rate, 48_000);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.samples, samples);
    }

    #[test]
    fn wav_decode_handles_extra_chunks_and_rejects_invalid_headers() {
        // Insert a JUNK chunk before data
        let samples = vec![1000i16, -1000i16];
        let mut custom = Vec::new();
        custom.extend_from_slice(b"RIFF");
        custom.extend_from_slice(&0u32.to_le_bytes()); // ignored by chunk walker
        custom.extend_from_slice(b"WAVE");
        custom.extend_from_slice(b"JUNK");
        custom.extend_from_slice(&3u32.to_le_bytes()); // odd length -> padded to 4
        custom.extend_from_slice(&[1, 2, 3, 0]);
        custom.extend_from_slice(b"fmt ");
        custom.extend_from_slice(&16u32.to_le_bytes());
        custom.extend_from_slice(&1u16.to_le_bytes());
        custom.extend_from_slice(&2u16.to_le_bytes());
        custom.extend_from_slice(&44_100u32.to_le_bytes());
        custom.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        custom.extend_from_slice(&4u16.to_le_bytes());
        custom.extend_from_slice(&16u16.to_le_bytes());
        custom.extend_from_slice(b"data");
        custom.extend_from_slice(&4u32.to_le_bytes());
        for &s in &samples {
            custom.extend_from_slice(&s.to_le_bytes());
        }

        let decoded = decode_wav(&custom).expect("WAV with JUNK chunk");
        assert_eq!(decoded.sample_rate, 44_100);
        assert_eq!(decoded.channels, 2);
        assert_eq!(decoded.samples, samples);

        assert!(decode_wav(b"NOT_A_WAV").is_err());
        assert!(decode_wav(b"RIFF\x00\x00\x00\x00WAVE").is_err());
    }

    #[test]
    fn rms_and_five_minute_cap_constants_are_accurate() {
        assert_eq!(MAX_VOICE_NOTE_SAMPLES, 48_000 * 300);
        assert_eq!(compute_rms(&[]), 0.0);
        assert!((compute_rms(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn crafted_sample_rate_1_and_invalid_channel_wavs_are_rejected() {
        let crafted_rate_1 = encode_wav_i16(&[0i16; 100], 1, 1);
        assert!(decode_wav(&crafted_rate_1).is_err());

        let crafted_struct = DecodedWav {
            sample_rate: 1,
            channels: 1,
            samples: vec![0i16; 1000],
        };
        assert!(prepare_playback_mono(&crafted_struct, 48_000).is_err());

        let too_many_channels = encode_wav_i16(&[0i16; 18], 48_000, 9);
        assert!(decode_wav(&too_many_channels).is_err());
    }
}
