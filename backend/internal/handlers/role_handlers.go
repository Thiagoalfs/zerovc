package handlers

import (
	"encoding/json"
	"net/http"

	"github.com/go-chi/chi/v5"
	"github.com/google/uuid"
	"github.com/zerovc/zerovc/backend/internal/audit"
	"github.com/zerovc/zerovc/backend/internal/auth"
	"github.com/zerovc/zerovc/backend/internal/database"
	"github.com/zerovc/zerovc/backend/internal/gateway"
	"github.com/zerovc/zerovc/backend/internal/models"
)

type RoleHandler struct {
	db        *database.DB
	hub       *gateway.Hub
	debouncer *ChannelAudienceDebouncer
}

func NewRoleHandler(db *database.DB, hub *gateway.Hub) *RoleHandler {
	return &RoleHandler{
		db:  db,
		hub: hub,
	}
}

func (h *RoleHandler) SetAudienceDebouncer(d *ChannelAudienceDebouncer) {
	h.debouncer = d
}

type CreateRoleRequest struct {
	Name        string `json:"name"`
	Color       string `json:"color"`
	Permissions int64  `json:"permissions"`
	Hoist       bool   `json:"hoist"`
	Mentionable bool   `json:"mentionable"`
}

type UpdateRoleRequest struct {
	Name        *string `json:"name,omitempty"`
	Color       *string `json:"color,omitempty"`
	Position    *int    `json:"position,omitempty"`
	Permissions *int64  `json:"permissions,omitempty"`
	Hoist       *bool   `json:"hoist,omitempty"`
	Mentionable *bool   `json:"mentionable,omitempty"`
}

type ReorderRoleItem struct {
	ID       uuid.UUID `json:"id"`
	Position int       `json:"position"`
}

