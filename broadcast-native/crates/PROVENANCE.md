# Ported Phase 3.5 Rust crates

The crates in this directory (`app-commands`, `app-config`, `app-core`,
`app-events`, `app-logging`, `app-state`, `content`, `platform`, `render`,
`storage`, `ui-models`) were ported from the existing Rust foundation branch
`origin/phase-3.5-production-parity` (`02d7e65`) as the Phase 1 starting point
for Live Psalms 2.0. Their domain logic, persistence, configuration,
presentation/song/Bible/service models, rendering and platform adapters are
preserved. The Slint `ui` crate was intentionally not ported; the GPUI
frontend in `app/` replaces it. See `docs/PHASE0_REPOSITORY_AUDIT.md`.
