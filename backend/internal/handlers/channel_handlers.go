package handlers

import (
	"context"
	"encoding/json"
	"net/http"
	"time"

	"github.com/go-chi/chi/v5"
	"github.com/google/uuid"
	"github.com/zerovc/zerovc/backend/internal/audit"
	"github.com/zerovc/zerovc/backend/internal/auth"
	"github.com/zerovc/zerovc/backend/internal/database"
	"github.com/zerovc/zerovc/backend/internal/gateway"
	"github.com/zerovc/zerovc/backend/internal/models"
	"github.com/zerovc/zerovc/backend/internal/voice"
)

type ChannelHandler struct {
	db        *database.DB
	hub       *gateway.Hub
	livekit   *voice.LiveKitService
	debouncer *ChannelAudienceDebouncer
}

func NewChannelHandler(db *database.DB, hub *gateway.Hub, livekit *voice.LiveKitService) *ChannelHandler {
	return &ChannelHandler{
		db:      db,
		hub:     hub,
		livekit: livekit,
	}
}

func (h *ChannelHandler) SetAudienceDebouncer(d *ChannelAudienceDebouncer) {
	h.debouncer = d
}

type CreateChannelRequest struct {
	Name       string             `json:"name"`
	Type       models.ChannelType `json:"type"` // "text", "voice", "category"
	CategoryID *uuid.UUID         `json:"category_id,omitempty"`
	Topic      string             `json:"topic"`
	IsPrivate  bool               `json:"is_private"`
	RoleIDs    []uuid.UUID        `json:"role_ids,omitempty"`
}

type UpdateChannelRequest struct {
	Name                 *string                              `json:"name,omitempty"`
	Topic                *string                              `json:"topic,omitempty"`
	Position             *int                                 `json:"position,omitempty"`
	CategoryID           *uuid.UUID                           `json:"category_id,omitempty"`
	ClearCategory        *bool                                `json:"clear_category,omitempty"`
	IsPrivate            *bool                                `json:"is_private,omitempty"`
	SlowmodeSeconds      *int                                 `json:"slowmode_seconds,omitempty"`
	RoleIDs              []uuid.UUID                          `json:"role_ids,omitempty"`
	PermissionOverwrites *[]models.ChannelPermissionOverwrite `json:"permission_overwrites,omitempty"`
}

type ReorderChannelItem struct {
	ID            uuid.UUID  `json:"id"`
	Position      int        `json:"position"`
	CategoryID    *uuid.UUID `json:"category_id,omitempty"`
	ClearCategory bool       `json:"clear_category,omitempty"`
}

type ReorderChannelsRequest struct {
	Channels   []ReorderChannelItem `json:"channels,omitempty"`
	ChannelIDs []uuid.UUID          `json:"channel_ids,omitempty"`
}

func (h *ChannelHandler) checkChannelPermissions(ctx context.Context, guildID, userID uuid.UUID) (bool, string) {
	var ownerID uuid.UUID
	err := h.db.Pool.QueryRow(ctx, "SELECT owner_id FROM guilds WHERE id = $1", guildID).Scan(&ownerID)
	if err != nil {
		return false, "servidor não encontrado"
	}
	if userID == ownerID {
		return true, ""
	}

	actorCtx, err := loadActorGuildContext(ctx, h.db, guildID, userID)
	if err != nil {
		return false, "membro não encontrado no servidor"
	}
	if actorCtx.IsOwner || actorCtx.HasAdmin || (actorCtx.Perms&models.PermManageChannels) != 0 {
		return true, ""
	}
	return false, "você não tem permissão para gerenciar canais"
}

