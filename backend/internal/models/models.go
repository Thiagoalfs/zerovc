package models

import (
	"encoding/json"
	"time"

	"github.com/google/uuid"
)

type User struct {
	ID                 uuid.UUID       `json:"id"`
	Username           string          `json:"username"`
	DisplayName        string          `json:"display_name"`
	Email              string          `json:"email,omitempty"`
	PhoneNumber        string          `json:"phone_number,omitempty"`
	PasswordHash       string          `json:"-"`
	TwoFactorSecret    string          `json:"-"`
	TwoFactorEnabled   bool            `json:"two_factor_enabled"`
	EmailVerified      bool            `json:"email_verified"`
	IsBot              bool            `json:"is_bot"`
	AvatarURL          string          `json:"avatar_url"`
	BannerURL          string          `json:"banner_url"`
	Bio                string          `json:"bio"`
	Status             string          `json:"status"` // online, idle, dnd, offline
	CustomStatus       string          `json:"custom_status"`
	CustomActivity     json.RawMessage `json:"custom_activity"`
	ShowActivityStatus bool            `json:"show_activity_status"`
	AutoDetectActivity bool            `json:"auto_detect_activity"`
	E2EEBackupEnabled  bool            `json:"e2ee_backup_enabled"`
	ServerFolders      json.RawMessage `json:"server_folders,omitempty"`
	GuildPositions     json.RawMessage `json:"guild_positions,omitempty"`
	CreatedAt          time.Time       `json:"created_at"`
	UpdatedAt          time.Time       `json:"updated_at"`
}

type UserPublic struct {
	ID                 uuid.UUID       `json:"id"`
	Username           string          `json:"username"`
	DisplayName        string          `json:"display_name"`
	AvatarURL          string          `json:"avatar_url"`
	BannerURL          string          `json:"banner_url"`
	Bio                string          `json:"bio"`
	Status             string          `json:"status"`
	CustomStatus       string          `json:"custom_status"`
	CustomActivity     json.RawMessage `json:"custom_activity"`
	ShowActivityStatus bool            `json:"show_activity_status"`
	AutoDetectActivity bool            `json:"auto_detect_activity"`
	E2EEBackupEnabled  bool            `json:"e2ee_backup_enabled"`
	TwoFactorEnabled   bool            `json:"two_factor_enabled"`
	EmailVerified      bool            `json:"email_verified"`
	IsBot              bool            `json:"is_bot"`
	CSRFToken          string          `json:"csrf_token,omitempty"`
	Roles              []Role          `json:"roles,omitempty"`
	CreatedAt          *time.Time      `json:"created_at,omitempty"`
	JoinedAt           *time.Time      `json:"joined_at,omitempty"`
}

type FavoriteGIF struct {
	ID         uuid.UUID `json:"id"`
	UserID     uuid.UUID `json:"user_id"`
	GIFURL     string    `json:"gif_url"`
	PreviewURL string    `json:"preview_url"`
	Title      string    `json:"title"`
	CreatedAt  time.Time `json:"created_at"`
}

func (u *User) ToPublic() UserPublic {
	var act json.RawMessage
	if u.ShowActivityStatus && u.Status != "offline" && string(u.CustomActivity) != "null" && len(u.CustomActivity) > 0 {
		act = u.CustomActivity
	}
	return UserPublic{
		ID:                 u.ID,
		Username:           u.Username,
		DisplayName:        u.DisplayName,
		AvatarURL:          u.AvatarURL,
		BannerURL:          u.BannerURL,
		Bio:                u.Bio,
		Status:             u.Status,
		CustomStatus:       u.CustomStatus,
		CustomActivity:     act,
		ShowActivityStatus: u.ShowActivityStatus,
		AutoDetectActivity: u.AutoDetectActivity,
		E2EEBackupEnabled:  u.E2EEBackupEnabled,
		TwoFactorEnabled:   u.TwoFactorSecret != "",
		EmailVerified:      u.EmailVerified,
		IsBot:              u.IsBot,
		CreatedAt:          &u.CreatedAt,
	}
}

