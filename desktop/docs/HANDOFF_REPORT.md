# Relatório de Continuação — ZeroVC GPUI v2 (`feat/gpui-v2`)

> **Branch enviada para o GitHub:** `origin/feat/gpui-v2` (HEAD: `f0125dd2`)  
> **Para retomar em casa:**
> ```bash
> git fetch origin
> git checkout feat/gpui-v2
> ```

---

## 1. O que JÁ está pronto, compilando e testado

| Onda | Commit | Status | O que inclui |
| :--- | :--- | :--- | :--- |
| **Baseline** | `0c588b24` | ✅ Pronto | Ícones de jogos salvos no disco da VPS (`/assets/activity_icons/`, zero cache em RAM) + iTunes Search API + validação 1:1 + ajustes de UI (perfil/UserBar/MemberList). |
| **Wave 1 + Gate 1 (Neon)** | `b82d8eea` | ✅ Aprovado (`53/53` testes) | Workspace `desktop/` com `zerovc-core` (API REST, WebSocket, SQLite, Keyring `vault.rs` compatível com Tauri, OAuth loopback, E2EE nativo `vodozemac` v1) e `zerovc-media` (`MediaBridge` sem Tauri, `VideoFrameHub` 60fps in-memory RGBA, WASAPI/PipeWire/WGC/X11, `VoiceNoteRecorder`/`VoiceNotePlayer`, `process_monitor`). Todos os 6 Must-Fix do Neon corrigidos. |
| **Wave 2 + Gate 2 (Neon)** | `ce3726ab` | ✅ Aprovado (`19/19` testes + `tsc`) | Páginas SSR Go `GET /desktop-auth` (login/registro/2FA + Cloudflare Turnstile + validação estrita `127.0.0.1`) e `GET /download`; ponte de atualização obrigatória no Tauri (`MandatoryUpdateModal.tsx` para `v2.0.0+` + `export_migrated_settings` com proteção de symlinks/segredos). Todos os 4 Must-Fix do Neon corrigidos. |
| **Wave 3 + Gate 3 (Neon)** | `dff0eb1a` + `eb2d4c58` | ✅ Aprovado (`cargo check` = 0 erros) | `zerovc-core::updater` (minisign + HTTPS-only + NSIS/AppImage/pkexec), `CoreHttpClient` no `main.rs`, `AppBridge`, `theme.rs`, `AuthView`, `TitleBar`, `ServerList`, `ChannelList`, `DMChannelList`, `MemberList`, `UserBar`, `FriendsView`, `MainShell`, `ConversationView` unificado, `VoiceNoteRecorder/Player`, `EmojiGifPickerView`. Todos os 6 Must-Fix do Neon corrigidos. |
| **Wave 4** | `f0125dd2` | ✅ Compilando (`cargo check` = 0 erros) | `VideoSurfaceView` (60fps BGRA `RenderImage` + `window.drop_image`), `VoiceStageView`, `VoiceFloatingPiP`, `IncomingCallOverlay`, `ScreenShareModal` (com decoder BMP nativo), `SettingsModal` (7 abas), `UserProfileModal` unificado, `RecoveryKeyModal`, `ServerSettingsModal`, `DialogView`, `CreateServer/Channel/Invite/ImageLightbox`. |

---

## 2. O que FALTA fazer em casa (Checklist na ordem)

### Passo 1 — Rodar Gate 4 (Auditoria Neon na Wave 4) + 2 ajustes rápidos
- [ ] Rodar **Auditor Neon** nos arquivos criados na Wave 4 (`video/surface.rs`, `views/voice/stage.rs`, `modals/*.rs`, `views/shell.rs`) focando em:
  - Vazamento de VRAM (`window.drop_image` / `cx.drop_image`) em 60fps no `VideoSurfaceView` e thumbnails do `ScreenShareModal`.
  - Checagem de bounds/overflow no decoder BMP do `ScreenShareModal`.
  - Limpeza de `Zeroizing` / tarefas no `RecoveryKeyModal` e `SettingsModal`.
- [ ] Limpar os 2 warnings menores de import não usado (`video/surface.rs` e `views/voice/mod.rs`).
- [ ] *(Opcional, já mapeado pelo Flash-11)* Adicionar em `zerovc-core/src/api/mod.rs` os endpoints de moderação de servidor que ainda não foram expostos lá (`/guilds/{id}/members/{uid}/kick`, `/bans`, `/mute`, `/audit-logs`) e conectar nos 2 pontos marcados em `modals/server_settings.rs`.

### Passo 2 — Teste local interativo do cliente GPUI (`cargo run`)
- [ ] Rodar o binário nativo em casa para validar visualmente e testar fluxo real:
  ```powershell
  Set-Location desktop
  cargo run -p zerovc-gpui
  ```
- [ ] Testar checklist visual/funcional:
  1. Login automático pelo Keyring existente (ou login pelo navegador via `/desktop-auth` com Turnstile).
  2. Carregamento de avatares, ícones de servidores, GIFs Klipy e envio de mensagens / Voice Notes.
  3. Entrar em call de voz, testar anel verde na `UserBar`, câmera e screenshare 1080p60 (observar RAM/VRAM no Gerenciador de Tarefas).
  4. Testar E2EE (trocar mensagem + restaurar backup via `RecoveryKeyModal`).

### Passo 3 — Wave 5: Packaging, CI/CD e Cutover (`v1.1.17` → `v2.0.0`)
- [ ] **Windows NSIS (`desktop/packaging/nsis/`):** criar script `.nsi` empacotando `zerovc.exe` (GPUI) em `ZeroVC-Setup.exe`:
  - Mesmo caminho de instalação e mesmo nome `zerovc.exe` do Tauri atual.
  - Suportar flag `/S` (instalação silenciosa chamada pelo `tauri-plugin-updater`).
  - Assinar com `TAURI_SIGNING_PRIVATE_KEY` (`ZeroVC-Setup.exe.sig`).
- [ ] **Linux (`desktop/packaging/linux/`):** empacotar `ZeroVC.AppImage`, `ZeroVC.deb`, `ZeroVC.rpm` e `ZeroVC.pacman` (mantendo nome do pacote `zerovc` e `/usr/bin/zerovc`), todos assinados com `TAURI_SIGNING_PRIVATE_KEY`.
- [ ] **Workflows GitHub Actions:**
  - Atualizar `.github/workflows/ci.yml` para rodar `cargo test --workspace` em `desktop/` (Windows + Linux).
  - Atualizar `.github/workflows/desktop-release.yml` para compilar `desktop/` (GPUI) e gerar `latest.json` no formato compatível com o updater.
  - Atualizar `.github/workflows/deploy.yml` removendo o build do SPA Web (`npm ci && npm run build`) quando decidir aposentar a versão Web (mantendo `/desktop-auth` e `/download` servidos direto pelo Go).
- [ ] **Release de transição (Bridge):**
  1. Publicar primeiro a última versão Tauri (`v1.1.17`) contendo o `MandatoryUpdateModal` + `export_migrated_settings` (ou já partir para `v2.0.0` se aceitar que usuários atuais cliquem no botão de update manualmente).
  2. Fazer merge `feat/gpui-v2` → `main` e criar a tag `v2.0.0` para disparar o release GPUI.
  3. Validar upgrade real **Tauri `v1.1.17` → GPUI `v2.0.0`** no Windows e Linux (assinatura minisign + substituição do binário + sessão preservada via Keyring).
