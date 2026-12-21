package handlers

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/go-chi/chi/v5"
	"github.com/google/uuid"
	"github.com/zerovc/zerovc/backend/internal/auth"
)

func TestGroupReactionsByMessageID(t *testing.T) {
	msg1 := uuid.New()
	msg2 := uuid.New()
	u1 := uuid.New()
	u2 := uuid.New()

	if got := groupReactionsByMessageID(nil); len(got) != 0 {
		t.Fatalf("expected empty map for nil rows, got %d", len(got))
	}

	grouped := groupReactionsByMessageID([]dmGroupReactionRow{
		{messageID: msg1, emoji: "🔥", userID: u1},
		{messageID: msg1, emoji: "🔥", userID: u2},
		{messageID: msg1, emoji: "👍", userID: u1},
		{messageID: msg1, emoji: "", userID: u2}, // encrypted reaction without plaintext emoji
		{messageID: msg2, emoji: "🎉", userID: u2},
	})

	if len(grouped[msg1]) != 2 {
		t.Fatalf("expected 2 emoji groups for msg1, got %d", len(grouped[msg1]))
	}
	if grouped[msg1][0].Emoji != "🔥" || grouped[msg1][0].Count != 2 || len(grouped[msg1][0].UserIDs) != 2 {
		t.Fatalf("unexpected first reaction group: %+v", grouped[msg1][0])
	}
	if grouped[msg1][1].Emoji != "👍" || grouped[msg1][1].Count != 1 {
		t.Fatalf("unexpected second reaction group: %+v", grouped[msg1][1])
	}
	if len(grouped[msg2]) != 1 || grouped[msg2][0].Emoji != "🎉" || grouped[msg2][0].Count != 1 {
		t.Fatalf("unexpected reactions for msg2: %+v", grouped[msg2])
	}
}

func withChiParams(r *http.Request, params map[string]string) *http.Request {
	rctx := chi.NewRouteContext()
	for k, v := range params {
		rctx.URLParams.Add(k, v)
	}
	return r.WithContext(context.WithValue(r.Context(), chi.RouteCtxKey, rctx))
}

func TestDMGroupReactionHandlerValidation(t *testing.T) {
	h := &DMGroupHandler{}
	validID := uuid.New().String()
	userID := uuid.New()

	// Unauthenticated AddReaction -> 401
	rec := httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodPost, "/api/dm/groups/"+validID+"/messages/"+validID+"/reactions", strings.NewReader(`{"emoji":"🔥"}`))
	h.AddReaction(rec, req)
	if rec.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 for unauthenticated AddReaction, got %d", rec.Code)
	}

	// Invalid group ID -> 400
	rec = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodPost, "/api/dm/groups/bad/messages/"+validID+"/reactions", strings.NewReader(`{"emoji":"🔥"}`))
	req = req.WithContext(auth.ContextWithUserID(req.Context(), userID))
	req = withChiParams(req, map[string]string{"id": "bad", "messageID": validID})
	h.AddReaction(rec, req)
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for invalid group id, got %d", rec.Code)
	}

	// Empty emoji and no ciphertext -> 400
	rec = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodPost, "/api/dm/groups/"+validID+"/messages/"+validID+"/reactions", strings.NewReader(`{"emoji":""}`))
	req = req.WithContext(auth.ContextWithUserID(req.Context(), userID))
	req = withChiParams(req, map[string]string{"id": validID, "messageID": validID})
	h.AddReaction(rec, req)
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for empty emoji, got %d", rec.Code)
	}

	// Emoji > 128 bytes -> 400
	rec = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodPost, "/api/dm/groups/"+validID+"/messages/"+validID+"/reactions", strings.NewReader(`{"emoji":"`+strings.Repeat("a", 129)+`"}`))
	req = req.WithContext(auth.ContextWithUserID(req.Context(), userID))
	req = withChiParams(req, map[string]string{"id": validID, "messageID": validID})
	h.AddReaction(rec, req)
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for overlong emoji, got %d", rec.Code)
	}

	// RemoveReaction empty emoji -> 400
	rec = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodDelete, "/api/dm/groups/"+validID+"/messages/"+validID+"/reactions/", nil)
	req = req.WithContext(auth.ContextWithUserID(req.Context(), userID))
	req = withChiParams(req, map[string]string{"id": validID, "messageID": validID, "emoji": ""})
	h.RemoveReaction(rec, req)
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for empty emoji on RemoveReaction, got %d", rec.Code)
	}
}

func TestDMGroupDeleteValidation(t *testing.T) {
	h := &DMGroupHandler{}
	validID := uuid.New().String()
	userID := uuid.New()

	// Unauthenticated DeleteGroup -> 401
	rec := httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodDelete, "/api/dm/groups/"+validID, nil)
	h.DeleteGroup(rec, req)
	if rec.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 for unauthenticated DeleteGroup, got %d", rec.Code)
	}

	// Invalid group ID -> 400
	rec = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodDelete, "/api/dm/groups/not-a-uuid", nil)
	req = req.WithContext(auth.ContextWithUserID(req.Context(), userID))
	req = withChiParams(req, map[string]string{"id": "not-a-uuid"})
	h.DeleteGroup(rec, req)
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for invalid group id on DeleteGroup, got %d", rec.Code)
	}
}

func TestDMGroupUpdateValidation(t *testing.T) {
	h := &DMGroupHandler{}
	validID := uuid.New().String()
	userID := uuid.New()

	// Unauthenticated UpdateGroup -> 401
	rec := httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodPatch, "/api/dm/groups/"+validID, strings.NewReader(`{"name":"novo"}`))
	h.UpdateGroup(rec, req)
	if rec.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 for unauthenticated UpdateGroup, got %d", rec.Code)
	}

	// Invalid group ID -> 400
	rec = httptest.NewRecorder()
	req = httptest.NewRequest(http.MethodPatch, "/api/dm/groups/not-a-uuid", strings.NewReader(`{"name":"novo"}`))
	req = req.WithContext(auth.ContextWithUserID(req.Context(), userID))
	req = withChiParams(req, map[string]string{"id": "not-a-uuid"})
	h.UpdateGroup(rec, req)
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for invalid group id on UpdateGroup, got %d", rec.Code)
	}
}
