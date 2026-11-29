package handlers

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"strconv"
	"time"

	"github.com/google/uuid"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/zerovc/zerovc/backend/internal/database"
	"github.com/zerovc/zerovc/backend/internal/models"
)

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

// SendDMMessageRequest aliases SendMessageRequest for existing callers and tests.
type SendDMMessageRequest = SendMessageRequest

func writeJSONError(w http.ResponseWriter, status int, errMsg string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(map[string]string{"error": errMsg})
}

func validateMessagePayload(req SendMessageRequest, e2eeEnabled bool) (isEncrypted bool, contentToStore string, status int, errMsg string) {
	isEncrypted = req.Encrypted != nil && *req.Encrypted

	if e2eeEnabled {
		if !isEncrypted || req.E2EECiphertext == nil || *req.E2EECiphertext == "" {
			return false, "", http.StatusConflict, "e2ee_required"
		}
	} else {
		if isEncrypted || (req.E2EECiphertext != nil && *req.E2EECiphertext != "") {
			return false, "", http.StatusConflict, "e2ee_not_enabled"
		}
	}

	if len(req.Attachments) > 10 {
		return false, "", http.StatusBadRequest, "O limite máximo é de 10 anexos por mensagem"
	}

	if !isEncrypted {
		if len(req.Content) == 0 && len(req.Attachments) == 0 {
			return false, "", http.StatusBadRequest, "message content or attachment is required"
		}
		if len(req.Content) > 2000 {
			return false, "", http.StatusBadRequest, "O limite de tamanho de mensagem é 2.000 caracteres"
		}
		return false, req.Content, http.StatusOK, ""
	}

	// Zero-plaintext storage for E2EE messages.
	return true, "", http.StatusOK, ""
}

func prepareIncomingMessage(w http.ResponseWriter, req SendMessageRequest, e2eeEnabled bool) (isEncrypted bool, contentToStore string, ok bool) {
	isEncrypted, contentToStore, status, errMsg := validateMessagePayload(req, e2eeEnabled)
	if status != http.StatusOK {
		writeJSONError(w, status, errMsg)
		return false, "", false
	}
	return isEncrypted, contentToStore, true
}

func resolveMessageID(reqID *uuid.UUID) uuid.UUID {
	if reqID != nil && *reqID != uuid.Nil {
		return *reqID
	}
	return uuid.New()
}

func isUniqueViolation(err error) bool {
	var pgErr *pgconn.PgError
	return errors.As(err, &pgErr) && pgErr.Code == "23505"
}

func idempotencyMatches(existingAuthorID, senderID uuid.UUID, existingEncrypted bool, existingCiphertext *string, existingContent string, isEncrypted bool, req SendMessageRequest) bool {
	if existingAuthorID != senderID {
		return false
	}
	if isEncrypted {
		return existingEncrypted && existingCiphertext != nil && req.E2EECiphertext != nil && *existingCiphertext == *req.E2EECiphertext
	}
	return !existingEncrypted && existingContent == req.Content
}

type idempotentMessageResult struct {
	AuthorID   uuid.UUID
	Encrypted  bool
	Ciphertext *string
	Content    string
	Payload    any
}

func respondIfIdempotent(
	w http.ResponseWriter,
	ctx context.Context,
	fetchExisting func(context.Context) (*idempotentMessageResult, error),
	senderID uuid.UUID,
	isEncrypted bool,
	req SendMessageRequest,
) bool {
	res, err := fetchExisting(ctx)
	if err != nil || res == nil {
		return false
	}
	if !idempotencyMatches(res.AuthorID, senderID, res.Encrypted, res.Ciphertext, res.Content, isEncrypted, req) {
		writeJSONError(w, http.StatusConflict, "idempotency_conflict")
		return true
	}
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusOK)
	_ = json.NewEncoder(w).Encode(res.Payload)
	return true
}

func handleInsertIdempotency(
	w http.ResponseWriter,
	ctx context.Context,
	insertErr error,
	fetchExisting func(context.Context) (*idempotentMessageResult, error),
	senderID uuid.UUID,
	isEncrypted bool,
	req SendMessageRequest,
	fallbackErrMsg string,
) {
	if isUniqueViolation(insertErr) && respondIfIdempotent(w, ctx, fetchExisting, senderID, isEncrypted, req) {
		return
	}
	writeJSONError(w, http.StatusInternalServerError, fallbackErrMsg)
}

func fetchAuthorPublic(ctx context.Context, db *database.DB, userID uuid.UUID) (models.UserPublic, error) {
	var author models.UserPublic
	err := db.Pool.QueryRow(ctx, `
		SELECT id, username, display_name, avatar_url, banner_url, bio, status, custom_status
		FROM users
		WHERE id = $1
	`, userID).Scan(
		&author.ID, &author.Username, &author.DisplayName, &author.AvatarURL,
		&author.BannerURL, &author.Bio, &author.Status, &author.CustomStatus,
	)
	return author, err
}

