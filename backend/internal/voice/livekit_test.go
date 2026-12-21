package voice

import (
	"crypto/tls"
	"net/http"
	"testing"

	"github.com/google/uuid"
	"github.com/livekit/protocol/auth"
)

func TestGenerateJoinToken_CanSubscribeAlwaysTrueWhenCannotPublish(t *testing.T) {
	const apiKey = "devkey"
	const apiSecret = "secret_key_for_livekit_testing_32bytes"
	svc := NewLiveKitService(apiKey, apiSecret, "ws://localhost:7880")

	token, err := svc.GenerateJoinToken("room-1", uuid.New(), "muted_user", `{}`, false)
	if err != nil {
		t.Fatalf("GenerateJoinToken failed: %v", err)
	}

	verifier, err := auth.ParseAPIToken(token)
	if err != nil {
		t.Fatalf("ParseAPIToken failed: %v", err)
	}

	grants, err := verifier.Verify(apiSecret)
	if err != nil {
		t.Fatalf("Verify failed: %v", err)
	}

	if grants.Video == nil {
		t.Fatal("expected Video grants to be present")
	}
	if grants.Video.CanPublish == nil || *grants.Video.CanPublish {
		t.Fatalf("expected CanPublish=false, got %v", grants.Video.CanPublish)
	}
	if grants.Video.CanSubscribe == nil || !*grants.Video.CanSubscribe {
		t.Fatalf("expected CanSubscribe=true even when canPublish=false, got %v", grants.Video.CanSubscribe)
	}
	if grants.Video.CanPublishData == nil || *grants.Video.CanPublishData {
		t.Fatalf("expected CanPublishData=false when canPublish=false, got %v", grants.Video.CanPublishData)
	}
}

func TestResolvePublicURL(t *testing.T) {
	t.Run("explicit URL overrides auto detection", func(t *testing.T) {
		svc := NewLiveKitService("k", "s", "wss://livekit.example.com")
		req, _ := http.NewRequest(http.MethodGet, "http://26.10.20.30:8080/api/channels/1/join-voice", nil)
		if got := svc.ResolvePublicURL(req); got != "wss://livekit.example.com" {
			t.Fatalf("got %q, want %q", got, "wss://livekit.example.com")
		}
	})

	t.Run("auto derives ws from ipv4 host", func(t *testing.T) {
		t.Setenv("LIVEKIT_PUBLIC_PORT", "")
		svc := NewLiveKitService("k", "s", "auto")
		req, _ := http.NewRequest(http.MethodGet, "http://26.10.20.30:8080/", nil)
		if got := svc.ResolvePublicURL(req); got != "ws://26.10.20.30:7880" {
			t.Fatalf("got %q, want %q", got, "ws://26.10.20.30:7880")
		}
	})

	t.Run("auto derives wss from forwarded proto", func(t *testing.T) {
		t.Setenv("LIVEKIT_PUBLIC_PORT", "")
		svc := NewLiveKitService("k", "s", "auto")
		req, _ := http.NewRequest(http.MethodGet, "http://26.10.20.30/", nil)
		req.Header.Set("X-Forwarded-Proto", "https")
		if got := svc.ResolvePublicURL(req); got != "wss://26.10.20.30:7880" {
			t.Fatalf("got %q, want %q", got, "wss://26.10.20.30:7880")
		}
	})

	t.Run("auto preserves ipv6 brackets and custom port", func(t *testing.T) {
		t.Setenv("LIVEKIT_PUBLIC_PORT", "7990")
		svc := NewLiveKitService("k", "s", "auto")
		req, _ := http.NewRequest(http.MethodGet, "http://[fd00::1]:8080/", nil)
		if got := svc.ResolvePublicURL(req); got != "ws://[fd00::1]:7990" {
			t.Fatalf("got %q, want %q", got, "ws://[fd00::1]:7990")
		}
	})

	t.Run("empty uses tls scheme", func(t *testing.T) {
		t.Setenv("LIVEKIT_PUBLIC_PORT", "")
		svc := NewLiveKitService("k", "s", "")
		req, _ := http.NewRequest(http.MethodGet, "https://26.10.20.30:8080/", nil)
		req.TLS = &tls.ConnectionState{}
		if got := svc.ResolvePublicURL(req); got != "wss://26.10.20.30:7880" {
			t.Fatalf("got %q, want %q", got, "wss://26.10.20.30:7880")
		}
	})
}
