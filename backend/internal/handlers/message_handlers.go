package handlers

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"strconv"
	"time"

	"github.com/go-chi/chi/v5"
	"github.com/google/uuid"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/zerovc/zerovc/backend/internal/audit"
	"github.com/zerovc/zerovc/backend/internal/auth"
	"github.com/zerovc/zerovc/backend/internal/database"
	"github.com/zerovc/zerovc/backend/internal/gateway"
	"github.com/zerovc/zerovc/backend/internal/models"
)

type MessageHandler struct {
	db  *database.DB
	hub *gateway.Hub
}

func NewMessageHandler(db *database.DB, hub *gateway.Hub) *MessageHandler {
	return &MessageHandler{
		db:  db,
		hub: hub,
	}
}

func (h *MessageHandler) broadcastChannelEvent(ctx context.Context, guildID, channelID uuid.UUID, isPrivate bool, event models.WSEvent) {
	if !channelHasViewRestrictions(ctx, h.db, guildID, channelID, isPrivate) {
		h.hub.BroadcastToGuild(guildID, event)
		return
	}

	allowedUserIDs, err := GetPrivateChannelAllowedUserIDs(ctx, h.db, guildID, channelID)
	if err == nil && len(allowedUserIDs) > 0 {
		h.hub.BroadcastToUsers(allowedUserIDs, event)
	}
}

type SendMessageRequest struct {
	ID             *uuid.UUID          `json:"id,omitempty"`
	Content        string              `json:"content"`
	Attachments    []models.Attachment `json:"attachments"`
	ReplyToID      *uuid.UUID          `json:"reply_to_id,omitempty"`
	IsTTS          bool                `json:"is_tts,omitempty"`
	Encrypted      *bool               `json:"encrypted,omitempty"`
	E2EECiphertext *string             `json:"e2ee_ciphertext,omitempty"`
	E2EEMeta       json.RawMessage     `json:"e2ee_meta,omitempty"`
}

type UpdateMessageRequest struct {
	Content string `json:"content"`
}

type ReactionRequest struct {
	Emoji          string  `json:"emoji"`
	Encrypted      *bool   `json:"encrypted,omitempty"`
	E2EECiphertext *string `json:"e2ee_ciphertext,omitempty"`
}

