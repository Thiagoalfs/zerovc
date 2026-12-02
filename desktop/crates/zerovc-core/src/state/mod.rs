use crate::api::{
    ApiClient, ApiError, SendMessageRequest, UpdateProfileRequest, UpdateVoiceStateRequest,
    DEFAULT_SERVER_URL,
};
use crate::auth::oauth;
use crate::events::CoreEvent;
use crate::storage::{LocalStore, TokenVault};
use crate::types::{
    ChannelReadState, CustomActivity, DMGroup, DMRoom, Friendship, Guild, LinkPreview, Message,
    RegisteredGame, User, UserSettings, UserStatus, VoiceJoinResponse, VoiceSession,
};
use crate::ws::{GatewaySignal, WsEvent, WsGateway};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{broadcast, Mutex, RwLock};
use tokio::task::JoinHandle;

const EVENT_CHANNEL_CAPACITY: usize = 512;

#[derive(Debug, Clone, Default)]
pub struct CoreSnapshot {
    pub current_user: Option<User>,
    pub guilds: Vec<Guild>,
    pub dm_rooms: Vec<DMRoom>,
    pub dm_groups: Vec<DMGroup>,
    pub friends: Vec<Friendship>,
    pub pending_friends: Vec<Friendship>,
    pub incoming_friends: Vec<Friendship>,
    pub messages_by_channel: HashMap<String, Vec<Message>>,
    pub dm_messages_by_room: HashMap<String, Vec<Message>>,
    pub group_messages_by_group: HashMap<String, Vec<Message>>,
    pub voice_states_by_channel: HashMap<String, Vec<VoiceSession>>,
    pub read_states: HashMap<String, ChannelReadState>,
    pub active_voice_channel_id: Option<String>,
    pub voice_muted: bool,
    pub voice_deafened: bool,
    pub voice_screensharing: bool,
    pub ws_connected: bool,
    pub settings: UserSettings,
    pub registered_games: Vec<RegisteredGame>,
}

#[derive(Debug, Clone)]
struct VoiceSnapshotBackup {
    active_voice_channel_id: Option<String>,
    voice_muted: bool,
    voice_deafened: bool,
    voice_screensharing: bool,
}

impl CoreSnapshot {
    fn backup_voice(&self) -> VoiceSnapshotBackup {
        VoiceSnapshotBackup {
            active_voice_channel_id: self.active_voice_channel_id.clone(),
            voice_muted: self.voice_muted,
            voice_deafened: self.voice_deafened,
            voice_screensharing: self.voice_screensharing,
        }
    }

    fn restore_voice(&mut self, backup: VoiceSnapshotBackup) {
        self.active_voice_channel_id = backup.active_voice_channel_id;
        self.voice_muted = backup.voice_muted;
        self.voice_deafened = backup.voice_deafened;
        self.voice_screensharing = backup.voice_screensharing;
    }
}

pub struct CoreEngine {
    snapshot: Arc<RwLock<CoreSnapshot>>,
    events_tx: broadcast::Sender<CoreEvent>,
    api: ApiClient,
    vault: TokenVault,
    store: LocalStore,
    gateway: WsGateway,
    ws_task: Mutex<Option<JoinHandle<()>>>,
}

impl CoreEngine {
    pub async fn new(app_data_dir: PathBuf, base_url: Option<String>) -> Result<Self, String> {
        let vault = TokenVault::new();
        vault.init_storage(app_data_dir.clone()).await;

        let store = LocalStore::open(&app_data_dir.join("zerovc.db"))
            .map_err(|e| format!("Failed to open SQLite store: {e}"))?;
        let migrated_path = app_data_dir.join("migrated_settings.json");
        if let Err(e) = store.import_migrated_settings(&migrated_path) {
            tracing::warn!("Failed to import migrated_settings.json: {e}");
        }

        Self::from_parts(vault, store, base_url)
    }

