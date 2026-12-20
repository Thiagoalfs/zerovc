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
}
