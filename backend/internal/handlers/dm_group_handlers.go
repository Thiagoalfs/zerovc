package handlers

import (
	"context"
	"encoding/json"
	"net/http"
	"time"

	"github.com/go-chi/chi/v5"
	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
	"github.com/zerovc/zerovc/backend/internal/auth"
	"github.com/zerovc/zerovc/backend/internal/database"
	"github.com/zerovc/zerovc/backend/internal/gateway"
	"github.com/zerovc/zerovc/backend/internal/models"
	"github.com/zerovc/zerovc/backend/internal/voice"
)

const (
	eventGroupReactionAdd    models.WSEventType = "GROUP_REACTION_ADD"
	eventGroupReactionRemove models.WSEventType = "GROUP_REACTION_REMOVE"
)

type DMGroupHandler struct {
	db      *database.DB
	hub     *gateway.Hub
	livekit *voice.LiveKitService
}

func NewDMGroupHandler(db *database.DB, hub *gateway.Hub, livekit *voice.LiveKitService) *DMGroupHandler {
	return &DMGroupHandler{
		db:      db,
		hub:     hub,
		livekit: livekit,
	}
}

type CreateDMGroupRequest struct {
	Name      *string     `json:"name,omitempty"`
	MemberIDs []uuid.UUID `json:"member_ids"`
}