func (h *MessageHandler) Send(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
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

	var req SendMessageRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request payload"}`, http.StatusBadRequest)
		return
	}

	// 1. Verify channel & membership, plus load E2EE & slowmode state
	var guildID uuid.UUID
	var isPrivate bool
	var e2eeEnabled bool
	var rotationEpoch int
	var slowmodeSeconds int
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, is_private, COALESCE(e2ee_enabled, false), COALESCE(rotation_epoch, 1), COALESCE(slowmode_seconds, 0) FROM channels WHERE id = $1", channelID).Scan(&guildID, &isPrivate, &e2eeEnabled, &rotationEpoch, &slowmodeSeconds)
	if err != nil {
		http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
		return
	}

	isEncrypted := req.Encrypted != nil && *req.Encrypted

	// Plaintext Gating State Machine:
	if e2eeEnabled {
		if !isEncrypted || req.E2EECiphertext == nil || *req.E2EECiphertext == "" {
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusConflict)
			w.Write([]byte(`{"error":"e2ee_required"}`))
			return
		}
	} else {
		if isEncrypted || (req.E2EECiphertext != nil && *req.E2EECiphertext != "") {
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusConflict)
			w.Write([]byte(`{"error":"e2ee_not_enabled"}`))
			return
		}
	}

	if !isEncrypted {
		if len(req.Content) == 0 && len(req.Attachments) == 0 {
			http.Error(w, `{"error":"message content or attachment is required"}`, http.StatusBadRequest)
			return
		}
		if len(req.Content) > 2000 {
			http.Error(w, `{"error":"O limite de tamanho de mensagem é 2.000 caracteres"}`, http.StatusBadRequest)
			return
		}
	} else {
		if req.E2EECiphertext == nil || *req.E2EECiphertext == "" {
			http.Error(w, `{"error":"ciphertext and metadata required for encrypted message"}`, http.StatusBadRequest)
			return
		}
	}

	var mutedUntil *time.Time
	checkQuery := `SELECT muted_until FROM guild_members WHERE guild_id = $1 AND user_id = $2`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&mutedUntil); err != nil {
		http.Error(w, `{"error":"forbidden: you must be a member of this server to post messages"}`, http.StatusForbidden)
		return
	}
	if mutedUntil != nil && mutedUntil.After(time.Now().UTC()) {
		http.Error(w, `{"error":"forbidden: você foi silenciado pela moderação deste servidor"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: você não tem acesso a este canal"}`, http.StatusForbidden)
		return
	}

	canSendMsg, err := canUserSendMessages(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canSendMsg {
		http.Error(w, `{"error":"forbidden: você não tem permissão para enviar mensagens neste canal"}`, http.StatusForbidden)
		return
	}

	if slowmodeSeconds > 0 {
		isImmune, _ := canUserManageMessages(r.Context(), h.db, guildID, channelID, userID)
		if !isImmune {
			var lastCreatedAt time.Time
			if err := h.db.Pool.QueryRow(
				r.Context(),
				"SELECT created_at FROM messages WHERE channel_id = $1 AND author_id = $2 ORDER BY created_at DESC LIMIT 1",
				channelID, userID,
			).Scan(&lastCreatedAt); err == nil {
				slowmodeDur := time.Duration(slowmodeSeconds) * time.Second
				elapsed := time.Since(lastCreatedAt)
				if elapsed < slowmodeDur {
					remaining := int((slowmodeDur - elapsed + time.Second - 1) / time.Second)
					if remaining < 1 {
						remaining = 1
					}
					w.Header().Set("Content-Type", "application/json")
					w.WriteHeader(http.StatusTooManyRequests)
					_ = json.NewEncoder(w).Encode(map[string]any{
						"error":       "Modo lento ativo. Aguarde antes de enviar outra mensagem.",
						"retry_after": remaining,
					})
					return
				}
			}
		}
	}

	if len(req.Attachments) > 0 {
		if len(req.Attachments) > 10 {
			http.Error(w, `{"error":"O limite máximo é de 10 anexos por mensagem"}`, http.StatusBadRequest)
			return
		}
		canAttach, err := canUserAttachFiles(r.Context(), h.db, guildID, channelID, userID)
		if err != nil || !canAttach {
			http.Error(w, `{"error":"forbidden: você não tem permissão para anexar arquivos neste canal"}`, http.StatusForbidden)
			return
		}
	}

	if req.ReplyToID != nil && *req.ReplyToID != uuid.Nil {
		var replyExists bool
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM messages WHERE id = $1 AND channel_id = $2)", *req.ReplyToID, channelID).Scan(&replyExists)
		if !replyExists {
			http.Error(w, `{"error":"mensagem respondida não encontrada neste canal"}`, http.StatusBadRequest)
			return
		}
	}

	// Check TTS permission if requested (requires PermSendTTS, Admin, or Owner with channel overwrite check)
	if req.IsTTS {
		canSend, err := canUserSendTTS(r.Context(), h.db, guildID, channelID, userID)
		if err != nil {
			http.Error(w, `{"error":"failed to check permissions"}`, http.StatusInternalServerError)
			return
		}
		if !canSend {
			http.Error(w, `{"error":"forbidden: você precisa da permissão \"Permitir TTS\" no seu cargo ou neste canal para enviar mensagens de TTS"}`, http.StatusForbidden)
			return
		}
	}

	// 2. Fetch author details
	var author models.UserPublic
	err = h.db.Pool.QueryRow(r.Context(), "SELECT id, username, display_name, avatar_url, banner_url, bio, status, custom_status FROM users WHERE id = $1", userID).Scan(
		&author.ID, &author.Username, &author.DisplayName, &author.AvatarURL, &author.BannerURL, &author.Bio, &author.Status, &author.CustomStatus,
	)
	if err != nil {
		http.Error(w, `{"error":"author not found"}`, http.StatusNotFound)
		return
	}

	// Idempotency Contract Check
	if req.ID != nil && *req.ID != uuid.Nil {
		var existing models.Message
		var existAttach, existEmbeds []byte
		checkQuery := `
			SELECT id, channel_id, author_id, content, attachments, embeds, reply_to_id, is_pinned, is_edited, is_tts, edited_at, COALESCE(encrypted, false), e2ee_ciphertext, e2ee_meta, created_at, updated_at
			FROM messages
			WHERE channel_id = $1 AND id = $2
		`
		rowErr := h.db.Pool.QueryRow(r.Context(), checkQuery, channelID, *req.ID).Scan(
			&existing.ID, &existing.ChannelID, &existing.AuthorID, &existing.Content, &existAttach, &existEmbeds, &existing.ReplyToID, &existing.IsPinned, &existing.IsEdited, &existing.IsTTS, &existing.EditedAt, &existing.Encrypted, &existing.E2EECiphertext, &existing.E2EEMeta, &existing.CreatedAt, &existing.UpdatedAt,
		)
		if rowErr == nil {
			if existing.AuthorID != userID {
				w.Header().Set("Content-Type", "application/json")
				w.WriteHeader(http.StatusConflict)
				w.Write([]byte(`{"error":"idempotency_conflict"}`))
				return
			}
			payloadMatches := false
			if isEncrypted {
				if existing.Encrypted && existing.E2EECiphertext != nil && req.E2EECiphertext != nil && *existing.E2EECiphertext == *req.E2EECiphertext {
					payloadMatches = true
				}
			} else {
				if !existing.Encrypted && existing.Content == req.Content {
					payloadMatches = true
				}
			}
			if !payloadMatches {
				w.Header().Set("Content-Type", "application/json")
				w.WriteHeader(http.StatusConflict)
				w.Write([]byte(`{"error":"idempotency_conflict"}`))
				return
			}
			existing.GuildID = &guildID
			existing.Author = author
			if len(existAttach) > 0 {
				_ = json.Unmarshal(existAttach, &existing.Attachments)
			}
			if existing.Attachments == nil {
				existing.Attachments = make([]models.Attachment, 0)
			}
			existing.Reactions = make([]models.MessageReaction, 0)
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusOK)
			json.NewEncoder(w).Encode(existing)
			return
		}
	}

	contentToStore := req.Content
	if isEncrypted {
		contentToStore = ""
	}

	// 3. Insert message
	attachmentsJSON, _ := json.Marshal(req.Attachments)
	messageID := uuid.New()
	if req.ID != nil && *req.ID != uuid.Nil {
		messageID = *req.ID
	}

	var msg models.Message
	query := `
		INSERT INTO messages (id, channel_id, author_id, content, attachments, reply_to_id, is_tts, encrypted, e2ee_ciphertext, e2ee_meta)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
		RETURNING id, channel_id, author_id, content, reply_to_id, is_pinned, is_edited, is_tts, edited_at, COALESCE(encrypted, false), e2ee_ciphertext, e2ee_meta, created_at, updated_at
	`
	err = h.db.Pool.QueryRow(r.Context(), query, messageID, channelID, userID, contentToStore, attachmentsJSON, req.ReplyToID, req.IsTTS, isEncrypted, req.E2EECiphertext, req.E2EEMeta).Scan(
		&msg.ID, &msg.ChannelID, &msg.AuthorID, &msg.Content, &msg.ReplyToID, &msg.IsPinned, &msg.IsEdited, &msg.IsTTS, &msg.EditedAt, &msg.Encrypted, &msg.E2EECiphertext, &msg.E2EEMeta, &msg.CreatedAt, &msg.UpdatedAt,
	)
	if err != nil {
		var pgErr *pgconn.PgError
		if errors.As(err, &pgErr) && pgErr.Code == "23505" {
			var existing models.Message
			var existAttach, existEmbeds []byte
			checkQuery := `
				SELECT id, channel_id, author_id, content, attachments, embeds, reply_to_id, is_pinned, is_edited, is_tts, edited_at, COALESCE(encrypted, false), e2ee_ciphertext, e2ee_meta, created_at, updated_at
				FROM messages
				WHERE channel_id = $1 AND id = $2
			`
			if qErr := h.db.Pool.QueryRow(r.Context(), checkQuery, channelID, messageID).Scan(
				&existing.ID, &existing.ChannelID, &existing.AuthorID, &existing.Content, &existAttach, &existEmbeds, &existing.ReplyToID, &existing.IsPinned, &existing.IsEdited, &existing.IsTTS, &existing.EditedAt, &existing.Encrypted, &existing.E2EECiphertext, &existing.E2EEMeta, &existing.CreatedAt, &existing.UpdatedAt,
			); qErr == nil {
				if existing.AuthorID != userID {
					w.Header().Set("Content-Type", "application/json")
					w.WriteHeader(http.StatusConflict)
					w.Write([]byte(`{"error":"idempotency_conflict"}`))
					return
				}
				payloadMatches := false
				if isEncrypted {
					if existing.Encrypted && existing.E2EECiphertext != nil && req.E2EECiphertext != nil && *existing.E2EECiphertext == *req.E2EECiphertext {
						payloadMatches = true
					}
				} else {
					if !existing.Encrypted && existing.Content == req.Content {
						payloadMatches = true
					}
				}
				if !payloadMatches {
					w.Header().Set("Content-Type", "application/json")
					w.WriteHeader(http.StatusConflict)
					w.Write([]byte(`{"error":"idempotency_conflict"}`))
					return
				}
				existing.GuildID = &guildID
				existing.Author = author
				if len(existAttach) > 0 {
					_ = json.Unmarshal(existAttach, &existing.Attachments)
				}
				if existing.Attachments == nil {
					existing.Attachments = make([]models.Attachment, 0)
				}
				existing.Reactions = make([]models.MessageReaction, 0)
				w.Header().Set("Content-Type", "application/json")
				w.WriteHeader(http.StatusOK)
				json.NewEncoder(w).Encode(existing)
				return
			}
		}
		http.Error(w, `{"error":"failed to save message"}`, http.StatusInternalServerError)
		return
	}
	msg.GuildID = &guildID
	msg.Author = author
	msg.Attachments = req.Attachments
	msg.Reactions = make([]models.MessageReaction, 0)

	// Fetch reply preview if exists
	if msg.ReplyToID != nil {
		var replyID uuid.UUID
		var replyAuthor models.UserPublic
		var replyContent string
		err := h.db.Pool.QueryRow(r.Context(), `
			SELECT m.id, m.content, u.id, u.username, u.display_name, u.avatar_url
			FROM messages m
			JOIN users u ON u.id = m.author_id
			WHERE m.id = $1 AND m.channel_id = $2
		`, *msg.ReplyToID, channelID).Scan(&replyID, &replyContent, &replyAuthor.ID, &replyAuthor.Username, &replyAuthor.DisplayName, &replyAuthor.AvatarURL)
		if err == nil {
			msg.ReplyTo = &models.MessageReplyInfo{
				ID:      *msg.ReplyToID,
				Author:  replyAuthor,
				Content: replyContent,
			}
		}
	}

	// 4. Broadcast via WebSocket (scoped to private channel members if private)
	h.broadcastChannelEvent(r.Context(), guildID, channelID, isPrivate, models.WSEvent{
		Type: models.EventMessageCreate,
		Data: msg,
	})

	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusCreated)
	json.NewEncoder(w).Encode(msg)
}