type Role struct {
	ID          uuid.UUID `json:"id"`
	GuildID     uuid.UUID `json:"guild_id"`
	Name        string    `json:"name"`
	Color       string    `json:"color"`
	Position    int       `json:"position"`
	Permissions int64     `json:"permissions"`
	Hoist       bool      `json:"hoist"`
	Mentionable bool      `json:"mentionable"`
	CreatedAt   time.Time `json:"created_at"`
}

type Guild struct {
	ID              uuid.UUID    `json:"id"`
	Name            string       `json:"name"`
	IconURL         string       `json:"icon_url"`
	BannerURL       string       `json:"banner_url"`
	OwnerID         uuid.UUID    `json:"owner_id"`
	SystemChannelID *uuid.UUID   `json:"system_channel_id,omitempty"`
	Channels        []Channel    `json:"channels,omitempty"`
	Members         []UserPublic `json:"members,omitempty"`
	Roles           []Role       `json:"roles,omitempty"`
	Emojis          []GuildEmoji `json:"emojis,omitempty"`
	CreatedAt       time.Time    `json:"created_at"`
	UpdatedAt       time.Time    `json:"updated_at"`
}

type GuildMember struct {
	GuildID  uuid.UUID `json:"guild_id"`
	UserID   uuid.UUID `json:"user_id"`
	Nickname string    `json:"nickname"`
	Role     string    `json:"role"` // owner, admin, moderator, member
	JoinedAt time.Time `json:"joined_at"`
}

const (
	// Permissões Gerais
	PermAdministrator  int64 = 1 << 0  // 1: Administrador (Acesso Mestre)
	PermManageGuild    int64 = 1 << 1  // 2: Gerenciar Servidor
	PermManageRoles    int64 = 1 << 2  // 4: Gerenciar Cargos
	PermManageChannels int64 = 1 << 3  // 8: Gerenciar Canais e Categorias
	PermKickMembers    int64 = 1 << 4  // 16: Expulsar Membros
	PermBanMembers     int64 = 1 << 5  // 32: Banir Membros
	PermMuteMembers    int64 = 1 << 6  // 64: Silenciar Membros

	// Permissões de Mensagens & Chat
	PermSendMessages   int64 = 1 << 7  // 128: Enviar Mensagens
	PermManageMessages int64 = 1 << 8  // 256: Gerenciar Mensagens
	PermAttachFiles    int64 = 1 << 9  // 512: Anexar Arquivos

	// Permissões de Voz
	PermConnectVoice   int64 = 1 << 10 // 1024: Conectar em Canais de Voz
	PermSpeakVoice     int64 = 1 << 11 // 2048: Falar em Canais de Voz
	PermMuteVoice      int64 = 1 << 12 // 4096: Silenciar Membros em Voz
	PermDeafenVoice    int64 = 1 << 13 // 8192: Ensurdecer Membros em Voz

	// Permissões Avançadas de Canal
	PermViewChannel         int64 = 1 << 14 // 16384: Ver Canal
	PermStreamVoice         int64 = 1 << 15 // 32768: Transmitir Tela / Vídeo em Voz
	PermCreateInstantInvite int64 = 1 << 16 // 65536: Criar Convite Instantâneo
	PermSendTTS             int64 = 1 << 17 // 131072: Permitir TTS
	PermMoveMembers         int64 = 1 << 18 // 262144: Mover Membros entre canais de voz
	PermUseCommands         int64 = 1 << 19 // 524288: Usar Comandos de Barra

	// DefaultEveryonePermissions is the baseline bitmask assigned to @everyone (642688).
	DefaultEveryonePermissions int64 = PermSendMessages |
		PermAttachFiles |
		PermConnectVoice |
		PermSpeakVoice |
		PermViewChannel |
		PermStreamVoice |
		PermCreateInstantInvite |
		PermUseCommands
)

type ChannelPermissionOverwrite struct {
	ChannelID uuid.UUID `json:"channel_id"`
	RoleID    uuid.UUID `json:"role_id"`
	Allow     int64     `json:"allow"`
	Deny      int64     `json:"deny"`
}

type ChannelType string

const (
	ChannelTypeText     ChannelType = "text"
	ChannelTypeVoice    ChannelType = "voice"
	ChannelTypeCategory ChannelType = "category"
)

