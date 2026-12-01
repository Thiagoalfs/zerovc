use crate::types::{
    Channel, CustomActivity, Guild, Message, User, UserSettings, UserStatus, VoiceJoinResponse,
    VoiceSession,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CoreEvent {
    AuthStateChanged {
        authenticated: bool,
        user: Option<User>,
    },
    Hydrated,
    GatewayConnected {
        reconnected: bool,
    },
    GatewayDisconnected,
    MessageReceived {
        channel_id: String,
        message: Message,
    },
    MessageUpdated {
        channel_id: String,
        message: Message,
    },
    MessageDeleted {
        channel_id: String,
        message_id: String,
    },
    DmMessageReceived {
        room_id: String,
        message: Message,
    },
    DmMessageUpdated {
        room_id: String,
        message: Message,
    },
    DmMessageDeleted {
        room_id: String,
        message_id: String,
    },
    GroupMessageReceived {
        group_id: String,
        message: Message,
    },
    GroupMessageUpdated {
        group_id: String,
        message: Message,
    },
    GroupMessageDeleted {
        group_id: String,
        message_id: String,
    },
    GuildUpdated(Guild),
    GuildDeleted {
        guild_id: String,
    },
    ChannelCreated(Channel),
    ChannelUpdated(Channel),
    ChannelDeleted {
        guild_id: String,
        channel_id: String,
    },
    VoiceStateUpdated {
        action: String,
        channel_id: String,
        user_id: String,
        session: Option<VoiceSession>,
    },
    VoiceJoined(VoiceJoinResponse),
    VoiceLeft {
        channel_id: String,
    },
    PresenceUpdated {
        user_id: String,
        status: UserStatus,
        custom_status: Option<String>,
        custom_activity: Option<CustomActivity>,
    },
    UserUpdated(User),
    TypingStarted {
        channel_id: String,
        user_id: String,
    },
    FriendUpdated,
    CallIncoming {
        payload: Value,
    },
    CallEnded {
        reason: String,
        payload: Value,
    },
    SessionRevoked,
    E2eeToDevice {
        payload: Value,
    },
    E2eeRosterUpdated {
        payload: Value,
    },
    E2eeRotationRequired {
        conversation_id: String,
        conversation_type: Option<String>,
        epoch: Option<i32>,
    },
    SettingsChanged(UserSettings),
    Error {
        context: String,
        message: String,
    },
}
