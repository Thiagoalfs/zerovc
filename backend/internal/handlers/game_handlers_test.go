package handlers

import "testing"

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
