package handlers

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"sort"
	"strings"
	"time"
	"unicode"

	"github.com/zerovc/zerovc/backend/internal/cache"
	"github.com/zerovc/zerovc/backend/internal/config"
)

type GameSearchResult struct {
	ID              int      `json:"id"`
	Name            string   `json:"name"`
	Slug            string   `json:"slug"`
	BackgroundImage string   `json:"background_image,omitempty"`
	IconURL         string   `json:"icon_url,omitempty"`
	Genres          []string `json:"genres,omitempty"`
	Platforms       []string `json:"platforms,omitempty"`
	Released        string   `json:"released,omitempty"`
	Rating          float64  `json:"rating,omitempty"`
}

type rawgSearchResponse struct {
	Count   int `json:"count"`
	Results []struct {
		ID              int     `json:"id"`
		Name            string  `json:"name"`
		Slug            string  `json:"slug"`
		BackgroundImage string  `json:"background_image"`
		Rating          float64 `json:"rating"`
		Released        string  `json:"released"`
		Genres          []struct {
			Name string `json:"name"`
		} `json:"genres"`
		Platforms []struct {
			Platform struct {
				Name string `json:"name"`
			} `json:"platform"`
		} `json:"platforms"`
	} `json:"results"`
}

type GameHandler struct {
	apiKey string
	client *http.Client
	cache  *cache.TTLCache[string, []GameSearchResult]
}

func NewGameHandler(apiKey string) *GameHandler {
	return &GameHandler{
		apiKey: strings.TrimSpace(apiKey),
		client: &http.Client{
			Timeout: 6 * time.Second,
		},
		cache: cache.NewTTLCache[string, []GameSearchResult](1000, 0),
	}
}

type steamSearchItem struct {
	AppID json.RawMessage `json:"appid"`
	Name  string          `json:"name"`
	Icon  string          `json:"icon"`
	Logo  string          `json:"logo"`
}

func normalizeGameTitle(s string) string {
	var b strings.Builder
	b.Grow(len(s))
	lastSpace := true
	for _, r := range strings.ToLower(s) {
		if r == '™' || r == '®' || r == '©' {
			continue
		}
		if unicode.IsLetter(r) || unicode.IsDigit(r) {
			b.WriteRune(r)
			lastSpace = false
		} else if !lastSpace {
			b.WriteByte(' ')
			lastSpace = true
		}
	}
	return strings.TrimSpace(b.String())
}

func findSteamIcon(name string, steamMatches map[string]string) string {
	norm := normalizeGameTitle(name)
	if norm == "" {
		return ""
	}
	if icon, ok := steamMatches[norm]; ok && icon != "" {
		return icon
	}
	return ""
}

func rankGameResults(query string, results []GameSearchResult) {
	normQuery := normalizeGameTitle(query)
	if normQuery == "" || len(results) <= 1 {
		return
	}
	score := func(name string) int {
		norm := normalizeGameTitle(name)
		if norm == normQuery {
			return 3
		}
		if strings.HasPrefix(norm, normQuery+" ") {
			return 2
		}
		if strings.Contains(norm, normQuery) {
			return 1
		}
		return 0
	}
	sort.SliceStable(results, func(i, j int) bool {
		return score(results[i].Name) > score(results[j].Name)
	})
}

