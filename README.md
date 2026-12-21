# ⚡ ZeroVC

> Plataforma de chat de texto, canais de voz WebRTC e transmissão de tela 100% nativa (**Desktop em Rust/GPUI**, **Android em Kotlin/Jetpack Compose** e **Backend em Go**), com suporte a Criptografia Ponta a Ponta (E2EE) e servidor local sob demanda via **Radmin VPN**.

---

## 🎯 Arquitetura

```
[ Clientes Nativos (Desktop GPUI / Android Compose) ]
       │
       ├─── (WebSocket + REST) ───────────► [ ZeroVC Gateway / API (Go) ] ~30 MB RAM
       │                                            │
       │                                            ├──► [ PostgreSQL 16 ] ~150 MB RAM
       │                                            │
       └─── (WebRTC UDP Opus/Video) ──────► [ LiveKit SFU Server ] ~120 MB RAM
```

* **Backend Go (`backend/`):** API REST, WebSocket, autenticação JWT, permissões, E2EE e integração LiveKit.
* **Desktop Nativo (`desktop/`):** Rust + GPUI (Windows e Linux), captura de tela/áudio nativa com exclusão do próprio áudio.
* **Android Nativo (`android/`):** Kotlin + Jetpack Compose consumindo `zerovc-core`/`zerovc-media` via UniFFI (`zerovc-ffi`).

---

## 🚀 Servidor Local Sob Demanda (Radmin VPN)

Ideal para jogar com amigos sem pagar VPS: você abre o servidor apenas quando quiser e fecha quando terminar (preservando mensagens, usuários e servidores no Docker volume).

### Pré-requisitos
* **Docker Desktop** (Windows) ou **Docker / Podman com Compose** (Linux).
* **Radmin VPN** conectado entre você e seus amigos (também funciona com **Tailscale** ou rede **LAN**).

### Windows (1 clique)
1. Dê duplo clique em `scripts\start-server.bat`.
2. O script detecta automaticamente seu IP do Radmin (`26.x.x.x`), gera `deploy\.env.local` com segredos aleatórios na 1ª execução, sobe **PostgreSQL + LiveKit + Backend** e aguarda o `/health`.
3. Ao final, o endereço `http://IP_DO_RADMIN:8080` é exibido e copiado para a área de transferência.
4. Para parar (sem perder dados): duplo clique em `scripts\stop-server.bat`.

### Linux (1 comando)
```bash
./scripts/start-server.sh
```
Você também pode informar o IP explicitamente:
```bash
./scripts/start-server.sh --ip 26.10.20.30
```
Para parar (sem perder dados):
```bash
./scripts/stop-server.sh
```

### Como conectar pelo Desktop e Android
1. Abra o aplicativo ZeroVC (Desktop ou Android).
2. Na tela de login/registro (`AuthScreen`), informe o endereço do servidor:
   ```
   IP_DO_RADMIN:8080
   ```
   (ex.: `26.10.20.30:8080` ou `http://26.10.20.30:8080`).
3. No modo local (`APP_ENV=local` sem `RESEND_API_KEY`), novas contas são ativadas imediatamente sem precisar confirmar e-mail.

> **Nota sobre voz/vídeo:** O backend usa `LIVEKIT_PUBLIC_URL=auto`, então o endereço do LiveKit é derivado automaticamente do host usado pelo cliente (`ws://IP_DO_RADMIN:7880`).

---

## 🔒 Portas e Firewall

Libere estas portas no firewall do computador anfitrião (Windows Defender Firewall / `ufw`) para o tráfego da VPN/LAN:

| Porta | Protocolo | Função |
| :--- | :--- | :--- |
| `8080` | TCP | API REST e Gateway WebSocket |
| `7880` | TCP | LiveKit HTTP/WebSocket Signal |
| `7881` | TCP | LiveKit Fallback |
| `7882` | UDP | WebRTC Media Primary |
| `50000-50050` | UDP | WebRTC ICE UDP Port Range |

---

## 📧 Como ativar verificação de e-mail e configurar Resend / SMTP

Por padrão no servidor local (`deploy/.env.local`), `REQUIRE_EMAIL_VERIFICATION=false` para facilitar o uso imediato com amigos.

Se quiser exigir verificação de e-mail ao criar contas:

1. Crie uma conta em [Resend](https://resend.com/), verifique seu domínio (ou use um remetente permitido pelo Resend) e gere uma **API Key**.
2. Edite o arquivo `deploy/.env.local` e defina:
   ```env
   REQUIRE_EMAIL_VERIFICATION=true
   RESEND_API_KEY=re_sua_chave_aqui
   RESEND_FROM_EMAIL=ZeroVC <noreply@seudominio.com>
   ```
   *(O ZeroVC usa a API HTTP do Resend para envio transacional — não requer servidor SMTP externo.)*
3. Reinicie o servidor para aplicar as mudanças:
   * **Linux:** `./scripts/stop-server.sh && ./scripts/start-server.sh`
   * **Windows:** execute `scripts\stop-server.bat` e depois `scripts\start-server.bat`
4. Você pode confirmar o estado ativo em `http://127.0.0.1:8080/health` no campo `"require_email_verification"`.

> **Em produção (`APP_ENV=production`):** a verificação de e-mail permanece **obrigatória por padrão** mesmo que `REQUIRE_EMAIL_VERIFICATION` não esteja definido.

---

## 🌐 Deploy em Produção (VPS / Coolify)

Para produção com SSL/Traefik, utilize `deploy/docker-compose.yml` (ou `deploy/docker-compose.coolify.yml`) e `deploy/.env.example`.

```bash
cp deploy/.env.example deploy/.env
docker compose -f deploy/docker-compose.yml up -d --build
```

---

## 🗄️ Estrutura do Banco de Dados (PostgreSQL)

O schema do banco está em `backend/internal/database/schema.sql` e é aplicado automaticamente na inicialização do backend.
