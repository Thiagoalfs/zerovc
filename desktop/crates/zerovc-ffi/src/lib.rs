//! `zerovc-ffi`: UniFFI bindings exposing `zerovc-core` to Kotlin/Android (and other foreign hosts).

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use thiserror::Error;
use tokio::runtime::{Builder, Runtime};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use zerovc_core::api::{ApiError, LoginOutcome};
use zerovc_core::crypto::decrypt_backup_with_recovery_key;
use zerovc_core::crypto::recovery::DEFAULT_BACKUP_SALT;
use zerovc_core::events::CoreEvent;
use zerovc_core::state::CoreEngine;
use zerovc_core::storage::{LocalStore, SecretStore, TokenVault};
use zerovc_core::types::{Channel, ChannelType, DMRoom, Guild, Message, User, UserStatus};
use zerovc_core::updater::{check_manifest_for_platform, UpdateManifest, UPDATER_ENDPOINT};

uniffi::setup_scaffolding!();

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, Error, uniffi::Error)]
pub enum FfiError {
    #[error("HTTP {status}: {detail}")]
    Http {
        status: u16,
        detail: String,
        requires_2fa: bool,
        upgrade_required: bool,
    },
    #[error("Storage error: {detail}")]
    Storage { detail: String },
    #[error("Runtime error: {detail}")]
    Runtime { detail: String },
    #[error("E2EE error: {detail}")]
    E2ee { detail: String },
    #[error("Network error: {detail}")]
    Network { detail: String },
    #[error("Callback error: {detail}")]
    Callback { detail: String },
}

impl From<ApiError> for FfiError {
    fn from(err: ApiError) -> Self {
        match err {
            ApiError::Http {
                status,
                message,
                requires_2fa,
                upgrade_required,
                ..
            } => Self::Http {
                status,
                detail: message,
                requires_2fa,
                upgrade_required,
            },
            ApiError::InvalidPathSegment => Self::Http {
                status: 400,
                detail: "Invalid path segment".to_string(),
                requires_2fa: false,
                upgrade_required: false,
            },
            ApiError::Network(e) => Self::Network {
                detail: e.to_string(),
            },
            ApiError::Json(e) => Self::Runtime {
                detail: e.to_string(),
            },
        }
    }
}

impl From<uniffi::UnexpectedUniFFICallbackError> for FfiError {
    fn from(err: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Callback {
            detail: err.reason,
        }
    }
}

// ---------------------------------------------------------------------------
// Foreign traits (implemented in Kotlin / Android)
// ---------------------------------------------------------------------------

#[uniffi::export(with_foreign)]
pub trait FfiSecretStore: Send + Sync {
    fn load(&self) -> Option<String>;
    fn save(&self, token: Option<String>) -> Result<(), FfiError>;
}

struct SecretStoreAdapter(Arc<dyn FfiSecretStore>);

impl SecretStore for SecretStoreAdapter {
    fn load(&self) -> Option<String> {
        self.0.load()
    }

