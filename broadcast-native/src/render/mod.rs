//! Scene rendering pipeline.
//!
//! # Architecture
//!
//! Scene storage, evaluation and compositing are owned by `broadcast-core` and
//! are completely independent of GPUI. A frame flows through these stages:
//!
//! ```text
//! SceneLibrary ──► CompositionPlan::build (visible layers, nested scenes,
//!                  animations, source keys, cycle/depth guards)
//!                      │
//!                      ▼
//!                RenderRequest (surface, plan, optional outgoing plan and
//!                      │       transition overlay for Take)
//!                      ▼
//!            CompositorBackend::compose
//!                      │
//!                      ├─ reveal/programme frame (RGBA8 sRGB, straight alpha)
//!                      ├─ source lifecycle (acquire / share / release keys)
//!                      └─ warnings + measured diagnostics
//! ```
//!
//! [`SoftwareBackend`] is the production backend. It is a **pure-Rust CPU
//! software rasteriser**:
//!
//! * `tiny-skia` 0.12 for paths, rounded rectangles, gradients, image patterns,
//!   pixmap compositing and transforms.
//! * `cosmic-text` 0.19 + `swash` for font discovery, shaping, wrapping and
//!   glyph rasterisation (including the legacy wrap-shrink behaviour).
//! * `image` 0.25 for decoding PNG, JPEG, WebP, GIF, BMP and TIFF; `base64`
//!   for `data:` URIs. Remote URLs are reported as missing media — Phase 2
//!   does not fetch network resources.
//!
//! GPUI is **only** the operator UI: it receives finished RGBA frames and
//! paints them; it is never used as the compositor.
//!
//! # GPU backend evaluation (`wgpu`)
//!
//! A `wgpu` backend was evaluated as the alternative to CPU rasterisation:
//!
//! * **Linux / Windows compatibility** — `wgpu` targets Vulkan and GL on Linux
//!   and DX12/Vulkan on Windows, which is attractive for future real-time video
//!   mixing. However, it requires a working GPU adapter (or a software Vulkan
//!   driver such as lavapipe) and adds validation, shader and device-loss
//!   failure modes. Phase 2 must render reliably on headless/CI hosts and in
//!   Xvfb, where relying on a GPU adapter would make verification fragile.
//! * **Performance** — GPU blending and scaling win at 4K/high frame rates and
//!   for decoded video textures. For Phase 2's 1080p scene graphs (tens of
//!   layers, static text/shapes/images), the CPU path is fast enough (see the
//!   measured diagnostics in [`crate::compositor::CompositorDiagnostics`]) and
//!   has predictable latency without upload/readback synchronisation.
//! * **GPUI integration** — GPUI's renderer already owns a GPU surface; sharing
//!   textures with a separate `wgpu` device would require an interop bridge
//!   that does not exist in GPUI 0.3. The CPU renderer instead produces a
//!   plain RGBA buffer that the app converts lazily to GPUI's BGRA image format
//!   for presentation, keeping the core crate free of windowing/GPU types.
//!
//! The [`CompositorBackend`](crate::compositor::CompositorBackend) trait is the
//! seam for a future `wgpu` backend: it consumes the same `RenderRequest` and
//! returns the same `ComposedFrame` contract, and can be selected without
//! changing scene evaluation, Preview/Programme orchestration or output queues.
//! Phase 2 does **not** implement or claim GPU acceleration.
//!
//! # Supported and unsupported inputs
//!
//! Rendered: scenes (solid/gradient/image backgrounds), nested scenes,
//! rectangles/circles (solid/linear/radial fills), text (families, weights,
//! italic, alignment, vertical alignment, wrapping, fit-shrink, shadow,
//! background/padding/radius), images (data URI/local path, cover/contain,
//! crop, flip, radius, blur) and element transforms/animations.
//!
//! Explicitly unsupported in Phase 2 (drawn as clearly-labelled placeholders and
//! reported via [`RenderWarningKinds`] so no fake content is presented as real):
//! camera capture, video capture devices, display/window capture, video media
//! playback, browser capture, NDI and live-presentation input. `AudioInput` is
//! non-visual and only participates in activation/source-lifecycle tracking.

pub mod color;
pub mod software;
pub mod transition;

pub use software::{MAX_OUTPUT_DIMENSION, MAX_OUTPUT_PIXELS, SoftwareBackend};
