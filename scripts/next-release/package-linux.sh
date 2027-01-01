#!/usr/bin/env bash
# Build NoSuckShell Next and its Linux packages into target/next-packages: AppImage, deb, rpm, Arch.
# Build on the oldest supported distribution, because the packages need its glibc or a newer one.
# Needs: cargo, nfpm, curl.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' apps/next/Cargo.toml | head -1)
export VERSION
OUT=$PWD/target/next-packages
rm -rf "$OUT"
mkdir -p "$OUT"
cargo build --release -p nosuckshell-next --features bundled-openssl
strip target/release/nosuckshell-next

# The AppImage tools are AppImages themselves and would need FUSE. Their own strip is too old.
export APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=true
TOOLS=$PWD/target/next-appimage
rm -rf "$TOOLS/AppDir"
mkdir -p "$TOOLS"
for tool in linuxdeploy linuxdeploy-plugin-appimage; do
  [ -x "$TOOLS/$tool-x86_64.AppImage" ] && continue
  curl -sSfL --retry 5 -o "$TOOLS/$tool-x86_64.AppImage" \
    "https://github.com/linuxdeploy/$tool/releases/download/continuous/$tool-x86_64.AppImage"
  chmod 755 "$TOOLS/$tool-x86_64.AppImage"
done
LDAI_OUTPUT="$OUT/nosuckshell-next_${VERSION}_x86_64.AppImage" "$TOOLS/linuxdeploy-x86_64.AppImage" \
  --appdir "$TOOLS/AppDir" --executable target/release/nosuckshell-next \
  --desktop-file apps/next/packaging/nosuckshell-next.desktop \
  --icon-file apps/desktop/src-tauri/icons/128x128.png --icon-filename nosuckshell-next \
  --output appimage

for format in deb rpm archlinux; do
  nfpm package --config apps/next/packaging/nfpm.yaml --packager "$format" --target "$OUT/"
done
# GitHub changes a tilde in a file name, and the checksums would then name other files.
for file in "$OUT"/*~*; do
  [ -e "$file" ] && mv "$file" "${file//\~/-}"
done
ls -l "$OUT"