func (h *RoleHandler) List(w http.ResponseWriter, r *http.Request) {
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
	checkQuery := `SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)`
	if err := h.db.Pool.QueryRow(r.Context(), checkQuery, guildID, userID).Scan(&isMember); err != nil || !isMember {
		http.Error(w, `{"error":"forbidden: you must be a member of this server to view its roles"}`, http.StatusForbidden)
		return
	}

	query := `SELECT id, guild_id, name, color, position, permissions, COALESCE(hoist, false), COALESCE(mentionable, false), created_at FROM guild_roles WHERE guild_id = $1 ORDER BY position ASC, created_at ASC`
	rows, err := h.db.Pool.Query(r.Context(), query, guildID)
	if err != nil {
		http.Error(w, `{"error":"failed to list roles"}`, http.StatusInternalServerError)
		return
	}
	defer rows.Close()

	roles := make([]models.Role, 0)
	for rows.Next() {
		var role models.Role
		if err := rows.Scan(&role.ID, &role.GuildID, &role.Name, &role.Color, &role.Position, &role.Permissions, &role.Hoist, &role.Mentionable, &role.CreatedAt); err == nil {
			roles = append(roles, role)
		}
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(roles)
}

func (h *RoleHandler) Create(w http.ResponseWriter, r *http.Request) {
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

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, userID)
	if err != nil {
		http.Error(w, `{"error":"guild not found"}`, http.StatusNotFound)
		return
	}

	if !actorCtx.IsOwner && !actorCtx.HasAdmin && (actorCtx.Perms&models.PermManageRoles) == 0 {
		http.Error(w, `{"error":"forbidden: sem permissão para criar cargos"}`, http.StatusForbidden)
		return
	}

	var req CreateRoleRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.Name == "" {
		req.Name = "Novo Cargo"
	}
	if req.Color == "" {
		req.Color = "#5865F2"
	}

	// A non-admin/non-owner cannot grant PermAdministrator or permissions they do not possess
	if !actorCtx.IsOwner && !actorCtx.HasAdmin {
		if (req.Permissions & models.PermAdministrator) != 0 {
			http.Error(w, `{"error":"forbidden: apenas administradores podem criar cargos com permissão de administrador"}`, http.StatusForbidden)
			return
		}
		if (req.Permissions & ^actorCtx.Perms) != 0 {
			http.Error(w, `{"error":"forbidden: você não pode conceder permissões que você não possui"}`, http.StatusForbidden)
			return
		}
	}

	var role models.Role
	query := `
		INSERT INTO guild_roles (guild_id, name, color, permissions, hoist, mentionable)
		VALUES ($1, $2, $3, $4, $5, $6)
		RETURNING id, guild_id, name, color, position, permissions, COALESCE(hoist, false), COALESCE(mentionable, false), created_at
	`
	err = h.db.Pool.QueryRow(r.Context(), query, guildID, req.Name, req.Color, req.Permissions, req.Hoist, req.Mentionable).Scan(
		&role.ID, &role.GuildID, &role.Name, &role.Color, &role.Position, &role.Permissions, &role.Hoist, &role.Mentionable, &role.CreatedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"failed to create role"}`, http.StatusInternalServerError)
		return
	}

	h.hub.BroadcastToGuild(guildID, models.WSEvent{
		Type: models.EventRoleCreate,
		Data: role,
	})

	audit.Log(r.Context(), h.db, h.hub, guildID, userID, "ROLE_CREATE", &role.ID, map[string]any{
		"name":        role.Name,
		"color":       role.Color,
		"permissions": role.Permissions,
		"hoist":       role.Hoist,
		"mentionable": role.Mentionable,
	})

	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusCreated)
	json.NewEncoder(w).Encode(role)
}

func (h *RoleHandler) Update(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roleIDStr := chi.URLParam(r, "roleID")
	roleID, err := uuid.Parse(roleIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid role id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	var rolePosition int
	var currentPerms int64
	var targetName string
	err = h.db.Pool.QueryRow(r.Context(), "SELECT guild_id, position, permissions, name FROM guild_roles WHERE id = $1", roleID).Scan(&guildID, &rolePosition, &currentPerms, &targetName)
	if err != nil {
		http.Error(w, `{"error":"role not found"}`, http.StatusNotFound)
		return
	}

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, userID)
	if err != nil {
		http.Error(w, `{"error":"guild not found"}`, http.StatusNotFound)
		return
	}
	if allowed, msg := actorCtx.canAssignRolePosition(rolePosition); !allowed {
		http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
		return
	}

	var req UpdateRoleRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, `{"error":"invalid request"}`, http.StatusBadRequest)
		return
	}

	if targetName == "@everyone" {
		if req.Name != nil && *req.Name != "@everyone" {
			http.Error(w, `{"error":"cannot rename @everyone role"}`, http.StatusBadRequest)
			return
		}
		req.Position = nil
	}

	// If updating permissions, cannot grant PermAdministrator or unheld permissions if not owner/admin
	if req.Permissions != nil && !actorCtx.IsOwner && !actorCtx.HasAdmin {
		if (*req.Permissions & models.PermAdministrator) != 0 {
			http.Error(w, `{"error":"forbidden: apenas administradores podem conceder permissão de administrador"}`, http.StatusForbidden)
			return
		}
		if (*req.Permissions & ^actorCtx.Perms) != 0 {
			http.Error(w, `{"error":"forbidden: você não pode conceder permissões que você não possui"}`, http.StatusForbidden)
			return
		}
	}
	// If updating position, cannot place it equal or above own max pos
	if req.Position != nil && !actorCtx.IsOwner && *req.Position <= actorCtx.MaxPos {
		http.Error(w, `{"error":"forbidden: você não pode mover um cargo para uma posição igual ou superior à sua"}`, http.StatusForbidden)
		return
	}

	var role models.Role
	query := `
		UPDATE guild_roles
		SET name = COALESCE($1, name),
		    color = COALESCE($2, color),
		    position = COALESCE($3, position),
		    permissions = COALESCE($4, permissions),
		    hoist = COALESCE($5, hoist),
		    mentionable = COALESCE($6, mentionable)
		WHERE id = $7
		RETURNING id, guild_id, name, color, position, permissions, COALESCE(hoist, false), COALESCE(mentionable, false), created_at
	`
	err = h.db.Pool.QueryRow(r.Context(), query, req.Name, req.Color, req.Position, req.Permissions, req.Hoist, req.Mentionable, roleID).Scan(
		&role.ID, &role.GuildID, &role.Name, &role.Color, &role.Position, &role.Permissions, &role.Hoist, &role.Mentionable, &role.CreatedAt,
	)
	if err != nil {
		http.Error(w, `{"error":"failed to update role"}`, http.StatusInternalServerError)
		return
	}

	h.hub.BroadcastToGuild(guildID, models.WSEvent{
		Type: models.EventRoleUpdate,
		Data: role,
	})

	audit.Log(r.Context(), h.db, h.hub, guildID, userID, "ROLE_UPDATE", &role.ID, map[string]any{
		"name":        role.Name,
		"color":       role.Color,
		"permissions": role.Permissions,
		"hoist":       role.Hoist,
		"mentionable": role.Mentionable,
	})

	if h.debouncer != nil {
		h.debouncer.TriggerGuildChannels(r.Context(), guildID)
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(role)
}

func (h *RoleHandler) Reorder(w http.ResponseWriter, r *http.Request) {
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

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, userID)
	if err != nil {
		http.Error(w, `{"error":"guild not found"}`, http.StatusNotFound)
		return
	}
	if !actorCtx.IsOwner && !actorCtx.HasAdmin && (actorCtx.Perms&models.PermManageRoles) == 0 {
		http.Error(w, `{"error":"forbidden: sem permissão para reordenar cargos"}`, http.StatusForbidden)
		return
	}

	var items []ReorderRoleItem
	if err := json.NewDecoder(r.Body).Decode(&items); err != nil {
		http.Error(w, `{"error":"invalid request"}`, http.StatusBadRequest)
		return
	}

	// If not owner, ensure actor cannot reorder roles at or above their max pos
	for _, item := range items {
		var origPos int
		var roleName string
		err := h.db.Pool.QueryRow(r.Context(), "SELECT position, name FROM guild_roles WHERE id = $1 AND guild_id = $2", item.ID, guildID).Scan(&origPos, &roleName)
		if err != nil {
			http.Error(w, `{"error":"cargo inválido para este servidor"}`, http.StatusBadRequest)
			return
		}

		if roleName == "@everyone" {
			http.Error(w, `{"error":"a posição do cargo @everyone não pode ser alterada"}`, http.StatusBadRequest)
			return
		}

		if !actorCtx.IsOwner {
			if origPos <= actorCtx.MaxPos || item.Position <= actorCtx.MaxPos {
				http.Error(w, `{"error":"forbidden: você não pode alterar a posição de cargos iguais ou superiores ao seu"}`, http.StatusForbidden)
				return
			}
		}
	}

	// Begin Atomic Transaction
	tx, err := h.db.Pool.Begin(r.Context())
	if err != nil {
		http.Error(w, `{"error":"failed to start transaction"}`, http.StatusInternalServerError)
		return
	}
	defer tx.Rollback(r.Context())

	for _, item := range items {
		if _, err := tx.Exec(r.Context(), "UPDATE guild_roles SET position = $1 WHERE id = $2 AND guild_id = $3", item.Position, item.ID, guildID); err != nil {
			http.Error(w, `{"error":"failed to update role position"}`, http.StatusInternalServerError)
			return
		}
	}

	if err := tx.Commit(r.Context()); err != nil {
		http.Error(w, `{"error":"failed to commit role reorder"}`, http.StatusInternalServerError)
		return
	}

	// Fetch updated roles list
	q := `SELECT id, guild_id, name, color, position, permissions, COALESCE(hoist, false), COALESCE(mentionable, false), created_at FROM guild_roles WHERE guild_id = $1 ORDER BY position ASC, created_at ASC`
	rows, err := h.db.Pool.Query(r.Context(), q, guildID)
	updatedRoles := make([]models.Role, 0)
	if err == nil {
		for rows.Next() {
			var role models.Role
			if rows.Scan(&role.ID, &role.GuildID, &role.Name, &role.Color, &role.Position, &role.Permissions, &role.Hoist, &role.Mentionable, &role.CreatedAt) == nil {
				updatedRoles = append(updatedRoles, role)
			}
		}
		rows.Close()
	}

	h.hub.BroadcastToGuild(guildID, models.WSEvent{
		Type: models.EventGuildRolesReorder,
		Data: map[string]any{
			"guild_id": guildID,
			"roles":    updatedRoles,
		},
	})

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(updatedRoles)
}

func (h *RoleHandler) Delete(w http.ResponseWriter, r *http.Request) {
	userID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	roleIDStr := chi.URLParam(r, "roleID")
	roleID, err := uuid.Parse(roleIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid role id"}`, http.StatusBadRequest)
		return
	}

	var guildID uuid.UUID
	var roleName string
	var rolePosition int
	err = h.db.Pool.QueryRow(r.Context(), "SELECT r.guild_id, r.name, r.position FROM guild_roles r WHERE r.id = $1", roleID).Scan(&guildID, &roleName, &rolePosition)
	if err != nil {
		http.Error(w, `{"error":"role not found"}`, http.StatusNotFound)
		return
	}

	if roleName == "@everyone" {
		http.Error(w, `{"error":"o cargo @everyone não pode ser excluído"}`, http.StatusBadRequest)
		return
	}

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, userID)
	if err != nil {
		http.Error(w, `{"error":"guild not found"}`, http.StatusNotFound)
		return
	}
	if allowed, msg := actorCtx.canAssignRolePosition(rolePosition); !allowed {
		http.Error(w, `{"error":"forbidden: `+msg+`"}`, http.StatusForbidden)
		return
	}

	h.db.Pool.Exec(r.Context(), "DELETE FROM guild_roles WHERE id = $1", roleID)

	h.hub.BroadcastToGuild(guildID, models.WSEvent{
		Type: models.EventRoleDelete,
		Data: map[string]any{"id": roleID, "guild_id": guildID},
	})

	audit.Log(r.Context(), h.db, h.hub, guildID, userID, "ROLE_DELETE", &roleID, nil)

	if h.debouncer != nil {
		h.debouncer.TriggerGuildChannels(r.Context(), guildID)
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true})
}

