package handlers

import (
	"bytes"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"testing"
)

func makePNGBytes(t *testing.T, w, h int) []byte {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	var buf bytes.Buffer
	if err := png.Encode(&buf, img); err != nil {
		t.Fatalf("failed to encode test png: %v", err)
	}
	return buf.Bytes()
}

func TestGameTitleNormalizationAndSteamMatch(t *testing.T) {
	if got := normalizeGameTitle("Counter-Strike 2™"); got != "counter strike 2" {
		t.Fatalf("unexpected normalization: %q", got)
	}
	if got := normalizeGameTitle("ELDEN RING®"); got != "elden ring" {
		t.Fatalf("unexpected normalization: %q", got)
	}

	steam := map[string]string{
		normalizeGameTitle("Another Code: Recollection"): "https://steam/another-code.jpg",
		normalizeGameTitle("Counter-Strike 2"):           "https://steam/cs2.jpg",
	}

	if icon := findSteamIcon("Visual Studio Code", steam); icon != "" {
		t.Fatalf("expected no Steam match for Visual Studio Code, got %q", icon)
	}
	if icon := findSteamIcon("Counter-Strike 2™", steam); icon != "https://steam/cs2.jpg" {
		t.Fatalf("expected exact normalized Steam match for CS2, got %q", icon)
	}
}

func TestGameRankResultsPrioritizesExactMatch(t *testing.T) {
	results := []GameSearchResult{
		{Name: "Elden Ring: Shadow of the Erdtree"},
		{Name: "Some Random Ring Game"},
		{Name: "ELDEN RING"},
	}

	rankGameResults("Elden Ring", results)

	if results[0].Name != "ELDEN RING" {
		t.Fatalf("expected exact match first, got %q", results[0].Name)
	}
	if results[1].Name != "Elden Ring: Shadow of the Erdtree" {
		t.Fatalf("expected prefix match second, got %q", results[1].Name)
	}
}

func TestGameITunesStrictMatch(t *testing.T) {
	items := []itunesSearchItem{
		{TrackName: "Guide for Roblox Skins", ArtworkUrl512: "https://itunes/guide.jpg"},
		{TrackName: "Roblox", ArtworkUrl100: "https://itunes/100x100bb.jpg"},
	}

	name, icon := pickBestITunesIcon("Roblox", items)
	if name != "Roblox" || icon != "https://itunes/512x512bb.jpg" {
		t.Fatalf("expected upgraded Roblox icon, got name=%q icon=%q", name, icon)
	}

	// Ensure unrelated apps are rejected
	if _, bad := pickBestITunesIcon("Visual Studio Code", items); bad != "" {
		t.Fatalf("expected no match for Visual Studio Code, got %q", bad)
	}
}

func TestGameValidateSquareImageBytes(t *testing.T) {
	square := makePNGBytes(t, 512, 512)
	if !validateSquareImageBytes(square) {
		t.Fatalf("expected 512x512 PNG to pass square logo validation")
	}

	wide := makePNGBytes(t, 1280, 720)
	if validateSquareImageBytes(wide) {
		t.Fatalf("expected 1280x720 16:9 screenshot to be rejected")
	}

	tiny := makePNGBytes(t, 16, 16)
	if validateSquareImageBytes(tiny) {
		t.Fatalf("expected 16x16 tiny image to be rejected")
	}
}

func TestGameSaveSquareIconToDisk(t *testing.T) {
	dir := t.TempDir()
	square := makePNGBytes(t, 256, 256)

	internalURL, ok := saveSquareIconBytesToDisk(dir, "roblox", square)
	if !ok || internalURL != "/assets/activity_icons/roblox.png" {
		t.Fatalf("expected /assets/activity_icons/roblox.png, got ok=%v url=%q", ok, internalURL)
	}
	if _, err := os.Stat(filepath.Join(dir, "roblox.png")); err != nil {
		t.Fatalf("expected icon file on disk, got err=%v", err)
	}

	// 16:9 screenshot must be rejected and not written
	wide := makePNGBytes(t, 1280, 720)
	if _, ok := saveSquareIconBytesToDisk(dir, "wide game", wide); ok {
		t.Fatalf("expected 16:9 image to be rejected")
	}
}