func (h *ChannelHandler) Create(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	guildIDStr := chi.URLParam(r, "guildID")
	guildID, err := uuid.Parse(guildIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid guild id"}`, http.StatusBadRequest)
		return
	}

	allowed, msg := h.checkChannelPermissions(r.Context(), guildID, userID)
	if !allowed {
		http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
		return
	}

	var req CreateChannelRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.Name == "" {
		http.Error(w, `{"error":"channel name required"}`, http.StatusBadRequest)
		return
	}

	if req.Type != models.ChannelTypeText && req.Type != models.ChannelTypeVoice && req.Type != models.ChannelTypeCategory {
		req.Type = models.ChannelTypeText
	}

	// Categories cannot have a parent category
	if req.Type == models.ChannelTypeCategory {
		req.CategoryID = nil
	} else if req.CategoryID != nil {
		var validCategory bool
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM channels WHERE id = $1 AND guild_id = $2 AND type = 'category')", req.CategoryID, guildID).Scan(&validCategory)
		if !validCategory {
			http.Error(w, `{"error":"categoria inválida ou não pertence a este servidor"}`, http.StatusBadRequest)
			return
		}
	}

	var channel models.Channel
	query := `
		INSERT INTO channels (guild_id, name, type, category_id, topic, is_private)
		VALUES ($1, $2, $3, $4, $5, $6)
		RETURNING id, guild_id, name, type, category_id, topic, position, is_private, created_at
	`
	err = h.db.Pool.QueryRow(r.Context(), query, guildID, req.Name, req.Type, req.CategoryID, req.Topic, req.IsPrivate).Scan(
		&channel.ID, &channel.GuildID, &channel.Name, &channel.Type, &channel.CategoryID, &channel.Topic, &channel.Position, &channel.IsPrivate, &channel.CreatedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"failed to create channel"}`, http.StatusInternalServerError)
		return
	}

	// Insert role access if private
	if req.IsPrivate && len(req.RoleIDs) > 0 {
		validRoleIDs := make([]uuid.UUID, 0, len(req.RoleIDs))
		for _, roleID := range req.RoleIDs {
			var roleBelongs bool
			_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM guild_roles WHERE id = $1 AND guild_id = $2)", roleID, guildID).Scan(&roleBelongs)
			if roleBelongs {
				h.db.Pool.Exec(r.Context(), "INSERT INTO channel_role_access (channel_id, role_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", channel.ID, roleID)
				validRoleIDs = append(validRoleIDs, roleID)
			}
		}
		channel.RoleIDs = validRoleIDs
	}

	broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channel.ID, channel.IsPrivate, models.WSEvent{
		Type: models.EventChannelCreate,
		Data: channel,
	})

	audit.Log(r.Context(), h.db, h.hub, guildID, userID, "CHANNEL_CREATE", &channel.ID, map[string]any{
		"name": channel.Name,
		"type": channel.Type,
	})

	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusCreated)
	json.NewEncoder(w).Encode(channel)
}

func (h *ChannelHandler) Update(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	channelIDStr := chi.URLParam(r, "id")
	channelID, err := uuid.Parse(channelIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	var isPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, is_private FROM channels WHERE id = $1", channelID).Scan(&guildID, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
		return
	}

	canManage, err := canUserManageChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canManage {
		http.Error(w, `{"error":"forbidden: você não tem permissão para gerenciar este canal"}`, http.StatusForbidden)
		return
	}

	if isPrivate {
		canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
		if err != nil || !canAccess {
			http.Error(w, `{"error":"forbidden: você não tem permissão para gerenciar este canal restrito"}`, http.StatusForbidden)
			return
		}
	}

	var req UpdateChannelRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request"}`, http.StatusBadRequest)
		return
	}

	if (req.ClearCategory == nil || !*req.ClearCategory) && req.CategoryID != nil {
		var validCategory bool
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM channels WHERE id = $1 AND guild_id = $2 AND type = 'category')", req.CategoryID, guildID).Scan(&validCategory)
		if !validCategory {
			http.Error(w, `{"error":"categoria inválida ou não pertence a este servidor"}`, http.StatusBadRequest)
			return
		}
	}

	type pendingOverwrite struct {
		RoleID uuid.UUID
		Allow  int64
		Deny   int64
	}
	var pendingOverwrites []pendingOverwrite
	if req.PermissionOverwrites != nil {
		actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, userID)
		if err != nil {
			http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
			return
		}

		type guildRoleMeta struct {
			Name     string
			Position int
		}
		guildRoles := make(map[uuid.UUID]guildRoleMeta)
		roleRows, err := h.db.Pool.Query(r.Context(), "SELECT id, name, position FROM guild_roles WHERE guild_id = $1", guildID)
		if err != nil {
			http.Error(w, `{"error":"failed to load guild roles"}`, http.StatusInternalServerError)
			return
		}
		for roleRows.Next() {
			var rid uuid.UUID
			var meta guildRoleMeta
			if roleRows.Scan(&rid, &meta.Name, &meta.Position) == nil {
				guildRoles[rid] = meta
			}
		}
		roleRows.Close()

		existingOverwrites, err := loadOverwritesMap(r.Context(), h.db, channelID)
		if err != nil {
			http.Error(w, `{"error":"failed to load channel overwrites"}`, http.StatusInternalServerError)
			return
		}

		seenRoles := make(map[uuid.UUID]bool)
		finalByRole := make(map[uuid.UUID]pendingOverwrite)
		var finalOrder []uuid.UUID

		for _, ow := range *req.PermissionOverwrites {
			role, ok := guildRoles[ow.RoleID]
			if !ok {
				continue
			}
			seenRoles[ow.RoleID] = true
			allowClean := ow.Allow & ^models.PermAdministrator
			prev := existingOverwrites[ow.RoleID]

			if allowClean == 0 && ow.Deny == 0 {
				if prev.Allow != 0 || prev.Deny != 0 {
					if allowed, msg := actorCtx.canManageRoleOverwrite(role.Name, role.Position, canManage, 0, prev.Deny); !allowed {
						http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
						return
					}
				}
				delete(finalByRole, ow.RoleID)
				continue
			}

			if allowClean != prev.Allow || ow.Deny != prev.Deny {
				addedAllow := allowClean & ^prev.Allow
				addedDeny := ow.Deny & ^prev.Deny
				if allowed, msg := actorCtx.canManageRoleOverwrite(role.Name, role.Position, canManage, addedAllow, addedDeny); !allowed {
					http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
					return
				}
			}

			if _, exists := finalByRole[ow.RoleID]; !exists {
				finalOrder = append(finalOrder, ow.RoleID)
			}
			finalByRole[ow.RoleID] = pendingOverwrite{
				RoleID: ow.RoleID,
				Allow:  allowClean,
				Deny:   ow.Deny,
			}
		}

		for roleID, prev := range existingOverwrites {
			if seenRoles[roleID] || (prev.Allow == 0 && prev.Deny == 0) {
				continue
			}
			role, ok := guildRoles[roleID]
			if !ok {
				continue
			}
			if allowed, msg := actorCtx.canManageRoleOverwrite(role.Name, role.Position, canManage, 0, prev.Deny); !allowed {
				http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
				return
			}
		}

		for _, rid := range finalOrder {
			if item, ok := finalByRole[rid]; ok {
				pendingOverwrites = append(pendingOverwrites, item)
			}
		}
	}

	if req.SlowmodeSeconds != nil && (*req.SlowmodeSeconds < 0 || *req.SlowmodeSeconds > 21600) {
		http.Error(w, `{"error":"slowmode_seconds deve estar entre 0 e 21600 segundos"}`, http.StatusBadRequest)
		return
	}

	var channel models.Channel
	var query string

	if req.ClearCategory != nil && *req.ClearCategory {
		query = `
			UPDATE channels
			SET name = COALESCE($1, name),
			    topic = COALESCE($2, topic),
			    position = COALESCE($3, position),
			    is_private = COALESCE($4, is_private),
			    slowmode_seconds = COALESCE($5, slowmode_seconds),
			    category_id = NULL
			WHERE id = $6
			RETURNING id, guild_id, name, type, category_id, topic, position, is_private, COALESCE(slowmode_seconds, 0), created_at
		`
		err = h.db.Pool.QueryRow(r.Context(), query, req.Name, req.Topic, req.Position, req.IsPrivate, req.SlowmodeSeconds, channelID).Scan(
			&channel.ID, &channel.GuildID, &channel.Name, &channel.Type, &channel.CategoryID, &channel.Topic, &channel.Position, &channel.IsPrivate, &channel.SlowmodeSeconds, &channel.CreatedAt,
		)
	} else if req.CategoryID != nil {
		query = `
			UPDATE channels
			SET name = COALESCE($1, name),
			    topic = COALESCE($2, topic),
			    position = COALESCE($3, position),
			    is_private = COALESCE($4, is_private),
			    slowmode_seconds = COALESCE($5, slowmode_seconds),
			    category_id = $6
			WHERE id = $7
			RETURNING id, guild_id, name, type, category_id, topic, position, is_private, COALESCE(slowmode_seconds, 0), created_at
		`
		err = h.db.Pool.QueryRow(r.Context(), query, req.Name, req.Topic, req.Position, req.IsPrivate, req.SlowmodeSeconds, req.CategoryID, channelID).Scan(
			&channel.ID, &channel.GuildID, &channel.Name, &channel.Type, &channel.CategoryID, &channel.Topic, &channel.Position, &channel.IsPrivate, &channel.SlowmodeSeconds, &channel.CreatedAt,
		)
	} else {
		query = `
			UPDATE channels
			SET name = COALESCE($1, name),
			    topic = COALESCE($2, topic),
			    position = COALESCE($3, position),
			    is_private = COALESCE($4, is_private),
			    slowmode_seconds = COALESCE($5, slowmode_seconds)
			WHERE id = $6
			RETURNING id, guild_id, name, type, category_id, topic, position, is_private, COALESCE(slowmode_seconds, 0), created_at
		`
		err = h.db.Pool.QueryRow(r.Context(), query, req.Name, req.Topic, req.Position, req.IsPrivate, req.SlowmodeSeconds, channelID).Scan(
			&channel.ID, &channel.GuildID, &channel.Name, &channel.Type, &channel.CategoryID, &channel.Topic, &channel.Position, &channel.IsPrivate, &channel.SlowmodeSeconds, &channel.CreatedAt,
		)
	}

	if err != nil {
		http.Error(w, `{"error":"failed to update channel"}`, http.StatusInternalServerError)
		return
	}

	// Update role access if provided
	if req.RoleIDs != nil {
		h.db.Pool.Exec(r.Context(), "DELETE FROM channel_role_access WHERE channel_id = $1", channelID)
		validRoleIDs := make([]uuid.UUID, 0, len(req.RoleIDs))
		for _, roleID := range req.RoleIDs {
			var roleBelongs bool
			_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM guild_roles WHERE id = $1 AND guild_id = $2)", roleID, guildID).Scan(&roleBelongs)
			if roleBelongs {
				h.db.Pool.Exec(r.Context(), "INSERT INTO channel_role_access (channel_id, role_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", channelID, roleID)
				validRoleIDs = append(validRoleIDs, roleID)
			}
		}
		channel.RoleIDs = validRoleIDs
	}

	// Update permission overwrites if provided (all overwrites already validated above)
	if req.PermissionOverwrites != nil {
		h.db.Pool.Exec(r.Context(), "DELETE FROM channel_permission_overwrites WHERE channel_id = $1", channelID)
		for _, ow := range pendingOverwrites {
			h.db.Pool.Exec(r.Context(), `
				INSERT INTO channel_permission_overwrites (channel_id, role_id, allow, deny)
				VALUES ($1, $2, $3, $4)
				ON CONFLICT (channel_id, role_id) DO UPDATE SET allow = EXCLUDED.allow, deny = EXCLUDED.deny
			`, channelID, ow.RoleID, ow.Allow, ow.Deny)
		}
	}

	// Always load permission overwrites into channel object
	owRows, owErr := h.db.Pool.Query(r.Context(), "SELECT channel_id, role_id, allow, deny FROM channel_permission_overwrites WHERE channel_id = $1", channelID)
	if owErr == nil {
		for owRows.Next() {
			var ow models.ChannelPermissionOverwrite
			if owRows.Scan(&ow.ChannelID, &ow.RoleID, &ow.Allow, &ow.Deny) == nil {
				channel.PermissionOverwrites = append(channel.PermissionOverwrites, ow)
			}
		}
		owRows.Close()
	}

	broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channel.ID, channel.IsPrivate, models.WSEvent{
		Type: models.EventChannelUpdate,
		Data: channel,
	})

	if h.debouncer != nil {
		h.debouncer.Trigger(channel.ID)
	}

	audit.Log(r.Context(), h.db, h.hub, guildID, userID, "CHANNEL_UPDATE", &channel.ID, map[string]any{
		"name":  channel.Name,
		"topic": channel.Topic,
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(channel)
}

func (h *ChannelHandler) Delete(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	channelIDStr := chi.URLParam(r, "id")
	channelID, err := uuid.Parse(channelIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	var channelType models.ChannelType
	var isPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, type, is_private FROM channels WHERE id = $1", channelID).Scan(&guildID, &channelType, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
		return
	}

	canManage, err := canUserManageChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canManage {
		http.Error(w, `{"error":"forbidden: você não tem permissão para gerenciar este canal"}`, http.StatusForbidden)
		return
	}

	if isPrivate {
		canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
		if err != nil || !canAccess {
			http.Error(w, `{"error":"forbidden: você não tem permissão para excluir este canal restrito"}`, http.StatusForbidden)
			return
		}
	}

	// Begin Atomic Transaction
	tx, err := h.db.Pool.Begin(r.Context())
	if err != nil {
		http.Error(w, `{"error":"failed to start transaction"}`, http.StatusInternalServerError)
		return
	}
	defer tx.Rollback(r.Context())

	// 1. If category is being deleted, move child channels to root (category_id = NULL)
	if channelType == models.ChannelTypeCategory {
		if _, err := tx.Exec(r.Context(), "UPDATE channels SET category_id = NULL WHERE category_id = $1", channelID); err != nil {
			http.Error(w, `{"error":"failed to reparent category child channels"}`, http.StatusInternalServerError)
			return
		}
	}

	// 2. Delete channel (Postgres cascades delete to messages, voice_sessions, overwrites, etc.)
	if _, err := tx.Exec(r.Context(), "DELETE FROM channels WHERE id = $1", channelID); err != nil {
		http.Error(w, `{"error":"failed to delete channel"}`, http.StatusInternalServerError)
		return
	}

	// Commit Transaction
	if err := tx.Commit(r.Context()); err != nil {
		http.Error(w, `{"error":"failed to commit channel deletion"}`, http.StatusInternalServerError)
		return
	}

	// Post-Commit Side Effects
	broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channelID, isPrivate, models.WSEvent{
		Type: models.EventChannelDelete,
		Data: map[string]any{"id": channelID, "guild_id": guildID},
	})

	audit.Log(r.Context(), h.db, h.hub, guildID, userID, "CHANNEL_DELETE", &channelID, map[string]any{
		"type": channelType,
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "id": channelID})
}

