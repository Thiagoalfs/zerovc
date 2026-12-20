package handlers

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/go-chi/chi/v5"
)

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
	if strings.Contains(body, "/desktop-auth") {
		t.Fatal("download page should not link to removed /desktop-auth route")
	}
}

func TestInviteServeInvitePage(t *testing.T) {
	h := &InviteHandler{}
	req := httptest.NewRequest(http.MethodGet, "/invite/abc1234567", nil)
	rctx := chi.NewRouteContext()
	rctx.URLParams.Add("code", "abc1234567")
	req = req.WithContext(context.WithValue(req.Context(), chi.RouteCtxKey, rctx))
	rec := httptest.NewRecorder()

	h.ServeInvitePage(rec, req)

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
	for _, expected := range []string{
		`property="og:title"`,
		`property="og:description"`,
		`property="og:image"`,
		`href="zerovc://invite/abc1234567"`,
		`href="/download"`,
		"Abrir no ZeroVC",
	} {
		if !strings.Contains(body, expected) {
			t.Fatalf("expected %q in invite page HTML", expected)
		}
	}
}

func TestRenderInvitePageHTML_WithGuildMetaAndEscaping(t *testing.T) {
	icon := "/assets/guild/icon_test.png"
	htmlOut := renderInvitePageHTML("code<1>", "https://zerovc.example", `Squad <"VIP">`, &icon, 42, true)

	if !strings.Contains(htmlOut, "Squad &lt;&#34;VIP&#34;&gt; | Convite ZeroVC") {
		t.Fatal("expected escaped guild name in page title")
	}
	if !strings.Contains(htmlOut, "https://zerovc.example/assets/guild/icon_test.png") {
		t.Fatal("expected absolute og:image URL for guild icon")
	}
	if !strings.Contains(htmlOut, "42 membros") {
		t.Fatal("expected member count in rendered HTML")
	}
	if !strings.Contains(htmlOut, `zerovc://invite/code%3C1%3E`) {
		t.Fatal("expected escaped deep link in rendered HTML")
	}
}
