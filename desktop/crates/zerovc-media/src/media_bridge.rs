use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::{TrackPublishOptions, VideoCodec, VideoEncoding};
use livekit::prelude::*;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::AudioSourceOptions;
use livekit::webrtc::prelude::{RtcAudioSource, RtcVideoSource};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::VideoResolution;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch, Mutex};

use crate::media_audio_in::{
    list_input_devices, AudioInputConfig, AudioInputController, TARGET_SAMPLE_RATE,
};
use crate::media_audio_out::{list_output_devices, AudioDeviceInfo, AudioOutputMixer};
use crate::media_camera::{list_video_devices, CameraController};
use crate::media_video_hub::{RgbaFrame, VideoFrameHub};
use crate::screenshare::{NativeScreenShareOptions, NativeScreenShareResult};
use crate::MediaEvent;

pub const E2EE_RATCHET_SALT: &[u8] = b"LK_RATCHET_SALT_V1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeConnectResult {
    pub room_name: String,
    pub local_identity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeParticipant {
    pub identity: String,
    pub name: String,
    pub metadata: String,
    pub is_local: bool,
    pub is_speaking: bool,
    pub is_microphone_enabled: bool,
    pub is_camera_enabled: bool,
    pub is_screen_share_enabled: bool,
    pub has_screen_share_audio: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeDiagnosticStats {
    pub is_connected: bool,
    pub room_name: String,
    pub server_url: String,
    pub ping_ms: u32,
    pub ice_state: String,
    pub protocol: String,
    pub packet_loss_percent: f64,
    pub audio_bitrate_kbps: f64,
    pub video_bitrate_kbps: f64,
    pub codec: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VoiceStateMessage {
    #[serde(rename = "type")]
    msg_type: String,
    is_deafened: bool,
}

struct ActiveSession {
    room: Arc<Room>,
    server_url: String,
    local_identity: String,
    is_e2ee: bool,
    key_provider: Option<KeyProvider>,
    last_e2ee_key: Option<Vec<u8>>,
    last_e2ee_key_index: i32,
    audio_in: Option<AudioInputController>,
    audio_out: Option<AudioOutputMixer>,
    audio_source: Option<NativeAudioSource>,
    mic_pub_sid: Option<TrackSid>,
    camera: Option<CameraController>,
    camera_pub_sid: Option<TrackSid>,
    screen_stop: Option<Arc<AtomicBool>>,
    screen_video_task: Option<tokio::task::JoinHandle<()>>,
    screen_audio_task: Option<tokio::task::JoinHandle<()>>,
    screen_video_pub_sid: Option<TrackSid>,
    screen_audio_pub_sid: Option<TrackSid>,
    video_hub: Arc<VideoFrameHub>,
    event_task: Option<tokio::task::JoinHandle<()>>,
    audio_config: AudioInputConfig,
    input_device_id: Option<String>,
    output_device_id: Option<String>,
    video_device_id: Option<String>,
    is_muted: bool,
    is_deafened: bool,
    master_volume: f32,
    input_volume: f32,
    user_volumes: HashMap<String, f32>,
    stream_volumes: HashMap<String, f32>,
    watched_identities: HashSet<String>,
    deafened_identities: HashSet<String>,
    speaking_identities: HashSet<String>,
}

pub struct MediaBridge {
    inner: Arc<Mutex<Option<ActiveSession>>>,
    event_tx: broadcast::Sender<MediaEvent>,
}

impl Default for MediaBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaBridge {
    pub fn new() -> Self {
        let (event_tx, _) = broadcast::channel(256);
        Self {
            inner: Arc::new(Mutex::new(None)),
            event_tx,
        }
    }

    pub fn with_event_sender(event_tx: broadcast::Sender<MediaEvent>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(None)),
            event_tx,
        }
    }

    pub fn event_sender(&self) -> broadcast::Sender<MediaEvent> {
        self.event_tx.clone()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<MediaEvent> {
        self.event_tx.subscribe()
    }

    pub async fn video_hub(&self) -> Option<Arc<VideoFrameHub>> {
        self.inner
            .lock()
            .await
            .as_ref()
            .map(|s| Arc::clone(&s.video_hub))
    }

    pub async fn subscribe_video(
        &self,
        stream_key: &str,
    ) -> Option<watch::Receiver<Option<Arc<RgbaFrame>>>> {
        let guard = self.inner.lock().await;
        guard
            .as_ref()
            .map(|s| s.video_hub.subscribe(stream_key))
    }

    pub fn is_connected_try(&self) -> bool {
        self.inner.try_lock().map(|g| g.is_some()).unwrap_or(true)
    }

    pub async fn connect(
        &self,
        url: String,
        token: String,
        auto_enable_mic: bool,
        is_e2ee: bool,
        audio_config: AudioInputConfig,
        input_device_id: Option<String>,
        output_device_id: Option<String>,
    ) -> Result<BridgeConnectResult, String> {
        let t_total = Instant::now();

        // Detach any previous session immediately and tear it down in background so channel switches never block.
        if let Some(prev) = self.inner.lock().await.take() {
            tokio::spawn(teardown_session(prev));
        }

        let key_provider = if is_e2ee {
            Some(KeyProvider::new(build_key_provider_options()))
        } else {
            None
        };

        let out_dev_for_mixer = output_device_id.clone();
        let url_for_room = url.clone();
        let token_for_room = token.clone();
        let kp_for_room = key_provider.clone();

        // Run Room::connect and AudioOutputMixer::start concurrently
        let (room_res, audio_out_res) = tokio::join!(
            async move {
                let t_room = Instant::now();
                let mut last_err = String::new();
                for attempt in 0..2 {
                    let mut room_options = RoomOptions::default();
                    room_options.auto_subscribe = true;
                    if let Some(ref kp) = kp_for_room {
                        room_options.encryption = Some(E2eeOptions {
                            encryption_type: EncryptionType::Gcm,
                            key_provider: kp.clone(),
                        });
                    }
                    match Room::connect(&url_for_room, &token_for_room, room_options).await {
                        Ok(res) => return Ok((res, t_room.elapsed().as_millis())),
                        Err(e) => {
                            last_err = format!("LiveKit connect failed: {e}");
                            let lower = last_err.to_lowercase();
                            let is_transient = lower.contains("timed out")
                                || lower.contains("timeout")
                                || lower.contains("signal");
                            if attempt == 0 && is_transient {
                                eprintln!(
                                    "[MediaBridge] Transient connect failure ({last_err}); retrying once..."
                                );
                                tokio::time::sleep(Duration::from_millis(250)).await;
                                continue;
                            }
                            return Err(last_err);
                        }
                    }
                }
                Err(last_err)
            },
            tokio::task::spawn_blocking(move || {
                let t_out = Instant::now();
                let res = AudioOutputMixer::start(out_dev_for_mixer);
                (res, t_out.elapsed().as_millis())
            })
        );

        let ((room, mut events), room_ms) = room_res?;
        let (audio_out, out_ms) = match audio_out_res {
            Ok((Ok(mixer), ms)) => (Some(mixer), ms),
            Ok((Err(e), ms)) => {
                eprintln!("[MediaBridge] AudioOutputMixer failed to start: {e}");
                (None, ms)
            }
            Err(e) => {
                eprintln!("[MediaBridge] AudioOutputMixer task panicked: {e}");
                (None, 0)
            }
        };

        let room = Arc::new(room);
        let room_name = room.name();
        let local_identity = room.local_participant().identity().to_string();
        let video_hub = Arc::new(VideoFrameHub::new());

        let session = ActiveSession {
            room: Arc::clone(&room),
            server_url: url,
            local_identity: local_identity.clone(),
            is_e2ee,
            key_provider,
            last_e2ee_key: None,
            last_e2ee_key_index: 0,
            audio_in: None,
            audio_out,
            audio_source: None,
            mic_pub_sid: None,
            camera: None,
            camera_pub_sid: None,
            screen_stop: None,
            screen_video_task: None,
            screen_audio_task: None,
            screen_video_pub_sid: None,
            screen_audio_pub_sid: None,
            video_hub: Arc::clone(&video_hub),
            event_task: None,
            audio_config: audio_config.clone(),
            input_device_id: input_device_id.clone(),
            output_device_id,
            video_device_id: None,
            is_muted: !auto_enable_mic,
            is_deafened: false,
            master_volume: 100.0,
            input_volume: 100.0,
            user_volumes: HashMap::new(),
            stream_volumes: HashMap::new(),
            watched_identities: HashSet::new(),
            deafened_identities: HashSet::new(),
            speaking_identities: HashSet::new(),
        };

        let inner_arc = Arc::clone(&self.inner);
        let ev_tx = self.event_tx.clone();
        let room_clone = Arc::clone(&room);
        let local_id_clone = local_identity.clone();

        // Start microphone capture + publish in background so UI enters the call immediately
        if auto_enable_mic {
            let mic_inner = Arc::clone(&self.inner);
            let mic_room = Arc::clone(&room);
            let mic_ev_tx = self.event_tx.clone();
            let mic_cfg = audio_config;
            let mic_dev = input_device_id;
            tokio::spawn(async move {
                let t_mic = Instant::now();
                let src = NativeAudioSource::new(
                    mic_audio_source_options(&mic_cfg),
                    TARGET_SAMPLE_RATE,
                    1,
                    200,
                );
                let vad_tx = mic_ev_tx.clone();
                let src_for_in = src.clone();
                let cfg_for_in = mic_cfg.clone();
                let ctrl_res = tokio::task::spawn_blocking(move || {
                    AudioInputController::start(src_for_in, mic_dev, cfg_for_in, move |vad| {
                        let _ = vad_tx.send(MediaEvent::VadState(vad));
                    })
                })
                .await;
                let open_ms = t_mic.elapsed().as_millis();

                let ctrl = match ctrl_res {
                    Ok(Ok(c)) => c,
                    Ok(Err(e)) => {
                        eprintln!("[MediaBridge] AudioInputController start failed: {e}");
                        return;
                    }
                    Err(e) => {
                        eprintln!("[MediaBridge] AudioInputController task panicked: {e}");
                        return;
                    }
                };

                let still_same_and_unmuted = {
                    let guard = mic_inner.lock().await;
                    guard
                        .as_ref()
                        .map(|s| Arc::ptr_eq(&s.room, &mic_room) && !s.is_muted)
                        .unwrap_or(false)
                };
                if !still_same_and_unmuted {
                    ctrl.stop();
                    return;
                }

                let t_pub = Instant::now();
                let track = LocalAudioTrack::create_audio_track(
                    "microphone",
                    RtcAudioSource::Native(src.clone()),
                );
                let mut pub_opts = TrackPublishOptions::default();
                pub_opts.source = TrackSource::Microphone;
                match mic_room
                    .local_participant()
                    .publish_track(LocalTrack::Audio(track), pub_opts)
                    .await
                {
                    Ok(publication) => {
                        let pub_ms = t_pub.elapsed().as_millis();
                        let mut guard = mic_inner.lock().await;
                        if let Some(s) = guard.as_mut().filter(|s| Arc::ptr_eq(&s.room, &mic_room)) {
                            ctrl.set_input_volume(s.input_volume);
                            if s.is_muted {
                                ctrl.set_muted(true);
                                publication.mute();
                            }
                            s.mic_pub_sid = Some(publication.sid());
                            s.audio_in = Some(ctrl);
                            s.audio_source = Some(src);
                        } else {
                            ctrl.stop();
                            return;
                        }
                        drop(guard);
                        eprintln!(
                            "[MediaBridge][Timing] mic_ready={}ms (open={}ms, publish={}ms)",
                            t_mic.elapsed().as_millis(),
                            open_ms,
                            pub_ms
                        );
                        emit_participants_snapshot(&mic_ev_tx, &mic_inner).await;
                    }
                    Err(e) => {
                        ctrl.stop();
                        eprintln!("[MediaBridge] Failed to publish microphone track: {e}");
                    }
                }
            });
        }

        eprintln!(
            "[MediaBridge][Timing] connect total={}ms (room={}ms, audio_out={}ms)",
            t_total.elapsed().as_millis(),
            room_ms,
            out_ms
        );

        {
            let mut guard = self.inner.lock().await;
            *guard = Some(session);

            // Spawn event_task only AFTER *guard = Some(session) so early RoomEvents never drop
            let event_task = tokio::spawn(async move {
                while let Some(event) = events.recv().await {
                    match event {
                        RoomEvent::ParticipantConnected(participant) => {
                            let pid = participant.identity().to_string();
                            let should_send_deafen = {
                                let guard = inner_arc.lock().await;
                                guard
                                    .as_ref()
                                    .map(|s| s.is_deafened && !pid.starts_with("screenshare:"))
                                    .unwrap_or(false)
                            };
                            if should_send_deafen {
                                let _ = broadcast_voice_state(&room_clone, true, Some(&pid)).await;
                            }
                            emit_participants_snapshot(&ev_tx, &inner_arc).await;
                        }
                        RoomEvent::ParticipantDisconnected(participant) => {
                            let pid = participant.identity().to_string();
                            let deafened_changed = {
                                let mut guard = inner_arc.lock().await;
                                if let Some(s) = guard.as_mut() {
                                    let owner = strip_screenshare_prefix(&pid);
                                    if let Some(ref out) = s.audio_out {
                                        if pid.starts_with("screenshare:") {
                                            out.remove_screen_tracks(owner);
                                        } else {
                                            out.remove_participant(&pid);
                                        }
                                    }
                                    s.video_hub.remove_stream(&format!("{owner}:camera"));
                                    s.video_hub.remove_stream(&format!("{owner}:screen_share"));
                                    s.speaking_identities.remove(&pid);
                                    s.deafened_identities.remove(&pid)
                                } else {
                                    false
                                }
                            };
                            if deafened_changed {
                                emit_deafened_snapshot(&ev_tx, &inner_arc).await;
                            }
                            emit_participants_snapshot(&ev_tx, &inner_arc).await;
                        }
                        RoomEvent::DataReceived {
                            payload,
                            participant: Some(participant),
                            ..
                        } => {
                            if let Some(is_deaf) = parse_voice_state_payload(&payload) {
                                let pid = participant.identity().to_string();
                                {
                                    let mut guard = inner_arc.lock().await;
                                    if let Some(s) = guard.as_mut() {
                                        if is_deaf {
                                            s.deafened_identities.insert(pid);
                                        } else {
                                            s.deafened_identities.remove(&pid);
                                        }
                                    }
                                }
                                emit_deafened_snapshot(&ev_tx, &inner_arc).await;
                            }
                        }
                        RoomEvent::ActiveSpeakersChanged { speakers } => {
                            let ids: Vec<String> = speakers
                                .into_iter()
                                .filter(|p| is_participant_mic_active(p))
                                .map(|p| p.identity().to_string())
                                .collect();
                            {
                                let mut guard = inner_arc.lock().await;
                                if let Some(s) = guard.as_mut() {
                                    s.speaking_identities = ids.iter().cloned().collect();
                                }
                            }
                            let _ = ev_tx.send(MediaEvent::SpeakingChanged(ids));
                        }
                        RoomEvent::TrackPublished {
                            publication,
                            participant,
                        } => {
                            if is_self_screenshare(participant.identity().as_str(), &local_id_clone) {
                                publication.set_subscribed(false);
                            }
                            let _ = ev_tx.send(MediaEvent::TrackUpdated);
                            emit_participants_snapshot(&ev_tx, &inner_arc).await;
                        }
                        RoomEvent::TrackSubscribed {
                            track,
                            publication,
                            participant,
                        } => {
                            let raw_id = participant.identity().to_string();
                            if is_self_screenshare(&raw_id, &local_id_clone) {
                                publication.set_subscribed(false);
                                let _ = ev_tx.send(MediaEvent::TrackUpdated);
                                emit_participants_snapshot(&ev_tx, &inner_arc).await;
                                continue;
                            }
                            let owner = strip_screenshare_prefix(&raw_id).to_string();
                            let source = publication.source();

                            match track {
                                RemoteTrack::Audio(audio_track) => {
                                    let is_screen_audio = source == TrackSource::ScreenshareAudio;
                                    if is_screen_audio && owner == local_id_clone {
                                        continue;
                                    }
                                    let sid = publication.sid().to_string();
                                    let guard = inner_arc.lock().await;
                                    if let Some(s) = guard.as_ref() {
                                        if let Some(ref out) = s.audio_out {
                                            out.add_track(
                                                sid,
                                                owner,
                                                is_screen_audio,
                                                audio_track.rtc_track(),
                                            );
                                        }
                                    }
                                }
                                RemoteTrack::Video(video_track) => {
                                    let (source_key, max_fps) = match source {
                                        TrackSource::Screenshare => ("screen_share", 60),
                                        _ => ("camera", 30),
                                    };
                                    let stream_key = format!("{owner}:{source_key}");
                                    let guard = inner_arc.lock().await;
                                    if let Some(s) = guard.as_ref() {
                                        s.video_hub.attach_remote_video_track(
                                            stream_key,
                                            video_track.rtc_track(),
                                            max_fps,
                                        );
                                    }
                                }
                            }
                            let _ = ev_tx.send(MediaEvent::TrackUpdated);
                            emit_participants_snapshot(&ev_tx, &inner_arc).await;
                        }
                        RoomEvent::TrackUnsubscribed {
                            track,
                            publication,
                            participant,
                        } => {
                            let sid = publication.sid().to_string();
                            let owner = strip_screenshare_prefix(participant.identity().as_str()).to_string();
                            let source = publication.source();
                            let guard = inner_arc.lock().await;
                            if let Some(s) = guard.as_ref() {
                                match track {
                                    RemoteTrack::Audio(_) => {
                                        if let Some(ref out) = s.audio_out {
                                            out.remove_track(&sid);
                                        }
                                    }
                                    RemoteTrack::Video(_) => {
                                        let source_key = if source == TrackSource::Screenshare {
                                            "screen_share"
                                        } else {
                                            "camera"
                                        };
                                        s.video_hub.remove_stream(&format!("{owner}:{source_key}"));
                                    }
                                }
                            }
                            drop(guard);
                            let _ = ev_tx.send(MediaEvent::TrackUpdated);
                            emit_participants_snapshot(&ev_tx, &inner_arc).await;
                        }
                        RoomEvent::TrackUnmuted { .. } => {
                            {
                                let guard = inner_arc.lock().await;
                                if let Some(s) = guard.as_ref() {
                                    reattach_missing_remote_audio_tracks(s);
                                }
                            }
                            let _ = ev_tx.send(MediaEvent::TrackUpdated);
                            emit_participants_snapshot(&ev_tx, &inner_arc).await;
                        }
                        RoomEvent::TrackMuted { .. }
                        | RoomEvent::TrackUnpublished { .. }
                        | RoomEvent::LocalTrackPublished { .. }
                        | RoomEvent::LocalTrackUnpublished { .. } => {
                            let _ = ev_tx.send(MediaEvent::TrackUpdated);
                            emit_participants_snapshot(&ev_tx, &inner_arc).await;
                        }
                        RoomEvent::Reconnected => {
                            eprintln!("[MediaBridge] Room reconnected; verifying remote audio tracks");
                            {
                                let guard = inner_arc.lock().await;
                                if let Some(s) = guard.as_ref() {
                                    reattach_missing_remote_audio_tracks(s);
                                }
                            }
                            let _ = ev_tx.send(MediaEvent::TrackUpdated);
                            emit_participants_snapshot(&ev_tx, &inner_arc).await;
                        }
                        RoomEvent::E2eeStateChanged { participant, state } => {
                            eprintln!(
                                "[MediaBridge][E2EE] State changed for participant {}: {:?}",
                                participant.identity(),
                                state
                            );
                        }
                        RoomEvent::Disconnected { reason } => {
                            let _ = ev_tx.send(MediaEvent::Disconnected {
                                reason: format!("{reason:?}"),
                            });
                            break;
                        }
                        _ => {}
                    }
                }
            });

            if let Some(s) = guard.as_mut() {
                s.event_task = Some(event_task);
            }
        }

        // Attach any remote tracks already subscribed during Room::connect
        {
            let guard = self.inner.lock().await;
            if let Some(s) = guard.as_ref() {
                for (_, remote) in room.remote_participants() {
                    let raw_id = remote.identity().to_string();
                    if is_self_screenshare(&raw_id, &local_identity) {
                        for (_, pub_track) in remote.track_publications() {
                            pub_track.set_subscribed(false);
                        }
                        continue;
                    }
                    let owner = strip_screenshare_prefix(&raw_id).to_string();
                    for (sid, pub_track) in remote.track_publications() {
                        match pub_track.track() {
                            Some(RemoteTrack::Audio(audio_track)) => {
                                let is_screen_audio =
                                    pub_track.source() == TrackSource::ScreenshareAudio;
                                if is_screen_audio && owner == local_identity {
                                    continue;
                                }
                                if let Some(ref out) = s.audio_out {
                                    out.add_track(
                                        sid.to_string(),
                                        owner.clone(),
                                        is_screen_audio,
                                        audio_track.rtc_track(),
                                    );
                                }
                            }
                            Some(RemoteTrack::Video(video_track)) => {
                                let (source_key, max_fps) = match pub_track.source() {
                                    TrackSource::Screenshare => ("screen_share", 60),
                                    _ => ("camera", 30),
                                };
                                s.video_hub.attach_remote_video_track(
                                    format!("{owner}:{source_key}"),
                                    video_track.rtc_track(),
                                    max_fps,
                                );
                            }
                            None => {}
                        }
                    }
                }
            }
        }

        let _ = self.event_tx.send(MediaEvent::Connected {
            room_name: room_name.clone(),
            local_identity: local_identity.clone(),
        });
        emit_participants_snapshot(&self.event_tx, &self.inner).await;

        Ok(BridgeConnectResult {
            room_name,
            local_identity,
        })
    }

    pub async fn disconnect(&self) {
        let prev = {
            let mut guard = self.inner.lock().await;
            guard.take()
        };
        if let Some(session) = prev {
            teardown_session(session).await;
            let _ = self.event_tx.send(MediaEvent::Disconnected {
                reason: "local_disconnect".to_string(),
            });
        }
    }

    pub async fn set_muted(&self, muted: bool) -> Result<(), String> {
        let lazy_start = {
            let mut guard = self.inner.lock().await;
            let Some(session) = guard.as_mut() else {
                return Ok(());
            };
            session.is_muted = muted;

            if let Some(ref ain) = session.audio_in {
                ain.set_muted(muted);
            }

            if let Some(ref sid) = session.mic_pub_sid {
                if let Some(pub_track) =
                    session.room.local_participant().track_publications().get(sid)
                {
                    if muted {
                        pub_track.mute();
                    } else {
                        pub_track.unmute();
                    }
                }
                None
            } else if !muted {
                Some((
                    Arc::clone(&session.room),
                    session.audio_config.clone(),
                    session.input_device_id.clone(),
                ))
            } else {
                None
            }
        };

        if let Some((room, audio_config, input_device_id)) = lazy_start {
            let src = NativeAudioSource::new(
                mic_audio_source_options(&audio_config),
                TARGET_SAMPLE_RATE,
                1,
                200,
            );
            let vad_tx = self.event_tx.clone();
            let src_for_in = src.clone();
            let ctrl = tokio::task::spawn_blocking(move || {
                AudioInputController::start(src_for_in, input_device_id, audio_config, move |vad| {
                    let _ = vad_tx.send(MediaEvent::VadState(vad));
                })
            })
            .await
            .map_err(|e| format!("Audio input task panicked: {e}"))??;

            let track = LocalAudioTrack::create_audio_track(
                "microphone",
                RtcAudioSource::Native(src.clone()),
            );
            let mut pub_opts = TrackPublishOptions::default();
            pub_opts.source = TrackSource::Microphone;
            let publication = match room
                .local_participant()
                .publish_track(LocalTrack::Audio(track), pub_opts)
                .await
            {
                Ok(pub_track) => pub_track,
                Err(e) => {
                    let _ = tokio::task::spawn_blocking(move || ctrl.stop()).await;
                    return Err(format!("Failed to publish microphone: {e}"));
                }
            };

            let pub_sid = publication.sid();
            let mut stale = None;
            {
                let mut guard = self.inner.lock().await;
                if let Some(session) = guard
                    .as_mut()
                    .filter(|s| Arc::ptr_eq(&s.room, &room) && s.mic_pub_sid.is_none())
                {
                    ctrl.set_input_volume(session.input_volume);
                    if session.is_muted {
                        ctrl.set_muted(true);
                        publication.mute();
                    }
                    session.mic_pub_sid = Some(pub_sid.clone());
                    session.audio_in = Some(ctrl);
                    session.audio_source = Some(src);
                } else {
                    stale = Some(ctrl);
                }
            }
            if let Some(ctrl) = stale {
                let _ = tokio::task::spawn_blocking(move || ctrl.stop()).await;
                let _ = room.local_participant().unpublish_track(&pub_sid).await;
            }
        }

        emit_participants_snapshot(&self.event_tx, &self.inner).await;
        Ok(())
    }

    pub async fn set_deafened(&self, deafened: bool) -> Result<(), String> {
        let room_to_broadcast = {
            let mut guard = self.inner.lock().await;
            let Some(session) = guard.as_mut() else {
                return Ok(());
            };
            let changed = session.is_deafened != deafened;
            session.is_deafened = deafened;
            if let Some(ref out) = session.audio_out {
                out.set_deafened(deafened);
            }
            if changed {
                Some(Arc::clone(&session.room))
            } else {
                None
            }
        };

        if deafened {
            let _ = self.set_muted(true).await;
        }
        if let Some(room) = room_to_broadcast {
            let _ = broadcast_voice_state(&room, deafened, None).await;
        }
        Ok(())
    }

    pub async fn set_camera_enabled(
        &self,
        enabled: bool,
        device_id: Option<String>,
    ) -> Result<(), String> {
        let (room, video_hub, local_key, video_device_id, old_cam, old_sid) = {
            let mut guard = self.inner.lock().await;
            let Some(session) = guard.as_mut() else {
                return Ok(());
            };
            if let Some(dev) = device_id {
                session.video_device_id = Some(dev);
            }
            (
                Arc::clone(&session.room),
                Arc::clone(&session.video_hub),
                format!("{}:camera", session.local_identity),
                session.video_device_id.clone(),
                session.camera.take(),
                session.camera_pub_sid.take(),
            )
        };

        if let Some(cam) = old_cam {
            let _ = tokio::task::spawn_blocking(move || cam.stop()).await;
        }
        video_hub.remove_stream(&local_key);
        if let Some(sid) = old_sid {
            let _ = room.local_participant().unpublish_track(&sid).await;
        }

        if enabled {
            let video_source = NativeVideoSource::new(
                VideoResolution {
                    width: 1280,
                    height: 720,
                },
                false,
            );
            let vs_for_cam = video_source.clone();
            let hub_for_cam = Arc::clone(&video_hub);
            let key_for_cam = local_key.clone();
            let cam = tokio::task::spawn_blocking(move || {
                CameraController::start(video_device_id, vs_for_cam, hub_for_cam, key_for_cam)
            })
            .await
            .map_err(|e| format!("Camera start task panicked: {e}"))??;

            let track = LocalVideoTrack::create_video_track(
                "camera",
                RtcVideoSource::Native(video_source),
            );
            let mut pub_opts = TrackPublishOptions::default();
            pub_opts.source = TrackSource::Camera;
            let publication = match room
                .local_participant()
                .publish_track(LocalTrack::Video(track), pub_opts)
                .await
            {
                Ok(pub_track) => pub_track,
                Err(e) => {
                    let _ = tokio::task::spawn_blocking(move || cam.stop()).await;
                    video_hub.remove_stream(&local_key);
                    return Err(format!("Failed to publish camera: {e}"));
                }
            };

            let pub_sid = publication.sid();
            let mut stale = None;
            {
                let mut guard = self.inner.lock().await;
                if let Some(session) = guard
                    .as_mut()
                    .filter(|s| Arc::ptr_eq(&s.room, &room) && s.camera.is_none())
                {
                    session.camera = Some(cam);
                    session.camera_pub_sid = Some(pub_sid.clone());
                } else {
                    stale = Some(cam);
                }
            }
            if let Some(cam) = stale {
                let _ = tokio::task::spawn_blocking(move || cam.stop()).await;
                video_hub.remove_stream(&local_key);
                let _ = room.local_participant().unpublish_track(&pub_sid).await;
            }
        }

        emit_participants_snapshot(&self.event_tx, &self.inner).await;
        Ok(())
    }

    pub async fn set_user_volume(&self, identity: String, volume: f32) {
        let mut guard = self.inner.lock().await;
        if let Some(session) = guard.as_mut() {
            session.user_volumes.insert(identity.clone(), volume);
            if let Some(ref out) = session.audio_out {
                out.set_user_volume(identity, volume);
            }
        }
    }

    pub async fn set_stream_volume(&self, identity: String, volume: f32) {
        let mut guard = self.inner.lock().await;
        if let Some(session) = guard.as_mut() {
            session.stream_volumes.insert(identity.clone(), volume);
            if let Some(ref out) = session.audio_out {
                out.set_stream_volume(identity, volume);
            }
        }
    }

    pub async fn set_output_volume(&self, volume: f32) {
        let mut guard = self.inner.lock().await;
        if let Some(session) = guard.as_mut() {
            session.master_volume = volume;
            if let Some(ref out) = session.audio_out {
                out.set_master_volume(volume);
            }
        }
    }

    pub async fn set_input_volume(&self, volume: f32) {
        let mut guard = self.inner.lock().await;
        if let Some(session) = guard.as_mut() {
            session.input_volume = volume;
            if let Some(ref ain) = session.audio_in {
                ain.set_input_volume(volume);
            }
        }
    }

    pub async fn set_stream_subscribed(&self, identity: String, subscribed: bool) {
        let mut guard = self.inner.lock().await;
        if let Some(session) = guard.as_mut() {
            if subscribed {
                session.watched_identities.insert(identity);
            } else {
                session.watched_identities.remove(&identity);
            }
            if let Some(ref out) = session.audio_out {
                out.set_watched_identities(session.watched_identities.clone());
            }
        }
    }

    pub async fn update_mic_config(&self, config: AudioInputConfig) {
        let mut guard = self.inner.lock().await;
        if let Some(session) = guard.as_mut() {
            session.audio_config = config.clone();
            if let Some(ref ain) = session.audio_in {
                ain.update_config(config);
            }
        }
    }

    pub async fn set_input_device(&self, device_id: String) -> Result<(), String> {
        let dev_opt = if device_id.is_empty() || device_id == "default" {
            None
        } else {
            Some(device_id)
        };
        let (room, old_in, src_opt, audio_config) = {
            let mut guard = self.inner.lock().await;
            let Some(session) = guard.as_mut() else {
                return Ok(());
            };
            session.input_device_id = dev_opt.clone();
            (
                Arc::clone(&session.room),
                session.audio_in.take(),
                session.audio_source.clone(),
                session.audio_config.clone(),
            )
        };

        if let Some(old) = old_in {
            let _ = tokio::task::spawn_blocking(move || old.stop()).await;
        }
        if let Some(src) = src_opt {
            let vad_tx = self.event_tx.clone();
            let ctrl = tokio::task::spawn_blocking(move || {
                AudioInputController::start(src, dev_opt, audio_config, move |vad| {
                    let _ = vad_tx.send(MediaEvent::VadState(vad));
                })
            })
            .await
            .map_err(|e| format!("Audio input task panicked: {e}"))??;

            let mut stale = None;
            {
                let mut guard = self.inner.lock().await;
                if let Some(session) = guard
                    .as_mut()
                    .filter(|s| Arc::ptr_eq(&s.room, &room) && s.audio_in.is_none())
                {
                    ctrl.set_muted(session.is_muted);
                    ctrl.set_input_volume(session.input_volume);
                    session.audio_in = Some(ctrl);
                } else {
                    stale = Some(ctrl);
                }
            }
            if let Some(ctrl) = stale {
                let _ = tokio::task::spawn_blocking(move || ctrl.stop()).await;
            }
        }
        Ok(())
    }

    pub async fn set_output_device(&self, device_id: String) -> Result<(), String> {
        let dev_opt = if device_id.is_empty() || device_id == "default" {
            None
        } else {
            Some(device_id)
        };
        let (
            room,
            local_identity,
            old_out,
            is_deafened,
            master_volume,
            watched_identities,
            user_volumes,
            stream_volumes,
        ) = {
            let mut guard = self.inner.lock().await;
            let Some(session) = guard.as_mut() else {
                return Ok(());
            };
            session.output_device_id = dev_opt.clone();
            (
                Arc::clone(&session.room),
                session.local_identity.clone(),
                session.audio_out.take(),
                session.is_deafened,
                session.master_volume,
                session.watched_identities.clone(),
                session.user_volumes.clone(),
                session.stream_volumes.clone(),
            )
        };

        if let Some(old) = old_out {
            let _ = tokio::task::spawn_blocking(move || old.stop()).await;
        }
        let mixer = tokio::task::spawn_blocking(move || AudioOutputMixer::start(dev_opt))
            .await
            .map_err(|e| format!("Audio output task panicked: {e}"))??;

        mixer.set_deafened(is_deafened);
        mixer.set_master_volume(master_volume);
        mixer.set_watched_identities(watched_identities);
        for (id, vol) in &user_volumes {
            mixer.set_user_volume(id.clone(), *vol);
        }
        for (id, vol) in &stream_volumes {
            mixer.set_stream_volume(id.clone(), *vol);
        }
        for (_, remote) in room.remote_participants() {
            let raw_id = remote.identity().to_string();
            if is_self_screenshare(&raw_id, &local_identity) {
                continue;
            }
            let owner = strip_screenshare_prefix(&raw_id).to_string();
            for (sid, pub_track) in remote.track_publications() {
                if let Some(RemoteTrack::Audio(audio_track)) = pub_track.track() {
                    let is_screen_audio = pub_track.source() == TrackSource::ScreenshareAudio;
                    if is_screen_audio && owner == local_identity {
                        continue;
                    }
                    mixer.add_track(
                        sid.to_string(),
                        owner.clone(),
                        is_screen_audio,
                        audio_track.rtc_track(),
                    );
                }
            }
        }

        let mut stale = None;
        {
            let mut guard = self.inner.lock().await;
            if let Some(session) = guard
                .as_mut()
                .filter(|s| Arc::ptr_eq(&s.room, &room) && s.audio_out.is_none())
            {
                mixer.set_deafened(session.is_deafened);
                mixer.set_master_volume(session.master_volume);
                mixer.set_watched_identities(session.watched_identities.clone());
                session.audio_out = Some(mixer);
            } else {
                stale = Some(mixer);
            }
        }
        if let Some(mixer) = stale {
            let _ = tokio::task::spawn_blocking(move || mixer.stop()).await;
        }
        Ok(())
    }

    pub async fn set_video_device(&self, device_id: String) -> Result<(), String> {
        let is_cam_on = {
            let mut guard = self.inner.lock().await;
            let Some(session) = guard.as_mut() else {
                return Ok(());
            };
            session.video_device_id = if device_id.is_empty() || device_id == "default" {
                None
            } else {
                Some(device_id.clone())
            };
            session.camera.is_some()
        };
        if is_cam_on {
            self.set_camera_enabled(true, Some(device_id)).await?;
        }
        Ok(())
    }

    pub fn list_devices() -> Vec<AudioDeviceInfo> {
        let mut all = list_input_devices();
        all.extend(list_output_devices());
        all.extend(list_video_devices());
        all
    }

    pub async fn start_screen_share(
        &self,
        options: NativeScreenShareOptions,
    ) -> NativeScreenShareResult {
        let _ = self.stop_screen_share(false).await;

        let (room, video_hub, local_id) = {
            let guard = self.inner.lock().await;
            let Some(session) = guard.as_ref() else {
                return NativeScreenShareResult {
                    success: false,
                    error: Some("media-bridge-not-connected".to_string()),
                };
            };
            (
                Arc::clone(&session.room),
                Arc::clone(&session.video_hub),
                session.local_identity.clone(),
            )
        };

        let width = ((if options.width == 0 { 1280 } else { options.width }).max(320)) & !3;
        let height = ((if options.height == 0 { 720 } else { options.height }).max(180)) & !1;
        let fps = (if options.fps == 0 { 30 } else { options.fps }).clamp(5, 60);
        let bitrate = if options.bitrate == 0 {
            3_500_000
        } else {
            options.bitrate
        };
        let source_id = if options.source_id.is_empty() {
            "screen:0:0".to_string()
        } else {
            options.source_id.clone()
        };

        let stop_flag = Arc::new(AtomicBool::new(false));
        let video_source = NativeVideoSource::new(VideoResolution { width, height }, true);
        let preview_key = format!("{local_id}:screen_share");

        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
        let v_stop = Arc::clone(&stop_flag);
        let v_source = video_source.clone();
        let v_hub = Arc::clone(&video_hub);
        let v_key = preview_key.clone();
        let v_source_id = source_id.clone();
        let inner_end = Arc::clone(&self.inner);
        let ev_end = self.event_tx.clone();

        let video_task = tokio::spawn(async move {
            #[cfg(target_os = "windows")]
            let res = crate::media_screen_video_win::run_video_capture(
                v_source_id,
                width,
                height,
                fps,
                v_source,
                v_hub,
                v_key,
                Arc::clone(&v_stop),
                ready_tx,
            )
            .await;

            #[cfg(target_os = "linux")]
            let res = {
                let _ = &v_source_id;
                crate::media_screen_video_linux::run_video_capture(
                    width,
                    height,
                    fps,
                    v_source,
                    v_hub,
                    v_key,
                    Arc::clone(&v_stop),
                    ready_tx,
                )
                .await
            };

            #[cfg(not(any(target_os = "windows", target_os = "linux")))]
            let res: Result<(), String> = {
                let _ = ready_tx.send(Err("native-screenshare-unsupported-os".to_string()));
                Err("native-screenshare-unsupported-os".to_string())
            };

            let ended_naturally = !v_stop.swap(true, Ordering::Relaxed);
            if let Err(err) = res {
                if ended_naturally {
                    eprintln!("[MediaBridge][ScreenShare] Video capture ended: {err}");
                }
            }
            if ended_naturally {
                let (v_sid, a_sid, room_opt, hub_opt, lid_opt) = {
                    let mut guard = inner_end.lock().await;
                    if let Some(s) = guard.as_mut() {
                        if let Some(at) = s.screen_audio_task.take() {
                            at.abort();
                        }
                        s.screen_stop = None;
                        s.screen_video_task = None;
                        (
                            s.screen_video_pub_sid.take(),
                            s.screen_audio_pub_sid.take(),
                            Some(Arc::clone(&s.room)),
                            Some(Arc::clone(&s.video_hub)),
                            Some(s.local_identity.clone()),
                        )
                    } else {
                        (None, None, None, None, None)
                    }
                };
                if let (Some(hub), Some(lid)) = (hub_opt, lid_opt) {
                    hub.remove_stream(&format!("{lid}:screen_share"));
                }
                if let Some(r) = room_opt {
                    if let Some(sid) = v_sid {
                        let _ = r.local_participant().unpublish_track(&sid).await;
                    }
                    if let Some(sid) = a_sid {
                        let _ = r.local_participant().unpublish_track(&sid).await;
                    }
                }
                let _ = ev_end.send(MediaEvent::NativeScreenShareEvent {
                    event: "stopped".to_string(),
                });
                emit_participants_snapshot(&ev_end, &inner_end).await;
            }
        });

        match ready_rx.await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                eprintln!("[MediaBridge][ScreenShare] Failed to start video capture ({source_id}): {err}");
                stop_flag.store(true, Ordering::Relaxed);
                video_task.abort();
                return NativeScreenShareResult {
                    success: false,
                    error: Some(err),
                };
            }
            Err(_) => {
                eprintln!("[MediaBridge][ScreenShare] Video capture aborted before starting ({source_id})");
                stop_flag.store(true, Ordering::Relaxed);
                video_task.abort();
                return NativeScreenShareResult {
                    success: false,
                    error: Some("Video capture aborted before starting".to_string()),
                };
            }
        }

        let video_track =
            LocalVideoTrack::create_video_track("screen_share", RtcVideoSource::Native(video_source));
        let video_pub_opts = TrackPublishOptions {
            source: TrackSource::Screenshare,
            simulcast: false,
            video_codec: VideoCodec::H264,
            video_encoding: Some(VideoEncoding {
                max_bitrate: bitrate,
                max_framerate: fps as f64,
            }),
            ..Default::default()
        };

        let video_pub = match room
            .local_participant()
            .publish_track(LocalTrack::Video(video_track), video_pub_opts)
            .await
        {
            Ok(pub_t) => pub_t,
            Err(err) => {
                eprintln!("[MediaBridge][ScreenShare] Failed to publish screen video: {err}");
                stop_flag.store(true, Ordering::Relaxed);
                video_task.abort();
                video_hub.remove_stream(&preview_key);
                return NativeScreenShareResult {
                    success: false,
                    error: Some(format!("Failed to publish screen video: {err}")),
                };
            }
        };

        let mut audio_pub_sid: Option<TrackSid> = None;
        let mut audio_task: Option<tokio::task::JoinHandle<()>> = None;

        if options.include_audio {
            let audio_source = NativeAudioSource::new(
                AudioSourceOptions {
                    echo_cancellation: false,
                    noise_suppression: false,
                    auto_gain_control: false,
                },
                48_000,
                2,
                100,
            );
            let audio_track = LocalAudioTrack::create_audio_track(
                "screen_share_audio",
                RtcAudioSource::Native(audio_source.clone()),
            );
            let audio_pub_opts = TrackPublishOptions {
                source: TrackSource::ScreenshareAudio,
                dtx: false,
                red: false,
                ..Default::default()
            };
            match room
                .local_participant()
                .publish_track(LocalTrack::Audio(audio_track), audio_pub_opts)
                .await
            {
                Ok(pub_t) => {
                    audio_pub_sid = Some(pub_t.sid());
                    let a_stop = Arc::clone(&stop_flag);
                    let a_source_id = source_id.clone();
                    audio_task = Some(tokio::spawn(async move {
                        #[cfg(target_os = "windows")]
                        let res = crate::media_screen_audio_win::run_audio_capture(
                            a_source_id,
                            audio_source,
                            a_stop,
                        )
                        .await;
                        #[cfg(target_os = "linux")]
                        let res = {
                            let _ = a_source_id;
                            crate::media_screen_audio_linux::run_audio_capture(audio_source, a_stop)
                                .await
                        };
                        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
                        let res: Result<(), String> = Ok(());

                        if let Err(err) = res {
                            eprintln!("[MediaBridge][ScreenShare] Audio capture warning: {err}");
                        }
                    }));
                }
                Err(err) => {
                    eprintln!("[MediaBridge][ScreenShare] Failed to publish screen audio: {err}");
                }
            }
        }

        {
            let mut guard = self.inner.lock().await;
            if stop_flag.load(Ordering::Relaxed) {
                drop(guard);
                if let Some(at) = audio_task {
                    at.abort();
                }
                video_hub.remove_stream(&preview_key);
                let _ = room
                    .local_participant()
                    .unpublish_track(&video_pub.sid())
                    .await;
                if let Some(ref sid) = audio_pub_sid {
                    let _ = room.local_participant().unpublish_track(sid).await;
                }
                return NativeScreenShareResult {
                    success: false,
                    error: Some("Screen capture exited before publish completed".to_string()),
                };
            }
            if let Some(session) = guard.as_mut() {
                session.screen_stop = Some(stop_flag);
                session.screen_video_task = Some(video_task);
                session.screen_audio_task = audio_task;
                session.screen_video_pub_sid = Some(video_pub.sid());
                session.screen_audio_pub_sid = audio_pub_sid;
            }
        }

        emit_participants_snapshot(&self.event_tx, &self.inner).await;
        NativeScreenShareResult {
            success: true,
            error: None,
        }
    }

    pub async fn stop_screen_share(&self, notify: bool) -> NativeScreenShareResult {
        let (v_sid, a_sid, room_opt, hub_opt, lid_opt, v_task, a_task) = {
            let mut guard = self.inner.lock().await;
            let Some(session) = guard.as_mut() else {
                return NativeScreenShareResult {
                    success: true,
                    error: None,
                };
            };
            if let Some(stop) = session.screen_stop.take() {
                stop.store(true, Ordering::Relaxed);
            }
            (
                session.screen_video_pub_sid.take(),
                session.screen_audio_pub_sid.take(),
                Some(Arc::clone(&session.room)),
                Some(Arc::clone(&session.video_hub)),
                Some(session.local_identity.clone()),
                session.screen_video_task.take(),
                session.screen_audio_task.take(),
            )
        };

        if let Some(t) = v_task {
            let _ = tokio::time::timeout(std::time::Duration::from_millis(800), t).await;
        }
        if let Some(t) = a_task {
            let _ = tokio::time::timeout(std::time::Duration::from_millis(500), t).await;
        }
        if let (Some(hub), Some(lid)) = (hub_opt, lid_opt) {
            hub.remove_stream(&format!("{lid}:screen_share"));
        }
        if let Some(room) = room_opt {
            if let Some(sid) = v_sid {
                let _ = room.local_participant().unpublish_track(&sid).await;
            }
            if let Some(sid) = a_sid {
                let _ = room.local_participant().unpublish_track(&sid).await;
            }
        }
        if notify {
            emit_participants_snapshot(&self.event_tx, &self.inner).await;
        }
        NativeScreenShareResult {
            success: true,
            error: None,
        }
    }

    pub async fn set_e2ee_key(
        &self,
        key_base64: String,
        key_index: Option<i32>,
    ) -> Result<(), String> {
        let key_bytes = base64::engine::general_purpose::STANDARD
            .decode(key_base64.trim())
            .map_err(|e| format!("Invalid base64 E2EE key: {e}"))?;
        if key_bytes.len() != 32 {
            return Err(format!("Expected 32-byte E2EE key, got {} bytes", key_bytes.len()));
        }
        let slot = key_index.unwrap_or(0).rem_euclid(16);

        let mut guard = self.inner.lock().await;
        if let Some(session) = guard.as_mut() {
            if let Some(ref kp) = session.key_provider {
                kp.set_shared_key(key_bytes.clone(), slot);
                session.room.e2ee_manager().set_enabled(true);
            }
            if let Some(mut old) = session.last_e2ee_key.replace(key_bytes) {
                zeroize_vec(&mut old);
            }
            session.last_e2ee_key_index = slot;
        }
        Ok(())
    }

    pub async fn ratchet_e2ee_key(
        &self,
        _identity: Option<String>,
        key_index: Option<i32>,
    ) -> Result<(), String> {
        let idx = key_index.unwrap_or(0).rem_euclid(16);
        let mut guard = self.inner.lock().await;
        if let Some(session) = guard.as_mut() {
            if let Some(ref kp) = session.key_provider {
                if let Some(new_key) = kp.ratchet_shared_key(idx) {
                    if let Some(mut old) = session.last_e2ee_key.replace(new_key) {
                        zeroize_vec(&mut old);
                    }
                    session.last_e2ee_key_index = idx;
                }
            }
        }
        Ok(())
    }

    pub async fn get_diagnostic_stats(&self) -> BridgeDiagnosticStats {
        let guard = self.inner.lock().await;
        let Some(session) = guard.as_ref() else {
            return BridgeDiagnosticStats {
                is_connected: false,
                room_name: String::new(),
                server_url: String::new(),
                ping_ms: 0,
                ice_state: "disconnected".to_string(),
                protocol: "unknown".to_string(),
                packet_loss_percent: 0.0,
                audio_bitrate_kbps: 0.0,
                video_bitrate_kbps: 0.0,
                codec: "Opus 48kHz (Rust Native)".to_string(),
            };
        };

        let is_connected = session.room.connection_state() == ConnectionState::Connected;
        let ice_state = if is_connected {
            "connected"
        } else {
            "connecting"
        };
        let codec = if session.is_e2ee {
            "Opus 48kHz (Rust Native E2EE)"
        } else {
            "Opus 48kHz (Rust Native)"
        };

        BridgeDiagnosticStats {
            is_connected,
            room_name: session.room.name(),
            server_url: session.server_url.clone(),
            ping_ms: 0,
            ice_state: ice_state.to_string(),
            protocol: "udp".to_string(),
            packet_loss_percent: 0.0,
            audio_bitrate_kbps: 0.0,
            video_bitrate_kbps: 0.0,
            codec: codec.to_string(),
        }
    }
}

