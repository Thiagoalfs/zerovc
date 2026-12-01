# Plano de Ação: Reescrita do ZeroVC Desktop em Rust (`zerovc-core` + GPUI)

## 1. Objetivo & Premissas

Substituir o cliente Desktop atual (**Tauri + React + WebView2/WebKitGTK**) por um cliente nativo 100% Rust usando **GPUI + `gpui-component`**, **aposentando a versão Web**, reduzindo consumo de RAM (~35–70 MB) e preparando o núcleo `zerovc-core` para futura integração com Android via UniFFI *(migração Android fora deste plano)*.

**Regras inegociáveis de arquitetura:**
1. **Separação estrita de camadas:** `zerovc-gpui` **nunca** faz chamadas HTTP, WebSocket ou criptografia diretamente — tudo vive em `zerovc-core`, imposto pelo grafo de dependências do Cargo.
2. **Reuso máximo (`/ponytail`):** reaproveitar os ~14 módulos Rust de mídia/sistema já prontos em `client/src-tauri/src/` (`media_bridge`, WASAPI, PipeWire, WGC, `vault`, `oauth`, `process_monitor`, `updater`).
3. **Migração sem atrito:** o auto-updater do Tauri atual força a atualização para o instalador GPUI `v2.0.0`, preservando o login via Keyring (`vault.rs`).
4. **Execução orquestrada:** ondas paralelas de agentes **Flash (Hydrogen)** para implementação + portões obrigatórios de auditoria com agentes **Neon** após cada onda.

---

## 2. Auditoria `/ponytail-audit` do Aplicativo Atual

### O que o cliente atual faz
App de comunicação estilo Discord (servidores, canais texto/voz, DMs, grupos DM, amizades, chamadas LiveKit com E2EE, compartilhamento de tela/câmera 60fps, detecção de jogos/atividades, modo streamer, 2FA, auditoria e permissões).

### Inventário e Decisões (Reusar vs Portar vs Mesclar vs Deletar)

| Camada Atual | Volume | Decisão | Justificativa (`/ponytail`) |
| :--- | :--- | :--- | :--- |
| `src-tauri/src/media_*`, `screenshare.rs`, `audio.rs`, `process_monitor.rs` | 12 arquivos Rust | **REUSAR direto** → `zerovc-media` | Já são 100% Rust nativo (LiveKit, WGC, WASAPI, PipeWire, X11, cpal, nnnoiseless, nokhwa). |
| `src-tauri/src/vault.rs`, `oauth.rs`, `updater.rs`, `tray.rs`, `platform.rs` | 5 arquivos Rust | **REUSAR / ADAPTAR** → `zerovc-core` / `zerovc-gpui` | Keyring, OAuth loopback e minisign já funcionam; só desacoplar `tauri::AppHandle`. |
| `src-tauri/src/auth_proxy.rs`, `commands.rs`, `lib.rs` | 3 arquivos Rust | **DELETAR** | Só existiam para esconder JWT do WebView e fazer ponte IPC Tauri. |
| `src/crypto/*` (`vodozemac-wasm`, Olm, Megolm, Roster, Backup, CallKeys) | 15 arquivos TS | **PORTAR** → `zerovc-core::crypto` | Usar crate nativo `vodozemac` em Rust (zero WASM, mesma criptografia). |
| `src/stores/*` (15 Zustand stores) | 15 arquivos TS | **PORTAR + MESCLAR** → `zerovc-core::state` | Consolidar em 8 módulos de domínio + event bus (`tokio::sync::broadcast`). |
| `src/lib/api.ts`, `socket.ts`, `slashCommands.ts`, `keybinds.ts` | 4 arquivos TS | **PORTAR** → `zerovc-core` | `reqwest` + `tokio-tungstenite` + tipos compartilhados. |
| `src/lib/desktopBridge.ts`, `rustMediaAdapter.ts`, `livekit.ts`, `audioProcessor.ts`, `audioRouting.ts`, `mobileBackHandler.ts`, `haptics.ts` | 7+ arquivos TS | **DELETAR** | Código legado Web/Capacitor/Electron/WebRTC-JS obsoleto sem versão Web. |
| `src/components/Landing/*`, `AuthScreen.tsx`, `DesktopAuthWebBridge.tsx`, `TurnstileWidget.tsx` | 10+ arquivos TSX | **DELETAR** (substituir por 1 SSR HTML leve `/desktop-auth` no Go) | Sem SPA Web; Turnstile continua rodando no navegador real via página HTML servida pelo backend Go. |
| `src/components/Chat/*` (`ChatArea`, `DMChatArea`, `DMGroupChatArea`, `ConversationView`) | 21 arquivos TSX | **MESCLAR** → 1 `ConversationView` GPUI | Hoje há 3 wrappers quase idênticos sobre o mesmo `conversationEngine`. |
| `src/components/Modals/*` (~42 arquivos) | 42 arquivos TSX | **PORTAR + MESCLAR** (~15 views GPUI) | Unificar `UserProfileModal` + `UserProfileModalFocus`; unificar `DeleteChannel/Message/Server`, `SingleInputModal`, `GlobalConfirmModal` e `LimitAlertModal` em 1 `Dialog` genérico. |