type Channel struct {
	ID                   uuid.UUID                    `json:"id"`
	GuildID              uuid.UUID                    `json:"guild_id"`
	Name                 string                       `json:"name"`
	Type                 ChannelType                  `json:"type"`
	CategoryID           *uuid.UUID                   `json:"category_id,omitempty"`
	Topic                string                       `json:"topic"`
	Position             int                          `json:"position"`
	IsPrivate            bool                         `json:"is_private"`
	RoleIDs              []uuid.UUID                  `json:"role_ids,omitempty"`
	PermissionOverwrites []ChannelPermissionOverwrite `json:"permission_overwrites,omitempty"`
	VoiceSessions        []VoiceSession               `json:"voice_sessions,omitempty"`
	E2EEEnabled          bool                         `json:"e2ee_enabled"`
	RotationEpoch        int                          `json:"rotation_epoch"`
	AudienceLimit        int                          `json:"audience_limit"`
	AudienceHash         *string                      `json:"audience_hash,omitempty"`
	SlowmodeSeconds      int                          `json:"slowmode_seconds"`
	CreatedAt            time.Time                    `json:"created_at"`
}

type Attachment struct {
	URL      string `json:"url"`
	Filename string `json:"filename"`
	Size     int64  `json:"size"`
	Type     string `json:"type"`
}

type MessageReaction struct {
	Emoji          string      `json:"emoji"`
	Count          int         `json:"count"`
	UserIDs        []uuid.UUID `json:"user_ids"`
	E2EECiphertext *string     `json:"e2ee_ciphertext,omitempty"`
}

type MessageReactionRecord struct {
	ID               uuid.UUID  `json:"id"`
	MessageID        *uuid.UUID `json:"message_id,omitempty"`
	DMMessageID      *uuid.UUID `json:"dm_message_id,omitempty"`
	DMGroupMessageID *uuid.UUID `json:"dm_group_message_id,omitempty"`
	UserID           uuid.UUID  `json:"user_id"`
	Emoji            string     `json:"emoji,omitempty"`
	E2EECiphertext   *string    `json:"e2ee_ciphertext,omitempty"`
	CreatedAt        time.Time  `json:"created_at"`
}

type MessageReplyInfo struct {
	ID      uuid.UUID  `json:"id"`
	Author  UserPublic `json:"author"`
	Content string     `json:"content"`
}

type EmbedField struct {
	Name   string `json:"name"`
	Value  string `json:"value"`
	Inline bool   `json:"inline,omitempty"`
}

type EmbedAuthor struct {
	Name    string `json:"name"`
	IconURL string `json:"icon_url,omitempty"`
	URL     string `json:"url,omitempty"`
}

type EmbedMedia struct {
	URL string `json:"url"`
}

type EmbedFooter struct {
	Text    string `json:"text"`
	IconURL string `json:"icon_url,omitempty"`
}

type MessageEmbed struct {
	Title       string        `json:"title,omitempty"`
	Description string        `json:"description,omitempty"`
	URL         string        `json:"url,omitempty"`
	Color       string        `json:"color,omitempty"`
	Author      *EmbedAuthor  `json:"author,omitempty"`
	Thumbnail   *EmbedMedia   `json:"thumbnail,omitempty"`
	Image       *EmbedMedia   `json:"image,omitempty"`
	Fields      []EmbedField  `json:"fields,omitempty"`
	Footer      *EmbedFooter  `json:"footer,omitempty"`
	Timestamp   *time.Time    `json:"timestamp,omitempty"`
}

