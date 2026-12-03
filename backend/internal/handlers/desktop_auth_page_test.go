package handlers

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestDesktopAuthValidateLoopbackCallback(t *testing.T) {
	tests := []struct {
		name      string
		raw       string
		wantOK    bool
		wantValue string
	}{
		{
			name:      "valid loopback callback",
			raw:       "http://127.0.0.1:54321/oauth-callback",
			wantOK:    true,
			wantValue: "http://127.0.0.1:54321/oauth-callback",
		},
		{
			name:      "valid loopback callback with port 1",
			raw:       "http://127.0.0.1:1/cb",
			wantOK:    true,
			wantValue: "http://127.0.0.1:1/cb",
		},
		{
			name:      "valid loopback callback with port 65535",
			raw:       "http://127.0.0.1:65535/oauth-callback",
			wantOK:    true,
			wantValue: "http://127.0.0.1:65535/oauth-callback",
		},
		{
			name:   "reject https external domain",
			raw:    "https://evil.com",
			wantOK: false,
		},
		{
			name:   "reject subdomain spoofing 127.0.0.1.evil.com",
			raw:    "http://127.0.0.1.evil.com:80/",
			wantOK: false,
		},
		{
			name:   "reject javascript URI",
			raw:    "javascript:alert(1)",
			wantOK: false,
		},
		{
			name:   "reject localhost",
			raw:    "http://localhost:80/",
			wantOK: false,
		},
		{
			name:   "reject missing port",
			raw:    "http://127.0.0.1/oauth-callback",
			wantOK: false,
		},
		{
			name:   "reject port 0",
			raw:    "http://127.0.0.1:0/oauth-callback",
			wantOK: false,
		},
		{
			name:   "reject port above 65535",
			raw:    "http://127.0.0.1:65536/oauth-callback",
			wantOK: false,
		},
		{
			name:   "reject https loopback",
			raw:    "https://127.0.0.1:54321/oauth-callback",
			wantOK: false,
		},
		{
			name:   "reject userinfo in URL",
			raw:    "http://user@127.0.0.1:54321/oauth-callback",
			wantOK: false,
		},
		{
			name:   "reject empty",
			raw:    "",
			wantOK: false,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			got, ok := validateLoopbackCallback(tc.raw)
			if ok != tc.wantOK {
				t.Fatalf("validateLoopbackCallback(%q) ok = %v, want %v (got=%q)", tc.raw, ok, tc.wantOK, got)
			}
			if tc.wantOK && got != tc.wantValue {
				t.Fatalf("validateLoopbackCallback(%q) = %q, want %q", tc.raw, got, tc.wantValue)
			}
		})
	}
}

func TestDesktopAuthSanitizeState(t *testing.T) {
	if got := sanitizeDesktopAuthState("abc-123_XYZ"); got != "abc-123_XYZ" {
		t.Fatalf("expected valid state preserved, got %q", got)
	}
	if got := sanitizeDesktopAuthState("<script>alert(1)</script>"); got != "scriptalert1script" {
		t.Fatalf("expected dangerous chars stripped, got %q", got)
	}
	long := strings.Repeat("a", 200)
	if got := sanitizeDesktopAuthState(long); len(got) != 128 {
		t.Fatalf("expected state capped at 128 chars, got len %d", len(got))
	}
}

func TestDesktopAuthServeDesktopAuthPage(t *testing.T) {
	t.Setenv("TURNSTILE_SITE_KEY", "1x00000000000000000000AA")
	t.Setenv("TURNSTILE_SECRET_KEY", "1x0000000000000000000000000000000AA")

	h := &AuthHandler{}
	req := httptest.NewRequest(http.MethodGet, "/desktop-auth?callback=http://127.0.0.1:54321/oauth-callback&state=st_123&mode=register", nil)
	rec := httptest.NewRecorder()

	h.ServeDesktopAuthPage(rec, req)

	if rec.Code != http.StatusOK {
		t.Fatalf("expected status 200, got %d", rec.Code)
	}
	if ct := rec.Header().Get("Content-Type"); !strings.Contains(ct, "text/html") {
		t.Fatalf("expected text/html Content-Type, got %q", ct)
	}
	if xfo := rec.Header().Get("X-Frame-Options"); xfo != "DENY" {
		t.Fatalf("expected X-Frame-Options: DENY, got %q", xfo)
	}
	if xcto := rec.Header().Get("X-Content-Type-Options"); xcto != "nosniff" {
		t.Fatalf("expected X-Content-Type-Options: nosniff, got %q", xcto)
	}
	if cc := rec.Header().Get("Cache-Control"); cc != "no-store" {
		t.Fatalf("expected Cache-Control: no-store, got %q", cc)
	}
	if csp := rec.Header().Get("Content-Security-Policy"); csp != "frame-ancestors 'none'; object-src 'none'; base-uri 'self'" {
		t.Fatalf("expected strict Content-Security-Policy header, got %q", csp)
	}

	body := rec.Body.String()
	if !strings.Contains(body, "https://challenges.cloudflare.com/turnstile/v0/api.js") {
		t.Fatal("expected Cloudflare Turnstile script tag in response HTML")
	}
	if !strings.Contains(body, "/api/auth/desktop-code") || !strings.Contains(body, "X-CSRF-Token") {
		t.Fatal("expected desktop-code exchange and X-CSRF-Token handling in response HTML")
	}

	// Verify embedded JSON config contains validated callback/state/mode and Turnstile config
	startTag := `<script id="desktop-auth-config" type="application/json">`
	endTag := `</script>`
	startIdx := strings.Index(body, startTag)
	if startIdx == -1 {
		t.Fatal("missing desktop-auth-config JSON script element")
	}
	rest := body[startIdx+len(startTag):]
	endIdx := strings.Index(rest, endTag)
	if endIdx == -1 {
		t.Fatal("unclosed desktop-auth-config JSON script element")
	}

	var cfg desktopAuthPageConfig
	if err := json.Unmarshal([]byte(rest[:endIdx]), &cfg); err != nil {
		t.Fatalf("failed to decode embedded JSON config: %v", err)
	}
	if cfg.Callback != "http://127.0.0.1:54321/oauth-callback" {
		t.Fatalf("expected validated callback in JSON config, got %q", cfg.Callback)
	}
	if cfg.State != "st_123" {
		t.Fatalf("expected state st_123, got %q", cfg.State)
	}
	if cfg.Mode != "register" {
		t.Fatalf("expected mode register, got %q", cfg.Mode)
	}
	if !cfg.TurnstileEnabled || cfg.TurnstileSiteKey != "1x00000000000000000000AA" {
		t.Fatalf("expected Turnstile config enabled with site key, got %+v", cfg)
	}
}

