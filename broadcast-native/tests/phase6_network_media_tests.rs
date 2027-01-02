//! Phase 6 network/external media integration tests: persisted network and NDI
//! receive settings, live NDI session reconfiguration and explicit capability
//! states.

use broadcast_core::broadcast::BroadcastCore;
use broadcast_core::media::{
    MediaCapabilities, MockPlatform, NdiBandwidth, NdiColorFormat, NdiReceiveConfig,
};
use broadcast_core::network::NetworkConfig;
use broadcast_core::scene::model::{SceneElement, create_ndi_element};

const T0: u64 = 1_700_000_000_000;

#[test]
fn ndi_receive_settings_reconfigure_live_capture_and_expose_snapshot() {
    let platform = MockPlatform::new();
    let mut core = BroadcastCore::with_media_platform(Box::new(platform.clone()));
    core.start_media_engine(T0);

    let scene_id = core.library().active_scene_id.clone();
    let mut element = create_ndi_element("Mock NDI Camera", |_| {});
    element.base.visible = true;
    core.add_element(&scene_id, SceneElement::Browser(element), T0 + 1);
    core.sync_media(T0 + 2);

    assert_eq!(platform.last_ndi_config(), Some(NdiReceiveConfig::default()));

    let updated = NdiReceiveConfig {
        bandwidth: NdiBandwidth::Lowest,
        color_format: NdiColorFormat::Uyvy,
        audio_enabled: false,
    };
    assert!(core.set_ndi_receive_config(updated.clone(), T0 + 3));
    assert!(!core.set_ndi_receive_config(updated.clone(), T0 + 4));
    assert_eq!(platform.last_ndi_config(), Some(updated.clone()));
    assert_eq!(core.ndi_receive_config(), &updated);
    assert_eq!(core.network_snapshot().ndi.config, updated);

    // Audio-only bandwidth normalizes audio back on and recreates the session.
    let audio_only = NdiReceiveConfig {
        bandwidth: NdiBandwidth::AudioOnly,
        color_format: NdiColorFormat::Bgra,
        audio_enabled: false,
    };
    assert!(core.set_ndi_receive_config(audio_only, T0 + 5));
    assert_eq!(
        platform.last_ndi_config(),
        Some(NdiReceiveConfig {
            bandwidth: NdiBandwidth::AudioOnly,
            color_format: NdiColorFormat::Bgra,
            audio_enabled: true,
        })
    );
    let ndi_video = core
        .media_diagnostics()
        .video
        .sources
        .iter()
        .find(|source| source.kind == broadcast_core::media::VideoSourceKind::Ndi)
        .cloned()
        .expect("NDI capture session remains active");
    assert_eq!(ndi_video.phase, broadcast_core::media::MediaSourcePhase::Running);
    assert!(platform.start_count(&ndi_video.key) >= 3);
    core.stop_media_engine();
}

#[test]
fn network_config_round_trips_limits_and_tls_deployment_fields() {
    let original = NetworkConfig {
        bind_address: "127.0.0.1".into(),
        port: 8123,
        discovery_enabled: false,
        led_width: 1280,
        led_height: 720,
        max_clients: 12,
        rate_limit_per_min: 500,
        public_url: Some("https://broadcast.example.com".into()),
        tls_terminated: true,
    };
    let json = serde_json::to_string(&original).expect("serialize network config");
    let mut decoded: NetworkConfig =
        serde_json::from_str(&json).expect("deserialize network config");
    decoded.normalized();
    assert_eq!(decoded, original);

    let mut core = BroadcastCore::new();
    core.set_network_config(decoded.clone())
        .expect("apply network config");
    assert_eq!(core.network_config(), decoded);
    let snapshot = core.network_snapshot();
    assert_eq!(snapshot.bind_address, "127.0.0.1");
    assert_eq!(snapshot.port, 8123);
    assert_eq!(snapshot.tls_terminated, true);
    assert_eq!(
        snapshot.public_url.as_deref(),
        Some("https://broadcast.example.com")
    );
}

#[test]
fn external_media_capabilities_are_explicit_and_conservative() {
    let capabilities = MediaCapabilities::default();
    assert!(!capabilities.screen_capture);
    assert!(!capabilities.window_capture);
    assert!(!capabilities.browser_source);
    assert!(!capabilities.ndi_receive);
    assert!(!capabilities.ndi_send);
    assert!(!capabilities.wayland_capture);
    assert!(!capabilities.native_tls);

    let mut core = BroadcastCore::with_media_platform(Box::new(MockPlatform::new()));
    core.start_media_engine(T0);
    let catalog = core.media_device_catalog().clone();
    assert_eq!(catalog.capabilities, MediaCapabilities::default());
    core.stop_media_engine();
}

fn minimal_http_status(port: u16, path: &str, token: Option<&str>) -> u16 {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect network server");
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(3)));
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if let Some(token) = token {
        request.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0)
}

