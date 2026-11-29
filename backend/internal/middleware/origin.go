package middleware

import (
	"strings"

	"github.com/zerovc/zerovc/backend/internal/config"
)

// IsAllowedOrigin validates HTTP/WebSocket Origin headers across CORS, Gateway, and Logout.
func IsAllowedOrigin(origin string) bool {
	origin = strings.TrimSpace(origin)
	if origin == "" {
		return true
	}

	switch origin {
	case config.DefaultAppURL,
		"http://tauri.localhost",
		"https://tauri.localhost",
		"tauri://localhost":
		return true
	case "http://localhost:5173":
		return !config.IsProduction()
	}

	return origin == config.AppURL()
}