func (h *RoleHandler) AssignRole(w http.ResponseWriter, r *http.Request) {
	actorID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	guildIDStr := chi.URLParam(r, "guildID")
	userIDStr := chi.URLParam(r, "userID")
	roleIDStr := chi.URLParam(r, "roleID")

	guildID, err := uuid.Parse(guildIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid guild id"}`, http.StatusBadRequest)
		return
	}
	targetUserID, err := uuid.Parse(userIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid user id"}`, http.StatusBadRequest)
		return
	}
	roleID, err := uuid.Parse(roleIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid role id"}`, http.StatusBadRequest)
		return
	}

	var rolePosition int
	var roleName string
	var rolePerms int64
	if err := h.db.Pool.QueryRow(r.Context(), "SELECT position, name, permissions FROM guild_roles WHERE id = $1 AND guild_id = $2", roleID, guildID).Scan(&rolePosition, &roleName, &rolePerms); err != nil {
		http.Error(w, `{"error":"role not found"}`, http.StatusNotFound)
		return
	}

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, actorID)
	if err != nil {
		http.Error(w, `{"error":"guild not found"}`, http.StatusNotFound)
		return
	}
	if allowed, msg := actorCtx.canAssignRolePosition(rolePosition); !allowed {
		http.Error(w, `{"error":"`+msg+`"}`, http.StatusForbidden)
		return
	}

	if !actorCtx.IsOwner && !actorCtx.HasAdmin {
		if (rolePerms & models.PermAdministrator) != 0 {
			http.Error(w, `{"error":"forbidden: apenas administradores podem atribuir cargos com permissão de administrador"}`, http.StatusForbidden)
			return
		}
		if (rolePerms & ^actorCtx.Perms) != 0 {
			http.Error(w, `{"error":"forbidden: você não pode atribuir um cargo que concede permissões que você não possui"}`, http.StatusForbidden)
			return
		}
	}

	if !actorCtx.IsOwner {
		var targetIsOwner bool
		if err := h.db.Pool.QueryRow(r.Context(), "SELECT owner_id = $1 FROM guilds WHERE id = $2", targetUserID, guildID).Scan(&targetIsOwner); err == nil && targetIsOwner {
			http.Error(w, `{"error":"forbidden: não é possível alterar cargos do dono do servidor"}`, http.StatusForbidden)
			return
		}

		if actorID != targetUserID {
			var targetHighestPos int = 999999
			_ = h.db.Pool.QueryRow(r.Context(), `
				SELECT COALESCE(MIN(gr.position), 999999)
				FROM guild_roles gr
				INNER JOIN guild_member_roles gmr ON gmr.role_id = gr.id
				WHERE gmr.guild_id = $1 AND gmr.user_id = $2 AND gr.name != '@everyone'
			`, guildID, targetUserID).Scan(&targetHighestPos)

			if targetHighestPos <= actorCtx.MaxPos {
				http.Error(w, `{"error":"forbidden: você não pode alterar cargos de um membro com hierarquia igual ou superior à sua"}`, http.StatusForbidden)
				return
			}
		}
	}

	var isMember bool
	err = h.db.Pool.QueryRow(r.Context(), "SELECT EXISTS(SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2)", guildID, targetUserID).Scan(&isMember)
	if err != nil || !isMember {
		http.Error(w, `{"error":"member not found in guild"}`, http.StatusNotFound)
		return
	}

	_, err = h.db.Pool.Exec(r.Context(), "INSERT INTO guild_member_roles (guild_id, user_id, role_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING", guildID, targetUserID, roleID)
	if err != nil {
		http.Error(w, `{"error":"failed to assign role"}`, http.StatusInternalServerError)
		return
	}

	// Fetch updated roles for member and broadcast
	var updatedRoles []models.Role
	rRows, rErr := h.db.Pool.Query(r.Context(), `
		SELECT gr.id, gr.guild_id, gr.name, gr.color, gr.position, gr.permissions, COALESCE(gr.hoist, false), COALESCE(gr.mentionable, false), gr.created_at
		FROM guild_roles gr
		INNER JOIN guild_member_roles gmr ON gmr.role_id = gr.id
		WHERE gmr.guild_id = $1 AND gmr.user_id = $2
		ORDER BY gr.position ASC
	`, guildID, targetUserID)
	if rErr == nil {
		for rRows.Next() {
			var r models.Role
			if rRows.Scan(&r.ID, &r.GuildID, &r.Name, &r.Color, &r.Position, &r.Permissions, &r.Hoist, &r.Mentionable, &r.CreatedAt) == nil {
				updatedRoles = append(updatedRoles, r)
			}
		}
		rRows.Close()
	}

	h.hub.BroadcastToGuild(guildID, models.WSEvent{
		Type: models.EventGuildMemberUpdate,
		Data: map[string]any{
			"guild_id": guildID,
			"user_id":  targetUserID,
			"roles":    updatedRoles,
		},
	})

	audit.Log(r.Context(), h.db, h.hub, guildID, actorID, "ROLE_ASSIGN", &targetUserID, map[string]any{
		"role_id":   roleID,
		"role_name": roleName,
	})

	if h.debouncer != nil {
		h.debouncer.TriggerGuildChannels(r.Context(), guildID)
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "roles": updatedRoles})
}

