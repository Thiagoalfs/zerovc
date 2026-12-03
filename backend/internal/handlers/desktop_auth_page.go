package handlers

import (
	"encoding/json"
	"net/http"
	"net/url"
	"os"
	"strconv"
	"strings"

	"github.com/zerovc/zerovc/backend/internal/config"
)

// validateLoopbackCallback strictly allows ONLY http://127.0.0.1:<port>/...
// with an explicit valid TCP port (1..65535), no userinfo, and exact 127.0.0.1 host.
func validateLoopbackCallback(raw string) (string, bool) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return "", false
	}

	u, err := url.Parse(trimmed)
	if err != nil {
		return "", false
	}

	if u.Scheme != "http" || u.Opaque != "" || u.User != nil {
		return "", false
	}

	if u.Hostname() != "127.0.0.1" {
		return "", false
	}

	portStr := u.Port()
	if portStr == "" {
		return "", false
	}

	port, err := strconv.Atoi(portStr)
	if err != nil || port < 1 || port > 65535 || strconv.Itoa(port) != portStr {
		return "", false
	}

	if u.Host != "127.0.0.1:"+portStr {
		return "", false
	}

	return u.String(), true
}

// sanitizeDesktopAuthState strips any characters outside [a-zA-Z0-9_-] and caps length at 128.
func sanitizeDesktopAuthState(raw string) string {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return ""
	}

	var b strings.Builder
	for _, ch := range trimmed {
		if (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || (ch >= '0' && ch <= '9') || ch == '-' || ch == '_' {
			b.WriteRune(ch)
			if b.Len() >= 128 {
				break
			}
		}
	}
	return b.String()
}

type desktopAuthPageConfig struct {
	Callback         string `json:"callback"`
	State            string `json:"state"`
	Mode             string `json:"mode"`
	TurnstileEnabled bool   `json:"turnstileEnabled"`
	TurnstileSiteKey string `json:"turnstileSiteKey"`
}

// ServeDesktopAuthPage serves a self-contained dark SSR HTML page for authenticating
// the desktop client via browser login/register/2FA and handing off a single-use code.
func (h *AuthHandler) ServeDesktopAuthPage(w http.ResponseWriter, r *http.Request) {
	safeCallback, _ := validateLoopbackCallback(r.URL.Query().Get("callback"))
	safeState := sanitizeDesktopAuthState(r.URL.Query().Get("state"))

	mode := "login"
	if strings.EqualFold(strings.TrimSpace(r.URL.Query().Get("mode")), "register") {
		mode = "register"
	}

	secretKey := strings.TrimSpace(os.Getenv("TURNSTILE_SECRET_KEY"))
	siteKey := strings.TrimSpace(os.Getenv("TURNSTILE_SITE_KEY"))
	turnstileEnabled := config.IsTurnstileSecretConfigured(secretKey) && config.IsTurnstileSiteKeyConfigured(siteKey)

	cfg := desktopAuthPageConfig{
		Callback:         safeCallback,
		State:            safeState,
		Mode:             mode,
		TurnstileEnabled: turnstileEnabled,
		TurnstileSiteKey: siteKey,
	}
	cfgJSON, err := json.Marshal(cfg)
	if err != nil {
		http.Error(w, "internal server error", http.StatusInternalServerError)
		return
	}

	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("X-Frame-Options", "DENY")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Security-Policy", "frame-ancestors 'none'; object-src 'none'; base-uri 'self'")
	w.WriteHeader(http.StatusOK)

	rendered := strings.Replace(desktopAuthPageHTMLTemplate, "__DESKTOP_AUTH_CONFIG_JSON__", string(cfgJSON), 1)
	_, _ = w.Write([]byte(rendered))
}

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