func (h *DMGroupHandler) CreateGroup(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	var req CreateDMGroupRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request body"}`, http.StatusBadRequest)
		return
	}

	// Unique members list including creator
	memberMap := make(map[uuid.UUID]bool)
	memberMap[userID] = true
	for _, mID := range req.MemberIDs {
		if mID != uuid.Nil {
			memberMap[mID] = true
		}
	}

	totalMembers := make([]uuid.UUID, 0, len(memberMap))
	for mID := range memberMap {
		totalMembers = append(totalMembers, mID)
	}

	// Enforce 15 members maximum limit
	if len(totalMembers) > 15 {
		http.Error(w, `{"error":"grupos de DM podem ter no máximo 15 membros"}`, http.StatusBadRequest)
		return
	}

	if len(totalMembers) < 2 {
		http.Error(w, `{"error":"selecione pelo menos 1 amigo para criar o grupo"}`, http.StatusBadRequest)
		return
	}

	// Check blocks between creator and any added member
	for _, mID := range totalMembers {
		if mID == userID {
			continue
		}
		var isBlocked bool
		h.db.Pool.QueryRow(r.Context(), `
			SELECT EXISTS(SELECT 1 FROM user_blocks WHERE (user_id = $1 AND blocked_user_id = $2) OR (user_id = $2 AND blocked_user_id = $1))
		`, userID, mID).Scan(&isBlocked)
		if isBlocked {
			http.Error(w, `{"error":"não é possível adicionar usuários com bloqueio ativo"}`, http.StatusForbidden)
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

	// Create Group
	var group models.DMGroup
	err = tx.QueryRow(r.Context(), `
		INSERT INTO dm_groups (name, owner_id, e2ee_enabled, rotation_epoch)
		VALUES ($1, $2, TRUE, 1)
		RETURNING id, name, icon_url, owner_id, e2ee_enabled, rotation_epoch, created_at
	`, req.Name, userID).Scan(&group.ID, &group.Name, &group.IconURL, &group.OwnerID, &group.E2EEEnabled, &group.RotationEpoch, &group.CreatedAt)
	if err != nil {
		http.Error(w, `{"error":"failed to create dm group"}`, http.StatusInternalServerError)
		return
	}

	// Insert Members
	for _, mID := range totalMembers {
		if _, err := tx.Exec(r.Context(), `
			INSERT INTO dm_group_members (group_id, user_id)
			VALUES ($1, $2)
			ON CONFLICT DO NOTHING
		`, group.ID, mID); err != nil {
			http.Error(w, `{"error":"failed to add group members"}`, http.StatusInternalServerError)
			return
		}
	}

	if err := tx.Commit(r.Context()); err != nil {
		http.Error(w, `{"error":"failed to commit group creation"}`, http.StatusInternalServerError)
		return
	}

	// Fetch full member objects
	group.Members = h.getGroupMembers(r.Context(), group.ID)

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(group)
}

func (h *DMGroupHandler) ListGroups(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	query := `
		SELECT g.id, g.name, g.icon_url, g.owner_id, COALESCE(g.e2ee_enabled, true), COALESCE(g.rotation_epoch, 1), g.created_at,
		       lm.id, lm.content, COALESCE(lm.encrypted, false), lm.e2ee_ciphertext, lm.e2ee_meta, lm.created_at
		FROM dm_groups g
		INNER JOIN dm_group_members gm ON gm.group_id = g.id
		LEFT JOIN LATERAL (
			SELECT id, content, encrypted, e2ee_ciphertext, e2ee_meta, created_at
			FROM dm_group_messages
			WHERE group_id = g.id
			ORDER BY created_at DESC
			LIMIT 1
		) lm ON true
		WHERE gm.user_id = $1
		ORDER BY COALESCE(lm.created_at, g.created_at) DESC
	`
	rows, err := h.db.Pool.Query(r.Context(), query, userID)
	if err != nil {
		http.Error(w, `{"error":"failed to query dm groups"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	groups := make([]models.DMGroup, 0)
	groupIDs := make([]uuid.UUID, 0)
	for rows.Next() {
		var g models.DMGroup
		var lastMsgID *uuid.UUID
		var lastMsgContent *string
		var lastMsgEncrypted bool
		var lastMsgCiphertext *string
		var lastMsgMeta json.RawMessage
		var lastMsgCreatedAt *time.Time
		if err := rows.Scan(
			&g.ID, &g.Name, &g.IconURL, &g.OwnerID, &g.E2EEEnabled, &g.RotationEpoch, &g.CreatedAt,
			&lastMsgID, &lastMsgContent, &lastMsgEncrypted, &lastMsgCiphertext, &lastMsgMeta, &lastMsgCreatedAt,
		); err == nil {
			if lastMsgID != nil && lastMsgCreatedAt != nil {
				g.LastMessage = &models.DMGroupMessage{
					ID:             *lastMsgID,
					Content:        *lastMsgContent,
					Encrypted:      lastMsgEncrypted,
					E2EECiphertext: lastMsgCiphertext,
					E2EEMeta:       lastMsgMeta,
					CreatedAt:      *lastMsgCreatedAt,
				}
			}
			g.Members = make([]models.UserPublic, 0)
			groups = append(groups, g)
			groupIDs = append(groupIDs, g.ID)
		}
	}

	if len(groupIDs) > 0 {
		membersByGroup := make(map[uuid.UUID][]models.UserPublic, len(groupIDs))
		mRows, mErr := h.db.Pool.Query(r.Context(), `
			SELECT gm.group_id, u.id, u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status
			FROM dm_group_members gm
			INNER JOIN users u ON u.id = gm.user_id
			WHERE gm.group_id = ANY($1)
			ORDER BY gm.joined_at ASC
		`, groupIDs)
		if mErr == nil {
			defer mRows.Close()
			for mRows.Next() {
				var gid uuid.UUID
				var u models.UserPublic
				if mRows.Scan(&gid, &u.ID, &u.Username, &u.DisplayName, &u.AvatarURL, &u.BannerURL, &u.Bio, &u.Status, &u.CustomStatus) == nil {
					if h.hub != nil && !h.hub.IsUserOnline(u.ID) {
						u.Status = "offline"
					}
					membersByGroup[gid] = append(membersByGroup[gid], u)
				}
			}
		}
		for i := range groups {
			if members, ok := membersByGroup[groups[i].ID]; ok {
				groups[i].Members = members
			}
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(groups)
}

func (h *DMGroupHandler) GetGroup(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	// Verify membership
	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var g models.DMGroup
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT id, name, icon_url, owner_id, COALESCE(e2ee_enabled, true), COALESCE(rotation_epoch, 1), created_at
		FROM dm_groups
		WHERE id = $1
	`, groupID).Scan(&g.ID, &g.Name, &g.IconURL, &g.OwnerID, &g.E2EEEnabled, &g.RotationEpoch, &g.CreatedAt)
	if err != nil {
		http.Error(w, `{"error":"group not found"}`, http.StatusNotFound)
		return
	}

	g.Members = h.getGroupMembers(r.Context(), g.ID)

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(g)
}

func (h *DMGroupHandler) UpdateGroup(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	var ownerID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT owner_id FROM dm_groups WHERE id = $1", groupID).Scan(&ownerID)
	if err != nil {
		http.Error(w, `{"error":"group not found"}`, http.StatusNotFound)
		return
	}

	if ownerID != userID {
		http.Error(w, `{"error":"apenas o dono pode editar o grupo"}`, http.StatusForbidden)
		return
	}

	var req struct {
		Name    *string `json:"name,omitempty"`
		IconURL *string `json:"icon_url,omitempty"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request"}`, http.StatusBadRequest)
		return
	}

	_, err = h.db.Pool.Exec(r.Context(), `
		UPDATE dm_groups
		SET name = COALESCE($1, name),
		    icon_url = CASE
		        WHEN $2::text IS NULL THEN icon_url
		        WHEN $2::text = '' THEN NULL
		        ELSE $2::text
		    END
		WHERE id = $3
	`, req.Name, req.IconURL, groupID)
	if err != nil {
		http.Error(w, `{"error":"failed to update group"}`, http.StatusInternalServerError)
		return
	}

	var g models.DMGroup
	h.db.Pool.QueryRow(r.Context(), `
		SELECT id, name, icon_url, owner_id, COALESCE(e2ee_enabled, true), COALESCE(rotation_epoch, 1), created_at
		FROM dm_groups WHERE id = $1
	`, groupID).Scan(&g.ID, &g.Name, &g.IconURL, &g.OwnerID, &g.E2EEEnabled, &g.RotationEpoch, &g.CreatedAt)
	g.Members = h.getGroupMembers(r.Context(), g.ID)

	for _, m := range g.Members {
		h.hub.SendToUser(m.ID, models.WSEvent{
			Type: models.EventGroupUpdate,
			Data: g,
		})
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(g)
}

func (h *DMGroupHandler) DeleteGroup(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	tx, err := h.db.Pool.Begin(r.Context())
	if err != nil {
		http.Error(w, `{"error":"failed to start transaction"}`, http.StatusInternalServerError)
		return
	}
	defer tx.Rollback(r.Context())

	var ownerID uuid.UUID
	err = tx.QueryRow(r.Context(), "SELECT owner_id FROM dm_groups WHERE id = $1 FOR UPDATE", groupID).Scan(&ownerID)
	if err != nil {
		http.Error(w, `{"error":"group not found"}`, http.StatusNotFound)
		return
	}

	if ownerID != userID {
		http.Error(w, `{"error":"apenas o dono pode excluir o grupo"}`, http.StatusForbidden)
		return
	}

	rows, err := tx.Query(r.Context(), "SELECT user_id FROM dm_group_members WHERE group_id = $1", groupID)
	if err != nil {
		http.Error(w, `{"error":"failed to load group members"}`, http.StatusInternalServerError)
		return
	}
	memberIDs := make([]uuid.UUID, 0)
	for rows.Next() {
		var mid uuid.UUID
		if rows.Scan(&mid) == nil {
			memberIDs = append(memberIDs, mid)
		}
	}
	rows.Close()

	if _, err := tx.Exec(r.Context(), "DELETE FROM dm_groups WHERE id = $1", groupID); err != nil {
		http.Error(w, `{"error":"failed to delete group"}`, http.StatusInternalServerError)
		return
	}

	if err := tx.Commit(r.Context()); err != nil {
		http.Error(w, `{"error":"failed to commit group deletion"}`, http.StatusInternalServerError)
		return
	}

	if h.hub != nil {
		event := models.WSEvent{
			Type: models.EventGroupDeleted,
			Data: map[string]any{"group_id": groupID},
		}
		for _, mid := range memberIDs {
			h.hub.SendToUser(mid, event)
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"ok": true})
}

func (h *DMGroupHandler) AddMembers(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var req struct {
		MemberIDs []uuid.UUID `json:"member_ids"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || len(req.MemberIDs) == 0 {
		http.Error(w, `{"error":"member_ids required"}`, http.StatusBadRequest)
		return
	}

	seenNew := make(map[uuid.UUID]bool, len(req.MemberIDs))
	candidateIDs := make([]uuid.UUID, 0, len(req.MemberIDs))
	for _, mID := range req.MemberIDs {
		if mID != uuid.Nil && !seenNew[mID] {
			seenNew[mID] = true
			candidateIDs = append(candidateIDs, mID)
		}
	}
	if len(candidateIDs) == 0 {
		http.Error(w, `{"error":"member_ids required"}`, http.StatusBadRequest)
		return
	}

	tx, err := h.db.Pool.Begin(r.Context())
	if err != nil {
		http.Error(w, `{"error":"failed to start transaction"}`, http.StatusInternalServerError)
		return
	}
	defer tx.Rollback(r.Context())

	var g models.DMGroup
	err = tx.QueryRow(r.Context(), `
		SELECT id, name, icon_url, owner_id, COALESCE(e2ee_enabled, false), COALESCE(rotation_epoch, 1), created_at
		FROM dm_groups WHERE id = $1
		FOR UPDATE
	`, groupID).Scan(&g.ID, &g.Name, &g.IconURL, &g.OwnerID, &g.E2EEEnabled, &g.RotationEpoch, &g.CreatedAt)
	if err != nil {
		http.Error(w, `{"error":"group not found"}`, http.StatusNotFound)
		return
	}

	// Load current members atomically inside the locked transaction
	existingMap := make(map[uuid.UUID]bool)
	mRows, err := tx.Query(r.Context(), "SELECT user_id FROM dm_group_members WHERE group_id = $1", groupID)
	if err != nil {
		http.Error(w, `{"error":"failed to check group members"}`, http.StatusInternalServerError)
		return
	}
	for mRows.Next() {
		var uid uuid.UUID
		if mRows.Scan(&uid) == nil {
			existingMap[uid] = true
		}
	}
	mRows.Close()

	if !existingMap[userID] {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	toAdd := make([]uuid.UUID, 0, len(candidateIDs))
	for _, mID := range candidateIDs {
		if !existingMap[mID] {
			toAdd = append(toAdd, mID)
		}
	}

	if len(existingMap)+len(toAdd) > 15 {
		http.Error(w, `{"error":"o grupo não pode ultrapassar 15 membros"}`, http.StatusBadRequest)
		return
	}

	// Check blocks between added users and existing members
	for _, mID := range toAdd {
		var isBlocked bool
		_ = tx.QueryRow(r.Context(), `
			SELECT EXISTS(
				SELECT 1 FROM user_blocks ub
				INNER JOIN dm_group_members dgm ON dgm.group_id = $1
				WHERE (ub.user_id = $2 AND ub.blocked_user_id = dgm.user_id)
				   OR (ub.user_id = dgm.user_id AND ub.blocked_user_id = $2)
			)
		`, groupID, mID).Scan(&isBlocked)
		if isBlocked {
			http.Error(w, `{"error":"não é possível adicionar usuários com bloqueio ativo no grupo"}`, http.StatusForbidden)
			return
		}
	}

	for _, mID := range toAdd {
		if _, err := tx.Exec(r.Context(), "INSERT INTO dm_group_members (group_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", groupID, mID); err != nil {
			http.Error(w, `{"error":"failed to add group members"}`, http.StatusInternalServerError)
			return
		}
	}

	if g.E2EEEnabled && len(toAdd) > 0 {
		g.RotationEpoch++
		if _, err := tx.Exec(r.Context(), "UPDATE dm_groups SET rotation_epoch = $1 WHERE id = $2", g.RotationEpoch, groupID); err != nil {
			http.Error(w, `{"error":"failed to update group epoch"}`, http.StatusInternalServerError)
			return
		}
	}

	if err := tx.Commit(r.Context()); err != nil {
		http.Error(w, `{"error":"failed to commit group update"}`, http.StatusInternalServerError)
		return
	}

	g.Members = h.getGroupMembers(r.Context(), groupID)

	if g.E2EEEnabled && len(toAdd) > 0 {
		rotationEvent := models.WSEvent{
			Type: models.EventE2EERotationRequired,
			Data: map[string]any{
				"conversation_type": "dm_group",
				"conversation_id":   groupID,
				"rotation_epoch":    g.RotationEpoch,
			},
		}
		for _, m := range g.Members {
			h.hub.SendToUser(m.ID, rotationEvent)
		}
	}

	for _, m := range g.Members {
		h.hub.SendToUser(m.ID, models.WSEvent{
			Type: models.EventGroupUpdate,
			Data: g,
		})
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(g.Members)
}

type TransferGroupOwnershipRequest struct {
	NewOwnerID uuid.UUID `json:"new_owner_id"`
}

func (h *DMGroupHandler) TransferOwnership(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	var req TransferGroupOwnershipRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.NewOwnerID == uuid.Nil {
		http.Error(w, `{"error":"new_owner_id required"}`, http.StatusBadRequest)
		return
	}

	// Verify requester is current group owner
	var currentOwnerID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT owner_id FROM dm_groups WHERE id = $1", groupID).Scan(&currentOwnerID)
	if err != nil {
		http.Error(w, `{"error":"group not found"}`, http.StatusNotFound)
		return
	}

	if currentOwnerID != userID {
		http.Error(w, `{"error":"apenas o dono atual pode transferir a posse do grupo"}`, http.StatusForbidden)
		return
	}

	// Verify new owner is a member of the group
	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, req.NewOwnerID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"o novo dono precisa ser membro do grupo"}`, http.StatusBadRequest)
		return
	}

	// Update owner_id
	_, err = h.db.Pool.Exec(r.Context(), "UPDATE dm_groups SET owner_id = $1 WHERE id = $2", req.NewOwnerID, groupID)
	if err != nil {
		http.Error(w, `{"error":"failed to transfer group ownership"}`, http.StatusInternalServerError)
		return
	}

	var g models.DMGroup
	h.db.Pool.QueryRow(r.Context(), `
		SELECT id, name, icon_url, owner_id, COALESCE(e2ee_enabled, true), COALESCE(rotation_epoch, 1), created_at
		FROM dm_groups WHERE id = $1
	`, groupID).Scan(&g.ID, &g.Name, &g.IconURL, &g.OwnerID, &g.E2EEEnabled, &g.RotationEpoch, &g.CreatedAt)
	g.Members = h.getGroupMembers(r.Context(), g.ID)

	// Broadcast updated group to all members
	for _, m := range g.Members {
		h.hub.SendToUser(m.ID, models.WSEvent{
			Type: models.EventGroupUpdate,
			Data: g,
		})
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(g)
}

func (h *DMGroupHandler) RemoveMember(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	targetUserIDStr := chi.URLParam(r, "userID")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}
	targetUserID, err := uuid.Parse(targetUserIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid user id"}`, http.StatusBadRequest)
		return
	}

	// Can leave self or if owner can remove other
	var ownerID uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), "SELECT owner_id FROM dm_groups WHERE id = $1", groupID).Scan(&ownerID)
	if err != nil {
		http.Error(w, `{"error":"group not found"}`, http.StatusNotFound)
		return
	}

	if userID != targetUserID && userID != ownerID {
		http.Error(w, `{"error":"apenas o dono pode remover outros membros"}`, http.StatusForbidden)
		return
	}

	// Begin Atomic Transaction
	tx, err := h.db.Pool.Begin(r.Context())
	if err != nil {
		http.Error(w, `{"error":"failed to start transaction"}`, http.StatusInternalServerError)
		return
	}
	defer tx.Rollback(r.Context())

	// Remove member
	if _, err := tx.Exec(r.Context(), "DELETE FROM dm_group_members WHERE group_id = $1 AND user_id = $2", groupID, targetUserID); err != nil {
		http.Error(w, `{"error":"failed to remove member"}`, http.StatusInternalServerError)
		return
	}

	// Count remaining members
	var remainingCount int
	if err := tx.QueryRow(r.Context(), "SELECT COUNT(*) FROM dm_group_members WHERE group_id = $1", groupID).Scan(&remainingCount); err != nil {
		http.Error(w, `{"error":"failed to check remaining members"}`, http.StatusInternalServerError)
		return
	}

	var groupDeleted bool
	var newOwnerID uuid.UUID
	if remainingCount == 0 {
		// Delete group
		groupDeleted = true
		if _, err := tx.Exec(r.Context(), "DELETE FROM dm_groups WHERE id = $1", groupID); err != nil {
			http.Error(w, `{"error":"failed to delete group"}`, http.StatusInternalServerError)
			return
		}
	} else if targetUserID == ownerID {
		// Automatic random owner transfer
		if err := tx.QueryRow(r.Context(), "SELECT user_id FROM dm_group_members WHERE group_id = $1 ORDER BY RANDOM() LIMIT 1", groupID).Scan(&newOwnerID); err == nil && newOwnerID != uuid.Nil {
			if _, err := tx.Exec(r.Context(), "UPDATE dm_groups SET owner_id = $1 WHERE id = $2", newOwnerID, groupID); err != nil {
				http.Error(w, `{"error":"failed to transfer group ownership"}`, http.StatusInternalServerError)
				return
			}
		}
	}

	if err := tx.Commit(r.Context()); err != nil {
		http.Error(w, `{"error":"failed to commit member removal"}`, http.StatusInternalServerError)
		return
	}

	// Send GROUP_LEAVE event to target user who left / was removed
	h.hub.SendToUser(targetUserID, models.WSEvent{
		Type: models.EventGroupLeave,
		Data: map[string]any{"group_id": groupID},
	})

	// If group still exists, broadcast updated group to all remaining members
	if !groupDeleted {
		var g models.DMGroup
		if err := h.db.Pool.QueryRow(r.Context(), "SELECT id, name, icon_url, owner_id, COALESCE(e2ee_enabled, false), COALESCE(rotation_epoch, 1), created_at FROM dm_groups WHERE id = $1", groupID).Scan(&g.ID, &g.Name, &g.IconURL, &g.OwnerID, &g.E2EEEnabled, &g.RotationEpoch, &g.CreatedAt); err == nil {
			g.Members = h.getGroupMembers(r.Context(), g.ID)
			if g.E2EEEnabled {
				g.RotationEpoch++
				h.db.Pool.Exec(r.Context(), "UPDATE dm_groups SET rotation_epoch = $1 WHERE id = $2", g.RotationEpoch, groupID)
				rotationEvent := models.WSEvent{
					Type: models.EventE2EERotationRequired,
					Data: map[string]any{
						"conversation_type": "dm_group",
						"conversation_id":   groupID,
						"rotation_epoch":    g.RotationEpoch,
					},
				}
				for _, m := range g.Members {
					h.hub.SendToUser(m.ID, rotationEvent)
				}
			}
			for _, m := range g.Members {
				h.hub.SendToUser(m.ID, models.WSEvent{
					Type: models.EventGroupUpdate,
					Data: g,
				})
			}
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

func (h *DMGroupHandler) ListMessages(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	limit, beforeTime := parseMessagePagination(r.Context(), h.db, "dm_group_messages", r)

	query := `
		SELECT m.id, m.group_id, m.author_id, m.content, m.attachments, m.embeds, m.invoker_id, m.reply_to_id, m.is_pinned, m.is_edited, m.is_tts, m.edited_at, COALESCE(m.encrypted, false), m.e2ee_ciphertext, m.e2ee_meta, m.created_at,
		       u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status,
		       iu.id, iu.username, iu.display_name, iu.avatar_url
		FROM dm_group_messages m
		INNER JOIN users u ON u.id = m.author_id
		LEFT JOIN users iu ON iu.id = m.invoker_id
		WHERE m.group_id = $1 AND ($3::timestamptz IS NULL OR m.created_at < $3)
		ORDER BY m.created_at DESC
		LIMIT $2
	`
	rows, err := h.db.Pool.Query(r.Context(), query, groupID, limit, beforeTime)
	if err != nil {
		http.Error(w, `{"error":"failed to query messages"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	messages := scanDMGroupMessages(rows)
	attachDMGroupReactions(r.Context(), h.db, messages)
	reverseSlice(messages)

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(messages)
}

func scanDMGroupMessages(rows pgx.Rows) []models.DMGroupMessage {
	messages := make([]models.DMGroupMessage, 0)
	for rows.Next() {
		var msg models.DMGroupMessage
		var attachBytes, embedsBytes []byte
		var invID *uuid.UUID
		var invUsername, invDisplayName, invAvatar *string

		if err := rows.Scan(
			&msg.ID, &msg.GroupID, &msg.AuthorID, &msg.Content, &attachBytes, &embedsBytes, &msg.InvokerID, &msg.ReplyToID, &msg.IsPinned, &msg.IsEdited, &msg.IsTTS, &msg.EditedAt, &msg.Encrypted, &msg.E2EECiphertext, &msg.E2EEMeta, &msg.CreatedAt,
			&msg.Author.Username, &msg.Author.DisplayName, &msg.Author.AvatarURL, &msg.Author.BannerURL, &msg.Author.Bio, &msg.Author.Status, &msg.Author.CustomStatus,
			&invID, &invUsername, &invDisplayName, &invAvatar,
		); err != nil {
			continue
		}
		msg.Author.ID = msg.AuthorID
		msg.Attachments, msg.Embeds = unmarshalAttachmentsAndEmbeds(attachBytes, embedsBytes)
		msg.Invoker = buildOptionalUserPublic(invID, invUsername, invDisplayName, invAvatar)
		msg.Reactions = make([]models.MessageReaction, 0)
		messages = append(messages, msg)
	}
	return messages
}

func (h *DMGroupHandler) SendMessage(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var e2eeEnabled bool
	var rotationEpoch int
	err = h.db.Pool.QueryRow(r.Context(), "SELECT COALESCE(e2ee_enabled, true), COALESCE(rotation_epoch, 1) FROM dm_groups WHERE id = $1", groupID).Scan(&e2eeEnabled, &rotationEpoch)
	if err != nil {
		http.Error(w, `{"error":"group not found"}`, http.StatusNotFound)
		return
	}

	var req SendMessageRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request body"}`, http.StatusBadRequest)
		return
	}

	isEncrypted, contentToStore, ok := prepareIncomingMessage(w, req, e2eeEnabled)
	if !ok {
		return
	}

	if req.ReplyToID != nil && *req.ReplyToID != uuid.Nil {
		var replyExists bool
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_messages WHERE id = $1 AND group_id = $2)", *req.ReplyToID, groupID).Scan(&replyExists)
		if !replyExists {
			http.Error(w, `{"error":"mensagem respondida não encontrada neste grupo"}`, http.StatusBadRequest)
			return
		}
	}

	// Fetch author details
	author, _ := fetchAuthorPublic(r.Context(), h.db, userID)

	messageID := resolveMessageID(req.ID)
	fetchExisting := func(ctx context.Context) (*idempotentMessageResult, error) {
		var existing models.DMGroupMessage
		var existAttach, existEmbeds []byte
		err := h.db.Pool.QueryRow(ctx, `
			SELECT id, group_id, author_id, content, attachments, embeds, reply_to_id, is_pinned, is_edited, is_tts, edited_at, COALESCE(encrypted, false), e2ee_ciphertext, e2ee_meta, created_at
			FROM dm_group_messages
			WHERE group_id = $1 AND id = $2
		`, groupID, messageID).Scan(
			&existing.ID, &existing.GroupID, &existing.AuthorID, &existing.Content, &existAttach, &existEmbeds, &existing.ReplyToID, &existing.IsPinned, &existing.IsEdited, &existing.IsTTS, &existing.EditedAt, &existing.Encrypted, &existing.E2EECiphertext, &existing.E2EEMeta, &existing.CreatedAt,
		)
		if err != nil {
			return nil, err
		}
		existing.Author = author
		existing.Attachments, existing.Embeds = unmarshalAttachmentsAndEmbeds(existAttach, existEmbeds)
		existing.Reactions = make([]models.MessageReaction, 0)
		return &idempotentMessageResult{
			AuthorID:   existing.AuthorID,
			Encrypted:  existing.Encrypted,
			Ciphertext: existing.E2EECiphertext,
			Content:    existing.Content,
			Payload:    existing,
		}, nil
	}

	// Idempotency Contract Check
	if req.ID != nil && *req.ID != uuid.Nil {
		if respondIfIdempotent(w, r.Context(), fetchExisting, userID, isEncrypted, req) {
			return
		}
	}

	attachBytes, _ := json.Marshal(req.Attachments)
	var msg models.DMGroupMessage
	insertQuery := `
		INSERT INTO dm_group_messages (id, group_id, author_id, content, attachments, reply_to_id, is_tts, encrypted, e2ee_ciphertext, e2ee_meta)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
		RETURNING id, group_id, author_id, content, attachments, reply_to_id, is_pinned, is_edited, is_tts, edited_at, COALESCE(encrypted, false), e2ee_ciphertext, e2ee_meta, created_at
	`
	var rawAttach []byte
	err = h.db.Pool.QueryRow(r.Context(), insertQuery, messageID, groupID, userID, contentToStore, attachBytes, req.ReplyToID, req.IsTTS, isEncrypted, req.E2EECiphertext, req.E2EEMeta).Scan(
		&msg.ID, &msg.GroupID, &msg.AuthorID, &msg.Content, &rawAttach, &msg.ReplyToID, &msg.IsPinned, &msg.IsEdited, &msg.IsTTS, &msg.EditedAt, &msg.Encrypted, &msg.E2EECiphertext, &msg.E2EEMeta, &msg.CreatedAt,
	)
	if err != nil {
		handleInsertIdempotency(w, r.Context(), err, fetchExisting, userID, isEncrypted, req, "failed to insert message")
		return
	}

	msg.Author = author
	msg.Attachments = req.Attachments
	msg.Reactions = make([]models.MessageReaction, 0)

	// Broadcast to all group members via WS
	members := h.getGroupMembers(r.Context(), groupID)
	for _, m := range members {
		h.hub.SendToUser(m.ID, models.WSEvent{
			Type: models.EventGroupMessageCreate,
			Data: msg,
		})
	}

	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusCreated)
	json.NewEncoder(w).Encode(msg)
}

