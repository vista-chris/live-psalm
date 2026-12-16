# Phase 1 Known Limitations

These are explicit gaps or unverified areas, not hidden defects. Most are out of scope for Phase 1 by the brief; the rest are foundation-level limitations to address deliberately.

## Verification gaps

- **Windows build and launch are not verified in this session.** Windows path/adapter code type-checks for the Windows target and CI has a Windows job, but this Linux environment cannot run the Windows binary. See [BUILD_WINDOWS.md](BUILD_WINDOWS.md) §5 and [ACCEPTANCE.md](ACCEPTANCE.md).
- **Real GPU rendering was not exercised.** Headless checks force Slint's software renderer under Xvfb. The default FemtoVG path is compiled in but not runtime-verified here.
- **No release build, installer, signing, auto-update, or packaging** was produced. Only debug build and tests ran.
- **UI interaction tests are manual** (Xvfb + XTest + screenshots). Automated CI launches the window with `--smoke-test` but does not assert pixels or click navigation.
- **No Windows native-UI or desktop-window-manager behavior was verified.** Xvfb has no window manager, so title-bar decoration, dragging and OS dialog behavior need a desktop session.

## Platform interfaces

- **Display enumeration, media device enumeration and system notifications** are contracts only. The Linux/Windows adapters return `PlatformError::Unsupported` because those capabilities belong to later output/audio/video phases. The UI does not claim otherwise.
- **`WindowManager` has no concrete backend yet.** Slint owns the single native window. The platform crate defines the operation/capability contract; a later multi-window phase (audience/stage/LED) must implement it in the UI-thread layer. Window title/size, decorations and geometry come from Slint directly.
- **No OS-native modal/file dialogs** are implemented. No Phase 1 action needs a file picker; adding a dialog dependency without a use case would be speculative. Native dialogs must be added with the first feature that requires them.
- **No single-instance guard.** Two processes can use the same directories; SQLite has a 5 s busy timeout and config writes are atomic, but last-writer-wins can lose concurrent changes. Single-instance coordination should be designed for a later phase.
- **Resize constraints:** Slint could not combine the root's explicit default `width`/`height` with `min-width`/`min-height` in this layout setup, so the window can be resized below the design minimum. The layout is designed for roughly 1024 px wide and above; below that it may crowd. This should be handled with backend window hints later.
- **Window geometry is persisted at graceful shutdown**, not continuously. A crash or hard kill loses the most recent size but not the theme/section already saved by commands.

## UI and accessibility

- Custom `TouchArea`-based controls expose basic Slint accessible roles/labels, but **keyboard focus traversal/activation and screen-reader behavior were not tested** and are likely incomplete for custom controls. This must be addressed for a production operator UI.
- Only **Overview, Diagnostics and Settings** exist. These are Phase 1 foundation pages with real data. Service, library, songs, Bible, media, presentations, scenes and outputs are deliberately absent; there are no fake buttons or placeholder success reports for them.
- The **Light theme** uses the same components/palette tokens and was visually verified; visual polish under high-contrast OS settings, text scaling and 4K monitors was not tested.
- The interface's UI copy is English only.
- The error banner has no dismiss button; it clears after the next confirmed settings change or state resync. Transport errors in the local callback path are replaced by the next UI event.

## Logging/configuration/storage

- **Log retention is daily but unbounded.** `tracing-appender` creates one daily JSONL file and there is no age/count cleanup yet. Logs may grow over time.
- There is **no log-level setting in the UI**; `LIVE_PSALM_LOG` (or core options for embedders) is read at startup. Changing the filter requires a restart.
- Config recovery is intentionally conservative: an unreadable, unknown-field or out-of-range file is moved to a timestamped backup and defaults are recreated, with a warning. This avoids data loss but means a hand-edit typo resets preferences instead of offering a field-level repair UI.
- **DB storage is minimal by design** (session journal + migration infrastructure). User product data from legacy `localStorage`/IndexedDB is not imported; there is no automatic migration path yet.
- **SQLite/config I/O runs synchronously in the core actor.** This is appropriate for the tiny Phase 1 dataset; large future datasets or slow disks would block command processing and should move to a blocking pool.

## Product/architecture limitations inherited from scope

- The entire Phase 2+ product surface remains to be built natively: songs, service order, Bible library, media, presentation/scene editing, preview/program, output windows, transitions, countdowns, streaming/recording, OBS, NDI, audio mixing, capture, LAN/remote control. **No Phase 2 code or placeholder subsystem exists.**
- Legacy browser-specific features (**webcam/mic via browser APIs, browser scene sources, LAN browser outputs, OBS browser source**) conflict with the native-only rule and require native redesigns or removal decisions. They were not ported.
- The legacy Electron app remains in `live-psalm/` and is not wired to the Rust app. The legacy library/broadcast data formats are documented as reusable inputs but not yet migrated.
- The Bible JSON corpus (~130 MB) was not copied into the Rust workspace; translation licensing must be reviewed first.
- **Slint licensing is unresolved.** Slint offers GPL-3.0-only or commercial/royalty-free alternatives, not the legacy MIT licence. Choose a compliant route before release. The Slint winit backend also pulls a transitive `webbrowser` URL-opener helper that Live Psalm does not use; see [DEPENDENCIES.md](DEPENDENCIES.md).
- No application icons/branding were imported from the legacy app in Phase 1.
- The `docs/design-system.md` legacy visual contract informed the palette and density, but no CSS/DOM primitives were reused.