func (h *MessageHandler) Update(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var req UpdateMessageRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || len(req.Content) == 0 {
		http.Error(w, `{"error":"content is required"}`, http.StatusBadRequest)
		return
	}

	if len(req.Content) > 2000 {
		http.Error(w, `{"error":"O limite de tamanho de mensagem é 2.000 caracteres"}`, http.StatusBadRequest)
		return
	}

	// Check author & E2EE status
	var channelID, guildID uuid.UUID
	var isPrivate bool
	var isEncrypted, e2eeEnabled bool
	checkQuery := `
		SELECT m.channel_id, c.guild_id, c.is_private, COALESCE(m.encrypted, false), COALESCE(c.e2ee_enabled, false)
		FROM messages m
		JOIN channels c ON c.id = m.channel_id
		WHERE m.id = $1 AND (m.author_id = $2 OR m.invoker_id = $2)
	`
	err = h.db.Pool.QueryRow(r.Context(), checkQuery, messageID, userID).Scan(&channelID, &guildID, &isPrivate, &isEncrypted, &e2eeEnabled)
	if err != nil {
		http.Error(w, `{"error":"message not found or you are not the author"}`, http.StatusForbidden)
		return
	}
	if isEncrypted || e2eeEnabled {
		http.Error(w, `{"error":"mensagens criptografadas de ponta a ponta não podem ser editadas em texto puro"}`, http.StatusBadRequest)
		return
	}

	if urlChanStr := chi.URLParam(r, "channelID"); urlChanStr != "" {
		if parsedChanID, parseErr := uuid.Parse(urlChanStr); parseErr == nil {
			if parsedChanID != channelID {
				http.Error(w, `{"error":"channel id mismatch"}`, http.StatusBadRequest)
				return
			}
		}
	}

	var isMember bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)", guildID, userID).Scan(&isMember)
	if err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you are not a member of this server"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: você não tem acesso a este canal"}`, http.StatusForbidden)
		return
	}

	now := time.Now().UTC()
	query := `
		UPDATE messages
		SET content = $1, is_edited = true, edited_at = $2, updated_at = $2
		WHERE id = $3
	`
	_, err = h.db.Pool.Exec(r.Context(), query, req.Content, now, messageID)
	if err != nil {
		http.Error(w, `{"error":"failed to update message"}`, http.StatusInternalServerError)
		return
	}

	// Broadcast update event
	h.broadcastChannelEvent(r.Context(), guildID, channelID, isPrivate, models.WSEvent{
		Type: models.EventMessageUpdate,
		Data: map[string]any{
			"id":         messageID,
			"channel_id": channelID,
			"content":    req.Content,
			"is_edited":  true,
			"edited_at":  now,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{
		"id":         messageID,
		"channel_id": channelID,
		"content":    req.Content,
		"is_edited":  true,
		"edited_at":  now,
	})
}

func (h *MessageHandler) Delete(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var authorID, guildID, channelID uuid.UUID
	var invokerID *uuid.UUID
	var ownerID uuid.UUID
	var isPrivate bool
	query := `
		SELECT m.author_id, m.invoker_id, m.channel_id, c.guild_id, g.owner_id, c.is_private
		FROM messages m
		INNER JOIN channels c ON c.id = m.channel_id
		INNER JOIN guilds g ON g.id = c.guild_id
		WHERE m.id = $1
	`
	err = h.db.Pool.QueryRow(r.Context(), query, messageID).Scan(&authorID, &invokerID, &channelID, &guildID, &ownerID, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	isInvoker := invokerID != nil && *invokerID == userID
	if authorID != userID && !isInvoker {
		canManage, err := canUserManageMessages(r.Context(), h.db, guildID, channelID, userID)
		if err != nil || !canManage {
			http.Error(w, `{"error":"forbidden: you do not have permission to delete this message"}`, http.StatusForbidden)
			return
		}
	} else {
		var isMember bool
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)", guildID, userID).Scan(&isMember)
		if !isMember {
			http.Error(w, `{"error":"forbidden: você não é membro deste servidor"}`, http.StatusForbidden)
			return
		}
	}

	_, err = h.db.Pool.Exec(r.Context(), "DELETE FROM messages WHERE id = $1", messageID)
	if err != nil {
		http.Error(w, `{"error":"failed to delete message"}`, http.StatusInternalServerError)
		return
	}

	// Broadcast delete event
	h.broadcastChannelEvent(r.Context(), guildID, channelID, isPrivate, models.WSEvent{
		Type: models.EventMessageDelete,
		Data: map[string]any{
			"id":         messageID,
			"channel_id": channelID,
		},
	})

	if authorID != userID {
		audit.Log(r.Context(), h.db, h.hub, guildID, userID, "MESSAGE_DELETE_MODERATION", &authorID, map[string]any{
			"channel_id": channelID,
			"message_id": messageID,
		})
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "id": messageID})
}

func (h *MessageHandler) List(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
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

	var guildID uuid.UUID
	var isPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, is_private FROM channels WHERE id = $1", channelID).Scan(&guildID, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
		return
	}

	var isMember bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you must be a member of this server to view messages"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: you do not have access to this channel"}`, http.StatusForbidden)
		return
	}

	limit := 50
	if l := r.URL.Query().Get("limit"); l != "" {
		if parsed, err := strconv.Atoi(l); err == nil && parsed > 0 && parsed <= 50 {
			limit = parsed
		}
	}

	var beforeTime *time.Time
	if b := r.URL.Query().Get("before"); b != "" {
		if t, err := time.Parse(time.RFC3339Nano, b); err == nil {
			beforeTime = &t
		} else if t, err := time.Parse(time.RFC3339, b); err == nil {
			beforeTime = &t
		} else if beforeUUID, err := uuid.Parse(b); err == nil {
			var t time.Time
			if h.db.Pool.QueryRow(r.Context(), "SELECT created_at FROM messages WHERE id = $1", beforeUUID).Scan(&t) == nil {
				beforeTime = &t
			}
		}
	}

	query := `
		SELECT m.id, m.channel_id, m.author_id, m.content, m.attachments, m.embeds, m.invoker_id, m.reply_to_id, m.is_pinned, m.is_edited, m.is_tts, m.edited_at, COALESCE(m.encrypted, false), m.e2ee_ciphertext, m.e2ee_meta, m.created_at, m.updated_at,
		       u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status,
		       rm.id, rm.content, ru.id, ru.username, ru.display_name, ru.avatar_url,
		       iu.id, iu.username, iu.display_name, iu.avatar_url
		FROM messages m
		INNER JOIN users u ON u.id = m.author_id
		LEFT JOIN messages rm ON rm.id = m.reply_to_id AND rm.channel_id = m.channel_id
		LEFT JOIN users ru ON ru.id = rm.author_id
		LEFT JOIN users iu ON iu.id = m.invoker_id
		WHERE m.channel_id = $1 AND ($3::timestamptz IS NULL OR m.created_at < $3)
		ORDER BY m.created_at DESC
		LIMIT $2
	`

	rows, err := h.db.Pool.Query(r.Context(), query, channelID, limit, beforeTime)
	if err != nil {
		http.Error(w, `{"error":"failed to query messages"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	messages := make([]models.Message, 0)
	msgIDs := make([]uuid.UUID, 0)

	for rows.Next() {
		var m models.Message
		var attachmentsJSON []byte
		var embedsJSON []byte
		var author models.UserPublic
		var rID, ruID *uuid.UUID
		var rContent, ruUsername, ruDisplayName, ruAvatar *string
		var invID *uuid.UUID
		var invUsername, invDisplayName, invAvatar *string

		if err := rows.Scan(
			&m.ID, &m.ChannelID, &m.AuthorID, &m.Content, &attachmentsJSON, &embedsJSON, &m.InvokerID, &m.ReplyToID, &m.IsPinned, &m.IsEdited, &m.IsTTS, &m.EditedAt, &m.Encrypted, &m.E2EECiphertext, &m.E2EEMeta, &m.CreatedAt, &m.UpdatedAt,
			&author.Username, &author.DisplayName, &author.AvatarURL, &author.BannerURL, &author.Bio, &author.Status, &author.CustomStatus,
			&rID, &rContent, &ruID, &ruUsername, &ruDisplayName, &ruAvatar,
			&invID, &invUsername, &invDisplayName, &invAvatar,
		); err != nil {
			continue
		}
		author.ID = m.AuthorID
		m.Author = author
		json.Unmarshal(attachmentsJSON, &m.Attachments)
		if len(embedsJSON) > 0 {
			json.Unmarshal(embedsJSON, &m.Embeds)
		}
		if m.Embeds == nil {
			m.Embeds = make([]models.MessageEmbed, 0)
		}
		if invID != nil {
			var dName, aUrl, uName string
			if invDisplayName != nil {
				dName = *invDisplayName
			}
			if invAvatar != nil {
				aUrl = *invAvatar
			}
			if invUsername != nil {
				uName = *invUsername
			}
			m.Invoker = &models.UserPublic{
				ID:          *invID,
				Username:    uName,
				DisplayName: dName,
				AvatarURL:   aUrl,
			}
		}

		if rID != nil && ruID != nil {
			var dName, aUrl string
			if ruDisplayName != nil {
				dName = *ruDisplayName
			}
			if ruAvatar != nil {
				aUrl = *ruAvatar
			}
			var uName string
			if ruUsername != nil {
				uName = *ruUsername
			}
			var cnt string
			if rContent != nil {
				cnt = *rContent
			}
			m.ReplyTo = &models.MessageReplyInfo{
				ID: *rID,
				Author: models.UserPublic{
					ID:          *ruID,
					Username:    uName,
					DisplayName: dName,
					AvatarURL:   aUrl,
				},
				Content: cnt,
			}
		}

		m.Reactions = make([]models.MessageReaction, 0)
		messages = append(messages, m)
		msgIDs = append(msgIDs, m.ID)
	}

	// Fetch reactions for messages
	if len(msgIDs) > 0 {
		reactionsQuery := `
			SELECT message_id, emoji, user_id
			FROM message_reactions
			WHERE message_id = ANY($1)
		`
		rxRows, err := h.db.Pool.Query(r.Context(), reactionsQuery, msgIDs)
		if err == nil {
			defer rxRows.Close()
			rxMap := make(map[uuid.UUID]map[string][]uuid.UUID)
			for rxRows.Next() {
				var mID, uID uuid.UUID
				var emoji string
				if err := rxRows.Scan(&mID, &emoji, &uID); err == nil {
					if rxMap[mID] == nil {
						rxMap[mID] = make(map[string][]uuid.UUID)
					}
					rxMap[mID][emoji] = append(rxMap[mID][emoji], uID)
				}
			}

			for i := range messages {
				if emojis, ok := rxMap[messages[i].ID]; ok {
					for em, uids := range emojis {
						messages[i].Reactions = append(messages[i].Reactions, models.MessageReaction{
							Emoji:   em,
							Count:   len(uids),
							UserIDs: uids,
						})
					}
				}
			}
		}
	}

	// Chronological order
	for i, j := 0, len(messages)-1; i < j; i, j = i+1, j-1 {
		messages[i], messages[j] = messages[j], messages[i]
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(messages)
}

func (h *MessageHandler) AddReaction(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var req ReactionRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request"}`, http.StatusBadRequest)
		return
	}
	if len(req.Emoji) == 0 && (req.E2EECiphertext == nil || *req.E2EECiphertext == "") {
		http.Error(w, `{"error":"emoji or e2ee_ciphertext is required"}`, http.StatusBadRequest)
		return
	}
	if len(req.Emoji) > 128 {
		http.Error(w, `{"error":"o emoji especificado excede o tamanho máximo de 128 caracteres"}`, http.StatusBadRequest)
		return
	}

	var channelID, guildID uuid.UUID
	var isPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT m.channel_id, c.guild_id, c.is_private
		FROM messages m
		JOIN channels c ON c.id = m.channel_id
		WHERE m.id = $1
	`, messageID).Scan(&channelID, &guildID, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	var isMember bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you must be a member of this server to react"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: você não tem acesso a este canal"}`, http.StatusForbidden)
		return
	}

	_, err = h.db.Pool.Exec(r.Context(), `
		INSERT INTO message_reactions (message_id, user_id, emoji, e2ee_ciphertext)
		VALUES ($1, $2, $3, $4)
		ON CONFLICT DO NOTHING
	`, messageID, userID, req.Emoji, req.E2EECiphertext)
	if err != nil {
		http.Error(w, `{"error":"failed to add reaction"}`, http.StatusInternalServerError)
		return
	}

	h.broadcastChannelEvent(r.Context(), guildID, channelID, isPrivate, models.WSEvent{
		Type: models.EventMessageReactionAdd,
		Data: map[string]any{
			"message_id": messageID,
			"channel_id": channelID,
			"user_id":    userID,
			"emoji":      req.Emoji,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "emoji": req.Emoji})
}

