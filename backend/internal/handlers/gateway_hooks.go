package handlers

import (
	"context"
	"net/http"
	"time"

	"github.com/google/uuid"
	"github.com/zerovc/zerovc/backend/internal/auth"
	"github.com/zerovc/zerovc/backend/internal/database"
	"github.com/zerovc/zerovc/backend/internal/gateway"
	"github.com/zerovc/zerovc/backend/internal/models"
)

// NewSessionValidator returns a session check backed by user_sessions.
func NewSessionValidator(db *database.DB) func(ctx context.Context, userID uuid.UUID, tokenHash string) bool {
	return func(ctx context.Context, userID uuid.UUID, tokenHash string) bool {
		var exists bool
		err := db.Pool.QueryRow(ctx, "SELECT EXISTS(SELECT 1 FROM user_sessions WHERE user_id = $1 AND token_hash = $2)", userID, tokenHash).Scan(&exists)
		return err == nil && exists
	}
}

// ConfigureHubCallbacks wires database-backed presence, voice, DM, and channel hooks onto hub.
func ConfigureHubCallbacks(db *database.DB, hub *gateway.Hub) {
	hub.DeviceValidator = func(ctx context.Context, userID, deviceID uuid.UUID) bool {
		var exists bool
		err := db.Pool.QueryRow(ctx, "SELECT EXISTS(SELECT 1 FROM e2ee_devices WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL)", deviceID, userID).Scan(&exists)
		return err == nil && exists
	}

	hub.ChannelUsersProvider = func(ctx context.Context, guildID, channelID uuid.UUID) ([]uuid.UUID, bool) {
		var isPrivate bool
		err := db.Pool.QueryRow(ctx, "SELECT is_private FROM channels WHERE id = $1 AND guild_id = $2", channelID, guildID).Scan(&isPrivate)
		if err != nil || !isPrivate {
			return nil, false
		}

		uids, err := GetPrivateChannelAllowedUserIDs(ctx, db, guildID, channelID)
		if err != nil {
			return nil, true
		}
		return uids, true
	}

	hub.DMParticipantsProvider = func(ctx context.Context, conversationID, senderID uuid.UUID) []uuid.UUID {
		var user1ID, user2ID uuid.UUID
		err := db.Pool.QueryRow(ctx, `
			SELECT user1_id, user2_id
			FROM dm_rooms
			WHERE id = $1 AND (user1_id = $2 OR user2_id = $2)
		`, conversationID, senderID).Scan(&user1ID, &user2ID)
		if err == nil {
			if user1ID == senderID {
				return []uuid.UUID{user2ID}
			}
			return []uuid.UUID{user1ID}
		}

		var isMember bool
		err = db.Pool.QueryRow(ctx, `
			SELECT EXISTS(
				SELECT 1 FROM dm_group_members
				WHERE group_id = $1 AND user_id = $2
			)
		`, conversationID, senderID).Scan(&isMember)
		if err != nil || !isMember {
			return nil
		}

		rows, err := db.Pool.Query(ctx, `
			SELECT user_id
			FROM dm_group_members
			WHERE group_id = $1 AND user_id <> $2
		`, conversationID, senderID)
		if err != nil {
			return nil
		}
		defer rows.Close()

		var participants []uuid.UUID
		for rows.Next() {
			var uid uuid.UUID
			if rows.Scan(&uid) == nil && uid != uuid.Nil {
				participants = append(participants, uid)
			}
		}
		return participants
	}

	hub.OnUserConnected = func(userID uuid.UUID) {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()

		var savedStatus string
		_ = db.Pool.QueryRow(ctx, "SELECT COALESCE(NULLIF(saved_status, ''), 'online') FROM users WHERE id = $1", userID).Scan(&savedStatus)
		if savedStatus == "offline" || savedStatus == "" {
			savedStatus = "online"
		}
		_, _ = db.Pool.Exec(ctx, "UPDATE users SET status = $1 WHERE id = $2", savedStatus, userID)

		targetIDs := hub.GetRelatedUserIDs(userID)
		hasSelf := false
		for _, id := range targetIDs {
			if id == userID {
				hasSelf = true
				break
			}
		}
		if !hasSelf {
			targetIDs = append(targetIDs, userID)
		}
		hub.BroadcastToUsers(targetIDs, models.WSEvent{
			Type: models.EventUserUpdate,
			Data: map[string]any{
				"id":     userID,
				"status": savedStatus,
			},
		})
	}

	hub.OnUserDisconnected = func(userID uuid.UUID) {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()

		var channelID, guildID uuid.UUID
		var isPrivate bool
		err := db.Pool.QueryRow(ctx, `
			SELECT vs.channel_id, c.guild_id, c.is_private
			FROM voice_sessions vs
			INNER JOIN channels c ON c.id = vs.channel_id
			WHERE vs.user_id = $1
		`, userID).Scan(&channelID, &guildID, &isPrivate)
		if err == nil {
			_, _ = db.Pool.Exec(ctx, "DELETE FROM voice_sessions WHERE user_id = $1", userID)
			if guildID != uuid.Nil {
				broadcastChannelEvent(ctx, db, hub, guildID, channelID, isPrivate, models.WSEvent{
					Type: models.EventVoiceStateUpdate,
					Data: map[string]any{
						"action":     "leave",
						"channel_id": channelID,
						"user_id":    userID,
					},
				})
			}
		}

		_, _ = db.Pool.Exec(ctx, "UPDATE users SET status = 'offline', custom_activity = NULL WHERE id = $1", userID)
		targetIDs := hub.GetRelatedUserIDs(userID)
		hub.BroadcastToUsers(targetIDs, models.WSEvent{
			Type: models.EventUserUpdate,
			Data: map[string]any{
				"id":              userID,
				"status":          "offline",
				"custom_activity": nil,
			},
		})
	}
}

// ServeWebSocket loads the user's guild memberships (via cache or DB) and upgrades to a gateway WebSocket.
func ServeWebSocket(db *database.DB, hub *gateway.Hub, userGuildsCache *gateway.UserGuildsCache) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		userID, ok := auth.GetUserIDFromContext(r.Context())
		if !ok {
			http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
			return
		}

		if cachedGuilds, found := userGuildsCache.Get(userID); found {
			for _, gID := range cachedGuilds {
				hub.AddGuildMember(gID, userID)
			}
		} else {
			queryCtx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
			rows, err := db.Pool.Query(queryCtx, "SELECT guild_id FROM guild_members WHERE user_id = $1", userID)
			if err == nil {
				var gIDs []uuid.UUID
				for rows.Next() {
					var gID uuid.UUID
					if rows.Scan(&gID) == nil {
						gIDs = append(gIDs, gID)
						hub.AddGuildMember(gID, userID)
					}
				}
				rows.Close()
				userGuildsCache.Set(userID, gIDs)
			}
			cancel()
		}

		gateway.ServeWs(hub, w, r, userID)
	}
}
