#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_DIR="${ROOT_DIR}/desktop"
ANDROID_DIR="${ROOT_DIR}/android"
JNILIBS_DIR="${ANDROID_DIR}/app/src/main/jniLibs"
OUT_KOTLIN_DIR="${ANDROID_DIR}/app/src/main/java"

if ! command -v cargo-ndk >/dev/null 2>&1; then
  echo "Erro: cargo-ndk não encontrado. Instale com: cargo install cargo-ndk" >&2
  exit 1
fi

echo "==> Compilando zerovc-ffi para Android (arm64-v8a e armeabi-v7a)..."
mkdir -p "${JNILIBS_DIR}"
(
  cd "${DESKTOP_DIR}"
  cargo ndk -t arm64-v8a -t armeabi-v7a -o "${JNILIBS_DIR}" build --release -p zerovc-ffi
)

echo "==> Gerando bindings Kotlin via UniFFI..."
mkdir -p "${OUT_KOTLIN_DIR}"
(
  cd "${DESKTOP_DIR}"
  # Usa o .so host (build debug) se existir, senão usa a lib arm64 recém-compilada
  LIB_PATH="target/debug/libzerovc_ffi.so"
  if [[ ! -f "${LIB_PATH}" ]]; then
    LIB_PATH="${JNILIBS_DIR}/arm64-v8a/libzerovc_ffi.so"
  fi
  cargo run -p zerovc-ffi --bin uniffi-bindgen -- generate \
    --library "${LIB_PATH}" \
    --language kotlin \
    --out-dir "${OUT_KOTLIN_DIR}"
)

echo "==> Concluído! Bibliotecas em ${JNILIBS_DIR} e bindings em ${OUT_KOTLIN_DIR}/uniffi/zerovc_ffi/"
