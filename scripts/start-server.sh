#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$ROOT_DIR/deploy/.env.local"
COMPOSE_FILE="$ROOT_DIR/deploy/docker-compose.local.yml"

CLI_IP=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --ip)
      CLI_IP="${2:-}"
      if [[ -z "$CLI_IP" ]]; then
        echo "Erro: --ip requer um endereco IPv4/IPv6." >&2
        exit 1
      fi
      shift 2
      ;;
    -h|--help)
      echo "Uso: ./scripts/start-server.sh [--ip <IP>]"
      exit 0
      ;;
    *)
      echo "Opcao desconhecida: $1" >&2
      exit 1
      ;;
  esac
done

RUNTIME_MODE=""
COMPOSE_CMD=()

detect_runtime() {
  if command -v docker >/dev/null 2>&1 && docker compose version >/dev/null 2>&1; then
    RUNTIME_MODE="compose"
    COMPOSE_CMD=(docker compose)
  elif command -v podman >/dev/null 2>&1 && podman compose version >/dev/null 2>&1; then
    RUNTIME_MODE="compose"
    COMPOSE_CMD=(podman compose)
  elif command -v podman-compose >/dev/null 2>&1; then
    RUNTIME_MODE="compose"
    COMPOSE_CMD=(podman-compose)
  elif command -v podman >/dev/null 2>&1; then
    RUNTIME_MODE="podman"
  else
    echo "Erro: nem Docker nem Podman foram encontrados." >&2
    exit 1
  fi
}

start_with_podman() {
  local pg_db pg_user pg_pass jwt_sec lk_key lk_sec lk_port req_verify resend_key resend_from
  pg_db="$(get_env_value "POSTGRES_DB" "zerovc")"
  pg_user="$(get_env_value "POSTGRES_USER" "zerovc_user")"
  pg_pass="$(get_env_value "POSTGRES_PASSWORD" "")"
  jwt_sec="$(get_env_value "JWT_SECRET" "")"
  lk_key="$(get_env_value "LIVEKIT_API_KEY" "")"
  lk_sec="$(get_env_value "LIVEKIT_API_SECRET" "")"
  lk_port="$(get_env_value "LIVEKIT_PUBLIC_PORT" "7880")"
  req_verify="$(get_env_value "REQUIRE_EMAIL_VERIFICATION" "false")"
  resend_key="$(get_env_value "RESEND_API_KEY" "")"
  resend_from="$(get_env_value "RESEND_FROM_EMAIL" "ZeroVC <noreply@localhost>")"

  podman network exists zerovc-local-net 2>/dev/null || podman network create zerovc-local-net >/dev/null
  podman volume exists zerovc_pgdata_local 2>/dev/null || podman volume create zerovc_pgdata_local >/dev/null
  podman volume exists zerovc_assets_local 2>/dev/null || podman volume create zerovc_assets_local >/dev/null

  podman rm -f zerovc-backend-local zerovc-livekit-local zerovc-postgres-local >/dev/null 2>&1 || true

  echo "Iniciando Postgres (zerovc-postgres-local)..."
  podman run -d --name zerovc-postgres-local \
    --network zerovc-local-net --network-alias postgres \
    --restart unless-stopped \
    -e "POSTGRES_DB=${pg_db}" \
    -e "POSTGRES_USER=${pg_user}" \
    -e "POSTGRES_PASSWORD=${pg_pass}" \
    -v zerovc_pgdata_local:/var/lib/postgresql/data \
    -v "${ROOT_DIR}/deploy/postgres-tuned.conf:/etc/postgresql/postgresql.conf:ro,Z" \
    docker.io/library/postgres:16-alpine \
    postgres -c config_file=/etc/postgresql/postgresql.conf >/dev/null

  echo "Aguardando Postgres ficar pronto..."
  for _ in $(seq 1 30); do
    if podman exec zerovc-postgres-local pg_isready -U "${pg_user}" -d "${pg_db}" >/dev/null 2>&1; then
      break
    fi
    sleep 1
  done

  echo "Iniciando LiveKit (zerovc-livekit-local) com --node-ip ${HOST_IP}..."
  podman run -d --name zerovc-livekit-local \
    --network zerovc-local-net --network-alias livekit \
    --restart unless-stopped \
    -e "LIVEKIT_KEYS=${lk_key}: ${lk_sec}" \
    -e "NODE_IP=${HOST_IP}" \
    -v "${ROOT_DIR}/deploy/livekit.yaml:/etc/livekit.yaml:ro,Z" \
    -p "${lk_port}:7880" \
    -p 7881:7881 \
    -p 7882:7882/udp \
    -p 50000-50050:50000-50050/udp \
    docker.io/livekit/livekit-server:latest \
    --config /etc/livekit.yaml --node-ip "${HOST_IP}" >/dev/null

  echo "Construindo imagem do backend Go (zerovc-backend-local)..."
  podman build -t zerovc-backend-local:latest -f "${ROOT_DIR}/backend/Dockerfile" "${ROOT_DIR}/backend"

  echo "Iniciando backend Go (zerovc-backend-local) na porta ${PORT}..."
  podman run -d --name zerovc-backend-local \
    --network zerovc-local-net \
    --restart unless-stopped \
    -p "${PORT}:8080" \
    -e PORT=8080 \
    -e APP_ENV=local \
    -e UPLOAD_DIR=/app/assets \
    -e DOWNLOADS_DIR=/app/downloads \
    -e STATIC_DIR=/app/static \
    -e "DATABASE_URL=postgres://${pg_user}:${pg_pass}@postgres:5432/${pg_db}?sslmode=disable" \
    -e "JWT_SECRET=${jwt_sec}" \
    -e LIVEKIT_URL=ws://livekit:7880 \
    -e LIVEKIT_PUBLIC_URL=auto \
    -e "LIVEKIT_PUBLIC_PORT=${lk_port}" \
    -e "LIVEKIT_API_KEY=${lk_key}" \
    -e "LIVEKIT_API_SECRET=${lk_sec}" \
    -e "APP_URL=http://${HOST_IP}:${PORT}" \
    -e "REQUIRE_EMAIL_VERIFICATION=${req_verify}" \
    -e "RESEND_API_KEY=${resend_key}" \
    -e "RESEND_FROM_EMAIL=${resend_from}" \
    -v zerovc_assets_local:/app/assets \
    zerovc-backend-local:latest >/dev/null
}

