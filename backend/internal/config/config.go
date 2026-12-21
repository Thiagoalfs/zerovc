package config

import (
	"os"
	"regexp"
	"strings"
)

const DefaultAppURL = "https://zerovc.safiroko.xyz"

var UsernameRegex = regexp.MustCompile(`^[a-z0-9_]+$`)

// AppURL returns APP_URL without a trailing slash, falling back to DefaultAppURL.
func AppURL() string {
	if u := strings.TrimRight(strings.TrimSpace(os.Getenv("APP_URL")), "/"); u != "" {
		return u
	}
	return DefaultAppURL
}

// IsProduction reports whether APP_ENV is set to "production".
func IsProduction() bool {
	return strings.TrimSpace(os.Getenv("APP_ENV")) == "production"
}

// RequireEmailVerification controls whether newly registered accounts must verify their email.
// When REQUIRE_EMAIL_VERIFICATION is explicitly set, its boolean value wins.
// Otherwise, verification is disabled only when APP_ENV=local and RESEND_API_KEY is empty.
func RequireEmailVerification() bool {
	switch strings.ToLower(strings.TrimSpace(os.Getenv("REQUIRE_EMAIL_VERIFICATION"))) {
	case "false", "0", "no":
		return false
	case "true", "1", "yes":
		return true
	}

	isLocal := strings.EqualFold(strings.TrimSpace(os.Getenv("APP_ENV")), "local")
	hasResendKey := strings.TrimSpace(os.Getenv("RESEND_API_KEY")) != ""
	if isLocal && !hasResendKey {
		return false
	}
	return true
}