func (h *GameHandler) SearchGames(w http.ResponseWriter, r *http.Request) {
	query := strings.TrimSpace(r.URL.Query().Get("q"))
	if query == "" {
		query = strings.TrimSpace(r.URL.Query().Get("search"))
	}

	w.Header().Set("Content-Type", "application/json")

	if query == "" {
		_ = json.NewEncoder(w).Encode([]GameSearchResult{})
		return
	}

	normQuery := strings.ToLower(query)

	// 1. Check in-memory cache
	if cached, found := h.cache.Get(normQuery); found {
		_ = json.NewEncoder(w).Encode(cached)
		return
	}

	ctx, cancel := context.WithTimeout(r.Context(), 5*time.Second)
	defer cancel()

	// 2. Query Steam Search dynamically for real-time game icons
	steamMatches := make(map[string]string)
	steamResults := make([]GameSearchResult, 0)

	userAgent := fmt.Sprintf("ZeroVC-App/1.0 (+%s)", config.AppURL())
	steamReq, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://steamcommunity.com/actions/SearchApps/"+url.PathEscape(query), nil)
	if err == nil {
		steamReq.Header.Set("User-Agent", userAgent)
		if sResp, sErr := h.client.Do(steamReq); sErr == nil {
			defer sResp.Body.Close()
			if sResp.StatusCode == http.StatusOK {
				var sItems []steamSearchItem
				if body, rErr := io.ReadAll(io.LimitReader(sResp.Body, 256*1024)); rErr == nil {
					if err := json.Unmarshal(body, &sItems); err == nil {
						for idx, item := range sItems {
							if item.Name != "" && item.Icon != "" {
								normName := normalizeGameTitle(item.Name)
								if normName != "" {
									if _, exists := steamMatches[normName]; !exists {
										steamMatches[normName] = item.Icon
									}
								}
								if idx < 10 {
									steamResults = append(steamResults, GameSearchResult{
										ID:              1000000 + idx,
										Name:            item.Name,
										Slug:            strings.ReplaceAll(normName, " ", "-"),
										BackgroundImage: item.Logo,
										IconURL:         item.Icon,
									})
								}
							}
						}
					}
				}
			}
		}
	}

	results := make([]GameSearchResult, 0)

	// Special-case iconic games: Minecraft with classic grass block
	if strings.Contains(normQuery, "minecraft") {
		results = append(results, GameSearchResult{
			ID:              999999,
			Name:            "Minecraft",
			Slug:            "minecraft",
			BackgroundImage: "/assets/minecraft.webp",
			IconURL:         "/assets/minecraft.webp",
			Genres:          []string{"Sandbox", "Survival", "Aventura"},
			Platforms:       []string{"PC", "Mac", "Linux", "Xbox", "PlayStation", "Nintendo Switch"},
			Released:        "2011-11-18",
			Rating:          4.8,
		})
	}

	// 4. Call RAWG API if key is present (search_precise avoids unrelated fuzzy hits like "Visual Studio Code" -> "Another Code")
	if h.apiKey != "" {
		rawgURL := fmt.Sprintf("https://api.rawg.io/api/games?key=%s&search=%s&search_precise=true&page_size=10",
			url.QueryEscape(h.apiKey),
			url.QueryEscape(query),
		)

		req, err := http.NewRequestWithContext(ctx, http.MethodGet, rawgURL, nil)
		if err == nil {
			req.Header.Set("User-Agent", userAgent)
			resp, err := h.client.Do(req)
			if err == nil {
				defer resp.Body.Close()
				if resp.StatusCode == http.StatusOK {
					bodyBytes, err := io.ReadAll(io.LimitReader(resp.Body, 512*1024))
					if err == nil {
						var rawgResp rawgSearchResponse
						if err := json.Unmarshal(bodyBytes, &rawgResp); err == nil {
							for _, item := range rawgResp.Results {
								var genres []string
								for _, g := range item.Genres {
									if g.Name != "" {
										genres = append(genres, g.Name)
									}
								}

								var platforms []string
								for _, p := range item.Platforms {
									if p.Platform.Name != "" {
										platforms = append(platforms, p.Platform.Name)
									}
								}

								// Resolve square icon dynamically from Steam match if available, fallback to RAWG background
								resolvedIcon := findSteamIcon(item.Name, steamMatches)
								if resolvedIcon == "" {
									resolvedIcon = item.BackgroundImage
								}

								// Check if already in results
								exists := false
								for _, existing := range results {
									if strings.EqualFold(existing.Name, item.Name) {
										exists = true
										break
									}
								}

								if !exists {
									results = append(results, GameSearchResult{
										ID:              item.ID,
										Name:            item.Name,
										Slug:            item.Slug,
										BackgroundImage: item.BackgroundImage,
										IconURL:         resolvedIcon,
										Genres:          genres,
										Platforms:       platforms,
										Released:        item.Released,
										Rating:          item.Rating,
									})
								}
							}
						}
					}
				}
			}
		}
	}

	// 5. If RAWG gave no results, append Steam search results
	if len(results) == 0 {
		results = steamResults
	}

	rankGameResults(query, results)

	// 6. Save in cache (24 hours TTL, hard cap at 1000 items)
	h.cache.Set(normQuery, results, 24*time.Hour)

	_ = json.NewEncoder(w).Encode(results)
}
