#!/usr/bin/env bash
# Build distributable Linux installers for broadcast-native.
#
# Requires: target/release/broadcast-native (built with
# `cargo build --offline --release -p broadcast-native`), dpkg-deb for the
# .deb package, tar/gzip for the portable installer.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PACKAGING="$ROOT/packaging"
DIST="${DIST:-$ROOT/dist}"
VERSION="${VERSION:-0.1.0}"
ARCH_DEB="${ARCH_DEB:-amd64}"
BIN="${BIN:-$ROOT/target/release/broadcast-native}"

if [[ ! -x "$BIN" ]]; then
  echo "error: release binary not found or not executable: $BIN" >&2
  echo "Build it first with: cargo build --offline --release -p broadcast-native" >&2
  exit 1
fi

mkdir -p "$DIST"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

install_payload() {
  local prefix="$1"
  local exec_path="$2"
  install -Dm755 "$BIN" "$prefix/bin/broadcast-native"
  sed "s|^Exec=.*|Exec=$exec_path|" \
    "$PACKAGING/broadcast-native.desktop" \
    > "$STAGE/broadcast-native.desktop"
  install -Dm644 "$STAGE/broadcast-native.desktop" \
    "$prefix/share/applications/broadcast-native.desktop"
  install -Dm644 "$PACKAGING/broadcast-native.svg" \
    "$prefix/share/icons/hicolor/scalable/apps/broadcast-native.svg"
  install -Dm644 "$ROOT/README.md" \
    "$prefix/share/doc/broadcast-native/README.md"
  install -Dm644 "$ROOT/docs/PHASE4_BROADCAST_ENGINE.md" \
    "$prefix/share/doc/broadcast-native/PHASE4_BROADCAST_ENGINE.md"
  install -Dm644 "$ROOT/docs/PHASE3_MEDIA_ENGINE.md" \
    "$prefix/share/doc/broadcast-native/PHASE3_MEDIA_ENGINE.md"
  install -Dm644 "$ROOT/docs/PHASE5_NETWORK_NDI.md" \
    "$prefix/share/doc/broadcast-native/PHASE5_NETWORK_NDI.md"
  if [[ -f "$ROOT/docs/PHASE6_NETWORK_EXTERNAL_MEDIA.md" ]]; then
    install -Dm644 "$ROOT/docs/PHASE6_NETWORK_EXTERNAL_MEDIA.md" \
      "$prefix/share/doc/broadcast-native/PHASE6_NETWORK_EXTERNAL_MEDIA.md"
  fi
  if [[ -f "$ROOT/docs/PHASE7_PRODUCTION_READINESS.md" ]]; then
    install -Dm644 "$ROOT/docs/PHASE7_PRODUCTION_READINESS.md" \
      "$prefix/share/doc/broadcast-native/PHASE7_PRODUCTION_READINESS.md"
  fi
  if [[ -f "$ROOT/docs/PHASE8_THEMES_SLIDE_SETTINGS.md" ]]; then
    install -Dm644 "$ROOT/docs/PHASE8_THEMES_SLIDE_SETTINGS.md" \
      "$prefix/share/doc/broadcast-native/PHASE8_THEMES_SLIDE_SETTINGS.md"
  fi
  if [[ -f "$ROOT/packaging/update-manifest.example.json" ]]; then
    install -Dm644 "$ROOT/packaging/update-manifest.example.json" \
      "$prefix/share/doc/broadcast-native/update-manifest.example.json"
  fi
  if [[ -f "$ROOT/docs/PHASE4_EDITORS_AND_PROGRAMME.md" ]]; then
    install -Dm644 "$ROOT/docs/PHASE4_EDITORS_AND_PROGRAMME.md" \
      "$prefix/share/doc/broadcast-native/PHASE4_EDITORS_AND_PROGRAMME.md"
  fi
  if [[ -f "$ROOT/deploy/Caddyfile.example" ]]; then
    install -Dm644 "$ROOT/deploy/Caddyfile.example" \
      "$prefix/share/doc/broadcast-native/Caddyfile.example"
  fi
  cat > "$STAGE/copyright" <<'COPYRIGHT'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: broadcast-native
Source: local workspace broadcast-native/

Files: *
Copyright: Live Psalm broadcast-native contributors
License: MIT

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions: The above copyright notice and this
permission notice shall be included in all copies or substantial portions of
the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND.
COPYRIGHT
  install -Dm644 "$STAGE/copyright" \
    "$prefix/share/doc/broadcast-native/copyright"
}

