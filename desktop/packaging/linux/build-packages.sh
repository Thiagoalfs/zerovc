#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:?Usage: $0 <version> <out_dir>}"
OUT_DIR="${2:-release-out}"
BIN_PATH="desktop/target/release/zerovc"

if [ ! -f "$BIN_PATH" ]; then
  echo "Error: binary not found at $BIN_PATH" >&2
  exit 1
fi

mkdir -p "$OUT_DIR"

# 1. Build .deb, .rpm, and .pacman packages with nfpm
export VERSION
nfpm package --config desktop/packaging/linux/nfpm.yaml --packager deb --target "$OUT_DIR/ZeroVC.deb"
nfpm package --config desktop/packaging/linux/nfpm.yaml --packager rpm --target "$OUT_DIR/ZeroVC.rpm"
nfpm package --config desktop/packaging/linux/nfpm.yaml --packager archlinux --target "$OUT_DIR/ZeroVC.pacman"

# 2. Build AppImage with appimagetool
APPDIR="$(mktemp -d)/ZeroVC.AppDir"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/512x512/apps"

cp "$BIN_PATH" "$APPDIR/usr/bin/zerovc"
chmod 0755 "$APPDIR/usr/bin/zerovc"

cp client/src-tauri/icons/512x512.png "$APPDIR/zerovc.png"
cp client/src-tauri/icons/512x512.png "$APPDIR/usr/share/icons/hicolor/512x512/apps/zerovc.png"
ln -sf zerovc.png "$APPDIR/.DirIcon"

sed 's|^Exec=/usr/bin/zerovc|Exec=zerovc|' desktop/packaging/linux/zerovc.desktop > "$APPDIR/zerovc.desktop"
cp "$APPDIR/zerovc.desktop" "$APPDIR/usr/share/applications/zerovc.desktop"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/zerovc" "$@"
EOF
chmod 0755 "$APPDIR/AppRun"

ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 appimagetool --no-appstream "$APPDIR" "$OUT_DIR/ZeroVC.AppImage"
chmod 0755 "$OUT_DIR/ZeroVC.AppImage"
rm -rf "$(dirname "$APPDIR")"

ls -lh "$OUT_DIR"