type Message struct {
	ID          uuid.UUID         `json:"id"`
	GuildID     *uuid.UUID        `json:"guild_id,omitempty"`
	ChannelID   uuid.UUID         `json:"channel_id"`
	AuthorID    uuid.UUID         `json:"author_id"`
	Author      UserPublic        `json:"author"`
	InvokerID   *uuid.UUID        `json:"invoker_id,omitempty"`
	Invoker     *UserPublic       `json:"invoker,omitempty"`
	Content     string            `json:"content"`
	Attachments []Attachment      `json:"attachments"`
	Embeds      []MessageEmbed    `json:"embeds,omitempty"`
	ReplyToID   *uuid.UUID        `json:"reply_to_id,omitempty"`
	ReplyTo     *MessageReplyInfo `json:"reply_to,omitempty"`
	Reactions   []MessageReaction `json:"reactions,omitempty"`
	IsPinned    bool              `json:"is_pinned"`
	IsEdited    bool              `json:"is_edited"`
	IsTTS       bool              `json:"is_tts"`
	EditedAt       *time.Time        `json:"edited_at,omitempty"`
	Encrypted      bool              `json:"encrypted"`
	E2EECiphertext *string           `json:"e2ee_ciphertext,omitempty"`
	E2EEMeta       json.RawMessage   `json:"e2ee_meta,omitempty"`
	CreatedAt      time.Time         `json:"created_at"`
	UpdatedAt   time.Time         `json:"updated_at"`
}

type VoiceSession struct {
	ID              uuid.UUID  `json:"id"`
	ChannelID       uuid.UUID  `json:"channel_id"`
	UserID          uuid.UUID  `json:"user_id"`
	User            UserPublic `json:"user"`
	IsMuted         bool       `json:"is_muted"`
	IsDeafened      bool       `json:"is_deafened"`
	ServerMuted     bool       `json:"server_muted"`
	ServerDeafened  bool       `json:"server_deafened"`
	IsScreensharing bool       `json:"is_screensharing"`
	JoinedAt        time.Time  `json:"joined_at"`
}

type GuildInvite struct {
	Code       string      `json:"code"`
	GuildID    uuid.UUID   `json:"guild_id"`
	Guild      *Guild      `json:"guild,omitempty"`
	CreatorID  uuid.UUID   `json:"creator_id"`
	Creator    *UserPublic `json:"creator,omitempty"`
	Uses       int         `json:"uses"`
	MaxUses    int         `json:"max_uses"`
	ExpiresAt  *time.Time  `json:"expires_at"`
	IsExisting bool        `json:"is_existing,omitempty"`
	CreatedAt  time.Time   `json:"created_at"`
}

type GuildEmoji struct {
	ID        uuid.UUID   `json:"id"`
	GuildID   uuid.UUID   `json:"guild_id"`
	Name      string      `json:"name"`
	ImageURL  string      `json:"image_url"`
	CreatorID uuid.UUID   `json:"creator_id"`
	Creator   *UserPublic `json:"creator,omitempty"`
	CreatedAt time.Time   `json:"created_at"`
}

type Friendship struct {
	ID        uuid.UUID  `json:"id"`
	UserID    uuid.UUID  `json:"user_id"`
	FriendID  uuid.UUID  `json:"friend_id"`
	Status    string     `json:"status"` // pending, accepted, blocked
	User      UserPublic `json:"user,omitempty"`
	Friend    UserPublic `json:"friend,omitempty"`
	CreatedAt time.Time  `json:"created_at"`
	UpdatedAt time.Time  `json:"updated_at"`
}

// Direct Message Room
type DMRoom struct {
	ID            uuid.UUID    `json:"id"`
	User1ID       uuid.UUID    `json:"user1_id"`
	User2ID       uuid.UUID    `json:"user2_id"`
	Recipient     UserPublic   `json:"recipient"`
	LastMessage   *DMMessage   `json:"last_message,omitempty"`
	E2EEEnabled   bool         `json:"e2ee_enabled"`
	RotationEpoch int          `json:"rotation_epoch"`
	CreatedAt     time.Time    `json:"created_at"`
}

// Direct Message
type DMMessage struct {
	ID             uuid.UUID         `json:"id"`
	DMRoomID       uuid.UUID         `json:"dm_room_id"`
	AuthorID       uuid.UUID         `json:"author_id"`
	Author         UserPublic        `json:"author"`
	InvokerID      *uuid.UUID        `json:"invoker_id,omitempty"`
	Invoker        *UserPublic       `json:"invoker,omitempty"`
	Content        string            `json:"content"`
	Attachments    []Attachment      `json:"attachments"`
	Embeds         []MessageEmbed    `json:"embeds,omitempty"`
	ReplyToID      *uuid.UUID        `json:"reply_to_id,omitempty"`
	ReplyTo        *MessageReplyInfo `json:"reply_to,omitempty"`
	IsPinned       bool              `json:"is_pinned"`
	IsEdited       bool              `json:"is_edited"`
	IsTTS          bool              `json:"is_tts"`
	EditedAt       *time.Time        `json:"edited_at,omitempty"`
	Reactions      []MessageReaction `json:"reactions,omitempty"`
	Encrypted      bool              `json:"encrypted"`
	E2EECiphertext *string           `json:"e2ee_ciphertext,omitempty"`
	E2EEMeta       json.RawMessage   `json:"e2ee_meta,omitempty"`
	CreatedAt      time.Time         `json:"created_at"`
}

