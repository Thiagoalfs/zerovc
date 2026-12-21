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

func TestRequireEmailVerification(t *testing.T) {
	tests := []struct {
		name     string
		explicit string
		appEnv   string
		resend   string
		want     bool
	}{
		{name: "explicit false", explicit: "false", appEnv: "production", resend: "re_123", want: false},
		{name: "explicit 0", explicit: "0", appEnv: "production", resend: "", want: false},
		{name: "explicit no", explicit: " NO ", appEnv: "production", resend: "re_123", want: false},
		{name: "explicit true in local", explicit: "true", appEnv: "local", resend: "", want: true},
		{name: "explicit 1", explicit: "1", appEnv: "local", resend: "", want: true},
		{name: "explicit yes", explicit: "Yes", appEnv: "local", resend: "", want: true},
		{name: "unset local without resend", explicit: "", appEnv: "local", resend: "", want: false},
		{name: "unset local with resend", explicit: "", appEnv: "local", resend: "re_123", want: true},
		{name: "unset production without resend", explicit: "", appEnv: "production", resend: "", want: true},
		{name: "unset empty without resend", explicit: "", appEnv: "", resend: "", want: true},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("REQUIRE_EMAIL_VERIFICATION", tc.explicit)
			t.Setenv("APP_ENV", tc.appEnv)
			t.Setenv("RESEND_API_KEY", tc.resend)
			if got := RequireEmailVerification(); got != tc.want {
				t.Fatalf("RequireEmailVerification() = %v, want %v", got, tc.want)
			}
		})
	}
}