### Achados de Auditoria a Corrigir na Reescrita
1. **Must fix — Vazamento de estado entre stores no React:** falhas de rede/voz precisavam sincronizar 3–4 stores manualmente. No `zerovc-core`, um único `CoreEngine` transacional atualiza o estado e emite eventos tipados.
2. **Must fix — E2EE em `IndexedDB` preso ao WebView:** mover todo o armazenamento de sessões Olm/Megolm e chaves de dispositivo para **SQLite criptografado/protegido** em `zerovc-core::storage` (compatível com Android no futuro).
3. **Should fix — HTTP localhost streaming de vídeo (`media_video_hub.rs`):** hoje codifica/envia I420 via HTTP chunked para um `<canvas>` WebGL no WebView. No GPUI, `zerovc-gpui` lê os frames **em memória direta** do `VideoFrameHub` sem HTTP.
4. **Lean:** eliminar ~100% da stack Node/Vite/React/Tailwind/WebView2/WebKitGTK/Capacitor do cliente desktop.

---

## 3. Arquitetura do Novo Workspace Rust

```mermaid
graph TD
  subgraph "desktop/ (Cargo Workspace)"
    CORE["zerovc-core<br/>(100% Rust puro — UniFFI-ready)<br/>API • WebSocket • SQLite • Keyring<br/>E2EE (vodozemac) • State • OAuth"]
    MEDIA["zerovc-media<br/>(Extraído de src-tauri/src/media_*)<br/>LiveKit • WASAPI • PipeWire<br/>WGC • X11 • cpal • nnnoiseless • nokhwa"]
    GPUI["zerovc-gpui<br/>(Thin UI Shell Desktop)<br/>GPUI + gpui-component • Vídeo 60fps<br/>Modais • Tray • Hotkeys • Updater"]
  end

  GPUI --> CORE
  GPUI --> MEDIA
  MEDIA -. "E2EE CallKey provider" .-> CORE
```