// DM Group
type DMGroup struct {
	ID            uuid.UUID       `json:"id"`
	Name          *string         `json:"name"`
	IconURL       *string         `json:"icon_url"`
	OwnerID       uuid.UUID       `json:"owner_id"`
	Members       []UserPublic    `json:"members"`
	LastMessage   *DMGroupMessage `json:"last_message,omitempty"`
	E2EEEnabled   bool            `json:"e2ee_enabled"`
	RotationEpoch int             `json:"rotation_epoch"`
	CreatedAt     time.Time       `json:"created_at"`
}

// DM Group Message
type DMGroupMessage struct {
	ID             uuid.UUID         `json:"id"`
	GroupID        uuid.UUID         `json:"group_id"`
	AuthorID       uuid.UUID         `json:"author_id"`
	Author         UserPublic        `json:"author"`
	InvokerID      *uuid.UUID        `json:"invoker_id,omitempty"`
	Invoker        *UserPublic       `json:"invoker,omitempty"`
	Content        string            `json:"content"`
	Attachments    []Attachment      `json:"attachments"`
	Embeds         []MessageEmbed    `json:"embeds,omitempty"`
	ReplyToID      *uuid.UUID        `json:"reply_to_id,omitempty"`
	ReplyTo        *MessageReplyInfo `json:"reply_to,omitempty"`
	IsPinned       bool              `json:"is_pinned"`
	IsEdited       bool              `json:"is_edited"`
	IsTTS          bool              `json:"is_tts"`
	EditedAt       *time.Time        `json:"edited_at,omitempty"`
	Reactions      []MessageReaction `json:"reactions,omitempty"`
	Encrypted      bool              `json:"encrypted"`
	E2EECiphertext *string           `json:"e2ee_ciphertext,omitempty"`
	E2EEMeta       json.RawMessage   `json:"e2ee_meta,omitempty"`
	CreatedAt      time.Time         `json:"created_at"`
}

// WebSocket Event Types
type WSEventType string