fn zeroize_vec(buf: &mut Vec<u8>) {
    for b in buf.iter_mut() {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
    buf.clear();
}

async fn teardown_session(mut session: ActiveSession) {
    if let Some(stop) = session.screen_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if let Some(task) = session.screen_video_task.take() {
        task.abort();
    }
    if let Some(task) = session.screen_audio_task.take() {
        task.abort();
    }
    if let Some(task) = session.event_task.take() {
        task.abort();
    }
    if let Some(cam) = session.camera.take() {
        cam.stop();
    }
    if let Some(ain) = session.audio_in.take() {
        ain.stop();
    }
    if let Some(aout) = session.audio_out.take() {
        aout.stop();
    }
    session.video_hub.stop();
    if let Some(mut key) = session.last_e2ee_key.take() {
        zeroize_vec(&mut key);
    }
    let _ = session.room.close().await;
}

fn reattach_missing_remote_audio_tracks(session: &ActiveSession) {
    let Some(ref out) = session.audio_out else {
        return;
    };
    for (_, remote) in session.room.remote_participants() {
        let raw_id = remote.identity().to_string();
        if is_self_screenshare(&raw_id, &session.local_identity) {
            continue;
        }
        let owner = strip_screenshare_prefix(&raw_id).to_string();
        for (sid, pub_track) in remote.track_publications() {
            if let Some(RemoteTrack::Audio(audio_track)) = pub_track.track() {
                let is_screen_audio = pub_track.source() == TrackSource::ScreenshareAudio;
                if is_screen_audio && owner == session.local_identity {
                    continue;
                }
                let sid_str = sid.to_string();
                if !out.has_active_track(&sid_str) {
                    eprintln!(
                        "[MediaBridge] Reattaching missing remote audio track sid={sid_str} owner={owner} (is_screen_audio={is_screen_audio})"
                    );
                    out.add_track(
                        sid_str,
                        owner.clone(),
                        is_screen_audio,
                        audio_track.rtc_track(),
                    );
                }
            }
        }
    }
}

pub fn build_key_provider_options() -> KeyProviderOptions {
    KeyProviderOptions {
        ratchet_salt: E2EE_RATCHET_SALT.to_vec(),
        ratchet_window_size: 16,
        failure_tolerance: -1,
        key_ring_size: 16,
        ..Default::default()
    }
}

pub fn is_self_screenshare(participant_identity: &str, local_identity: &str) -> bool {
    participant_identity
        .strip_prefix("screenshare:")
        .map(|owner| owner == local_identity)
        .unwrap_or(false)
}

fn strip_screenshare_prefix(identity: &str) -> &str {
    identity.strip_prefix("screenshare:").unwrap_or(identity)
}

pub fn serialize_voice_state_payload(is_deafened: bool) -> Vec<u8> {
    let msg = VoiceStateMessage {
        msg_type: "voice_state".to_string(),
        is_deafened,
    };
    serde_json::to_vec(&msg).unwrap_or_default()
}

pub fn parse_voice_state_payload(payload: &[u8]) -> Option<bool> {
    let msg: VoiceStateMessage = serde_json::from_slice(payload).ok()?;
    if msg.msg_type == "voice_state" {
        Some(msg.is_deafened)
    } else {
        None
    }
}

async fn broadcast_voice_state(
    room: &Room,
    is_deafened: bool,
    target_identity: Option<&str>,
) -> Result<(), String> {
    let payload = serialize_voice_state_payload(is_deafened);
    let destination_identities = target_identity
        .map(|id| vec![ParticipantIdentity(id.to_string())])
        .unwrap_or_default();
    room.local_participant()
        .publish_data(DataPacket {
            payload,
            reliable: true,
            topic: None,
            destination_identities,
        })
        .await
        .map_err(|e| format!("publish_data failed: {e}"))
}

fn is_participant_mic_active(p: &Participant) -> bool {
    match p {
        Participant::Local(lp) => lp
            .track_publications()
            .values()
            .any(|pub_t| pub_t.source() == TrackSource::Microphone && !pub_t.is_muted()),
        Participant::Remote(rp) => rp
            .track_publications()
            .values()
            .any(|pub_t| pub_t.source() == TrackSource::Microphone && !pub_t.is_muted()),
    }
}

async fn emit_deafened_snapshot(
    ev_tx: &broadcast::Sender<MediaEvent>,
    inner: &Arc<Mutex<Option<ActiveSession>>>,
) {
    let ids: Vec<String> = {
        let guard = inner.lock().await;
        guard
            .as_ref()
            .map(|s| s.deafened_identities.iter().cloned().collect())
            .unwrap_or_default()
    };
    let _ = ev_tx.send(MediaEvent::DeafenedChanged(ids));
}

async fn emit_participants_snapshot(
    ev_tx: &broadcast::Sender<MediaEvent>,
    inner: &Arc<Mutex<Option<ActiveSession>>>,
) {
    let list: Vec<BridgeParticipant> = {
        let guard = inner.lock().await;
        let Some(session) = guard.as_ref() else {
            return;
        };

        let mut out = Vec::new();
        let lp = session.room.local_participant();
        let local_id = lp.identity().to_string();
        let local_mic = lp
            .track_publications()
            .values()
            .any(|p| p.source() == TrackSource::Microphone && !p.is_muted());
        let local_cam = session.camera.is_some()
            || lp
                .track_publications()
                .values()
                .any(|p| p.source() == TrackSource::Camera && !p.is_muted());

        let local_screen = session.screen_video_pub_sid.is_some()
            || lp
                .track_publications()
                .values()
                .any(|p| p.source() == TrackSource::Screenshare && !p.is_muted());
        let local_screen_audio = session.screen_audio_pub_sid.is_some()
            || lp
                .track_publications()
                .values()
                .any(|p| p.source() == TrackSource::ScreenshareAudio && !p.is_muted());

        out.push(BridgeParticipant {
            identity: local_id.clone(),
            name: lp.name(),
            metadata: lp.metadata(),
            is_local: true,
            is_speaking: session.speaking_identities.contains(&local_id),
            is_microphone_enabled: local_mic,
            is_camera_enabled: local_cam,
            is_screen_share_enabled: local_screen,
            has_screen_share_audio: local_screen_audio,
        });

        for (_, rp) in session.room.remote_participants() {
            let rid = rp.identity().to_string();
            let mic = rp
                .track_publications()
                .values()
                .any(|p| p.source() == TrackSource::Microphone && !p.is_muted());
            let cam = rp
                .track_publications()
                .values()
                .any(|p| p.source() == TrackSource::Camera && !p.is_muted());
            let screen = rp
                .track_publications()
                .values()
                .any(|p| p.source() == TrackSource::Screenshare && !p.is_muted());
            let screen_audio = rp
                .track_publications()
                .values()
                .any(|p| p.source() == TrackSource::ScreenshareAudio && !p.is_muted());

            out.push(BridgeParticipant {
                identity: rid.clone(),
                name: rp.name(),
                metadata: rp.metadata(),
                is_local: false,
                is_speaking: session.speaking_identities.contains(&rid),
                is_microphone_enabled: mic,
                is_camera_enabled: cam,
                is_screen_share_enabled: screen,
                has_screen_share_audio: screen_audio,
            });
        }
        out
    };
    let _ = ev_tx.send(MediaEvent::ParticipantsChanged(list));
}

fn mic_audio_source_options(cfg: &AudioInputConfig) -> AudioSourceOptions {
    AudioSourceOptions {
        echo_cancellation: cfg.echo_cancellation,
        noise_suppression: cfg.mode == "webrtc" && cfg.noise_suppression,
        auto_gain_control: cfg.auto_gain_control,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_self_screenshare() {
        assert!(is_self_screenshare("screenshare:user-1", "user-1"));
        assert!(!is_self_screenshare("screenshare:user-2", "user-1"));
        assert!(!is_self_screenshare("user-1", "user-1"));
    }

    #[test]
    fn test_voice_state_roundtrip() {
        let bytes = serialize_voice_state_payload(true);
        assert_eq!(parse_voice_state_payload(&bytes), Some(true));
        let bytes_false = serialize_voice_state_payload(false);
        assert_eq!(parse_voice_state_payload(&bytes_false), Some(false));
        assert_eq!(parse_voice_state_payload(b"{}"), None);
    }

    #[test]
    fn test_e2ee_key_provider_options() {
        let opts = build_key_provider_options();
        assert_eq!(opts.ratchet_salt, b"LK_RATCHET_SALT_V1");
        assert_eq!(opts.ratchet_window_size, 16);
        assert_eq!(opts.failure_tolerance, -1);
        assert_eq!(opts.key_ring_size, 16);
    }

    #[test]
    fn test_mic_audio_source_options() {
        let mut cfg = AudioInputConfig::default();
        let opts = mic_audio_source_options(&cfg);
        assert!(opts.echo_cancellation);
        assert!(opts.auto_gain_control);
        assert!(!opts.noise_suppression);

        cfg.mode = "webrtc".to_string();
        let webrtc_opts = mic_audio_source_options(&cfg);
        assert!(webrtc_opts.noise_suppression);
        assert!(webrtc_opts.echo_cancellation);
        assert!(webrtc_opts.auto_gain_control);

        cfg.echo_cancellation = false;
        cfg.auto_gain_control = false;
        cfg.noise_suppression = false;
        let disabled = mic_audio_source_options(&cfg);
        assert!(!disabled.echo_cancellation);
        assert!(!disabled.auto_gain_control);
        assert!(!disabled.noise_suppression);
    }
}
