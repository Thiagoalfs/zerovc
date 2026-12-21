package voice

import (
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"os"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/livekit/protocol/auth"
)

type LiveKitService struct {
	apiKey    string
	apiSecret string
	publicURL string
}

func NewLiveKitService(apiKey, apiSecret, publicURL string) *LiveKitService {
	return &LiveKitService{
		apiKey:    apiKey,
		apiSecret: apiSecret,
		publicURL: publicURL,
	}
}

func (s *LiveKitService) GenerateJoinToken(roomName string, userID uuid.UUID, username string, metadata string, canPublish bool) (string, error) {
	at := auth.NewAccessToken(s.apiKey, s.apiSecret)
	canSubscribe := true
	grant := &auth.VideoGrant{
		RoomJoin:       true,
		Room:           roomName,
		CanPublish:     &canPublish,
		CanSubscribe:   &canSubscribe, // always allow receiving other streams
		CanPublishData: &canPublish,   // for chat / data channel
	}

	at.AddGrant(grant).
		SetIdentity(userID.String()).
		SetName(username).
		SetMetadata(metadata).
		SetValidFor(24 * time.Hour)

	token, err := at.ToJWT()
	if err != nil {
		return "", fmt.Errorf("failed to generate LiveKit JWT token: %w", err)
	}

	return token, nil
}

func (s *LiveKitService) GenerateScreenShareToken(roomName string, userID uuid.UUID, username string, metadata string) (string, error) {
	at := auth.NewAccessToken(s.apiKey, s.apiSecret)
	canPublish := true
	canSubscribe := false
	grant := &auth.VideoGrant{
		RoomJoin:       true,
		Room:           roomName,
		CanPublish:     &canPublish,
		CanSubscribe:   &canSubscribe,
		CanPublishData: &canSubscribe,
	}

	at.AddGrant(grant).
		SetIdentity("screenshare:" + userID.String()).
		SetName(username).
		SetMetadata(metadata).
		SetValidFor(24 * time.Hour)

	token, err := at.ToJWT()
	if err != nil {
		return "", fmt.Errorf("failed to generate LiveKit screenshare JWT token: %w", err)
	}

	return token, nil
}

func (s *LiveKitService) GetPublicURL() string {
	return s.publicURL
}

// ResolvePublicURL returns the configured public LiveKit URL, or derives it from the
// incoming HTTP request when publicURL is empty or "auto" (useful for VPN/LAN self-hosting).
func (s *LiveKitService) ResolvePublicURL(r *http.Request) string {
	configured := strings.TrimSpace(s.publicURL)
	if configured != "" && !strings.EqualFold(configured, "auto") {
		return configured
	}

	scheme := "ws"
	if r != nil && (r.TLS != nil || strings.EqualFold(strings.TrimSpace(r.Header.Get("X-Forwarded-Proto")), "https")) {
		scheme = "wss"
	}

	host := "localhost"
	if r != nil {
		rawHost := strings.TrimSpace(r.Host)
		if rawHost != "" {
			if h, _, err := net.SplitHostPort(rawHost); err == nil {
				host = h
			} else {
				host = strings.Trim(rawHost, "[]")
			}
		}
	}

	port := strings.TrimSpace(os.Getenv("LIVEKIT_PUBLIC_PORT"))
	if port == "" {
		port = "7880"
	}

	return fmt.Sprintf("%s://%s", scheme, net.JoinHostPort(host, port))
}

// BuildLiveKitParticipantMetadata creates the standard JSON metadata payload for LiveKit voice/video participants.
// If isE2EE is true, e2ee_required: true and user_id are strictly injected.
// Optional deviceID can also be provided and included in the metadata.
func BuildLiveKitParticipantMetadata(avatarURL, displayName, username, customStatus string, userID uuid.UUID, isE2EE bool, deviceID ...string) []byte {
	metaMap := map[string]any{
		"avatar_url":    avatarURL,
		"display_name":  displayName,
		"username":      username,
		"custom_status": customStatus,
	}
	if isE2EE {
		metaMap["e2ee_required"] = true
		metaMap["user_id"] = userID.String()
	}
	if len(deviceID) > 0 && deviceID[0] != "" {
		metaMap["device_id"] = deviceID[0]
	}
	b, _ := json.Marshal(metaMap)
	return b
}