const desktopAuthPageHTMLTemplate = `<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Entrar no ZeroVC Desktop</title>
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
      --danger: #f87171;
      --danger-bg: rgba(239, 68, 68, 0.12);
      --danger-border: rgba(239, 68, 68, 0.3);
      --success: #34d399;
      --success-bg: rgba(16, 185, 129, 0.12);
      --success-border: rgba(16, 185, 129, 0.3);
    }
    * { box-sizing: border-box; }
    html, body {
      margin: 0;
      padding: 0;
      min-height: 100%;
      background:
        radial-gradient(circle at 20% 15%, rgba(88, 101, 242, 0.16), transparent 45%),
        radial-gradient(circle at 85% 85%, rgba(139, 92, 246, 0.10), transparent 40%),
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
      width: 100%;
      max-width: 420px;
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: 16px;
      padding: 28px;
      box-shadow: 0 24px 60px rgba(0, 0, 0, 0.55);
    }
    .brand {
      display: flex;
      align-items: center;
      justify-content: center;
      gap: 10px;
      margin-bottom: 6px;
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
    .brand h1 {
      margin: 0;
      font-size: 22px;
      font-weight: 700;
      letter-spacing: -0.02em;
    }
    .subtitle {
      margin: 0 0 22px;
      text-align: center;
      font-size: 13px;
      color: var(--muted);
    }
    .tabs {
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 6px;
      padding: 4px;
      border-radius: 10px;
      background: var(--bg);
      border: 1px solid var(--border);
      margin-bottom: 20px;
    }
    .tab-btn {
      appearance: none;
      border: 0;
      background: transparent;
      color: var(--muted);
      font-size: 13px;
      font-weight: 600;
      padding: 9px 12px;
      border-radius: 7px;
      cursor: pointer;
      transition: background 0.15s ease, color 0.15s ease;
    }
    .tab-btn.active {
      background: var(--surface-2);
      color: var(--text);
    }
    .field {
      margin-bottom: 14px;
    }
    label {
      display: block;
      font-size: 12px;
      font-weight: 600;
      color: #d1d5db;
      margin-bottom: 6px;
    }
    input[type="text"],
    input[type="email"],
    input[type="password"] {
      width: 100%;
      height: 42px;
      padding: 0 12px;
      border-radius: 9px;
      border: 1px solid var(--border);
      background: var(--bg);
      color: var(--text);
      font-size: 14px;
      outline: none;
      transition: border-color 0.15s ease, box-shadow 0.15s ease;
    }
    input:focus {
      border-color: var(--accent);
      box-shadow: 0 0 0 3px rgba(88, 101, 242, 0.22);
    }
    .hint {
      margin-top: 5px;
      font-size: 11px;
      color: var(--muted);
    }
    .turnstile-wrap {
      display: flex;
      justify-content: center;
      margin: 14px 0;
      min-height: 65px;
    }
    .turnstile-wrap.hidden {
      display: none;
    }
    .btn {
      width: 100%;
      height: 42px;
      border-radius: 9px;
      border: 0;
      font-size: 14px;
      font-weight: 600;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      gap: 8px;
      text-decoration: none;
      transition: background 0.15s ease, opacity 0.15s ease, transform 0.1s ease;
    }
    .btn:active { transform: scale(0.99); }
    .btn:disabled { opacity: 0.6; cursor: not-allowed; }
    .btn-primary {
      background: var(--accent);
      color: #fff;
      box-shadow: 0 8px 20px rgba(88, 101, 242, 0.25);
    }
    .btn-primary:hover:not(:disabled) {
      background: var(--accent-hover);
    }
    .btn-secondary {
      margin-top: 10px;
      background: var(--surface-2);
      color: #d1d5db;
      border: 1px solid var(--border);
    }
    .btn-secondary:hover:not(:disabled) {
      background: rgba(255, 255, 255, 0.08);
      color: #fff;
    }
    .alert {
      padding: 10px 12px;
      border-radius: 9px;
      font-size: 13px;
      margin-bottom: 14px;
      line-height: 1.4;
      display: none;
    }
    .alert.visible { display: block; }
    .alert-error {
      background: var(--danger-bg);
      border: 1px solid var(--danger-border);
      color: var(--danger);
    }
    .alert-success {
      background: var(--success-bg);
      border: 1px solid var(--success-border);
      color: var(--success);
    }
    .panel { display: none; }
    .panel.active { display: block; }
    .session-user {
      text-align: center;
      padding: 14px;
      border-radius: 10px;
      background: var(--bg);
      border: 1px solid var(--border);
      margin-bottom: 16px;
      font-size: 14px;
      color: var(--muted);
    }
    .session-user strong {
      color: var(--text);
    }
    .footer-note {
      margin-top: 18px;
      text-align: center;
      font-size: 12px;
      color: var(--muted);
    }
    .footer-note a {
      color: #a5b4fc;
      text-decoration: none;
    }
    .footer-note a:hover {
      text-decoration: underline;
    }
  </style>
  <script src="https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit" async defer></script>
</head>
<body>
  <main class="card">
    <div class="brand">
      <span class="brand-badge">Z</span>
      <h1>ZeroVC</h1>
    </div>
    <p class="subtitle" id="page-subtitle">Autenticação segura para o aplicativo desktop</p>

    <div id="alert-box" class="alert alert-error" role="alert" aria-live="polite"></div>

    <!-- Existing browser session panel -->
    <section id="panel-session" class="panel">
      <div class="session-user">
        Conectado no navegador como <strong id="session-username">@usuario</strong>
      </div>
      <button type="button" id="btn-authorize-session" class="btn btn-primary">
        Autorizar e abrir ZeroVC Desktop
      </button>
      <button type="button" id="btn-switch-account" class="btn btn-secondary">
        Entrar com outra conta
      </button>
    </section>

    <!-- Login / Register panel -->
    <section id="panel-auth" class="panel active">
      <div class="tabs" role="tablist">
        <button type="button" class="tab-btn active" id="tab-login" role="tab" aria-selected="true">Entrar</button>
        <button type="button" class="tab-btn" id="tab-register" role="tab" aria-selected="false">Criar conta</button>
      </div>

      <form id="form-login" class="panel active" autocomplete="on">
        <div class="field">
          <label for="login-email">E-mail ou usuário</label>
          <input id="login-email" name="email" type="text" autocomplete="username" placeholder="voce@exemplo.com" required />
        </div>
        <div class="field">
          <label for="login-password">Senha</label>
          <input id="login-password" name="password" type="password" autocomplete="current-password" placeholder="••••••••" required />
        </div>
        <div id="turnstile-login-wrap" class="turnstile-wrap hidden">
          <div id="cf-turnstile-login"></div>
        </div>
        <button type="submit" id="btn-login-submit" class="btn btn-primary">Entrar e conectar desktop</button>
      </form>

      <form id="form-register" class="panel" autocomplete="on">
        <div class="field">
          <label for="reg-username">Nome de usuário (@)</label>
          <input id="reg-username" name="username" type="text" autocomplete="username" placeholder="meu_usuario" minlength="2" maxlength="32" pattern="[a-z0-9_]+" required />
          <div class="hint">Apenas letras minúsculas, números e _ (2 a 32 caracteres).</div>
        </div>
        <div class="field">
          <label for="reg-email">E-mail</label>
          <input id="reg-email" name="email" type="email" autocomplete="email" placeholder="voce@exemplo.com" required />
        </div>
        <div class="field">
          <label for="reg-password">Senha</label>
          <input id="reg-password" name="password" type="password" autocomplete="new-password" placeholder="Mínimo 6 caracteres" minlength="6" required />
        </div>
        <div id="turnstile-register-wrap" class="turnstile-wrap hidden">
          <div id="cf-turnstile-register"></div>
        </div>
        <button type="submit" id="btn-register-submit" class="btn btn-primary">Criar conta</button>
      </form>
    </section>

    <!-- 2FA TOTP step -->
    <section id="panel-2fa" class="panel">
      <form id="form-2fa">
        <div class="field">
          <label for="twofa-code">Código de verificação em 2 etapas (2FA)</label>
          <input id="twofa-code" name="code" type="text" inputmode="numeric" autocomplete="one-time-code" placeholder="000000 ou código de backup" required />
          <div class="hint">Informe o código do seu aplicativo autenticador ou um código de backup.</div>
        </div>
        <button type="submit" id="btn-2fa-submit" class="btn btn-primary">Confirmar código</button>
        <button type="button" id="btn-2fa-back" class="btn btn-secondary">Voltar</button>
      </form>
    </section>

    <!-- Email verification step -->
    <section id="panel-verify" class="panel">
      <form id="form-verify">
        <div class="field">
          <label for="verify-code">Código de verificação enviado para <span id="verify-email-label"></span></label>
          <input id="verify-code" name="code" type="text" inputmode="numeric" maxlength="6" placeholder="000000" required />
          <div class="hint">Digite o código de 6 dígitos enviado para o seu e-mail.</div>
        </div>
        <button type="submit" id="btn-verify-submit" class="btn btn-primary">Verificar e-mail</button>
        <button type="button" id="btn-resend-verify" class="btn btn-secondary">Reenviar código</button>
      </form>
    </section>

    <!-- Redirect / Deep Link handoff step -->
    <section id="panel-done" class="panel">
      <div class="alert alert-success visible">
        Autenticação concluída! Redirecionando para o ZeroVC Desktop...
      </div>
      <a id="manual-open-link" href="#" class="btn btn-primary">Abrir ZeroVC Desktop</a>
      <p class="footer-note">Se o aplicativo abriu automaticamente, você já pode fechar esta aba.</p>
    </section>

    <div class="footer-note">
      Precisa do aplicativo? <a href="/download">Baixar ZeroVC</a>
    </div>
  </main>

  <script id="desktop-auth-config" type="application/json">__DESKTOP_AUTH_CONFIG_JSON__</script>
  <script>
    (function () {
      var configEl = document.getElementById('desktop-auth-config');
      var config = {};
      try {
        config = JSON.parse(configEl ? configEl.textContent : '{}');
      } catch (e) {
        config = {};
      }

      var alertBox = document.getElementById('alert-box');
      var panelSession = document.getElementById('panel-session');
      var panelAuth = document.getElementById('panel-auth');
      var panel2FA = document.getElementById('panel-2fa');
      var panelVerify = document.getElementById('panel-verify');
      var panelDone = document.getElementById('panel-done');

      var tabLogin = document.getElementById('tab-login');
      var tabRegister = document.getElementById('tab-register');
      var formLogin = document.getElementById('form-login');
      var formRegister = document.getElementById('form-register');
      var form2FA = document.getElementById('form-2fa');
      var formVerify = document.getElementById('form-verify');

      var state = {
        mode: config.mode === 'register' ? 'register' : 'login',
        csrfToken: '',
        turnstileTokens: { login: '', register: '' },
        widgetIds: { login: null, register: null },
        pending2FA: { email: '', password: '', challenge: '' },
        pendingVerifyEmail: ''
      };

      function showError(msg) {
        if (!msg) {
          alertBox.textContent = '';
          alertBox.className = 'alert alert-error';
          return;
        }
        alertBox.textContent = msg;
        alertBox.className = 'alert alert-error visible';
      }

      function showInfo(msg) {
        alertBox.textContent = msg;
        alertBox.className = 'alert alert-success visible';
      }

      function getCookie(name) {
        var prefix = name + '=';
        var parts = document.cookie ? document.cookie.split(';') : [];
        for (var i = 0; i < parts.length; i++) {
          var item = parts[i].trim();
          if (item.indexOf(prefix) === 0) {
            return decodeURIComponent(item.slice(prefix.length));
          }
        }
        return '';
      }

      function showPanel(target) {
        [panelSession, panelAuth, panel2FA, panelVerify, panelDone].forEach(function (el) {
          el.classList.remove('active');
        });
        target.classList.add('active');
      }

      function setMode(mode) {
        state.mode = mode === 'register' ? 'register' : 'login';
        showError('');
        if (state.mode === 'register') {
          tabRegister.classList.add('active');
          tabRegister.setAttribute('aria-selected', 'true');
          tabLogin.classList.remove('active');
          tabLogin.setAttribute('aria-selected', 'false');
          formRegister.classList.add('active');
          formLogin.classList.remove('active');
          mountTurnstile('register');
        } else {
          tabLogin.classList.add('active');
          tabLogin.setAttribute('aria-selected', 'true');
          tabRegister.classList.remove('active');
          tabRegister.setAttribute('aria-selected', 'false');
          formLogin.classList.add('active');
          formRegister.classList.remove('active');
          mountTurnstile('login');
        }
      }

      function mountTurnstile(kind) {
        if (!config.turnstileEnabled || !config.turnstileSiteKey) {
          return;
        }
        var wrap = document.getElementById('turnstile-' + kind + '-wrap');
        if (wrap) wrap.classList.remove('hidden');

        if (state.widgetIds[kind] !== null) {
          return;
        }
        if (!window.turnstile) {
          return;
        }
        state.widgetIds[kind] = window.turnstile.render('#cf-turnstile-' + kind, {
          sitekey: config.turnstileSiteKey,
          theme: 'dark',
          action: kind,
          callback: function (token) {
            state.turnstileTokens[kind] = token || '';
          },
          'expired-callback': function () {
            state.turnstileTokens[kind] = '';
          },
          'error-callback': function () {
            state.turnstileTokens[kind] = '';
          }
        });
      }

      function resetTurnstile(kind) {
        state.turnstileTokens[kind] = '';
        if (state.widgetIds[kind] !== null && window.turnstile) {
          try { window.turnstile.reset(state.widgetIds[kind]); } catch (e) {}
        }
      }

      function clearPending2FA() {
        state.pending2FA = { email: '', password: '', challenge: '' };
        var twoFAInput = document.getElementById('twofa-code');
        if (twoFAInput) twoFAInput.value = '';
      }

      function buildRedirectTarget(code) {
        if (config.callback) {
          try {
            var cb = new URL(config.callback);
            if (cb.protocol === 'http:' && cb.hostname === '127.0.0.1') {
              cb.searchParams.set('code', code);
              if (config.state) {
                cb.searchParams.set('state', config.state);
              }
              return cb.toString();
            }
          } catch (e) {}
        }
        var deepLink = 'zerovc://auth?code=' + encodeURIComponent(code);
        if (config.state) {
          deepLink += '&state=' + encodeURIComponent(config.state);
        }
        return deepLink;
      }

      async function exchangeDesktopCode(csrfOverride) {
        var csrf = csrfOverride || state.csrfToken || getCookie('csrf_token');
        var res = await fetch('/api/auth/desktop-code', {
          method: 'POST',
          credentials: 'include',
          headers: {
            'Content-Type': 'application/json',
            'X-CSRF-Token': csrf || ''
          }
        });
        var data = await res.json().catch(function () { return {}; });
        if (!res.ok || !data.code) {
          throw new Error(data.error || 'Falha ao gerar código de autenticação desktop.');
        }

        var targetUrl = buildRedirectTarget(data.code);
        var openLink = document.getElementById('manual-open-link');
        if (openLink) openLink.href = targetUrl;
        showError('');
        showPanel(panelDone);
        window.location.href = targetUrl;
      }

      async function checkExistingSession() {
        try {
          var res = await fetch('/api/auth/me', { credentials: 'include' });
          if (!res.ok) return;
          var data = await res.json().catch(function () { return null; });
          if (data && data.username) {
            state.csrfToken = data.csrf_token || res.headers.get('X-CSRF-Token') || getCookie('csrf_token');
            document.getElementById('session-username').textContent = '@' + data.username;
            showPanel(panelSession);
          }
        } catch (e) {}
      }

      tabLogin.addEventListener('click', function () { setMode('login'); });
      tabRegister.addEventListener('click', function () { setMode('register'); });

      document.getElementById('btn-authorize-session').addEventListener('click', async function () {
        var btn = this;
        btn.disabled = true;
        showError('');
        try {
          await exchangeDesktopCode(state.csrfToken);
        } catch (err) {
          showError(err.message || 'Erro ao autorizar sessão.');
          btn.disabled = false;
        }
      });

      document.getElementById('btn-switch-account').addEventListener('click', async function () {
        var btn = this;
        btn.disabled = true;
        try {
          await fetch('/api/auth/logout', { method: 'POST', credentials: 'include' });
        } catch (e) {}
        state.csrfToken = '';
        btn.disabled = false;
        showPanel(panelAuth);
        setMode(state.mode);
      });

      formLogin.addEventListener('submit', async function (e) {
        e.preventDefault();
        showError('');
        var email = document.getElementById('login-email').value.trim();
        var password = document.getElementById('login-password').value;
        var turnstileToken = state.turnstileTokens.login || '';

        if (config.turnstileEnabled && !turnstileToken) {
          showError('Complete a verificação de segurança antes de continuar.');
          return;
        }

        var btn = document.getElementById('btn-login-submit');
        btn.disabled = true;
        try {
          var res = await fetch('/api/auth/login', {
            method: 'POST',
            credentials: 'include',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              email: email,
              password: password,
              turnstile_token: turnstileToken
            })
          });
          var data = await res.json().catch(function () { return {}; });

          if (data.requires_2fa) {
            state.pending2FA = {
              email: email,
              password: password,
              challenge: data.twofa_challenge || ''
            };
            document.getElementById('twofa-code').value = '';
            showPanel(panel2FA);
            document.getElementById('twofa-code').focus();
            return;
          }

          if (data.requires_verification) {
            state.pendingVerifyEmail = data.email || email;
            document.getElementById('verify-email-label').textContent = state.pendingVerifyEmail;
            document.getElementById('verify-code').value = '';
            showPanel(panelVerify);
            return;
          }

          if (!res.ok) {
            throw new Error(data.error || 'Falha ao entrar. Verifique suas credenciais.');
          }

          state.csrfToken = data.csrf_token || getCookie('csrf_token');
          clearPending2FA();
          await exchangeDesktopCode(state.csrfToken);
        } catch (err) {
          showError(err.message || 'Erro ao entrar.');
          resetTurnstile('login');
        } finally {
          btn.disabled = false;
        }
      });

      form2FA.addEventListener('submit', async function (e) {
        e.preventDefault();
        showError('');
        var code = document.getElementById('twofa-code').value.trim();
        if (!code) return;

        var btn = document.getElementById('btn-2fa-submit');
        btn.disabled = true;
        try {
          var res = await fetch('/api/auth/login', {
            method: 'POST',
            credentials: 'include',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              email: state.pending2FA.email,
              password: state.pending2FA.password,
              code: code,
              twofa_challenge: state.pending2FA.challenge
            })
          });
          var data = await res.json().catch(function () { return {}; });
          if (!res.ok) {
            throw new Error(data.error || 'Código 2FA inválido.');
          }
          state.csrfToken = data.csrf_token || getCookie('csrf_token');
          clearPending2FA();
          await exchangeDesktopCode(state.csrfToken);
        } catch (err) {
          showError(err.message || 'Falha na verificação 2FA.');
        } finally {
          btn.disabled = false;
        }
      });

      document.getElementById('btn-2fa-back').addEventListener('click', function () {
        clearPending2FA();
        showError('');
        showPanel(panelAuth);
        resetTurnstile('login');
      });

      formRegister.addEventListener('submit', async function (e) {
        e.preventDefault();
        showError('');
        var username = document.getElementById('reg-username').value.trim().toLowerCase();
        var email = document.getElementById('reg-email').value.trim().toLowerCase();
        var password = document.getElementById('reg-password').value;
        var turnstileToken = state.turnstileTokens.register || '';

        if (config.turnstileEnabled && !turnstileToken) {
          showError('Complete a verificação de segurança antes de criar sua conta.');
          return;
        }

        var btn = document.getElementById('btn-register-submit');
        btn.disabled = true;
        try {
          var res = await fetch('/api/auth/register', {
            method: 'POST',
            credentials: 'include',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              username: username,
              email: email,
              password: password,
              turnstile_token: turnstileToken
            })
          });
          var data = await res.json().catch(function () { return {}; });
          if (!res.ok) {
            throw new Error(data.error || 'Não foi possível criar sua conta.');
          }

          if (data.requires_verification) {
            state.pendingVerifyEmail = data.email || email;
            document.getElementById('verify-email-label').textContent = state.pendingVerifyEmail;
            document.getElementById('verify-code').value = '';
            showPanel(panelVerify);
            document.getElementById('verify-code').focus();
            return;
          }

          state.csrfToken = data.csrf_token || getCookie('csrf_token');
          clearPending2FA();
          await exchangeDesktopCode(state.csrfToken);
        } catch (err) {
          showError(err.message || 'Erro ao criar conta.');
          resetTurnstile('register');
        } finally {
          btn.disabled = false;
        }
      });

      formVerify.addEventListener('submit', async function (e) {
        e.preventDefault();
        showError('');
        var code = document.getElementById('verify-code').value.trim();
        var btn = document.getElementById('btn-verify-submit');
        btn.disabled = true;
        try {
          var res = await fetch('/api/auth/verify-email', {
            method: 'POST',
            credentials: 'include',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
              email: state.pendingVerifyEmail,
              code: code
            })
          });
          var data = await res.json().catch(function () { return {}; });
          if (!res.ok) {
            throw new Error(data.error || 'Código inválido ou expirado.');
          }
          state.csrfToken = data.csrf_token || getCookie('csrf_token');
          clearPending2FA();
          await exchangeDesktopCode(state.csrfToken);
        } catch (err) {
          showError(err.message || 'Erro ao verificar e-mail.');
        } finally {
          btn.disabled = false;
        }
      });

      document.getElementById('btn-resend-verify').addEventListener('click', async function () {
        var btn = this;
        btn.disabled = true;
        try {
          var res = await fetch('/api/auth/resend-verification', {
            method: 'POST',
            credentials: 'include',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ email: state.pendingVerifyEmail })
          });
          var data = await res.json().catch(function () { return {}; });
          if (!res.ok) {
            showError(data.error || 'Não foi possível reenviar o código.');
          } else {
            showInfo(data.message || 'Código reenviado com sucesso.');
          }
        } catch (err) {
          showError('Erro de conexão ao reenviar código.');
        } finally {
          btn.disabled = false;
        }
      });

      setMode(state.mode);
      if (config.turnstileEnabled && config.turnstileSiteKey) {
        var turnstileStartedAt = Date.now();
        var waitTurnstile = setInterval(function () {
          if (window.turnstile) {
            clearInterval(waitTurnstile);
            mountTurnstile(state.mode);
            return;
          }
          if (Date.now() - turnstileStartedAt >= 8000) {
            clearInterval(waitTurnstile);
            showError('Não foi possível carregar a verificação de segurança (Turnstile). Verifique sua conexão ou recarregue a página.');
          }
        }, 100);
      }
      checkExistingSession();
    })();
  </script>
</body>
</html>`

const downloadPageHTML = `<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Baixar ZeroVC | Desktop e Mobile</title>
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
    .nav-link {
      color: var(--muted);
      text-decoration: none;
      font-size: 14px;
      font-weight: 500;
      padding: 8px 14px;
      border-radius: 8px;
      border: 1px solid var(--border);
      background: var(--surface);
      transition: color 0.15s ease, border-color 0.15s ease;
    }
    .nav-link:hover {
      color: var(--text);
      border-color: rgba(255, 255, 255, 0.22);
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
    footer a {
      color: #a5b4fc;
      text-decoration: none;
    }
    footer a:hover {
      text-decoration: underline;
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
      <a class="nav-link" href="/desktop-auth">Entrar no Desktop</a>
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
      Prefere usar direto pelo navegador? <a href="/">Abrir ZeroVC Web</a>
    </footer>
  </div>
</body>
</html>`