generate_secret() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 32
  elif command -v python3 >/dev/null 2>&1; then
    python3 -c 'import secrets; print(secrets.token_hex(32))'
  else
    echo "Erro: instale openssl ou python3 para gerar segredos aleatorios." >&2
    exit 1
  fi
}

detect_ip() {
  local ips=""
  if command -v ip >/dev/null 2>&1; then
    ips="$(ip -4 -o addr show scope global 2>/dev/null | awk '{print $4}' | cut -d/ -f1 || true)"
  elif command -v hostname >/dev/null 2>&1; then
    ips="$(hostname -I 2>/dev/null | tr ' ' '\n' || true)"
  fi

  local ip_radmin ip_tailscale ip_lan
  ip_radmin="$(printf '%s\n' "$ips" | grep -E '^26\.' | head -n1 || true)"
  if [[ -n "$ip_radmin" ]]; then
    echo "$ip_radmin"
    return
  fi

  ip_tailscale="$(printf '%s\n' "$ips" | grep -E '^100\.' | head -n1 || true)"
  if [[ -n "$ip_tailscale" ]]; then
    echo "$ip_tailscale"
    return
  fi

  ip_lan="$(printf '%s\n' "$ips" | grep -E '^(192\.168\.|10\.|172\.(1[6-9]|2[0-9]|3[0-1])\.)' | head -n1 || true)"
  if [[ -n "$ip_lan" ]]; then
    echo "$ip_lan"
    return
  fi

  echo "127.0.0.1"
}

get_env_value() {
  local key="$1"
  local default="$2"
  if [[ -f "$ENV_FILE" ]]; then
    local val
    val="$(grep -E "^${key}=" "$ENV_FILE" | tail -n1 | cut -d= -f2- || true)"
    if [[ -n "$val" ]]; then
      echo "$val"
      return
    fi
  fi
  echo "$default"
}

