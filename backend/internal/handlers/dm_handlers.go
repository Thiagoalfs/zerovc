package handlers

import (
	"encoding/json"
	"errors"
	"net/http"
	"strconv"
	"sync"
	"time"

	"github.com/go-chi/chi/v5"
	"github.com/google/uuid"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/zerovc/zerovc/backend/internal/auth"
	"github.com/zerovc/zerovc/backend/internal/database"
	"github.com/zerovc/zerovc/backend/internal/gateway"
	"github.com/zerovc/zerovc/backend/internal/models"
	"github.com/zerovc/zerovc/backend/internal/voice"
)

type dmCallInvite struct {
	callerID    uuid.UUID
	recipientID uuid.UUID
	expiresAt   time.Time
}

type DMHandler struct {
	db            *database.DB
	hub           *gateway.Hub
	livekit       *voice.LiveKitService
	callInvitesMu sync.Mutex
	callInvites   map[uuid.UUID]dmCallInvite
}

func NewDMHandler(db *database.DB, hub *gateway.Hub, livekit *voice.LiveKitService) *DMHandler {
	return &DMHandler{
		db:          db,
		hub:         hub,
		livekit:     livekit,
		callInvites: make(map[uuid.UUID]dmCallInvite),
	}
}

type CreateDMRoomRequest struct {
	RecipientID uuid.UUID `json:"recipient_id"`
}

type SendDMMessageRequest struct {
	ID             *uuid.UUID          `json:"id,omitempty"`
	Content        string              `json:"content"`
	Attachments    []models.Attachment `json:"attachments"`
	ReplyToID      *uuid.UUID          `json:"reply_to_id,omitempty"`
	IsTTS          bool                `json:"is_tts,omitempty"`
	Encrypted      *bool               `json:"encrypted,omitempty"`
	E2EECiphertext *string             `json:"e2ee_ciphertext,omitempty"`
	E2EEMeta       json.RawMessage     `json:"e2ee_meta,omitempty"`
}

func (h *DMHandler) ListRooms(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	query := `
		SELECT r.id, r.user1_id, r.user2_id, COALESCE(r.e2ee_enabled, true), COALESCE(r.rotation_epoch, 1), r.created_at,
		       u.id, u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status,
		       lm.id, lm.content, COALESCE(lm.encrypted, false), lm.e2ee_ciphertext, lm.e2ee_meta, lm.created_at
		FROM dm_rooms r
		INNER JOIN users u ON u.id = (CASE WHEN r.user1_id = $1 THEN r.user2_id ELSE r.user1_id END)
		LEFT JOIN LATERAL (
			SELECT id, content, encrypted, e2ee_ciphertext, e2ee_meta, created_at
			FROM dm_messages
			WHERE dm_room_id = r.id
			ORDER BY created_at DESC
			LIMIT 1
		) lm ON true
		WHERE (r.user1_id = $1 OR r.user2_id = $1)
		  AND (
		      (r.user1_id = $1 AND (r.user1_closed_at IS NULL OR (lm.created_at IS NOT NULL AND lm.created_at > r.user1_closed_at)))
		      OR
		      (r.user2_id = $1 AND (r.user2_closed_at IS NULL OR (lm.created_at IS NOT NULL AND lm.created_at > r.user2_closed_at)))
		  )
		ORDER BY COALESCE(lm.created_at, r.created_at) DESC
	`
	rows, err := h.db.Pool.Query(r.Context(), query, userID)
	if err != nil {
		http.Error(w, `{"error":"failed to query dm rooms"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	rooms := make([]models.DMRoom, 0)
	for rows.Next() {
		var room models.DMRoom
		var recipient models.UserPublic
		var lastMsgID *uuid.UUID
		var lastMsgContent *string
		var lastMsgEncrypted bool
		var lastMsgCiphertext *string
		var lastMsgMeta json.RawMessage
		var lastMsgCreatedAt *time.Time
		if err := rows.Scan(
			&room.ID, &room.User1ID, &room.User2ID, &room.E2EEEnabled, &room.RotationEpoch, &room.CreatedAt,
			&recipient.ID, &recipient.Username, &recipient.DisplayName, &recipient.AvatarURL, &recipient.BannerURL, &recipient.Bio, &recipient.Status, &recipient.CustomStatus,
			&lastMsgID, &lastMsgContent, &lastMsgEncrypted, &lastMsgCiphertext, &lastMsgMeta, &lastMsgCreatedAt,
		); err == nil {
			room.Recipient = recipient
			if lastMsgID != nil && lastMsgCreatedAt != nil {
				room.LastMessage = &models.DMMessage{
					ID:             *lastMsgID,
					Content:        *lastMsgContent,
					Encrypted:      lastMsgEncrypted,
					E2EECiphertext: lastMsgCiphertext,
					E2EEMeta:       lastMsgMeta,
					CreatedAt:      *lastMsgCreatedAt,
				}
			}
			rooms = append(rooms, room)
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(rooms)
}

func (h *DMHandler) CreateOrGetRoom(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	var req CreateDMRoomRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.RecipientID == uuid.Nil {
		http.Error(w, `{"error":"recipient_id required"}`, http.StatusBadRequest)
		return
	}

	if req.RecipientID == userID {
		http.Error(w, `{"error":"cannot dm yourself"}`, http.StatusBadRequest)
		return
	}

	var isBot bool
	_ = h.db.Pool.QueryRow(r.Context(), `SELECT COALESCE(is_bot, false) FROM users WHERE id = $1`, req.RecipientID).Scan(&isBot)
	if isBot {
		http.Error(w, `{"error":"Não é possível iniciar conversa privada com bots."}`, http.StatusBadRequest)
		return
	}

	// Check if there is a block between users
	var isBlocked bool
	blockCheckQuery := `SELECT EXISTS(SELECT 1 FROM user_blocks WHERE (user_id = $1 AND blocked_user_id = $2) OR (user_id = $2 AND blocked_user_id = $1))`
	if err := h.db.Pool.QueryRow(r.Context(), blockCheckQuery, userID, req.RecipientID).Scan(&isBlocked); err == nil && isBlocked {
		http.Error(w, `{"error":"não é possível abrir conversa com este usuário"}`, http.StatusForbidden)
		return
	}

	// Order pair to satisfy constraint
	u1, u2 := userID, req.RecipientID
	if u1.String() > u2.String() {
		u1, u2 = u2, u1
	}

	var room models.DMRoom
	query := `
		INSERT INTO dm_rooms (user1_id, user2_id, e2ee_enabled, rotation_epoch)
		VALUES ($1, $2, TRUE, 1)
		ON CONFLICT (user1_id, user2_id) DO UPDATE SET user1_id = EXCLUDED.user1_id
		RETURNING id, user1_id, user2_id, COALESCE(e2ee_enabled, true), COALESCE(rotation_epoch, 1), created_at
	`
	err := h.db.Pool.QueryRow(r.Context(), query, u1, u2).Scan(
		&room.ID, &room.User1ID, &room.User2ID, &room.E2EEEnabled, &room.RotationEpoch, &room.CreatedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"failed to create dm room"}`, http.StatusInternalServerError)
		return
	}

	// Reset closed status for the current user reopening this DM
	h.db.Pool.Exec(r.Context(), `
		UPDATE dm_rooms
		SET user1_closed_at = CASE WHEN user1_id = $1 THEN NULL ELSE user1_closed_at END,
		    user2_closed_at = CASE WHEN user2_id = $1 THEN NULL ELSE user2_closed_at END
		WHERE id = $2
	`, userID, room.ID)

	var recipient models.UserPublic
	h.db.Pool.QueryRow(r.Context(), "SELECT id, username, display_name, avatar_url, banner_url, bio, status, custom_status FROM users WHERE id = $1", req.RecipientID).Scan(
		&recipient.ID, &recipient.Username, &recipient.DisplayName, &recipient.AvatarURL, &recipient.BannerURL, &recipient.Bio, &recipient.Status, &recipient.CustomStatus,
	)
	room.Recipient = recipient

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(room)
}

