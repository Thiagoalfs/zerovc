#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$ROOT_DIR/deploy/.env.local"
COMPOSE_FILE="$ROOT_DIR/deploy/docker-compose.local.yml"

if command -v docker >/dev/null 2>&1 && docker compose version >/dev/null 2>&1; then
  COMPOSE_CMD=(docker compose)
  if [[ -f "$ENV_FILE" ]]; then
    "${COMPOSE_CMD[@]}" --env-file "$ENV_FILE" -f "$COMPOSE_FILE" down
  else
    "${COMPOSE_CMD[@]}" -f "$COMPOSE_FILE" down
  fi
elif command -v podman >/dev/null 2>&1 && podman compose version >/dev/null 2>&1; then
  COMPOSE_CMD=(podman compose)
  if [[ -f "$ENV_FILE" ]]; then
    "${COMPOSE_CMD[@]}" --env-file "$ENV_FILE" -f "$COMPOSE_FILE" down
  else
    "${COMPOSE_CMD[@]}" -f "$COMPOSE_FILE" down
  fi
elif command -v podman >/dev/null 2>&1; then
  podman rm -f zerovc-backend-local zerovc-livekit-local zerovc-postgres-local >/dev/null 2>&1 || true
else
  echo "Erro: nem Docker nem Podman foram encontrados." >&2
  exit 1
fi

echo "Servidor ZeroVC parado. Seus dados (banco e arquivos) foram preservados."