### Estrutura de Pastas Proposta (`desktop/`)
```text
desktop/
├── Cargo.toml                  # Workspace: zerovc-core, zerovc-media, zerovc-gpui
├── crates/
│   ├── zerovc-core/            # ZERO dependência de gpui, winit ou tauri
│   │   └── src/
│   │       ├── api/            # Cliente REST tipado (auth, guilds, channels, dms, friends, games, uploads)
│   │       ├── ws/             # Gateway WebSocket (reconnect backoff, heartbeat, dispatch de eventos)
│   │       ├── storage/        # SQLite (mensagens, settings, E2EE store) + vault.rs (OS Keyring)
│   │       ├── crypto/         # vodozemac nativo: identity, olm, megolm, roster, envelope, call_keys, backup, recovery, attachments
│   │       ├── auth/           # oauth.rs (loopback 127.0.0.1 + state constant-time)
│   │       ├── state/          # CoreEngine + snapshots (auth, guilds, conversations, friends, voice, settings, presence)
│   │       └── events.rs       # CoreEvent enum (broadcast para qualquer UI: GPUI hoje, UniFFI/Kotlin amanhã)
│   ├── zerovc-media/           # Extraído de client/src-tauri/src/
│   │   └── src/
│   │       ├── bridge.rs       # MediaBridge (LiveKit room, mic, speaker, camera, screenshare)
│   │       ├── video_hub.rs    # FrameHub in-memory (watch channel I420 -> RGBA 60fps, sem HTTP!)
│   │       ├── audio_in.rs / audio_out.rs
│   │       ├── camera.rs / screenshare.rs
│   │       ├── screen_win.rs / screen_linux.rs / audio_win.rs / audio_linux.rs
│   │       └── process_monitor.rs
│   └── zerovc-gpui/            # App executável `zerovc` (Windows DX11 + Linux Vulkan)
│       └── src/
│           ├── main.rs         # Bootstrap: zerovc-core + zerovc-media + GPUI App + Tray + SingleInstance
│           ├── theme.rs        # Paleta dark ZeroVC (cores, raios, tipografia)
│           ├── bridge.rs       # Adaptador CoreEvent -> GPUI Entity<T> + cx.notify()
│           ├── video/          # Pipeline de renderização 60fps (VideoSurfaceView)
│           ├── views/          # Auth, MainShell, ServerList, ChannelList, MemberList, UserBar, ConversationView, FriendsView, VoiceStage
│           ├── modals/         # Dialog genérico, ScreenShare, Settings (Profile/Voice/Security/Games), ServerSettings, UserProfile, ImageLightbox
│           └── updater.rs      # Updater nativo minisign (compatível com latest.json)
└── packaging/
    ├── nsis/                   # Script NSIS idêntico ao Tauri (mesmo path, `zerovc.exe`, flag `/S`)
    └── linux/                  # Empacotamento AppImage, .deb, .rpm, .pacman (mesmo nome `zerovc`)
```

---

## 4. Decisões Técnicas Críticas

### 4.1 Vídeo 60fps no GPUI (Screenshare + Câmera)
O GPUI não expõe `wgpu` direto (usa DX11 no Windows e Blade/Vulkan no Linux). Para atingir **60fps lisos sem vazamento de VRAM**:

1. **Worker dedicado de conversão (`zerovc-media`):**
   - Ao invés de transmitir I420 via HTTP localhost, o `VideoFrameHub` converte cada frame I420 → **BGRA/RGBA** usando SIMD (`yuvutils-rs` — ~0.6 ms para 1080p) apenas para streams com viewers ativos (backpressure com slot único: descarta frame antigo se a UI estiver ocupada).
   - Monta `Arc<gpui::RenderImage>` (`image::Frame::new(RgbaImage)`) fora da thread da UI e publica em um `tokio::sync::watch::Sender<Option<Arc<RenderImage>>>`.
2. **Componente `VideoSurfaceView` no `zerovc-gpui`:**
   - Escuta o `watch::Receiver` limitado a 60Hz (`~16ms`) e guarda apenas o `current_frame: Option<Arc<RenderImage>>`.
   - **Prevenção obrigatória de VRAM leak:** sempre que trocar o frame (e no `Drop`), chama `window.drop_image(prev_frame)` para liberar a textura da GPU imediatamente!
   - Renderiza via `gpui::img(frame).object_fit(ObjectFit::Contain)`.
3. **Plano B (se profiling em 4K/múltiplas telas mostrar gargalo de upload):**
   - Trocar apenas o interior do `VideoSurfaceView` por uma superfície nativa subjacente (DirectComposition/DX11 swapchain no Windows; subsurface Vulkan no Linux) sem alterar nenhuma outra parte da UI.

### 4.2 Porte de Estado (`stores/`) + E2EE (`crypto/`)
- **Compatibilidade 100% de protocolo E2EE:** `zerovc-core::crypto` usa o crate Rust oficial **`vodozemac`** (o mesmo compilado para WASM hoje) mantendo exatamente o mesmo formato JSON de `envelope.ts`, `olmSession.ts`, `megolmSession.ts`, `rosterManager.ts`, `backupManager.ts` (PBKDF2/AES-GCM), `callKeys.ts` (HKDF + key ratchet para `IndexedE2EEKeyProvider` do LiveKit) e `attachments.ts` (AES-256-GCM streaming).
- **Persistência SQLite:** substitui `IndexedDB` (`keyStore.ts`) por tabelas locais em SQLite (`olm_account`, `olm_sessions`, `megolm_inbound`, `megolm_outbound`, `device_rosters`, `settings`) em `app_data_dir/zerovc.db`.
- **Golden Test Vectors:** antes de ligar a UI, gerar fixtures JSON reais produzidas pelo cliente JS atual (envelope Olm, envelope Megolm, backup criptografado, chave de call) e validar via `cargo test` que `zerovc-core` descriptografa 100% delas sem perda.

