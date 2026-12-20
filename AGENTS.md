# ZeroVC — Regras de Arquitetura, Negócio e Desenvolvimento para Agentes

Este documento define as regras obrigatórias para qualquer agente que trabalhe neste repositório. Regras complementares de deploy residem em `.agents/rules/` (`deployment-workflow.md`, `docker-coolify-deploy.md`).

---

## 1. Arquitetura do Repositório

O ZeroVC é 100% nativo (sem versão Web, TypeScript, React, Electron, Tauri ou Capacitor):

- **Backend Go (`backend/`):** API REST, WebSocket, autenticação JWT, permissões, E2EE, integração LiveKit, distribuição de downloads (`DOWNLOADS_DIR`) e arquivos estáticos (`STATIC_DIR`).
- **Workspace Rust (`desktop/`):**
  - `desktop/crates/zerovc-core`: lógica de domínio compartilhada, cliente HTTP/WebSocket, estado e E2EE.
  - `desktop/crates/zerovc-media`: captura e pipeline de áudio/vídeo/screen share (LiveKit/WebRTC).
  - `desktop/crates/zerovc-ffi`: bridge **UniFFI** expondo o core/media em Rust para o app Android (`uniffi-bindgen`).
  - `desktop/crates/zerovc-gpui`: cliente Desktop nativo (Windows e Linux) construído em **GPUI**.
  - Ícones e assets desktop ficam em `desktop/assets/icons/`.
- **Android Nativo (`android/`):** aplicativo em **Kotlin / Jetpack Compose** consumindo `libzerovc_ffi.so` via bindings gerados pelo `uniffi-bindgen`.

---

## 2. Regras de Negócio e Segurança

- **Permissões (Servidor vs. Canal):**
  - Permissões explícitas de canal/categoria (Permitir/Negar) sempre sobrescrevem a permissão geral do cargo no servidor.
  - Quando em estado neutro (`inherit`), a permissão efetiva herda da categoria (se houver) e, na ausência, do cargo no servidor.
  - A hierarquia de cargos (não editar cargos iguais ou superiores ao maior cargo do usuário) deve ser validada tanto nos clientes nativos quanto no backend Go, incluindo filtro de audiência E2EE.
- **Screen Share & Áudio (Linux e Windows):**
  - Durante o compartilhamento de tela, **NUNCA** permitir o broadcast/captura do áudio do próprio aplicativo ZeroVC.
  - Garantir exclusão da fonte própria em todas as plataformas desktop (exclusão de processo/janela na captura WASAPI no Windows e exclusão do stream/sink do próprio app no Linux PipeWire/PulseAudio) para evitar eco e microfonia em loop.
- **Alterações Não Salvas (Configurações de Servidor, Canal e Perfil):**
  - Alterações em rascunho nos painéis de configuração que sincronizam com o servidor devem permanecer em estado local até o usuário confirmar explicitamente o salvamento (permitindo reverter). Preferências exclusivamente locais podem ser aplicadas imediatamente.

---

## 3. Validação, Build e Controle de Versão

- **Backend Go:** `cd backend && go vet ./... && go test -race ./... && go build -v ./...`
- **Desktop / Core Rust:** `cd desktop && cargo test -p zerovc-core -p zerovc-media -p zerovc-ffi && cargo check --workspace`
- **Android (FFI + Kotlin):**
  - Em `desktop/`: `cargo ndk -t arm64-v8a -o ../android/app/src/main/jniLibs build -p zerovc-ffi`
  - Gerar bindings Kotlin: `cargo run -p zerovc-ffi --bin uniffi-bindgen -- generate --library target/aarch64-linux-android/debug/libzerovc_ffi.so --language kotlin --out-dir ../android/app/src/main/java`
  - Em `android/`: `./gradlew :app:assembleDebug`
- **Git:** nunca executar `git push` automaticamente sem solicitação explícita do usuário.
- **Segredos:** nunca commitar keystores (`*.jks`), `android/keystore.properties`, `android/local.properties` ou arquivos `.env`.