func (h *MessageHandler) RemoveReaction(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	emoji := chi.URLParam(r, "emoji")
	if err != nil || emoji == "" {
		http.Error(w, `{"error":"invalid message id or emoji"}`, http.StatusBadRequest)
		return
	}
	if len(emoji) > 128 {
		http.Error(w, `{"error":"emoji inválido"}`, http.StatusBadRequest)
		return
	}

	var channelID, guildID uuid.UUID
	var isPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT m.channel_id, c.guild_id, c.is_private
		FROM messages m
		JOIN channels c ON c.id = m.channel_id
		WHERE m.id = $1
	`, messageID).Scan(&channelID, &guildID, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	var isMember bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you must be a member of this server to react"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: você não tem acesso a este canal"}`, http.StatusForbidden)
		return
	}

	_, err = h.db.Pool.Exec(r.Context(), `
		DELETE FROM message_reactions
		WHERE message_id = $1 AND user_id = $2 AND emoji = $3
	`, messageID, userID, emoji)
	if err != nil {
		http.Error(w, `{"error":"failed to remove reaction"}`, http.StatusInternalServerError)
		return
	}

	h.broadcastChannelEvent(r.Context(), guildID, channelID, isPrivate, models.WSEvent{
		Type: models.EventMessageReactionRemove,
		Data: map[string]any{
			"message_id": messageID,
			"channel_id": channelID,
			"user_id":    userID,
			"emoji":      emoji,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

func (h *MessageHandler) TogglePin(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var channelID, guildID uuid.UUID
	var isPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT m.channel_id, c.guild_id, c.is_private
		FROM messages m
		JOIN channels c ON c.id = m.channel_id
		WHERE m.id = $1
	`, messageID).Scan(&channelID, &guildID, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	var isMember bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you must be a member of this server to pin messages"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: você não tem acesso a este canal"}`, http.StatusForbidden)
		return
	}

	canManage, err := canUserManageMessages(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canManage {
		http.Error(w, `{"error":"forbidden: você não tem permissão para fixar mensagens neste canal"}`, http.StatusForbidden)
		return
	}

	var isCurrentlyPinned bool
	_ = h.db.Pool.QueryRow(r.Context(), "SELECT is_pinned FROM messages WHERE id = $1", messageID).Scan(&isCurrentlyPinned)
	if !isCurrentlyPinned {
		var pinnedCount int
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT COUNT(*) FROM messages WHERE channel_id = $1 AND is_pinned = true", channelID).Scan(&pinnedCount)
		if pinnedCount >= 50 {
			http.Error(w, `{"error":"O limite de 50 mensagens fixadas por canal foi atingido"}`, http.StatusBadRequest)
			return
		}
	}

	var isPinned bool
	err = h.db.Pool.QueryRow(r.Context(), `
		UPDATE messages
		SET is_pinned = NOT is_pinned
		WHERE id = $1
		RETURNING is_pinned
	`, messageID).Scan(&isPinned)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	eventType := models.EventMessagePin
	if !isPinned {
		eventType = models.EventMessageUnpin
	}

	h.broadcastChannelEvent(r.Context(), guildID, channelID, isPrivate, models.WSEvent{
		Type: eventType,
		Data: map[string]any{
			"message_id": messageID,
			"channel_id": channelID,
			"user_id":    userID,
			"is_pinned":  isPinned,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "is_pinned": isPinned})
}

func (h *MessageHandler) ListPinned(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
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

	var guildID uuid.UUID
	var isPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, is_private FROM channels WHERE id = $1", channelID).Scan(&guildID, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
		return
	}

	var isMember bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you must be a member of this server to view messages"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: você não tem acesso a este canal"}`, http.StatusForbidden)
		return
	}

	query := `
		SELECT m.id, m.channel_id, m.author_id, m.content, m.attachments, m.embeds, m.invoker_id, m.reply_to_id, m.is_pinned, m.is_edited, m.is_tts, m.edited_at, COALESCE(m.encrypted, false), m.e2ee_ciphertext, m.e2ee_meta, m.created_at, m.updated_at,
		       u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status,
		       rm.id, rm.content, ru.id, ru.username, ru.display_name, ru.avatar_url,
		       iu.id, iu.username, iu.display_name, iu.avatar_url
		FROM messages m
		INNER JOIN users u ON u.id = m.author_id
		LEFT JOIN messages rm ON rm.id = m.reply_to_id AND rm.channel_id = m.channel_id
		LEFT JOIN users ru ON ru.id = rm.author_id
		LEFT JOIN users iu ON iu.id = m.invoker_id
		WHERE m.channel_id = $1 AND m.is_pinned = true
		ORDER BY m.created_at DESC
		LIMIT 100
	`

	rows, err := h.db.Pool.Query(r.Context(), query, channelID)
	if err != nil {
		http.Error(w, `{"error":"failed to query pinned messages"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	messages := make([]models.Message, 0)
	msgIDs := make([]uuid.UUID, 0)

	for rows.Next() {
		var m models.Message
		var attachmentsJSON []byte
		var embedsJSON []byte
		var author models.UserPublic
		var rID, ruID *uuid.UUID
		var rContent, ruUsername, ruDisplayName, ruAvatar *string
		var invID *uuid.UUID
		var invUsername, invDisplayName, invAvatar *string

		if err := rows.Scan(
			&m.ID, &m.ChannelID, &m.AuthorID, &m.Content, &attachmentsJSON, &embedsJSON, &m.InvokerID, &m.ReplyToID, &m.IsPinned, &m.IsEdited, &m.IsTTS, &m.EditedAt, &m.Encrypted, &m.E2EECiphertext, &m.E2EEMeta, &m.CreatedAt, &m.UpdatedAt,
			&author.Username, &author.DisplayName, &author.AvatarURL, &author.BannerURL, &author.Bio, &author.Status, &author.CustomStatus,
			&rID, &rContent, &ruID, &ruUsername, &ruDisplayName, &ruAvatar,
			&invID, &invUsername, &invDisplayName, &invAvatar,
		); err != nil {
			continue
		}
		author.ID = m.AuthorID
		m.Author = author
		json.Unmarshal(attachmentsJSON, &m.Attachments)
		if len(embedsJSON) > 0 {
			json.Unmarshal(embedsJSON, &m.Embeds)
		}
		if m.Embeds == nil {
			m.Embeds = make([]models.MessageEmbed, 0)
		}
		if invID != nil {
			var dName, aUrl, uName string
			if invDisplayName != nil {
				dName = *invDisplayName
			}
			if invAvatar != nil {
				aUrl = *invAvatar
			}
			if invUsername != nil {
				uName = *invUsername
			}
			m.Invoker = &models.UserPublic{
				ID:          *invID,
				Username:    uName,
				DisplayName: dName,
				AvatarURL:   aUrl,
			}
		}

		if rID != nil && ruID != nil {
			var dName, aUrl string
			if ruDisplayName != nil {
				dName = *ruDisplayName
			}
			if ruAvatar != nil {
				aUrl = *ruAvatar
			}
			var uName string
			if ruUsername != nil {
				uName = *ruUsername
			}
			var cnt string
			if rContent != nil {
				cnt = *rContent
			}
			m.ReplyTo = &models.MessageReplyInfo{
				ID: *rID,
				Author: models.UserPublic{
					ID:          *ruID,
					Username:    uName,
					DisplayName: dName,
					AvatarURL:   aUrl,
				},
				Content: cnt,
			}
		}

		m.Reactions = make([]models.MessageReaction, 0)
		messages = append(messages, m)
		msgIDs = append(msgIDs, m.ID)
	}

	// Fetch reactions for messages
	if len(msgIDs) > 0 {
		reactionsQuery := `
			SELECT message_id, emoji, user_id
			FROM message_reactions
			WHERE message_id = ANY($1)
		`
		rxRows, err := h.db.Pool.Query(r.Context(), reactionsQuery, msgIDs)
		if err == nil {
			defer rxRows.Close()
			rxMap := make(map[uuid.UUID]map[string][]uuid.UUID)
			for rxRows.Next() {
				var mID, uID uuid.UUID
				var emoji string
				if err := rxRows.Scan(&mID, &emoji, &uID); err == nil {
					if rxMap[mID] == nil {
						rxMap[mID] = make(map[string][]uuid.UUID)
					}
					rxMap[mID][emoji] = append(rxMap[mID][emoji], uID)
				}
			}

			for i := range messages {
				if emojis, ok := rxMap[messages[i].ID]; ok {
					for em, uids := range emojis {
						messages[i].Reactions = append(messages[i].Reactions, models.MessageReaction{
							Emoji:   em,
							Count:   len(uids),
							UserIDs: uids,
						})
					}
				}
			}
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(messages)
}

func (h *MessageHandler) Search(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	queryTerm := r.URL.Query().Get("q")
	if len(queryTerm) < 2 {
		http.Error(w, `{"error":"termo de busca muito curto"}`, http.StatusBadRequest)
		return
	}

	guildIDStr := chi.URLParam(r, "guildID")
	channelIDStr := chi.URLParam(r, "channelID")

	var guildID uuid.UUID
	var channelID *uuid.UUID

	if channelIDStr != "" {
		cID, err := uuid.Parse(channelIDStr)
		if err != nil {
			http.Error(w, `{"error":"invalid channel id"}`, http.StatusBadRequest)
			return
		}
		channelID = &cID
		// Get guild ID from channel
		err = h.db.Pool.QueryRow(r.Context(), `SELECT guild_id FROM channels WHERE id = $1`, cID).Scan(&guildID)
		if err != nil {
			http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
			return
		}
	} else if guildIDStr != "" {
		gID, err := uuid.Parse(guildIDStr)
		if err != nil {
			http.Error(w, `{"error":"invalid guild id"}`, http.StatusBadRequest)
			return
		}
		guildID = gID
	} else {
		http.Error(w, `{"error":"guildID or channelID required"}`, http.StatusBadRequest)
		return
	}

	// Verify user is member of guild
	var isMember bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: não é membro do servidor"}`, http.StatusForbidden)
		return
	}

	query := `
		SELECT 
			m.id, m.channel_id, m.author_id, m.content, m.attachments, m.embeds, m.invoker_id, m.reply_to_id, m.is_pinned, m.is_edited, m.is_tts, m.edited_at, m.created_at,
			u.id, u.username, u.display_name, u.avatar_url, u.status,
			iu.id, iu.username, iu.display_name, iu.avatar_url
		FROM messages m
		INNER JOIN channels c ON c.id = m.channel_id
		INNER JOIN users u ON u.id = m.author_id
		LEFT JOIN users iu ON iu.id = m.invoker_id
		WHERE c.guild_id = $1
		  AND (
		    EXISTS (SELECT 1 FROM guilds g WHERE g.id = c.guild_id AND g.owner_id = $3)
		    OR EXISTS (
		        SELECT 1 FROM guild_roles gr
		        INNER JOIN guild_member_roles gmr ON gmr.role_id = gr.id
		        WHERE gmr.guild_id = $1 AND gmr.user_id = $3 AND (gr.permissions & 1) != 0
		    )
		    OR (
		        c.is_private = false AND NOT EXISTS (
		            SELECT 1 FROM channel_permission_overwrites cpo
		            WHERE cpo.channel_id = c.id AND (cpo.deny & 16384) != 0 AND (
		                cpo.role_id = (SELECT id FROM guild_roles WHERE guild_id = $1 AND name = '@everyone')
		                OR EXISTS (SELECT 1 FROM guild_member_roles gmr WHERE gmr.guild_id = $1 AND gmr.user_id = $3 AND gmr.role_id = cpo.role_id)
		            )
		        )
		    )
		    OR EXISTS (
		      SELECT 1 FROM channel_role_access cra
		      INNER JOIN guild_member_roles gmr ON gmr.role_id = cra.role_id
		      WHERE cra.channel_id = c.id AND gmr.guild_id = c.guild_id AND gmr.user_id = $3
		    )
		  )
		  AND (m.encrypted IS FALSE OR m.encrypted IS NULL)
		  AND (m.search_vector @@ plainto_tsquery('portuguese', $2))
	`
	args := []any{guildID, queryTerm, userID}

	if channelID != nil {
		query += ` AND m.channel_id = $4`
		args = append(args, *channelID)
	}

	query += ` ORDER BY m.created_at DESC LIMIT 50`

	rows, err := h.db.Pool.Query(r.Context(), query, args...)
	if err != nil {
		http.Error(w, `{"error":"failed to execute search"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	results := make([]models.Message, 0)
	for rows.Next() {
		var m models.Message
		var author models.UserPublic
		var attachmentsJSON, embedsJSON []byte
		var invokerID, invokerUserID *uuid.UUID
		var invokerUsername, invokerDisplayName, invokerAvatarURL *string

		err := rows.Scan(
			&m.ID, &m.ChannelID, &m.AuthorID, &m.Content, &attachmentsJSON, &embedsJSON, &invokerID, &m.ReplyToID, &m.IsPinned, &m.IsEdited, &m.IsTTS, &m.EditedAt, &m.CreatedAt,
			&author.ID, &author.Username, &author.DisplayName, &author.AvatarURL, &author.Status,
			&invokerUserID, &invokerUsername, &invokerDisplayName, &invokerAvatarURL,
		)
		if err == nil {
			m.Author = author
			m.InvokerID = invokerID
			if invokerUserID != nil && invokerUsername != nil {
				var dName, aUrl string
				if invokerDisplayName != nil {
					dName = *invokerDisplayName
				}
				if invokerAvatarURL != nil {
					aUrl = *invokerAvatarURL
				}
				m.Invoker = &models.UserPublic{
					ID:          *invokerUserID,
					Username:    *invokerUsername,
					DisplayName: dName,
					AvatarURL:   aUrl,
				}
			}
			json.Unmarshal(attachmentsJSON, &m.Attachments)
			if len(embedsJSON) > 0 {
				json.Unmarshal(embedsJSON, &m.Embeds)
			}
			results = append(results, m)
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(results)
}

type AckChannelRequest struct {
	MessageID *uuid.UUID `json:"message_id"`
}

func (h *MessageHandler) AckChannel(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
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

	var req AckChannelRequest
	_ = json.NewDecoder(r.Body).Decode(&req)

	var guildID uuid.UUID
	var isPrivate bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, is_private FROM channels WHERE id = $1", channelID).Scan(&guildID, &isPrivate)
	if err != nil {
		http.Error(w, `{"error":"channel not found"}`, http.StatusNotFound)
		return
	}

	var isMember bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you must be a member of this server"}`, http.StatusForbidden)
		return
	}

	canAccess, err := canUserAccessChannel(r.Context(), h.db, guildID, channelID, userID)
	if err != nil || !canAccess {
		http.Error(w, `{"error":"forbidden: you do not have access to this channel"}`, http.StatusForbidden)
		return
	}

	var lastMsgID *uuid.UUID = req.MessageID
	if lastMsgID != nil {
		var msgExists bool
		err := h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM messages WHERE id = $1 AND channel_id = $2)", *req.MessageID, channelID).Scan(&msgExists)
		if err != nil || !msgExists {
			http.Error(w, `{"error":"invalid message id for this channel"}`, http.StatusBadRequest)
			return
		}
	} else {
		// Get newest message id in channel
		var newest uuid.UUID
		err := h.db.Pool.QueryRow(r.Context(), `SELECT id FROM messages WHERE channel_id = $1 ORDER BY created_at DESC LIMIT 1`, channelID).Scan(&newest)
		if err == nil {
			lastMsgID = &newest
		}
	}

	query := `
		INSERT INTO channel_read_states (user_id, channel_id, last_read_message_id, unread_count, updated_at)
		VALUES ($1, $2, $3, 0, CURRENT_TIMESTAMP)
		ON CONFLICT (user_id, channel_id) DO UPDATE
		SET last_read_message_id = EXCLUDED.last_read_message_id,
		    unread_count = 0,
		    updated_at = CURRENT_TIMESTAMP
	`
	_, err = h.db.Pool.Exec(r.Context(), query, userID, channelID, lastMsgID)
	if err != nil {
		http.Error(w, `{"error":"failed to ack channel"}`, http.StatusInternalServerError)
		return
	}

	h.hub.SendToUser(userID, models.WSEvent{
		Type: models.EventChannelAck,
		Data: map[string]any{
			"channel_id":           channelID,
			"last_read_message_id": lastMsgID,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "channel_id": channelID, "last_read_message_id": lastMsgID})
}

func (h *MessageHandler) GetGuildReadStates(w http.ResponseWriter, r *http.Request) {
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

	var isMember bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)", guildID, userID).Scan(&isMember)
	if err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you are not a member of this server"}`, http.StatusForbidden)
		return
	}

	query := `
		SELECT crs.channel_id, crs.last_read_message_id, crs.unread_count, crs.updated_at
		FROM channel_read_states crs
		INNER JOIN channels c ON c.id = crs.channel_id
		WHERE crs.user_id = $1 AND c.guild_id = $2
	`
	rows, err := h.db.Pool.Query(r.Context(), query, userID, guildID)
	if err != nil {
		http.Error(w, `{"error":"failed to fetch read states"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	states := make([]models.ChannelReadState, 0)
	for rows.Next() {
		var s models.ChannelReadState
		s.UserID = userID
		if err := rows.Scan(&s.ChannelID, &s.LastReadMessageID, &s.UnreadCount, &s.UpdatedAt); err == nil {
			states = append(states, s)
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(states)
}


