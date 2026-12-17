# Live Psalms — Build, Test and Release

This document describes how the app is built today, what is verified on which
platform, and how to produce a release without claiming a capability that was
not built and tested.

---

## 1. Requirements

| Need | Version / package | Notes |
| --- | --- | --- |
| Node.js | 20 or newer (CI uses 20) | `npm ci` from the lockfile |
| ffmpeg | 6.x–8.x on `PATH` *or* chosen in Stream setup | required for streaming/recording; the app locates it asynchronously |
| Build tools | `gcc`, `make` (Linux); MinGW-w64 with POSIX threads (Windows) | only for the native engine/NDI receiver. On Windows: `winget install --id BrechtSanders.WinLibs.POSIX.UCRT --exact` |
| libjpeg | runtime `libjpeg.so.8` (Ubuntu) / `libjpeg.so.62` (newer Debian) | Linux-only link-time dependency of `ndi_receiver` (the header is vendored). The Windows build encodes through the OS Windows Imaging Component instead |
| NDI runtime | NDI 6: `libndi.so.6` (Linux) / `Processing.NDI.Lib.x64.dll` (Windows) | optional; only if NDI input is used. `NDI_RUNTIME_DIR` always wins; every probed location is listed in `native/ndi/README.md` |
| X11 tools | `xrandr` | optional; display enumeration fallback on Linux |

`ndi_receiver` links `libjpeg` dynamically on Linux but does **not** link libndi
on either platform: the NDI runtime is loaded at run time (`dlopen` on Linux,
`LoadLibrary` on Windows) so the app still starts without it.

---

## 2. Commands

```bash
npm ci                  # install exact dependencies
npm start               # launch Electron with the correct sandbox policy
npm run start:sandboxed # launch Electron unchanged (requires a usable sandbox)
npm run dev             # Vite dev server only (browser preview; no Electron)

npm run typecheck       # tsc --noEmit
npm test                # vitest: renderer + Electron modules
npm run test:node       # node:test: OBS WebSocket protocol
npm run test:native     # build + Linux native regression suite
npm run test:soak       # repeated start/encode/stop cycles (LP_SOAK_SECONDS, LP_SOAK_CYCLES)
npm run test:all        # all of the above except the soak, in order

npm run build           # typecheck + production web bundle
npm run build:native    # make -C native (Linux)
npm run build:native:win # build ndi_receiver.exe with MinGW-w64 (Windows)
npm run build:win       # native (Windows) + tsc + vite + electron-builder --win
npm run build:deb       # native + tsc + vite + electron-builder --linux deb
```

`npm run test:native` needs `ffmpeg` and `ffprobe` for its encode check; the
rest of the suite runs without them. The soak defaults to 3 × 60 s and is kept
out of `test:all` because of its runtime; for a release check use
`LP_SOAK_SECONDS=1800 LP_SOAK_CYCLES=1 npm run test:soak` on production
hardware.

The compositor can be verified independently:

```bash
./native/live_psalms_engine --selftest        # SSE2 vs scalar, max channel diff
./native/live_psalms_engine --benchmark 1920 1080 120

./native/ndi_receiver --selftest 5 1280 720   # JPEG + MJPEG fan-out, no NDI needed
```

---

## 3. Platform support (verified vs. not)

| Capability | Linux | Windows | macOS |
| --- | --- | --- | --- |
| Web/React UI, scenes, presentations | built | built | built |
| ffmpeg streaming (scene/WebCodecs/screen capture) | built | built (FFmpeg paths) | **not built** |
| Native C engine (`--stream-scene`, `--record`, probes) | **built + tested** | not built (no `.exe`) | not built |
| NDI input | **built + tested for build/error paths**, needs NDI runtime | **built + tested for build/selftest**, needs NDI runtime | not built |
| MJPEG camera bridge / fan-out | **built + tested** | **built + tested** (`ndi_receiver --selftest`) | not built |
| OBS WebSocket + text files | built | built | built |
| LAN output/control with tokens | **built + tested** | built | built |

Anything not in the "built + tested" column must not be advertised in release
notes. The Windows installer ships `ndi_receiver.exe`, so NDI input is available
there; the native C engine is still Linux-only and Windows streams through the
FFmpeg paths in `electron/main.cjs`.

Windows NDI verification covers the build, the NDI runtime discovery and error
paths, JPEG encoding through the Windows Imaging Component, and the MJPEG server
and fan-out (`ndi_receiver --selftest`). Receiving from a real NDI sender needs
the NDI runtime installed plus a live source, so confirm that on hardware before
advertising it.

---

## 4. The Chromium sandbox on Linux

Ubuntu 23.10+ restricts unprivileged user namespaces through AppArmor
(`/proc/sys/kernel/apparmor_restrict_unprivileged_userns` = 1). Electron aborts
at startup if `chrome-sandbox` is not setuid root:

```
FATAL:setuid_sandbox_host.cc(163) The SUID sandbox helper binary was found,
but is not configured correctly. … owned by root and has mode 4755.
```

This check runs **before** `electron/main.cjs`, so
`app.commandLine.appendSwitch('no-sandbox')` cannot rescue it. The project
therefore ships `scripts/start-electron.cjs` (`npm start`):

- if `chrome-sandbox` is setuid root → the sandbox is kept;
- otherwise it passes `--no-sandbox` and prints an explanation.