set_env_value() {
  local key="$1"
  local value="$2"
  if grep -qE "^${key}=" "$ENV_FILE"; then
    local tmp
    tmp="$(mktemp)"
    awk -v k="$key" -v v="$value" 'BEGIN{FS=OFS="="} $1==k{$0=k"="v} {print}' "$ENV_FILE" > "$tmp"
    mv "$tmp" "$ENV_FILE"
  else
    printf '%s=%s\n' "$key" "$value" >> "$ENV_FILE"
  fi
}

detect_runtime

if [[ ! -f "$ENV_FILE" ]]; then
  echo "Criando $ENV_FILE com segredos aleatorios..."
  PG_PASS="$(generate_secret)"
  JWT_SEC="$(generate_secret)"
  LK_KEY="zerovc_$(generate_secret | cut -c1-12)"
  LK_SEC="$(generate_secret)"
  cat > "$ENV_FILE" <<EOF
HOST_IP=127.0.0.1
PORT=8080
POSTGRES_DB=zerovc
POSTGRES_USER=zerovc_user
POSTGRES_PASSWORD=${PG_PASS}
JWT_SECRET=${JWT_SEC}
LIVEKIT_API_KEY=${LK_KEY}
LIVEKIT_API_SECRET=${LK_SEC}
LIVEKIT_PUBLIC_PORT=7880
REQUIRE_EMAIL_VERIFICATION=false
RESEND_API_KEY=
RESEND_FROM_EMAIL=ZeroVC <noreply@localhost>
EOF
  chmod 600 "$ENV_FILE"
fi

DETECTED_IP="$(detect_ip)"
if [[ -n "$CLI_IP" ]]; then
  HOST_IP="$CLI_IP"
elif [[ -t 0 ]]; then
  read -r -p "IP do servidor (Radmin/Tailscale/LAN) [${DETECTED_IP}]: " INPUT_IP
  HOST_IP="${INPUT_IP:-$DETECTED_IP}"
else
  HOST_IP="$DETECTED_IP"
fi

set_env_value "HOST_IP" "$HOST_IP"
PORT="$(get_env_value "PORT" "8080")"

if [[ "$RUNTIME_MODE" == "compose" ]]; then
  echo "Subindo ZeroVC com ${COMPOSE_CMD[*]} usando HOST_IP=${HOST_IP} (PORT=${PORT})..."
  "${COMPOSE_CMD[@]}" --env-file "$ENV_FILE" -f "$COMPOSE_FILE" up -d --build
else
  echo "Subindo ZeroVC com Podman nativo usando HOST_IP=${HOST_IP} (PORT=${PORT})..."
  start_with_podman
fi

echo "Aguardando servidor ficar saudavel em http://127.0.0.1:${PORT}/health ..."
HEALTH_OK=0
for _ in $(seq 1 60); do
  if curl -fsS "http://127.0.0.1:${PORT}/health" >/dev/null 2>&1; then
    HEALTH_OK=1
    break
  fi
  sleep 2
done

SERVER_URL="http://${HOST_IP}:${PORT}"
echo ""
echo "============================================================"
if [[ "$HEALTH_OK" -eq 1 ]]; then
  echo "  ZeroVC pronto! Endereco para conectar no Desktop/Android:"
else
  echo "  Aviso: /health ainda nao respondeu 200. Verifique logs:"
  echo "  ${COMPOSE_CMD[*]} --env-file deploy/.env.local -f deploy/docker-compose.local.yml logs -f"
  echo "  Endereco esperado:"
fi
echo "  >>> ${SERVER_URL} <<<"
echo "============================================================"

if command -v wl-copy >/dev/null 2>&1; then
  printf '%s' "$SERVER_URL" | wl-copy && echo "(Endereco copiado para a area de transferencia via wl-copy)"
elif command -v xclip >/dev/null 2>&1; then
  printf '%s' "$SERVER_URL" | xclip -selection clipboard && echo "(Endereco copiado para a area de transferencia via xclip)"
fi
