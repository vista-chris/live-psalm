#!/usr/bin/env bash
# Fail CI if the native workspace starts depending on a browser runtime,
# WebView, or an in-process HTTP framework. The frozen legacy Electron app in
# live-psalm/ is intentionally outside the Cargo workspace and is not scanned.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

forbidden_crates='electron|electron-builder|tauri|tauri-build|tauri-runtime|wry|webview2|webview2-com|webkit2gtk|chromium|cef|servo|actix-web|axum|warp|tiny_http|rouille|hyper'
fail=0

# 1. Direct dependency declarations in workspace manifests.
if grep -RInE "^[[:space:]]*(${forbidden_crates})[[:space:]]*(=|\.workspace)" \
    Cargo.toml apps crates --include='Cargo.toml'; then
  echo "error: forbidden browser/WebView/HTTP-server dependency in a workspace manifest" >&2
  fail=1
fi

# 2. Resolved packages in Cargo.lock. This catches a banned crate added
# transitively as well, while allowing unrelated crates whose names merely
# contain similar words.
if [[ -f Cargo.lock ]] && \
  grep -nE "^name = \"(${forbidden_crates})\"$" Cargo.lock; then
  echo "error: forbidden browser/WebView/HTTP-server package in Cargo.lock" >&2
  fail=1
fi

# 3. No web frontend assets or scripts in the native workspace.
frontend_files="$(find apps crates -type f \
  \( -name '*.html' -o -name '*.htm' -o -name '*.css' -o -name '*.js' -o -name '*.mjs' \
     -o -name '*.cjs' -o -name '*.ts' -o -name '*.tsx' -o -name '*.jsx' -o -name 'package.json' \) \
  -not -path '*/target/*' -print)"
if [[ -n "$frontend_files" ]]; then
  echo "error: browser frontend source is not allowed in the native workspace:" >&2
  echo "$frontend_files" >&2
  fail=1
fi

# 4. Handwritten Rust must not open a network listener/socket for app IPC.
if grep -RInE '\b(TcpListener|TcpStream|UdpSocket)\b' apps crates --include='*.rs'; then
  echo "error: network socket API used in native workspace code; use in-process channels" >&2
  fail=1
fi

if [[ "$fail" -ne 0 ]]; then
  exit 1
fi

echo "Native dependency check passed: no browser runtime, WebView, web frontend, or HTTP/network IPC bridge in the Rust workspace."
