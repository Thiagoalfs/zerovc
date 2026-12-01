package handlers

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"image"
	_ "image/gif"
	_ "image/jpeg"
	_ "image/png"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
	"unicode"

	"github.com/zerovc/zerovc/backend/internal/cache"
	"github.com/zerovc/zerovc/backend/internal/config"
	"github.com/zerovc/zerovc/backend/internal/database"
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

type ActivityIconResult struct {
	Name     string `json:"name"`
	IconURL  string `json:"icon_url,omitempty"`
	Source   string `json:"source,omitempty"`
	Verified bool   `json:"verified"`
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

type itunesSearchItem struct {
	TrackName     string `json:"trackName"`
	ArtworkUrl512 string `json:"artworkUrl512"`
	ArtworkUrl100 string `json:"artworkUrl100"`
}

type itunesSearchResponse struct {
	ResultCount int                `json:"resultCount"`
	Results     []itunesSearchItem `json:"results"`
}

type GameHandler struct {
	db       *database.DB
	apiKey   string
	iconsDir string
	client   *http.Client
	cache    *cache.TTLCache[string, []GameSearchResult]
}

func NewGameHandler(db *database.DB, apiKey string, uploadDir string) *GameHandler {
	iconsDir := ""
	if strings.TrimSpace(uploadDir) != "" {
		iconsDir = filepath.Join(uploadDir, "activity_icons")
		_ = os.MkdirAll(iconsDir, 0755)
	}
	return &GameHandler{
		db:       db,
		apiKey:   strings.TrimSpace(apiKey),
		iconsDir: iconsDir,
		client: &http.Client{
			Timeout: 6 * time.Second,
		},
		cache: cache.NewTTLCache[string, []GameSearchResult](200, 0),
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

func upgradeITunesArtwork(item itunesSearchItem) string {
	if u := strings.TrimSpace(item.ArtworkUrl512); u != "" {
		return u
	}
	u := strings.TrimSpace(item.ArtworkUrl100)
	if u == "" {
		return ""
	}
	return strings.Replace(u, "100x100bb", "512x512bb", 1)
}

func pickBestITunesIcon(query string, items []itunesSearchItem) (string, string) {
	normQuery := normalizeGameTitle(query)
	if normQuery == "" || len(items) == 0 {
		return "", ""
	}

	// 1. Exact normalized title match
	for _, item := range items {
		art := upgradeITunesArtwork(item)
		if art == "" {
			continue
		}
		if normalizeGameTitle(item.TrackName) == normQuery {
			return item.TrackName, art
		}
	}

	// 2. Strict token overlap (all query tokens present, Jaccard >= 0.75)
	queryTokens := strings.Fields(normQuery)
	if len(queryTokens) == 0 {
		return "", ""
	}
	querySet := make(map[string]struct{}, len(queryTokens))
	for _, t := range queryTokens {
		querySet[t] = struct{}{}
	}

	bestScore := 0.0
	bestName := ""
	bestArt := ""

	for _, item := range items {
		art := upgradeITunesArtwork(item)
		if art == "" {
			continue
		}
		normCand := normalizeGameTitle(item.TrackName)
		if normCand == "" {
			continue
		}
		candTokens := strings.Fields(normCand)
		candSet := make(map[string]struct{}, len(candTokens))
		for _, t := range candTokens {
			candSet[t] = struct{}{}
		}

		allPresent := true
		for t := range querySet {
			if _, ok := candSet[t]; !ok {
				allPresent = false
				break
			}
		}
		if !allPresent {
			continue
		}

		jaccard := float64(len(querySet)) / float64(len(candSet))
		if jaccard >= 0.75 && jaccard > bestScore {
			bestScore = jaccard
			bestName = item.TrackName
			bestArt = art
		}
	}

	return bestName, bestArt
}

func detectSquareImageFormat(data []byte) (string, bool) {
	if len(data) < 16 {
		return "", false
	}
	cfg, format, err := image.DecodeConfig(bytes.NewReader(data))
	if err != nil || cfg.Width < 32 || cfg.Height < 32 {
		return "", false
	}
	ratio := float64(cfg.Width) / float64(cfg.Height)
	if ratio < 0.80 || ratio > 1.25 {
		return "", false
	}
	switch format {
	case "jpeg":
		return ".jpg", true
	case "png":
		return ".png", true
	case "gif":
		return ".gif", true
	default:
		return "", false
	}
}

func validateSquareImageBytes(data []byte) bool {
	_, ok := detectSquareImageFormat(data)
	return ok
}

func safeIconSlug(normName string) string {
	var b strings.Builder
	for _, r := range normName {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') {
			b.WriteRune(r)
		} else if r == ' ' {
			b.WriteByte('-')
		}
		if b.Len() >= 80 {
			break
		}
	}
	return strings.Trim(b.String(), "-")
}

func saveSquareIconBytesToDisk(iconsDir, normName string, data []byte) (string, bool) {
	ext, ok := detectSquareImageFormat(data)
	if !ok || iconsDir == "" {
		return "", false
	}
	slug := safeIconSlug(normName)
	if slug == "" {
		return "", false
	}
	if err := os.MkdirAll(iconsDir, 0755); err != nil {
		return "", false
	}
	filename := slug + ext
	targetPath := filepath.Join(iconsDir, filename)
	tmpPath := targetPath + ".tmp"
	if err := os.WriteFile(tmpPath, data, 0644); err != nil {
		return "", false
	}
	if err := os.Rename(tmpPath, targetPath); err != nil {
		_ = os.Remove(tmpPath)
		return "", false
	}
	return "/assets/activity_icons/" + filename, true
}

func (h *GameHandler) downloadAndSaveSquareIcon(ctx context.Context, normName, imageURL string) (string, bool) {
	if imageURL == "" {
		return "", false
	}
	if strings.HasPrefix(imageURL, "/assets/") {
		return imageURL, true
	}
	if !strings.HasPrefix(imageURL, "https://") && !strings.HasPrefix(imageURL, "http://") {
		return "", false
	}

	reqCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()

	req, err := http.NewRequestWithContext(reqCtx, http.MethodGet, imageURL, nil)
	if err != nil {
		return "", false
	}
	req.Header.Set("User-Agent", fmt.Sprintf("ZeroVC-App/1.0 (+%s)", config.AppURL()))

	resp, err := h.client.Do(req)
	if err != nil {
		return "", false
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return "", false
	}
	// Cap icon download at 2 MB
	data, err := io.ReadAll(io.LimitReader(resp.Body, 2*1024*1024))
	if err != nil {
		return "", false
	}
	return saveSquareIconBytesToDisk(h.iconsDir, normName, data)
}

func (h *GameHandler) fetchSteamApps(ctx context.Context, query string) (map[string]string, []GameSearchResult) {
	steamMatches := make(map[string]string)
	steamResults := make([]GameSearchResult, 0)

	userAgent := fmt.Sprintf("ZeroVC-App/1.0 (+%s)", config.AppURL())
	steamReq, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://steamcommunity.com/actions/SearchApps/"+url.PathEscape(query), nil)
	if err != nil {
		return steamMatches, steamResults
	}
	steamReq.Header.Set("User-Agent", userAgent)
	sResp, sErr := h.client.Do(steamReq)
	if sErr != nil {
		return steamMatches, steamResults
	}
	defer sResp.Body.Close()

	if sResp.StatusCode != http.StatusOK {
		return steamMatches, steamResults
	}

	var sItems []steamSearchItem
	body, rErr := io.ReadAll(io.LimitReader(sResp.Body, 256*1024))
	if rErr != nil || json.Unmarshal(body, &sItems) != nil {
		return steamMatches, steamResults
	}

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

	return steamMatches, steamResults
}

func (h *GameHandler) searchITunesIcon(ctx context.Context, query string) (string, string) {
	reqCtx, cancel := context.WithTimeout(ctx, 4*time.Second)
	defer cancel()

	endpoint := fmt.Sprintf(
		"https://itunes.apple.com/search?term=%s&entity=software&limit=8",
		url.QueryEscape(query),
	)
	req, err := http.NewRequestWithContext(reqCtx, http.MethodGet, endpoint, nil)
	if err != nil {
		return "", ""
	}
	req.Header.Set("User-Agent", fmt.Sprintf("ZeroVC-App/1.0 (+%s)", config.AppURL()))

	resp, err := h.client.Do(req)
	if err != nil {
		return "", ""
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return "", ""
	}

	body, err := io.ReadAll(io.LimitReader(resp.Body, 256*1024))
	if err != nil {
		return "", ""
	}

	var parsed itunesSearchResponse
	if err := json.Unmarshal(body, &parsed); err != nil {
		return "", ""
	}

	return pickBestITunesIcon(query, parsed.Results)
}

func (h *GameHandler) dbLookupActivityIcon(ctx context.Context, normName string) (ActivityIconResult, bool) {
	if h.db == nil || h.db.Pool == nil || normName == "" {
		return ActivityIconResult{}, false
	}
	var res ActivityIconResult
	err := h.db.Pool.QueryRow(
		ctx,
		`SELECT display_name, icon_url, source, verified FROM activity_icons WHERE normalized_name = $1`,
		normName,
	).Scan(&res.Name, &res.IconURL, &res.Source, &res.Verified)
	if err != nil || res.IconURL == "" {
		return ActivityIconResult{}, false
	}
	return res, true
}

func (h *GameHandler) dbSaveActivityIcon(ctx context.Context, normName string, res ActivityIconResult) {
	if h.db == nil || h.db.Pool == nil || normName == "" || res.IconURL == "" {
		return
	}
	_, _ = h.db.Pool.Exec(
		ctx,
		`INSERT INTO activity_icons (normalized_name, display_name, icon_url, source, verified, updated_at)
		 VALUES ($1, $2, $3, $4, $5, CURRENT_TIMESTAMP)
		 ON CONFLICT (normalized_name) DO UPDATE
		 SET display_name = EXCLUDED.display_name,
		     icon_url = EXCLUDED.icon_url,
		     source = EXCLUDED.source,
		     updated_at = CURRENT_TIMESTAMP
		 WHERE activity_icons.verified = FALSE`,
		normName, res.Name, res.IconURL, res.Source, res.Verified,
	)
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

func (h *GameHandler) resolveActivityIcon(ctx context.Context, name string, preloadedSteam map[string]string) ActivityIconResult {
	normName := normalizeGameTitle(name)
	if normName == "" {
		return ActivityIconResult{Name: name}
	}

	// 1. PostgreSQL persistent catalog (no RAM cache — direct PK lookup)
	if dbRes, found := h.dbLookupActivityIcon(ctx, normName); found {
		// Migrate any legacy external URL stored before local disk persistence
		if !dbRes.Verified && (strings.HasPrefix(dbRes.IconURL, "https://") || strings.HasPrefix(dbRes.IconURL, "http://")) {
			if localURL, ok := h.downloadAndSaveSquareIcon(ctx, normName, dbRes.IconURL); ok {
				dbRes.IconURL = localURL
				h.dbSaveActivityIcon(ctx, normName, dbRes)
			}
		}
		return dbRes
	}

	// 2. Curated local asset overrides
	if normName == "minecraft" {
		res := ActivityIconResult{
			Name:     "Minecraft",
			IconURL:  "/assets/minecraft.webp",
			Source:   "manual",
			Verified: true,
		}
		h.dbSaveActivityIcon(ctx, normName, res)
		return res
	}

	// 3. Steam exact normalized title match -> validate 1:1 -> save locally on VPS -> persist internal URL in Postgres
	steamMatches := preloadedSteam
	if steamMatches == nil {
		steamMatches, _ = h.fetchSteamApps(ctx, name)
	}
	if steamIcon := findSteamIcon(name, steamMatches); steamIcon != "" {
		if localURL, ok := h.downloadAndSaveSquareIcon(ctx, normName, steamIcon); ok {
			res := ActivityIconResult{
				Name:     name,
				IconURL:  localURL,
				Source:   "steam",
				Verified: false,
			}
			h.dbSaveActivityIcon(ctx, normName, res)
			return res
		}
	}

	// 4. iTunes Search API (official 512x512 square logos) -> validate 1:1 -> save locally on VPS -> persist internal URL in Postgres
	if _, itunesIcon := h.searchITunesIcon(ctx, name); itunesIcon != "" {
		if localURL, ok := h.downloadAndSaveSquareIcon(ctx, normName, itunesIcon); ok {
			res := ActivityIconResult{
				Name:     name,
				IconURL:  localURL,
				Source:   "itunes",
				Verified: false,
			}
			h.dbSaveActivityIcon(ctx, normName, res)
			return res
		}
	}

	return ActivityIconResult{Name: name}
}

// ResolveGameIcon handles GET /api/games/icon?name=<game>
// Resolution order: PostgreSQL activity_icons -> local override -> Steam (1:1, saved to disk) -> iTunes Search API (1:1, saved to disk).
func (h *GameHandler) ResolveGameIcon(w http.ResponseWriter, r *http.Request) {
	name := strings.TrimSpace(r.URL.Query().Get("name"))
	if name == "" {
		name = strings.TrimSpace(r.URL.Query().Get("q"))
	}

	w.Header().Set("Content-Type", "application/json")

	ctx, cancel := context.WithTimeout(r.Context(), 6*time.Second)
	defer cancel()

	res := h.resolveActivityIcon(ctx, name, nil)
	_ = json.NewEncoder(w).Encode(res)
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
	steamMatches, steamResults := h.fetchSteamApps(ctx, query)
	userAgent := fmt.Sprintf("ZeroVC-App/1.0 (+%s)", config.AppURL())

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

								// Prefer persistent DB logo -> exact Steam icon -> RAWG background
								resolvedIcon := ""
								if dbIcon, ok := h.dbLookupActivityIcon(ctx, normalizeGameTitle(item.Name)); ok {
									resolvedIcon = dbIcon.IconURL
								}
								if resolvedIcon == "" {
									resolvedIcon = findSteamIcon(item.Name, steamMatches)
								}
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

	// 5b. Enrich the top exact/primary match with a verified 1:1 logo (Postgres -> Steam -> iTunes)
	// so even older desktop clients calling /api/games/search get square logos instead of 16:9 RAWG screenshots.
	normTarget := normalizeGameTitle(query)
	if normTarget != "" {
		resolved := h.resolveActivityIcon(ctx, query, steamMatches)
		if resolved.IconURL != "" {
			applied := false
			for i := range results {
				if normalizeGameTitle(results[i].Name) == normTarget {
					results[i].IconURL = resolved.IconURL
					applied = true
					break
				}
			}
			if !applied && len(results) == 0 {
				results = append(results, GameSearchResult{
					ID:              2000000,
					Name:            resolved.Name,
					Slug:            strings.ReplaceAll(normTarget, " ", "-"),
					BackgroundImage: resolved.IconURL,
					IconURL:         resolved.IconURL,
				})
			}
		}
	}

	// 6. Save in cache (24 hours TTL, hard cap at 1000 items)
	h.cache.Set(normQuery, results, 24*time.Hour)

	_ = json.NewEncoder(w).Encode(results)
}