func (h *DMHandler) CloseRoom(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	res, err := h.db.Pool.Exec(r.Context(), `
		UPDATE dm_rooms
		SET user1_closed_at = CASE WHEN user1_id = $1 THEN NOW() ELSE user1_closed_at END,
		    user2_closed_at = CASE WHEN user2_id = $1 THEN NOW() ELSE user2_closed_at END
		WHERE id = $2 AND (user1_id = $1 OR user2_id = $1)
	`, userID, roomID)
	if err != nil {
		http.Error(w, `{"error":"failed to close dm room"}`, http.StatusInternalServerError)
		return
	}

	if res.RowsAffected() == 0 {
		http.Error(w, `{"error":"room not found or forbidden"}`, http.StatusNotFound)
		return
	}

	w.Header().Set("Content-Type", "application/json")
	w.Write([]byte(`{"status":"ok"}`))
}

func (h *DMHandler) ListMessages(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	// Verify user is participant in this room
	var isParticipant bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM dm_rooms WHERE id = $1 AND (user1_id = $2 OR user2_id = $2))`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, roomID, userID).Scan(&isParticipant); err != nil || !isParticipant {
		http.Error(w, `{"error":"forbidden: not a participant of this conversation"}`, http.StatusForbidden)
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
			if h.db.Pool.QueryRow(r.Context(), "SELECT created_at FROM dm_messages WHERE id = $1", beforeUUID).Scan(&t) == nil {
				beforeTime = &t
			}
		}
	}

	query := `
		SELECT m.id, m.dm_room_id, m.author_id, m.content, m.attachments, m.embeds, m.invoker_id, m.reply_to_id, m.is_pinned, m.is_edited, m.is_tts, m.edited_at, COALESCE(m.encrypted, false), m.e2ee_ciphertext, m.e2ee_meta, m.created_at,
		       u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status,
		       rm.id, rm.content, ru.id, ru.username, ru.display_name, ru.avatar_url,
		       iu.id, iu.username, iu.display_name, iu.avatar_url
		FROM dm_messages m
		INNER JOIN users u ON u.id = m.author_id
		LEFT JOIN dm_messages rm ON rm.id = m.reply_to_id AND rm.dm_room_id = m.dm_room_id
		LEFT JOIN users ru ON ru.id = rm.author_id
		LEFT JOIN users iu ON iu.id = m.invoker_id
		WHERE m.dm_room_id = $1 AND ($3::timestamptz IS NULL OR m.created_at < $3)
		ORDER BY m.created_at DESC
		LIMIT $2
	`
	rows, err := h.db.Pool.Query(r.Context(), query, roomID, limit, beforeTime)
	if err != nil {
		http.Error(w, `{"error":"failed to query dm messages"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	messages := make([]models.DMMessage, 0)
	msgIDs := make([]uuid.UUID, 0)

	for rows.Next() {
		var msg models.DMMessage
		var attachmentsJSON []byte
		var embedsJSON []byte
		var author models.UserPublic
		var rID, ruID *uuid.UUID
		var rContent, ruUsername, ruDisplayName, ruAvatar *string
		var invID *uuid.UUID
		var invUsername, invDisplayName, invAvatar *string

		if err := rows.Scan(
			&msg.ID, &msg.DMRoomID, &msg.AuthorID, &msg.Content, &attachmentsJSON, &embedsJSON, &msg.InvokerID, &msg.ReplyToID, &msg.IsPinned, &msg.IsEdited, &msg.IsTTS, &msg.EditedAt, &msg.Encrypted, &msg.E2EECiphertext, &msg.E2EEMeta, &msg.CreatedAt,
			&author.Username, &author.DisplayName, &author.AvatarURL, &author.BannerURL, &author.Bio, &author.Status, &author.CustomStatus,
			&rID, &rContent, &ruID, &ruUsername, &ruDisplayName, &ruAvatar,
			&invID, &invUsername, &invDisplayName, &invAvatar,
		); err == nil {
			author.ID = msg.AuthorID
			msg.Author = author
			json.Unmarshal(attachmentsJSON, &msg.Attachments)
			if len(embedsJSON) > 0 {
				json.Unmarshal(embedsJSON, &msg.Embeds)
			}
			if msg.Embeds == nil {
				msg.Embeds = make([]models.MessageEmbed, 0)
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
				msg.Invoker = &models.UserPublic{
					ID:          *invID,
					Username:    uName,
					DisplayName: dName,
					AvatarURL:   aUrl,
				}
			}

			if rID != nil && ruID != nil {
				var dName, aUrl, uName, cnt string
				if ruDisplayName != nil {
					dName = *ruDisplayName
				}
				if ruAvatar != nil {
					aUrl = *ruAvatar
				}
				if ruUsername != nil {
					uName = *ruUsername
				}
				if rContent != nil {
					cnt = *rContent
				}
				msg.ReplyTo = &models.MessageReplyInfo{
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

			msg.Reactions = make([]models.MessageReaction, 0)
			messages = append(messages, msg)
			msgIDs = append(msgIDs, msg.ID)
		}
	}

	// Fetch reactions for DM messages
	if len(msgIDs) > 0 {
		reactionsQuery := `
			SELECT dm_message_id, emoji, user_id
			FROM message_reactions
			WHERE dm_message_id = ANY($1)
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

func (h *DMHandler) SendMessage(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	var req SendDMMessageRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request body"}`, http.StatusBadRequest)
		return
	}

	// Verify participant and find other user, plus load E2EE status
	var user1ID, user2ID uuid.UUID
	var e2eeEnabled bool
	var rotationEpoch int
	err = h.db.Pool.QueryRow(r.Context(), "SELECT user1_id, user2_id, COALESCE(e2ee_enabled, true), COALESCE(rotation_epoch, 1) FROM dm_rooms WHERE id = $1", roomID).Scan(&user1ID, &user2ID, &e2eeEnabled, &rotationEpoch)
	if err != nil || (user1ID != userID && user2ID != userID) {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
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

	// Payload validity check
	if len(req.Attachments) > 10 {
		http.Error(w, `{"error":"O limite máximo é de 10 anexos por mensagem"}`, http.StatusBadRequest)
		return
	}

	if req.ReplyToID != nil && *req.ReplyToID != uuid.Nil {
		var replyExists bool
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_messages WHERE id = $1 AND dm_room_id = $2)", *req.ReplyToID, roomID).Scan(&replyExists)
		if !replyExists {
			http.Error(w, `{"error":"mensagem respondida não encontrada nesta conversa"}`, http.StatusBadRequest)
			return
		}
	}

	if !isEncrypted {
		if req.Content == "" && len(req.Attachments) == 0 {
			http.Error(w, `{"error":"message content cannot be empty"}`, http.StatusBadRequest)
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

	recipientID := user1ID
	if recipientID == userID {
		recipientID = user2ID
	}

	var isRecipientBot bool
	_ = h.db.Pool.QueryRow(r.Context(), `SELECT COALESCE(is_bot, false) FROM users WHERE id = $1`, recipientID).Scan(&isRecipientBot)
	if isRecipientBot {
		http.Error(w, `{"error":"Não é possível enviar mensagens privadas para bots."}`, http.StatusBadRequest)
		return
	}

	// Check if there is a block between users
	var isBlocked bool
	blockCheckQuery := `SELECT EXISTS(SELECT 1 FROM user_blocks WHERE (user_id = $1 AND blocked_user_id = $2) OR (user_id = $2 AND blocked_user_id = $1))`
	if err := h.db.Pool.QueryRow(r.Context(), blockCheckQuery, userID, recipientID).Scan(&isBlocked); err == nil && isBlocked {
		http.Error(w, `{"error":"você não pode enviar mensagens para este usuário"}`, http.StatusForbidden)
		return
	}

	// Fetch author details
	var author models.UserPublic
	h.db.Pool.QueryRow(r.Context(), "SELECT id, username, display_name, avatar_url, banner_url, bio, status, custom_status FROM users WHERE id = $1", userID).Scan(
		&author.ID, &author.Username, &author.DisplayName, &author.AvatarURL, &author.BannerURL, &author.Bio, &author.Status, &author.CustomStatus,
	)

	// Idempotency Contract: Check if req.ID already exists
	if req.ID != nil && *req.ID != uuid.Nil {
		var existing models.DMMessage
		var existAttach, existEmbeds []byte
		checkQuery := `
			SELECT id, dm_room_id, author_id, content, attachments, embeds, reply_to_id, is_pinned, is_edited, is_tts, edited_at, COALESCE(encrypted, false), e2ee_ciphertext, e2ee_meta, created_at
			FROM dm_messages
			WHERE dm_room_id = $1 AND id = $2
		`
		rowErr := h.db.Pool.QueryRow(r.Context(), checkQuery, roomID, *req.ID).Scan(
			&existing.ID, &existing.DMRoomID, &existing.AuthorID, &existing.Content, &existAttach, &existEmbeds, &existing.ReplyToID, &existing.IsPinned, &existing.IsEdited, &existing.IsTTS, &existing.EditedAt, &existing.Encrypted, &existing.E2EECiphertext, &existing.E2EEMeta, &existing.CreatedAt,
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

	// Zero plaintext storage
	contentToStore := req.Content
	if isEncrypted {
		contentToStore = ""
	}

	attachmentsJSON, _ := json.Marshal(req.Attachments)
	messageID := uuid.New()
	if req.ID != nil && *req.ID != uuid.Nil {
		messageID = *req.ID
	}

	var msg models.DMMessage
	query := `
		INSERT INTO dm_messages (id, dm_room_id, author_id, content, attachments, reply_to_id, is_tts, encrypted, e2ee_ciphertext, e2ee_meta)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
		RETURNING id, dm_room_id, author_id, content, reply_to_id, is_pinned, is_edited, is_tts, edited_at, COALESCE(encrypted, false), e2ee_ciphertext, e2ee_meta, created_at
	`
	err = h.db.Pool.QueryRow(r.Context(), query, messageID, roomID, userID, contentToStore, attachmentsJSON, req.ReplyToID, req.IsTTS, isEncrypted, req.E2EECiphertext, req.E2EEMeta).Scan(
		&msg.ID, &msg.DMRoomID, &msg.AuthorID, &msg.Content, &msg.ReplyToID, &msg.IsPinned, &msg.IsEdited, &msg.IsTTS, &msg.EditedAt, &msg.Encrypted, &msg.E2EECiphertext, &msg.E2EEMeta, &msg.CreatedAt,
	)
	if err != nil {
		var pgErr *pgconn.PgError
		if errors.As(err, &pgErr) && pgErr.Code == "23505" {
			var existing models.DMMessage
			var existAttach, existEmbeds []byte
			checkQuery := `
				SELECT id, dm_room_id, author_id, content, attachments, embeds, reply_to_id, is_pinned, is_edited, is_tts, edited_at, COALESCE(encrypted, false), e2ee_ciphertext, e2ee_meta, created_at
				FROM dm_messages
				WHERE dm_room_id = $1 AND id = $2
			`
			if qErr := h.db.Pool.QueryRow(r.Context(), checkQuery, roomID, messageID).Scan(
				&existing.ID, &existing.DMRoomID, &existing.AuthorID, &existing.Content, &existAttach, &existEmbeds, &existing.ReplyToID, &existing.IsPinned, &existing.IsEdited, &existing.IsTTS, &existing.EditedAt, &existing.Encrypted, &existing.E2EECiphertext, &existing.E2EEMeta, &existing.CreatedAt,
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
		http.Error(w, `{"error":"failed to save dm message"}`, http.StatusInternalServerError)
		return
	}
	// Reopen/unhide DM for sender
	h.db.Pool.Exec(r.Context(), `
		UPDATE dm_rooms
		SET user1_closed_at = CASE WHEN user1_id = $1 THEN NULL ELSE user1_closed_at END,
		    user2_closed_at = CASE WHEN user2_id = $1 THEN NULL ELSE user2_closed_at END
		WHERE id = $2
	`, userID, roomID)

	msg.Author = author
	msg.Attachments = req.Attachments
	msg.Reactions = make([]models.MessageReaction, 0)

	// Fetch reply preview if exists
	if msg.ReplyToID != nil {
		var replyAuthor models.UserPublic
		var replyContent string
		err := h.db.Pool.QueryRow(r.Context(), `
			SELECT m.id, m.content, u.id, u.username, u.display_name, u.avatar_url
			FROM dm_messages m
			JOIN users u ON u.id = m.author_id
			WHERE m.id = $1 AND m.dm_room_id = $2
		`, *msg.ReplyToID, roomID).Scan(&replyAuthor.ID, &replyContent, &replyAuthor.ID, &replyAuthor.Username, &replyAuthor.DisplayName, &replyAuthor.AvatarURL)
		if err == nil {
			msg.ReplyTo = &models.MessageReplyInfo{
				ID:      *msg.ReplyToID,
				Author:  replyAuthor,
				Content: replyContent,
			}
		}
	}

	// Broadcast to both participants
	h.hub.SendToUser(recipientID, models.WSEvent{
		Type: models.EventDMMessageCreate,
		Data: msg,
	})
	h.hub.SendToUser(userID, models.WSEvent{
		Type: models.EventDMMessageCreate,
		Data: msg,
	})

	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusCreated)
	json.NewEncoder(w).Encode(msg)
}

// EnableE2EE handles POST /api/dms/{roomID}/e2ee/enable
func (h *DMHandler) EnableE2EE(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	if roomIDStr == "" {
		roomIDStr = chi.URLParam(r, "id")
	}
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	var user1ID, user2ID uuid.UUID
	var currentE2EE bool
	var currentEpoch int
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT user1_id, user2_id, COALESCE(e2ee_enabled, false), COALESCE(rotation_epoch, 1)
		FROM dm_rooms WHERE id = $1
	`, roomID).Scan(&user1ID, &user2ID, &currentE2EE, &currentEpoch)
	if err != nil || (user1ID != userID && user2ID != userID) {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	if !currentE2EE {
		currentEpoch = 1
		_, err = h.db.Pool.Exec(r.Context(), `
			UPDATE dm_rooms
			SET e2ee_enabled = TRUE, rotation_epoch = 1
			WHERE id = $1
		`, roomID)
		if err != nil {
			http.Error(w, `{"error":"failed to enable e2ee"}`, http.StatusInternalServerError)
			return
		}
		currentE2EE = true

		// Broadcast E2EE_ROTATION_REQUIRED to both participants
		rotationEvent := models.WSEvent{
			Type: models.EventE2EERotationRequired,
			Data: map[string]any{
				"conversation_type": "dm",
				"conversation_id":   roomID,
				"rotation_epoch":    1,
			},
		}
		h.hub.SendToUser(user1ID, rotationEvent)
		h.hub.SendToUser(user2ID, rotationEvent)
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{
		"id":             roomID,
		"e2ee_enabled":   true,
		"rotation_epoch": currentEpoch,
	})
}


func (h *DMHandler) AddReaction(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	messageIDStr := chi.URLParam(r, "messageID")
	roomID, err1 := uuid.Parse(roomIDStr)
	messageID, err2 := uuid.Parse(messageIDStr)
	if err1 != nil || err2 != nil {
		http.Error(w, `{"error":"invalid id"}`, http.StatusBadRequest)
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

	var user1ID, user2ID uuid.UUID
	err := h.db.Pool.QueryRow(r.Context(), `
		SELECT r.user1_id, r.user2_id
		FROM dm_messages m
		INNER JOIN dm_rooms r ON r.id = m.dm_room_id
		WHERE m.id = $1 AND r.id = $2 AND (r.user1_id = $3 OR r.user2_id = $3)
	`, messageID, roomID, userID).Scan(&user1ID, &user2ID)
	if err != nil {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	recipientID := user1ID
	if recipientID == userID {
		recipientID = user2ID
	}

	_, err = h.db.Pool.Exec(r.Context(), `
		INSERT INTO message_reactions (dm_message_id, user_id, emoji, e2ee_ciphertext)
		VALUES ($1, $2, $3, $4)
		ON CONFLICT DO NOTHING
	`, messageID, userID, req.Emoji, req.E2EECiphertext)
	if err != nil {
		http.Error(w, `{"error":"failed to add reaction"}`, http.StatusInternalServerError)
		return
	}

	eventData := map[string]any{
		"message_id": messageID,
		"dm_room_id": roomID,
		"user_id":    userID,
		"emoji":      req.Emoji,
	}

	h.hub.SendToUser(recipientID, models.WSEvent{
		Type: models.EventDMReactionAdd,
		Data: eventData,
	})
	h.hub.SendToUser(userID, models.WSEvent{
		Type: models.EventDMReactionAdd,
		Data: eventData,
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "emoji": req.Emoji})
}

func (h *DMHandler) RemoveReaction(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	messageIDStr := chi.URLParam(r, "messageID")
	emoji := chi.URLParam(r, "emoji")
	roomID, err1 := uuid.Parse(roomIDStr)
	messageID, err2 := uuid.Parse(messageIDStr)
	if err1 != nil || err2 != nil || emoji == "" {
		http.Error(w, `{"error":"invalid id or emoji"}`, http.StatusBadRequest)
		return
	}
	if len(emoji) > 128 {
		http.Error(w, `{"error":"emoji inválido"}`, http.StatusBadRequest)
		return
	}

	var user1ID, user2ID uuid.UUID
	err := h.db.Pool.QueryRow(r.Context(), `
		SELECT r.user1_id, r.user2_id
		FROM dm_messages m
		INNER JOIN dm_rooms r ON r.id = m.dm_room_id
		WHERE m.id = $1 AND r.id = $2 AND (r.user1_id = $3 OR r.user2_id = $3)
	`, messageID, roomID, userID).Scan(&user1ID, &user2ID)
	if err != nil {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	recipientID := user1ID
	if recipientID == userID {
		recipientID = user2ID
	}

	_, err = h.db.Pool.Exec(r.Context(), `
		DELETE FROM message_reactions
		WHERE dm_message_id = $1 AND user_id = $2 AND emoji = $3
	`, messageID, userID, emoji)
	if err != nil {
		http.Error(w, `{"error":"failed to remove reaction"}`, http.StatusInternalServerError)
		return
	}

	eventData := map[string]any{
		"message_id": messageID,
		"dm_room_id": roomID,
		"user_id":    userID,
		"emoji":      emoji,
	}

	h.hub.SendToUser(recipientID, models.WSEvent{
		Type: models.EventDMReactionRemove,
		Data: eventData,
	})
	h.hub.SendToUser(userID, models.WSEvent{
		Type: models.EventDMReactionRemove,
		Data: eventData,
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

// DMCallInviteResponse represents the response payload for a DM call invitation.
type DMCallInviteResponse struct {
	Success     bool      `json:"success"`
	RoomID      uuid.UUID `json:"room_id"`
	E2EEEnabled bool      `json:"e2ee_enabled"`
}

// DMCallAcceptResponse represents the response payload for accepting a DM call.
type DMCallAcceptResponse struct {
	Success          bool      `json:"success"`
	RoomID           uuid.UUID `json:"room_id"`
	RoomName         string    `json:"room_name"`
	Token            string    `json:"token"`
	ScreenShareToken string    `json:"screenshare_token,omitempty"`
	LiveKitURL       string    `json:"livekit_url"`
	E2EEEnabled      bool      `json:"e2ee_enabled"`
}

// 1x1 Call Endpoints

func (h *DMHandler) InviteCall(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	// Verify participant and find recipient
	var user1ID, user2ID uuid.UUID
	var isE2EE bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT user1_id, user2_id, COALESCE(e2ee_enabled, true) FROM dm_rooms WHERE id = $1", roomID).Scan(&user1ID, &user2ID, &isE2EE)
	if err != nil || (user1ID != userID && user2ID != userID) {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	recipientID := user1ID
	if recipientID == userID {
		recipientID = user2ID
	}

	// Check if there is a block
	var isBlocked bool
	blockCheckQuery := `SELECT EXISTS(SELECT 1 FROM user_blocks WHERE (user_id = $1 AND blocked_user_id = $2) OR (user_id = $2 AND blocked_user_id = $1))`
	if err := h.db.Pool.QueryRow(r.Context(), blockCheckQuery, userID, recipientID).Scan(&isBlocked); err == nil && isBlocked {
		http.Error(w, `{"error":"não é possível iniciar chamada com este usuário"}`, http.StatusForbidden)
		return
	}

	// Fetch caller details
	var caller models.UserPublic
	h.db.Pool.QueryRow(r.Context(), "SELECT id, username, display_name, avatar_url, banner_url, bio, status, custom_status FROM users WHERE id = $1", userID).Scan(
		&caller.ID, &caller.Username, &caller.DisplayName, &caller.AvatarURL, &caller.BannerURL, &caller.Bio, &caller.Status, &caller.CustomStatus,
	)

	// Record active call invite (with bounded map size & expiry)
	now := time.Now()
	h.callInvitesMu.Lock()
	if h.callInvites == nil {
		h.callInvites = make(map[uuid.UUID]dmCallInvite)
	}
	for id, inv := range h.callInvites {
		if now.After(inv.expiresAt) {
			delete(h.callInvites, id)
		}
	}
	if len(h.callInvites) >= 2000 {
		for id := range h.callInvites {
			delete(h.callInvites, id)
			if len(h.callInvites) < 2000 {
				break
			}
		}
	}
	h.callInvites[roomID] = dmCallInvite{
		callerID:    userID,
		recipientID: recipientID,
		expiresAt:   now.Add(2 * time.Minute),
	}
	h.callInvitesMu.Unlock()

	// Send CALL_INCOMING event to recipient
	h.hub.SendToUser(recipientID, models.WSEvent{
		Type: models.EventCallIncoming,
		Data: map[string]any{
			"room_id":      roomID,
			"caller":       caller,
			"call_type":    "dm",
			"e2ee_enabled": isE2EE,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(DMCallInviteResponse{
		Success:     true,
		RoomID:      roomID,
		E2EEEnabled: isE2EE,
	})
}

func (h *DMHandler) AcceptCall(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	var user1ID, user2ID uuid.UUID
	var isE2EE bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT user1_id, user2_id, COALESCE(e2ee_enabled, true) FROM dm_rooms WHERE id = $1", roomID).Scan(&user1ID, &user2ID, &isE2EE)
	if err != nil || (user1ID != userID && user2ID != userID) {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	otherUserID := user1ID
	if otherUserID == userID {
		otherUserID = user2ID
	}

	var isBlocked bool
	blockCheckQuery := `SELECT EXISTS(SELECT 1 FROM user_blocks WHERE (user_id = $1 AND blocked_user_id = $2) OR (user_id = $2 AND blocked_user_id = $1))`
	if err := h.db.Pool.QueryRow(r.Context(), blockCheckQuery, userID, otherUserID).Scan(&isBlocked); err == nil && isBlocked {
		http.Error(w, `{"error":"não é possível aceitar chamada com este usuário"}`, http.StatusForbidden)
		return
	}

	now := time.Now()
	h.callInvitesMu.Lock()
	inv, hasInvite := h.callInvites[roomID]
	if hasInvite {
		delete(h.callInvites, roomID)
	}
	h.callInvitesMu.Unlock()
	if !hasInvite || now.After(inv.expiresAt) || inv.recipientID != userID || inv.callerID != otherUserID {
		http.Error(w, `{"error":"nenhum convite de chamada ativo encontrado"}`, http.StatusForbidden)
		return
	}

	// Fetch user details for token generation
	var currentU, otherU models.UserPublic
	h.db.Pool.QueryRow(r.Context(), "SELECT id, username, COALESCE(display_name, ''), COALESCE(avatar_url, ''), COALESCE(banner_url, ''), COALESCE(bio, ''), COALESCE(status, 'offline'), COALESCE(custom_status, '') FROM users WHERE id = $1", userID).Scan(
		&currentU.ID, &currentU.Username, &currentU.DisplayName, &currentU.AvatarURL, &currentU.BannerURL, &currentU.Bio, &currentU.Status, &currentU.CustomStatus,
	)
	h.db.Pool.QueryRow(r.Context(), "SELECT id, username, COALESCE(display_name, ''), COALESCE(avatar_url, ''), COALESCE(banner_url, ''), COALESCE(bio, ''), COALESCE(status, 'offline'), COALESCE(custom_status, '') FROM users WHERE id = $1", otherUserID).Scan(
		&otherU.ID, &otherU.Username, &otherU.DisplayName, &otherU.AvatarURL, &otherU.BannerURL, &otherU.Bio, &otherU.Status, &otherU.CustomStatus,
	)

	currentMetaJSON := BuildLiveKitParticipantMetadata(currentU.AvatarURL, currentU.DisplayName, currentU.Username, currentU.CustomStatus, userID, isE2EE)
	otherMetaJSON := BuildLiveKitParticipantMetadata(otherU.AvatarURL, otherU.DisplayName, otherU.Username, otherU.CustomStatus, otherUserID, isE2EE)

	livekitRoomName := "dm-" + roomID.String()

	currentName := currentU.DisplayName
	if currentName == "" {
		currentName = currentU.Username
	}
	otherName := otherU.DisplayName
	if otherName == "" {
		otherName = otherU.Username
	}

	// Generate LiveKit tokens
	tokenAcceptor, err := h.livekit.GenerateJoinToken(livekitRoomName, userID, currentName, string(currentMetaJSON), true)
	if err != nil {
		http.Error(w, `{"error":"failed to generate voice token"}`, http.StatusInternalServerError)
		return
	}

	tokenCaller, err := h.livekit.GenerateJoinToken(livekitRoomName, otherUserID, otherName, string(otherMetaJSON), true)
	if err != nil {
		http.Error(w, `{"error":"failed to generate voice token"}`, http.StatusInternalServerError)
		return
	}

	screenShareTokenAcceptor, _ := h.livekit.GenerateScreenShareToken(livekitRoomName, userID, currentName, string(currentMetaJSON))
	screenShareTokenCaller, _ := h.livekit.GenerateScreenShareToken(livekitRoomName, otherUserID, otherName, string(otherMetaJSON))

	// Notify caller via WS with token and URL
	h.hub.SendToUser(otherUserID, models.WSEvent{
		Type: models.EventCallAccept,
		Data: map[string]any{
			"room_id":           roomID,
			"room_name":         livekitRoomName,
			"token":             tokenCaller,
			"screenshare_token": screenShareTokenCaller,
			"livekit_url":       h.livekit.GetPublicURL(),
			"e2ee_enabled":      isE2EE,
		},
	})

	// Respond to acceptor with their token and URL
	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(DMCallAcceptResponse{
		Success:          true,
		RoomID:           roomID,
		RoomName:         livekitRoomName,
		Token:            tokenAcceptor,
		ScreenShareToken: screenShareTokenAcceptor,
		LiveKitURL:       h.livekit.GetPublicURL(),
		E2EEEnabled:      isE2EE,
	})
}

func (h *DMHandler) RejectCall(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	var user1ID, user2ID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT user1_id, user2_id FROM dm_rooms WHERE id = $1", roomID).Scan(&user1ID, &user2ID)
	if err != nil || (user1ID != userID && user2ID != userID) {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	otherUserID := user1ID
	if otherUserID == userID {
		otherUserID = user2ID
	}

	h.callInvitesMu.Lock()
	delete(h.callInvites, roomID)
	h.callInvitesMu.Unlock()

	h.hub.SendToUser(otherUserID, models.WSEvent{
		Type: models.EventCallReject,
		Data: map[string]any{
			"room_id": roomID,
			"user_id": userID,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

func (h *DMHandler) LeaveCall(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	var user1ID, user2ID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT user1_id, user2_id FROM dm_rooms WHERE id = $1", roomID).Scan(&user1ID, &user2ID)
	if err != nil || (user1ID != userID && user2ID != userID) {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	otherUserID := user1ID
	if otherUserID == userID {
		otherUserID = user2ID
	}

	h.callInvitesMu.Lock()
	delete(h.callInvites, roomID)
	h.callInvitesMu.Unlock()

	h.hub.SendToUser(otherUserID, models.WSEvent{
		Type: models.EventCallLeave,
		Data: map[string]any{
			"room_id": roomID,
			"user_id": userID,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

func (h *DMHandler) ListPinned(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	var isParticipant bool
	checkQuery := `SELECT EXISTS(SELECT 1 FROM dm_rooms WHERE id = $1 AND (user1_id = $2 OR user2_id = $2))`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, roomID, userID).Scan(&isParticipant); err != nil || !isParticipant {
		http.Error(w, `{"error":"forbidden: not a participant of this conversation"}`, http.StatusForbidden)
		return
	}

	query := `
		SELECT m.id, m.dm_room_id, m.author_id, m.content, m.attachments, m.reply_to_id, m.is_pinned, m.is_edited, m.is_tts, m.edited_at, COALESCE(m.encrypted, false), m.e2ee_ciphertext, m.e2ee_meta, m.created_at,
		       u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status,
		       rm.id, rm.content, ru.id, ru.username, ru.display_name, ru.avatar_url
		FROM dm_messages m
		INNER JOIN users u ON u.id = m.author_id
		LEFT JOIN dm_messages rm ON rm.id = m.reply_to_id
		LEFT JOIN users ru ON ru.id = rm.author_id
		WHERE m.dm_room_id = $1 AND m.is_pinned = true
		ORDER BY m.created_at DESC
		LIMIT 100
	`
	rows, err := h.db.Pool.Query(r.Context(), query, roomID)
	if err != nil {
		http.Error(w, `{"error":"failed to query pinned dm messages"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	messages := make([]models.DMMessage, 0)
	msgIDs := make([]uuid.UUID, 0)

	for rows.Next() {
		var m models.DMMessage
		var attachmentsJSON []byte
		var author models.UserPublic
		var rID, ruID *uuid.UUID
		var rContent, ruUsername, ruDisplayName, ruAvatar *string

		if err := rows.Scan(
			&m.ID, &m.DMRoomID, &m.AuthorID, &m.Content, &attachmentsJSON, &m.ReplyToID, &m.IsPinned, &m.IsEdited, &m.IsTTS, &m.EditedAt, &m.Encrypted, &m.E2EECiphertext, &m.E2EEMeta, &m.CreatedAt,
			&author.Username, &author.DisplayName, &author.AvatarURL, &author.BannerURL, &author.Bio, &author.Status, &author.CustomStatus,
			&rID, &rContent, &ruID, &ruUsername, &ruDisplayName, &ruAvatar,
		); err != nil {
			continue
		}
		author.ID = m.AuthorID
		m.Author = author
		json.Unmarshal(attachmentsJSON, &m.Attachments)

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

	// Fetch reactions for dm messages
	if len(msgIDs) > 0 {
		reactionsQuery := `
			SELECT dm_message_id, emoji, user_id
			FROM message_reactions
			WHERE dm_message_id = ANY($1)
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

func (h *DMHandler) TogglePin(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var currentlyPinned bool
	var user1ID, user2ID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT dm_messages.is_pinned, dm_rooms.user1_id, dm_rooms.user2_id
		FROM dm_messages
		JOIN dm_rooms ON dm_rooms.id = dm_messages.dm_room_id
		WHERE dm_messages.id = $1 AND dm_rooms.id = $2
		  AND (dm_rooms.user1_id = $3 OR dm_rooms.user2_id = $3)
	`, messageID, roomID, userID).Scan(&currentlyPinned, &user1ID, &user2ID)
	if err != nil {
		http.Error(w, `{"error":"message not found or forbidden"}`, http.StatusNotFound)
		return
	}

	if !currentlyPinned {
		var pinnedCount int
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT COUNT(*) FROM dm_messages WHERE dm_room_id = $1 AND is_pinned = true", roomID).Scan(&pinnedCount)
		if pinnedCount >= 50 {
			http.Error(w, `{"error":"limite máximo de 50 mensagens fixadas atingido nesta conversa"}`, http.StatusBadRequest)
			return
		}
	}

	isPinned := !currentlyPinned
	_, err = h.db.Pool.Exec(r.Context(), "UPDATE dm_messages SET is_pinned = $1 WHERE id = $2 AND dm_room_id = $3", isPinned, messageID, roomID)
	if err != nil {
		http.Error(w, `{"error":"failed to update message pin status"}`, http.StatusInternalServerError)
		return
	}

	eventType := models.EventMessagePin
	if !isPinned {
		eventType = models.EventMessageUnpin
	}

	otherUserID := user1ID
	if otherUserID == userID {
		otherUserID = user2ID
	}

	eventData := map[string]any{
		"message_id": messageID,
		"room_id":    roomID,
		"user_id":    userID,
		"is_pinned":  isPinned,
	}

	h.hub.SendToUser(userID, models.WSEvent{Type: eventType, Data: eventData})
	h.hub.SendToUser(otherUserID, models.WSEvent{Type: eventType, Data: eventData})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "is_pinned": isPinned})
}

func (h *DMHandler) DeleteMessage(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var user1ID, user2ID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT user1_id, user2_id FROM dm_rooms WHERE id = $1", roomID).Scan(&user1ID, &user2ID)
	if err != nil || (user1ID != userID && user2ID != userID) {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var authorID uuid.UUID
	var invokerID *uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT author_id, invoker_id FROM dm_messages WHERE id = $1 AND dm_room_id = $2", messageID, roomID).Scan(&authorID, &invokerID)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	isInvoker := invokerID != nil && *invokerID == userID
	if authorID != userID && !isInvoker {
		http.Error(w, `{"error":"forbidden: only author can delete message"}`, http.StatusForbidden)
		return
	}

	_, _ = h.db.Pool.Exec(r.Context(), "DELETE FROM message_reactions WHERE dm_message_id = $1", messageID)
	_, err = h.db.Pool.Exec(r.Context(), "DELETE FROM dm_messages WHERE id = $1 AND dm_room_id = $2", messageID, roomID)
	if err != nil {
		http.Error(w, `{"error":"failed to delete message"}`, http.StatusInternalServerError)
		return
	}

	otherUserID := user1ID
	if otherUserID == userID {
		otherUserID = user2ID
	}

	deletePayload := map[string]any{
		"id":         messageID,
		"message_id": messageID,
		"room_id":    roomID,
		"dm_room_id": roomID,
	}

	h.hub.SendToUser(userID, models.WSEvent{
		Type: models.EventDMMessageDelete,
		Data: deletePayload,
	})
	h.hub.SendToUser(otherUserID, models.WSEvent{
		Type: models.EventDMMessageDelete,
		Data: deletePayload,
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

func (h *DMHandler) UpdateMessage(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roomIDStr := chi.URLParam(r, "roomID")
	roomID, err := uuid.Parse(roomIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid room id"}`, http.StatusBadRequest)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var req struct {
		Content string `json:"content"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.Content == "" {
		http.Error(w, `{"error":"content cannot be empty"}`, http.StatusBadRequest)
		return
	}

	if len(req.Content) > 2000 {
		http.Error(w, `{"error":"O limite de tamanho de mensagem é 2.000 caracteres"}`, http.StatusBadRequest)
		return
	}

	var user1ID, user2ID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT user1_id, user2_id FROM dm_rooms WHERE id = $1", roomID).Scan(&user1ID, &user2ID)
	if err != nil || (user1ID != userID && user2ID != userID) {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var authorID uuid.UUID
	var invokerID *uuid.UUID
	var isEncrypted, e2eeEnabled bool
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT m.author_id, m.invoker_id, COALESCE(m.encrypted, false), COALESCE(r.e2ee_enabled, false)
		FROM dm_messages m
		JOIN dm_rooms r ON r.id = m.dm_room_id
		WHERE m.id = $1 AND m.dm_room_id = $2
	`, messageID, roomID).Scan(&authorID, &invokerID, &isEncrypted, &e2eeEnabled)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	isInvoker := invokerID != nil && *invokerID == userID
	if authorID != userID && !isInvoker {
		http.Error(w, `{"error":"forbidden: only author can edit message"}`, http.StatusForbidden)
		return
	}

	if isEncrypted || e2eeEnabled {
		http.Error(w, `{"error":"mensagens criptografadas de ponta a ponta não podem ser editadas em texto puro"}`, http.StatusBadRequest)
		return
	}

	now := time.Now().UTC()
	_, err = h.db.Pool.Exec(r.Context(), `
		UPDATE dm_messages
		SET content = $1, is_edited = true, edited_at = $2
		WHERE id = $3 AND dm_room_id = $4
	`, req.Content, now, messageID, roomID)
	if err != nil {
		http.Error(w, `{"error":"failed to update message"}`, http.StatusInternalServerError)
		return
	}

	var msg models.DMMessage
	var attachBytes []byte
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT id, dm_room_id, author_id, content, attachments, reply_to_id, is_pinned, is_edited, edited_at, created_at
		FROM dm_messages
		WHERE id = $1
	`, messageID).Scan(
		&msg.ID, &msg.DMRoomID, &msg.AuthorID, &msg.Content, &attachBytes, &msg.ReplyToID, &msg.IsPinned, &msg.IsEdited, &msg.EditedAt, &msg.CreatedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"failed to retrieve updated message"}`, http.StatusInternalServerError)
		return
	}

	if len(attachBytes) > 0 {
		json.Unmarshal(attachBytes, &msg.Attachments)
	}
	if msg.Attachments == nil {
		msg.Attachments = make([]models.Attachment, 0)
	}

	h.db.Pool.QueryRow(r.Context(), "SELECT id, username, display_name, avatar_url, banner_url, bio, status, custom_status FROM users WHERE id = $1", userID).Scan(
		&msg.Author.ID, &msg.Author.Username, &msg.Author.DisplayName, &msg.Author.AvatarURL, &msg.Author.BannerURL, &msg.Author.Bio, &msg.Author.Status, &msg.Author.CustomStatus,
	)

	otherUserID := user1ID
	if otherUserID == userID {
		otherUserID = user2ID
	}

	h.hub.SendToUser(userID, models.WSEvent{
		Type: models.EventDMMessageUpdate,
		Data: msg,
	})
	h.hub.SendToUser(otherUserID, models.WSEvent{
		Type: models.EventDMMessageUpdate,
		Data: msg,
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(msg)
}