const (
	EventReady                  WSEventType = "READY"
	EventMessageCreate          WSEventType = "MESSAGE_CREATE"
	EventMessageUpdate          WSEventType = "MESSAGE_UPDATE"
	EventMessageDelete          WSEventType = "MESSAGE_DELETE"
	EventMessageReactionAdd     WSEventType = "MESSAGE_REACTION_ADD"
	EventMessageReactionRemove  WSEventType = "MESSAGE_REACTION_REMOVE"
	EventMessagePin             WSEventType = "MESSAGE_PIN"
	EventMessageUnpin           WSEventType = "MESSAGE_UNPIN"
	EventTypingStart            WSEventType = "TYPING_START"
	EventPresenceUpdate         WSEventType = "PRESENCE_UPDATE"
	EventVoiceStateUpdate       WSEventType = "VOICE_STATE_UPDATE"
	EventGuildCreate            WSEventType = "GUILD_CREATE"
	EventGuildUpdate            WSEventType = "GUILD_UPDATE"
	EventGuildDelete            WSEventType = "GUILD_DELETE"
	EventGuildMemberAdd         WSEventType = "GUILD_MEMBER_ADD"
	EventGuildMemberUpdate      WSEventType = "GUILD_MEMBER_UPDATE"
	EventGuildMemberRemove      WSEventType = "GUILD_MEMBER_REMOVE"
	EventGuildBanAdd            WSEventType = "GUILD_BAN_ADD"
	EventGuildBanRemove         WSEventType = "GUILD_BAN_REMOVE"
	EventGuildRolesReorder      WSEventType = "GUILD_ROLES_REORDER"
	EventGuildEmojiCreate       WSEventType = "GUILD_EMOJI_CREATE"
	EventGuildEmojiUpdate       WSEventType = "GUILD_EMOJI_UPDATE"
	EventGuildEmojiDelete       WSEventType = "GUILD_EMOJI_DELETE"
	EventChannelCreate          WSEventType = "CHANNEL_CREATE"
	EventChannelUpdate          WSEventType = "CHANNEL_UPDATE"
	EventChannelDelete          WSEventType = "CHANNEL_DELETE"
	EventFriendRequestCreate    WSEventType = "FRIEND_REQUEST_CREATE"
	EventFriendRequestUpdate    WSEventType = "FRIEND_REQUEST_UPDATE"
	EventDMMessageCreate        WSEventType = "DM_MESSAGE_CREATE"
	EventDMMessageUpdate        WSEventType = "DM_MESSAGE_UPDATE"
	EventDMMessageDelete        WSEventType = "DM_MESSAGE_DELETE"
	EventDMReactionAdd          WSEventType = "DM_REACTION_ADD"
	EventDMReactionRemove       WSEventType = "DM_REACTION_REMOVE"
	EventGroupUpdate            WSEventType = "GROUP_UPDATE"
	EventGroupLeave             WSEventType = "GROUP_LEAVE"
	EventGroupDeleted           WSEventType = "DM_GROUP_DELETED"
	EventGroupMessageCreate     WSEventType = "GROUP_MESSAGE_CREATE"
	EventGroupMessageUpdate     WSEventType = "GROUP_MESSAGE_UPDATE"
	EventGroupMessageDelete     WSEventType = "GROUP_MESSAGE_DELETE"
	EventRoleCreate             WSEventType = "ROLE_CREATE"
	EventRoleUpdate             WSEventType = "ROLE_UPDATE"
	EventRoleDelete             WSEventType = "ROLE_DELETE"
	EventUserUpdate             WSEventType = "USER_UPDATE"
	EventCallIncoming           WSEventType = "CALL_INCOMING"
	EventCallAccept             WSEventType = "CALL_ACCEPT"
	EventCallReject             WSEventType = "CALL_REJECT"
	EventCallLeave              WSEventType = "CALL_LEAVE"
	EventAuditLogCreate         WSEventType = "AUDIT_LOG_CREATE"
	EventChannelAck             WSEventType = "CHANNEL_ACK"
	EventSessionRevoked         WSEventType = "SESSION_REVOKED"
)

type WSEvent struct {
	Type WSEventType `json:"type"`
	Data any         `json:"data"`
}

type UserSession struct {
	ID           uuid.UUID `json:"id"`
	UserID       uuid.UUID `json:"user_id"`
	TokenHash    string    `json:"-"`
	IPAddress    string    `json:"ip_address"`
	UserAgent    string    `json:"user_agent"`
	DeviceType   string    `json:"device_type"`
	OS           string    `json:"os"`
	Browser      string    `json:"browser"`
	IsCurrent    bool      `json:"is_current"`
	LastActiveAt time.Time `json:"last_active_at"`
	CreatedAt    time.Time `json:"created_at"`
}

type AuditLog struct {
	ID         uuid.UUID       `json:"id"`
	GuildID    uuid.UUID       `json:"guild_id"`
	ActorID    uuid.UUID       `json:"actor_id"`
	Actor      *UserPublic     `json:"actor,omitempty"`
	ActionType string          `json:"action_type"`
	TargetID   *uuid.UUID      `json:"target_id,omitempty"`
	TargetUser *UserPublic     `json:"target_user,omitempty"`
	Details    map[string]any  `json:"details"`
	CreatedAt  time.Time       `json:"created_at"`
}

type ChannelReadState struct {
	UserID            uuid.UUID  `json:"user_id"`
	ChannelID         uuid.UUID  `json:"channel_id"`
	LastReadMessageID *uuid.UUID `json:"last_read_message_id,omitempty"`
	UnreadCount       int        `json:"unread_count"`
	UpdatedAt         time.Time  `json:"updated_at"`
}