// EnableE2EE handles POST /api/dm/groups/{id}/e2ee/enable
func (h *DMGroupHandler) EnableE2EE(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	var ownerID uuid.UUID
	var currentE2EE bool
	var currentEpoch int
	err = h.db.Pool.QueryRow(r.Context(), "SELECT owner_id, COALESCE(e2ee_enabled, false), COALESCE(rotation_epoch, 1) FROM dm_groups WHERE id = $1", groupID).Scan(&ownerID, &currentE2EE, &currentEpoch)
	if err != nil {
		http.Error(w, `{"error":"group not found"}`, http.StatusNotFound)
		return
	}

	if ownerID != uuid.Nil && ownerID != userID {
		http.Error(w, `{"error":"forbidden: apenas o dono do grupo pode ativar E2EE"}`, http.StatusForbidden)
		return
	}

	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var memberCount int
	h.db.Pool.QueryRow(r.Context(), "SELECT COUNT(*) FROM dm_group_members WHERE group_id = $1", groupID).Scan(&memberCount)
	if memberCount > 15 {
		http.Error(w, `{"error":"grupos com mais de 15 membros não podem ativar E2EE"}`, http.StatusBadRequest)
		return
	}

	if !currentE2EE {
		currentEpoch = 1
		_, err = h.db.Pool.Exec(r.Context(), `
			UPDATE dm_groups
			SET e2ee_enabled = TRUE, rotation_epoch = 1
			WHERE id = $1
		`, groupID)
		if err != nil {
			http.Error(w, `{"error":"failed to enable e2ee"}`, http.StatusInternalServerError)
			return
		}
		currentE2EE = true

		members := h.getGroupMembers(r.Context(), groupID)
		rotationEvent := models.WSEvent{
			Type: models.EventE2EERotationRequired,
			Data: map[string]any{
				"conversation_type": "dm_group",
				"conversation_id":   groupID,
				"rotation_epoch":    1,
			},
		}
		for _, m := range members {
			h.hub.SendToUser(m.ID, rotationEvent)
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{
		"id":             groupID,
		"e2ee_enabled":   true,
		"rotation_epoch": currentEpoch,
	})
}


// DMGroupVoiceTokenResponse represents the response payload for joining a DM group voice call.
type DMGroupVoiceTokenResponse struct {
	Token            string `json:"token"`
	ScreenShareToken string `json:"screenshare_token,omitempty"`
	LiveKitURL       string `json:"livekit_url"`
	RoomName         string `json:"room_name"`
	E2EEEnabled      bool   `json:"e2ee_enabled"`
}

func (h *DMGroupHandler) JoinVoice(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	var isMember bool
	var isE2EE bool
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT 
			EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2),
			COALESCE(g.e2ee_enabled, true)
		FROM dm_groups g
		WHERE g.id = $1
	`, groupID, userID).Scan(&isMember, &isE2EE)
	if err != nil || !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var u models.UserPublic
	h.db.Pool.QueryRow(r.Context(), "SELECT id, username, COALESCE(display_name, ''), COALESCE(avatar_url, ''), COALESCE(banner_url, ''), COALESCE(bio, ''), COALESCE(status, 'offline'), COALESCE(custom_status, '') FROM users WHERE id = $1", userID).Scan(
		&u.ID, &u.Username, &u.DisplayName, &u.AvatarURL, &u.BannerURL, &u.Bio, &u.Status, &u.CustomStatus,
	)

	metaJSON := voice.BuildLiveKitParticipantMetadata(u.AvatarURL, u.DisplayName, u.Username, u.CustomStatus, userID, isE2EE)

	userName := u.DisplayName
	if userName == "" {
		userName = u.Username
	}

	livekitRoomName := "dmgroup-" + groupID.String()
	token, err := h.livekit.GenerateJoinToken(livekitRoomName, userID, userName, string(metaJSON), true)
	if err != nil {
		http.Error(w, `{"error":"failed to generate voice token"}`, http.StatusInternalServerError)
		return
	}

	screenShareToken, _ := h.livekit.GenerateScreenShareToken(livekitRoomName, userID, userName, string(metaJSON))

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(DMGroupVoiceTokenResponse{
		Token:            token,
		ScreenShareToken: screenShareToken,
		LiveKitURL:       h.livekit.ResolvePublicURL(r),
		RoomName:         livekitRoomName,
		E2EEEnabled:      isE2EE,
	})
}

// Helpers
func (h *DMGroupHandler) getGroupMembers(ctx context.Context, groupID uuid.UUID) []models.UserPublic {
	query := `
		SELECT u.id, u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status
		FROM dm_group_members gm
		INNER JOIN users u ON u.id = gm.user_id
		WHERE gm.group_id = $1
		ORDER BY gm.joined_at ASC
	`
	rows, err := h.db.Pool.Query(ctx, query, groupID)
	if err != nil {
		return []models.UserPublic{}
	}
	defer rows.Close()

	members := make([]models.UserPublic, 0)
	for rows.Next() {
		var u models.UserPublic
		if err := rows.Scan(&u.ID, &u.Username, &u.DisplayName, &u.AvatarURL, &u.BannerURL, &u.Bio, &u.Status, &u.CustomStatus); err == nil {
			if !h.hub.IsUserOnline(u.ID) {
				u.Status = "offline"
			}
			members = append(members, u)
		}
	}
	return members
}

func (h *DMGroupHandler) DeleteMessage(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var authorID, ownerID uuid.UUID
	var invokerID *uuid.UUID
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT m.author_id, m.invoker_id, g.owner_id
		FROM dm_group_messages m
		INNER JOIN dm_groups g ON g.id = m.group_id
		WHERE m.id = $1 AND m.group_id = $2
	`, messageID, groupID).Scan(&authorID, &invokerID, &ownerID)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	isInvoker := invokerID != nil && *invokerID == userID
	if userID != authorID && userID != ownerID && !isInvoker {
		http.Error(w, `{"error":"forbidden: only message author or group owner can delete"}`, http.StatusForbidden)
		return
	}

	_, err = h.db.Pool.Exec(r.Context(), "DELETE FROM dm_group_messages WHERE id = $1 AND group_id = $2", messageID, groupID)
	if err != nil {
		http.Error(w, `{"error":"failed to delete message"}`, http.StatusInternalServerError)
		return
	}

	members := h.getGroupMembers(r.Context(), groupID)
	deletePayload := map[string]any{
		"id":         messageID,
		"message_id": messageID,
		"group_id":   groupID,
	}

	for _, m := range members {
		h.hub.SendToUser(m.ID, models.WSEvent{
			Type: models.EventGroupMessageDelete,
			Data: deletePayload,
		})
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

func (h *DMGroupHandler) UpdateMessage(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var isMember bool
	_ = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var req struct {
		Content string `json:"content"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.Content == "" {
		http.Error(w, `{"error":"content required"}`, http.StatusBadRequest)
		return
	}

	if len(req.Content) > 2000 {
		http.Error(w, `{"error":"O limite de tamanho de mensagem é 2.000 caracteres"}`, http.StatusBadRequest)
		return
	}

	var authorID uuid.UUID
	var invokerID *uuid.UUID
	var isEncrypted, e2eeEnabled bool
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT m.author_id, m.invoker_id, COALESCE(m.encrypted, false), COALESCE(g.e2ee_enabled, false)
		FROM dm_group_messages m
		JOIN dm_groups g ON g.id = m.group_id
		WHERE m.id = $1 AND m.group_id = $2
	`, messageID, groupID).Scan(&authorID, &invokerID, &isEncrypted, &e2eeEnabled)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	isInvoker := invokerID != nil && *invokerID == userID
	if userID != authorID && !isInvoker {
		http.Error(w, `{"error":"forbidden: only author can edit message"}`, http.StatusForbidden)
		return
	}

	if isEncrypted || e2eeEnabled {
		http.Error(w, `{"error":"mensagens criptografadas de ponta a ponta não podem ser editadas em texto puro"}`, http.StatusBadRequest)
		return
	}

	now := time.Now().UTC()
	_, err = h.db.Pool.Exec(r.Context(), `
		UPDATE dm_group_messages
		SET content = $1, is_edited = true, edited_at = $2
		WHERE id = $3 AND group_id = $4
	`, req.Content, now, messageID, groupID)
	if err != nil {
		http.Error(w, `{"error":"failed to update message"}`, http.StatusInternalServerError)
		return
	}

	var msg models.DMGroupMessage
	var rawAttach []byte
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT id, group_id, author_id, content, attachments, reply_to_id, is_pinned, is_edited, edited_at, created_at
		FROM dm_group_messages
		WHERE id = $1
	`, messageID).Scan(
		&msg.ID, &msg.GroupID, &msg.AuthorID, &msg.Content, &rawAttach, &msg.ReplyToID, &msg.IsPinned, &msg.IsEdited, &msg.EditedAt, &msg.CreatedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"failed to retrieve updated message"}`, http.StatusInternalServerError)
		return
	}

	if len(rawAttach) > 0 {
		json.Unmarshal(rawAttach, &msg.Attachments)
	}
	if msg.Attachments == nil {
		msg.Attachments = make([]models.Attachment, 0)
	}

	h.db.Pool.QueryRow(r.Context(), "SELECT id, username, display_name, avatar_url, banner_url, bio, status, custom_status FROM users WHERE id = $1", userID).Scan(
		&msg.Author.ID, &msg.Author.Username, &msg.Author.DisplayName, &msg.Author.AvatarURL, &msg.Author.BannerURL, &msg.Author.Bio, &msg.Author.Status, &msg.Author.CustomStatus,
	)

	members := h.getGroupMembers(r.Context(), groupID)
	for _, m := range members {
		h.hub.SendToUser(m.ID, models.WSEvent{
			Type: models.EventGroupMessageUpdate,
			Data: msg,
		})
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(msg)
}

