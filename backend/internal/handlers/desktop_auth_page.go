package handlers

import (
	"fmt"
	"html"
	"net/http"
	"net/url"
	"strings"

	"github.com/go-chi/chi/v5"
	"github.com/zerovc/zerovc/backend/internal/config"
)

// ServeDownloadPage serves a self-contained dark SSR HTML download page for ZeroVC
// desktop and mobile installers.
func (h *AuthHandler) ServeDownloadPage(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("X-Frame-Options", "DENY")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Security-Policy", "frame-ancestors 'none'; object-src 'none'; base-uri 'self'")
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write([]byte(downloadPageHTML))
}

func renderInvitePageHTML(code, appURL, guildName string, guildIcon *string, memberCount int, found bool) string {
	safeCode := url.PathEscape(code)
	deepLink := "zerovc://invite/" + safeCode

	pageTitle := "Convite ZeroVC"
	ogTitle := "ZeroVC | Voz, Vídeo e Mensagens em Tempo Real"
	ogDesc := "Abra este convite no aplicativo ZeroVC para entrar no servidor."
	ogImage := strings.TrimRight(appURL, "/") + "/icon.png"
	heading := "Você recebeu um convite"
	bodyText := "Abra no aplicativo ZeroVC para ver os detalhes do servidor e entrar na conversa."
	metaLine := ""

	if found {
		pageTitle = fmt.Sprintf("%s | Convite ZeroVC", guildName)
		ogTitle = fmt.Sprintf("Você foi convidado para participar do servidor %s no ZeroVC!", guildName)
		ogDesc = fmt.Sprintf("Junte-se a %d membros no servidor %s. Converse por voz, vídeo e texto com latência zero.", memberCount, guildName)
		heading = guildName
		bodyText = fmt.Sprintf("Você foi convidado para participar de %s no ZeroVC.", guildName)
		if memberCount == 1 {
			metaLine = "1 membro"
		} else {
			metaLine = fmt.Sprintf("%d membros", memberCount)
		}
		if guildIcon != nil && *guildIcon != "" {
			if strings.HasPrefix(*guildIcon, "http://") || strings.HasPrefix(*guildIcon, "https://") {
				ogImage = *guildIcon
			} else {
				ogImage = strings.TrimRight(appURL, "/") + "/" + strings.TrimLeft(*guildIcon, "/")
			}
		}
	}

	var avatarBlock string
	if found && guildIcon != nil && *guildIcon != "" {
		avatarBlock = fmt.Sprintf(`<img class="guild-icon" src="%s" alt="%s" />`, html.EscapeString(ogImage), html.EscapeString(guildName))
	} else {
		avatarBlock = `<div class="brand-badge brand-badge-lg">Z</div>`
	}

	var metaBlock string
	if metaLine != "" {
		metaBlock = fmt.Sprintf(`<p class="meta">%s</p>`, html.EscapeString(metaLine))
	}

	return fmt.Sprintf(`<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>%s</title>
  <meta property="og:type" content="website" />
  <meta property="og:title" content="%s" />
  <meta property="og:description" content="%s" />
  <meta property="og:image" content="%s" />
  <meta name="twitter:card" content="summary" />
  <meta name="twitter:title" content="%s" />
  <meta name="twitter:description" content="%s" />
  <meta name="twitter:image" content="%s" />
  <link rel="icon" type="image/svg+xml" href="/app-icon.svg" />
  <link rel="icon" type="image/png" sizes="32x32" href="/favicon-32x32.png" />
  <link rel="icon" type="image/png" sizes="16x16" href="/favicon-16x16.png" />
  <link rel="shortcut icon" href="/favicon.ico" />
  <style>
    :root {
      color-scheme: dark;
      --bg: #0b0d12;
      --surface: #141720;
      --surface-2: #1c202c;
      --border: rgba(255, 255, 255, 0.09);
      --text: #f3f4f6;
      --muted: #9ca3af;
      --accent: #5865f2;
      --accent-hover: #4752c4;
    }
    * { box-sizing: border-box; }
    html, body {
      margin: 0;
      padding: 0;
      min-height: 100%%;
      background:
        radial-gradient(circle at 20%% 15%%, rgba(88, 101, 242, 0.16), transparent 45%%),
        radial-gradient(circle at 85%% 85%%, rgba(16, 185, 129, 0.08), transparent 42%%),
        var(--bg);
      color: var(--text);
      font-family: Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
      -webkit-font-smoothing: antialiased;
    }
    body {
      display: flex;
      align-items: center;
      justify-content: center;
      padding: 20px;
    }
    .card {
      width: 100%%;
      max-width: 420px;
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: 16px;
      padding: 32px 28px;
      text-align: center;
      box-shadow: 0 24px 60px rgba(0, 0, 0, 0.55);
    }
    .brand-badge {
      width: 34px;
      height: 34px;
      border-radius: 10px;
      background: linear-gradient(135deg, #5865f2, #7c3aed);
      display: inline-flex;
      align-items: center;
      justify-content: center;
      font-weight: 800;
      font-size: 16px;
      color: #fff;
      box-shadow: 0 6px 18px rgba(88, 101, 242, 0.35);
    }
    .brand-badge-lg {
      width: 68px;
      height: 68px;
      border-radius: 18px;
      font-size: 30px;
      margin: 0 auto 18px;
    }
    .guild-icon {
      width: 72px;
      height: 72px;
      border-radius: 18px;
      object-fit: cover;
      border: 1px solid var(--border);
      margin: 0 auto 18px;
      display: block;
    }
    .eyebrow {
      margin: 0 0 6px;
      font-size: 11px;
      font-weight: 700;
      letter-spacing: 0.08em;
      text-transform: uppercase;
      color: var(--muted);
    }
    h1 {
      margin: 0 0 8px;
      font-size: 24px;
      font-weight: 800;
      letter-spacing: -0.02em;
    }
    .meta {
      margin: 0 0 12px;
      font-size: 13px;
      font-weight: 600;
      color: #a5b4fc;
    }
    .desc {
      margin: 0 0 24px;
      font-size: 14px;
      line-height: 1.55;
      color: var(--muted);
    }
    .btn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 100%%;
      min-height: 44px;
      padding: 10px 16px;
      border-radius: 9px;
      font-size: 14px;
      font-weight: 600;
      text-decoration: none;
      transition: background 0.15s ease;
    }
    .btn-primary {
      background: var(--accent);
      color: #fff;
      box-shadow: 0 8px 20px rgba(88, 101, 242, 0.25);
    }
    .btn-primary:hover {
      background: var(--accent-hover);
    }
    .btn-secondary {
      margin-top: 10px;
      background: var(--surface-2);
      border: 1px solid var(--border);
      color: var(--text);
    }
    .btn-secondary:hover {
      background: rgba(255, 255, 255, 0.08);
    }
  </style>
</head>
<body>
  <main class="card">
    %s
    <p class="eyebrow">Convite ZeroVC</p>
    <h1>%s</h1>
    %s
    <p class="desc">%s</p>
    <a class="btn btn-primary" href="%s">Abrir no ZeroVC</a>
    <a class="btn btn-secondary" href="/download">Baixar o aplicativo</a>
  </main>
</body>
</html>`,
		html.EscapeString(pageTitle),
		html.EscapeString(ogTitle),
		html.EscapeString(ogDesc),
		html.EscapeString(ogImage),
		html.EscapeString(ogTitle),
		html.EscapeString(ogDesc),
		html.EscapeString(ogImage),
		avatarBlock,
		html.EscapeString(heading),
		metaBlock,
		html.EscapeString(bodyText),
		html.EscapeString(deepLink),
	)
}

