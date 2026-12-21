use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gpui::{ClipboardItem, Context};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use zerovc_core::api::{ApiError, FriendsListResponse, KeyRequestPayload, LoginOutcome, DEFAULT_SERVER_URL};
use zerovc_core::events::CoreEvent;
use zerovc_core::state::{CoreEngine, CoreSnapshot};
use zerovc_core::types::{
    ChannelType, FavoriteGif, LinkPreview, Message, RegisteredGame, User, UserSettings,
};
use zerovc_core::updater::{self, AvailableUpdate, UpdateProgress};
use zerovc_media::{AudioInputConfig, DetectedActivity, MediaBridge, MediaEvent};
use zeroize::Zeroizing;

use crate::modals::context_menu::{ContextMenuAction, ContextMenuEntry, ContextMenuState};
use crate::theme::ThemePalette;
use crate::tray::{TrayController, TrayVoiceState};

pub const STREAMER_SETTINGS_KEY: &str = "zerovc_streamer_mode_settings";
pub const PTT_ENABLED_KEY: &str = "zerovc_ptt_enabled";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamerModeConfig {
    pub enabled: bool,
    pub auto_detect: bool,
    pub censor_usernames: bool,
    pub hide_personal_data: bool,
    pub hide_invite_links: bool,
    pub disable_sounds: bool,
    pub disable_notifications: bool,
}

impl StreamerModeConfig {
    pub fn from_value(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) {
            cfg.enabled = b;
        }
        if let Some(b) = v.get("autoDetect").and_then(Value::as_bool) {
            cfg.auto_detect = b;
        }
        if let Some(b) = v.get("censorUsernames").and_then(Value::as_bool) {
            cfg.censor_usernames = b;
        }
        if let Some(b) = v.get("hidePersonalData").and_then(Value::as_bool) {
            cfg.hide_personal_data = b;
        }
        if let Some(b) = v.get("hideInviteLinks").and_then(Value::as_bool) {
            cfg.hide_invite_links = b;
        }
        if let Some(b) = v.get("disableSounds").and_then(Value::as_bool) {
            cfg.disable_sounds = b;
        }
        if let Some(b) = v.get("disableNotifications").and_then(Value::as_bool) {
            cfg.disable_notifications = b;
        }
        cfg
    }

    pub fn to_value(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "autoDetect": self.auto_detect,
            "censorUsernames": self.censor_usernames,
            "hidePersonalData": self.hide_personal_data,
            "hideInviteLinks": self.hide_invite_links,
            "disableSounds": self.disable_sounds,
            "disableNotifications": self.disable_notifications,
        })
    }
}