func parseMessagePagination(ctx context.Context, db *database.DB, table string, r *http.Request) (limit int, beforeTime *time.Time) {
	limit = 50
	if l := r.URL.Query().Get("limit"); l != "" {
		if parsed, err := strconv.Atoi(l); err == nil && parsed > 0 && parsed <= 50 {
			limit = parsed
		}
	}

	b := r.URL.Query().Get("before")
	if b == "" {
		return limit, nil
	}
	if t, err := time.Parse(time.RFC3339Nano, b); err == nil {
		return limit, &t
	}
	if t, err := time.Parse(time.RFC3339, b); err == nil {
		return limit, &t
	}
	beforeUUID, err := uuid.Parse(b)
	if err != nil {
		return limit, nil
	}

	var query string
	switch table {
	case "messages":
		query = "SELECT created_at FROM messages WHERE id = $1"
	case "dm_messages":
		query = "SELECT created_at FROM dm_messages WHERE id = $1"
	case "dm_group_messages":
		query = "SELECT created_at FROM dm_group_messages WHERE id = $1"
	default:
		return limit, nil
	}

	var t time.Time
	if db.Pool.QueryRow(ctx, query, beforeUUID).Scan(&t) == nil {
		beforeTime = &t
	}
	return limit, beforeTime
}

func unmarshalAttachmentsAndEmbeds(attBytes, embBytes []byte) ([]models.Attachment, []models.MessageEmbed) {
	var attachments []models.Attachment
	if len(attBytes) > 0 {
		_ = json.Unmarshal(attBytes, &attachments)
	}
	if attachments == nil {
		attachments = make([]models.Attachment, 0)
	}

	var embeds []models.MessageEmbed
	if len(embBytes) > 0 {
		_ = json.Unmarshal(embBytes, &embeds)
	}
	if embeds == nil {
		embeds = make([]models.MessageEmbed, 0)
	}
	return attachments, embeds
}

func derefString(s *string) string {
	if s == nil {
		return ""
	}
	return *s
}

func buildOptionalUserPublic(id *uuid.UUID, username, displayName, avatarURL *string) *models.UserPublic {
	if id == nil {
		return nil
	}
	return &models.UserPublic{
		ID:          *id,
		Username:    derefString(username),
		DisplayName: derefString(displayName),
		AvatarURL:   derefString(avatarURL),
	}
}

func buildReplyInfo(replyID, authorID *uuid.UUID, content, username, displayName, avatarURL *string) *models.MessageReplyInfo {
	if replyID == nil || authorID == nil {
		return nil
	}
	return &models.MessageReplyInfo{
		ID: *replyID,
		Author: models.UserPublic{
			ID:          *authorID,
			Username:    derefString(username),
			DisplayName: derefString(displayName),
			AvatarURL:   derefString(avatarURL),
		},
		Content: derefString(content),
	}
}

func loadReactionsByMessageID(ctx context.Context, db *database.DB, isDM bool, msgIDs []uuid.UUID) map[uuid.UUID][]models.MessageReaction {
	result := make(map[uuid.UUID][]models.MessageReaction)
	if len(msgIDs) == 0 {
		return result
	}

	query := "SELECT message_id, emoji, user_id FROM message_reactions WHERE message_id = ANY($1)"
	if isDM {
		query = "SELECT dm_message_id, emoji, user_id FROM message_reactions WHERE dm_message_id = ANY($1)"
	}

	rows, err := db.Pool.Query(ctx, query, msgIDs)
	if err != nil {
		return result
	}
	defer rows.Close()

	rxMap := make(map[uuid.UUID]map[string][]uuid.UUID)
	for rows.Next() {
		var mID, uID uuid.UUID
		var emoji string
		if rows.Scan(&mID, &emoji, &uID) == nil {
			if rxMap[mID] == nil {
				rxMap[mID] = make(map[string][]uuid.UUID)
			}
			rxMap[mID][emoji] = append(rxMap[mID][emoji], uID)
		}
	}

	for mID, emojis := range rxMap {
		list := make([]models.MessageReaction, 0, len(emojis))
		for em, uids := range emojis {
			list = append(list, models.MessageReaction{
				Emoji:   em,
				Count:   len(uids),
				UserIDs: uids,
			})
		}
		result[mID] = list
	}
	return result
}

func reverseSlice[T any](items []T) {
	for i, j := 0, len(items)-1; i < j; i, j = i+1, j-1 {
		items[i], items[j] = items[j], items[i]
	}
}