#[test]
fn credential_vault_persists_rotates_tokens_and_records_redacted_audit() {
    let directory = std::env::temp_dir().join(format!(
        "livepsalm-phase6-vault-{}-{}",
        std::process::id(),
        T0
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let vault = directory.join("network-tokens.json");

    let mut core = BroadcastCore::with_media_platform(Box::new(MockPlatform::new()));
    core.set_network_token_vault_path(Some(vault.clone()))
        .expect("configure vault");
    core.set_network_config(NetworkConfig {
        bind_address: "127.0.0.1".into(),
        port: 0,
        discovery_enabled: false,
        ..NetworkConfig::default()
    })
    .unwrap();
    core.start_network_server(T0).unwrap();
    let first_port = core.network_snapshot().port;
    let first_links = core.network_links().unwrap();
    let first_operator = first_links.operator_token.clone();
    assert!(vault.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&vault).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    assert_eq!(
        minimal_http_status(first_port, "/api/v5/status", Some(&first_operator)),
        200
    );
    core.stop_network_server(T0 + 1);

    // A fresh core restores the same credentials from the local vault.
    let mut restarted = BroadcastCore::with_media_platform(Box::new(MockPlatform::new()));
    restarted
        .set_network_token_vault_path(Some(vault.clone()))
        .expect("restore vault");
    restarted
        .set_network_config(NetworkConfig {
            bind_address: "127.0.0.1".into(),
            port: 0,
            discovery_enabled: false,
            ..NetworkConfig::default()
        })
        .unwrap();
    restarted.start_network_server(T0 + 2).unwrap();
    let port = restarted.network_snapshot().port;
    let restored = restarted.network_links().unwrap();
    assert_eq!(restored.operator_token, first_operator);

    let rotated = restarted
        .rotate_network_token(
            broadcast_core::network::ClientKind::Operator,
            "Operator / remote control",
            24 * 60 * 60 * 1000,
            T0 + 3,
        )
        .unwrap();
    assert_ne!(rotated, first_operator);
    assert_eq!(
        minimal_http_status(port, "/api/v5/status", Some(&first_operator)),
        401
    );
    assert_eq!(
        minimal_http_status(port, "/api/v5/status", Some(&rotated)),
        200
    );
    assert_eq!(
        minimal_http_status(port, "/api/v5/status", None),
        401
    );
    let snapshot = restarted.network_snapshot();
    assert!(
        snapshot
            .audit
            .iter()
            .any(|entry| entry.action == "credential.rotate"
                && entry.outcome == "success"
                && !entry.detail.contains(&rotated))
    );
    assert!(
        snapshot
            .audit
            .iter()
            .any(|entry| entry.action == "remote.status" && entry.outcome == "denied")
    );
    // No raw token value is embedded in the audit log.
    assert!(
        snapshot
            .audit
            .iter()
            .all(|entry| !entry.detail.contains(&rotated)
                && !entry.detail.contains(&first_operator))
    );
    restarted.stop_network_server(T0 + 4);
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn stage_state_uses_live_studio_slide_content_and_notes() {
    use broadcast_core::studio::{ProgrammeSource, StudioOutputState, StudioSurface};
    let theme = content::builtin_themes().into_iter().next().unwrap();
    let mut live_slide = content::PresentationSlide::new("John 3:16");
    live_slide.notes = "Explain the context briefly.".into();
    let live_id = live_slide.id.clone();
    let mut next_slide = content::PresentationSlide::new("John 3:17");
    next_slide.notes = "Next verse note".into();
    let next_id = next_slide.id.clone();
    let programme = StudioSurface {
        presentation_id: "pres-live".into(),
        presentation_title: "John 3:16 (ASV)".into(),
        slide_id: live_id,
        slide_name: "John 3:16".into(),
        slide_index: 0,
        slide_count: 2,
        slide: live_slide,
        theme: theme.clone(),
        item_background: None,
        global_background: None,
        show_logo: false,
        logo: None,
        black: false,
        cleared: false,
    };
    let preview = StudioSurface {
        presentation_id: "pres-live".into(),
        presentation_title: "John 3:16 (ASV)".into(),
        slide_id: next_id,
        slide_name: "John 3:17".into(),
        slide_index: 1,
        slide_count: 2,
        slide: next_slide,
        theme,
        item_background: None,
        global_background: None,
        show_logo: false,
        logo: None,
        black: false,
        cleared: false,
    };
    let mut core = BroadcastCore::with_media_platform(Box::new(MockPlatform::new()));
    core.set_programme_source(ProgrammeSource::Studio);
    assert!(core.set_studio_output_state(
        StudioOutputState {
            preview: Some(preview),
            programme: Some(programme),
            transition_override: None,
        },
        T0,
    ));
    core.tick(T0 + 1);
    let stage = core.network_snapshot().stage;
    assert_eq!(stage.programme_source, "Studio");
    assert_eq!(stage.current_reference, "John 3:16 (ASV)");
    assert_eq!(stage.current_subtitle, "John 3:16");
    assert_eq!(stage.current_text, "John 3:16");
    assert_eq!(stage.notes, "Explain the context briefly.");
    assert_eq!(stage.next_reference, "John 3:16 (ASV)");
    assert_eq!(stage.next_subtitle, "John 3:17");
    assert_eq!(stage.next_text, "John 3:17");
}