func (h *ChannelHandler) Reorder(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	guildIDStr := chi.URLParam(r, "guildID")
	guildID, err := uuid.Parse(guildIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid guild id"}`, http.StatusBadRequest)
		return
	}

	allowed, msg := h.checkChannelPermissions(r.Context(), guildID, userID)
	if !allowed {
		http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
		return
	}

	var req ReorderChannelsRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request"}`, http.StatusBadRequest)
		return
	}

	// Begin Atomic Transaction
	tx, err := h.db.Pool.Begin(r.Context())
	if err != nil {
		http.Error(w, `{"error":"failed to start transaction"}`, http.StatusInternalServerError)
		return
	}
	defer tx.Rollback(r.Context())

	// Granular reorder with category_id and position
	if len(req.Channels) > 0 {
		for _, item := range req.Channels {
			if item.ClearCategory {
				if _, err := tx.Exec(r.Context(), "UPDATE channels SET position = $1, category_id = NULL WHERE id = $2 AND guild_id = $3", item.Position, item.ID, guildID); err != nil {
					http.Error(w, `{"error":"failed to update channel position"}`, http.StatusInternalServerError)
					return
				}
			} else if item.CategoryID != nil {
				var catExists bool
				err := tx.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM channels WHERE id = $1 AND guild_id = $2 AND type = 'category')", *item.CategoryID, guildID).Scan(&catExists)
				if err != nil || !catExists {
					http.Error(w, `{"error":"invalid category id for this server"}`, http.StatusBadRequest)
					return
				}
				if _, err := tx.Exec(r.Context(), "UPDATE channels SET position = $1, category_id = $2 WHERE id = $3 AND guild_id = $4", item.Position, item.CategoryID, item.ID, guildID); err != nil {
					http.Error(w, `{"error":"failed to update channel position"}`, http.StatusInternalServerError)
					return
				}
			} else {
				if _, err := tx.Exec(r.Context(), "UPDATE channels SET position = $1 WHERE id = $2 AND guild_id = $3", item.Position, item.ID, guildID); err != nil {
					http.Error(w, `{"error":"failed to update channel position"}`, http.StatusInternalServerError)
					return
				}
			}
		}
	} else if len(req.ChannelIDs) > 0 {
		// Fallback simple reorder
		for idx, id := range req.ChannelIDs {
			if _, err := tx.Exec(r.Context(), "UPDATE channels SET position = $1 WHERE id = $2 AND guild_id = $3", idx, id, guildID); err != nil {
				http.Error(w, `{"error":"failed to update channel position"}`, http.StatusInternalServerError)
				return
			}
		}
	}

	if err := tx.Commit(r.Context()); err != nil {
		http.Error(w, `{"error":"failed to commit channel reorder"}`, http.StatusInternalServerError)
		return
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

type JoinVoiceResponse struct {
	Token            string `json:"token"`
	ScreenShareToken string `json:"screenshare_token,omitempty"`
	LiveKitURL       string `json:"livekit_url"`
	RoomName         string `json:"room_name"`
	E2EEEnabled      bool   `json:"e2ee_enabled"`
}

func (h *ChannelHandler) JoinVoice(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	channelIDStr := chi.URLParam(r, "id")
	channelID, err := uuid.Parse(channelIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	var channelType models.ChannelType
	var isPrivate bool
	var isE2EE bool
	var isMember bool
	var user models.User

	// Combina a checagem de canal, pertinência do membro à guild e dados do usuário em 1 roundtrip
	consolidatedQuery := `
		SELECT 
			c.guild_id, c.type, c.is_private, COALESCE(c.e2ee_enabled, false),
			EXISTS(SELECT 1 FROM guild_members gm WHERE gm.guild_id = c.guild_id AND gm.user_id = $2) AS is_member,
			u.id, u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status
		FROM channels c
		CROSS JOIN users u
		WHERE c.id = $1 AND u.id = $2
	`
	err = h.db.Pool.QueryRow(r.Context(), consolidatedQuery, channelID, userID).Scan(
		&guildID, &channelType, &isPrivate, &isE2EE, &isMember,
		&user.ID, &user.Username, &user.DisplayName, &user.AvatarURL, &user.BannerURL, &user.Bio, &user.Status, &user.CustomStatus,
	)
	if err != nil || channelType != models.ChannelTypeVoice {
		http.Error(w, `{"error":"voice channel not found"}`, http.StatusNotFound)
		return
	}

	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: você não tem acesso a este canal"}`, http.StatusForbidden)
		return
	}

	canConnect, err := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, userID, models.PermConnectVoice)
	if err != nil || !canConnect {
		http.Error(w, `{"error":"forbidden: você não tem permissão para conectar neste canal de voz"}`, http.StatusForbidden)
		return
	}

	var joinReq struct {
		IsMuted    *bool `json:"is_muted,omitempty"`
		IsDeafened *bool `json:"is_deafened,omitempty"`
	}
	_ = json.NewDecoder(r.Body).Decode(&joinReq)

	isMuted := false
	if joinReq.IsMuted != nil {
		isMuted = *joinReq.IsMuted
	}
	isDeafened := false
	if joinReq.IsDeafened != nil {
		isDeafened = *joinReq.IsDeafened
	}
	if isDeafened {
		isMuted = true
	}

	var mutedUntil *time.Time
	_ = h.db.Pool.QueryRow(r.Context(), "SELECT muted_until FROM guild_members WHERE guild_id = $1 AND user_id = $2", guildID, userID).Scan(&mutedUntil)
	isServerMuted := mutedUntil != nil && mutedUntil.After(time.Now().UTC())

	canSpeak, _ := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, userID, models.PermSpeakVoice)
	if !canSpeak || isServerMuted {
		isMuted = true
		canSpeak = false
	}

	var oldChannelID *uuid.UUID
	var oldGuildID *uuid.UUID
	var oldIsPrivate bool
	var currChID uuid.UUID
	var currGldID uuid.UUID
	var currIsPrivate bool
	errOld := h.db.Pool.QueryRow(r.Context(), `
		SELECT vs.channel_id, c.guild_id, c.is_private
		FROM voice_sessions vs
		JOIN channels c ON c.id = vs.channel_id
		WHERE vs.user_id = $1
	`, userID).Scan(&currChID, &currGldID, &currIsPrivate)
	if errOld == nil && currChID != channelID {
		oldChannelID = &currChID
		oldGuildID = &currGldID
		oldIsPrivate = currIsPrivate
	}

	preserveServerState := oldGuildID != nil && *oldGuildID == guildID
	voiceSessionQuery := `
		INSERT INTO voice_sessions (channel_id, user_id, is_muted, is_deafened, server_muted, server_deafened, is_screensharing)
		VALUES ($1, $2, $3, $4, false, false, false)
		ON CONFLICT (user_id) DO UPDATE
		SET channel_id = EXCLUDED.channel_id,
		    is_muted = CASE WHEN $5 AND COALESCE(voice_sessions.server_muted, false) THEN true ELSE EXCLUDED.is_muted END,
		    is_deafened = CASE WHEN $5 AND COALESCE(voice_sessions.server_deafened, false) THEN true ELSE EXCLUDED.is_deafened END,
		    server_muted = CASE WHEN $5 THEN COALESCE(voice_sessions.server_muted, false) ELSE false END,
		    server_deafened = CASE WHEN $5 THEN COALESCE(voice_sessions.server_deafened, false) ELSE false END,
		    is_screensharing = false,
		    joined_at = CURRENT_TIMESTAMP
		RETURNING id, channel_id, user_id, is_muted, is_deafened, COALESCE(server_muted, false), COALESCE(server_deafened, false), is_screensharing, joined_at
	`
	var session models.VoiceSession
	err = h.db.Pool.QueryRow(r.Context(), voiceSessionQuery, channelID, userID, isMuted, isDeafened, preserveServerState).Scan(
		&session.ID, &session.ChannelID, &session.UserID, &session.IsMuted, &session.IsDeafened, &session.ServerMuted, &session.ServerDeafened, &session.IsScreensharing, &session.JoinedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"failed to save voice session"}`, http.StatusInternalServerError)
		return
	}
	if session.ServerMuted {
		canSpeak = false
	}
	session.User = user.ToPublic()

	roomName := channelID.String()
	metaJSON := voice.BuildLiveKitParticipantMetadata(user.AvatarURL, user.DisplayName, user.Username, user.CustomStatus, userID, isE2EE)
	token, err := h.livekit.GenerateJoinToken(roomName, userID, user.Username, string(metaJSON), canSpeak)
	if err != nil {
		http.Error(w, `{"error":"failed to generate voice token"}`, http.StatusInternalServerError)
		return
	}

	if oldChannelID != nil && oldGuildID != nil {
		broadcastChannelEvent(r.Context(), h.db, h.hub, *oldGuildID, *oldChannelID, oldIsPrivate, models.WSEvent{
			Type: models.EventVoiceStateUpdate,
			Data: map[string]any{
				"action":     "leave",
				"channel_id": *oldChannelID,
				"user_id":    userID,
			},
		})
	}

	broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channelID, isPrivate, models.WSEvent{
		Type: models.EventVoiceStateUpdate,
		Data: map[string]any{
			"action":  "join",
			"session": session,
		},
	})

	var screenShareToken string
	canStream, _ := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, userID, models.PermStreamVoice)
	if canStream {
		screenShareToken, _ = h.livekit.GenerateScreenShareToken(roomName, userID, user.Username, string(metaJSON))
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(JoinVoiceResponse{
		Token:            token,
		ScreenShareToken: screenShareToken,
		LiveKitURL:       h.livekit.ResolvePublicURL(r),
		RoomName:         roomName,
		E2EEEnabled:      isE2EE,
	})
}

func (h *ChannelHandler) LeaveVoice(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	channelIDStr := chi.URLParam(r, "id")
	channelID, err := uuid.Parse(channelIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	var isPrivate bool
	h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, is_private FROM channels WHERE id = $1", channelID).Scan(&guildID, &isPrivate)

	tag, err := h.db.Pool.Exec(r.Context(), "DELETE FROM voice_sessions WHERE user_id = $1 AND channel_id = $2", userID, channelID)
	if err != nil {
		http.Error(w, `{"error":"failed to leave voice"}`, http.StatusInternalServerError)
		return
	}

	if tag.RowsAffected() > 0 && guildID != uuid.Nil {
		broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channelID, isPrivate, models.WSEvent{
			Type: models.EventVoiceStateUpdate,
			Data: map[string]any{
				"action":     "leave",
				"channel_id": channelID,
				"user_id":    userID,
			},
		})
	}

	w.WriteHeader(http.StatusOK)
	w.Write([]byte(`{"success":true}`))
}

type UpdateVoiceStateRequest struct {
	IsMuted         *bool `json:"is_muted,omitempty"`
	IsDeafened      *bool `json:"is_deafened,omitempty"`
	IsScreensharing *bool `json:"is_screensharing,omitempty"`
}

func (h *ChannelHandler) UpdateVoiceState(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	channelIDStr := chi.URLParam(r, "id")
	channelID, err := uuid.Parse(channelIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
		return
	}

	var req UpdateVoiceStateRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	var isPrivate bool
	h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, is_private FROM channels WHERE id = $1", channelID).Scan(&guildID, &isPrivate)

	var serverMuted, serverDeafened bool
	if err := h.db.Pool.QueryRow(r.Context(), `
		SELECT COALESCE(server_muted, false), COALESCE(server_deafened, false)
		FROM voice_sessions WHERE user_id = $1 AND channel_id = $2
	`, userID, channelID).Scan(&serverMuted, &serverDeafened); err != nil {
		http.Error(w, `{"error":"session not found"}`, http.StatusNotFound)
		return
	}

	if req.IsMuted != nil && !*req.IsMuted {
		if serverMuted {
			http.Error(w, `{"error":"forbidden: você foi silenciado pelo servidor"}`, http.StatusForbidden)
			return
		}

		var mutedUntil *time.Time
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT muted_until FROM guild_members WHERE guild_id = $1 AND user_id = $2", guildID, userID).Scan(&mutedUntil)
		if mutedUntil != nil && mutedUntil.After(time.Now().UTC()) {
			http.Error(w, `{"error":"forbidden: você foi silenciado pela moderação deste servidor"}`, http.StatusForbidden)
			return
		}

		canSpeak, _ := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, userID, models.PermSpeakVoice)
		if !canSpeak {
			http.Error(w, `{"error":"forbidden: você não tem permissão para falar neste canal de voz"}`, http.StatusForbidden)
			return
		}
	}

	if req.IsDeafened != nil && !*req.IsDeafened && serverDeafened {
		http.Error(w, `{"error":"forbidden: você foi ensurdecido pelo servidor"}`, http.StatusForbidden)
		return
	}

	if req.IsScreensharing != nil && *req.IsScreensharing {
		canStream, _ := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, userID, models.PermStreamVoice)
		if !canStream {
			http.Error(w, `{"error":"forbidden: você não tem permissão para transmitir vídeo neste canal de voz"}`, http.StatusForbidden)
			return
		}
	}

	query := `
		UPDATE voice_sessions
		SET is_muted = COALESCE($1, is_muted),
		    is_deafened = COALESCE($2, is_deafened),
		    is_screensharing = COALESCE($3, is_screensharing)
		WHERE user_id = $4 AND channel_id = $5
		RETURNING id, channel_id, user_id, is_muted, is_deafened, COALESCE(server_muted, false), COALESCE(server_deafened, false), is_screensharing, joined_at
	`
	var session models.VoiceSession
	err = h.db.Pool.QueryRow(r.Context(), query, req.IsMuted, req.IsDeafened, req.IsScreensharing, userID, channelID).Scan(
		&session.ID, &session.ChannelID, &session.UserID, &session.IsMuted, &session.IsDeafened, &session.ServerMuted, &session.ServerDeafened, &session.IsScreensharing, &session.JoinedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"session not found"}`, http.StatusNotFound)
		return
	}

	var u models.UserPublic
	h.db.Pool.QueryRow(r.Context(), `
		SELECT id, username, COALESCE(display_name, ''), COALESCE(avatar_url, ''), COALESCE(banner_url, ''), COALESCE(bio, ''), COALESCE(status, 'offline'), COALESCE(custom_status, '')
		FROM users WHERE id = $1
	`, session.UserID).Scan(&u.ID, &u.Username, &u.DisplayName, &u.AvatarURL, &u.BannerURL, &u.Bio, &u.Status, &u.CustomStatus)
	session.User = u

	broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channelID, isPrivate, models.WSEvent{
		Type: models.EventVoiceStateUpdate,
		Data: map[string]any{
			"action":  "update",
			"session": session,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(session)
}

type AdminUpdateVoiceStateRequest struct {
	IsMuted         *bool      `json:"is_muted,omitempty"`
	IsDeafened      *bool      `json:"is_deafened,omitempty"`
	Disconnect      *bool      `json:"disconnect,omitempty"`
	TargetChannelID *uuid.UUID `json:"target_channel_id,omitempty"`
}

func (h *ChannelHandler) AdminUpdateVoiceState(w http.ResponseWriter, r *http.Request) {
	adminID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	channelIDStr := chi.URLParam(r, "channelID")
	channelID, err := uuid.Parse(channelIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
		return
	}

	targetUserIDStr := chi.URLParam(r, "userID")
	targetUserID, err := uuid.Parse(targetUserIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid user id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	var ownerID uuid.UUID
	var srcPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT c.guild_id, g.owner_id, c.is_private
		FROM channels c 
		JOIN guilds g ON g.id = c.guild_id 
		WHERE c.id = $1
	`, channelID).Scan(&guildID, &ownerID, &srcPrivate)
	if err != nil {
		http.Error(w, `{"error":"channel or guild not found"}`, http.StatusNotFound)
		return
	}

	var req AdminUpdateVoiceStateRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request payload"}`, http.StatusBadRequest)
		return
	}

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, adminID)
	if err != nil {
		http.Error(w, `{"error":"actor not found in guild"}`, http.StatusForbidden)
		return
	}

	if !actorCtx.IsOwner {
		if targetUserID == ownerID {
			http.Error(w, `{"error":"forbidden: não é possível moderar o dono do servidor"}`, http.StatusForbidden)
			return
		}

		if req.TargetChannelID != nil {
			var validTarget bool
			err := h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM channels WHERE id = $1 AND guild_id = $2 AND type = 'voice')", *req.TargetChannelID, guildID).Scan(&validTarget)
			if err != nil || !validTarget {
				http.Error(w, `{"error":"canal de voz de destino inválido"}`, http.StatusBadRequest)
				return
			}

			hasMovePerm, _ := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, adminID, models.PermMoveMembers)
			if !hasMovePerm {
				http.Error(w, `{"error":"forbidden: você não tem permissão para mover membros"}`, http.StatusForbidden)
				return
			}
		} else {
			if req.Disconnect != nil && *req.Disconnect {
				hasMovePerm, _ := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, adminID, models.PermMoveMembers)
				if !hasMovePerm {
					http.Error(w, `{"error":"forbidden: você não tem permissão para desconectar membros de voz"}`, http.StatusForbidden)
					return
				}
			}
			if req.IsDeafened != nil {
				hasDeafenPerm, _ := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, adminID, models.PermDeafenVoice)
				if !hasDeafenPerm {
					http.Error(w, `{"error":"forbidden: você não tem permissão para ensurdecer membros de voz"}`, http.StatusForbidden)
					return
				}
			}
			if req.IsMuted != nil {
				hasMutePerm, _ := canUserPerformInChannel(r.Context(), h.db, guildID, channelID, adminID, models.PermMuteVoice)
				if !hasMutePerm {
					http.Error(w, `{"error":"forbidden: você não tem permissão para silenciar membros de voz"}`, http.StatusForbidden)
					return
				}
			}
		}

		if adminID != targetUserID {
			var targetHighestPos int = 999999
			_ = h.db.Pool.QueryRow(r.Context(), `
				SELECT COALESCE(MIN(gr.position), 999999)
				FROM guild_roles gr
				INNER JOIN guild_member_roles gmr ON gmr.role_id = gr.id
				WHERE gmr.guild_id = $1 AND gmr.user_id = $2 AND gr.name != '@everyone'
			`, guildID, targetUserID).Scan(&targetHighestPos)

			if targetHighestPos <= actorCtx.MaxPos {
				http.Error(w, `{"error":"forbidden: você não pode moderar um membro com cargo igual ou superior ao seu na hierarquia"}`, http.StatusForbidden)
				return
			}
		}
	}

	if req.TargetChannelID != nil {
		targetChannelID := *req.TargetChannelID
		if targetChannelID == channelID {
			http.Error(w, `{"error":"o membro já está neste canal de voz"}`, http.StatusBadRequest)
			return
		}

		var targetType models.ChannelType
		var isPrivate bool
		err := h.db.Pool.QueryRow(r.Context(), "SELECT type, is_private FROM channels WHERE id = $1 AND guild_id = $2", targetChannelID, guildID).Scan(&targetType, &isPrivate)
		if err != nil || targetType != models.ChannelTypeVoice {
			http.Error(w, `{"error":"canal de voz de destino inválido"}`, http.StatusBadRequest)
			return
		}

		if !actorCtx.HasAdmin && !actorCtx.IsOwner {
			actorHasAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, targetChannelID, adminID)
			if err != nil || !actorHasAccess {
				http.Error(w, `{"error":"forbidden: você não tem acesso ao canal de destino"}`, http.StatusForbidden)
				return
			}
		}

		targetHasAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, targetChannelID, targetUserID)
		if err != nil || !targetHasAccess {
			http.Error(w, `{"error":"o membro não tem acesso a esse canal de destino"}`, http.StatusForbidden)
			return
		}

		updateQuery := `
			UPDATE voice_sessions
			SET channel_id = $1, is_screensharing = false, joined_at = CURRENT_TIMESTAMP
			WHERE user_id = $2 AND channel_id = $3
			RETURNING id, channel_id, user_id, is_muted, is_deafened, COALESCE(server_muted, false), COALESCE(server_deafened, false), is_screensharing, joined_at
		`
		var session models.VoiceSession
		err = h.db.Pool.QueryRow(r.Context(), updateQuery, targetChannelID, targetUserID, channelID).Scan(
			&session.ID, &session.ChannelID, &session.UserID, &session.IsMuted, &session.IsDeafened, &session.ServerMuted, &session.ServerDeafened, &session.IsScreensharing, &session.JoinedAt,
		)
		if err != nil {
			http.Error(w, `{"error":"participante não está mais neste canal de voz"}`, http.StatusNotFound)
			return
		}

		var u models.UserPublic
		h.db.Pool.QueryRow(r.Context(), `
			SELECT id, username, COALESCE(display_name, ''), COALESCE(avatar_url, ''), COALESCE(banner_url, ''), COALESCE(bio, ''), COALESCE(status, 'offline'), COALESCE(custom_status, '')
			FROM users WHERE id = $1
		`, session.UserID).Scan(&u.ID, &u.Username, &u.DisplayName, &u.AvatarURL, &u.BannerURL, &u.Bio, &u.Status, &u.CustomStatus)
		session.User = u

		moveEvent := models.WSEvent{
			Type: models.EventVoiceStateUpdate,
			Data: map[string]any{
				"action":            "move",
				"channel_id":        channelID,
				"target_channel_id": targetChannelID,
				"user_id":           targetUserID,
				"session":           session,
				"forced":            true,
				"guild_id":          guildID,
			},
		}
		if !channelHasViewRestrictions(r.Context(), h.db, guildID, channelID, srcPrivate) && !channelHasViewRestrictions(r.Context(), h.db, guildID, targetChannelID, isPrivate) {
			h.hub.BroadcastToGuild(guildID, moveEvent)
		} else {
			broadcastVoiceMoveEvent(r.Context(), h.db, h.hub, guildID, channelID, targetChannelID, targetUserID, session, moveEvent)
		}

		w.Header().Set("Content-Type", "application/json")
		json.NewEncoder(w).Encode(session)
		return
	}

	if req.Disconnect != nil && *req.Disconnect {
		h.db.Pool.Exec(r.Context(), "DELETE FROM voice_sessions WHERE user_id = $1 AND channel_id = $2", targetUserID, channelID)
		broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channelID, srcPrivate, models.WSEvent{
			Type: models.EventVoiceStateUpdate,
			Data: map[string]any{
				"action":     "leave",
				"channel_id": channelID,
				"user_id":    targetUserID,
				"forced":     true,
			},
		})
		w.Header().Set("Content-Type", "application/json")
		w.Write([]byte(`{"success":true,"action":"disconnect"}`))
		return
	}

	query := `
		UPDATE voice_sessions
		SET server_muted = COALESCE($1, server_muted),
		    server_deafened = COALESCE($2, server_deafened)
		WHERE user_id = $3 AND channel_id = $4
		RETURNING id, channel_id, user_id, is_muted, is_deafened, COALESCE(server_muted, false), COALESCE(server_deafened, false), is_screensharing, joined_at
	`
	var session models.VoiceSession
	err = h.db.Pool.QueryRow(r.Context(), query, req.IsMuted, req.IsDeafened, targetUserID, channelID).Scan(
		&session.ID, &session.ChannelID, &session.UserID, &session.IsMuted, &session.IsDeafened, &session.ServerMuted, &session.ServerDeafened, &session.IsScreensharing, &session.JoinedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"participant is not in this voice channel"}`, http.StatusNotFound)
		return
	}

	var u models.UserPublic
	h.db.Pool.QueryRow(r.Context(), `
		SELECT id, username, COALESCE(display_name, ''), COALESCE(avatar_url, ''), COALESCE(banner_url, ''), COALESCE(bio, ''), COALESCE(status, 'offline'), COALESCE(custom_status, '')
		FROM users WHERE id = $1
	`, session.UserID).Scan(&u.ID, &u.Username, &u.DisplayName, &u.AvatarURL, &u.BannerURL, &u.Bio, &u.Status, &u.CustomStatus)
	session.User = u

	broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channelID, srcPrivate, models.WSEvent{
		Type: models.EventVoiceStateUpdate,
		Data: map[string]any{
			"action":  "update",
			"session": session,
			"forced":  true,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(session)
}

func broadcastVoiceMoveEvent(ctx context.Context, db *database.DB, hub *gateway.Hub, guildID, srcChannelID, targetChannelID, targetUserID uuid.UUID, session models.VoiceSession, moveEvent models.WSEvent) {
	if hub == nil {
		return
	}
	srcAllowed, errSrc := GetPrivateChannelAllowedUserIDs(ctx, db, guildID, srcChannelID)
	targetAllowed, errTarget := GetPrivateChannelAllowedUserIDs(ctx, db, guildID, targetChannelID)
	if errSrc != nil || errTarget != nil {
		hub.BroadcastToUsers([]uuid.UUID{targetUserID}, moveEvent)
		return
	}

	srcSet := make(map[uuid.UUID]struct{}, len(srcAllowed))
	for _, uid := range srcAllowed {
		srcSet[uid] = struct{}{}
	}
	targetSet := make(map[uuid.UUID]struct{}, len(targetAllowed))
	for _, uid := range targetAllowed {
		targetSet[uid] = struct{}{}
	}

	var moveUsers, srcOnlyUsers, targetOnlyUsers []uuid.UUID
	moveSeen := make(map[uuid.UUID]struct{})
	for _, uid := range targetAllowed {
		if uid == targetUserID {
			moveUsers = append(moveUsers, uid)
			moveSeen[uid] = struct{}{}
			continue
		}
		if _, inSrc := srcSet[uid]; inSrc {
			moveUsers = append(moveUsers, uid)
			moveSeen[uid] = struct{}{}
		} else {
			targetOnlyUsers = append(targetOnlyUsers, uid)
		}
	}
	if _, ok := moveSeen[targetUserID]; !ok {
		moveUsers = append(moveUsers, targetUserID)
	}
	for _, uid := range srcAllowed {
		if uid == targetUserID {
			continue
		}
		if _, inTarget := targetSet[uid]; !inTarget {
			srcOnlyUsers = append(srcOnlyUsers, uid)
		}
	}

	if len(moveUsers) > 0 {
		hub.BroadcastToUsers(moveUsers, moveEvent)
	}
	if len(srcOnlyUsers) > 0 {
		hub.BroadcastToUsers(srcOnlyUsers, models.WSEvent{
			Type: models.EventVoiceStateUpdate,
			Data: map[string]any{
				"action":     "leave",
				"channel_id": srcChannelID,
				"user_id":    targetUserID,
			},
		})
	}
	if len(targetOnlyUsers) > 0 {
		hub.BroadcastToUsers(targetOnlyUsers, models.WSEvent{
			Type: models.EventVoiceStateUpdate,
			Data: map[string]any{
				"action":  "join",
				"session": session,
			},
		})
	}
}

type SetPermissionOverwriteRequest struct {
	Allow int64 `json:"allow"`
	Deny  int64 `json:"deny"`
}

func (h *ChannelHandler) UpdatePermissionOverwrite(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	channelIDStr := chi.URLParam(r, "id")
	channelID, err := uuid.Parse(channelIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
		return
	}

	roleIDStr := chi.URLParam(r, "roleID")
	roleID, err := uuid.Parse(roleIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid role id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id FROM channels WHERE id = $1", channelID).Scan(&guildID)
	if err != nil {
		http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
		return
	}

	var roleName string
	var rolePosition int
	err = h.db.Pool.QueryRow(r.Context(), "SELECT name, position FROM guild_roles WHERE id = $1 AND guild_id = $2", roleID, guildID).Scan(&roleName, &rolePosition)
	if err != nil {
		http.Error(w, `{"error":"role not found in guild"}`, http.StatusBadRequest)
		return
	}

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, userID)
	if err != nil {
		http.Error(w, `{"error":"actor not found in guild"}`, http.StatusForbidden)
		return
	}

	var req SetPermissionOverwriteRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request"}`, http.StatusBadRequest)
		return
	}

	canManage, _ := canUserManageChannel(r.Context(), h.db, guildID, channelID, userID)

	var existing roleOverwrite
	_ = h.db.Pool.QueryRow(r.Context(), "SELECT allow, deny FROM channel_permission_overwrites WHERE channel_id = $1 AND role_id = $2", channelID, roleID).Scan(&existing.Allow, &existing.Deny)

	allowClean := req.Allow & ^models.PermAdministrator
	var addedAllow, addedDeny int64
	if allowClean == 0 && req.Deny == 0 {
		addedDeny = existing.Deny
	} else {
		addedAllow = allowClean & ^existing.Allow
		addedDeny = req.Deny & ^existing.Deny
	}
	if allowed, msg := actorCtx.canManageRoleOverwrite(roleName, rolePosition, canManage, addedAllow, addedDeny); !allowed {
		http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
		return
	}

	if allowClean == 0 && req.Deny == 0 {
		h.db.Pool.Exec(r.Context(), "DELETE FROM channel_permission_overwrites WHERE channel_id = $1 AND role_id = $2", channelID, roleID)
	} else {
		query := `
			INSERT INTO channel_permission_overwrites (channel_id, role_id, allow, deny)
			VALUES ($1, $2, $3, $4)
			ON CONFLICT (channel_id, role_id)
			DO UPDATE SET allow = EXCLUDED.allow, deny = EXCLUDED.deny
		`
		_, err = h.db.Pool.Exec(r.Context(), query, channelID, roleID, allowClean, req.Deny)
		if err != nil {
			http.Error(w, `{"error":"failed to update permission overwrite"}`, http.StatusInternalServerError)
			return
		}
	}

	// Fetch updated channel
	var channel models.Channel
	h.db.Pool.QueryRow(r.Context(), "SELECT id, guild_id, name, type, category_id, topic, position, is_private, COALESCE(slowmode_seconds, 0), created_at FROM channels WHERE id = $1", channelID).Scan(
		&channel.ID, &channel.GuildID, &channel.Name, &channel.Type, &channel.CategoryID, &channel.Topic, &channel.Position, &channel.IsPrivate, &channel.SlowmodeSeconds, &channel.CreatedAt,
	)

	// Fetch overwrites
	owRows, _ := h.db.Pool.Query(r.Context(), "SELECT channel_id, role_id, allow, deny FROM channel_permission_overwrites WHERE channel_id = $1", channelID)
	if owRows != nil {
		for owRows.Next() {
			var ow models.ChannelPermissionOverwrite
			if owRows.Scan(&ow.ChannelID, &ow.RoleID, &ow.Allow, &ow.Deny) == nil {
				channel.PermissionOverwrites = append(channel.PermissionOverwrites, ow)
			}
		}
		owRows.Close()
	}

	broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channel.ID, channel.IsPrivate, models.WSEvent{
		Type: models.EventChannelUpdate,
		Data: channel,
	})

	if h.debouncer != nil {
		h.debouncer.Trigger(channel.ID)
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(channel)
}

