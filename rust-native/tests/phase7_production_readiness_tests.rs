//! Phase 7 production-readiness gates: bounded compositor soak/performance
//! sample, no forbidden legacy/browser runtime dependencies, and packaging
//! metadata sanity.

use std::time::Instant;

use broadcast_core::BroadcastCore;
use broadcast_core::broadcast::Surface;

#[test]
fn compositor_soak_renders_consistent_frames_and_reports_throughput() {
    let mut core = BroadcastCore::new();
    const FRAMES: usize = 60;
    const WIDTH: u32 = 640;
    const HEIGHT: u32 = 360;
    let started = Instant::now();
    let mut digest = 0u64;
    for index in 0..FRAMES {
        let frame = core
            .render_surface_view(Surface::Programme, 1_700_000_000_000 + index as u64 * 33, WIDTH, HEIGHT)
            .expect("soak frame renders");
        let (w, h, bytes) = frame.rgba().expect("software frame pixels");
        assert_eq!((w, h), (WIDTH, HEIGHT));
        assert!(!bytes.is_empty());
        // Cheap rolling digest to guarantee every frame was actually produced.
        digest = digest.wrapping_mul(131).wrapping_add(bytes[0] as u64 + bytes[bytes.len() - 1] as u64);
    }
    let elapsed = started.elapsed();
    let fps = FRAMES as f64 / elapsed.as_secs_f64().max(0.0001);
    println!(
        "Phase 7 compositor soak: {FRAMES} frames at {WIDTH}x{HEIGHT} in {:.2} ms ({fps:.1} fps debug), digest {digest}",
        elapsed.as_secs_f64() * 1000.0
    );
    assert!(elapsed.as_secs() < 30, "bounded soak should finish comfortably in debug");
    let snapshot = core.render_state_snapshot();
    assert_eq!(snapshot.output_dimensions(), (1920, 1080));
}

#[test]
fn production_manifests_have_no_legacy_ui_or_browser_runtime_dependencies() {
    let root_manifest = include_str!("../Cargo.toml").to_lowercase();
    let app_manifest = include_str!("../app/Cargo.toml").to_lowercase();
    let lock = include_str!("../Cargo.lock").to_lowercase();
    for forbidden in ["slint", "tauri", "electron", "webview2", "cef"] {
        assert!(!root_manifest.contains(forbidden), "root manifest contains forbidden dependency {forbidden}");
        assert!(!app_manifest.contains(forbidden), "app manifest contains forbidden dependency {forbidden}");
        assert!(!lock.contains(&format!("name = \"{forbidden}\"")), "lockfile contains forbidden dependency {forbidden}");
    }
    // GPUI + native renderer remain the app stack.
    assert!(app_manifest.contains("gpui"));
    assert!(root_manifest.contains("tiny-skia"));
}

#[test]
fn packaging_scripts_and_update_manifest_example_are_valid() {
    let script = include_str!("../packaging/build_installers.sh");
    assert!(script.contains("PHASE6_NETWORK_EXTERNAL_MEDIA.md"));
    assert!(script.contains("PHASE7_PRODUCTION_READINESS.md"));
    assert!(script.contains("PHASE8_THEMES_SLIDE_SETTINGS.md"));
    assert!(script.contains("SHA256SUMS"));
    assert!(script.contains("update-manifest.example.json"));
    assert!(script.contains("dpkg-deb"));
    assert!(script.contains("__BROADCAST_NATIVE_PAYLOAD_BELOW__"));
    let manifest = include_str!("../packaging/update-manifest.example.json");
    let parsed: serde_json::Value = serde_json::from_str(manifest).expect("example update manifest JSON");
    assert!(parsed.get("version").and_then(|v| v.as_str()).is_some());
    assert!(parsed.get("url").is_some());
}
