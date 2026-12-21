use crate::api::{CLIENT_E2EE_VERSION, DEFAULT_SERVER_URL};
use crate::storage::TokenVault;
use crate::types::{Channel, Guild, Message, VoiceSession};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch, RwLock};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use url::Url;

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Deserialize)]
struct RawWsEnvelope {
    #[serde(rename = "type")]
    event_type: String,
    #[serde(default)]
    data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceStateEventData {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub session: Option<VoiceSession>,
    #[serde(default)]
    pub forced: Option<bool>,
}

#[derive(Debug, Clone)]
pub enum WsEvent {
    Ready(Value),
    Pong,
    MessageCreate(Message),
    MessageUpdate(Message),
    MessageDelete(Value),
    MessageReactionAdd(Value),
    MessageReactionRemove(Value),
    MessagePin(Value),
    MessageUnpin(Value),
    DmMessageCreate(Message),
    DmMessageUpdate(Message),
    DmMessageDelete(Value),
    DmReactionAdd(Value),
    DmReactionRemove(Value),
    GroupMessageCreate(Message),
    GroupMessageUpdate(Message),
    GroupMessageDelete(Value),
    GroupUpdate(Value),
    GroupLeave(Value),
    CallIncoming(Value),
    CallAccept(Value),
    CallReject(Value),
    CallLeave(Value),
    VoiceStateUpdate(VoiceStateEventData),
    TypingStart { channel_id: String, user_id: String },
    PresenceUpdate(Value),
    UserUpdate(Value),
    FriendRequestCreate(Value),
    FriendRequestUpdate(Value),
    GuildCreate(Guild),
    GuildUpdate(Value),
    GuildDelete(Value),
    GuildMemberAdd(Value),
    GuildMemberUpdate(Value),
    GuildMemberRemove(Value),
    GuildBanAdd(Value),
    ChannelCreate(Channel),
    ChannelUpdate(Channel),
    ChannelDelete(Value),
    ChannelAck(Value),
    RoleCreate(Value),
    RoleUpdate(Value),
    RoleDelete(Value),
    GuildEmojiCreate(Value),
    GuildEmojiUpdate(Value),
    GuildEmojiDelete(Value),
    SessionRevoked(Value),
    E2eeToDevice(Value),
    E2eeRosterUpdate(Value),
    E2eeRotationRequired(Value),
    E2eeDeviceListUpdate(Value),
    Unknown { event_type: String, data: Value },
}

impl WsEvent {
    pub fn parse_line(line: &str) -> Option<Self> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let env: RawWsEnvelope = serde_json::from_str(trimmed).ok()?;
        Some(Self::from_envelope(env.event_type, env.data))
    }

