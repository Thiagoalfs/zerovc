//! `zerovc-media`: Native Rust real-time media engine (LiveKit, WASAPI, PipeWire, WGC, X11,
//! cpal, RNNoise, camera, 60fps in-memory RGBA VideoFrameHub, Voice Notes recorder/player,
//! and game/activity process monitor). Zero Tauri/WebView dependencies.

use serde::Serialize;

pub mod audio;
pub mod media_audio_in;
pub mod media_audio_out;
pub mod media_bridge;
pub mod media_camera;
#[cfg(target_os = "linux")]
pub mod media_screen_audio_linux;
#[cfg(target_os = "windows")]
pub mod media_screen_audio_win;
#[cfg(target_os = "linux")]
pub mod media_screen_video_linux;
#[cfg(target_os = "windows")]
pub mod media_screen_video_win;
pub mod media_video_hub;
pub mod process_monitor;
#[cfg(target_os = "linux")]
mod pw_real_shims;
pub mod screenshare;
pub mod sounds;
pub mod voice_note;

pub use audio::{list_audio_sinks, set_default_audio_sink, AudioSinkInfo};
pub use media_audio_in::{
    list_input_devices, AudioDspPipeline, AudioInputConfig, AudioInputController, VadStatePayload,
};
pub use media_audio_out::{list_output_devices, AudioDeviceInfo, AudioOutputMixer};
pub use media_bridge::{
    BridgeConnectResult, BridgeDiagnosticStats, BridgeParticipant, MediaBridge,
};
pub use media_camera::{list_video_devices, rgb24_to_i420, CameraController};
pub use media_video_hub::{i420_to_rgba, RgbaFrame, VideoFrameHub};
pub use process_monitor::{
    start_background_monitor, DetectedActivity, ProcessMonitorState, StreamerSoftwareStatus,
};
pub use screenshare::{
    bgra_scale_to_i420, get_screen_sources, NativeScreenShareOptions, NativeScreenShareResult,
    ScreenSource, ScreenSourcesOptions,
};
pub use sounds::{synthesize_sound, NotificationSound, SoundPlayer};
pub use voice_note::{decode_wav, encode_wav_i16, DecodedWav, VoiceNotePlayer, VoiceNoteRecorder};

/// Unified media and process-activity event broadcast over `tokio::sync::broadcast`.
#[derive(Debug, Clone, Serialize)]
pub enum MediaEvent {
    Connected {
        room_name: String,
        local_identity: String,
    },
    ParticipantsChanged(Vec<BridgeParticipant>),
    SpeakingChanged(Vec<String>),
    DeafenedChanged(Vec<String>),
    VadState(VadStatePayload),
    TrackUpdated,
    Disconnected { reason: String },
    NativeScreenShareEvent { event: String },
    ActivityDetected(Option<DetectedActivity>),
    StreamerAppsChanged(Vec<String>),
}