    pub fn from_parts(
        vault: TokenVault,
        store: LocalStore,
        base_url: Option<String>,
    ) -> Result<Self, String> {
        let settings = store
            .load_user_settings()
            .map_err(|e| format!("Failed to load settings: {e}"))?;
        let registered_games = store
            .list_games()
            .map_err(|e| format!("Failed to load registered games: {e}"))?;

        let snapshot = CoreSnapshot {
            settings,
            registered_games,
            ..Default::default()
        };

        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let api = ApiClient::new(vault.clone(), base_url.clone());
        let gateway = WsGateway::new(vault.clone(), base_url);

        Ok(Self {
            snapshot: Arc::new(RwLock::new(snapshot)),
            events_tx,
            api,
            vault,
            store,
            gateway,
            ws_task: Mutex::new(None),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.events_tx.subscribe()
    }

    pub async fn snapshot(&self) -> CoreSnapshot {
        self.snapshot.read().await.clone()
    }

    pub fn api(&self) -> &ApiClient {
        &self.api
    }

    pub fn vault(&self) -> &TokenVault {
        &self.vault
    }

    pub fn store(&self) -> &LocalStore {
        &self.store
    }

    pub fn gateway(&self) -> &WsGateway {
        &self.gateway
    }

    fn emit(&self, event: CoreEvent) {
        let _ = self.events_tx.send(event);
    }

    pub async fn hydrate(&self) -> Result<(), ApiError> {
        let (me_res, guilds_res, dms_res, groups_res, friends_res) = tokio::join!(
            self.api.me(),
            self.api.list_guilds(),
            self.api.list_dm_rooms(),
            self.api.list_dm_groups(),
            self.api.list_friends(),
        );

        let user = me_res?;
        let guilds = guilds_res?;
        let dm_rooms = dms_res.unwrap_or_default();
        let dm_groups = groups_res.unwrap_or_default();
        let friends_resp = friends_res.unwrap_or_default();

        {
            let mut snap = self.snapshot.write().await;
            snap.current_user = Some(user.clone());
            snap.guilds = guilds;
            snap.dm_rooms = dm_rooms;
            snap.dm_groups = dm_groups;
            snap.friends = friends_resp.friends;
            snap.pending_friends = friends_resp.pending;
            snap.incoming_friends = friends_resp.incoming;
        }

        self.emit(CoreEvent::AuthStateChanged {
            authenticated: true,
            user: Some(user),
        });
        self.emit(CoreEvent::Hydrated);
        self.start_gateway().await;
        Ok(())
    }

    /// Fetches full guild details (`members`, `roles`, `channels`, `emojis`) via `GET /api/guilds/{id}`
    /// and merges them into the cached guild snapshot so `MemberList` and permissions stay populated.
    pub async fn fetch_guild_details(&self, guild_id: &str) -> Result<Guild, ApiError> {
        let full = self.api.get_guild(guild_id).await?;
        {
            let mut snap = self.snapshot.write().await;
            if let Some(existing) = snap.guilds.iter_mut().find(|g| g.id == full.id) {
                *existing = full.clone();
            } else {
                snap.guilds.push(full.clone());
            }
        }
        self.emit(CoreEvent::GuildUpdated(full.clone()));
        Ok(full)
    }

    pub async fn start_gateway(&self) {
        self.stop_gateway().await;
        let mut rx = self.gateway.connect().await;
        let snapshot = Arc::clone(&self.snapshot);
        let events_tx = self.events_tx.clone();

        let handle = tokio::spawn(async move {
            while let Some(signal) = rx.recv().await {
                match signal {
                    GatewaySignal::Connected { reconnected } => {
                        snapshot.write().await.ws_connected = true;
                        let _ = events_tx.send(CoreEvent::GatewayConnected { reconnected });
                    }
                    GatewaySignal::Disconnected => {
                        snapshot.write().await.ws_connected = false;
                        let _ = events_tx.send(CoreEvent::GatewayDisconnected);
                    }
                    GatewaySignal::Event(ev) => {
                        apply_ws_event_to_state(&snapshot, &events_tx, ev).await;
                    }
                }
            }
        });
        *self.ws_task.lock().await = Some(handle);
    }

    pub async fn stop_gateway(&self) {
        self.gateway.disconnect().await;
        if let Some(handle) = self.ws_task.lock().await.take() {
            handle.abort();
        }
        self.snapshot.write().await.ws_connected = false;
    }

    pub async fn login_with_browser(&self, mode: Option<&str>) -> Result<User, String> {
        let base_url = self.api.base_url().await;
        let server_url = if base_url.is_empty() {
            DEFAULT_SERVER_URL.to_string()
        } else {
            base_url
        };

        let code = oauth::start_browser_login(&server_url, mode).await?;
        let auth = self
            .api
            .exchange_desktop_code(&code)
            .await
            .map_err(|e| e.to_string())?;
        self.vault.set_token(Some(auth.token)).await?;
        self.hydrate().await.map_err(|e| e.to_string())?;
        Ok(auth.user)
    }

    pub async fn logout(&self) -> Result<(), String> {
        let active_voice = self.snapshot.read().await.active_voice_channel_id.clone();
        if let Some(cid) = active_voice {
            let _ = self.api.leave_voice(&cid).await;
        }
        self.stop_gateway().await;
        let _ = self.api.logout().await;
        self.api.set_csrf_token(None).await;
        self.vault.set_token(None).await?;

        {
            let mut snap = self.snapshot.write().await;
            let settings = snap.settings.clone();
            let games = snap.registered_games.clone();
            *snap = CoreSnapshot {
                settings,
                registered_games: games,
                ..Default::default()
            };
        }

        self.emit(CoreEvent::AuthStateChanged {
            authenticated: false,
            user: None,
        });
        Ok(())
    }

    pub async fn load_channel_messages(
        &self,
        channel_id: &str,
        limit: u32,
        before: Option<&str>,
    ) -> Result<Vec<Message>, ApiError> {
        let msgs = self
            .api
            .get_channel_messages(channel_id, limit, before)
            .await?;
        let mut snap = self.snapshot.write().await;
        if before.is_none() {
            snap.messages_by_channel
                .insert(channel_id.to_string(), msgs.clone());
        } else {
            let entry = snap
                .messages_by_channel
                .entry(channel_id.to_string())
                .or_default();
            let mut combined = msgs.clone();
            for m in entry.drain(..) {
                if !combined.iter().any(|x| x.id == m.id) {
                    combined.push(m);
                }
            }
            *entry = combined;
        }
        Ok(msgs)
    }

    pub async fn send_channel_message(
        &self,
        channel_id: &str,
        content: &str,
        reply_to_id: Option<String>,
    ) -> Result<Message, ApiError> {
        let req = SendMessageRequest {
            content: content.to_string(),
            reply_to_id,
            ..Default::default()
        };
        let msg = self.api.send_channel_message(channel_id, &req).await?;
        let mut snap = self.snapshot.write().await;
        upsert_message(
            snap.messages_by_channel
                .entry(channel_id.to_string())
                .or_default(),
            msg.clone(),
        );
        Ok(msg)
    }

    pub async fn send_dm_message(
        &self,
        room_id: &str,
        content: &str,
        reply_to_id: Option<String>,
    ) -> Result<Message, ApiError> {
        let req = SendMessageRequest {
            content: content.to_string(),
            reply_to_id,
            ..Default::default()
        };
        let msg = self.api.send_dm_message(room_id, &req).await?;
        let mut snap = self.snapshot.write().await;
        upsert_message(
            snap.dm_messages_by_room
                .entry(room_id.to_string())
                .or_default(),
            msg.clone(),
        );
        Ok(msg)
    }

    pub async fn send_group_message(
        &self,
        group_id: &str,
        content: &str,
        reply_to_id: Option<String>,
    ) -> Result<Message, ApiError> {
        let req = SendMessageRequest {
            content: content.to_string(),
            reply_to_id,
            ..Default::default()
        };
        let msg = self.api.send_dm_group_message(group_id, &req).await?;
        let mut snap = self.snapshot.write().await;
        upsert_message(
            snap.group_messages_by_group
                .entry(group_id.to_string())
                .or_default(),
            msg.clone(),
        );
        Ok(msg)
    }

    /// Joins a voice channel with optimistic snapshot update and automatic rollback on failure.
    pub async fn join_voice(
        &self,
        channel_id: &str,
        is_muted: bool,
        is_deafened: bool,
    ) -> Result<VoiceJoinResponse, ApiError> {
        let backup = {
            let mut snap = self.snapshot.write().await;
            let b = snap.backup_voice();
            snap.active_voice_channel_id = Some(channel_id.to_string());
            snap.voice_muted = is_muted;
            snap.voice_deafened = is_deafened;
            snap.voice_screensharing = false;
            b
        };

        if let Some(prev_id) = &backup.active_voice_channel_id {
            if prev_id != channel_id {
                let _ = self.api.leave_voice(prev_id).await;
            }
        }

        match self
            .api
            .join_voice(channel_id, Some(is_muted), Some(is_deafened))
            .await
        {
            Ok(resp) => {
                self.emit(CoreEvent::VoiceJoined(resp.clone()));
                Ok(resp)
            }
            Err(err) => {
                self.snapshot.write().await.restore_voice(backup);
                self.emit(CoreEvent::Error {
                    context: "join_voice".to_string(),
                    message: err.to_string(),
                });
                Err(err)
            }
        }
    }

    /// Rolls back local voice state and notifies the server to leave (for media connect failures).
    pub async fn rollback_voice_join(&self, channel_id: &str) {
        let _ = self.api.leave_voice(channel_id).await;
        let mut snap = self.snapshot.write().await;
        if snap.active_voice_channel_id.as_deref() == Some(channel_id) {
            snap.active_voice_channel_id = None;
            snap.voice_screensharing = false;
        }
        self.emit(CoreEvent::VoiceLeft {
            channel_id: channel_id.to_string(),
        });
    }

    pub async fn leave_voice(&self) -> Result<(), ApiError> {
        let channel_id = {
            let mut snap = self.snapshot.write().await;
            let cid = snap.active_voice_channel_id.take();
            snap.voice_screensharing = false;
            cid
        };

        let Some(cid) = channel_id else {
            return Ok(());
        };
        let res = self.api.leave_voice(&cid).await;
        self.emit(CoreEvent::VoiceLeft { channel_id: cid });
        res
    }

    pub async fn update_voice_state(
        &self,
        is_muted: Option<bool>,
        is_deafened: Option<bool>,
        is_screensharing: Option<bool>,
    ) -> Result<(), ApiError> {
        let (channel_id, backup) = {
            let mut snap = self.snapshot.write().await;
            let b = snap.backup_voice();
            let Some(cid) = snap.active_voice_channel_id.clone() else {
                return Ok(());
            };
            if let Some(m) = is_muted {
                snap.voice_muted = m;
            }
            if let Some(d) = is_deafened {
                snap.voice_deafened = d;
            }
            if let Some(s) = is_screensharing {
                snap.voice_screensharing = s;
            }
            (cid, b)
        };

        let req = UpdateVoiceStateRequest {
            is_muted,
            is_deafened,
            is_screensharing,
        };
        if let Err(err) = self.api.update_voice_state(&channel_id, &req).await {
            self.snapshot.write().await.restore_voice(backup);
            return Err(err);
        }
        Ok(())
    }

    pub async fn update_presence(
        &self,
        status: Option<UserStatus>,
        custom_status: Option<String>,
        custom_activity: Option<Option<CustomActivity>>,
    ) -> Result<User, ApiError> {
        let req = UpdateProfileRequest {
            status,
            custom_status,
            custom_activity,
            ..Default::default()
        };
        let user = self.api.update_profile(&req).await?;
        self.snapshot.write().await.current_user = Some(user.clone());
        self.emit(CoreEvent::UserUpdated(user.clone()));
        Ok(user)
    }

    pub async fn update_settings(&self, settings: UserSettings) -> Result<(), String> {
        self.store
            .save_user_settings(&settings)
            .map_err(|e| e.to_string())?;
        self.snapshot.write().await.settings = settings.clone();
        self.emit(CoreEvent::SettingsChanged(settings));
        Ok(())
    }

    pub async fn get_link_preview(&self, target_url: &str) -> Result<LinkPreview, ApiError> {
        self.api.get_link_preview(target_url).await
    }

    pub async fn apply_ws_event(&self, event: WsEvent) {
        apply_ws_event_to_state(&self.snapshot, &self.events_tx, event).await;
    }
}

async fn apply_ws_event_to_state(
    snapshot: &Arc<RwLock<CoreSnapshot>>,
    events_tx: &broadcast::Sender<CoreEvent>,
    event: WsEvent,
) {
    match event {
        WsEvent::MessageCreate(msg) => {
            if let Some(cid) = msg.channel_id.clone() {
                let mut snap = snapshot.write().await;
                upsert_message(snap.messages_by_channel.entry(cid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::MessageReceived {
                    channel_id: cid,
                    message: msg,
                });
            }
        }
        WsEvent::MessageUpdate(msg) => {
            if let Some(cid) = msg.channel_id.clone() {
                let mut snap = snapshot.write().await;
                upsert_message(snap.messages_by_channel.entry(cid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::MessageUpdated {
                    channel_id: cid,
                    message: msg,
                });
            }
        }
        WsEvent::MessageDelete(data) => {
            if let (Some(cid), Some(mid)) = (extract_str(&data, &["channel_id"]), extract_str(&data, &["message_id", "id"])) {
                let mut snap = snapshot.write().await;
                if let Some(list) = snap.messages_by_channel.get_mut(&cid) {
                    list.retain(|m| m.id != mid);
                }
                let _ = events_tx.send(CoreEvent::MessageDeleted {
                    channel_id: cid,
                    message_id: mid,
                });
            }
        }
        WsEvent::DmMessageCreate(msg) => {
            if let Some(rid) = msg.dm_room_id.clone() {
                let mut snap = snapshot.write().await;
                upsert_message(snap.dm_messages_by_room.entry(rid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::DmMessageReceived {
                    room_id: rid,
                    message: msg,
                });
            }
        }
        WsEvent::DmMessageUpdate(msg) => {
            if let Some(rid) = msg.dm_room_id.clone() {
                let mut snap = snapshot.write().await;
                upsert_message(snap.dm_messages_by_room.entry(rid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::DmMessageUpdated {
                    room_id: rid,
                    message: msg,
                });
            }
        }
        WsEvent::DmMessageDelete(data) => {
            if let (Some(rid), Some(mid)) = (extract_str(&data, &["dm_room_id", "room_id"]), extract_str(&data, &["message_id", "id"])) {
                let mut snap = snapshot.write().await;
                if let Some(list) = snap.dm_messages_by_room.get_mut(&rid) {
                    list.retain(|m| m.id != mid);
                }
                let _ = events_tx.send(CoreEvent::DmMessageDeleted {
                    room_id: rid,
                    message_id: mid,
                });
            }
        }
        WsEvent::GroupMessageCreate(msg) => {
            if let Some(gid) = msg.group_id.clone() {
                let mut snap = snapshot.write().await;
                upsert_message(snap.group_messages_by_group.entry(gid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::GroupMessageReceived {
                    group_id: gid,
                    message: msg,
                });
            }
        }
        WsEvent::GroupMessageUpdate(msg) => {
            if let Some(gid) = msg.group_id.clone() {
                let mut snap = snapshot.write().await;
                upsert_message(snap.group_messages_by_group.entry(gid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::GroupMessageUpdated {
                    group_id: gid,
                    message: msg,
                });
            }
        }
        WsEvent::GroupMessageDelete(data) => {
            if let (Some(gid), Some(mid)) = (extract_str(&data, &["group_id"]), extract_str(&data, &["message_id", "id"])) {
                let mut snap = snapshot.write().await;
                if let Some(list) = snap.group_messages_by_group.get_mut(&gid) {
                    list.retain(|m| m.id != mid);
                }
                let _ = events_tx.send(CoreEvent::GroupMessageDeleted {
                    group_id: gid,
                    message_id: mid,
                });
            }
        }
        WsEvent::VoiceStateUpdate(vs) => {
            let mut snap = snapshot.write().await;
            match vs.action.as_str() {
                "join" | "update" => {
                    if let Some(session) = vs.session {
                        let cid = session.channel_id.clone();
                        let uid = session.user_id.clone();
                        let list = snap.voice_states_by_channel.entry(cid.clone()).or_default();
                        if let Some(existing) = list.iter_mut().find(|s| s.user_id == uid) {
                            *existing = session.clone();
                        } else {
                            list.push(session.clone());
                        }
                        if snap.current_user.as_ref().map(|u| &u.id) == Some(&uid) {
                            snap.active_voice_channel_id = Some(cid.clone());
                            snap.voice_muted = session.is_muted;
                            snap.voice_deafened = session.is_deafened;
                            snap.voice_screensharing = session.is_screensharing;
                        }
                        let _ = events_tx.send(CoreEvent::VoiceStateUpdated {
                            action: vs.action,
                            channel_id: cid,
                            user_id: uid,
                            session: Some(session),
                        });
                    }
                }
                "leave" => {
                    if let (Some(cid), Some(uid)) = (vs.channel_id, vs.user_id) {
                        if let Some(list) = snap.voice_states_by_channel.get_mut(&cid) {
                            list.retain(|s| s.user_id != uid);
                        }
                        if snap.current_user.as_ref().map(|u| &u.id) == Some(&uid)
                            && snap.active_voice_channel_id.as_deref() == Some(cid.as_str())
                        {
                            snap.active_voice_channel_id = None;
                            snap.voice_screensharing = false;
                        }
                        let _ = events_tx.send(CoreEvent::VoiceStateUpdated {
                            action: vs.action,
                            channel_id: cid,
                            user_id: uid,
                            session: None,
                        });
                    }
                }
                _ => {}
            }
        }
        WsEvent::GuildCreate(guild) => {
            let mut snap = snapshot.write().await;
            if let Some(existing) = snap.guilds.iter_mut().find(|g| g.id == guild.id) {
                *existing = guild.clone();
            } else {
                snap.guilds.push(guild.clone());
            }
            let _ = events_tx.send(CoreEvent::GuildUpdated(guild));
        }
        WsEvent::GuildUpdate(data) => {
            if let Ok(guild) = serde_json::from_value::<Guild>(data) {
                let mut snap = snapshot.write().await;
                if let Some(existing) = snap.guilds.iter_mut().find(|g| g.id == guild.id) {
                    *existing = guild.clone();
                }
                let _ = events_tx.send(CoreEvent::GuildUpdated(guild));
            }
        }
        WsEvent::GuildDelete(data) => {
            if let Some(gid) = extract_str(&data, &["guild_id", "id"]) {
                let mut snap = snapshot.write().await;
                snap.guilds.retain(|g| g.id != gid);
                let _ = events_tx.send(CoreEvent::GuildDeleted { guild_id: gid });
            }
        }
        WsEvent::ChannelCreate(ch) => {
            let mut snap = snapshot.write().await;
            if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == ch.guild_id) {
                if !guild.channels.iter().any(|c| c.id == ch.id) {
                    guild.channels.push(ch.clone());
                }
            }
            let _ = events_tx.send(CoreEvent::ChannelCreated(ch));
        }
        WsEvent::ChannelUpdate(ch) => {
            let mut snap = snapshot.write().await;
            if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == ch.guild_id) {
                if let Some(existing) = guild.channels.iter_mut().find(|c| c.id == ch.id) {
                    *existing = ch.clone();
                }
            }
            let _ = events_tx.send(CoreEvent::ChannelUpdated(ch));
        }
        WsEvent::ChannelDelete(data) => {
            if let (Some(gid), Some(cid)) = (extract_str(&data, &["guild_id"]), extract_str(&data, &["id", "channel_id"])) {
                let mut snap = snapshot.write().await;
                if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == gid) {
                    guild.channels.retain(|c| c.id != cid);
                }
                snap.messages_by_channel.remove(&cid);
                snap.voice_states_by_channel.remove(&cid);
                let _ = events_tx.send(CoreEvent::ChannelDeleted {
                    guild_id: gid,
                    channel_id: cid,
                });
            }
        }
        WsEvent::UserUpdate(data) | WsEvent::PresenceUpdate(data) => {
            apply_user_presence_patch(snapshot, events_tx, &data).await;
        }
        WsEvent::TypingStart { channel_id, user_id } => {
            let _ = events_tx.send(CoreEvent::TypingStarted {
                channel_id,
                user_id,
            });
        }
        WsEvent::FriendRequestCreate(_) | WsEvent::FriendRequestUpdate(_) => {
            let _ = events_tx.send(CoreEvent::FriendUpdated);
        }
        WsEvent::CallIncoming(payload) => {
            let _ = events_tx.send(CoreEvent::CallIncoming { payload });
        }
        WsEvent::CallReject(payload) => {
            let _ = events_tx.send(CoreEvent::CallEnded {
                reason: "rejected".to_string(),
                payload,
            });
        }
        WsEvent::CallLeave(payload) => {
            let _ = events_tx.send(CoreEvent::CallEnded {
                reason: "left".to_string(),
                payload,
            });
        }
        WsEvent::SessionRevoked(_) => {
            let _ = events_tx.send(CoreEvent::SessionRevoked);
        }
        WsEvent::E2eeToDevice(payload) => {
            let _ = events_tx.send(CoreEvent::E2eeToDevice { payload });
        }
        WsEvent::E2eeRosterUpdate(payload) => {
            let _ = events_tx.send(CoreEvent::E2eeRosterUpdated { payload });
        }
        WsEvent::E2eeRotationRequired(data) => {
            if let Some(cid) = extract_str(&data, &["conversation_id", "channel_id"]) {
                let ctype = extract_str(&data, &["conversation_type"]).or_else(|| {
                    if data.get("channel_id").is_some() {
                        Some("channel".to_string())
                    } else {
                        None
                    }
                });
                let epoch = data
                    .get("epoch")
                    .or_else(|| data.get("new_epoch"))
                    .and_then(|v| v.as_i64())
                    .map(|n| n as i32);
                let _ = events_tx.send(CoreEvent::E2eeRotationRequired {
                    conversation_id: cid,
                    conversation_type: ctype,
                    epoch,
                });
            }
        }
        _ => {}
    }
}

async fn apply_user_presence_patch(
    snapshot: &Arc<RwLock<CoreSnapshot>>,
    events_tx: &broadcast::Sender<CoreEvent>,
    data: &Value,
) {
    let Some(user_id) = extract_str(data, &["id", "user_id"]) else {
        return;
    };
    let status = data
        .get("status")
        .and_then(|v| serde_json::from_value::<UserStatus>(v.clone()).ok());
    let custom_status = data
        .get("custom_status")
        .and_then(|v| v.as_str().map(str::to_string));
    let custom_activity = data.get("custom_activity").map(|v| {
        if v.is_null() {
            None
        } else {
            serde_json::from_value::<CustomActivity>(v.clone()).ok()
        }
    });

    let mut snap = snapshot.write().await;
    let patch_user = |u: &mut User| {
        if let Some(st) = status {
            u.status = st;
        }
        if data.get("custom_status").is_some() {
            u.custom_status = custom_status.clone();
        }
        if let Some(ref act) = custom_activity {
            u.custom_activity = act.clone();
        }
        if let Some(dn) = data.get("display_name").and_then(|v| v.as_str()) {
            u.display_name = Some(dn.to_string());
        }
        if let Some(av) = data.get("avatar_url").and_then(|v| v.as_str()) {
            u.avatar_url = Some(av.to_string());
        }
    };

    if let Some(ref mut me) = snap.current_user {
        if me.id == user_id {
            patch_user(me);
        }
    }
    for guild in &mut snap.guilds {
        for member in &mut guild.members {
            if member.id == user_id {
                patch_user(member);
            }
        }
    }
    for room in &mut snap.dm_rooms {
        if room.recipient.id == user_id {
            patch_user(&mut room.recipient);
        }
    }

    let _ = events_tx.send(CoreEvent::PresenceUpdated {
        user_id,
        status: status.unwrap_or(UserStatus::Online),
        custom_status,
        custom_activity: custom_activity.flatten(),
    });
}

fn upsert_message(list: &mut Vec<Message>, msg: Message) {
    if let Some(existing) = list.iter_mut().find(|m| m.id == msg.id) {
        *existing = msg;
    } else {
        list.push(msg);
    }
}

fn extract_str(val: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = val.get(*k).and_then(|v| v.as_str()) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Channel, ChannelType};
    use crate::ws::VoiceStateEventData;

    fn test_engine() -> CoreEngine {
        let vault = TokenVault::new();
        let store = LocalStore::open_in_memory().unwrap();
        CoreEngine::from_parts(vault, store, Some("http://127.0.0.1:9".to_string())).unwrap()
    }

    #[tokio::test]
    async fn test_ws_event_updates_snapshot_and_emits_events() {
        let engine = test_engine();
        let mut rx = engine.subscribe();

        {
            let mut snap = engine.snapshot.write().await;
            snap.current_user = Some(User {
                id: "u1".to_string(),
                username: "alice".to_string(),
                status: UserStatus::Online,
                ..Default::default()
            });
            snap.guilds.push(Guild {
                id: "g1".to_string(),
                name: "Test Guild".to_string(),
                owner_id: "u1".to_string(),
                channels: vec![Channel {
                    id: "c1".to_string(),
                    guild_id: "g1".to_string(),
                    name: "general".to_string(),
                    channel_type: ChannelType::Text,
                    ..Default::default()
                }],
                members: vec![User {
                    id: "u2".to_string(),
                    username: "bob".to_string(),
                    status: UserStatus::Offline,
                    ..Default::default()
                }],
                ..Default::default()
            });
        }

        // Message create + update + delete
        let msg = Message {
            id: "m1".to_string(),
            channel_id: Some("c1".to_string()),
            author_id: "u2".to_string(),
            content: "hello".to_string(),
            ..Default::default()
        };
        engine.apply_ws_event(WsEvent::MessageCreate(msg)).await;
        assert_eq!(
            engine
                .snapshot()
                .await
                .messages_by_channel
                .get("c1")
                .map(|v| v[0].content.as_str()),
            Some("hello")
        );
        assert!(matches!(
            rx.recv().await.unwrap(),
            CoreEvent::MessageReceived { channel_id, .. } if channel_id == "c1"
        ));

        // Voice join via WS
        engine
            .apply_ws_event(WsEvent::VoiceStateUpdate(VoiceStateEventData {
                action: "join".to_string(),
                channel_id: Some("v1".to_string()),
                user_id: Some("u1".to_string()),
                session: Some(VoiceSession {
                    id: "vs1".to_string(),
                    channel_id: "v1".to_string(),
                    user_id: "u1".to_string(),
                    is_muted: true,
                    ..Default::default()
                }),
                forced: None,
            }))
            .await;
        let snap = engine.snapshot().await;
        assert_eq!(snap.active_voice_channel_id.as_deref(), Some("v1"));
        assert!(snap.voice_muted);
        assert_eq!(snap.voice_states_by_channel.get("v1").unwrap().len(), 1);

        // Presence update
        engine
            .apply_ws_event(WsEvent::PresenceUpdate(serde_json::json!({
                "user_id": "u2",
                "status": "dnd",
                "custom_status": "coding"
            })))
            .await;
        let snap = engine.snapshot().await;
        assert_eq!(snap.guilds[0].members[0].status, UserStatus::Dnd);
        assert_eq!(
            snap.guilds[0].members[0].custom_status.as_deref(),
            Some("coding")
        );
    }

    #[tokio::test]
    async fn test_join_voice_rolls_back_on_api_failure() {
        let engine = test_engine();
        {
            let mut snap = engine.snapshot.write().await;
            snap.active_voice_channel_id = Some("prev-vc".to_string());
            snap.voice_muted = false;
            snap.voice_deafened = true;
        }

        let res = engine.join_voice("new-vc", true, false).await;
        assert!(res.is_err());

        let snap = engine.snapshot().await;
        assert_eq!(snap.active_voice_channel_id.as_deref(), Some("prev-vc"));
        assert!(!snap.voice_muted);
        assert!(snap.voice_deafened);
    }

    #[tokio::test]
    async fn test_update_settings_persists_and_updates_snapshot() {
        let engine = test_engine();
        let mut settings = UserSettings::default();
        settings.theme = "light".to_string();
        settings.chat_font_size = 18;
        engine.update_settings(settings.clone()).await.unwrap();

        assert_eq!(engine.snapshot().await.settings, settings);
        assert_eq!(engine.store().load_user_settings().unwrap(), settings);
    }
}
