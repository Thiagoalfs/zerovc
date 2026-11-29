package config

import "testing"

func TestConfigHelpers(t *testing.T) {
	t.Setenv("APP_URL", "")
	if got := AppURL(); got != DefaultAppURL {
		t.Fatalf("AppURL() = %q, want %q", got, DefaultAppURL)
	}
	t.Setenv("APP_URL", " https://custom.example/ ")
	if got := AppURL(); got != "https://custom.example" {
		t.Fatalf("AppURL() = %q, want %q", got, "https://custom.example")
	}

	t.Setenv("APP_ENV", "")
	if IsProduction() {
		t.Fatal("expected IsProduction() false when APP_ENV empty")
	}
	t.Setenv("APP_ENV", "production")
	if !IsProduction() {
		t.Fatal("expected IsProduction() true when APP_ENV=production")
	}

	if IsTurnstileSecretConfigured("") || IsTurnstileSecretConfigured("sua_turnstile_secret_key_aqui") || IsTurnstileSecretConfigured("your_key") {
		t.Fatal("expected placeholder secret keys to be treated as unconfigured")
	}
	if !IsTurnstileSecretConfigured("0x4AAAAAAA_real_secret") {
		t.Fatal("expected real secret key to be configured")
	}
	if IsTurnstileSiteKeyConfigured("") || IsTurnstileSiteKeyConfigured("sua_turnstile_site_key_aqui") {
		t.Fatal("expected placeholder site keys to be treated as unconfigured")
	}
	if !IsTurnstileSiteKeyConfigured("0x4AAAAAAA_real_site") {
		t.Fatal("expected real site key to be configured")
	}
}
