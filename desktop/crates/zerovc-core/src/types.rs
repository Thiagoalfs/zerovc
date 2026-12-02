use serde::{Deserialize, Deserializer, Serialize};

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UserStatus {
    Online,
    Idle,
    Dnd,
    #[default]
    #[serde(other)]
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ActivityType {
    Playing,
    Listening,
    Watching,
    Streaming,
    Competing,
    #[default]
    #[serde(other)]
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CustomActivity {
    #[serde(rename = "type")]
    pub activity_type: ActivityType,
    pub name: String,
    #[serde(default)]
    pub details: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub emoji: Option<String>,
    #[serde(default)]
    pub start_time: Option<i64>,
    #[serde(default)]
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ServerFolder {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub guild_ids: Vec<String>,
    #[serde(default)]
    pub is_collapsed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct User {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub phone_number: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub banner_url: Option<String>,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub status: UserStatus,
    #[serde(default)]
    pub custom_status: Option<String>,
    #[serde(default)]
    pub custom_activity: Option<CustomActivity>,
    #[serde(default)]
    pub show_activity_status: Option<bool>,
    #[serde(default)]
    pub auto_detect_activity: Option<bool>,
    #[serde(default)]
    pub is_bot: Option<bool>,
    #[serde(default)]
    pub server_folders: Option<Vec<ServerFolder>>,
    #[serde(default)]
    pub guild_positions: Option<Vec<String>>,
    #[serde(default)]
    pub roles: Option<Vec<Role>>,
    #[serde(default)]
    pub two_factor_enabled: Option<bool>,
    #[serde(default)]
    pub e2ee_backup_enabled: Option<bool>,
    #[serde(default)]
    pub email_verified: Option<bool>,
    #[serde(default)]
    pub csrf_token: Option<String>,
    #[serde(default)]
    pub muted_until: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub joined_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Role {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    pub color: String,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub permissions: i64,
    #[serde(default)]
    pub hoist: Option<bool>,
    #[serde(default)]
    pub mentionable: Option<bool>,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ServerEmoji {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    pub image_url: String,
    pub creator_id: String,
    #[serde(default)]
    pub creator: Option<User>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Guild {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub banner_url: Option<String>,
    pub owner_id: String,
    #[serde(default)]
    pub system_channel_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub channels: Vec<Channel>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub members: Vec<User>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub roles: Vec<Role>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub emojis: Vec<ServerEmoji>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ChannelType {
    #[default]
    Text,
    Voice,
    Category,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChannelPermissionOverwrite {
    pub channel_id: String,
    pub role_id: String,
    pub allow: i64,
    pub deny: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Channel {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub channel_type: ChannelType,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub is_private: Option<bool>,
    #[serde(default)]
    pub role_ids: Option<Vec<String>>,
    #[serde(default)]
    pub permission_overwrites: Option<Vec<ChannelPermissionOverwrite>>,
    #[serde(default)]
    pub voice_sessions: Option<Vec<VoiceSession>>,
    #[serde(default)]
    pub e2ee_enabled: Option<bool>,
    #[serde(default)]
    pub rotation_epoch: Option<i32>,
    #[serde(default)]
    pub audience_limit: Option<i32>,
    #[serde(default)]
    pub audience_hash: Option<String>,
    #[serde(default)]
    pub slowmode_seconds: Option<i32>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Attachment {
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub size: u64,
    #[serde(rename = "type", default)]
    pub content_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MessageReaction {
    pub emoji: String,
    pub count: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub user_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MessageReplyInfo {
    pub id: String,
    pub author: User,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub inline: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EmbedAuthor {
    pub name: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EmbedMedia {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EmbedFooter {
    pub text: String,
    #[serde(default)]
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MessageEmbed {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub author: Option<EmbedAuthor>,
    #[serde(default)]
    pub thumbnail: Option<EmbedMedia>,
    #[serde(default)]
    pub image: Option<EmbedMedia>,
    #[serde(default)]
    pub fields: Option<Vec<EmbedField>>,
    #[serde(default)]
    pub footer: Option<EmbedFooter>,
    #[serde(default)]
    pub timestamp: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LinkPreview {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub site_name: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub video_url: Option<String>,
    #[serde(default)]
    pub favicon: Option<String>,
    #[serde(default)]
    pub theme_color: Option<String>,
    #[serde(default)]
    pub media_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Message {
    pub id: String,
    #[serde(default)]
    pub guild_id: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub dm_room_id: Option<String>,
    #[serde(default)]
    pub group_id: Option<String>,
    pub author_id: String,
    #[serde(default)]
    pub author: User,
    #[serde(default)]
    pub invoker_id: Option<String>,
    #[serde(default)]
    pub invoker: Option<User>,
    #[serde(default)]
    pub content: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub attachments: Vec<Attachment>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub embeds: Vec<MessageEmbed>,
    #[serde(default)]
    pub reply_to_id: Option<String>,
    #[serde(default)]
    pub reply_to: Option<MessageReplyInfo>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub reactions: Vec<MessageReaction>,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub is_edited: bool,
    #[serde(default)]
    pub is_tts: bool,
    #[serde(default)]
    pub edited_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub e2ee_ciphertext: Option<String>,
    #[serde(default)]
    pub e2ee_meta: Option<serde_json::Value>,
    #[serde(default)]
    pub decryption_status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DMRoom {
    pub id: String,
    pub user1_id: String,
    pub user2_id: String,
    pub recipient: User,
    #[serde(default)]
    pub last_message: Option<Box<Message>>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub e2ee_enabled: bool,
    #[serde(default)]
    pub rotation_epoch: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DMGroup {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    pub owner_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub members: Vec<User>,
    #[serde(default)]
    pub last_message: Option<Box<Message>>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub e2ee_enabled: bool,
    #[serde(default)]
    pub rotation_epoch: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FriendshipStatus {
    #[default]
    Pending,
    Accepted,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Friendship {
    pub id: String,
    pub user_id: String,
    pub friend_id: String,
    pub status: FriendshipStatus,
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub friend: Option<User>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct VoiceSession {
    pub id: String,
    pub channel_id: String,
    pub user_id: String,
    #[serde(default)]
    pub user: User,
    #[serde(default)]
    pub is_muted: bool,
    #[serde(default)]
    pub is_deafened: bool,
    #[serde(default)]
    pub server_muted: Option<bool>,
    #[serde(default)]
    pub server_deafened: Option<bool>,
    #[serde(default)]
    pub is_screensharing: bool,
    #[serde(default)]
    pub joined_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct VoiceJoinResponse {
    pub token: String,
    #[serde(default)]
    pub screenshare_token: Option<String>,
    pub livekit_url: String,
    pub room_name: String,
    #[serde(default)]
    pub e2ee_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Invite {
    pub code: String,
    pub guild_id: String,
    #[serde(default)]
    pub guild: Option<Guild>,
    pub creator_id: String,
    #[serde(default)]
    pub creator: Option<User>,
    #[serde(default)]
    pub uses: u32,
    #[serde(default)]
    pub max_uses: Option<u32>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub is_existing: Option<bool>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GameIconResult {
    pub name: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GameSearchResult {
    pub id: u64,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub background_image: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub genres: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub released: Option<String>,
    #[serde(default)]
    pub rating: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GifItem {
    pub id: String,
    pub title: String,
    pub url: String,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FavoriteGif {
    pub id: String,
    pub user_id: String,
    pub gif_url: String,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChannelReadState {
    pub user_id: String,
    pub channel_id: String,
    #[serde(default)]
    pub last_read_message_id: Option<String>,
    #[serde(default)]
    pub unread_count: u32,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SplashColors {
    pub accent: String,
    pub bg: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredGame {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub executable: Option<String>,
    pub last_played: i64,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub is_verified: bool,
    #[serde(default, alias = "icon_url")]
    pub icon_url: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UserSettings {
    pub theme: String,
    pub accent_color: String,
    pub chat_density: String,
    pub ui_zoom: f32,
    pub autoplay_gifs: bool,
    pub channel_list_width: u32,
    pub member_list_width: u32,
    pub reduced_motion: bool,
    pub chat_font_size: u32,
    pub high_contrast: bool,
    pub text_to_speech_enabled: bool,
    pub minimize_to_tray: bool,
    pub auto_start: bool,
    pub hardware_acceleration: bool,
    pub sounds_enabled: bool,
    pub sound_volume: u32,
    pub sound_channel_events: bool,
    pub sound_user_join_leave: bool,
    pub sound_stream_events: bool,
    pub sound_mute_events: bool,
    pub sound_message_events: bool,
    pub notifications_desktop: bool,
    pub haptic_feedback: bool,
    pub audio_processing_mode: String,
    pub rnnoise_level: String,
    pub vad_auto_sensitivity: bool,
    pub vad_sensitivity: f32,
    pub vad_hangover: u32,
    pub echo_cancellation: bool,
    pub noise_suppression: bool,
    pub auto_gain_control: bool,
    pub dm_privacy: String,
    pub input_mode: String,
    pub input_volume: u32,
    pub output_volume: u32,
    pub show_voice_users_in_bar: bool,
    pub audio_input_device_id: String,
    pub audio_output_device_id: String,
    pub splash_colors: Option<SplashColors>,
    #[serde(default = "default_true")]
    pub censor_usernames: bool,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            accent_color: "indigo".to_string(),
            chat_density: "cozy".to_string(),
            ui_zoom: 100.0,
            autoplay_gifs: true,
            channel_list_width: 240,
            member_list_width: 240,
            reduced_motion: false,
            chat_font_size: 14,
            high_contrast: false,
            text_to_speech_enabled: false,
            minimize_to_tray: true,
            auto_start: false,
            hardware_acceleration: true,
            sounds_enabled: true,
            sound_volume: 80,
            sound_channel_events: true,
            sound_user_join_leave: true,
            sound_stream_events: true,
            sound_mute_events: true,
            sound_message_events: true,
            notifications_desktop: true,
            haptic_feedback: true,
            audio_processing_mode: "rnnoise_silero".to_string(),
            rnnoise_level: "balanced".to_string(),
            vad_auto_sensitivity: true,
            vad_sensitivity: 0.5,
            vad_hangover: 250,
            echo_cancellation: true,
            noise_suppression: true,
            auto_gain_control: true,
            dm_privacy: "everyone".to_string(),
            input_mode: "activity".to_string(),
            input_volume: 100,
            output_volume: 100,
            show_voice_users_in_bar: true,
            audio_input_device_id: String::new(),
            audio_output_device_id: String::new(),
            splash_colors: None,
            censor_usernames: true,
        }
    }
}