func TestDesktopAuthServeDesktopAuthPage_RejectsInvalidCallbackAndXSSState(t *testing.T) {
	h := &AuthHandler{}
	req := httptest.NewRequest(http.MethodGet, "/desktop-auth?callback=https://evil.com/steal&state=%3Cscript%3Ealert(1)%3C/script%3E", nil)
	rec := httptest.NewRecorder()

	h.ServeDesktopAuthPage(rec, req)

	if rec.Code != http.StatusOK {
		t.Fatalf("expected status 200, got %d", rec.Code)
	}

	body := rec.Body.String()
	if strings.Contains(body, "https://evil.com") {
		t.Fatal("invalid callback must not appear in rendered HTML")
	}
	if strings.Contains(body, "<script>alert(1)</script>") {
		t.Fatal("unsanitized script tag must not appear in rendered HTML")
	}
}

func TestDesktopAuthServeDesktopAuthPage_EscapesScriptTagInCallback(t *testing.T) {
	h := &AuthHandler{}
	req := httptest.NewRequest(http.MethodGet, "/desktop-auth?callback=http://127.0.0.1:54321/%3C/script%3E%3Cscript%3Ealert(1)%3C/script%3E", nil)
	rec := httptest.NewRecorder()

	h.ServeDesktopAuthPage(rec, req)

	if rec.Code != http.StatusOK {
		t.Fatalf("expected status 200, got %d", rec.Code)
	}

	body := rec.Body.String()
	if strings.Contains(body, "</script><script>alert(1)</script>") {
		t.Fatal("unescaped </script><script>alert(1)</script> must not appear in rendered HTML")
	}

	startTag := `<script id="desktop-auth-config" type="application/json">`
	endTag := `</script>`
	startIdx := strings.Index(body, startTag)
	if startIdx == -1 {
		t.Fatal("missing desktop-auth-config JSON script element")
	}
	rest := body[startIdx+len(startTag):]
	endIdx := strings.Index(rest, endTag)
	if endIdx == -1 {
		t.Fatal("unclosed desktop-auth-config JSON script element")
	}
	rawJSON := rest[:endIdx]
	if strings.Contains(rawJSON, "<") || strings.Contains(rawJSON, ">") {
		t.Fatalf("expected json.Marshal to escape < and > inside script JSON, got %q", rawJSON)
	}

	var cfg desktopAuthPageConfig
	if err := json.Unmarshal([]byte(rawJSON), &cfg); err != nil {
		t.Fatalf("failed to decode embedded JSON config: %v", err)
	}
	if !strings.HasPrefix(cfg.Callback, "http://127.0.0.1:54321/") {
		t.Fatalf("expected validated loopback callback prefix, got %q", cfg.Callback)
	}
}

func TestDownloadServeDownloadPage(t *testing.T) {
	h := &AuthHandler{}
	req := httptest.NewRequest(http.MethodGet, "/download", nil)
	rec := httptest.NewRecorder()

	h.ServeDownloadPage(rec, req)

	if rec.Code != http.StatusOK {
		t.Fatalf("expected status 200, got %d", rec.Code)
	}
	if ct := rec.Header().Get("Content-Type"); !strings.Contains(ct, "text/html") {
		t.Fatalf("expected text/html Content-Type, got %q", ct)
	}
	if xfo := rec.Header().Get("X-Frame-Options"); xfo != "DENY" {
		t.Fatalf("expected X-Frame-Options: DENY, got %q", xfo)
	}

	body := rec.Body.String()
	expectedLinks := []string{
		"/downloads/ZeroVC-Setup.exe",
		"/downloads/ZeroVC.AppImage",
		"/downloads/ZeroVC.deb",
		"/downloads/ZeroVC.rpm",
		"/downloads/ZeroVC.pacman",
		"/downloads/ZeroVC.apk",
	}
	for _, link := range expectedLinks {
		if !strings.Contains(body, link) {
			t.Fatalf("expected download link %q in HTML response", link)
		}
	}
}
