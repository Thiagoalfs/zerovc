package handlers

import (
	"net/http"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/zerovc/zerovc/backend/internal/models"
)

func TestValidateMessagePayload_And_IdempotencyMatches(t *testing.T) {
	tr, fl := true, false
	ct := "ciphertext-v1"
	empty := ""

	cases := []struct {
		name        string
		e2ee        bool
		req         SendMessageRequest
		wantStatus  int
		wantErr     string
		wantContent string
		wantEnc     bool
	}{
		{"e2ee required when enabled", true, SendMessageRequest{Content: "hi", Encrypted: &fl}, http.StatusConflict, "e2ee_required", "", false},
		{"e2ee not enabled rejects ciphertext", false, SendMessageRequest{E2EECiphertext: &ct}, http.StatusConflict, "e2ee_not_enabled", "", false},
		{"e2ee zero plaintext overwrite", true, SendMessageRequest{Content: "leak", Encrypted: &tr, E2EECiphertext: &ct}, http.StatusOK, "", "", true},
		{"attachments limit >10", false, SendMessageRequest{Content: "hi", Attachments: make([]models.Attachment, 11)}, http.StatusBadRequest, "O limite máximo é de 10 anexos por mensagem", "", false},
		{"content >2000 rejected", false, SendMessageRequest{Content: strings.Repeat("a", 2001)}, http.StatusBadRequest, "O limite de tamanho de mensagem é 2.000 caracteres", "", false},
		{"empty plaintext rejected", false, SendMessageRequest{Content: empty}, http.StatusBadRequest, "message content or attachment is required", "", false},
		{"valid plaintext preserved", false, SendMessageRequest{Content: "hello"}, http.StatusOK, "", "hello", false},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			enc, content, status, errMsg := validateMessagePayload(tc.req, tc.e2ee)
			if status != tc.wantStatus || errMsg != tc.wantErr || content != tc.wantContent || enc != tc.wantEnc {
				t.Fatalf("got (enc=%v, content=%q, status=%d, err=%q), want (enc=%v, content=%q, status=%d, err=%q)",
					enc, content, status, errMsg, tc.wantEnc, tc.wantContent, tc.wantStatus, tc.wantErr)
			}
		})
	}

	alice, mallory := uuid.New(), uuid.New()
	if !idempotencyMatches(alice, alice, true, &ct, "", true, SendMessageRequest{E2EECiphertext: &ct}) {
		t.Fatal("expected matching encrypted replay to match")
	}
	if idempotencyMatches(alice, mallory, true, &ct, "", true, SendMessageRequest{E2EECiphertext: &ct}) {
		t.Fatal("expected different author to fail idempotencyMatches")
	}
	if idempotencyMatches(alice, alice, false, nil, "a", false, SendMessageRequest{Content: "b"}) {
		t.Fatal("expected different plaintext content to fail idempotencyMatches")
	}
}