func (h *ChannelHandler) DeletePermissionOverwrite(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	channelIDStr := chi.URLParam(r, "id")
	channelID, err := uuid.Parse(channelIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
		return
	}

	roleIDStr := chi.URLParam(r, "roleID")
	roleID, err := uuid.Parse(roleIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid role id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id FROM channels WHERE id = $1", channelID).Scan(&guildID)
	if err != nil {
		http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
		return
	}

	var roleName string
	var rolePosition int
	err = h.db.Pool.QueryRow(r.Context(), "SELECT name, position FROM guild_roles WHERE id = $1 AND guild_id = $2", roleID, guildID).Scan(&roleName, &rolePosition)
	if err != nil {
		http.Error(w, `{"error":"role not found in guild"}`, http.StatusBadRequest)
		return
	}

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, userID)
	if err != nil {
		http.Error(w, `{"error":"actor not found in guild"}`, http.StatusForbidden)
		return
	}

	canManage, _ := canUserManageChannel(r.Context(), h.db, guildID, channelID, userID)

	var existing roleOverwrite
	_ = h.db.Pool.QueryRow(r.Context(), "SELECT allow, deny FROM channel_permission_overwrites WHERE channel_id = $1 AND role_id = $2", channelID, roleID).Scan(&existing.Allow, &existing.Deny)

	if allowed, msg := actorCtx.canManageRoleOverwrite(roleName, rolePosition, canManage, 0, existing.Deny); !allowed {
		http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
		return
	}

	h.db.Pool.Exec(r.Context(), "DELETE FROM channel_permission_overwrites WHERE channel_id = $1 AND role_id = $2", channelID, roleID)

	// Fetch updated channel
	var channel models.Channel
	h.db.Pool.QueryRow(r.Context(), "SELECT id, guild_id, name, type, category_id, topic, position, is_private, COALESCE(slowmode_seconds, 0), created_at FROM channels WHERE id = $1", channelID).Scan(
		&channel.ID, &channel.GuildID, &channel.Name, &channel.Type, &channel.CategoryID, &channel.Topic, &channel.Position, &channel.IsPrivate, &channel.SlowmodeSeconds, &channel.CreatedAt,
	)

	// Fetch overwrites
	owRows, _ := h.db.Pool.Query(r.Context(), "SELECT channel_id, role_id, allow, deny FROM channel_permission_overwrites WHERE channel_id = $1", channelID)
	if owRows != nil {
		for owRows.Next() {
			var ow models.ChannelPermissionOverwrite
			if owRows.Scan(&ow.ChannelID, &ow.RoleID, &ow.Allow, &ow.Deny) == nil {
				channel.PermissionOverwrites = append(channel.PermissionOverwrites, ow)
			}
		}
		owRows.Close()
	}

	broadcastChannelEvent(r.Context(), h.db, h.hub, guildID, channel.ID, channel.IsPrivate, models.WSEvent{
		Type: models.EventChannelUpdate,
		Data: channel,
	})

	if h.debouncer != nil {
		h.debouncer.Trigger(channel.ID)
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(channel)
}