func (h *RoleHandler) RemoveRole(w http.ResponseWriter, r *http.Request) {
	actorID, ok := auth.GetUserIDFromContext(r.Context())
	if !ok {
		http.Error(w, `{"error":"unauthorized"}`, http.StatusUnauthorized)
		return
	}

	guildIDStr := chi.URLParam(r, "guildID")
	userIDStr := chi.URLParam(r, "userID")
	roleIDStr := chi.URLParam(r, "roleID")

	guildID, err := uuid.Parse(guildIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid guild id"}`, http.StatusBadRequest)
		return
	}
	targetUserID, err := uuid.Parse(userIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid user id"}`, http.StatusBadRequest)
		return
	}
	roleID, err := uuid.Parse(roleIDStr)
	if err != nil {
		http.Error(w, `{"error":"invalid role id"}`, http.StatusBadRequest)
		return
	}

	var rolePosition int
	var roleName string
	if err := h.db.Pool.QueryRow(r.Context(), "SELECT position, name FROM guild_roles WHERE id = $1 AND guild_id = $2", roleID, guildID).Scan(&rolePosition, &roleName); err != nil {
		http.Error(w, `{"error":"role not found"}`, http.StatusNotFound)
		return
	}

	if roleName == "@everyone" {
		http.Error(w, `{"error":"o cargo @everyone não pode ser removido dos membros"}`, http.StatusBadRequest)
		return
	}

	actorCtx, err := loadActorGuildContext(r.Context(), h.db, guildID, actorID)
	if err != nil {
		http.Error(w, `{"error":"guild not found"}`, http.StatusNotFound)
		return
	}
	if allowed, msg := actorCtx.canAssignRolePosition(rolePosition); !allowed {
		http.Error(w, `{"error":"`+msg+`"}`, http.StatusForbidden)
		return
	}

	if !actorCtx.IsOwner {
		var targetIsOwner bool
		if err := h.db.Pool.QueryRow(r.Context(), "SELECT owner_id = $1 FROM guilds WHERE id = $2", targetUserID, guildID).Scan(&targetIsOwner); err == nil && targetIsOwner {
			http.Error(w, `{"error":"forbidden: não é possível alterar cargos do dono do servidor"}`, http.StatusForbidden)
			return
		}

		if actorID != targetUserID {
			var targetHighestPos int = 999999
			_ = h.db.Pool.QueryRow(r.Context(), `
				SELECT COALESCE(MIN(gr.position), 999999)
				FROM guild_roles gr
				INNER JOIN guild_member_roles gmr ON gmr.role_id = gr.id
				WHERE gmr.guild_id = $1 AND gmr.user_id = $2 AND gr.name != '@everyone'
			`, guildID, targetUserID).Scan(&targetHighestPos)

			if targetHighestPos <= actorCtx.MaxPos {
				http.Error(w, `{"error":"forbidden: você não pode alterar cargos de um membro com hierarquia igual ou superior à sua"}`, http.StatusForbidden)
				return
			}
		}
	}

	_, err = h.db.Pool.Exec(r.Context(), "DELETE FROM guild_member_roles WHERE guild_id = $1 AND user_id = $2 AND role_id = $3", guildID, targetUserID, roleID)
	if err != nil {
		http.Error(w, `{"error":"failed to remove role"}`, http.StatusInternalServerError)
		return
	}

	// Fetch updated roles for member and broadcast
	var updatedRoles []models.Role
	rRows, rErr := h.db.Pool.Query(r.Context(), `
		SELECT gr.id, gr.guild_id, gr.name, gr.color, gr.position, gr.permissions, COALESCE(gr.hoist, false), COALESCE(gr.mentionable, false), gr.created_at
		FROM guild_roles gr
		INNER JOIN guild_member_roles gmr ON gmr.role_id = gr.id
		WHERE gmr.guild_id = $1 AND gmr.user_id = $2
		ORDER BY gr.position ASC
	`, guildID, targetUserID)
	if rErr == nil {
		for rRows.Next() {
			var r models.Role
			if rRows.Scan(&r.ID, &r.GuildID, &r.Name, &r.Color, &r.Position, &r.Permissions, &r.Hoist, &r.Mentionable, &r.CreatedAt) == nil {
				updatedRoles = append(updatedRoles, r)
			}
		}
		rRows.Close()
	}

	h.hub.BroadcastToGuild(guildID, models.WSEvent{
		Type: models.EventGuildMemberUpdate,
		Data: map[string]any{
			"guild_id": guildID,
			"user_id":  targetUserID,
			"roles":    updatedRoles,
		},
	})

	audit.Log(r.Context(), h.db, h.hub, guildID, actorID, "ROLE_REMOVE", &targetUserID, map[string]any{
		"role_id":   roleID,
		"role_name": roleName,
	})

	if h.debouncer != nil {
		h.debouncer.TriggerGuildChannels(r.Context(), guildID)
	}

	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{"success": true, "roles": updatedRoles})
}