A packaged `.deb` gets a 4755 `chrome-sandbox` from electron-builder's install
step, so the sandbox is preserved there. For AppImage/portable Linux builds,
either set the helper's permissions or keep using `npm start`/`--no-sandbox`.

The renderer is still isolated in all cases: `sandbox: true`,
`contextIsolation: true`, `nodeIntegration: false`, `webSecurity: true`, and an
allow-listed preload.

---

## 5. Release process

1. **Version** — `package.json` `version` is the single source of truth,
   mirrored in `VERSION`, the root of `package-lock.json` and the top section
   of `CHANGELOG.md`. `npm run version:check` verifies all four.
   Bump with `npm version X.Y.Z --no-git-tag-version` (or edit both files),
   update `VERSION`/`CHANGELOG.md`, then commit, tag `vX.Y.Z`, and push the
   branch and tag. `node scripts/version.cjs check-tag <tag>` rejects a tag
   that does not match the package version.
2. **Checks** — branch pushes run the `test` job: typecheck, vitest, OBS
   protocol tests, native regression and native soak. The two packaging jobs
   run only for `v*` tags (or manual `workflow_dispatch`) and `needs: test`.
3. **Artifacts** — electron-builder writes to `dist_electron/`:
   `LivePsalms-Setup.exe`, `LivePsalms-Windows-Portable.exe`,
   `LivePsalms-Ubuntu-amd64.deb`.
4. **Publish** — a pushed `v*` tag builds and uploads the `.deb` and both
   `.exe` files to the release for the current version. Local `npm run
   release:all` now reads the same version for its upload tag
   (`scripts/release-upload.cjs`); it no longer hard-codes a tag.
5. **Release notes** — list only what the platform matrix above supports.

Reproducibility: the build is *not* byte-for-byte reproducible (electron-
builder timestamps, signer metadata, MSVC resource stamps). The lockfile pins
JavaScript dependencies; the native compiler and ffmpeg version are recorded in
the logs and in the engine's `--status` output. If reproducible artifacts are
required later, build in a pinned container and set
`SOURCE_DATE_EPOCH`.

---

## 6. Verification log for this release (1.1.0)

Run on Linux (Ubuntu 26.04, Node 22.22, ffmpeg 8.0.1):

```
npx tsc --noEmit                       pass
npx vitest run                         83 tests / 10 files pass
node --test tests/obs-bridge.test.cjs  8 tests pass (also under Electron 32 Node 20.18)
bash tests/native-engine.test.sh       all pass (build, compositor self-test,
                                       probes, encode + ffprobe, deadlock,
                                       SIGTERM/no orphan)
LP_SOAK_SECONDS=60 LP_SOAK_CYCLES=3 npm run test:soak   all pass (recordings
                                       44.9/45.1/47.0 s, RSS/fds flat)
npm run build                          pass (production bundle)
Electron smoke (tests/electron-smoke.mjs) 11/11 checks:
  page loaded, React mounted, preload bridge present, window.require removed,
  bridge channels, IPC round-trip, tokenised pairing link, blocked unknown
  channel, inactive library tabs take no layout space, active tab fills the
  library body, no renderer console errors
```

### Manual Electron checks

The smoke test needs a running app with a debugging port:

```bash
xvfb-run -a ./node_modules/.bin/electron --no-sandbox --remote-debugging-port=9333 . &
node tests/electron-smoke.mjs 9333
```

It verifies that the page renders, the preload bridge exists, `window.require`
is gone, IPC works, pairing links carry tokens, unknown channels are blocked and
the renderer logs no errors. On a packaged `.deb`, drop `--no-sandbox`.

Not run here: Windows/macOS packaging, real NDI hardware, RTMP ingest, a
two-hour soak. Treat those as release blockers for the platforms/features they
cover.

---

## 7. Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| `SUID sandbox helper … not configured` | dev binary not setuid | `npm start` (adds `--no-sandbox`), or package as `.deb` |
| `vite build` fails with `[vite:esbuild-transpile] remove …: Access is denied` | a real-time AV scanner briefly holds the large temp file esbuild writes to `%TEMP%`, so its immediate delete is denied | the Vite config pins the build temp to `build/tmp` on Windows (already handled); if it still fails, exclude that folder in the scanner |
| “ffmpeg was not found” | ffmpeg installed after the app started, or not on the app's `PATH` | use **Locate ffmpeg…** in Stream setup (remembered in userData) |
| OBS says “requires a WebSocket password” | OBS auth enabled and no password configured | enter the password in Settings → OBS; it is stored `0600` in userData |
| Audio is silent after a device change | the input is being reacquired | wait for the retry (0.5–5 s); the log reports the recovery, and the stream keeps running |
| LAN display shows “Missing or expired display token” | old bookmark without a token, or the app restarted | copy the current link from Settings → OBS and network (links rotate on restart) |
| LAN control says “read-only” | monitor token used for a command | use the remote-control link (operator token) |
| Stream resolution looks smaller than selected | `copy`/direct-copy mode cannot rescale | set `reencode` (any mode except direct copy); the engine reports `resolutionApplied` |
| `x11grab` fails on Wayland | no X11 display | run an X11 session; PipeWire capture is not implemented yet |
| NDI source list empty | NDI runtime not installed, or the source is offline | install NDI Tools; optionally set `NDI_RUNTIME_DIR`. `ndi_receiver --list` prints the exact reason |
| “NDI receiver binary not found” | the native receiver was not built | `npm run build:native` (Linux) or `npm run build:native:win` (Windows) |