# ---------------------------------------------------------------------------
# 1. Debian package (.deb)
# ---------------------------------------------------------------------------
if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_ROOT="$STAGE/deb-root"
  rm -rf "$DEB_ROOT"
  install_payload "$DEB_ROOT/usr" "/usr/bin/broadcast-native"
  INSTALLED_KB="$(du -sk "$DEB_ROOT" | awk '{print $1}')"
  mkdir -p "$DEB_ROOT/DEBIAN"
  cat > "$DEB_ROOT/DEBIAN/control" <<CONTROL
Package: broadcast-native
Version: $VERSION
Section: sound
Priority: optional
Architecture: $ARCH_DEB
Maintainer: Live Psalm broadcast-native contributors <noreply@localhost>
Installed-Size: $INSTALLED_KB
Depends: ffmpeg, libasound2t64 | libasound2, libfontconfig1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libgl1, libegl1, libvulkan1
Recommends: mesa-vulkan-drivers | libgl1-mesa-dri, libasound2-plugins, google-chrome-stable | chromium | chromium-browser, x11-utils
Suggests: ndi-sdk
Description: Native Live Psalm broadcast workspace
 Live Psalm broadcast workspace with a CPU software scene compositor,
 native ALSA audio mixing/monitoring, V4L2 camera and local media-file
 input, supervised FFmpeg H.264/AAC encoding, RTMP/RTMPS streaming,
 adaptive bitrate profile restarts, verified MP4/MKV/FLV recording,
 authenticated LAN displays/remote control, NDI receive, owner-only
 credential vault/audit and an offline-safe update manifest check.
CONTROL
  DEB_PATH="$DIST/broadcast-native_${VERSION}_${ARCH_DEB}.deb"
  dpkg-deb --root-owner-group --build "$DEB_ROOT" "$DEB_PATH" >/dev/null
  echo "Built $DEB_PATH"
else
  echo "Skipping .deb: dpkg-deb is not installed" >&2
fi

# ---------------------------------------------------------------------------
# 2. Self-extracting portable installer (.run)
# ---------------------------------------------------------------------------
PAYLOAD_DIR="$STAGE/payload-root"
rm -rf "$PAYLOAD_DIR"
install_payload "$PAYLOAD_DIR/usr" "@EXEC@"
# Replace the placeholder desktop Exec in the portable payload with a wrapper
# snippet the installer patches on extraction; keep a generic desktop file
# whose Exec is rewritten to the chosen prefix.
sed -i "s|^Exec=.*|Exec=@EXEC@|" "$PAYLOAD_DIR/usr/share/applications/broadcast-native.desktop"
tar -C "$PAYLOAD_DIR" -czf "$STAGE/payload.tar.gz" usr

RUN_PATH="$DIST/broadcast-native-${VERSION}-linux-$(uname -m)-installer.run"
{
  cat <<'INSTALLER_HEADER'
#!/usr/bin/env bash
# Self-extracting installer for Live Psalm broadcast-native.
# Default: per-user install under ~/.local (no root needed).
# Usage:
#   ./broadcast-native-0.1.0-linux-x86_64-installer.run
#   ./broadcast-native-0.1.0-linux-x86_64-installer.run --prefix /some/prefix
#   sudo ./broadcast-native-0.1.0-linux-x86_64-installer.run --system
#   ./broadcast-native-0.1.0-linux-x86_64-installer.run --uninstall [--prefix DIR|--system]
set -euo pipefail

PREFIX=""
SYSTEM=0
UNINSTALL=0
ASSUME_YES=0
VERSION="0.1.0"

usage() {
  cat <<'USAGE'
Live Psalm broadcast-native installer

Options:
  --prefix DIR    Install under DIR (default: $HOME/.local)
  --system        Install system-wide under /usr/local (run with sudo)
  --uninstall     Remove files installed by this installer
  --yes           Non-interactive install (default for --uninstall)
  -h, --help      Show this help

Runtime requirements: Linux x86_64 with X11/Wayland display, Vulkan/GL
(software rendering works), libasound2 (ALSA/PipeWire), ffmpeg and ffprobe.
USAGE
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix) [[ $# -ge 2 ]] || { echo "error: --prefix needs a directory" >&2; exit 2; }; PREFIX="$2"; shift 2 ;;
    --system) SYSTEM=1; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    --yes|-y) ASSUME_YES=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown option $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ "$SYSTEM" -eq 1 ]]; then
  PREFIX="/usr/local"
  if [[ "${EUID:-$(id -u)}" -ne 0 ]]; then
    echo "error: --system requires root (run with sudo)" >&2
    exit 1
  fi