impl Default for StreamerModeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_detect: true,
            censor_usernames: true,
            hide_personal_data: true,
            hide_invite_links: true,
            disable_sounds: true,
            disable_notifications: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ServerHealthState {
    #[default]
    Idle,
    Checking,
    Online {
        normalized_url: String,
        version: Option<String>,
    },
    Offline(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthStep {
    #[default]
    Login,
    TwoFactor,
    Register,
    VerifyEmail,
    ForgotPasswordEmail,
    ForgotPasswordCode,
    ForgotPasswordNewPassword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveView {
    Home,
    GuildChannel {
        guild_id: String,
        channel_id: String,
    },
    Dm {
        room_id: String,
    },
    DmGroup {
        group_id: String,
    },
    VoiceStage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveModal {
    ScreenShare,
    Settings,
    ServerSettings,
    UserProfile(User),
    UserProfileFocus(User),
    RecoveryKey,
    CreateServer,
    CreateChannel,
    Invite,
    ImageLightbox(String),
    VideoFullscreen(gpui::Entity<crate::views::chat::VideoPlayerView>),
    ChannelSettings(String),
    CreateDMGroup,
    EditDMGroup(String),
    GlobalConfirm {
        title: String,
        message: String,
        confirm_label: String,
        destructive: bool,
        action: ContextMenuAction,
    },
    GlobalAlert {
        title: String,
        message: String,
        ok_label: String,
    },
}

#[derive(Debug, Clone)]
pub struct InboxMention {
    pub header: String,
    pub author_name: String,
    pub author_avatar_url: Option<String>,
    pub content: String,
    pub timestamp: String,
    pub created_at: String,
    pub target: ActiveView,
}

enum BridgeSignal {
    BaseUrl(String),
    Snapshot {
        snap: CoreSnapshot,
        clear_friends_override: bool,
    },
    Media(MediaEvent),
    BlockedUsers(Vec<User>),
    RefreshFriendsRequested,
    PlaySound(zerovc_media::NotificationSound),
    DesktopNotification {
        title: String,
        body: String,
    },
    SessionRestoreFinished {
        error: Option<String>,
    },
}

pub struct AppBridge {
    pub core: Arc<CoreEngine>,
    pub media: Arc<MediaBridge>,
    pub sound_player: zerovc_media::SoundPlayer,
    active_screen_sharers: HashSet<String>,
    pub rt: tokio::runtime::Handle,
    pub base_url: String,
    pub server_url: String,
    pub server_health: ServerHealthState,
    server_health_seq: u64,
    signal_tx: mpsc::UnboundedSender<BridgeSignal>,
    pub snapshot: CoreSnapshot,
    pub speaking_user_ids: Vec<String>,
    pub active_view: ActiveView,
    pub nav_history: Vec<ActiveView>,
    pub nav_index: usize,
    nav_applying_history: bool,
    pub search_toggle_seq: u64,
    pub inbox_open: bool,
    pub active_modal: Option<ActiveModal>,
    pub modal_anchor: Option<(f32, f32)>,
    pub update_available: Option<AvailableUpdate>,
    pub is_updating: bool,
    pub update_progress: Option<UpdateProgress>,
    pub update_error: Option<String>,
    pub update_status: Option<String>,
    pub is_loading_auth: bool,
    pub is_restoring_session: bool,
    pub restore_session_error: Option<String>,
    pub auth_step: AuthStep,
    pub auth_error: Option<String>,
    pub auth_notice: Option<String>,
    pub pending_twofa_challenge: Option<String>,
    pub pending_email: Option<String>,
    pub pending_reset_code: Option<String>,
    pub voice_error: Option<String>,
    pub selected_guild_id: Option<String>,
    pub streamer_apps: Vec<String>,
    pub streamer_dismissed: bool,
    pub streamer_cfg: StreamerModeConfig,
    pub ptt_enabled: bool,
    pub ptt_active: bool,
    pub detected_activity: Option<DetectedActivity>,
    pub game_icon_cache: HashMap<String, Option<String>>,
    game_icon_inflight: HashSet<String>,
    last_synced_activity_sig: Option<(String, Option<String>)>,
    pub blocked_users: Vec<User>,
    pub friend_action_error: Option<String>,
    pub friend_action_status: Option<String>,
    pub modal_error: Option<String>,
    pub invite_code_preview: Option<String>,
    pub voice_camera_on: bool,
    pub has_camera: bool,
    pub voice_connecting: bool,
    pub voice_connecting_channel_id: Option<String>,
    pub voice_fullscreen: bool,
    pub voice_joined_at: Option<std::time::Instant>,
    pub active_dm_call_room_id: Option<String>,
    pub pending_volume_popover: Option<(String, (f32, f32))>,
    pub context_menu: Option<ContextMenuState>,
    pub show_member_list: bool,
    pub link_previews: HashMap<String, Option<LinkPreview>>,
    link_preview_inflight: HashSet<String>,
    pub user_profile_cache:
        HashMap<(String, Option<String>), (zerovc_core::api::UserProfileResponse, std::time::Instant)>,
    pub key_request_feedback: HashMap<String, String>,
    pub favorite_gifs: Vec<FavoriteGif>,
    pub pending_reply_message_id: Option<String>,
    pub pending_composer_insert: Option<String>,
    pub pending_edit_message_id: Option<String>,
    friends_override: Option<FriendsListResponse>,
    games_override: Option<Vec<RegisteredGame>>,
    voice_join_seq: Arc<AtomicU64>,
    tray: Option<TrayController>,
    last_tray_voice_state: Option<TrayVoiceState>,
}

impl AppBridge {
    pub fn new(
        core: Arc<CoreEngine>,
        media: Arc<MediaBridge>,
        rt: tokio::runtime::Handle,
        has_saved_token: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<BridgeSignal>();

        // Subscribe to CoreEngine and MediaBridge events inside Tokio runtime.
        let core_for_events = Arc::clone(&core);
        let media_for_events = Arc::clone(&media);
        let tx_core = tx.clone();
        let tx_media = tx.clone();

        rt.spawn(async move {
            // Subscribe BEFORE reading initial snapshot so startup hydration events are never missed.
            let mut core_rx = core_for_events.subscribe();
            let base = core_for_events.server_url().await;
            if tx_core.send(BridgeSignal::BaseUrl(base)).is_err() {
                return;
            }
            let initial = core_for_events.snapshot().await;
            if tx_core
                .send(BridgeSignal::Snapshot {
                    snap: initial,
                    clear_friends_override: false,
                })
                .is_err()
            {
                return;
            }

            loop {
                match core_rx.recv().await {
                    Ok(ev) => {
                        let is_hydrated = matches!(ev, CoreEvent::Hydrated);
                        let is_friend_updated = matches!(ev, CoreEvent::FriendUpdated);
                        let snap = core_for_events.snapshot().await;
                        let sound_to_play = sound_for_core_event(&ev, &snap);
                        let desktop_notif = desktop_notification_for_core_event(&ev, &snap);
                        if tx_core
                            .send(BridgeSignal::Snapshot {
                                snap,
                                clear_friends_override: is_hydrated,
                            })
                            .is_err()
                        {
                            break;
                        }
                        if let Some(snd) = sound_to_play {
                            let _ = tx_core.send(BridgeSignal::PlaySound(snd));
                        }
                        if let Some((title, body)) = desktop_notif {
                            let _ = tx_core.send(BridgeSignal::DesktopNotification { title, body });
                        }
                        // Only trigger friend refresh on FriendUpdated (never on Hydrated) to avoid loops.
                        if is_friend_updated
                            && tx_core.send(BridgeSignal::RefreshFriendsRequested).is_err()
                        {
                            break;
                        }
                        if is_hydrated {
                            let blocks = core_for_events
                                .api()
                                .list_blocks()
                                .await
                                .unwrap_or_default();
                            if tx_core.send(BridgeSignal::BlockedUsers(blocks)).is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let snap = core_for_events.snapshot().await;
                        if tx_core
                            .send(BridgeSignal::Snapshot {
                                snap,
                                clear_friends_override: false,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        rt.spawn(async move {
            let mut media_rx = media_for_events.subscribe_events();
            loop {
                match media_rx.recv().await {
                    Ok(ev) => {
                        if tx_media.send(BridgeSignal::Media(ev)).is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        if has_saved_token {
            let core_for_restore = Arc::clone(&core);
            let tx_restore = tx.clone();
            rt.spawn(async move {
                let error = match core_for_restore.hydrate().await {
                    Ok(()) => None,
                    Err(err) => {
                        tracing::warn!("Failed to restore session on startup: {err}");
                        if matches!(err, zerovc_core::api::ApiError::Http { status: 401, .. }) {
                            if let Err(vault_err) = core_for_restore.vault().set_token(None).await {
                                tracing::warn!("Failed to clear stale auth token: {vault_err}");
                            }
                            None
                        } else {
                            Some(err.to_string())
                        }
                    }
                };
                let _ = tx_restore.send(BridgeSignal::SessionRestoreFinished { error });
            });
        }

        cx.spawn(async move |this, cx| {
            while let Some(signal) = rx.recv().await {
                let should_refresh_friends = matches!(signal, BridgeSignal::RefreshFriendsRequested);
                if this
                    .update(cx, |bridge, cx| {
                        match signal {
                            BridgeSignal::BaseUrl(url) => {
                                if !url.trim().is_empty() {
                                    bridge.base_url = url.clone();
                                    bridge.server_url = url;
                                }
                            }
                            BridgeSignal::Snapshot {
                                snap,
                                clear_friends_override,
                            } => {
                                if clear_friends_override {
                                    bridge.friends_override = None;
                                }
                                if snap.current_user.is_some() {
                                    bridge.is_restoring_session = false;
                                    bridge.restore_session_error = None;
                                }
                                bridge.apply_snapshot(snap);
                                if let Some(det) = bridge.detected_activity.clone() {
                                    bridge.handle_detected_activity(Some(det), cx);
                                }
                            }
                            BridgeSignal::Media(ev) => {
                                bridge.apply_media_event(ev, cx);
                            }
                            BridgeSignal::BlockedUsers(users) => {
                                bridge.blocked_users = users;
                            }
                            BridgeSignal::RefreshFriendsRequested => {}
                            BridgeSignal::PlaySound(sound) => {
                                bridge.play_sound(sound);
                            }
                            BridgeSignal::DesktopNotification { title, body } => {
                                bridge.maybe_send_desktop_notification(&title, &body);
                            }
                            BridgeSignal::SessionRestoreFinished { error } => {
                                bridge.is_restoring_session = false;
                                bridge.restore_session_error = error;
                            }
                        }
                        if should_refresh_friends {
                            bridge.refresh_friends(cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let streamer_cfg = core
            .store()
            .get_setting(STREAMER_SETTINGS_KEY)
            .ok()
            .flatten()
            .map(|v| StreamerModeConfig::from_value(&v))
            .unwrap_or_default();
        let ptt_enabled = core
            .store()
            .get_setting(PTT_ENABLED_KEY)
            .ok()
            .flatten()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let initial_server_url = core
            .store()
            .get_server_url()
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_SERVER_URL.to_string());

        let bridge = Self {
            core,
            media,
            sound_player: zerovc_media::SoundPlayer::new(),
            active_screen_sharers: HashSet::new(),
            rt,
            base_url: initial_server_url.clone(),
            server_url: initial_server_url,
            server_health: ServerHealthState::Idle,
            server_health_seq: 0,
            signal_tx: tx,
            snapshot: CoreSnapshot::default(),
            speaking_user_ids: Vec::new(),
            active_view: ActiveView::Home,
            nav_history: vec![ActiveView::Home],
            nav_index: 0,
            nav_applying_history: false,
            search_toggle_seq: 0,
            inbox_open: false,
            active_modal: None,
            modal_anchor: None,
            update_available: None,
            is_updating: false,
            update_progress: None,
            update_error: None,
            update_status: None,
            is_loading_auth: false,
            is_restoring_session: has_saved_token,
            restore_session_error: None,
            auth_step: AuthStep::Login,
            auth_error: None,
            auth_notice: None,
            pending_twofa_challenge: None,
            pending_email: None,
            pending_reset_code: None,
            voice_error: None,
            selected_guild_id: None,
            streamer_apps: Vec::new(),
            streamer_dismissed: false,
            streamer_cfg,
            ptt_enabled,
            ptt_active: false,
            detected_activity: None,
            game_icon_cache: HashMap::new(),
            game_icon_inflight: HashSet::new(),
            last_synced_activity_sig: None,
            blocked_users: Vec::new(),
            friend_action_error: None,
            friend_action_status: None,
            modal_error: None,
            invite_code_preview: None,
            voice_camera_on: false,
            has_camera: false,
            voice_connecting: false,
            voice_connecting_channel_id: None,
            voice_fullscreen: false,
            voice_joined_at: None,
            active_dm_call_room_id: None,
            pending_volume_popover: None,
            context_menu: None,
            show_member_list: true,
            link_previews: HashMap::new(),
            link_preview_inflight: HashSet::new(),
            user_profile_cache: HashMap::new(),
            key_request_feedback: HashMap::new(),
            favorite_gifs: Vec::new(),
            pending_reply_message_id: None,
            pending_composer_insert: None,
            pending_edit_message_id: None,
            friends_override: None,
            games_override: None,
            voice_join_seq: Arc::new(AtomicU64::new(0)),
            tray: None,
            last_tray_voice_state: None,
        };
        bridge.refresh_has_camera(cx);
        bridge
    }

    pub fn set_tray(&mut self, tray: TrayController) {
        self.tray = Some(tray);
        self.last_tray_voice_state = None;
        self.sync_tray_voice_state();
    }

    fn compute_tray_voice_state(&self) -> TrayVoiceState {
        if !self.is_voice_connected() {
            return TrayVoiceState::Idle;
        }
        if self.snapshot.voice_deafened {
            TrayVoiceState::Deafened
        } else if self.snapshot.voice_muted {
            TrayVoiceState::Muted
        } else if self
            .snapshot
            .current_user
            .as_ref()
            .is_some_and(|u| self.speaking_user_ids.iter().any(|id| id == &u.id))
        {
            TrayVoiceState::Speaking
        } else {
            TrayVoiceState::InCall
        }
    }

    pub fn sync_tray_voice_state(&mut self) {
        let Some(ref tray) = self.tray else {
            return;
        };
        let next = self.compute_tray_voice_state();
        if self.last_tray_voice_state == Some(next) {
            return;
        }
        self.last_tray_voice_state = Some(next);
        tray.set_voice_state(next);
    }

    pub fn set_active_dm_call_room_id(
        &mut self,
        room_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.active_dm_call_room_id = room_id;
        self.sync_tray_voice_state();
        cx.notify();
    }

    fn apply_snapshot(&mut self, mut snap: CoreSnapshot) {
        if snap.current_user.is_none() {
            self.active_view = ActiveView::Home;
            self.nav_history = vec![ActiveView::Home];
            self.nav_index = 0;
            self.nav_applying_history = false;
            self.inbox_open = false;
            self.selected_guild_id = None;
            self.speaking_user_ids.clear();
            self.blocked_users.clear();
            self.voice_error = None;
            self.voice_connecting = false;
            self.voice_connecting_channel_id = None;
            self.voice_fullscreen = false;
            self.voice_joined_at = None;
            self.active_dm_call_room_id = None;
            self.context_menu = None;
            self.friends_override = None;
            self.user_profile_cache.clear();
        } else if let Some(ref f) = self.friends_override {
            snap.friends = f.friends.clone();
            snap.pending_friends = f.pending.clone();
            snap.incoming_friends = f.incoming.clone();
        }
        if let Some(ref games) = self.games_override {
            snap.registered_games = games.clone();
        }
        // Keep selected_guild_id valid if current guild was deleted.
        if let Some(ref gid) = self.selected_guild_id {
            if !snap.guilds.iter().any(|g| &g.id == gid) {
                self.selected_guild_id = None;
                if matches!(self.active_view, ActiveView::GuildChannel { .. }) {
                    self.active_view = ActiveView::Home;
                }
            }
        }
        self.snapshot = snap;
        if !self.voice_connecting
            && self.snapshot.active_voice_channel_id.is_none()
            && self.active_dm_call_room_id.is_none()
        {
            self.voice_joined_at = None;
        }
        crate::theme::set_active_palette(self.palette());
        self.sync_tray_voice_state();
    }

    pub fn voice_connection_status(&self) -> VoiceConnectionStatus {
        if self.voice_connecting {
            VoiceConnectionStatus::Connecting
        } else if self.snapshot.active_voice_channel_id.is_some()
            || self.active_dm_call_room_id.is_some()
        {
            VoiceConnectionStatus::Connected
        } else {
            VoiceConnectionStatus::Disconnected
        }
    }

    pub fn is_voice_connecting(&self) -> bool {
        self.voice_connecting
    }

    pub fn is_voice_connected(&self) -> bool {
        self.voice_connection_status() == VoiceConnectionStatus::Connected
    }

    pub fn voice_target_channel_id(&self) -> Option<&str> {
        if self.voice_connecting {
            self.voice_connecting_channel_id
                .as_deref()
                .or(self.snapshot.active_voice_channel_id.as_deref())
        } else {
            self.snapshot.active_voice_channel_id.as_deref()
        }
    }

    pub fn palette(&self) -> ThemePalette {
        let p = ThemePalette::from_settings(
            &self.snapshot.settings.theme,
            &self.snapshot.settings.accent_color,
            self.snapshot.settings.high_contrast,
        );
        crate::theme::set_active_palette(p);
        p
    }

    pub fn set_available_update(
        &mut self,
        update: Option<AvailableUpdate>,
        cx: &mut Context<Self>,
    ) {
        self.update_available = update;
        if self.update_available.is_some() {
            self.update_error = None;
            self.update_status = None;
        }
        cx.notify();
    }

    pub fn check_for_updates_manual(&mut self, cx: &mut Context<Self>) {
        if self.is_updating {
            return;
        }
        self.update_error = None;
        self.update_status = Some("Verificando atualizações...".to_string());
        cx.notify();

        let task = self
            .rt
            .spawn(async { updater::check_for_update(env!("CARGO_PKG_VERSION")).await });
        let rt = self.rt.clone();

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(Some(update))) => {
                        bridge.update_status = None;
                        bridge.set_available_update(Some(update), cx);
                    }
                    Ok(Ok(None)) => {
                        bridge.update_error = None;
                        let msg = "ZeroVC já está atualizado.".to_string();
                        bridge.update_status = Some(msg.clone());
                        cx.notify();

                        let sleep_task = rt.spawn(async {
                            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                        });
                        cx.spawn(async move |this_inner, cx| {
                            let _ = sleep_task.await;
                            let _ = this_inner.update(cx, |b, cx| {
                                if b.update_status.as_deref() == Some(msg.as_str()) {
                                    b.update_status = None;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    Ok(Err(err)) => {
                        bridge.update_status = None;
                        bridge.update_error = Some(err.to_string());
                        cx.notify();
                    }
                    Err(join_err) => {
                        bridge.update_status = None;
                        bridge.update_error = Some(format!("Falha ao verificar: {join_err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn apply_available_update(&mut self, cx: &mut Context<Self>) {
        if self.is_updating {
            return;
        }
        let Some(update) = self.update_available.clone() else {
            return;
        };

        self.is_updating = true;
        self.update_error = None;
        self.update_status = None;
        self.update_progress = Some(UpdateProgress {
            percent: 0.0,
            transferred: 0,
            total: 0,
            installing: false,
        });
        cx.notify();

        let (prog_tx, mut prog_rx) = mpsc::unbounded_channel::<UpdateProgress>();
        let mut last_pct: i32 = -1;
        let mut last_installing = false;
        let task = self.rt.spawn(async move {
            updater::download_and_apply_update(&update, move |progress| {
                let pct = progress.percent.round() as i32;
                if pct != last_pct || progress.installing != last_installing {
                    last_pct = pct;
                    last_installing = progress.installing;
                    let _ = prog_tx.send(progress);
                }
            })
            .await
        });

        cx.spawn(async move |this, cx| {
            while let Some(progress) = prog_rx.recv().await {
                if this
                    .update(cx, |bridge, cx| {
                        bridge.update_progress = Some(progress);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }

            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_updating = false;
                bridge.update_progress = None;
                match res {
                    Ok(Ok(())) => {
                        bridge.update_available = None;
                        bridge.update_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.update_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.update_error = Some(format!("Falha na atualização: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_media_event(&mut self, ev: MediaEvent, cx: &mut Context<Self>) {
        match ev {
            MediaEvent::SpeakingChanged(ids) => {
                self.speaking_user_ids = ids;
                self.sync_tray_voice_state();
            }
            MediaEvent::ParticipantsChanged(list) => {
                if let Some(local) = list.iter().find(|p| p.is_local) {
                    self.voice_camera_on = local.is_camera_enabled;
                }
                let next_sharers: HashSet<String> = list
                    .iter()
                    .filter(|p| p.is_screen_share_enabled)
                    .map(|p| p.identity.clone())
                    .collect();
                let started = next_sharers
                    .iter()
                    .any(|id| !self.active_screen_sharers.contains(id));
                let stopped = self
                    .active_screen_sharers
                    .iter()
                    .any(|id| !next_sharers.contains(id));
                self.active_screen_sharers = next_sharers;
                if started {
                    self.play_sound(zerovc_media::NotificationSound::StartStream);
                } else if stopped {
                    self.play_sound(zerovc_media::NotificationSound::StopStream);
                }
            }
            MediaEvent::ActivityDetected(activity) => {
                self.handle_detected_activity(activity, cx);
            }
            MediaEvent::StreamerAppsChanged(apps) => {
                if apps.is_empty() {
                    self.streamer_dismissed = false;
                }
                self.streamer_apps = apps;
            }
            MediaEvent::Disconnected { .. } => {
                self.speaking_user_ids.clear();
                self.active_screen_sharers.clear();
                self.voice_camera_on = false;
                self.sync_tray_voice_state();
            }
            _ => {}
        }
    }

    pub fn play_sound(&self, sound: zerovc_media::NotificationSound) {
        use zerovc_media::NotificationSound;
        let s = &self.snapshot.settings;
        if !s.sounds_enabled || s.sound_volume == 0 {
            return;
        }
        // Suppress notification sounds while in DND or Streamer Mode (with mute sounds enabled)
        let is_dnd = self
            .snapshot
            .current_user
            .as_ref()
            .is_some_and(|u| u.status == zerovc_core::types::UserStatus::Dnd);
        let is_msg_sound = matches!(sound, NotificationSound::Message | NotificationSound::Mention);
        if is_msg_sound && is_dnd {
            return;
        }
        if self.is_streamer_mode() && self.streamer_cfg.disable_sounds {
            return;
        }

        let category_enabled = match sound {
            NotificationSound::Message | NotificationSound::Mention => s.sound_message_events,
            NotificationSound::JoinVoice | NotificationSound::LeaveVoice => s.sound_channel_events,
            NotificationSound::UserJoinCall | NotificationSound::UserLeaveCall => {
                s.sound_user_join_leave
            }
            NotificationSound::StartStream | NotificationSound::StopStream => s.sound_stream_events,
            NotificationSound::Mute
            | NotificationSound::Unmute
            | NotificationSound::Deafen
            | NotificationSound::Undeafen => s.sound_mute_events,
        };
        if !category_enabled {
            return;
        }

        let raw_dev = s.audio_output_device_id.trim();
        let device_id = if raw_dev.is_empty() || raw_dev.eq_ignore_ascii_case("default") {
            None
        } else {
            Some(raw_dev.to_string())
        };
        self.sound_player.play(sound, s.sound_volume, device_id);
    }

    pub fn maybe_send_desktop_notification(&self, title: &str, body: &str) {
        if !self.snapshot.settings.notifications_desktop {
            return;
        }
        let is_dnd = self
            .snapshot
            .current_user
            .as_ref()
            .is_some_and(|u| u.status == zerovc_core::types::UserStatus::Dnd);
        if is_dnd {
            return;
        }
        if self.is_streamer_mode() && self.streamer_cfg.disable_notifications {
            return;
        }
        crate::notifications::send_desktop_notification(title, body);
    }

    pub fn ensure_game_icon_resolved(&mut self, game_name: &str, cx: &mut Context<Self>) {
        let trimmed = game_name.trim();
        if trimmed.is_empty() || self.snapshot.current_user.is_none() {
            return;
        }
        let key = trimmed.to_ascii_lowercase();
        if self.game_icon_cache.contains_key(&key) || !self.game_icon_inflight.insert(key.clone()) {
            return;
        }
        let core = Arc::clone(&self.core);
        let rt = self.rt.clone();
        let name_owned = trimmed.to_string();
        let key_done = key;
        let task = rt.spawn(async move { core.api().resolve_game_icon(&name_owned).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.game_icon_inflight.remove(&key_done);
                if let Ok(Ok(g)) = res {
                    let resolved_icon = g
                        .icon_url
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    bridge
                        .game_icon_cache
                        .insert(key_done.clone(), resolved_icon.clone());
                    if let Some(ref mut cur) = bridge.detected_activity {
                        if cur.name.trim().to_ascii_lowercase() == key_done {
                            if resolved_icon.is_some() {
                                cur.icon_url = resolved_icon;
                            }
                            let cur_clone = cur.clone();
                            bridge.sync_detected_activity_to_profile(&cur_clone, cx);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn handle_detected_activity(
        &mut self,
        activity: Option<DetectedActivity>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut det) = activity else {
            self.detected_activity = None;
            if self.last_synced_activity_sig.take().is_some() {
                self.push_custom_activity_to_profile(None, cx);
            }
            return;
        };

        let key = det.name.trim().to_ascii_lowercase();
        if det.icon_url.as_deref().map(str::trim).unwrap_or("").is_empty() {
            if let Some(cached) = self.game_icon_cache.get(&key) {
                det.icon_url = cached.clone();
            }
        }

        let needs_lookup = det.icon_url.as_deref().map(str::trim).unwrap_or("").is_empty()
            && !self.game_icon_cache.contains_key(&key)
            && self.snapshot.current_user.is_some();

        self.detected_activity = Some(det.clone());

        if needs_lookup {
            self.ensure_game_icon_resolved(&det.name, cx);
        } else {
            self.sync_detected_activity_to_profile(&det, cx);
        }
    }

    fn sync_detected_activity_to_profile(
        &mut self,
        det: &DetectedActivity,
        cx: &mut Context<Self>,
    ) {
        let Some(me) = self.snapshot.current_user.as_ref() else {
            return;
        };
        if me.auto_detect_activity == Some(false) {
            return;
        }
        let sig = (det.name.clone(), det.icon_url.clone());
        if self.last_synced_activity_sig.as_ref() == Some(&sig) {
            return;
        }
        self.last_synced_activity_sig = Some(sig);

        let activity_type = match det.activity_type.as_str() {
            "listening" => zerovc_core::types::ActivityType::Listening,
            "watching" => zerovc_core::types::ActivityType::Watching,
            "streaming" => zerovc_core::types::ActivityType::Streaming,
            "competing" => zerovc_core::types::ActivityType::Competing,
            "custom" => zerovc_core::types::ActivityType::Custom,
            _ => zerovc_core::types::ActivityType::Playing,
        };
        let act = zerovc_core::types::CustomActivity {
            activity_type,
            name: det.name.clone(),
            details: det.details.clone(),
            state: None,
            emoji: None,
            icon_url: det.icon_url.clone(),
            start_time: Some(det.start_time as i64),
        };
        self.push_custom_activity_to_profile(Some(act), cx);
    }

    fn push_custom_activity_to_profile(
        &mut self,
        activity: Option<zerovc_core::types::CustomActivity>,
        cx: &mut Context<Self>,
    ) {
        let Some(me) = self.snapshot.current_user.as_mut() else {
            return;
        };
        me.custom_activity = activity.clone();
        let core = Arc::clone(&self.core);
        let rt = self.rt.clone();
        let req = zerovc_core::api::UpdateProfileRequest {
            custom_activity: Some(activity),
            ..Default::default()
        };
        let task = rt.spawn(async move { core.api().update_profile(&req).await });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(_)) = task.await {
                let _ = this.update(cx, |bridge, cx| bridge.refresh_snapshot(cx));
            }
        })
        .detach();
    }

    pub fn is_streamer_mode(&self) -> bool {
        self.streamer_cfg.enabled
            || (self.streamer_cfg.auto_detect
                && !self.streamer_apps.is_empty()
                && !self.streamer_dismissed)
    }

    pub fn set_streamer_cfg(&mut self, cfg: StreamerModeConfig, cx: &mut Context<Self>) {
        self.streamer_cfg = cfg;
        cx.notify();
    }

    pub fn set_registered_games(&mut self, games: Vec<RegisteredGame>, cx: &mut Context<Self>) {
        self.games_override = Some(games.clone());
        self.snapshot.registered_games = games;
        cx.notify();
    }

    pub fn dismiss_streamer_mode(&mut self, cx: &mut Context<Self>) {
        self.streamer_dismissed = true;
        if self.streamer_cfg.enabled {
            self.streamer_cfg.enabled = false;
            let val = self.streamer_cfg.to_value();
            let core = Arc::clone(&self.core);
            self.rt.spawn(async move {
                let _ = core.store().set_setting(STREAMER_SETTINGS_KEY, &val);
            });
        }
        cx.notify();
    }

    pub fn is_user_speaking(&self, user_id: &str) -> bool {
        self.speaking_user_ids.iter().any(|id| id == user_id)
    }

    pub fn active_guild(&self) -> Option<&zerovc_core::types::Guild> {
        let gid = match &self.active_view {
            ActiveView::GuildChannel { guild_id, .. } => Some(guild_id.as_str()),
            _ => self.selected_guild_id.as_deref(),
        }?;
        self.snapshot.guilds.iter().find(|g| g.id == gid)
    }

    pub fn set_active_view(&mut self, view: ActiveView, cx: &mut Context<Self>) {
        if !self.nav_applying_history && self.active_view != view {
            self.nav_history.truncate(self.nav_index + 1);
            self.nav_history.push(view.clone());
            const MAX_NAV_HISTORY: usize = 50;
            if self.nav_history.len() > MAX_NAV_HISTORY {
                let overflow = self.nav_history.len() - MAX_NAV_HISTORY;
                self.nav_history.drain(0..overflow);
            }
            self.nav_index = self.nav_history.len() - 1;
        }
        self.inbox_open = false;
        if let ActiveView::GuildChannel { ref guild_id, .. } = view {
            self.selected_guild_id = Some(guild_id.clone());
        } else if matches!(
            view,
            ActiveView::Home | ActiveView::Dm { .. } | ActiveView::DmGroup { .. }
        ) {
            self.selected_guild_id = None;
        }
        self.active_view = view;
        cx.notify();
    }

    pub fn can_nav_back(&self) -> bool {
        self.nav_index > 0
    }

    pub fn can_nav_forward(&self) -> bool {
        self.nav_index + 1 < self.nav_history.len()
    }

    pub fn nav_back(&mut self, cx: &mut Context<Self>) {
        if !self.can_nav_back() {
            return;
        }
        self.nav_index -= 1;
        let target = self.nav_history[self.nav_index].clone();
        self.nav_applying_history = true;
        self.set_active_view(target, cx);
        self.nav_applying_history = false;
    }

    pub fn nav_forward(&mut self, cx: &mut Context<Self>) {
        if !self.can_nav_forward() {
            return;
        }
        self.nav_index += 1;
        let target = self.nav_history[self.nav_index].clone();
        self.nav_applying_history = true;
        self.set_active_view(target, cx);
        self.nav_applying_history = false;
    }

    pub fn trigger_chat_search(&mut self, cx: &mut Context<Self>) {
        self.inbox_open = false;
        self.search_toggle_seq = self.search_toggle_seq.wrapping_add(1);
        cx.notify();
    }

    pub fn toggle_inbox(&mut self, cx: &mut Context<Self>) {
        self.inbox_open = !self.inbox_open;
        cx.notify();
    }

    pub fn close_inbox(&mut self, cx: &mut Context<Self>) {
        if self.inbox_open {
            self.inbox_open = false;
            cx.notify();
        }
    }

    pub fn open_help_modal(&mut self, cx: &mut Context<Self>) {
        self.inbox_open = false;
        let message = format!(
            "ZeroVC Desktop v{}\nServidor conectado: {}\n\nAtalhos úteis:\n• Ctrl+A / Ctrl+C / Ctrl+X / Ctrl+V — Selecionar, copiar, recortar e colar\n• Enter — Enviar mensagem\n• Shift+Enter — Quebra de linha\n• Tab — Avançar foco entre controles\n• Esc — Fechar modais e menus",
            env!("CARGO_PKG_VERSION"),
            self.server_url,
        );
        self.open_modal(
            ActiveModal::GlobalAlert {
                title: "Ajuda do ZeroVC".to_string(),
                message,
                ok_label: "Entendi".to_string(),
            },
            cx,
        );
    }

    pub fn collect_recent_mentions(&self, limit: usize) -> Vec<InboxMention> {
        let Some(ref user) = self.snapshot.current_user else {
            return Vec::new();
        };
        let uname_needle = format!("@{}", user.username.to_lowercase());
        let needles = [uname_needle.as_str(), "@everyone", "@here"];

        let matches_mention = |content: &str| -> bool {
            let lower = content.to_lowercase();
            needles.iter().any(|needle| {
                let mut start = 0;
                while let Some(rel) = lower[start..].find(needle) {
                    let pos = start + rel;
                    let after = pos + needle.len();
                    let next_char = lower[after..].chars().next();
                    let is_boundary = match next_char {
                        None => true,
                        Some(ch) => !ch.is_alphanumeric() && ch != '_',
                    };
                    if is_boundary {
                        return true;
                    }
                    start = after;
                }
                false
            })
        };

        let truncate_content = |raw: &str| -> String {
            let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            let max_chars = 140;
            if collapsed.chars().count() > max_chars {
                let prefix: String = collapsed.chars().take(max_chars).collect();
                format!("{prefix}…")
            } else {
                collapsed
            }
        };

        let mut channel_meta: HashMap<&str, (&str, &str, &str)> = HashMap::new();
        for guild in &self.snapshot.guilds {
            for ch in &guild.channels {
                channel_meta.insert(
                    ch.id.as_str(),
                    (guild.id.as_str(), guild.name.as_str(), ch.name.as_str()),
                );
            }
        }

        let mut mentions: Vec<InboxMention> = Vec::new();

        for (channel_id, msgs) in &self.snapshot.messages_by_channel {
            let Some(&(guild_id, guild_name, ch_name)) = channel_meta.get(channel_id.as_str()) else {
                continue;
            };
            for msg in msgs {
                if !matches_mention(&msg.content) {
                    continue;
                }
                let author_name = msg
                    .author
                    .display_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&msg.author.username)
                    .to_string();
                let author_avatar_url = msg
                    .author
                    .avatar_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .map(|u| crate::theme::resolve_media_url(&self.base_url, u));
                mentions.push(InboxMention {
                    header: format!("{guild_name} - #{ch_name}"),
                    author_name,
                    author_avatar_url,
                    content: truncate_content(&msg.content),
                    timestamp: crate::views::chat::time::format_timestamp(&msg.created_at),
                    created_at: msg.created_at.clone(),
                    target: ActiveView::GuildChannel {
                        guild_id: guild_id.to_string(),
                        channel_id: channel_id.clone(),
                    },
                });
            }
        }

        for (room_id, msgs) in &self.snapshot.dm_messages_by_room {
            let dm_header = self
                .snapshot
                .dm_rooms
                .iter()
                .find(|r| &r.id == room_id)
                .map(|r| {
                    let name = r
                        .recipient
                        .display_name
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&r.recipient.username);
                    format!("DM - @{name}")
                })
                .unwrap_or_else(|| "DM".to_string());
            for msg in msgs {
                if !matches_mention(&msg.content) {
                    continue;
                }
                let author_name = msg
                    .author
                    .display_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&msg.author.username)
                    .to_string();
                let author_avatar_url = msg
                    .author
                    .avatar_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .map(|u| crate::theme::resolve_media_url(&self.base_url, u));
                mentions.push(InboxMention {
                    header: dm_header.clone(),
                    author_name,
                    author_avatar_url,
                    content: truncate_content(&msg.content),
                    timestamp: crate::views::chat::time::format_timestamp(&msg.created_at),
                    created_at: msg.created_at.clone(),
                    target: ActiveView::Dm {
                        room_id: room_id.clone(),
                    },
                });
            }
        }

        for (group_id, msgs) in &self.snapshot.group_messages_by_group {
            let group_header = self
                .snapshot
                .dm_groups
                .iter()
                .find(|g| &g.id == group_id)
                .map(|g| {
                    format!(
                        "Grupo - {}",
                        g.name.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("Grupo DM")
                    )
                })
                .unwrap_or_else(|| "Grupo DM".to_string());
            for msg in msgs {
                if !matches_mention(&msg.content) {
                    continue;
                }
                let author_name = msg
                    .author
                    .display_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&msg.author.username)
                    .to_string();
                let author_avatar_url = msg
                    .author
                    .avatar_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .map(|u| crate::theme::resolve_media_url(&self.base_url, u));
                mentions.push(InboxMention {
                    header: group_header.clone(),
                    author_name,
                    author_avatar_url,
                    content: truncate_content(&msg.content),
                    timestamp: crate::views::chat::time::format_timestamp(&msg.created_at),
                    created_at: msg.created_at.clone(),
                    target: ActiveView::DmGroup {
                        group_id: group_id.clone(),
                    },
                });
            }
        }

        mentions.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        mentions.truncate(limit);
        mentions
    }

    pub fn select_guild(&mut self, guild_id: String, cx: &mut Context<Self>) {
        self.selected_guild_id = Some(guild_id.clone());
        if let Some(guild) = self.snapshot.guilds.iter().find(|g| g.id == guild_id) {
            let mut text_channels: Vec<_> = guild
                .channels
                .iter()
                .filter(|c| c.channel_type == ChannelType::Text)
                .collect();
            text_channels.sort_by_key(|c| c.position);
            let next_view = if let Some(first) = text_channels.first() {
                ActiveView::GuildChannel {
                    guild_id: guild_id.clone(),
                    channel_id: first.id.clone(),
                }
            } else {
                ActiveView::GuildChannel {
                    guild_id: guild_id.clone(),
                    channel_id: String::new(),
                }
            };
            self.set_active_view(next_view, cx);
        } else {
            cx.notify();
        }

        let core = Arc::clone(&self.core);
        let gid = guild_id;
        let task = self
            .rt
            .spawn(async move { core.fetch_guild_details(&gid).await });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(_)) = task.await {
                let _ = this.update(cx, |b, cx| {
                    b.refresh_snapshot(cx);
                });
            }
        })
        .detach();
    }

    pub fn open_modal(&mut self, modal: ActiveModal, cx: &mut Context<Self>) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.modal_anchor = None;
        self.active_modal = Some(modal);
        cx.notify();
    }

    pub fn open_user_profile(
        &mut self,
        user: User,
        anchor: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.modal_anchor = anchor;
        self.active_modal = Some(ActiveModal::UserProfile(user));
        cx.notify();
    }

    pub fn open_user_profile_focus(&mut self, user: User, cx: &mut Context<Self>) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.modal_anchor = None;
        self.active_modal = Some(ActiveModal::UserProfileFocus(user));
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.modal_anchor = None;
        self.active_modal = None;
        cx.notify();
    }

    pub fn open_context_menu(
        &mut self,
        position: (f32, f32),
        entries: Vec<ContextMenuEntry>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenuState {
            position,
            entries,
            open_submenu: None,
        });
        cx.notify();
    }

    pub fn set_context_menu_submenu(&mut self, idx: Option<usize>, cx: &mut Context<Self>) {
        if let Some(menu) = self.context_menu.as_mut() {
            if menu.open_submenu != idx {
                menu.open_submenu = idx;
                cx.notify();
            }
        }
    }

    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    pub fn toggle_member_list(&mut self, cx: &mut Context<Self>) {
        self.show_member_list = !self.show_member_list;
        cx.notify();
    }

    pub fn open_global_confirm(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        confirm_label: impl Into<String>,
        destructive: bool,
        action: ContextMenuAction,
        cx: &mut Context<Self>,
    ) {
        self.open_modal(
            ActiveModal::GlobalConfirm {
                title: title.into(),
                message: message.into(),
                confirm_label: confirm_label.into(),
                destructive,
                action,
            },
            cx,
        );
    }

    pub fn execute_context_menu_action(
        &mut self,
        action: ContextMenuAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            ContextMenuAction::CopyText(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            ContextMenuAction::MentionUser(username) => {
                self.pending_composer_insert = Some(format!("@{username} "));
                cx.notify();
            }
            ContextMenuAction::OpenUserProfile(user) => {
                self.open_user_profile(user, None, cx);
            }
            ContextMenuAction::OpenDmWithUser(user_id) => {
                self.open_dm_with_user(user_id, cx);
            }
            ContextMenuAction::RemoveFriend(friendship_id) => {
                self.remove_friend(friendship_id, cx);
            }
            ContextMenuAction::BlockUser(user_id) => {
                self.block_user(user_id, cx);
            }
            ContextMenuAction::CloseDmRoom(room_id) => {
                self.close_dm_room(room_id, cx);
            }
            ContextMenuAction::EditDmGroup(group_id) => {
                self.open_modal(ActiveModal::EditDMGroup(group_id), cx);
            }
            ContextMenuAction::LeaveDmGroup(group_id) => {
                self.leave_dm_group(group_id, cx);
            }
            ContextMenuAction::DeleteDmGroup(group_id) => {
                let group_name = self
                    .snapshot
                    .dm_groups
                    .iter()
                    .find(|g| g.id == group_id)
                    .and_then(|g| g.name.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| format!("\"{s}\""))
                    .unwrap_or_else(|| "este grupo".to_string());
                self.open_global_confirm(
                    "Excluir grupo",
                    format!(
                        "Tem certeza de que deseja excluir {group_name}? Todas as mensagens do grupo serão removidas permanentemente."
                    ),
                    "Excluir grupo",
                    true,
                    ContextMenuAction::ConfirmDeleteDmGroup(group_id),
                    cx,
                );
            }
            ContextMenuAction::ConfirmDeleteDmGroup(group_id) => {
                self.delete_dm_group(group_id, cx);
            }
            ContextMenuAction::LeaveGuild(guild_id) => {
                if self.selected_guild_id.as_deref() == Some(guild_id.as_str()) {
                    self.selected_guild_id = None;
                    if matches!(self.active_view, ActiveView::GuildChannel { .. }) {
                        self.active_view = ActiveView::Home;
                    }
                    cx.notify();
                }
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .leave_guild(&guild_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.hydrate().await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| {
                    match task.await {
                        Ok(Ok(())) => {
                            let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                        }
                        Ok(Err(err)) => tracing::warn!("leave_guild failed: {err}"),
                        Err(err) => tracing::warn!("leave_guild join failed: {err}"),
                    }
                })
                .detach();
            }
            ContextMenuAction::OpenChannelSettings(channel_id) => {
                self.open_modal(ActiveModal::ChannelSettings(channel_id), cx);
            }
            ContextMenuAction::DeleteChannel {
                guild_id,
                channel_id,
            } => {
                let core = Arc::clone(&self.core);
                let gid = guild_id.clone();
                let cid = channel_id.clone();
                let task = self.rt.spawn(async move {
                    core.api()
                        .delete_channel(&channel_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.fetch_guild_details(&guild_id).await;
                    Ok::<_, String>(core.snapshot().await)
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(snap)) => {
                        let _ = this.update(cx, |b, cx| {
                            b.apply_snapshot(snap);
                            if matches!(
                                &b.active_view,
                                ActiveView::GuildChannel { channel_id, .. } if channel_id == &cid
                            ) {
                                b.select_guild(gid, cx);
                            } else {
                                cx.notify();
                            }
                        });
                    }
                    Ok(Err(err)) => tracing::warn!("delete_channel failed: {err}"),
                    Err(err) => tracing::warn!("delete_channel join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::OpenCreateChannel(guild_id) => {
                self.selected_guild_id = Some(guild_id);
                self.open_modal(ActiveModal::CreateChannel, cx);
            }
            ContextMenuAction::OpenServerSettings(guild_id) => {
                self.selected_guild_id = Some(guild_id);
                self.open_modal(ActiveModal::ServerSettings, cx);
            }
            ContextMenuAction::OpenInvite(guild_id) => {
                self.selected_guild_id = Some(guild_id);
                self.open_modal(ActiveModal::Invite, cx);
            }
            ContextMenuAction::ToggleMemberRole {
                guild_id,
                user_id,
                role_id,
                assign,
            } => {
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    let res = if assign {
                        core.api().assign_role(&guild_id, &user_id, &role_id).await
                    } else {
                        core.api().remove_role(&guild_id, &user_id, &role_id).await
                    };
                    res.map_err(|e| e.to_string())?;
                    core.fetch_guild_details(&guild_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("toggle_member_role failed: {err}"),
                    Err(err) => tracing::warn!("toggle_member_role join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::TransferGuildOwnership {
                guild_id,
                user_id,
                username,
            } => {
                let guild_name = self
                    .snapshot
                    .guilds
                    .iter()
                    .find(|g| g.id == guild_id)
                    .map(|g| format!("\"{}\"", g.name))
                    .unwrap_or_else(|| "este servidor".to_string());
                self.open_global_confirm(
                    "Transferir propriedade",
                    format!(
                        "Tem certeza de que deseja transferir a propriedade de {guild_name} para @{username}? Você perderá o controle total como dono do servidor."
                    ),
                    "Transferir propriedade",
                    true,
                    ContextMenuAction::ConfirmTransferGuildOwnership { guild_id, user_id },
                    cx,
                );
            }
            ContextMenuAction::ConfirmTransferGuildOwnership { guild_id, user_id } => {
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .transfer_guild_ownership(&guild_id, &user_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    core.fetch_guild_details(&guild_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("transfer_guild_ownership failed: {err}"),
                    Err(err) => tracing::warn!("transfer_guild_ownership join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::KickMember { guild_id, user_id } => {
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .kick_member(&guild_id, &user_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.fetch_guild_details(&guild_id).await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("kick_member failed: {err}"),
                    Err(err) => tracing::warn!("kick_member join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::MuteMember {
                guild_id,
                user_id,
                duration_secs,
            } => {
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .mute_member(&guild_id, &user_id, duration_secs)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.fetch_guild_details(&guild_id).await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("mute_member failed: {err}"),
                    Err(err) => tracing::warn!("mute_member join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::BanMember { guild_id, user_id } => {
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .ban_member(&guild_id, &user_id, None)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.fetch_guild_details(&guild_id).await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("ban_member failed: {err}"),
                    Err(err) => tracing::warn!("ban_member join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::PinMessage {
                channel_id,
                message_id,
                currently_pinned: _,
            } => {
                let core = Arc::clone(&self.core);
                let is_dm =
                    matches!(&self.active_view, ActiveView::Dm { room_id } if room_id == &channel_id);
                let is_group = matches!(
                    &self.active_view,
                    ActiveView::DmGroup { group_id } if group_id == &channel_id
                );
                let task = self.rt.spawn(async move {
                    if is_dm {
                        core.api()
                            .toggle_dm_pin(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else if is_group {
                        core.api()
                            .toggle_dm_group_pin(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else {
                        core.api()
                            .toggle_channel_pin(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                        let _ = core.load_channel_messages(&channel_id, 50, None).await;
                    }
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("toggle_pin failed: {err}"),
                    Err(err) => tracing::warn!("toggle_pin join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::ReplyMessage(message_id) => {
                self.pending_reply_message_id = Some(message_id);
                cx.notify();
            }
            ContextMenuAction::EditMessage(message_id) => {
                self.pending_edit_message_id = Some(message_id);
                cx.notify();
            }
            ContextMenuAction::OpenVoiceVolumePopover { user_id, position } => {
                self.pending_volume_popover =
                    Some((user_id, (position.0 as f32, position.1 as f32)));
                cx.notify();
            }
            ContextMenuAction::DeleteMessage {
                channel_id,
                message_id,
            } => {
                let core = Arc::clone(&self.core);
                let is_dm =
                    matches!(&self.active_view, ActiveView::Dm { room_id } if room_id == &channel_id);
                let is_group = matches!(
                    &self.active_view,
                    ActiveView::DmGroup { group_id } if group_id == &channel_id
                );
                let task = self.rt.spawn(async move {
                    if is_dm {
                        core.api()
                            .delete_dm_message(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else if is_group {
                        core.api()
                            .delete_dm_group_message(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else {
                        core.api()
                            .delete_channel_message(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                    core.remove_local_message(&channel_id, &message_id).await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("delete_message failed: {err}"),
                    Err(err) => tracing::warn!("delete_message join failed: {err}"),
                })
                .detach();
            }
        }
    }

    pub fn retry_restore_session(&mut self, cx: &mut Context<Self>) {
        if self.is_restoring_session {
            return;
        }
        self.is_restoring_session = true;
        self.restore_session_error = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            match core.hydrate().await {
                Ok(()) => Ok(()),
                Err(err) => {
                    if matches!(err, zerovc_core::api::ApiError::Http { status: 401, .. }) {
                        let _ = core.vault().set_token(None).await;
                        Ok(())
                    } else {
                        Err(err.to_string())
                    }
                }
            }
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_restoring_session = false;
                match res {
                    Ok(Ok(())) => bridge.restore_session_error = None,
                    Ok(Err(err)) => bridge.restore_session_error = Some(err),
                    Err(join_err) => {
                        bridge.restore_session_error =
                            Some(format!("Erro ao restaurar sessão: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reset_saved_session(&mut self, cx: &mut Context<Self>) {
        self.is_restoring_session = false;
        self.restore_session_error = None;
        let core = Arc::clone(&self.core);
        self.rt.spawn(async move {
            let _ = core.vault().set_token(None).await;
        });
        cx.notify();
    }

    pub fn set_auth_step(&mut self, step: AuthStep, cx: &mut Context<Self>) {
        self.auth_step = step;
        self.auth_error = None;
        self.auth_notice = None;
        if step == AuthStep::Login {
            self.pending_twofa_challenge = None;
            self.pending_reset_code = None;
        }
        cx.notify();
    }

    pub fn check_server_health(&mut self, raw_url: String, cx: &mut Context<Self>) {
        self.server_health_seq = self.server_health_seq.wrapping_add(1);
        let seq = self.server_health_seq;
        self.server_health = ServerHealthState::Checking;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self
            .rt
            .spawn(async move { core.check_server_health(&raw_url).await });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if bridge.server_health_seq != seq {
                    return;
                }
                match res {
                    Ok(Ok(info)) => {
                        bridge.server_health = ServerHealthState::Online {
                            normalized_url: info.normalized_url,
                            version: info.version,
                        };
                    }
                    Ok(Err(err)) => {
                        bridge.server_health =
                            ServerHealthState::Offline(format_api_error(&err));
                    }
                    Err(join_err) => {
                        bridge.server_health = ServerHealthState::Offline(format!(
                            "Erro interno ao verificar servidor: {join_err}"
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[allow(dead_code)]
    pub fn apply_server_url(&mut self, raw_url: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let tx = self.signal_tx.clone();
        let task = self
            .rt
            .spawn(async move { core.set_server_url(&raw_url).await });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(normalized)) => {
                        let _ = tx.send(BridgeSignal::BaseUrl(normalized.clone()));
                        bridge.server_url = normalized.clone();
                        bridge.base_url = normalized;
                        bridge.auth_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.server_health = ServerHealthState::Offline(err.clone());
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        let msg = format!("Erro interno ao aplicar servidor: {join_err}");
                        bridge.server_health = ServerHealthState::Offline(msg.clone());
                        bridge.auth_error = Some(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn login_with_credentials(
        &mut self,
        server_url: String,
        email: String,
        password: String,
        code: Option<String>,
        twofa_challenge: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.is_loading_auth {
            return;
        }
        self.is_loading_auth = true;
        self.auth_error = None;
        self.auth_notice = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let tx = self.signal_tx.clone();
        let email_for_state = email.clone();
        let task = self.rt.spawn(async move {
            if !server_url.trim().is_empty() {
                let normalized = core.set_server_url(&server_url).await?;
                let _ = tx.send(BridgeSignal::BaseUrl(normalized));
            }
            let outcome = core
                .api()
                .login(
                    &email,
                    &password,
                    code.as_deref(),
                    twofa_challenge.as_deref(),
                )
                .await
                .map_err(|e| format_api_error(&e))?;
            if matches!(outcome, LoginOutcome::Authenticated(_)) {
                core.hydrate().await.map_err(|e| format_api_error(&e))?;
            }
            Ok::<LoginOutcome, String>(outcome)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_loading_auth = false;
                match res {
                    Ok(Ok(LoginOutcome::Authenticated(_))) => {
                        bridge.auth_error = None;
                        bridge.auth_notice = None;
                        bridge.auth_step = AuthStep::Login;
                        bridge.pending_twofa_challenge = None;
                        bridge.pending_email = None;
                        bridge.pending_reset_code = None;
                    }
                    Ok(Ok(LoginOutcome::Requires2FA { twofa_challenge })) => {
                        bridge.auth_error = None;
                        bridge.auth_notice = None;
                        bridge.pending_twofa_challenge = Some(twofa_challenge);
                        bridge.pending_email = Some(email_for_state);
                        bridge.auth_step = AuthStep::TwoFactor;
                    }
                    Ok(Ok(LoginOutcome::RequiresEmailVerification { email, message })) => {
                        bridge.auth_error = None;
                        bridge.auth_notice = Some(message);
                        bridge.pending_email = Some(if email.trim().is_empty() {
                            email_for_state
                        } else {
                            email
                        });
                        bridge.auth_step = AuthStep::VerifyEmail;
                    }
                    Ok(Err(err)) => {
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.auth_error =
                            Some(format!("Erro interno de autenticação: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn register_account(
        &mut self,
        server_url: String,
        username: String,
        email: String,
        password: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_loading_auth {
            return;
        }
        self.is_loading_auth = true;
        self.auth_error = None;
        self.auth_notice = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let tx = self.signal_tx.clone();
        let email_for_state = email.clone();
        let task = self.rt.spawn(async move {
            if !server_url.trim().is_empty() {
                let normalized = core.set_server_url(&server_url).await?;
                let _ = tx.send(BridgeSignal::BaseUrl(normalized));
            }
            let resp = core
                .api()
                .register(&username, &email, &password)
                .await
                .map_err(|e| format_api_error(&e))?;
            if resp.requires_verification {
                return Ok::<RegisterAction, String>(RegisterAction::VerifyEmail(
                    resp.email.unwrap_or(email),
                ));
            }
            if let Some(token) = resp.token.filter(|t| !t.trim().is_empty()) {
                if let Some(csrf) = resp.csrf_token {
                    core.api().set_csrf_token(Some(csrf)).await;
                }
                let _ = core.vault().set_token(Some(token)).await;
                core.hydrate().await.map_err(|e| format_api_error(&e))?;
                return Ok(RegisterAction::Authenticated);
            }
            Ok(RegisterAction::BackToLogin)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_loading_auth = false;
                match res {
                    Ok(Ok(RegisterAction::Authenticated)) => {
                        bridge.auth_error = None;
                        bridge.auth_notice = None;
                        bridge.auth_step = AuthStep::Login;
                        bridge.pending_email = None;
                    }
                    Ok(Ok(RegisterAction::VerifyEmail(target_email))) => {
                        bridge.auth_error = None;
                        bridge.auth_notice = Some(
                            "Conta criada! Enviamos um código de verificação para seu e-mail."
                                .to_string(),
                        );
                        bridge.pending_email = Some(if target_email.trim().is_empty() {
                            email_for_state
                        } else {
                            target_email
                        });
                        bridge.auth_step = AuthStep::VerifyEmail;
                    }
                    Ok(Ok(RegisterAction::BackToLogin)) => {
                        bridge.auth_error = None;
                        bridge.auth_notice =
                            Some("Conta criada! Faça login para continuar.".to_string());
                        bridge.auth_step = AuthStep::Login;
                    }
                    Ok(Err(err)) => {
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.auth_error = Some(format!("Erro interno ao criar conta: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn verify_email_code(
        &mut self,
        email: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_loading_auth {
            return;
        }
        self.is_loading_auth = true;
        self.auth_error = None;
        self.auth_notice = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .verify_email(&email, &code)
                .await
                .map_err(|e| format_api_error(&e))?;
            core.hydrate().await.map_err(|e| format_api_error(&e))?;
            Ok::<(), String>(())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_loading_auth = false;
                match res {
                    Ok(Ok(())) => {
                        bridge.auth_error = None;
                        bridge.auth_notice = None;
                        bridge.auth_step = AuthStep::Login;
                        bridge.pending_email = None;
                        bridge.pending_twofa_challenge = None;
                    }
                    Ok(Err(err)) => {
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.auth_error =
                            Some(format!("Erro interno ao verificar e-mail: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn resend_verification_code(&mut self, email: String, cx: &mut Context<Self>) {
        if self.is_loading_auth {
            return;
        }
        self.is_loading_auth = true;
        self.auth_error = None;
        self.auth_notice = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .resend_verification(&email)
                .await
                .map_err(|e| format_api_error(&e))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_loading_auth = false;
                match res {
                    Ok(Ok(())) => {
                        bridge.auth_notice =
                            Some("Código reenviado! Verifique sua caixa de entrada.".to_string());
                    }
                    Ok(Err(err)) => {
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.auth_error =
                            Some(format!("Erro interno ao reenviar código: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn request_password_reset(
        &mut self,
        server_url: String,
        email: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_loading_auth {
            return;
        }
        self.is_loading_auth = true;
        self.auth_error = None;
        self.auth_notice = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let tx = self.signal_tx.clone();
        let email_for_state = email.clone();
        let task = self.rt.spawn(async move {
            if !server_url.trim().is_empty() {
                let normalized = core.set_server_url(&server_url).await?;
                let _ = tx.send(BridgeSignal::BaseUrl(normalized));
            }
            core.api()
                .forgot_password(&email)
                .await
                .map_err(|e| format_api_error(&e))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_loading_auth = false;
                match res {
                    Ok(Ok(())) => {
                        bridge.pending_email = Some(email_for_state);
                        bridge.pending_reset_code = None;
                        bridge.auth_step = AuthStep::ForgotPasswordCode;
                        bridge.auth_notice = Some(
                            "Se o e-mail estiver cadastrado, enviamos um código de recuperação."
                                .to_string(),
                        );
                    }
                    Ok(Err(err)) => {
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.auth_error =
                            Some(format!("Erro interno ao solicitar recuperação: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn verify_password_reset_code(
        &mut self,
        email: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_loading_auth {
            return;
        }
        self.is_loading_auth = true;
        self.auth_error = None;
        self.auth_notice = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let email_for_state = email.clone();
        let code_for_state = code.clone();
        let task = self.rt.spawn(async move {
            core.api()
                .verify_reset_token(&email, &code)
                .await
                .map_err(|e| format_api_error(&e))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_loading_auth = false;
                match res {
                    Ok(Ok(())) => {
                        bridge.pending_email = Some(email_for_state);
                        bridge.pending_reset_code = Some(code_for_state);
                        bridge.auth_step = AuthStep::ForgotPasswordNewPassword;
                        bridge.auth_notice =
                            Some("Código confirmado! Defina sua nova senha.".to_string());
                    }
                    Ok(Err(err)) => {
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.auth_error =
                            Some(format!("Erro interno ao validar código: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn confirm_password_reset(
        &mut self,
        email: String,
        code: String,
        new_password: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_loading_auth {
            return;
        }
        self.is_loading_auth = true;
        self.auth_error = None;
        self.auth_notice = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .reset_password(&email, &code, &new_password)
                .await
                .map_err(|e| format_api_error(&e))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_loading_auth = false;
                match res {
                    Ok(Ok(())) => {
                        bridge.pending_reset_code = None;
                        bridge.pending_twofa_challenge = None;
                        bridge.auth_step = AuthStep::Login;
                        bridge.auth_error = None;
                        bridge.auth_notice = Some(
                            "Senha redefinida com sucesso! Faça login com a nova senha."
                                .to_string(),
                        );
                    }
                    Ok(Err(err)) => {
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.auth_error =
                            Some(format!("Erro interno ao redefinir senha: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn logout(&mut self, cx: &mut Context<Self>) {
        self.active_dm_call_room_id = None;
        self.sync_tray_voice_state();
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let task = self.rt.spawn(async move {
            media.disconnect().await;
            core.logout().await
        });

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.active_modal = None;
                bridge.active_view = ActiveView::Home;
                bridge.selected_guild_id = None;
                bridge.auth_step = AuthStep::Login;
                bridge.auth_error = None;
                bridge.auth_notice = None;
                bridge.pending_twofa_challenge = None;
                bridge.pending_email = None;
                bridge.pending_reset_code = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn join_voice_channel(&mut self, channel_id: String, cx: &mut Context<Self>) {
        self.refresh_has_camera(cx);
        if (!self.voice_connecting
            && self.snapshot.active_voice_channel_id.as_deref() == Some(channel_id.as_str()))
            || (self.voice_connecting
                && self.voice_connecting_channel_id.as_deref() == Some(channel_id.as_str()))
        {
            self.active_view = ActiveView::VoiceStage;
            cx.notify();
            return;
        }
        self.voice_error = None;
        self.voice_connecting = true;
        self.voice_connecting_channel_id = Some(channel_id.clone());
        self.voice_joined_at = None;
        self.voice_fullscreen = false;
        self.active_view = ActiveView::VoiceStage;
        let prev_dm_room_id = self.active_dm_call_room_id.take();
        self.sync_tray_voice_state();
        cx.notify();

        let seq = self.voice_join_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let voice_join_seq = Arc::clone(&self.voice_join_seq);

        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let is_muted = self.snapshot.voice_muted;
        let is_deafened = self.snapshot.voice_deafened;
        let settings = self.snapshot.settings.clone();

        let task = self.rt.spawn(async move {
            if let Some(dm_room_id) = prev_dm_room_id {
                let _ = core.api().leave_dm_call(&dm_room_id).await;
            }
            let join_resp = core
                .join_voice(&channel_id, is_muted, is_deafened)
                .await
                .map_err(|e| e.to_string())?;

            if voice_join_seq.load(Ordering::SeqCst) != seq {
                core.rollback_voice_join(&channel_id).await;
                return Ok::<bool, String>(false);
            }

            let audio_cfg = AudioInputConfig {
                mode: settings.audio_processing_mode.clone(),
                rnnoise_level: settings.rnnoise_level.clone(),
                vad_auto_sensitivity: settings.vad_auto_sensitivity,
                vad_sensitivity: settings.vad_sensitivity,
                vad_hangover: settings.vad_hangover as u64,
                echo_cancellation: settings.echo_cancellation,
                noise_suppression: settings.noise_suppression,
                auto_gain_control: settings.auto_gain_control,
                volume: settings.input_volume as f32,
            };
            let in_dev = if settings.audio_input_device_id.is_empty() {
                None
            } else {
                Some(settings.audio_input_device_id.clone())
            };
            let out_dev = if settings.audio_output_device_id.is_empty() {
                None
            } else {
                Some(settings.audio_output_device_id.clone())
            };

            let e2ee_enabled = join_resp.e2ee_enabled.unwrap_or(false);
            if let Err(err) = media
                .connect(
                    join_resp.livekit_url,
                    join_resp.token,
                    !is_muted,
                    e2ee_enabled,
                    audio_cfg,
                    in_dev,
                    out_dev,
                )
                .await
            {
                core.rollback_voice_join(&channel_id).await;
                return Err(err);
            }

            if voice_join_seq.load(Ordering::SeqCst) != seq {
                let active_after = core.snapshot().await.active_voice_channel_id;
                if active_after.is_none() || active_after.as_deref() == Some(channel_id.as_str()) {
                    media.disconnect().await;
                }
                core.rollback_voice_join(&channel_id).await;
                return Ok::<bool, String>(false);
            }

            if e2ee_enabled {
                if let Some((key_bytes, epoch)) = core.derive_e2ee_call_key(&channel_id) {
                    use base64::Engine as _;
                    let key_b64 = base64::engine::general_purpose::STANDARD.encode(&key_bytes);
                    if let Err(err) = media.set_e2ee_key(key_b64, Some(epoch as i32)).await {
                        tracing::warn!("set_e2ee_key failed: {err}");
                    }
                }
            }

            if is_deafened {
                let _ = media.set_deafened(true).await;
            }
            Ok::<bool, String>(true)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if bridge.voice_join_seq.load(Ordering::SeqCst) != seq {
                    bridge.refresh_snapshot(cx);
                    return;
                }
                bridge.voice_connecting = false;
                bridge.voice_connecting_channel_id = None;
                match res {
                    Ok(Ok(true)) => {
                        bridge.voice_error = None;
                        bridge.voice_joined_at = Some(std::time::Instant::now());
                        bridge.ptt_active = false;
                        bridge.play_sound(zerovc_media::NotificationSound::JoinVoice);
                        if bridge.ptt_enabled && !bridge.snapshot.voice_muted {
                            bridge.apply_ptt_mute(true, cx);
                        }
                    }
                    Ok(Ok(false)) => {}
                    Ok(Err(err)) => {
                        bridge.voice_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.voice_error =
                            Some(format!("Erro ao conectar ao canal de voz: {join_err}"));
                    }
                }
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_voice_fullscreen(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.voice_fullscreen != active {
            self.voice_fullscreen = active;
            cx.notify();
        }
    }

    pub fn leave_voice(&mut self, cx: &mut Context<Self>) {
        let was_connected = self.voice_joined_at.is_some()
            || self.snapshot.active_voice_channel_id.is_some()
            || self.active_dm_call_room_id.is_some();
        self.voice_join_seq.fetch_add(1, Ordering::SeqCst);
        self.voice_error = None;
        self.voice_connecting = false;
        self.voice_connecting_channel_id = None;
        self.voice_fullscreen = false;
        self.voice_joined_at = None;
        self.ptt_active = false;
        self.active_screen_sharers.clear();
        let dm_call_room_id = self.active_dm_call_room_id.take();
        if was_connected {
            self.play_sound(zerovc_media::NotificationSound::LeaveVoice);
        }
        self.sync_tray_voice_state();
        if matches!(self.active_view, ActiveView::VoiceStage) {
            if let Some(gid) = self.selected_guild_id.clone() {
                self.select_guild(gid, cx);
            } else {
                self.active_view = ActiveView::Home;
            }
        }
        cx.notify();
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let task = self.rt.spawn(async move {
            media.disconnect().await;
            if let Some(room_id) = dm_call_room_id {
                let _ = core.api().leave_dm_call(&room_id).await;
            } else {
                let _ = core.leave_voice().await;
            }
        });

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.speaking_user_ids.clear();
                bridge.voice_error = None;
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let was_deafened = self.snapshot.voice_deafened;
        let next_muted = !self.snapshot.voice_muted;
        let next_deaf = if next_muted { was_deafened } else { false };
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);

        let task = self.rt.spawn(async move {
            let _ = media.set_muted(next_muted).await;
            if !next_muted && was_deafened {
                let _ = media.set_deafened(false).await;
            }
            let _ = core
                .update_voice_state(Some(next_muted), Some(next_deaf), None)
                .await;
        });

        self.snapshot.voice_muted = next_muted;
        self.snapshot.voice_deafened = next_deaf;
        self.play_sound(if next_muted {
            zerovc_media::NotificationSound::Mute
        } else {
            zerovc_media::NotificationSound::Unmute
        });
        self.sync_tray_voice_state();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn toggle_deafen(&mut self, cx: &mut Context<Self>) {
        let next_deaf = !self.snapshot.voice_deafened;
        let next_muted = if next_deaf {
            true
        } else {
            self.snapshot.voice_muted
        };
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);

        let task = self.rt.spawn(async move {
            let _ = media.set_deafened(next_deaf).await;
            if !next_deaf {
                let _ = media.set_muted(next_muted).await;
            }
            let _ = core
                .update_voice_state(Some(next_muted), Some(next_deaf), None)
                .await;
        });

        self.snapshot.voice_deafened = next_deaf;
        self.snapshot.voice_muted = next_muted;
        self.play_sound(if next_deaf {
            zerovc_media::NotificationSound::Deafen
        } else {
            zerovc_media::NotificationSound::Undeafen
        });
        self.sync_tray_voice_state();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn set_ptt_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.ptt_enabled = enabled;
        if !enabled {
            self.ptt_active = false;
        } else if self.is_voice_connected() && !self.snapshot.voice_muted {
            self.apply_ptt_mute(true, cx);
        }
        let core = Arc::clone(&self.core);
        self.rt.spawn(async move {
            let _ = core.store().set_setting(PTT_ENABLED_KEY, &Value::Bool(enabled));
        });
        cx.notify();
    }

    pub fn set_ptt_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if !self.is_voice_connected() {
            self.ptt_active = false;
            return;
        }
        if active && (!self.ptt_enabled || self.snapshot.voice_deafened) {
            return;
        }
        if self.ptt_active == active {
            return;
        }
        self.ptt_active = active;
        self.apply_ptt_mute(!active, cx);
    }

    fn apply_ptt_mute(&mut self, next_muted: bool, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let task = self.rt.spawn(async move {
            let _ = media.set_muted(next_muted).await;
            let _ = core
                .update_voice_state(Some(next_muted), None, None)
                .await;
        });
        self.snapshot.voice_muted = next_muted;
        self.sync_tray_voice_state();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn refresh_has_camera(&self, cx: &mut Context<Self>) {
        let task = self.rt.spawn_blocking(|| !zerovc_media::list_video_devices().is_empty());
        cx.spawn(async move |this, cx| {
            if let Ok(available) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    if bridge.has_camera != available {
                        bridge.has_camera = available;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub fn toggle_camera(&mut self, enable: bool, cx: &mut Context<Self>) {
        if enable && !self.has_camera {
            self.voice_camera_on = false;
            self.voice_error = Some("Nenhuma câmera detectada no sistema.".to_string());
            cx.notify();
            return;
        }
        let in_call = self.snapshot.active_voice_channel_id.is_some()
            || self.active_dm_call_room_id.is_some();
        if !in_call {
            self.voice_camera_on = false;
            cx.notify();
            return;
        }

        self.voice_camera_on = enable;
        self.voice_error = None;
        cx.notify();

        let media = Arc::clone(&self.media);
        let task = self
            .rt
            .spawn(async move { media.set_camera_enabled(enable, None).await });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        bridge.voice_camera_on = false;
                        bridge.voice_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.voice_camera_on = false;
                        bridge.voice_error = Some(format!("Erro na câmera: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn stop_screen_share(&mut self, cx: &mut Context<Self>) {
        self.snapshot.voice_screensharing = false;
        self.voice_error = None;
        cx.notify();

        let media = Arc::clone(&self.media);
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            media.stop_screen_share(true).await;
            let _ = core.update_voice_state(None, None, Some(false)).await;
        });

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn sync_screen_share_stopped(&mut self, cx: &mut Context<Self>) {
        if !self.snapshot.voice_screensharing {
            return;
        }
        self.snapshot.voice_screensharing = false;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let _ = core.update_voice_state(None, None, Some(false)).await;
        });

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn refresh_snapshot(&self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move { core.snapshot().await });
        cx.spawn(async move |this, cx| {
            if let Ok(snap) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.apply_snapshot(snap);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn refresh_friends(&self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let (friends_res, blocks_res) =
                tokio::join!(core.api().list_friends(), core.api().list_blocks());
            (friends_res.ok(), blocks_res.ok())
        });

        cx.spawn(async move |this, cx| {
            if let Ok((friends_opt, blocks_opt)) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    if let Some(friends_resp) = friends_opt {
                        bridge.snapshot.friends = friends_resp.friends.clone();
                        bridge.snapshot.pending_friends = friends_resp.pending.clone();
                        bridge.snapshot.incoming_friends = friends_resp.incoming.clone();
                        bridge.friends_override = Some(friends_resp);
                    }
                    if let Some(blocks) = blocks_opt {
                        bridge.blocked_users = blocks;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn refresh_blocked_users(&self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self
            .rt
            .spawn(async move { core.api().list_blocks().await.unwrap_or_default() });
        cx.spawn(async move |this, cx| {
            if let Ok(users) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.blocked_users = users;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn send_friend_request(&mut self, username: String, cx: &mut Context<Self>) {
        let trimmed = username.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.friend_action_error = None;
        self.friend_action_status = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .send_friend_request(&trimmed)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<_, String>(trimmed)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(name)) => {
                        bridge.friend_action_status =
                            Some(format!("Pedido de amizade enviado para @{name}."));
                        bridge.friend_action_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.friend_action_error = Some(err);
                    }
                    Err(err) => {
                        bridge.friend_action_error = Some(err.to_string());
                    }
                }
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn accept_friend_request(&mut self, friendship_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let res = core
                .api()
                .accept_friend_request(&friendship_id)
                .await
                .map_err(|e| e.to_string());
            let _ = core.hydrate().await;
            res
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if let Ok(Err(err)) = res {
                    bridge.friend_action_error = Some(err);
                }
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn remove_friend(&mut self, friendship_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let res = core
                .api()
                .remove_friend(&friendship_id)
                .await
                .map_err(|e| e.to_string());
            let _ = core.hydrate().await;
            res
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if let Ok(Err(err)) = res {
                    bridge.friend_action_error = Some(err);
                }
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn block_user(&mut self, user_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .block_user(&user_id)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<Vec<User>, String>(core.api().list_blocks().await.unwrap_or_default())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(blocks)) => {
                        bridge.blocked_users = blocks;
                        bridge.friend_action_error = None;
                        bridge.refresh_snapshot(cx);
                    }
                    Ok(Err(err)) => {
                        bridge.friend_action_error = Some(err);
                    }
                    Err(err) => {
                        bridge.friend_action_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_dm_room(&mut self, room_id: String, cx: &mut Context<Self>) {
        if matches!(&self.active_view, ActiveView::Dm { room_id: rid } if rid == &room_id) {
            self.active_view = ActiveView::Home;
        }
        self.snapshot.dm_rooms.retain(|r| r.id != room_id);
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .close_dm_room(&room_id)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<_, String>(())
        });
        cx.spawn(async move |this, cx| match task.await {
            Ok(Ok(())) => {
                let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
            }
            Ok(Err(err)) => tracing::warn!("close_dm_room failed: {err}"),
            Err(err) => tracing::warn!("close_dm_room join failed: {err}"),
        })
        .detach();
    }

    pub fn leave_dm_group(&mut self, group_id: String, cx: &mut Context<Self>) {
        let Some(self_id) = self.snapshot.current_user.as_ref().map(|u| u.id.clone()) else {
            return;
        };
        if matches!(&self.active_view, ActiveView::DmGroup { group_id: gid } if gid == &group_id) {
            self.active_view = ActiveView::Home;
        }
        self.snapshot.dm_groups.retain(|g| g.id != group_id);
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .remove_dm_group_member(&group_id, &self_id)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<_, String>(())
        });
        cx.spawn(async move |this, cx| match task.await {
            Ok(Ok(())) => {
                let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
            }
            Ok(Err(err)) => tracing::warn!("leave_dm_group failed: {err}"),
            Err(err) => tracing::warn!("leave_dm_group join failed: {err}"),
        })
        .detach();
    }

    pub fn delete_dm_group(&mut self, group_id: String, cx: &mut Context<Self>) {
        if matches!(&self.active_view, ActiveView::DmGroup { group_id: gid } if gid == &group_id) {
            self.active_view = ActiveView::Home;
        }
        self.snapshot.dm_groups.retain(|g| g.id != group_id);
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .delete_dm_group(&group_id)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<_, String>(())
        });
        cx.spawn(async move |this, cx| match task.await {
            Ok(Ok(())) => {
                let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
            }
            Ok(Err(err)) => tracing::warn!("delete_dm_group failed: {err}"),
            Err(err) => tracing::warn!("delete_dm_group join failed: {err}"),
        })
        .detach();
    }

    pub fn update_settings(&mut self, next: UserSettings, cx: &mut Context<Self>) {
        self.snapshot.settings = next.clone();
        crate::theme::set_active_palette(self.palette());
        cx.notify();
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.update_settings(next)
                .await
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| match task.await {
            Ok(Ok(())) => {
                let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
            }
            Ok(Err(err)) => tracing::warn!("update_settings failed: {err}"),
            Err(err) => tracing::warn!("update_settings join failed: {err}"),
        })
        .detach();
    }

    pub fn unblock_user(&mut self, user_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .unblock_user(&user_id)
                .await
                .map_err(|e| e.to_string())?;
            Ok::<Vec<User>, String>(core.api().list_blocks().await.unwrap_or_default())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(blocks)) => {
                        bridge.blocked_users = blocks;
                        bridge.friend_action_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.friend_action_error = Some(err);
                    }
                    Err(err) => {
                        bridge.friend_action_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_dm_with_user(&mut self, user_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let room = core
                .api()
                .create_or_get_dm(&user_id)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<String, String>(room.id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if let Ok(Ok(room_id)) = res {
                    bridge.selected_guild_id = None;
                    bridge.active_view = ActiveView::Dm { room_id };
                    bridge.active_modal = None;
                    bridge.refresh_snapshot(cx);
                } else if let Ok(Err(err)) = res {
                    bridge.friend_action_error = Some(err);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn create_guild(&mut self, name: String, cx: &mut Context<Self>) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            self.modal_error = Some("Informe o nome do servidor.".to_string());
            cx.notify();
            return;
        }
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let guild = core
                .api()
                .create_guild(&trimmed, None)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<String, String>(guild.id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(guild_id)) => {
                        bridge.active_modal = None;
                        bridge.modal_error = None;
                        bridge.refresh_snapshot(cx);
                        bridge.select_guild(guild_id, cx);
                    }
                    Ok(Err(err)) => {
                        bridge.modal_error = Some(err);
                    }
                    Err(err) => {
                        bridge.modal_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn create_channel(
        &mut self,
        guild_id: String,
        name: String,
        channel_type: ChannelType,
        cx: &mut Context<Self>,
    ) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            self.modal_error = Some("Informe o nome do canal.".to_string());
            cx.notify();
            return;
        }
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let ch = core
                .api()
                .create_channel(&guild_id, &trimmed, channel_type, None, None)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<_, String>((guild_id, ch))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok((guild_id, ch))) => {
                        bridge.active_modal = None;
                        bridge.modal_error = None;
                        if ch.channel_type == ChannelType::Text {
                            bridge.active_view = ActiveView::GuildChannel {
                                guild_id,
                                channel_id: ch.id,
                            };
                        }
                        bridge.refresh_snapshot(cx);
                    }
                    Ok(Err(err)) => {
                        bridge.modal_error = Some(err);
                    }
                    Err(err) => {
                        bridge.modal_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn generate_invite(&mut self, guild_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .create_invite(&guild_id, true, None, None)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(inv)) => {
                        bridge.invite_code_preview = Some(inv.code);
                        bridge.modal_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.modal_error = Some(err);
                    }
                    Err(err) => {
                        bridge.modal_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn should_censor_usernames(&self) -> bool {
        self.is_streamer_mode()
            && self.streamer_cfg.censor_usernames
            && self.snapshot.settings.censor_usernames
    }

    pub fn fetch_link_preview(&mut self, url: String, cx: &mut Context<Self>) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty()
            || self.link_previews.contains_key(&trimmed)
            || self.link_preview_inflight.contains(&trimmed)
        {
            return;
        }
        self.link_preview_inflight.insert(trimmed.clone());

        let core = Arc::clone(&self.core);
        let target = trimmed.clone();
        let task = self
            .rt
            .spawn(async move { core.get_link_preview(&target).await.ok() });

        cx.spawn(async move |this, cx| {
            let res = task.await.ok().flatten();
            let _ = this.update(cx, |bridge, cx| {
                bridge.link_preview_inflight.remove(&trimmed);
                bridge.link_previews.insert(trimmed, res);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn request_e2ee_key(&mut self, message: Message, cx: &mut Context<Self>) {
        let message_id = message.id.clone();
        let session_id = message
            .e2ee_meta
            .as_ref()
            .and_then(|m| m.get("session_id"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let Some(session_id) = session_id else {
            self.key_request_feedback.insert(
                message_id,
                "Chave indisponível para esta mensagem".to_string(),
            );
            cx.notify();
            return;
        };

        let epoch = message
            .e2ee_meta
            .as_ref()
            .and_then(|m| m.get("epoch"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;

        let (conversation_id, conversation_type) = if let Some(dm_id) = message.dm_room_id.as_deref() {
            (dm_id.to_string(), "dm".to_string())
        } else if let Some(group_id) = message.group_id.as_deref() {
            (group_id.to_string(), "dm_group".to_string())
        } else if let Some(ch_id) = message.channel_id.as_deref() {
            (ch_id.to_string(), "channel".to_string())
        } else {
            self.key_request_feedback.insert(
                message_id,
                "Conversa indisponível para solicitação".to_string(),
            );
            cx.notify();
            return;
        };

        self.key_request_feedback
            .insert(message_id.clone(), "Solicitando...".to_string());
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            // 1. Try syncing conversation room keys and all user room keys first.
            let mut found_in_sync = false;
            if let Ok(keys) = core
                .api()
                .e2ee_get_conversation_room_keys(&conversation_id)
                .await
            {
                for item in &keys {
                    if item.session_id == session_id {
                        found_in_sync = true;
                    }
                    let backup_item = zerovc_core::crypto::BackupSessionItem {
                        conversation_id: item.conversation_id.clone(),
                        session_id: item.session_id.clone(),
                        session_key: item.session_key.clone(),
                        sender_device_id: item.sender_device_id.clone(),
                        epoch: Some(item.epoch.max(1) as u64),
                    };
                    if let Ok(bytes) = serde_json::to_vec(&backup_item).map(Zeroizing::new) {
                        let _ = core
                            .store()
                            .e2ee_set("megolm_inbound", &item.session_id, &bytes);
                    }
                }
            }
            if !found_in_sync {
                if let Ok(keys) = core.api().e2ee_get_my_room_keys().await {
                    for item in &keys {
                        if item.session_id == session_id {
                            found_in_sync = true;
                        }
                        let backup_item = zerovc_core::crypto::BackupSessionItem {
                            conversation_id: item.conversation_id.clone(),
                            session_id: item.session_id.clone(),
                            session_key: item.session_key.clone(),
                            sender_device_id: item.sender_device_id.clone(),
                            epoch: Some(item.epoch.max(1) as u64),
                        };
                        if let Ok(bytes) = serde_json::to_vec(&backup_item).map(Zeroizing::new) {
                            let _ = core
                                .store()
                                .e2ee_set("megolm_inbound", &item.session_id, &bytes);
                        }
                    }
                }
            }
            if found_in_sync {
                let _ = core.redecrypt_cached_messages().await;
                return Ok::<_, String>("Chave recuperada!".to_string());
            }

            // 2. Dispatch key request to other active devices in the conversation.
            let requester_device_id = core
                .store()
                .e2ee_get("device", "zerovc_device_id")
                .ok()
                .flatten()
                .and_then(|b| String::from_utf8(b).ok())
                .or_else(|| {
                    core.store()
                        .get_setting("zerovc_device_id")
                        .ok()
                        .flatten()
                        .and_then(|v| v.as_str().map(str::to_string))
                })
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "Dispositivo E2EE não registrado".to_string())?;

            let payload = KeyRequestPayload {
                conversation_id,
                conversation_type,
                session_id,
                epoch,
                requester_device_id,
            };
            core.api()
                .e2ee_request_key(&payload)
                .await
                .map_err(|e| e.to_string())?;
            Ok("Chave solicitada".to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                let msg = match res {
                    Ok(Ok(status)) => status,
                    Ok(Err(_)) | Err(_) => "Não foi possível solicitar a chave agora".to_string(),
                };
                bridge.key_request_feedback.insert(message_id, msg);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn is_favorite_gif(&self, gif_url: &str) -> bool {
        self.favorite_gifs.iter().any(|g| g.gif_url == gif_url)
    }

    pub fn refresh_favorite_gifs(&mut self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self
            .rt
            .spawn(async move { core.api().get_favorite_gifs().await.ok() });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(favs)) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.favorite_gifs = favs;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_favorite_gif(
        &mut self,
        gif_url: String,
        preview_url: Option<String>,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let is_fav = self.is_favorite_gif(&gif_url);
        if is_fav {
            self.favorite_gifs.retain(|g| g.gif_url != gif_url);
        } else {
            self.favorite_gifs.insert(
                0,
                FavoriteGif {
                    id: String::new(),
                    user_id: self
                        .snapshot
                        .current_user
                        .as_ref()
                        .map(|u| u.id.clone())
                        .unwrap_or_default(),
                    gif_url: gif_url.clone(),
                    preview_url: preview_url.clone(),
                    title: title.clone(),
                    created_at: String::new(),
                },
            );
        }
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            if is_fav {
                let _ = core.api().remove_favorite_gif(&gif_url).await;
            } else {
                let _ = core
                    .api()
                    .add_favorite_gif(&gif_url, preview_url.as_deref(), title.as_deref())
                    .await;
            }
            core.api().get_favorite_gifs().await.ok()
        });

        cx.spawn(async move |this, cx| {
            if let Ok(Some(favs)) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.favorite_gifs = favs;
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

fn is_message_mention(message: &Message, me: &User) -> bool {
    let lower = message.content.to_ascii_lowercase();
    let my_mention_id = format!("<@{}>", me.id);
    let my_at_name = format!("@{}", me.username.to_ascii_lowercase());
    lower.contains("@everyone")
        || lower.contains("@here")
        || message.content.contains(&my_mention_id)
        || (!me.username.is_empty() && lower.contains(&my_at_name))
}

fn sender_display_name(user: &User) -> &str {
    user.display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| user.username.trim())
}

fn truncate_notification_preview(content: &str, has_attachments: bool) -> String {
    const MAX_PREVIEW_CHARS: usize = 120;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return if has_attachments {
            "[Anexo]".to_string()
        } else {
            "Nova mensagem".to_string()
        };
    }
    let mut chars = trimmed.chars();
    let prefix: String = chars.by_ref().take(MAX_PREVIEW_CHARS).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn desktop_notification_for_core_event(
    ev: &CoreEvent,
    snap: &CoreSnapshot,
) -> Option<(String, String)> {
    let me = snap.current_user.as_ref()?;
    let my_id = me.id.as_str();

    match ev {
        CoreEvent::MessageReceived { channel_id, message } => {
            if message.author_id == my_id || !is_message_mention(message, me) {
                return None;
            }
            let author = sender_display_name(&message.author);
            let channel_name = snap
                .guilds
                .iter()
                .flat_map(|g| g.channels.iter())
                .find(|c| c.id == *channel_id)
                .map(|c| c.name.as_str());
            let title = match (author.is_empty(), channel_name) {
                (false, Some(ch)) => format!("{author} em #{ch}"),
                (false, None) => format!("{author} mencionou você"),
                (true, Some(ch)) => format!("Menção em #{ch}"),
                (true, None) => "Nova menção".to_string(),
            };
            let preview =
                truncate_notification_preview(&message.content, !message.attachments.is_empty());
            Some((title, preview))
        }
        CoreEvent::DmMessageReceived { message, .. } => {
            if message.author_id == my_id {
                return None;
            }
            let author = sender_display_name(&message.author);
            let title = if author.is_empty() {
                "Nova mensagem direta".to_string()
            } else {
                format!("DM de {author}")
            };
            let preview =
                truncate_notification_preview(&message.content, !message.attachments.is_empty());
            Some((title, preview))
        }
        CoreEvent::GroupMessageReceived { message, .. } => {
            if message.author_id == my_id {
                return None;
            }
            let author = sender_display_name(&message.author);
            let title = if author.is_empty() {
                "Nova mensagem em grupo".to_string()
            } else {
                format!("{author} (Grupo)")
            };
            let preview =
                truncate_notification_preview(&message.content, !message.attachments.is_empty());
            Some((title, preview))
        }
        _ => None,
    }
}

fn sound_for_core_event(
    ev: &CoreEvent,
    snap: &CoreSnapshot,
) -> Option<zerovc_media::NotificationSound> {
    use zerovc_media::NotificationSound;
    let me = snap.current_user.as_ref()?;
    let my_id = me.id.as_str();

    match ev {
        CoreEvent::MessageReceived { message, .. } => {
            if message.author_id == my_id {
                return None;
            }
            Some(if is_message_mention(message, me) {
                NotificationSound::Mention
            } else {
                NotificationSound::Message
            })
        }
        CoreEvent::DmMessageReceived { message, .. }
        | CoreEvent::GroupMessageReceived { message, .. } => {
            if message.author_id == my_id {
                return None;
            }
            Some(NotificationSound::Message)
        }
        CoreEvent::VoiceStateUpdated {
            action,
            channel_id,
            user_id,
            ..
        } => {
            if user_id == my_id {
                return None;
            }
            let active_ch = snap.active_voice_channel_id.as_deref()?;
            if active_ch != channel_id.as_str() {
                return None;
            }
            match action.as_str() {
                "join" | "joined" => Some(NotificationSound::UserJoinCall),
                "leave" | "left" => Some(NotificationSound::UserLeaveCall),
                _ => None,
            }
        }
        _ => None,
    }
}

enum RegisterAction {
    Authenticated,
    VerifyEmail(String),
    BackToLogin,
}

fn format_api_error(err: &ApiError) -> String {
    match err {
        ApiError::Http { message, .. } if !message.trim().is_empty() => message.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::truncate_notification_preview;

    #[test]
    fn notification_preview_truncates_utf8_safely() {
        let short = truncate_notification_preview("  olá mundo  ", false);
        assert_eq!(short, "olá mundo");

        let long_emoji = "😀".repeat(130);
        let truncated = truncate_notification_preview(&long_emoji, false);
        assert_eq!(truncated.chars().count(), 121);
        assert!(truncated.ends_with('…'));

        assert_eq!(truncate_notification_preview("   ", true), "[Anexo]");
        assert_eq!(truncate_notification_preview("", false), "Nova mensagem");
    }
}