func (h *DMGroupHandler) ListPinned(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	query := `
		SELECT m.id, m.group_id, m.author_id, m.content, m.attachments, m.embeds, m.invoker_id, m.reply_to_id, m.is_pinned, m.is_edited, m.is_tts, m.edited_at, COALESCE(m.encrypted, false), m.e2ee_ciphertext, m.e2ee_meta, m.created_at,
		       u.username, u.display_name, u.avatar_url, u.banner_url, u.bio, u.status, u.custom_status,
		       iu.id, iu.username, iu.display_name, iu.avatar_url
		FROM dm_group_messages m
		INNER JOIN users u ON u.id = m.author_id
		LEFT JOIN users iu ON iu.id = m.invoker_id
		WHERE m.group_id = $1 AND m.is_pinned = true
		ORDER BY m.created_at DESC
		LIMIT 100
	`
	rows, err := h.db.Pool.Query(r.Context(), query, groupID)
	if err != nil {
		http.Error(w, `{"error":"failed to query pinned messages"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	messages := scanDMGroupMessages(rows)
	attachDMGroupReactions(r.Context(), h.db, messages)

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(messages)
}

type dmGroupReactionRow struct {
	messageID uuid.UUID
	emoji     string
	userID    uuid.UUID
}

func groupReactionsByMessageID(rows []dmGroupReactionRow) map[uuid.UUID][]models.MessageReaction {
	rxMap := make(map[uuid.UUID]map[string][]uuid.UUID)
	orderMap := make(map[uuid.UUID][]string)
	for _, row := range rows {
		if row.emoji == "" {
			continue
		}
		if rxMap[row.messageID] == nil {
			rxMap[row.messageID] = make(map[string][]uuid.UUID)
		}
		if _, exists := rxMap[row.messageID][row.emoji]; !exists {
			orderMap[row.messageID] = append(orderMap[row.messageID], row.emoji)
		}
		rxMap[row.messageID][row.emoji] = append(rxMap[row.messageID][row.emoji], row.userID)
	}

	result := make(map[uuid.UUID][]models.MessageReaction, len(rxMap))
	for mID, emojis := range rxMap {
		order := orderMap[mID]
		list := make([]models.MessageReaction, 0, len(order))
		for _, em := range order {
			uids := emojis[em]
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

func attachDMGroupReactions(ctx context.Context, db *database.DB, messages []models.DMGroupMessage) {
	if len(messages) == 0 || db == nil || db.Pool == nil {
		return
	}
	msgIDs := make([]uuid.UUID, 0, len(messages))
	for i := range messages {
		msgIDs = append(msgIDs, messages[i].ID)
	}

	rows, err := db.Pool.Query(ctx, `
		SELECT dm_group_message_id, emoji, user_id
		FROM message_reactions
		WHERE dm_group_message_id = ANY($1) AND emoji IS NOT NULL
	`, msgIDs)
	if err != nil {
		return
	}
	defer rows.Close()

	var collected []dmGroupReactionRow
	for rows.Next() {
		var row dmGroupReactionRow
		if rows.Scan(&row.messageID, &row.emoji, &row.userID) == nil {
			collected = append(collected, row)
		}
	}

	if rxByMsg := groupReactionsByMessageID(collected); len(rxByMsg) > 0 {
		for i := range messages {
			if rx, ok := rxByMsg[messages[i].ID]; ok {
				messages[i].Reactions = rx
			}
		}
	}
}

func (h *DMGroupHandler) verifyDMGroupMessageAccess(ctx context.Context, w http.ResponseWriter, groupID, messageID, userID uuid.UUID) bool {
	var isMember bool
	if err := h.db.Pool.QueryRow(ctx, "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return false
	}
	var msgExists bool
	if err := h.db.Pool.QueryRow(ctx, "SELECT EXISTS(SELECT 1 FROM dm_group_messages WHERE id = $1 AND group_id = $2)", messageID, groupID).Scan(&msgExists); err != nil || !msgExists {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return false
	}
	return true
}

func (h *DMGroupHandler) broadcastGroupEvent(ctx context.Context, groupID uuid.UUID, eventType models.WSEventType, data any) {
	if h.hub == nil {
		return
	}
	members := h.getGroupMembers(ctx, groupID)
	event := models.WSEvent{Type: eventType, Data: data}
	for _, m := range members {
		h.hub.SendToUser(m.ID, event)
	}
}

// AddReaction handles POST /api/dm/groups/{id}/messages/{messageID}/reactions
func (h *DMGroupHandler) AddReaction(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupID, err1 := uuid.Parse(chi.URLParam(r, "id"))
	messageID, err2 := uuid.Parse(chi.URLParam(r, "messageID"))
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

	if !h.verifyDMGroupMessageAccess(r.Context(), w, groupID, messageID, userID) {
		return
	}

	_, err := h.db.Pool.Exec(r.Context(), `
		INSERT INTO message_reactions (dm_group_message_id, user_id, emoji, e2ee_ciphertext)
		VALUES ($1, $2, $3, $4)
		ON CONFLICT DO NOTHING
	`, messageID, userID, req.Emoji, req.E2EECiphertext)
	if err != nil {
		http.Error(w, `{"error":"failed to add reaction"}`, http.StatusInternalServerError)
		return
	}

	eventData := map[string]any{
		"message_id": messageID,
		"group_id":   groupID,
		"user_id":    userID,
		"emoji":      req.Emoji,
	}
	if req.E2EECiphertext != nil {
		eventData["e2ee_ciphertext"] = *req.E2EECiphertext
	}
	h.broadcastGroupEvent(r.Context(), groupID, eventGroupReactionAdd, eventData)

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "emoji": req.Emoji})
}

// RemoveReaction handles DELETE /api/dm/groups/{id}/messages/{messageID}/reactions/{emoji}
func (h *DMGroupHandler) RemoveReaction(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupID, err1 := uuid.Parse(chi.URLParam(r, "id"))
	messageID, err2 := uuid.Parse(chi.URLParam(r, "messageID"))
	emoji := chi.URLParam(r, "emoji")
	if err1 != nil || err2 != nil || emoji == "" {
		http.Error(w, `{"error":"invalid id or emoji"}`, http.StatusBadRequest)
		return
	}
	if len(emoji) > 128 {
		http.Error(w, `{"error":"emoji inválido"}`, http.StatusBadRequest)
		return
	}

	if !h.verifyDMGroupMessageAccess(r.Context(), w, groupID, messageID, userID) {
		return
	}

	_, err := h.db.Pool.Exec(r.Context(), `
		DELETE FROM message_reactions
		WHERE dm_group_message_id = $1 AND user_id = $2 AND emoji = $3
	`, messageID, userID, emoji)
	if err != nil {
		http.Error(w, `{"error":"failed to remove reaction"}`, http.StatusInternalServerError)
		return
	}

	h.broadcastGroupEvent(r.Context(), groupID, eventGroupReactionRemove, map[string]any{
		"message_id": messageID,
		"group_id":   groupID,
		"user_id":    userID,
		"emoji":      emoji,
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

func (h *DMGroupHandler) TogglePin(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	groupIDStr := chi.URLParam(r, "id")
	groupID, err := uuid.Parse(groupIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid group id"}`, http.StatusBadRequest)
		return
	}

	messageIDStr := chi.URLParam(r, "messageID")
	messageID, err := uuid.Parse(messageIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid message id"}`, http.StatusBadRequest)
		return
	}

	var isMember bool
	h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM dm_group_members WHERE group_id = $1 AND user_id = $2)", groupID, userID).Scan(&isMember)
	if !isMember {
		http.Error(w, `{"error":"forbidden"}`, http.StatusForbidden)
		return
	}

	var currentlyPinned bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT is_pinned FROM dm_group_messages WHERE id = $1 AND group_id = $2", messageID, groupID).Scan(&currentlyPinned)
	if err != nil {
		http.Error(w, `{"error":"message not found"}`, http.StatusNotFound)
		return
	}

	if !currentlyPinned {
		var pinnedCount int
		_ = h.db.Pool.QueryRow(r.Context(), "SELECT COUNT(*) FROM dm_group_messages WHERE group_id = $1 AND is_pinned = true", groupID).Scan(&pinnedCount)
		if pinnedCount >= 50 {
			http.Error(w, `{"error":"limite máximo de 50 mensagens fixadas atingido neste grupo"}`, http.StatusBadRequest)
			return
		}
	}

	isPinned := !currentlyPinned
	_, err = h.db.Pool.Exec(r.Context(), "UPDATE dm_group_messages SET is_pinned = $1 WHERE id = $2 AND group_id = $3", isPinned, messageID, groupID)
	if err != nil {
		http.Error(w, `{"error":"failed to update pin status"}`, http.StatusInternalServerError)
		return
	}

	var msg models.DMGroupMessage
	var rawAttach []byte
	err = h.db.Pool.QueryRow(r.Context(), `
		SELECT id, group_id, author_id, content, attachments, reply_to_id, is_pinned, is_edited, edited_at, created_at
		FROM dm_group_messages
		WHERE id = $1
	`, messageID).Scan(
		&msg.ID, &msg.GroupID, &msg.AuthorID, &msg.Content, &rawAttach, &msg.ReplyToID, &msg.IsPinned, &msg.IsEdited, &msg.EditedAt, &msg.CreatedAt,
	)
	if err == nil {
		if len(rawAttach) > 0 {
			json.Unmarshal(rawAttach, &msg.Attachments)
		}
		if msg.Attachments == nil {
			msg.Attachments = make([]models.Attachment, 0)
		}

		h.db.Pool.QueryRow(r.Context(), "SELECT id, username, display_name, avatar_url, banner_url, bio, status, custom_status FROM users WHERE id = $1", msg.AuthorID).Scan(
			&msg.Author.ID, &msg.Author.Username, &msg.Author.DisplayName, &msg.Author.AvatarURL, &msg.Author.BannerURL, &msg.Author.Bio, &msg.Author.Status, &msg.Author.CustomStatus,
		)

		members := h.getGroupMembers(r.Context(), groupID)
		for _, m := range members {
			h.hub.SendToUser(m.ID, models.WSEvent{
				Type: models.EventGroupMessageUpdate,
				Data: msg,
			})
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "is_pinned": isPinned})
}