    pub fn from_envelope(event_type: String, data: Value) -> Self {
        match event_type.as_str() {
            "READY" => Self::Ready(data),
            "PONG" => Self::Pong,
            "MESSAGE_CREATE" => parse_or_unknown(event_type, data, Self::MessageCreate),
            "MESSAGE_UPDATE" => parse_or_unknown(event_type, data, Self::MessageUpdate),
            "MESSAGE_DELETE" => Self::MessageDelete(data),
            "MESSAGE_REACTION_ADD" => Self::MessageReactionAdd(data),
            "MESSAGE_REACTION_REMOVE" => Self::MessageReactionRemove(data),
            "MESSAGE_PIN" => Self::MessagePin(data),
            "MESSAGE_UNPIN" => Self::MessageUnpin(data),
            "DM_MESSAGE_CREATE" => parse_or_unknown(event_type, data, Self::DmMessageCreate),
            "DM_MESSAGE_UPDATE" => parse_or_unknown(event_type, data, Self::DmMessageUpdate),
            "DM_MESSAGE_DELETE" => Self::DmMessageDelete(data),
            "DM_REACTION_ADD" | "GROUP_REACTION_ADD" | "DM_GROUP_REACTION_ADD" => {
                Self::DmReactionAdd(data)
            }
            "DM_REACTION_REMOVE" | "GROUP_REACTION_REMOVE" | "DM_GROUP_REACTION_REMOVE" => {
                Self::DmReactionRemove(data)
            }
            "GROUP_MESSAGE_CREATE" => parse_or_unknown(event_type, data, Self::GroupMessageCreate),
            "GROUP_MESSAGE_UPDATE" => parse_or_unknown(event_type, data, Self::GroupMessageUpdate),
            "GROUP_MESSAGE_DELETE" => Self::GroupMessageDelete(data),
            "GROUP_UPDATE" => Self::GroupUpdate(data),
            "GROUP_LEAVE" | "DM_GROUP_DELETED" => Self::GroupLeave(data),
            "CALL_INCOMING" => Self::CallIncoming(data),
            "CALL_ACCEPT" => Self::CallAccept(data),
            "CALL_REJECT" => Self::CallReject(data),
            "CALL_LEAVE" => Self::CallLeave(data),
            "VOICE_STATE_UPDATE" => parse_or_unknown(event_type, data, Self::VoiceStateUpdate),
            "TYPING_START" => {
                let channel_id = data
                    .get("channel_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let user_id = data
                    .get("user_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                Self::TypingStart { channel_id, user_id }
            }
            "PRESENCE_UPDATE" => Self::PresenceUpdate(data),
            "USER_UPDATE" => Self::UserUpdate(data),
            "FRIEND_REQUEST_CREATE" => Self::FriendRequestCreate(data),
            "FRIEND_REQUEST_UPDATE" => Self::FriendRequestUpdate(data),
            "GUILD_CREATE" => parse_or_unknown(event_type, data, Self::GuildCreate),
            "GUILD_UPDATE" => Self::GuildUpdate(data),
            "GUILD_DELETE" => Self::GuildDelete(data),
            "GUILD_MEMBER_ADD" => Self::GuildMemberAdd(data),
            "GUILD_MEMBER_UPDATE" => Self::GuildMemberUpdate(data),
            "GUILD_MEMBER_REMOVE" => Self::GuildMemberRemove(data),
            "GUILD_BAN_ADD" => Self::GuildBanAdd(data),
            "CHANNEL_CREATE" => parse_or_unknown(event_type, data, Self::ChannelCreate),
            "CHANNEL_UPDATE" => parse_or_unknown(event_type, data, Self::ChannelUpdate),
            "CHANNEL_DELETE" => Self::ChannelDelete(data),
            "CHANNEL_ACK" => Self::ChannelAck(data),
            "ROLE_CREATE" => Self::RoleCreate(data),
            "ROLE_UPDATE" => Self::RoleUpdate(data),
            "ROLE_DELETE" => Self::RoleDelete(data),
            "GUILD_EMOJI_CREATE" => Self::GuildEmojiCreate(data),
            "GUILD_EMOJI_UPDATE" => Self::GuildEmojiUpdate(data),
            "GUILD_EMOJI_DELETE" => Self::GuildEmojiDelete(data),
            "SESSION_REVOKED" => Self::SessionRevoked(data),
            "E2EE_TO_DEVICE" => Self::E2eeToDevice(data),
            "E2EE_ROSTER_UPDATE" => Self::E2eeRosterUpdate(data),
            "E2EE_ROTATION_REQUIRED" => Self::E2eeRotationRequired(data),
            "E2EE_DEVICE_LIST_UPDATE" => Self::E2eeDeviceListUpdate(data),
            _ => Self::Unknown { event_type, data },
        }
    }
}

fn parse_or_unknown<T: for<'de> Deserialize<'de>>(
    event_type: String,
    data: Value,
    build: fn(T) -> WsEvent,
) -> WsEvent {
    match serde_json::from_value::<T>(data.clone()) {
        Ok(parsed) => build(parsed),
        Err(err) => {
            tracing::warn!("Failed to parse WS event {event_type}: {err}");
            WsEvent::Unknown { event_type, data }
        }
    }
}

#[derive(Debug, Clone)]
pub enum GatewaySignal {
    Connected { reconnected: bool },
    Disconnected,
    Event(WsEvent),
}

#[derive(Clone)]
pub struct WsGateway {
    base_url: Arc<RwLock<String>>,
    vault: TokenVault,
    device_id: Arc<RwLock<Option<String>>>,
    outbound_tx: Arc<RwLock<Option<mpsc::UnboundedSender<String>>>>,
    shutdown_tx: Arc<RwLock<Option<watch::Sender<bool>>>>,
}

impl WsGateway {
    pub fn new(vault: TokenVault, base_url: Option<String>) -> Self {
        Self {
            base_url: Arc::new(RwLock::new(
                base_url
                    .unwrap_or_else(|| DEFAULT_SERVER_URL.to_string())
                    .trim_end_matches('/')
                    .to_string(),
            )),
            vault,
            device_id: Arc::new(RwLock::new(None)),
            outbound_tx: Arc::new(RwLock::new(None)),
            shutdown_tx: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn set_base_url(&self, url: impl Into<String>) {
        *self.base_url.write().await = url.into().trim_end_matches('/').to_string();
    }

    pub async fn set_device_id(&self, device_id: Option<String>) {
        *self.device_id.write().await = device_id.filter(|d| !d.trim().is_empty());
    }

    pub async fn send_raw(&self, event_type: &str, data: Value) -> Result<(), String> {
        let tx = self.outbound_tx.read().await.clone();
        let Some(tx) = tx else {
            return Err("WebSocket not connected".to_string());
        };
        let payload = serde_json::to_string(&json!({ "type": event_type, "data": data }))
            .map_err(|e| e.to_string())?;
        tx.send(payload).map_err(|e| e.to_string())
    }

    pub async fn send_typing_start(
        &self,
        channel_id: &str,
        guild_id: Option<&str>,
    ) -> Result<(), String> {
        self.send_raw(
            "TYPING_START",
            json!({
                "channel_id": channel_id,
                "guild_id": guild_id,
            }),
        )
        .await
    }

    pub async fn disconnect(&self) {
        if let Some(tx) = self.shutdown_tx.write().await.take() {
            let _ = tx.send(true);
        }
        *self.outbound_tx.write().await = None;
    }

    /// Starts the gateway connection loop with exponential backoff reconnect.
    /// Emits `GatewaySignal` events into the returned `UnboundedReceiver`.
    pub async fn connect(&self) -> mpsc::UnboundedReceiver<GatewaySignal> {
        self.disconnect().await;

        let (signal_tx, signal_rx) = mpsc::unbounded_channel();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let (stop_tx, mut stop_rx) = watch::channel(false);

        *self.outbound_tx.write().await = Some(out_tx);
        *self.shutdown_tx.write().await = Some(stop_tx);

        let base_url = Arc::clone(&self.base_url);
        let vault = self.vault.clone();
        let device_id = Arc::clone(&self.device_id);

        tokio::spawn(async move {
            let mut attempts: u32 = 0;
            let mut had_connected_once = false;

            loop {
                if *stop_rx.borrow() {
                    break;
                }

                let ws_url = build_ws_url(
                    &base_url.read().await,
                    device_id.read().await.as_deref(),
                );
                let token = vault.get_token().await;

                match build_ws_request(&ws_url, token.as_deref()) {
                    Ok(req) => match connect_async(req).await {
                        Ok((ws_stream, _)) => {
                            let reconnected = had_connected_once && attempts > 0;
                            had_connected_once = true;
                            attempts = 0;
                            let _ = signal_tx.send(GatewaySignal::Connected { reconnected });

                            let (mut write, mut read) = ws_stream.split();
                            let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
                            heartbeat.tick().await;

                            loop {
                                tokio::select! {
                                    _ = stop_rx.changed() => {
                                        if *stop_rx.borrow() {
                                            let _ = write.send(WsMessage::Close(None)).await;
                                            let _ = signal_tx.send(GatewaySignal::Disconnected);
                                            return;
                                        }
                                    }
                                    _ = heartbeat.tick() => {
                                        if write.send(WsMessage::Text(r#"{"type":"PING"}"#.into())).await.is_err() {
                                            break;
                                        }
                                    }
                                    Some(outbound) = out_rx.recv() => {
                                        if write.send(WsMessage::Text(outbound.into())).await.is_err() {
                                            break;
                                        }
                                    }
                                    msg = read.next() => {
                                        match msg {
                                            Some(Ok(WsMessage::Text(text))) => {
                                                for line in text.split('\n') {
                                                    if let Some(ev) = WsEvent::parse_line(line) {
                                                        if !matches!(ev, WsEvent::Pong) {
                                                            let _ = signal_tx.send(GatewaySignal::Event(ev));
                                                        }
                                                    }
                                                }
                                            }
                                            Some(Ok(WsMessage::Ping(payload))) => {
                                                if write.send(WsMessage::Pong(payload)).await.is_err() {
                                                    break;
                                                }
                                            }
                                            Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => {
                                                break;
                                            }
                                            Some(Ok(_)) => {}
                                        }
                                    }
                                }
                            }
                            let _ = signal_tx.send(GatewaySignal::Disconnected);
                        }
                        Err(err) => {
                            tracing::warn!("WebSocket connect error: {err}");
                        }
                    },
                    Err(err) => {
                        tracing::error!("Invalid WebSocket request: {err}");
                    }
                }

                attempts = attempts.saturating_add(1);
                let delay = backoff_delay(attempts);
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            break;
                        }
                    }
                }
            }
        });

        signal_rx
    }
}

fn build_ws_url(http_base: &str, device_id: Option<&str>) -> String {
    let ws_base = if let Some(rest) = http_base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = http_base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        http_base.to_string()
    };

    let mut url = Url::parse(&format!("{}/ws", ws_base.trim_end_matches('/')))
        .unwrap_or_else(|_| Url::parse("ws://127.0.0.1:8080/ws").unwrap());
    {
        let mut q = url.query_pairs_mut();
        if let Some(id) = device_id.filter(|s| !s.trim().is_empty()) {
            q.append_pair("device_id", id);
        }
        q.append_pair("e2ee_version", CLIENT_E2EE_VERSION);
    }
    url.into()
}

fn build_ws_request(
    ws_url: &str,
    token: Option<&str>,
) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, String> {
    let mut req = ws_url
        .into_client_request()
        .map_err(|e| format!("Failed to build WS request: {e}"))?;
    req.headers_mut().insert(
        "X-Client-E2EE-Version",
        HeaderValue::from_static(CLIENT_E2EE_VERSION),
    );
    if let Some(tok) = token {
        if let Ok(val) = HeaderValue::from_str(&format!("Bearer {tok}")) {
            req.headers_mut().insert("Authorization", val);
        }
    }
    Ok(req)
}

fn backoff_delay(attempts: u32) -> Duration {
    let exp = attempts.min(6) as i32;
    let base_ms = (1000.0 * 1.8_f64.powi(exp)).min(15000.0) as u64;
    let mut rng = [0u8; 2];
    let jitter_ms = if getrandom::getrandom(&mut rng).is_ok() {
        (u16::from_le_bytes(rng) % 1000) as u64
    } else {
        250
    };
    Duration::from_millis(base_ms + jitter_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_group_reaction_ws_events() {
        let add = WsEvent::parse_line(
            r#"{"type":"GROUP_REACTION_ADD","data":{"message_id":"m1","group_id":"g1","user_id":"u1","emoji":"🔥"}}"#,
        );
        match add {
            Some(WsEvent::DmReactionAdd(data)) => {
                assert_eq!(data.get("group_id").and_then(|v| v.as_str()), Some("g1"));
                assert_eq!(data.get("message_id").and_then(|v| v.as_str()), Some("m1"));
                assert_eq!(data.get("emoji").and_then(|v| v.as_str()), Some("🔥"));
            }
            other => panic!("expected DmReactionAdd, got {other:?}"),
        }

        let remove = WsEvent::parse_line(
            r#"{"type":"GROUP_REACTION_REMOVE","data":{"message_id":"m1","group_id":"g1","user_id":"u1","emoji":"🔥"}}"#,
        );
        assert!(matches!(remove, Some(WsEvent::DmReactionRemove(_))));
    }
}