    fn save(&self, token: Option<&str>) -> Result<(), String> {
        self.0
            .save(token.map(str::to_string))
            .map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiEventKind {
    AuthStateChanged,
    Hydrated,
    GatewayConnected,
    GatewayDisconnected,
    MessageReceived,
    MessageUpdated,
    MessageDeleted,
    DmMessageReceived,
    DmMessageUpdated,
    DmMessageDeleted,
    GroupMessageReceived,
    GroupMessageUpdated,
    GroupMessageDeleted,
    GuildUpdated,
    GuildDeleted,
    ChannelCreated,
    ChannelUpdated,
    ChannelDeleted,
    VoiceStateUpdated,
    VoiceJoined,
    VoiceLeft,
    PresenceUpdated,
    UserUpdated,
    TypingStarted,
    FriendUpdated,
    CallIncoming,
    CallEnded,
    SessionRevoked,
    E2eeToDevice,
    E2eeRosterUpdated,
    E2eeRotationRequired,
    SettingsChanged,
    Error,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiCoreEvent {
    pub kind: FfiEventKind,
    pub payload_json: String,
}

#[uniffi::export(with_foreign)]
pub trait FfiEventListener: Send + Sync {
    fn on_event(&self, event: FfiCoreEvent);
}

fn map_core_event(event: &CoreEvent) -> FfiCoreEvent {
    let kind = match event {
        CoreEvent::AuthStateChanged { .. } => FfiEventKind::AuthStateChanged,
        CoreEvent::Hydrated => FfiEventKind::Hydrated,
        CoreEvent::GatewayConnected { .. } => FfiEventKind::GatewayConnected,
        CoreEvent::GatewayDisconnected => FfiEventKind::GatewayDisconnected,
        CoreEvent::MessageReceived { .. } => FfiEventKind::MessageReceived,
        CoreEvent::MessageUpdated { .. } => FfiEventKind::MessageUpdated,
        CoreEvent::MessageDeleted { .. } => FfiEventKind::MessageDeleted,
        CoreEvent::DmMessageReceived { .. } => FfiEventKind::DmMessageReceived,
        CoreEvent::DmMessageUpdated { .. } => FfiEventKind::DmMessageUpdated,
        CoreEvent::DmMessageDeleted { .. } => FfiEventKind::DmMessageDeleted,
        CoreEvent::GroupMessageReceived { .. } => FfiEventKind::GroupMessageReceived,
        CoreEvent::GroupMessageUpdated { .. } => FfiEventKind::GroupMessageUpdated,
        CoreEvent::GroupMessageDeleted { .. } => FfiEventKind::GroupMessageDeleted,
        CoreEvent::GuildUpdated(_) => FfiEventKind::GuildUpdated,
        CoreEvent::GuildDeleted { .. } => FfiEventKind::GuildDeleted,
        CoreEvent::ChannelCreated(_) => FfiEventKind::ChannelCreated,
        CoreEvent::ChannelUpdated(_) => FfiEventKind::ChannelUpdated,
        CoreEvent::ChannelDeleted { .. } => FfiEventKind::ChannelDeleted,
        CoreEvent::VoiceStateUpdated { .. } => FfiEventKind::VoiceStateUpdated,
        CoreEvent::VoiceJoined(_) => FfiEventKind::VoiceJoined,
        CoreEvent::VoiceLeft { .. } => FfiEventKind::VoiceLeft,
        CoreEvent::PresenceUpdated { .. } => FfiEventKind::PresenceUpdated,
        CoreEvent::UserUpdated(_) => FfiEventKind::UserUpdated,
        CoreEvent::TypingStarted { .. } => FfiEventKind::TypingStarted,
        CoreEvent::FriendUpdated => FfiEventKind::FriendUpdated,
        CoreEvent::CallIncoming { .. } => FfiEventKind::CallIncoming,
        CoreEvent::CallEnded { .. } => FfiEventKind::CallEnded,
        CoreEvent::SessionRevoked => FfiEventKind::SessionRevoked,
        CoreEvent::E2eeToDevice { .. } => FfiEventKind::E2eeToDevice,
        CoreEvent::E2eeRosterUpdated { .. } => FfiEventKind::E2eeRosterUpdated,
        CoreEvent::E2eeRotationRequired { .. } => FfiEventKind::E2eeRotationRequired,
        CoreEvent::SettingsChanged(_) => FfiEventKind::SettingsChanged,
        CoreEvent::Error { .. } => FfiEventKind::Error,
    };
    let payload_json = serde_json::to_string(event).unwrap_or_else(|_| "{}".to_string());
    FfiCoreEvent { kind, payload_json }
}

// ---------------------------------------------------------------------------
// Data models exported to Kotlin
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiUser {
    pub id: String,
    pub username: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub banner_url: Option<String>,
    pub bio: Option<String>,
    pub status: String,
    pub custom_status: Option<String>,
    pub two_factor_enabled: bool,
    pub e2ee_backup_enabled: bool,
    pub email_verified: bool,
}

impl From<User> for FfiUser {
    fn from(u: User) -> Self {
        let status = match u.status {
            UserStatus::Online => "online",
            UserStatus::Idle => "idle",
            UserStatus::Dnd => "dnd",
            UserStatus::Offline => "offline",
        }
        .to_string();
        Self {
            id: u.id,
            username: u.username,
            display_name: u.display_name,
            email: u.email,
            avatar_url: u.avatar_url,
            banner_url: u.banner_url,
            bio: u.bio,
            status,
            custom_status: u.custom_status,
            two_factor_enabled: u.two_factor_enabled.unwrap_or(false),
            e2ee_backup_enabled: u.e2ee_backup_enabled.unwrap_or(false),
            email_verified: u.email_verified.unwrap_or(false),
        }
    }
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum FfiLoginOutcome {
    Authenticated { user: FfiUser },
    Requires2fa { twofa_challenge: String },
    RequiresEmailVerification { email: String, message: String },
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiRegisterResult {
    pub requires_verification: bool,
    pub email: Option<String>,
    pub user: Option<FfiUser>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiGuild {
    pub id: String,
    pub name: String,
    pub icon_url: Option<String>,
    pub banner_url: Option<String>,
    pub owner_id: String,
    pub member_count: u32,
    pub channel_count: u32,
}

impl From<Guild> for FfiGuild {
    fn from(g: Guild) -> Self {
        Self {
            id: g.id,
            name: g.name,
            icon_url: g.icon_url,
            banner_url: g.banner_url,
            owner_id: g.owner_id,
            member_count: g.members.len() as u32,
            channel_count: g.channels.len() as u32,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiChannel {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    pub channel_type: String,
    pub category_id: Option<String>,
    pub topic: Option<String>,
    pub position: i32,
    pub e2ee_enabled: bool,
    pub voice_user_count: u32,
}

impl From<Channel> for FfiChannel {
    fn from(c: Channel) -> Self {
        let channel_type = match c.channel_type {
            ChannelType::Text => "text",
            ChannelType::Voice => "voice",
            ChannelType::Category => "category",
        }
        .to_string();
        Self {
            id: c.id,
            guild_id: c.guild_id,
            name: c.name,
            channel_type,
            category_id: c.category_id,
            topic: c.topic,
            position: c.position,
            e2ee_enabled: c.e2ee_enabled.unwrap_or(false),
            voice_user_count: c.voice_sessions.map(|v| v.len() as u32).unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiDmRoom {
    pub id: String,
    pub recipient: FfiUser,
    pub e2ee_enabled: bool,
    pub last_message_preview: Option<String>,
    pub created_at: String,
}

impl From<DMRoom> for FfiDmRoom {
    fn from(dm: DMRoom) -> Self {
        Self {
            id: dm.id,
            recipient: dm.recipient.into(),
            e2ee_enabled: dm.e2ee_enabled,
            last_message_preview: dm.last_message.map(|m| m.content),
            created_at: dm.created_at,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiMessage {
    pub id: String,
    pub channel_id: Option<String>,
    pub dm_room_id: Option<String>,
    pub group_id: Option<String>,
    pub author_id: String,
    pub author: FfiUser,
    pub content: String,
    pub reply_to_id: Option<String>,
    pub created_at: String,
    pub is_edited: bool,
    pub is_pinned: bool,
    pub encrypted: bool,
    pub decryption_status: Option<String>,
    pub attachments_json: String,
}

impl From<Message> for FfiMessage {
    fn from(m: Message) -> Self {
        let attachments_json =
            serde_json::to_string(&m.attachments).unwrap_or_else(|_| "[]".to_string());
        Self {
            id: m.id,
            channel_id: m.channel_id,
            dm_room_id: m.dm_room_id,
            group_id: m.group_id,
            author_id: m.author_id,
            author: m.author.into(),
            content: m.content,
            reply_to_id: m.reply_to_id,
            created_at: m.created_at,
            is_edited: m.is_edited,
            is_pinned: m.is_pinned,
            encrypted: m.encrypted,
            decryption_status: m.decryption_status,
            attachments_json,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiVoiceConnection {
    pub livekit_url: String,
    pub token: String,
    pub screenshare_token: Option<String>,
    pub room_name: String,
    pub e2ee_enabled: bool,
    pub e2ee_key_base64: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiServerHealth {
    pub status: String,
    pub version: Option<String>,
    pub require_email_verification: Option<bool>,
    pub normalized_url: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiUpdateInfo {
    pub version: String,
    pub notes: Option<String>,
    pub url: String,
    pub signature: String,
}

// ---------------------------------------------------------------------------
// ZeroVcClient
// ---------------------------------------------------------------------------

#[derive(uniffi::Object)]
pub struct ZeroVcClient {
    rt: Runtime,
    engine: Arc<CoreEngine>,
    listener_task: Mutex<Option<JoinHandle<()>>>,
}

#[uniffi::export]
impl ZeroVcClient {
    #[uniffi::constructor]
    pub fn new(
        data_dir: String,
        base_url: String,
        secret_store: Arc<dyn FfiSecretStore>,
        listener: Arc<dyn FfiEventListener>,
    ) -> Result<Arc<Self>, FfiError> {
        let rt = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("zerovc-ffi")
            .build()
            .map_err(|e| FfiError::Runtime {
                detail: format!("Failed to initialize tokio runtime: {e}"),
            })?;

        let dir = PathBuf::from(&data_dir);
        std::fs::create_dir_all(&dir).map_err(|e| FfiError::Storage {
            detail: format!("Failed to create data_dir '{data_dir}': {e}"),
        })?;

        let vault = TokenVault::with_secret_store(Arc::new(SecretStoreAdapter(secret_store)));
        let store = LocalStore::open(&dir.join("zerovc.db")).map_err(|e| FfiError::Storage {
            detail: format!("Failed to open SQLite store: {e}"),
        })?;

        let normalized_url = {
            let trimmed = base_url.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        };

        let engine = Arc::new(
            CoreEngine::from_parts(vault, store, normalized_url).map_err(|e| FfiError::Storage {
                detail: e,
            })?,
        );

        let mut rx = engine.subscribe();
        let listener_task = rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => listener.on_event(map_core_event(&ev)),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!("FfiEventListener lagged, skipped {skipped} events");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        Ok(Arc::new(Self {
            rt,
            engine,
            listener_task: Mutex::new(Some(listener_task)),
        }))
    }

    // ---- Server ----

    pub fn get_server_url(&self) -> String {
        self.rt.block_on(self.engine.server_url())
    }

    pub fn set_server_url(&self, url: String) -> Result<String, FfiError> {
        self.rt
            .block_on(self.engine.set_server_url(&url))
            .map_err(|detail| FfiError::Runtime { detail })
    }

    pub fn check_server_health(&self, url: String) -> Result<FfiServerHealth, FfiError> {
        let info = self.rt.block_on(self.engine.check_server_health(&url))?;
        Ok(FfiServerHealth {
            status: info.status,
            version: info.version,
            require_email_verification: info.require_email_verification,
            normalized_url: info.normalized_url,
        })
    }

    // ---- Auth ----

    pub fn has_saved_session(&self) -> bool {
        self.rt.block_on(self.engine.vault().has_token())
    }

    pub fn login(
        &self,
        email: String,
        password: String,
        code: Option<String>,
        twofa_challenge: Option<String>,
    ) -> Result<FfiLoginOutcome, FfiError> {
        let outcome = self.rt.block_on(self.engine.api().login(
            &email,
            &password,
            code.as_deref(),
            twofa_challenge.as_deref(),
        ))?;

        Ok(match outcome {
            LoginOutcome::Authenticated(auth) => FfiLoginOutcome::Authenticated {
                user: auth.user.into(),
            },
            LoginOutcome::Requires2FA { twofa_challenge } => {
                FfiLoginOutcome::Requires2fa { twofa_challenge }
            }
            LoginOutcome::RequiresEmailVerification { email, message } => {
                FfiLoginOutcome::RequiresEmailVerification { email, message }
            }
        })
    }

    pub fn register(
        &self,
        username: String,
        email: String,
        password: String,
    ) -> Result<FfiRegisterResult, FfiError> {
        let res = self
            .rt
            .block_on(self.engine.api().register(&username, &email, &password))?;
        if let Some(tok) = res.token.as_deref().filter(|t| !t.trim().is_empty()) {
            let _ = self
                .rt
                .block_on(self.engine.vault().set_token(Some(tok.to_string())));
        }
        Ok(FfiRegisterResult {
            requires_verification: res.requires_verification,
            email: res.email,
            user: res.user.map(Into::into),
        })
    }

    pub fn verify_email(&self, email: String, code: String) -> Result<FfiUser, FfiError> {
        let auth = self
            .rt
            .block_on(self.engine.api().verify_email(&email, &code))?;
        Ok(auth.user.into())
    }

    pub fn resend_verification(&self, email: String) -> Result<(), FfiError> {
        self.rt
            .block_on(self.engine.api().resend_verification(&email))?;
        Ok(())
    }

    pub fn forgot_password(&self, email: String) -> Result<(), FfiError> {
        self.rt
            .block_on(self.engine.api().forgot_password(&email))?;
        Ok(())
    }

    pub fn verify_reset_token(&self, email: String, code: String) -> Result<(), FfiError> {
        self.rt
            .block_on(self.engine.api().verify_reset_token(&email, &code))?;
        Ok(())
    }

    pub fn reset_password(
        &self,
        email: String,
        code: String,
        new_password: String,
    ) -> Result<(), FfiError> {
        self.rt
            .block_on(
                self.engine
                    .api()
                    .reset_password(&email, &code, &new_password),
            )?;
        Ok(())
    }

    pub fn logout(&self) -> Result<(), FfiError> {
        self.rt
            .block_on(self.engine.logout())
            .map_err(|e| FfiError::Runtime { detail: e })
    }

    // ---- Session & Data ----

    pub fn bootstrap_session(&self) -> Result<(), FfiError> {
        self.rt.block_on(self.engine.hydrate())?;
        Ok(())
    }

    pub fn connect_ws(&self) {
        self.rt.block_on(self.engine.start_gateway());
    }

    pub fn disconnect_ws(&self) {
        self.rt.block_on(self.engine.stop_gateway());
    }

    pub fn get_current_user(&self) -> Option<FfiUser> {
        self.rt
            .block_on(self.engine.snapshot())
            .current_user
            .map(Into::into)
    }

    pub fn list_guilds(&self) -> Vec<FfiGuild> {
        self.rt
            .block_on(self.engine.snapshot())
            .guilds
            .into_iter()
            .map(Into::into)
            .collect()
    }

    pub fn list_channels(&self, guild_id: String) -> Vec<FfiChannel> {
        let snap = self.rt.block_on(self.engine.snapshot());
        snap.guilds
            .into_iter()
            .find(|g| g.id == guild_id)
            .map(|g| g.channels.into_iter().map(Into::into).collect())
            .unwrap_or_default()
    }

    pub fn list_dm_channels(&self) -> Vec<FfiDmRoom> {
        self.rt
            .block_on(self.engine.snapshot())
            .dm_rooms
            .into_iter()
            .map(Into::into)
            .collect()
    }

    pub fn list_messages(
        &self,
        channel_id: String,
        before_id: Option<String>,
    ) -> Result<Vec<FfiMessage>, FfiError> {
        let msgs = self.rt.block_on(self.engine.load_channel_messages(
            &channel_id,
            50,
            before_id.as_deref(),
        ))?;
        Ok(msgs.into_iter().map(Into::into).collect())
    }

    pub fn send_message(
        &self,
        channel_id: String,
        content: String,
        reply_to_id: Option<String>,
    ) -> Result<FfiMessage, FfiError> {
        let msg = self.rt.block_on(self.engine.send_channel_message(
            &channel_id,
            &content,
            reply_to_id,
        ))?;
        Ok(msg.into())
    }

    pub fn send_dm_message(&self, dm_id: String, content: String) -> Result<FfiMessage, FfiError> {
        let msg = self
            .rt
            .block_on(self.engine.send_dm_message(&dm_id, &content, None))?;
        Ok(msg.into())
    }

    pub fn join_invite(&self, code: String) -> Result<String, FfiError> {
        let guild_id = self.rt.block_on(self.engine.api().join_invite(&code))?;
        let _ = self.rt.block_on(self.engine.fetch_guild_details(&guild_id));
        Ok(guild_id)
    }

    // ---- E2EE / Recovery ----

    pub fn restore_recovery_key(&self, recovery_key: String) -> Result<u32, FfiError> {
        let engine = Arc::clone(&self.engine);
        let restored = self.rt.block_on(async move {
            let backup_val = engine.api().e2ee_get_backup().await?;
            let (ciphertext, iv, salt) = extract_backup_envelope(&backup_val)
                .filter(|(ct, iv, _)| !ct.is_empty() && !iv.is_empty())
                .ok_or_else(|| FfiError::E2ee {
                    detail: "Nenhum backup de chaves encontrado na sua conta.".to_string(),
                })?;

            let rk = Zeroizing::new(recovery_key);
            let sessions = tokio::task::spawn_blocking(move || {
                decrypt_backup_with_recovery_key(&ciphertext, &iv, &salt, &rk).map_err(|_| {
                    FfiError::E2ee {
                        detail: "Chave de recuperação incorreta ou backup corrompido.".to_string(),
                    }
                })
            })
            .await
            .map_err(|e| FfiError::Runtime {
                detail: format!("Backup decrypt task failed: {e}"),
            })??;

            let mut count = 0u32;
            for item in &sessions {
                if !item.conversation_id.is_empty()
                    && !item.session_id.is_empty()
                    && !item.session_key.is_empty()
                {
                    if let Ok(bytes) = serde_json::to_vec(item).map(Zeroizing::new) {
                        if engine
                            .store()
                            .e2ee_set("megolm_inbound", &item.session_id, &bytes)
                            .is_ok()
                        {
                            count += 1;
                        }
                    }
                }
            }

            if count > 0 {
                let _ = engine.redecrypt_cached_messages().await;
            }

            Ok::<u32, FfiError>(count)
        })?;

        Ok(restored)
    }

    pub fn has_e2ee_ready(&self) -> bool {
        let store = self.engine.store();
        let has_identity = store
            .e2ee_get("olm_account", "identity")
            .ok()
            .flatten()
            .is_some();
        let has_inbound = store
            .e2ee_list_entries("megolm_inbound")
            .map(|e| !e.is_empty())
            .unwrap_or(false);
        has_identity || has_inbound
    }

    // ---- Voice (LiveKit) ----

    pub fn join_voice_channel(&self, channel_id: String) -> Result<FfiVoiceConnection, FfiError> {
        let resp = self
            .rt
            .block_on(self.engine.join_voice(&channel_id, false, false))?;
        let e2ee_enabled = resp.e2ee_enabled.unwrap_or(false);
        let e2ee_key_base64 = if e2ee_enabled {
            self.engine
                .derive_e2ee_call_key(&channel_id)
                .map(|(key, _idx)| BASE64.encode(key))
        } else {
            None
        };
        Ok(FfiVoiceConnection {
            livekit_url: resp.livekit_url,
            token: resp.token,
            screenshare_token: resp.screenshare_token,
            room_name: resp.room_name,
            e2ee_enabled,
            e2ee_key_base64,
        })
    }

    pub fn leave_voice_channel(&self) -> Result<(), FfiError> {
        self.rt.block_on(self.engine.leave_voice())?;
        Ok(())
    }

    // ---- Updates ----

    pub fn check_android_update(
        &self,
        current_version: String,
    ) -> Result<Option<FfiUpdateInfo>, FfiError> {
        self.rt.block_on(async move {
            let client = reqwest::Client::builder()
                .https_only(true)
                .timeout(std::time::Duration::from_secs(30))
                .user_agent(format!("ZeroVC-Android/{current_version}"))
                .build()
                .map_err(|e| FfiError::Network {
                    detail: e.to_string(),
                })?;

            let resp = client
                .get(UPDATER_ENDPOINT)
                .send()
                .await
                .map_err(|e| FfiError::Network {
                    detail: e.to_string(),
                })?;

            if !resp.status().is_success() {
                return Err(FfiError::Http {
                    status: resp.status().as_u16(),
                    detail: format!("HTTP {} ao consultar atualizações", resp.status()),
                    requires_2fa: false,
                    upgrade_required: false,
                });
            }

            let manifest: UpdateManifest =
                resp.json().await.map_err(|e| FfiError::Runtime {
                    detail: format!("Manifesto latest.json inválido: {e}"),
                })?;

            let update =
                check_manifest_for_platform(&manifest, &current_version, "android-arm64")
                    .or_else(|e| Err(FfiError::Runtime { detail: e }))?
                    .or_else(|| {
                        check_manifest_for_platform(&manifest, &current_version, "android")
                            .ok()
                            .flatten()
                    });

            Ok(update.map(|u| FfiUpdateInfo {
                version: u.version,
                notes: u.notes,
                url: u.url,
                signature: u.signature,
            }))
        })
    }
}

impl Drop for ZeroVcClient {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.listener_task.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

fn extract_backup_envelope(val: &Value) -> Option<(String, String, String)> {
    let backup = val.get("backup").unwrap_or(val);
    let ciphertext = backup
        .get("ciphertext")
        .or_else(|| backup.get("backup_ciphertext"))
        .or_else(|| val.get("ciphertext"))
        .or_else(|| val.get("backup_ciphertext"))
        .and_then(Value::as_str)?
        .to_string();
    let iv = backup
        .get("iv")
        .or_else(|| val.get("iv"))
        .and_then(Value::as_str)?
        .to_string();
    let salt = backup
        .get("salt")
        .or_else(|| val.get("salt"))
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_BACKUP_SALT)
        .to_string();
    Some((ciphertext, iv, salt))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MemorySecretStore(Mutex<Option<String>>);

    impl FfiSecretStore for MemorySecretStore {
        fn load(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }

        fn save(&self, token: Option<String>) -> Result<(), FfiError> {
            *self.0.lock().unwrap() = token;
            Ok(())
        }
    }

    struct NoopListener;

    impl FfiEventListener for NoopListener {
        fn on_event(&self, _event: FfiCoreEvent) {}
    }

    #[test]
    fn client_initializes_and_reports_empty_session() {
        let dir = std::env::temp_dir().join(format!("zerovc_ffi_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let store = Arc::new(MemorySecretStore(Mutex::new(None)));
        let listener = Arc::new(NoopListener);
        let client = ZeroVcClient::new(
            dir.to_string_lossy().to_string(),
            "https://zerovc.safiroko.xyz".to_string(),
            store,
            listener,
        )
        .expect("ZeroVcClient::new should succeed");

        assert!(!client.has_saved_session());
        assert!(client.get_current_user().is_none());
        assert!(client.list_guilds().is_empty());
        assert!(!client.has_e2ee_ready());

        drop(client);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
