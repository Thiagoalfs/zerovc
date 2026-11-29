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

// IsTurnstileSecretConfigured reports whether a non-placeholder Turnstile secret key is set.
func IsTurnstileSecretConfigured(secretKey string) bool {
	s := strings.TrimSpace(secretKey)
	return s != "" &&
		s != "sua_turnstile_secret_key_aqui" &&
		s != "your_turnstile_secret_key_here" &&
		!strings.HasPrefix(s, "sua_") &&
		!strings.HasPrefix(s, "your_")
}

// IsTurnstileSiteKeyConfigured reports whether a non-placeholder Turnstile site key is set.
func IsTurnstileSiteKeyConfigured(siteKey string) bool {
	s := strings.TrimSpace(siteKey)
	return s != "" &&
		s != "sua_turnstile_site_key_aqui" &&
		!strings.HasPrefix(s, "sua_")
}
