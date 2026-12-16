#!/usr/bin/env bash
# Build a Debian/Ubuntu .deb installer for Live Psalm 2.0.
#
# Requirements:
#   - Rust toolchain and the native Linux build dependencies documented in
#     docs/phase-1/BUILD_LINUX.md
#   - dpkg-deb (dpkg package)
#
# Usage:
#   ./scripts/build-linux-deb.sh
#   SKIP_BUILD=1 ./scripts/build-linux-deb.sh   # reuse target/release/live-psalm
#
# Output: dist/live-psalm_<version>_<architecture>.deb and SHA256SUMS
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

if ! command -v cargo >/dev/null 2>&1; then
  if [[ -f "$HOME/.cargo/env" ]]; then
    # shellcheck disable=SC1091
    . "$HOME/.cargo/env"
  fi
fi

for tool in cargo dpkg-deb install sha256sum; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "error: required tool '$tool' is not installed or not on PATH" >&2
    exit 1
  fi
done

version="$(awk -F'"' '/^version = / { print $2; exit }' Cargo.toml)"
if [[ -z "$version" ]]; then
  echo "error: could not read the workspace version from Cargo.toml" >&2
  exit 1
fi
architecture="$(dpkg --print-architecture)"
case "$architecture" in
  amd64|x86_64) package_architecture="amd64" ;;
  arm64|aarch64) package_architecture="arm64" ;;
  *) package_architecture="$architecture" ;;
esac
binary="$root/target/release/live-psalm"
output="$root/dist/live-psalm_${version}_${package_architecture}.deb"

if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  echo "Building release binary (cargo build --release -p live-psalm)..."
  cargo build --release -p live-psalm
fi
if [[ ! -x "$binary" ]]; then
  echo "error: release binary not found at $binary; run without SKIP_BUILD=1 or build it first" >&2
  exit 1
fi
for asset in \
  packaging/linux/live-psalm.desktop \
  packaging/linux/copyright \
  packaging/linux/BIBLE-ASSETS.md \
  crates/render/assets/OFL.txt \
  crates/ui/ui/assets/icon.png \
  live-psalm/build/icons/16x16.png \
  live-psalm/build/icons/32x32.png \
  live-psalm/build/icons/48x48.png \
  live-psalm/build/icons/64x64.png \
  live-psalm/build/icons/128x128.png \
  live-psalm/build/icons/256x256.png \
  live-psalm/build/icons/512x512.png \
  README.md; do
  if [[ ! -f "$asset" ]]; then
    echo "error: packaging asset is missing: $asset" >&2
    exit 1
  fi
done

stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
mkdir -p \
  "$stage/DEBIAN" \
  "$stage/usr/bin" \
  "$stage/usr/share/applications" \
  "$stage/usr/share/doc/live-psalm" \
  "$stage/usr/share/icons/hicolor"

install -m 0755 "$binary" "$stage/usr/bin/live-psalm"
install -m 0644 packaging/linux/live-psalm.desktop "$stage/usr/share/applications/live-psalm.desktop"
install -m 0644 packaging/linux/copyright "$stage/usr/share/doc/live-psalm/copyright"
install -m 0644 packaging/linux/BIBLE-ASSETS.md "$stage/usr/share/doc/live-psalm/BIBLE-ASSETS.md"
install -m 0644 crates/render/assets/OFL.txt "$stage/usr/share/doc/live-psalm/OFL-Inter.txt"
install -m 0644 README.md "$stage/usr/share/doc/live-psalm/README.md"

for size in 16 32 48 64 128 256 512; do
  directory="$stage/usr/share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$directory"
  install -m 0644 "live-psalm/build/icons/${size}x${size}.png" "$directory/live-psalm.png"
done

installed_size="$(du -sk "$stage/usr" | cut -f1)"
cat > "$stage/DEBIAN/control" <<EOF
Package: live-psalm
Version: ${version}
Section: graphics
Priority: optional
Architecture: ${package_architecture}
Maintainer: Live Psalms <noreply@localhost>
Installed-Size: ${installed_size}
Depends: libc6 (>= 2.43), libfontconfig1, libfreetype6, libx11-6, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libxrandr2, libwayland-client0, libegl1, libgl1
Recommends: fonts-dejavu-core
Description: Native worship presentation and service management
 Live Psalm is a native Rust and Slint desktop application for worship
 presentation and service planning. It provides a presentation editor,
 song library, offline Bible library, service planner, Preview/Program
 workflow, native slide and stage rendering, audience and stage output
 windows, and a versioned portable project format.
 .
 The interface uses native Slint rendering and the application embeds no
 browser, WebView, or HTTP server.
EOF

cat > "$stage/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
exit 0
EOF
cat > "$stage/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
exit 0
EOF
chmod 0755 "$stage/DEBIAN/postinst" "$stage/DEBIAN/postrm"

chmod 0755 "$stage"
mkdir -p "$root/dist"
rm -f "$output"
dpkg-deb --build --root-owner-group "$stage" "$output"
(
  cd "$root/dist"
  sha256sum "$(basename "$output")" > SHA256SUMS
)
echo "Built installer:"
echo "  $output"
echo "  $(du -h "$output" | cut -f1)"
echo "Install with:"
echo "  sudo apt install \"$output\""