### 4.3 Login pelo Navegador + Cloudflare Turnstile (Sem Versão Web)
- **Cliente GPUI:** tela de login minimalista com botões **"Entrar"** e **"Criar conta"** → chama `zerovc_core::auth::start_browser_login()` (portado direto de `oauth.rs`, com listener `127.0.0.1:<port>` + `state` em tempo constante) → abre o navegador padrão → recebe `code` → troca pelo JWT → salva em `vault.rs`.
- **Backend Go ([auth_handlers.go](file:///C:/Users/Aluno%20CtrlPlay%204/backend/internal/handlers/auth_handlers.go)):**
  - Adicionar rota SSR leve `GET /desktop-auth` servindo uma página HTML/CSS/JS enxuta (~150 linhas, zero React/Vite) com Login, Registro, 2FA e o widget oficial do **Cloudflare Turnstile** em HTTPS real.
  - Manter uma página HTML estática leve `/download` para baixar os instaladores.
  - Remover o build `npm ci && npm run build` do `deploy.yml` quando o SPA Web for aposentado.

### 4.4 Ponte de Auto-Update Forçado (Tauri `v1.x` → GPUI `v2.0.0`)

> [!IMPORTANT]
> **Sim, funciona nos dois sistemas (Windows e Linux)** usando a chave minisign já embutida no Tauri (`TAURI_SIGNING_PRIVATE_KEY`) e o mesmo `latest.json`.

1. **Release Bridge no Tauri (`v1.1.17` — última versão Tauri):**
   - Em `updater.rs` / frontend: se `update.version` tiver major `>= 2` (ex.: `2.0.0`), exibir **modal bloqueante obrigatório** ("Nova versão nativa do ZeroVC disponível") sem opção de fechar e com botão único **"Atualizar agora"** (ou auto-iniciar `restart_to_update`).
   - Antes de reiniciar para atualizar, exportar preferências básicas do `localStorage` (`settingsStore`, `registeredGamesStore`) para `app_data_dir/migrated_settings.json` para o GPUI importar no primeiro boot.
2. **Release GPUI (`v2.0.0`) em `desktop-release.yml`:**
   - **Windows:** empacotar `zerovc.exe` (GPUI) em `ZeroVC-Setup.exe` via NSIS na **mesma pasta de instalação**, mesmo nome `zerovc.exe`, suportando `/S` silencioso, e assinar com `TAURI_SIGNING_PRIVATE_KEY` (`ZeroVC-Setup.exe.sig`).
   - **Linux:** gerar `ZeroVC.AppImage`, `ZeroVC.deb`, `ZeroVC.rpm`, `ZeroVC.pacman` mantendo o nome de pacote `zerovc` e binário `/usr/bin/zerovc`, todos assinados com `TAURI_SIGNING_PRIVATE_KEY`.
   - Publicar o mesmo `latest.json` no GitHub Releases.
3. **Transição para o usuário:** o Tauri baixa, valida minisign, executa o instalador GPUI sobrescrevendo a si mesmo, e reinicia direto no ZeroVC GPUI **já logado** via Keyring (`vault.rs`).

---

## 5. Orquestração de Agentes (Flash / Hydrogen + Auditoria Neon)

A execução será dividida em **5 Ondas (Waves)**. Em cada onda:
- **Coordenador (Sessão principal):** define interfaces/traits, gerencia `Cargo.toml` e faz a integração final.
- **Agentes Implementadores (`flash` / Hydrogen):** executam tarefas independentes em paralelo com **posse exclusiva de arquivos** (zero conflito de merge).
- **Agente Auditor (`neon` / Pro-tier):** roda **ao final de cada onda** uma auditoria obrigatória (`/ponytail-audit` + segurança + leaks + compatibilidade de protocolo) antes de liberar a onda seguinte.

```mermaid
flowchart LR
  W1["Wave 1: Core + Media<br/>3x Flash (paralelo)"] --> A1["Gate 1: Auditor Neon<br/>(E2EE vectors + API + Media)"]
  A1 --> W2["Wave 2: Auth SSR + Bridge<br/>2x Flash (paralelo)"]
  W2 --> A2["Gate 2: Auditor Neon<br/>(CSRF/Turnstile + Updater sig)"]
  A2 --> W3["Wave 3: GPUI Shell + Chat<br/>3x Flash (paralelo)"]
  W3 --> A3["Gate 3: Auditor Neon<br/>(Zero rede na UI + VirtualList)"]
  A3 --> W4["Wave 4: GPUI Voz 60fps + Modais<br/>3x Flash (paralelo)"]
  W4 --> A4["Gate 4: Auditor Neon<br/>(VRAM drop_image + 60fps + UX)"]
  A4 --> W5["Wave 5: Packaging + Cutover<br/>2x Flash + Auditor Neon Final"]
```

### Detalhamento das Ondas

#### Wave 1 — Fundação Rust (`zerovc-core` + `zerovc-media`)
- **Flash-1 (`zerovc-core` Network & Storage):** cria workspace `desktop/`, `api/` (`reqwest`), `ws/` (`tokio-tungstenite`), `storage/` (SQLite + `vault.rs`), `auth/` (`oauth.rs`) e `state/` (`CoreEngine` + `CoreEvent`).
- **Flash-2 (`zerovc-core` E2EE):** porta os 15 arquivos de `client/src/crypto/` para `vodozemac` nativo + `call_keys` + `backup` + `attachments` + testes com golden vectors do cliente JS.
- **Flash-3 (`zerovc-media`):** extrai `media_bridge.rs`, áudio/vídeo/screenshare (Win+Linux) e `process_monitor.rs` de `src-tauri` para `zerovc-media`, substitui o streaming HTTP do `VideoFrameHub` por canal in-memory I420→RGBA (`yuvutils-rs`) e adiciona gravador/player nativo de **Voice Notes** (`cpal` + decode/playback) para o chat.
- **Auditor Neon (Gate 1):** valida zero dependências de UI em `zerovc-core`, segurança de criptografia/zeroize/CSRF, ausência de locks segurados em `await` e `cargo test --workspace`.

#### Wave 2 — Backend Auth SSR + Ponte de Auto-Update no Tauri
- **Flash-4 (Backend Go):** cria página SSR `/desktop-auth` (login + registro + 2FA + Cloudflare Turnstile em HTTPS) + página estática `/download` em `backend/internal/handlers/`.
- **Flash-5 (Tauri Bridge `v1.1.17`):** adiciona modal de update obrigatório para `version >= 2.0.0` + exportação de `migrated_settings.json` em `client/src-tauri/`.
- **Auditor Neon (Gate 2):** valida segurança do `/desktop-auth` (CSRF, `POST` obrigatório, validação de `callback` apenas `127.0.0.1`, Turnstile `siteverify`) e testes do updater.

#### Wave 3 — GPUI Shell, Navegação, Chat e DMs
- **Flash-6 (Shell + Sidebars):** `main.rs`, tema dark ZeroVC, `TitleBar`, `ServerList`, `ChannelList`, `MemberList`, `UserBar` (com anel verde de fala e barra de jogo), `FriendsView`, `DMChannelList`, `Tray` + `SingleInstance`.
- **Flash-7 (ConversationView):** `ConversationView` unificado (Guild + DM + DMGroup) com lista virtualizada, `MessageItem`, markdown/formatação, anexos/imagens, **VoiceNotePlayer** e **VoiceRecorder** (gravação/player de áudio no chat), reações, `TypingIndicator`, `MessageInput` (upload, reply, edit, slash commands, **Emoji & GIF Picker** com favoritos Klipy), busca e mensagens fixadas.
- **Flash-8 (Bridge & State Sync):** adaptador `CoreEvent` → `Entity<T>` no GPUI, persistência de `migrated_settings.json`, notificações nativas e `StreamerModeBanner`.
- **Auditor Neon (Gate 3):** audita que **nenhum arquivo em `zerovc-gpui`** importa `reqwest`, `tungstenite` ou `vodozemac`, verifica performance de scroll/re-renders e ausência de panics em unwrap.

#### Wave 4 — GPUI Voz, Vídeo 60fps e Modais/Configurações
- **Flash-9 (Voz + Vídeo 60fps):** `VideoSurfaceView` (`RenderImage` + `window.drop_image`), `CallStage`, `VoiceRoom`, `ParticipantCard`, `ParticipantVolumePopover`, `VoiceControlBar`, `VoiceFloatingPiP`, `FullscreenVideoOverlay`, `IncomingCallModal`, `ActiveCallOverlay`, `ScreenShareModal` (com previews nativos).
- **Flash-10 (Settings & Modais de Usuário):** `SettingsModal` (Account, Profile + crop, Appearance, VoiceVideo, Privacy, Security/2FA/Sessions, Keybinds, Notifications, StreamerMode, RegisteredGames), `UserProfileModal` unificado, `RecoveryKeyModal`.
- **Flash-11 (Modais de Servidor & Dialog genérico):** `ServerSettingsModal` (Profile, Roles/Permissions, Members, Invites, Emojis, AuditLog), `ChannelSettingsModal`, `CreateServer/Channel/Category/DMGroup`, `InviteModal`, `ImageLightbox` e `Dialog` genérico.
- **Auditor Neon (Gate 4):** audita memória/VRAM durante 5 min de screenshare 60fps (verifica `drop_image`), verifica reconexão LiveKit + E2EE de voz e revisão `/ponytail-audit` completa de código duplicado/morto.

#### Wave 5 — Empacotamento, CI/CD e Cutover (`v2.0.0`)
- **Flash-12 (Packaging & CI):** scripts NSIS (`ZeroVC-Setup.exe` compatível com Tauri updater) + pacotes Linux (`AppImage`, `.deb`, `.rpm`, `.pacman`), assinatura minisign, `latest.json`, novo `desktop-release.yml` e limpeza da versão Web no `deploy.yml`.
- **Auditor Neon (Gate Final):** teste end-to-end de upgrade real **Tauri `v1.1.17` → GPUI `v2.0.0`** (Windows + Linux), verificação de assinatura minisign, login preservado via Keyring e checklist de regressão.

---

## 6. Decisões Confirmadas (Alinhadas com o Usuário)

- **Site público (`zerovc.safiroko.xyz`):** versão Web do chat/voz aposentada; o backend Go servirá apenas `/desktop-auth` (login/registro/2FA + Cloudflare Turnstile em HTTPS) e uma página simples `/download` para os instaladores.
- **Voice Notes e GIF Picker:** ambos **incluídos na `v2.0.0` GPUI** (gravação/player de áudio via `zerovc-media` + Emoji/GIF Picker com favoritos Klipy na Wave 3).
- **Baseline limpa:** alterações pendentes do app atual (ícones locais na VPS sem cache em RAM + ajustes de UI no perfil/UserBar/MemberList) commitadas antes do início da Wave 1.

---

## 7. Verification Plan

### Automated Tests
- `cargo test --workspace` em `desktop/`:
  - Testes de protocolo E2EE com golden vectors do cliente JS (Olm, Megolm, Backup, CallKeys, Attachments).
  - Testes de `zerovc-core` (API mock, WS reconnect, SQLite persistence, OAuth state constant-time).
  - Testes de `zerovc-media` (WASAPI loopback, BGRA→I420→RGBA, `VideoFrameHub` backpressure, `process_monitor`).
  - Testes do updater minisign (`verify_minisign_file`).
- `go test ./...` em `backend/` (incluindo testes do novo `/desktop-auth` SSR + Turnstile).

### Manual Verification
1. **Upgrade real Tauri → GPUI:** instalar `v1.1.17` (Tauri), apontar para release `v2.0.0` (GPUI), confirmar modal obrigatório, download, validação minisign, substituição do executável e abertura direta no GPUI já logado.
2. **Login limpo:** deslogar, clicar em "Entrar", completar Turnstile no navegador em `/desktop-auth`, confirmar retorno automático ao GPUI autenticado.
3. **E2EE cross-client:** trocar mensagens criptografadas e restaurar backup de chaves criado na versão anterior.
4. **Call + Screenshare 60fps:** entrar em call de voz, iniciar compartilhamento de tela 1080p60 e monitorar RAM/VRAM estáveis no Gerenciador de Tarefas / `nvidia-smi`.
