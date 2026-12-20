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
