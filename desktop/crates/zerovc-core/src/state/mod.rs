mod e2ee;

use crate::api::{
    check_server_health, normalize_server_url, ApiClient, ApiError, ChannelPositionUpdate,
    SendMessageRequest, ServerHealthInfo, ToDeviceMessage, UpdateProfileRequest,
    UpdateVoiceStateRequest,
};
use crate::crypto::CallKeyManager;
use crate::events::CoreEvent;
use crate::storage::{LocalStore, TokenVault};
use crate::types::{
    ChannelReadState, CustomActivity, DMGroup, DMRoom, Friendship, Guild, LinkPreview, Message,
    MessageReaction, RegisteredGame, Role, ServerEmoji, User, UserSettings, UserStatus,
    VoiceJoinResponse, VoiceSession,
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
    call_key_manager: Arc<std::sync::Mutex<CallKeyManager>>,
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
        let resolved_base_url = base_url
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .or_else(|| store.get_server_url().ok().flatten());
        let api = ApiClient::new(vault.clone(), resolved_base_url.clone());
        let gateway = WsGateway::new(vault.clone(), resolved_base_url);

        Ok(Self {
            snapshot: Arc::new(RwLock::new(snapshot)),
            events_tx,
            api,
            vault,
            store,
            gateway,
            ws_task: Mutex::new(None),
            call_key_manager: Arc::new(std::sync::Mutex::new(CallKeyManager::new())),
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

    pub async fn server_url(&self) -> String {
        self.api.base_url().await
    }

    pub async fn set_server_url(&self, raw_url: &str) -> Result<String, String> {
        let normalized = normalize_server_url(raw_url)?;
        let current = self.api.base_url().await;
        self.store
            .set_server_url(&normalized)
            .map_err(|e| format!("Failed to persist server URL: {e}"))?;

        if current.trim_end_matches('/') != normalized.trim_end_matches('/') {
            self.stop_gateway().await;
            self.gateway.set_device_id(None).await;
            self.api.set_csrf_token(None).await;
            self.vault.set_token(None).await?;
            if let Ok(mut mgr) = self.call_key_manager.lock() {
                mgr.end_call();
            }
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
            self.api.set_base_url(normalized.clone()).await;
            self.gateway.set_base_url(normalized.clone()).await;
            self.emit(CoreEvent::AuthStateChanged {
                authenticated: false,
                user: None,
            });
        }

        Ok(normalized)
    }

    pub async fn check_server_health(&self, raw_url: &str) -> Result<ServerHealthInfo, ApiError> {
        check_server_health(raw_url).await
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
            snap.guilds = merge_guild_summaries(&snap.guilds, guilds);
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

        // Best-effort sync of persisted DB room keys into SQLite without blocking startup.
        let api_sync = self.api.clone();
        let store_sync = self.store.clone();
        let snapshot_sync = Arc::clone(&self.snapshot);
        let events_sync = self.events_tx.clone();
        tokio::spawn(async move {
            if e2ee::sync_room_keys(&api_sync, &store_sync, None).await > 0 {
                redecrypt_snapshot_messages(&snapshot_sync, &events_sync, &store_sync).await;
            }
        });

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

    pub async fn reorder_channels(
        &self,
        guild_id: &str,
        updates: &[ChannelPositionUpdate],
    ) -> Result<(), ApiError> {
        self.api.reorder_channels(guild_id, updates).await?;
        let updated_guild = {
            let mut snap = self.snapshot.write().await;
            if let Some(g) = snap.guilds.iter_mut().find(|g| g.id == guild_id) {
                for u in updates {
                    if let Some(ch) = g.channels.iter_mut().find(|c| c.id == u.id) {
                        ch.position = u.position;
                        if u.clear_category {
                            ch.category_id = None;
                        } else if u.category_id.is_some() {
                            ch.category_id = u.category_id.clone();
                        }
                    }
                }
                Some(g.clone())
            } else {
                None
            }
        };
        if let Some(g) = updated_guild {
            self.emit(CoreEvent::GuildUpdated(g));
        }
        Ok(())
    }

    pub async fn start_gateway(&self) {
        self.stop_gateway().await;
        let mut rx = self.gateway.connect().await;
        let snapshot = Arc::clone(&self.snapshot);
        let events_tx = self.events_tx.clone();
        let api = self.api.clone();
        let store = self.store.clone();
        let call_key_manager = Arc::clone(&self.call_key_manager);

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
                        apply_ws_event_to_state(
                            &snapshot,
                            &events_tx,
                            &api,
                            &store,
                            &call_key_manager,
                            ev,
                        )
                        .await;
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

    pub async fn logout(&self) -> Result<(), String> {
        let active_voice = self.snapshot.read().await.active_voice_channel_id.clone();
        if let Some(cid) = active_voice {
            let _ = self.api.leave_voice(&cid).await;
        }
        self.stop_gateway().await;
        self.gateway.set_device_id(None).await;
        let _ = self.api.logout().await;
        self.api.set_csrf_token(None).await;
        self.vault.set_token(None).await?;
        self.store
            .clear_e2ee_state()
            .map_err(|e| format!("Failed to clear E2EE state: {e}"))?;
        if let Ok(mut mgr) = self.call_key_manager.lock() {
            mgr.end_call();
        }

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
        let mut msgs = self
            .api
            .get_channel_messages(channel_id, limit, before)
            .await?;
        e2ee::decrypt_messages_with_sync(&self.api, &self.store, channel_id, &mut msgs).await;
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

    pub async fn load_dm_messages(
        &self,
        room_id: &str,
        limit: u32,
        before: Option<&str>,
    ) -> Result<Vec<Message>, ApiError> {
        let mut msgs = self.api.get_dm_messages(room_id, limit, before).await?;
        e2ee::decrypt_messages_with_sync(&self.api, &self.store, room_id, &mut msgs).await;
        let mut snap = self.snapshot.write().await;
        if before.is_none() {
            snap.dm_messages_by_room
                .insert(room_id.to_string(), msgs.clone());
        } else {
            let entry = snap
                .dm_messages_by_room
                .entry(room_id.to_string())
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

    pub async fn load_group_messages(
        &self,
        group_id: &str,
        limit: u32,
        before: Option<&str>,
    ) -> Result<Vec<Message>, ApiError> {
        let mut msgs = self
            .api
            .get_dm_group_messages(group_id, limit, before)
            .await?;
        e2ee::decrypt_messages_with_sync(&self.api, &self.store, group_id, &mut msgs).await;
        let mut snap = self.snapshot.write().await;
        if before.is_none() {
            snap.group_messages_by_group
                .insert(group_id.to_string(), msgs.clone());
        } else {
            let entry = snap
                .group_messages_by_group
                .entry(group_id.to_string())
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

    pub async fn decrypt_messages(&self, conversation_id: &str, msgs: &mut [Message]) {
        e2ee::decrypt_messages_with_sync(&self.api, &self.store, conversation_id, msgs).await;
    }

    /// Re-runs local Megolm decryption across all cached conversations (e.g. after restoring a
    /// cloud key backup or syncing keys via "Solicitar chave").
    pub async fn redecrypt_cached_messages(&self) -> usize {
        redecrypt_snapshot_messages(&self.snapshot, &self.events_tx, &self.store).await
    }

    async fn conversation_e2ee_state(&self, conv_type: &str, conv_id: &str) -> (bool, u32) {
        let snap = self.snapshot.read().await;
        match conv_type {
            "dm" => snap
                .dm_rooms
                .iter()
                .find(|r| r.id == conv_id)
                .map(|r| (r.e2ee_enabled, r.rotation_epoch.unwrap_or(1).max(1) as u32))
                .unwrap_or((false, 1)),
            "dm_group" => snap
                .dm_groups
                .iter()
                .find(|g| g.id == conv_id)
                .map(|g| (g.e2ee_enabled, g.rotation_epoch.unwrap_or(1).max(1) as u32))
                .unwrap_or((false, 1)),
            _ => snap
                .guilds
                .iter()
                .flat_map(|g| g.channels.iter())
                .find(|c| c.id == conv_id)
                .map(|c| {
                    (
                        c.e2ee_enabled.unwrap_or(false),
                        c.rotation_epoch.unwrap_or(1).max(1) as u32,
                    )
                })
                .unwrap_or((false, 1)),
        }
    }

    async fn mark_conversation_e2ee_enabled(&self, conv_type: &str, conv_id: &str) {
        let mut snap = self.snapshot.write().await;
        match conv_type {
            "dm" => {
                if let Some(r) = snap.dm_rooms.iter_mut().find(|r| r.id == conv_id) {
                    r.e2ee_enabled = true;
                }
            }
            "dm_group" => {
                if let Some(g) = snap.dm_groups.iter_mut().find(|g| g.id == conv_id) {
                    g.e2ee_enabled = true;
                }
            }
            _ => {
                for g in &mut snap.guilds {
                    if let Some(c) = g.channels.iter_mut().find(|c| c.id == conv_id) {
                        c.e2ee_enabled = Some(true);
                    }
                }
            }
        }
    }

    async fn dispatch_send_request(
        &self,
        conv_type: &str,
        conv_id: &str,
        req: &SendMessageRequest,
    ) -> Result<Message, ApiError> {
        match conv_type {
            "dm" => self.api.send_dm_message(conv_id, req).await,
            "dm_group" => self.api.send_dm_group_message(conv_id, req).await,
            _ => self.api.send_channel_message(conv_id, req).await,
        }
    }

    /// Sends a message to a guild channel, DM room, or DM group, automatically encrypting with
    /// Megolm when E2EE is enabled (or retrying once encrypted if the server responds 409 e2ee_required).
    pub async fn send_conversation_message(
        &self,
        conv_type: &str,
        conv_id: &str,
        req: SendMessageRequest,
    ) -> Result<Message, ApiError> {
        let (e2ee_enabled, epoch) = self.conversation_e2ee_state(conv_type, conv_id).await;
        let current_user_id = self
            .snapshot
            .read()
            .await
            .current_user
            .as_ref()
            .map(|u| u.id.clone());

        let (mut msg, plaintext_opt) = if e2ee_enabled {
            let (enc_req, plaintext) = e2ee::encrypt_send_request(
                &self.api,
                &self.store,
                current_user_id.as_deref(),
                conv_type,
                conv_id,
                epoch,
                req,
            )
            .await?;
            let sent = self.dispatch_send_request(conv_type, conv_id, &enc_req).await?;
            (sent, Some(plaintext))
        } else {
            match self.dispatch_send_request(conv_type, conv_id, &req).await {
                Ok(sent) => (sent, None),
                Err(err) if e2ee::is_e2ee_required_error(&err) => {
                    self.mark_conversation_e2ee_enabled(conv_type, conv_id).await;
                    let (enc_req, plaintext) = e2ee::encrypt_send_request(
                        &self.api,
                        &self.store,
                        current_user_id.as_deref(),
                        conv_type,
                        conv_id,
                        epoch,
                        req,
                    )
                    .await?;
                    let sent = self.dispatch_send_request(conv_type, conv_id, &enc_req).await?;
                    (sent, Some(plaintext))
                }
                Err(err) => return Err(err),
            }
        };

        if let Some(plaintext) = plaintext_opt {
            msg.content = plaintext;
            msg.decryption_status = Some("decrypted".to_string());
        } else {
            e2ee::decrypt_message_local(&self.store, &mut msg);
        }

        let mut snap = self.snapshot.write().await;
        match conv_type {
            "dm" => upsert_message(
                snap.dm_messages_by_room.entry(conv_id.to_string()).or_default(),
                msg.clone(),
            ),
            "dm_group" => upsert_message(
                snap.group_messages_by_group.entry(conv_id.to_string()).or_default(),
                msg.clone(),
            ),
            _ => upsert_message(
                snap.messages_by_channel.entry(conv_id.to_string()).or_default(),
                msg.clone(),
            ),
        }
        Ok(msg)
    }

    pub async fn remove_local_message(&self, conversation_id: &str, message_id: &str) {
        let mut snap = self.snapshot.write().await;
        if let Some(list) = snap.messages_by_channel.get_mut(conversation_id) {
            list.retain(|m| m.id != message_id);
        }
        if let Some(list) = snap.dm_messages_by_room.get_mut(conversation_id) {
            list.retain(|m| m.id != message_id);
        }
        if let Some(list) = snap.group_messages_by_group.get_mut(conversation_id) {
            list.retain(|m| m.id != message_id);
        }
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
        self.send_conversation_message("channel", channel_id, req).await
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
        self.send_conversation_message("dm", room_id, req).await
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
        self.send_conversation_message("dm_group", group_id, req).await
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

    /// Initializes or rotates an E2EE `CallKeyManager` key for a voice channel so
    /// `zerovc-gpui` can pass it into `MediaBridge::set_e2ee_key` on join.
    pub fn derive_e2ee_call_key(&self, channel_id: &str) -> Option<(Vec<u8>, u32)> {
        let cid = channel_id.trim();
        if cid.is_empty() {
            return None;
        }
        let my_device_id =
            e2ee::local_device_id(&self.store).unwrap_or_else(|| "local-device".to_string());
        let mut mgr = self.call_key_manager.lock().ok()?;
        let update = if mgr.call_id() == Some(cid) {
            if mgr.is_distributor() {
                mgr.rotate_key().ok()
            } else if mgr.current_key().is_some() {
                mgr.ratchet_in_place().ok()
            } else {
                mgr.start_call(cid, &my_device_id, &[]).ok().flatten()
            }
        } else if let Some(stored) = e2ee::load_stored_call_key(&self.store, cid) {
            let peers = if stored.sender_device_id != my_device_id {
                vec![stored.sender_device_id.clone()]
            } else {
                Vec::new()
            };
            match mgr.start_call(cid, &my_device_id, &peers).ok().flatten() {
                Some(u) => Some(u),
                None => mgr.handle_incoming_call_key(&stored).ok().flatten(),
            }
        } else {
            mgr.start_call(cid, &my_device_id, &[]).ok().flatten()
        }?;
        Some((update.key.to_vec(), update.key_index))
    }

    /// Rolls back local voice state and notifies the server to leave (for media connect failures).
    pub async fn rollback_voice_join(&self, channel_id: &str) {
        let _ = self.api.leave_voice(channel_id).await;
        if let Ok(mut mgr) = self.call_key_manager.lock() {
            if mgr.call_id() == Some(channel_id) {
                mgr.end_call();
            }
        }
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
        if let Ok(mut mgr) = self.call_key_manager.lock() {
            if mgr.call_id() == Some(cid.as_str()) {
                mgr.end_call();
            }
        }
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
            if let Some(m) = is_muted {
                snap.voice_muted = m;
            }
            if let Some(d) = is_deafened {
                snap.voice_deafened = d;
            }
            if let Some(s) = is_screensharing {
                snap.voice_screensharing = s;
            }
            let Some(cid) = snap.active_voice_channel_id.clone() else {
                return Ok(());
            };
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
        apply_ws_event_to_state(
            &self.snapshot,
            &self.events_tx,
            &self.api,
            &self.store,
            &self.call_key_manager,
            event,
        )
        .await;
    }
}

async fn apply_ws_event_to_state(
    snapshot: &Arc<RwLock<CoreSnapshot>>,
    events_tx: &broadcast::Sender<CoreEvent>,
    api: &ApiClient,
    store: &LocalStore,
    call_key_manager: &Arc<std::sync::Mutex<CallKeyManager>>,
    event: WsEvent,
) {
    match event {
        WsEvent::MessageCreate(mut msg) => {
            if let Some(cid) = msg.channel_id.clone() {
                if msg.encrypted {
                    e2ee::decrypt_messages_with_sync(api, store, &cid, std::slice::from_mut(&mut msg))
                        .await;
                }
                let mut snap = snapshot.write().await;
                upsert_message(snap.messages_by_channel.entry(cid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::MessageReceived {
                    channel_id: cid,
                    message: msg,
                });
            }
        }
        WsEvent::MessageUpdate(mut msg) => {
            if let Some(cid) = msg.channel_id.clone() {
                if msg.encrypted {
                    e2ee::decrypt_messages_with_sync(api, store, &cid, std::slice::from_mut(&mut msg))
                        .await;
                }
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
        WsEvent::MessageReactionAdd(data) | WsEvent::DmReactionAdd(data) => {
            if let (Some(mid), Some(uid), Some(emoji)) = (
                extract_str(&data, &["message_id", "id"]),
                extract_str(&data, &["user_id"]),
                extract_str(&data, &["emoji"]),
            ) {
                mutate_cached_message(snapshot, events_tx, &data, &mid, |m| {
                    apply_reaction(&mut m.reactions, &uid, &emoji, true);
                })
                .await;
            }
        }
        WsEvent::MessageReactionRemove(data) | WsEvent::DmReactionRemove(data) => {
            if let (Some(mid), Some(uid), Some(emoji)) = (
                extract_str(&data, &["message_id", "id"]),
                extract_str(&data, &["user_id"]),
                extract_str(&data, &["emoji"]),
            ) {
                mutate_cached_message(snapshot, events_tx, &data, &mid, |m| {
                    apply_reaction(&mut m.reactions, &uid, &emoji, false);
                })
                .await;
            }
        }
        WsEvent::MessagePin(data) => {
            if let Some(mid) = extract_str(&data, &["message_id", "id"]) {
                let pinned = data.get("is_pinned").and_then(|v| v.as_bool()).unwrap_or(true);
                mutate_cached_message(snapshot, events_tx, &data, &mid, |m| m.is_pinned = pinned)
                    .await;
            }
        }
        WsEvent::MessageUnpin(data) => {
            if let Some(mid) = extract_str(&data, &["message_id", "id"]) {
                let pinned = data.get("is_pinned").and_then(|v| v.as_bool()).unwrap_or(false);
                mutate_cached_message(snapshot, events_tx, &data, &mid, |m| m.is_pinned = pinned)
                    .await;
            }
        }
        WsEvent::DmMessageCreate(mut msg) => {
            if let Some(rid) = msg.dm_room_id.clone() {
                if msg.encrypted {
                    e2ee::decrypt_messages_with_sync(api, store, &rid, std::slice::from_mut(&mut msg))
                        .await;
                }
                let mut snap = snapshot.write().await;
                upsert_message(snap.dm_messages_by_room.entry(rid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::DmMessageReceived {
                    room_id: rid,
                    message: msg,
                });
            }
        }
        WsEvent::DmMessageUpdate(mut msg) => {
            if let Some(rid) = msg.dm_room_id.clone() {
                if msg.encrypted {
                    e2ee::decrypt_messages_with_sync(api, store, &rid, std::slice::from_mut(&mut msg))
                        .await;
                }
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
        WsEvent::GroupMessageCreate(mut msg) => {
            if let Some(gid) = msg.group_id.clone() {
                if msg.encrypted {
                    e2ee::decrypt_messages_with_sync(api, store, &gid, std::slice::from_mut(&mut msg))
                        .await;
                }
                let mut snap = snapshot.write().await;
                upsert_message(snap.group_messages_by_group.entry(gid.clone()).or_default(), msg.clone());
                let _ = events_tx.send(CoreEvent::GroupMessageReceived {
                    group_id: gid,
                    message: msg,
                });
            }
        }
        WsEvent::GroupMessageUpdate(mut msg) => {
            if let Some(gid) = msg.group_id.clone() {
                if msg.encrypted {
                    e2ee::decrypt_messages_with_sync(api, store, &gid, std::slice::from_mut(&mut msg))
                        .await;
                }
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
        WsEvent::GroupUpdate(data) => {
            if let Ok(group) = serde_json::from_value::<DMGroup>(data) {
                let mut snap = snapshot.write().await;
                if let Some(existing) = snap.dm_groups.iter_mut().find(|g| g.id == group.id) {
                    *existing = group;
                } else {
                    snap.dm_groups.push(group);
                }
                let _ = events_tx.send(CoreEvent::Hydrated);
            }
        }
        WsEvent::GroupLeave(data) => {
            if let Some(gid) = extract_str(&data, &["group_id", "id"]) {
                let mut snap = snapshot.write().await;
                snap.dm_groups.retain(|g| g.id != gid);
                snap.group_messages_by_group.remove(&gid);
                snap.read_states.remove(&gid);
                let _ = events_tx.send(CoreEvent::Hydrated);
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
        WsEvent::GuildMemberAdd(data) => {
            if let Some(gid) = extract_str(&data, &["guild_id"]) {
                let member_val = data
                    .get("member")
                    .or_else(|| data.get("user"))
                    .cloned()
                    .unwrap_or(data);
                if let Ok(member) = serde_json::from_value::<User>(member_val) {
                    let mut snap = snapshot.write().await;
                    if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == gid) {
                        if let Some(existing) = guild.members.iter_mut().find(|m| m.id == member.id) {
                            *existing = member;
                        } else {
                            guild.members.push(member);
                        }
                        let _ = events_tx.send(CoreEvent::GuildUpdated(guild.clone()));
                    }
                }
            }
        }
        WsEvent::GuildMemberUpdate(data) => {
            if let (Some(gid), Some(uid)) = (
                extract_str(&data, &["guild_id"]),
                extract_str(&data, &["user_id", "id"]),
            ) {
                let mut snap = snapshot.write().await;
                if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == gid) {
                    if let Some(member) = guild.members.iter_mut().find(|m| m.id == uid) {
                        if let Some(roles_val) = data.get("roles") {
                            if roles_val.is_null() {
                                member.roles = Some(Vec::new());
                            } else if let Ok(roles) =
                                serde_json::from_value::<Vec<Role>>(roles_val.clone())
                            {
                                member.roles = Some(roles);
                            }
                        }
                        if let Some(mu) = data.get("muted_until") {
                            member.muted_until = mu.as_str().map(str::to_string);
                        }
                        if let Some(st) = data
                            .get("status")
                            .and_then(|v| serde_json::from_value::<UserStatus>(v.clone()).ok())
                        {
                            member.status = st;
                        }
                        if let Some(dn) = data.get("display_name") {
                            member.display_name = dn.as_str().map(str::to_string);
                        }
                        if let Some(av) = data.get("avatar_url") {
                            member.avatar_url = av.as_str().map(str::to_string);
                        }
                        if let Some(cs) = data.get("custom_status") {
                            member.custom_status = cs.as_str().map(str::to_string);
                        }
                        let _ = events_tx.send(CoreEvent::GuildUpdated(guild.clone()));
                    }
                }
            }
        }
        WsEvent::GuildMemberRemove(data) | WsEvent::GuildBanAdd(data) => {
            if let (Some(gid), Some(uid)) = (
                extract_str(&data, &["guild_id"]),
                extract_str(&data, &["user_id", "id"]),
            ) {
                let mut snap = snapshot.write().await;
                if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == gid) {
                    guild.members.retain(|m| m.id != uid);
                    let _ = events_tx.send(CoreEvent::GuildUpdated(guild.clone()));
                }
            }
        }
        WsEvent::RoleCreate(data) | WsEvent::RoleUpdate(data) => {
            if let Ok(role) = serde_json::from_value::<Role>(data) {
                let mut snap = snapshot.write().await;
                if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == role.guild_id) {
                    if let Some(existing) = guild.roles.iter_mut().find(|r| r.id == role.id) {
                        *existing = role.clone();
                    } else {
                        guild.roles.push(role.clone());
                    }
                    for member in &mut guild.members {
                        if let Some(ref mut roles) = member.roles {
                            if let Some(mr) = roles.iter_mut().find(|r| r.id == role.id) {
                                *mr = role.clone();
                            }
                        }
                    }
                    let _ = events_tx.send(CoreEvent::GuildUpdated(guild.clone()));
                }
            }
        }
        WsEvent::RoleDelete(data) => {
            if let (Some(gid), Some(rid)) = (
                extract_str(&data, &["guild_id"]),
                extract_str(&data, &["id", "role_id"]),
            ) {
                let mut snap = snapshot.write().await;
                if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == gid) {
                    guild.roles.retain(|r| r.id != rid);
                    for member in &mut guild.members {
                        if let Some(ref mut roles) = member.roles {
                            roles.retain(|r| r.id != rid);
                        }
                    }
                    let _ = events_tx.send(CoreEvent::GuildUpdated(guild.clone()));
                }
            }
        }
        WsEvent::GuildEmojiCreate(data) | WsEvent::GuildEmojiUpdate(data) => {
            if let Ok(emoji) = serde_json::from_value::<ServerEmoji>(data) {
                let mut snap = snapshot.write().await;
                if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == emoji.guild_id) {
                    if let Some(existing) = guild.emojis.iter_mut().find(|e| e.id == emoji.id) {
                        *existing = emoji;
                    } else {
                        guild.emojis.push(emoji);
                    }
                    let _ = events_tx.send(CoreEvent::GuildUpdated(guild.clone()));
                }
            }
        }
        WsEvent::GuildEmojiDelete(data) => {
            if let (Some(gid), Some(eid)) = (
                extract_str(&data, &["guild_id"]),
                extract_str(&data, &["id", "emoji_id"]),
            ) {
                let mut snap = snapshot.write().await;
                if let Some(guild) = snap.guilds.iter_mut().find(|g| g.id == gid) {
                    guild.emojis.retain(|e| e.id != eid);
                    let _ = events_tx.send(CoreEvent::GuildUpdated(guild.clone()));
                }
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
        WsEvent::ChannelAck(data) => {
            if let Some(cid) = extract_str(&data, &["channel_id", "id"]) {
                let last_read = extract_str(&data, &["last_read_message_id", "message_id"]);
                let mut snap = snapshot.write().await;
                let uid = snap
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default();
                let entry = snap.read_states.entry(cid.clone()).or_insert_with(|| {
                    ChannelReadState {
                        user_id: uid,
                        channel_id: cid.clone(),
                        ..Default::default()
                    }
                });
                entry.unread_count = 0;
                if last_read.is_some() {
                    entry.last_read_message_id = last_read;
                }
                let channel_opt = snap
                    .guilds
                    .iter()
                    .flat_map(|g| g.channels.iter())
                    .find(|c| c.id == cid)
                    .cloned();
                if let Some(ch) = channel_opt {
                    let _ = events_tx.send(CoreEvent::ChannelUpdated(ch));
                } else {
                    let _ = events_tx.send(CoreEvent::Hydrated);
                }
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
        WsEvent::CallAccept(payload) => {
            let _ = events_tx.send(CoreEvent::CallEnded {
                reason: "accepted".to_string(),
                payload,
            });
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
            if let Ok(msg) =
                serde_json::from_value::<ToDeviceMessage>(payload.get("data").unwrap_or(&payload).clone())
            {
                let store_clone = store.clone();
                let msg_clone = msg.clone();
                let outcome = tokio::task::spawn_blocking(move || {
                    e2ee::process_to_device_message(&store_clone, &msg_clone)
                })
                .await
                .unwrap_or_default();

                if outcome.ack && !msg.id.trim().is_empty() {
                    let _ = api.e2ee_ack_to_device(&[msg.id]).await;
                }
                if let Some(ck) = outcome.call_key {
                    if let Ok(mut mgr) = call_key_manager.lock() {
                        if mgr.call_id() == Some(ck.call_id.as_str()) {
                            let _ = mgr.handle_incoming_call_key(&ck);
                        }
                    }
                }
                if outcome.room_key_added {
                    redecrypt_snapshot_messages(snapshot, events_tx, store).await;
                }
            }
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

fn apply_reaction(
    reactions: &mut Vec<MessageReaction>,
    user_id: &str,
    emoji: &str,
    is_add: bool,
) {
    let idx = reactions.iter().position(|r| r.emoji == emoji);
    if is_add {
        match idx {
            Some(i) => {
                let rx = &mut reactions[i];
                if !rx.user_ids.iter().any(|id| id == user_id) {
                    rx.user_ids.push(user_id.to_string());
                    rx.count += 1;
                }
            }
            None => reactions.push(MessageReaction {
                emoji: emoji.to_string(),
                count: 1,
                user_ids: vec![user_id.to_string()],
            }),
        }
    } else if let Some(i) = idx {
        let rx = &mut reactions[i];
        let prev_len = rx.user_ids.len();
        rx.user_ids.retain(|id| id != user_id);
        if rx.user_ids.is_empty() {
            reactions.remove(i);
        } else if rx.user_ids.len() < prev_len {
            rx.count = rx.count.saturating_sub(1);
        }
    }
}

async fn mutate_cached_message(
    snapshot: &Arc<RwLock<CoreSnapshot>>,
    events_tx: &broadcast::Sender<CoreEvent>,
    data: &Value,
    message_id: &str,
    mutator: impl FnOnce(&mut Message),
) {
    let mut snap = snapshot.write().await;
    if let Some(gid) = extract_str(data, &["group_id"]) {
        if let Some(msg) = snap
            .group_messages_by_group
            .get_mut(&gid)
            .and_then(|list| list.iter_mut().find(|m| m.id == message_id))
        {
            mutator(msg);
            let _ = events_tx.send(CoreEvent::GroupMessageUpdated {
                group_id: gid,
                message: msg.clone(),
            });
        }
    } else if let Some(rid) = extract_str(data, &["dm_room_id", "room_id"]) {
        if let Some(msg) = snap
            .dm_messages_by_room
            .get_mut(&rid)
            .and_then(|list| list.iter_mut().find(|m| m.id == message_id))
        {
            mutator(msg);
            let _ = events_tx.send(CoreEvent::DmMessageUpdated {
                room_id: rid,
                message: msg.clone(),
            });
        }
    } else if let Some(cid) = extract_str(data, &["channel_id"]) {
        if let Some(msg) = snap
            .messages_by_channel
            .get_mut(&cid)
            .and_then(|list| list.iter_mut().find(|m| m.id == message_id))
        {
            mutator(msg);
            let _ = events_tx.send(CoreEvent::MessageUpdated {
                channel_id: cid,
                message: msg.clone(),
            });
        }
    }
}

async fn redecrypt_snapshot_messages(
    snapshot: &Arc<RwLock<CoreSnapshot>>,
    events_tx: &broadcast::Sender<CoreEvent>,
    store: &LocalStore,
) -> usize {
    let mut decrypted = 0usize;
    {
        let mut snap_guard = snapshot.write().await;
        let snap = &mut *snap_guard;
        for list in snap
            .messages_by_channel
            .values_mut()
            .chain(snap.dm_messages_by_room.values_mut())
            .chain(snap.group_messages_by_group.values_mut())
        {
            for msg in list.iter_mut() {
                if msg.encrypted
                    && msg.decryption_status.as_deref() != Some("decrypted")
                    && e2ee::decrypt_message_local(store, msg)
                {
                    decrypted += 1;
                }
            }
        }
    }
    if decrypted > 0 {
        let _ = events_tx.send(CoreEvent::Hydrated);
    }
    decrypted
}

fn upsert_message(list: &mut Vec<Message>, mut msg: Message) {
    if let Some(existing) = list.iter_mut().find(|m| m.id == msg.id) {
        // Never overwrite an already-decrypted message with an undecrypted WS echo.
        if msg.encrypted
            && msg.content.trim().is_empty()
            && existing.decryption_status.as_deref() == Some("decrypted")
            && !existing.content.trim().is_empty()
        {
            msg.content = existing.content.clone();
            msg.decryption_status = existing.decryption_status.clone();
            if msg.reply_to_id.is_none() {
                msg.reply_to_id = existing.reply_to_id.clone();
            }
        }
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

fn merge_guild_summaries(existing: &[Guild], incoming: Vec<Guild>) -> Vec<Guild> {
    incoming
        .into_iter()
        .map(|mut guild| {
            if let Some(prev) = existing.iter().find(|g| g.id == guild.id) {
                if guild.members.is_empty() && !prev.members.is_empty() {
                    guild.members = prev.members.clone();
                }
                if guild.roles.is_empty() && !prev.roles.is_empty() {
                    guild.roles = prev.roles.clone();
                }
                if guild.channels.is_empty() && !prev.channels.is_empty() {
                    guild.channels = prev.channels.clone();
                }
                if guild.owner_id.is_empty() && !prev.owner_id.is_empty() {
                    guild.owner_id = prev.owner_id.clone();
                }
            }
            guild
        })
        .collect()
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

    #[tokio::test]
    async fn test_ws_reactions_pins_and_ack_update_snapshot() {
        let engine = test_engine();
        let mut rx = engine.subscribe();

        {
            let mut snap = engine.snapshot.write().await;
            snap.current_user = Some(User {
                id: "u1".to_string(),
                username: "alice".to_string(),
                ..Default::default()
            });
            snap.guilds.push(Guild {
                id: "g1".to_string(),
                name: "Test".to_string(),
                owner_id: "u1".to_string(),
                channels: vec![Channel {
                    id: "c1".to_string(),
                    guild_id: "g1".to_string(),
                    name: "general".to_string(),
                    channel_type: ChannelType::Text,
                    ..Default::default()
                }],
                ..Default::default()
            });
            snap.messages_by_channel.insert(
                "c1".to_string(),
                vec![Message {
                    id: "m1".to_string(),
                    channel_id: Some("c1".to_string()),
                    author_id: "u2".to_string(),
                    content: "hi".to_string(),
                    ..Default::default()
                }],
            );
            snap.dm_messages_by_room.insert(
                "r1".to_string(),
                vec![Message {
                    id: "dm1".to_string(),
                    dm_room_id: Some("r1".to_string()),
                    author_id: "u2".to_string(),
                    content: "yo".to_string(),
                    ..Default::default()
                }],
            );
            snap.read_states.insert(
                "c1".to_string(),
                ChannelReadState {
                    user_id: "u1".to_string(),
                    channel_id: "c1".to_string(),
                    last_read_message_id: None,
                    unread_count: 5,
                    updated_at: String::new(),
                },
            );
        }

        // Channel reaction add & remove
        engine
            .apply_ws_event(WsEvent::MessageReactionAdd(serde_json::json!({
                "channel_id": "c1",
                "message_id": "m1",
                "user_id": "u1",
                "emoji": "🔥"
            })))
            .await;
        assert!(matches!(
            rx.recv().await.unwrap(),
            CoreEvent::MessageUpdated { channel_id, message }
                if channel_id == "c1" && message.reactions.len() == 1 && message.reactions[0].count == 1
        ));

        engine
            .apply_ws_event(WsEvent::MessageReactionRemove(serde_json::json!({
                "channel_id": "c1",
                "message_id": "m1",
                "user_id": "u1",
                "emoji": "🔥"
            })))
            .await;
        assert!(engine.snapshot().await.messages_by_channel["c1"][0]
            .reactions
            .is_empty());
        let _ = rx.recv().await.unwrap();

        // DM reaction add + pin/unpin
        engine
            .apply_ws_event(WsEvent::DmReactionAdd(serde_json::json!({
                "dm_room_id": "r1",
                "message_id": "dm1",
                "user_id": "u2",
                "emoji": "👍"
            })))
            .await;
        engine
            .apply_ws_event(WsEvent::MessagePin(serde_json::json!({
                "room_id": "r1",
                "message_id": "dm1",
                "is_pinned": true
            })))
            .await;
        let dm = &engine.snapshot().await.dm_messages_by_room["r1"][0];
        assert_eq!(dm.reactions.len(), 1);
        assert!(dm.is_pinned);

        engine
            .apply_ws_event(WsEvent::MessageUnpin(serde_json::json!({
                "room_id": "r1",
                "message_id": "dm1",
                "is_pinned": false
            })))
            .await;
        assert!(!engine.snapshot().await.dm_messages_by_room["r1"][0].is_pinned);

        // Channel ack clears unread count
        engine
            .apply_ws_event(WsEvent::ChannelAck(serde_json::json!({
                "channel_id": "c1",
                "last_read_message_id": "m1"
            })))
            .await;
        let rs = &engine.snapshot().await.read_states["c1"];
        assert_eq!(rs.unread_count, 0);
        assert_eq!(rs.last_read_message_id.as_deref(), Some("m1"));
    }

    #[tokio::test]
    async fn test_ws_guild_group_and_call_accept_events() {
        let engine = test_engine();
        let mut rx = engine.subscribe();

        {
            let mut snap = engine.snapshot.write().await;
            snap.guilds.push(Guild {
                id: "g1".to_string(),
                name: "Guild".to_string(),
                owner_id: "u1".to_string(),
                ..Default::default()
            });
        }

        // Guild member add, update, remove / ban
        engine
            .apply_ws_event(WsEvent::GuildMemberAdd(serde_json::json!({
                "guild_id": "g1",
                "member": { "id": "u2", "username": "bob" }
            })))
            .await;
        assert_eq!(engine.snapshot().await.guilds[0].members.len(), 1);

        engine
            .apply_ws_event(WsEvent::GuildMemberUpdate(serde_json::json!({
                "guild_id": "g1",
                "user_id": "u2",
                "roles": [{ "id": "role1", "guild_id": "g1", "name": "Mod", "color": "#fff" }]
            })))
            .await;
        assert_eq!(
            engine.snapshot().await.guilds[0].members[0]
                .roles
                .as_ref()
                .map(|r| r.len()),
            Some(1)
        );

        // Role create, update, delete + emoji create, delete
        engine
            .apply_ws_event(WsEvent::RoleCreate(serde_json::json!({
                "id": "role1",
                "guild_id": "g1",
                "name": "Mod",
                "color": "#fff"
            })))
            .await;
        engine
            .apply_ws_event(WsEvent::GuildEmojiCreate(serde_json::json!({
                "id": "e1",
                "guild_id": "g1",
                "name": "wave",
                "image_url": "https://example.com/e1.png",
                "creator_id": "u1"
            })))
            .await;
        assert_eq!(engine.snapshot().await.guilds[0].roles.len(), 1);
        assert_eq!(engine.snapshot().await.guilds[0].emojis.len(), 1);

        engine
            .apply_ws_event(WsEvent::RoleDelete(serde_json::json!({
                "guild_id": "g1",
                "id": "role1"
            })))
            .await;
        engine
            .apply_ws_event(WsEvent::GuildEmojiDelete(serde_json::json!({
                "guild_id": "g1",
                "id": "e1"
            })))
            .await;
        engine
            .apply_ws_event(WsEvent::GuildBanAdd(serde_json::json!({
                "guild_id": "g1",
                "user_id": "u2"
            })))
            .await;
        let g = &engine.snapshot().await.guilds[0];
        assert!(g.roles.is_empty());
        assert!(g.emojis.is_empty());
        assert!(g.members.is_empty());

        // Group update + leave
        engine
            .apply_ws_event(WsEvent::GroupUpdate(serde_json::json!({
                "id": "grp1",
                "name": "Squad",
                "owner_id": "u1",
                "members": []
            })))
            .await;
        assert_eq!(engine.snapshot().await.dm_groups.len(), 1);
        engine
            .apply_ws_event(WsEvent::GroupLeave(serde_json::json!({ "group_id": "grp1" })))
            .await;
        assert!(engine.snapshot().await.dm_groups.is_empty());

        // CallAccept emits CallEnded to stop ringing
        while rx.try_recv().is_ok() {}
        engine
            .apply_ws_event(WsEvent::CallAccept(serde_json::json!({ "room_id": "r1" })))
            .await;
        assert!(matches!(
            rx.recv().await.unwrap(),
            CoreEvent::CallEnded { reason, .. } if reason == "accepted"
        ));
    }

    #[tokio::test]
    async fn test_derive_e2ee_call_key_initializes_rotates_and_clears() {
        let engine = test_engine();
        assert!(engine.derive_e2ee_call_key("").is_none());

        let (k1, idx1) = engine.derive_e2ee_call_key("vc-e2ee-1").unwrap();
        assert_eq!(k1.len(), 32);
        assert_eq!(idx1, 1);

        let (k2, idx2) = engine.derive_e2ee_call_key("vc-e2ee-1").unwrap();
        assert_eq!(k2.len(), 32);
        assert_eq!(idx2, 2);
        assert_ne!(k1, k2);

        engine.rollback_voice_join("vc-e2ee-1").await;
        let (k3, idx3) = engine.derive_e2ee_call_key("vc-e2ee-1").unwrap();
        assert_eq!(k3.len(), 32);
        assert_eq!(idx3, 1);
    }

    #[test]
    fn test_merge_guild_summaries_preserves_loaded_fields() {
        let existing = vec![Guild {
            id: "g1".to_string(),
            name: "Old Name".to_string(),
            owner_id: "u1".to_string(),
            members: vec![serde_json::from_value(serde_json::json!({
                "id": "u1",
                "username": "alice"
            }))
            .unwrap()],
            roles: vec![serde_json::from_value(serde_json::json!({
                "id": "r1",
                "guild_id": "g1",
                "name": "Admin",
                "color": "#fff"
            }))
            .unwrap()],
            channels: vec![serde_json::from_value(serde_json::json!({
                "id": "c1",
                "guild_id": "g1",
                "name": "geral",
                "type": "text"
            }))
            .unwrap()],
            ..Default::default()
        }];

        let incoming = vec![
            Guild {
                id: "g1".to_string(),
                name: "New Name".to_string(),
                owner_id: String::new(),
                ..Default::default()
            },
            Guild {
                id: "g2".to_string(),
                name: "Second".to_string(),
                owner_id: "u2".to_string(),
                ..Default::default()
            },
        ];

        let merged = merge_guild_summaries(&existing, incoming);
        assert_eq!(merged.len(), 2);

        let g1 = &merged[0];
        assert_eq!(g1.name, "New Name");
        assert_eq!(g1.owner_id, "u1");
        assert_eq!(g1.members.len(), 1);
        assert_eq!(g1.roles.len(), 1);
        assert_eq!(g1.channels.len(), 1);

        let g2 = &merged[1];
        assert_eq!(g2.id, "g2");
        assert_eq!(g2.owner_id, "u2");
        assert!(g2.members.is_empty());
        assert!(g2.roles.is_empty());
        assert!(g2.channels.is_empty());
    }
}