fi
if [[ -z "$PREFIX" ]]; then
  PREFIX="${HOME:?HOME is not set}/.local"
fi
PREFIX="${PREFIX%/}"
if [[ -z "$PREFIX" ]]; then PREFIX="/"; fi
DESKTOP="$PREFIX/share/applications/broadcast-native.desktop"
ICON="$PREFIX/share/icons/hicolor/scalable/apps/broadcast-native.svg"
BIN="$PREFIX/bin/broadcast-native"
DOCDIR="$PREFIX/share/doc/broadcast-native"

if [[ "$UNINSTALL" -eq 1 ]]; then
  echo "Removing broadcast-native from $PREFIX..."
  rm -f "$BIN" "$DESKTOP" "$ICON" "$PREFIX/bin/broadcast-native-uninstall"
  rm -rf "$DOCDIR"
  if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true; fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -q "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true; fi
  echo "Uninstalled broadcast-native from $PREFIX."
  exit 0
fi

echo "Live Psalm broadcast-native $VERSION installer"
echo "Install prefix: $PREFIX"
if [[ "$SYSTEM" -eq 0 && "$ASSUME_YES" -eq 0 ]]; then
  read -r -p "Install to $PREFIX? [Y/n] " answer
  case "${answer:-Y}" in y|Y|yes|YES) ;; *) echo "Cancelled."; exit 0 ;; esac
fi

TMP="$(mktemp -d)"
cleanup() { rm -rf "$TMP"; }
trap cleanup EXIT
PAYLOAD_LINE="$(awk '/^__BROADCAST_NATIVE_PAYLOAD_BELOW__$/ { print NR + 1; exit 0 }' "$0")"
tail -n +"$PAYLOAD_LINE" "$0" | tar -xzf - -C "$TMP"

mkdir -p "$PREFIX/bin" "$PREFIX/share/applications" \
  "$PREFIX/share/icons/hicolor/scalable/apps" "$DOCDIR"
install -m755 "$TMP/usr/bin/broadcast-native" "$BIN"
sed "s|^Exec=.*|Exec=$BIN|" \
  "$TMP/usr/share/applications/broadcast-native.desktop" > "$DESKTOP"
chmod 644 "$DESKTOP"
install -m644 "$TMP/usr/share/icons/hicolor/scalable/apps/broadcast-native.svg" "$ICON"
install -m644 "$TMP/usr/share/doc/broadcast-native/README.md" "$DOCDIR/README.md"
install -m644 "$TMP/usr/share/doc/broadcast-native/PHASE4_BROADCAST_ENGINE.md" "$DOCDIR/PHASE4_BROADCAST_ENGINE.md"
install -m644 "$TMP/usr/share/doc/broadcast-native/PHASE3_MEDIA_ENGINE.md" "$DOCDIR/PHASE3_MEDIA_ENGINE.md"
install -m644 "$TMP/usr/share/doc/broadcast-native/PHASE5_NETWORK_NDI.md" "$DOCDIR/PHASE5_NETWORK_NDI.md"
if [[ -f "$TMP/usr/share/doc/broadcast-native/PHASE6_NETWORK_EXTERNAL_MEDIA.md" ]]; then
  install -m644 "$TMP/usr/share/doc/broadcast-native/PHASE6_NETWORK_EXTERNAL_MEDIA.md" "$DOCDIR/PHASE6_NETWORK_EXTERNAL_MEDIA.md"