// ServeInvitePage serves a lightweight SSR HTML page for /invite/{code} and /invites/{code}
// with OpenGraph metadata, a deep-link button to open the desktop app, and a download link.
func (h *InviteHandler) ServeInvitePage(w http.ResponseWriter, r *http.Request) {
	code := strings.TrimSpace(chi.URLParam(r, "code"))
	var (
		guildName   string
		guildIcon   *string
		memberCount int
		found       bool
	)
	if h != nil && h.db != nil && code != "" {
		guildName, guildIcon, memberCount, found = h.GetInvitePreviewMeta(r.Context(), code)
	}

	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("X-Frame-Options", "DENY")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Security-Policy", "frame-ancestors 'none'; object-src 'none'; base-uri 'self'")
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write([]byte(renderInvitePageHTML(code, config.AppURL(), guildName, guildIcon, memberCount, found)))
}

const downloadPageHTML = `<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Baixar ZeroVC | Desktop e Mobile</title>
  <link rel="icon" type="image/svg+xml" href="/app-icon.svg" />
  <link rel="icon" type="image/png" sizes="32x32" href="/favicon-32x32.png" />
  <link rel="icon" type="image/png" sizes="16x16" href="/favicon-16x16.png" />
  <link rel="shortcut icon" href="/favicon.ico" />
  <style>
    :root {
      color-scheme: dark;
      --bg: #0b0d12;
      --surface: #141720;
      --surface-2: #1c202c;
      --border: rgba(255, 255, 255, 0.09);
      --text: #f3f4f6;
      --muted: #9ca3af;
      --accent: #5865f2;
      --accent-hover: #4752c4;
    }
    * { box-sizing: border-box; }
    html, body {
      margin: 0;
      padding: 0;
      min-height: 100%;
      background:
        radial-gradient(circle at 15% 10%, rgba(88, 101, 242, 0.16), transparent 45%),
        radial-gradient(circle at 85% 80%, rgba(16, 185, 129, 0.08), transparent 42%),
        var(--bg);
      color: var(--text);
      font-family: Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
      -webkit-font-smoothing: antialiased;
    }
    .container {
      max-width: 960px;
      margin: 0 auto;
      padding: 40px 20px 64px;
    }
    header {
      display: flex;
      align-items: center;
      justify-content: space-between;
      margin-bottom: 42px;
      gap: 16px;
    }
    .brand {
      display: inline-flex;
      align-items: center;
      gap: 10px;
      text-decoration: none;
      color: var(--text);
      font-weight: 700;
      font-size: 19px;
    }
    .brand-badge {
      width: 32px;
      height: 32px;
      border-radius: 9px;
      background: linear-gradient(135deg, #5865f2, #7c3aed);
      display: inline-flex;
      align-items: center;
      justify-content: center;
      font-weight: 800;
      font-size: 15px;
      color: #fff;
    }
    .hero {
      text-align: center;
      margin-bottom: 40px;
    }
    .hero h1 {
      margin: 0 0 12px;
      font-size: clamp(28px, 4vw, 40px);
      font-weight: 800;
      letter-spacing: -0.03em;
    }
    .hero p {
      margin: 0 auto;
      max-width: 600px;
      color: var(--muted);
      font-size: 15px;
      line-height: 1.6;
    }
    .grid {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
      gap: 18px;
    }
    .card {
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: 16px;
      padding: 24px;
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      box-shadow: 0 16px 40px rgba(0, 0, 0, 0.35);
    }
    .card h2 {
      margin: 0 0 6px;
      font-size: 19px;
      font-weight: 700;
    }
    .card .meta {
      font-size: 13px;
      color: var(--muted);
      margin: 0 0 18px;
      line-height: 1.5;
    }
    .btn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 100%;
      min-height: 42px;
      padding: 10px 14px;
      border-radius: 9px;
      background: var(--accent);
      color: #fff;
      font-size: 14px;
      font-weight: 600;
      text-decoration: none;
      transition: background 0.15s ease;
    }
    .btn:hover {
      background: var(--accent-hover);
    }
    .linux-list {
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 10px;
    }
    .btn-secondary {
      background: var(--surface-2);
      border: 1px solid var(--border);
      color: var(--text);
      font-size: 13px;
    }
    .btn-secondary:hover {
      background: rgba(255, 255, 255, 0.08);
    }
    .btn-primary-inline {
      grid-column: 1 / -1;
    }
    footer {
      margin-top: 40px;
      text-align: center;
      font-size: 13px;
      color: var(--muted);
    }
  </style>
</head>
<body>
  <div class="container">
    <header>
      <a class="brand" href="/">
        <span class="brand-badge">Z</span>
        <span>ZeroVC</span>
      </a>
    </header>

    <section class="hero">
      <h1>Baixe o ZeroVC</h1>
      <p>Comunicação por voz, vídeo e texto criptografada de ponta a ponta, com baixa latência para Windows, Linux e Android.</p>
    </section>

    <section class="grid">
      <article class="card">
        <div>
          <h2>Windows</h2>
          <p class="meta">Instalador oficial para Windows 10 e 11 (x64) com áudio nativo de baixa latência e Push-to-Talk global.</p>
        </div>
        <a class="btn" href="/downloads/ZeroVC-Setup.exe" download="ZeroVC-Setup.exe">Baixar ZeroVC-Setup.exe</a>
      </article>

      <article class="card">
        <div>
          <h2>Linux</h2>
          <p class="meta">Escolha o pacote ideal para a sua distribuição Linux (x64): AppImage universal ou pacotes nativos.</p>
        </div>
        <div class="linux-list">
          <a class="btn btn-primary-inline" href="/downloads/ZeroVC.AppImage" download="ZeroVC.AppImage">Baixar AppImage</a>
          <a class="btn btn-secondary" href="/downloads/ZeroVC.deb" download="ZeroVC.deb">.deb (Debian/Ubuntu)</a>
          <a class="btn btn-secondary" href="/downloads/ZeroVC.rpm" download="ZeroVC.rpm">.rpm (Fedora/RHEL)</a>
          <a class="btn btn-secondary btn-primary-inline" href="/downloads/ZeroVC.pacman" download="ZeroVC.pacman">.pacman (Arch Linux)</a>
        </div>
      </article>

      <article class="card">
        <div>
          <h2>Android</h2>
          <p class="meta">Aplicativo móvel oficial para Android com notificações e chamadas em tempo real.</p>
        </div>
        <a class="btn" href="/downloads/ZeroVC.apk" download="ZeroVC.apk">Baixar ZeroVC.apk</a>
      </article>
    </section>

    <footer>
      ZeroVC — Cliente nativo para desktop e mobile.
    </footer>
  </div>
</body>
</html>`