fi
if [[ -f "$TMP/usr/share/doc/broadcast-native/PHASE7_PRODUCTION_READINESS.md" ]]; then
  install -m644 "$TMP/usr/share/doc/broadcast-native/PHASE7_PRODUCTION_READINESS.md" "$DOCDIR/PHASE7_PRODUCTION_READINESS.md"
fi
if [[ -f "$TMP/usr/share/doc/broadcast-native/PHASE8_THEMES_SLIDE_SETTINGS.md" ]]; then
  install -m644 "$TMP/usr/share/doc/broadcast-native/PHASE8_THEMES_SLIDE_SETTINGS.md" "$DOCDIR/PHASE8_THEMES_SLIDE_SETTINGS.md"
fi
if [[ -f "$TMP/usr/share/doc/broadcast-native/update-manifest.example.json" ]]; then
  install -m644 "$TMP/usr/share/doc/broadcast-native/update-manifest.example.json" "$DOCDIR/update-manifest.example.json"
fi
if [[ -f "$TMP/usr/share/doc/broadcast-native/PHASE4_EDITORS_AND_PROGRAMME.md" ]]; then
  install -m644 "$TMP/usr/share/doc/broadcast-native/PHASE4_EDITORS_AND_PROGRAMME.md" "$DOCDIR/PHASE4_EDITORS_AND_PROGRAMME.md"
fi
if [[ -f "$TMP/usr/share/doc/broadcast-native/Caddyfile.example" ]]; then
  install -m644 "$TMP/usr/share/doc/broadcast-native/Caddyfile.example" "$DOCDIR/Caddyfile.example"
fi
install -m644 "$TMP/usr/share/doc/broadcast-native/copyright" "$DOCDIR/copyright"
cat > "$PREFIX/bin/broadcast-native-uninstall" <<UNINSTALL
#!/usr/bin/env bash
set -euo pipefail
rm -f "$BIN" "$DESKTOP" "$ICON" "\$0"
rm -rf "$DOCDIR"
if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true; fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -q "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true; fi
echo "Uninstalled broadcast-native from $PREFIX."
UNINSTALL
chmod 755 "$PREFIX/bin/broadcast-native-uninstall"
if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true; fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -q "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true; fi

echo
echo "Installed:"
echo "  $BIN"
echo "  $DESKTOP"
echo "  $ICON"
echo "  $DOCDIR"
echo
echo "Run: $BIN"
if [[ "$PREFIX" == "$HOME/.local" && ":$PATH:" != *":$HOME/.local/bin:"* ]]; then
  echo "Note: $HOME/.local/bin is not currently in PATH; launch via the desktop menu or use $BIN."
fi
if ! command -v ffmpeg >/dev/null 2>&1 || ! command -v ffprobe >/dev/null 2>&1; then
  echo "Warning: ffmpeg/ffprobe were not found in PATH; Phase 4 encoding/streaming/recording need them."
fi
exit 0
__BROADCAST_NATIVE_PAYLOAD_BELOW__
INSTALLER_HEADER
  cat "$STAGE/payload.tar.gz"
} > "$RUN_PATH"
chmod 755 "$RUN_PATH"
echo "Built $RUN_PATH"

# Also provide a plain portable archive for manual inspection/copying.
TAR_PATH="$DIST/broadcast-native-${VERSION}-linux-$(uname -m).tar.gz"
tar -C "$PAYLOAD_DIR" -czf "$TAR_PATH" \
  --transform "s|^usr|broadcast-native-${VERSION}|" usr
echo "Built $TAR_PATH"

# Regenerate checksums for all artifacts in the distribution directory.
(
  cd "$DIST"
  files=()
  [[ -f "$DIST/broadcast-native_${VERSION}_${ARCH_DEB}.deb" ]] && files+=("broadcast-native_${VERSION}_${ARCH_DEB}.deb")
  [[ -f "$RUN_PATH" ]] && files+=("$(basename "$RUN_PATH")")
  [[ -f "$TAR_PATH" ]] && files+=("$(basename "$TAR_PATH")")
  if [[ ${#files[@]} -gt 0 ]]; then
    sha256sum "${files[@]}" > "$DIST/SHA256SUMS"
    echo "Built $DIST/SHA256SUMS"
  fi
)
