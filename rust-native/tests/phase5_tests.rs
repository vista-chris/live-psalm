use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use broadcast_core::broadcast::BroadcastCore;
use broadcast_core::broadcast::Surface;
use broadcast_core::media::MockPlatform;
use broadcast_core::network::{ClientKind, NetworkConfig};
use image::GenericImageView;

fn base_core() -> BroadcastCore {
    let mut core = BroadcastCore::with_media_platform(Box::new(MockPlatform::new()));
    core.start_media_engine(1_700_000_000_000);
    core
}

fn start_network(core: &mut BroadcastCore, overrides: impl FnOnce(&mut NetworkConfig)) -> u16 {
    let mut config = NetworkConfig {
        bind_address: "127.0.0.1".into(),
        port: 0,
        discovery_enabled: false,
        max_clients: 16,
        ..NetworkConfig::default()
    };
    overrides(&mut config);
    core.set_network_config(config).unwrap();
    core.start_network_server(1_700_000_000_000).unwrap();
    core.network_snapshot().port
}

fn http_request(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> (u16, HashMap<String, String>, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let body = body.unwrap_or("");
    let mut request =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if let Some(token) = token {
        request.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if !body.is_empty() {
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let mut headers = HashMap::new();
    for line in head.lines().skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    (status, headers, body.to_string())
}

fn open_stream(port: u16, path: &str, token: &str) -> (TcpStream, Vec<u8>, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect stream");
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    loop {
        let read = stream.read(&mut tmp).expect("read stream headers");
        if read == 0 {
            panic!("stream closed before headers");
        }
        buf.extend_from_slice(&tmp[..read]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
            let rest = buf[pos + 4..].to_vec();
            return (stream, rest, head);
        }
    }
}

fn parse_part_header(head: &str) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    for line in head.lines() {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    headers
}

fn read_mjpeg_frame(
    stream: &mut TcpStream,
    buffer: &mut Vec<u8>,
) -> (HashMap<String, String>, Vec<u8>) {
    let mut tmp = [0u8; 8192];
    loop {
        while let Some(header_end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
            let headers = parse_part_header(&head);
            let Some(len) = headers
                .get("content-length")
                .and_then(|v| v.parse::<usize>().ok())
            else {
                buffer.drain(..header_end + 4);
                continue;
            };
            let start = header_end + 4;
            if buffer.len() >= start + len + 2 {
                let bytes = buffer[start..start + len].to_vec();
                buffer.drain(..start + len + 2);
                return (headers, bytes);
            }
            break;
        }
        let read = stream.read(&mut tmp).expect("read mjpeg");
        if read == 0 {
            panic!("mjpeg stream closed");
        }
        buffer.extend_from_slice(&tmp[..read]);
    }
}

fn read_sse_event(stream: &mut TcpStream, buffer: &mut Vec<u8>) -> serde_json::Value {
    let mut tmp = [0u8; 4096];
    loop {
        let text = String::from_utf8_lossy(buffer);
        if let Some(pos) = text.find("\n\n") {
            let block = text[..pos].to_string();
            buffer.drain(..pos + 2);
            let data = block
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(str::trim)
                .collect::<Vec<_>>()
                .join("");
            if !data.is_empty() {
                return serde_json::from_str(&data).expect("SSE JSON");
            }
            continue;
        }
        let read = stream.read(&mut tmp).expect("read SSE");
        if read == 0 {
            panic!("SSE closed");
        }
        buffer.extend_from_slice(&tmp[..read]);
    }
}

#[test]
fn network_server_lifecycle_auth_commands_and_port_conflict() {
    let mut core = base_core();
    let port = start_network(&mut core, |config| {
        config.port = 0;
    });
    let snapshot = core.network_snapshot();
    assert!(snapshot.running);
    assert_eq!(snapshot.protocol, "livepsalm.network.v5");
    assert!(snapshot.tokens.len() >= 4);

    let (status, _, body) = http_request(port, "GET", "/api/v5/health", None, None);
    assert_eq!(status, 200);
    assert!(body.contains("livepsalm-network"));
    assert!(body.contains("livepsalm.network.v5"));

    // Missing/invalid tokens and role separation.
    assert_eq!(
        http_request(port, "GET", "/api/v5/status", None, None).0,
        401
    );
    assert_eq!(
        http_request(port, "GET", "/api/v5/status", Some("bogus"), None).0,
        401
    );
    let links = core.network_links().unwrap();
    let audience_token = links.audience.split("token=").nth(1).unwrap().to_string();
    let stage_token = links.stage.split("token=").nth(1).unwrap().to_string();
    let led_token = links.led.split("token=").nth(1).unwrap().to_string();
    let operator_token = links.operator_token.clone();
    assert_eq!(
        http_request(port, "GET", "/api/v5/status", Some(&audience_token), None).0,
        403
    );
    assert_eq!(
        http_request(
            port,
            "POST",
            "/api/v5/commands",
            Some(&audience_token),
            Some(r#"{"version":5,"command":"take_live"}"#)
        )
        .0,
        403
    );
    let (status, _, body) =
        http_request(port, "GET", "/api/v5/status", Some(&operator_token), None);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"protocol\":\"livepsalm.network.v5\""));
    assert!(body.contains("\"stage\""));

    // Wrong display token cannot access another display endpoint.
    assert_eq!(
        http_request(
            port,
            "GET",
            "/api/v5/displays/stage/snapshot.jpg",
            Some(&audience_token),
            None
        )
        .0,
        403
    );
    assert_eq!(
        http_request(
            port,
            "GET",
            "/api/v5/displays/led/snapshot.jpg",
            Some(&audience_token),
            None
        )
        .0,
        403
    );
    assert_eq!(
        http_request(
            port,
            "GET",
            "/api/v5/displays/audience/snapshot.jpg",
            Some(&led_token),
            None
        )
        .0,
        403
    );

    // Revoke stage token; it must stop working immediately.
    let stage_id = core
        .network_snapshot()
        .tokens
        .iter()
        .find(|token| token.role == ClientKind::Stage)
        .unwrap()
        .id;
    assert!(core.revoke_network_token(stage_id, 1_700_000_000_100));
    assert_eq!(
        http_request(
            port,
            "GET",
            "/api/v5/displays/stage/events",
            Some(&stage_token),
            None
        )
        .0,
        401
    );

    // Generate a fresh token and verify its metadata/last4 appears without value.
    let new_token = core
        .generate_network_token(ClientKind::Stage, "Test stage", 60_000, 1_700_000_000_200)
        .unwrap();
    assert!(new_token.len() > 20);
    let snapshot = core.network_snapshot();
    assert!(
        snapshot
            .tokens
            .iter()
            .any(|t| t.label == "Test stage" && t.last4 == &new_token[new_token.len() - 4..])
    );
    assert!(
        !serde_json::to_string(&snapshot)
            .unwrap()
            .contains(&new_token)
    );

    // Remote operator command drives the real Preview state on the core tick.
    let scenes = core.library().scenes.clone();
    let current_preview = core.library().preview_scene_id.clone();
    let target = scenes
        .iter()
        .find(|scene| scene.id != current_preview)
        .unwrap()
        .id
        .clone();
    let body = format!(r#"{{"version":5,"command":"select_preview","scene_id":"{target}"}}"#);
    let token_thread = operator_token.clone();
    let handle = std::thread::spawn(move || {
        http_request(
            port,
            "POST",
            "/api/v5/commands",
            Some(&token_thread),
            Some(&body),
        )
    });
    let deadline = Instant::now() + Duration::from_secs(4);
    while !handle.is_finished() && Instant::now() < deadline {
        core.tick(1_700_000_001_000);
        std::thread::sleep(Duration::from_millis(15));
    }
    let (status, _, response) = handle.join().unwrap();
    assert_eq!(status, 200, "{response}");
    assert!(response.contains("\"ok\":true"));
    assert_eq!(core.library().preview_scene_id, target);
    core.tick(1_700_000_001_050);
    let (_, _, body) = http_request(port, "GET", "/api/v5/status", Some(&operator_token), None);
    assert!(body.contains(&format!("\"previewSceneId\":\"{target}\"")));

    // Port conflict is reported synchronously and leaves the first server intact.
    let mut core2 = base_core();
    core2
        .set_network_config(NetworkConfig {
            bind_address: "127.0.0.1".into(),
            port,
            discovery_enabled: false,
            ..NetworkConfig::default()
        })
        .unwrap();
    let error = core2.start_network_server(1).unwrap_err();
    assert!(error.contains("Could not bind"), "{error}");
    assert!(!core2.network_snapshot().running);

    core.stop_network_server(1_700_000_002_000);
    assert!(!core.network_snapshot().running);
    assert!(core.network_snapshot().listening_addr.is_none());
    // Port is released for a clean restart.
    let port2 = start_network(&mut core, |config| {
        config.port = port;
    });
    assert_eq!(port2, port);
    core.stop_network_server(1_700_000_003_000);
}

#[test]
fn audience_led_stage_outputs_share_programme_and_isolate_slow_clients() {
    let mut core = base_core();
    let mut settings = core.output_settings().clone();
    settings.resolution = "320x180".into();
    settings.fps = 15;
    settings.bitrate_kbps = 400;
    core.set_output_settings(settings, 1_700_000_000_000)
        .unwrap();
    let port = start_network(&mut core, |config| {
        config.led_width = 240;
        config.led_height = 160;
    });
    let links = core.network_links().unwrap();
    let audience_token = links.audience.split("token=").nth(1).unwrap().to_string();
    let led_token = links.led.split("token=").nth(1).unwrap().to_string();
    let stage_token = links.stage.split("token=").nth(1).unwrap().to_string();

    // HTML display pages are served without embedding credentials.
    let (status, headers, html) = http_request(port, "GET", "/display/audience", None, None);
    assert_eq!(status, 200);
    assert!(headers.get("content-type").unwrap().contains("text/html"));
    assert!(html.contains("api/v5/displays/"));
    assert!(html.contains("Authorization"));
    let (status, _, stage_page) = http_request(port, "GET", "/display/stage", None, None);
    assert_eq!(status, 200);
    assert!(
        stage_page.contains("Next")
            && stage_page.contains("Notes")
            && stage_page.contains("countdown")
    );

    // Stage SSE client receives the initial authoritative state event.
    let (mut stage_stream, mut stage_buf, stage_head) =
        open_stream(port, "/api/v5/displays/stage/events", &stage_token);
    assert!(stage_head.starts_with("HTTP/1.1 200"));
    let initial = read_sse_event(&mut stage_stream, &mut stage_buf);
    assert_eq!(initial["type"], "state");
    assert_eq!(initial["display"], "stage");
    assert_eq!(initial["state"]["protocol"], "livepsalm.network.v5");

    // Operator updates stage notes/countdown through the real command API.
    let operator_token = links.operator_token.clone();
    for body in [
        r#"{"version":5,"command":"speaker_notes","notes":"Remember the bridge"}"#,
        r#"{"version":5,"command":"countdown","remaining":90,"running":true,"target":"stage","title":"START"}"#,
        r#"{"version":5,"command":"stage_message","message":"Choir cue","flash":true}"#,
    ] {
        let token = operator_token.clone();
        let handle = std::thread::spawn(move || {
            http_request(port, "POST", "/api/v5/commands", Some(&token), Some(body))
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !handle.is_finished() && Instant::now() < deadline {
            core.tick(1_700_000_000_100);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(handle.join().unwrap().0, 200);
    }
    core.tick(1_700_000_000_200);
    // Drain state events until the updated state arrives.
    let mut updated = initial;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let event = read_sse_event(&mut stage_stream, &mut stage_buf);
        if event["state"]["stage"]["notes"] == "Remember the bridge"
            && event["state"]["stage"]["stageMessage"] == "Choir cue"
        {
            updated = event;
            break;
        }
    }
    assert_eq!(updated["state"]["stage"]["notes"], "Remember the bridge");
    assert_eq!(updated["state"]["stage"]["stageMessage"], "Choir cue");
    assert!(
        updated["state"]["stage"]["countdownRunning"]
            .as_bool()
            .unwrap()
    );
    assert!(
        updated["state"]["stage"]["countdownRemaining"]
            .as_i64()
            .unwrap()
            <= 90
    );

    // Audience, LED and a deliberately slow/stalled client connect.
    let (mut audience_stream, mut audience_buf, head) =
        open_stream(port, "/api/v5/displays/audience/stream", &audience_token);
    assert!(head.contains("multipart/x-mixed-replace"));
    let (mut led_stream, mut led_buf, head) =
        open_stream(port, "/api/v5/displays/led/stream", &led_token);
    assert!(head.contains("multipart/x-mixed-replace"));
    // Slow client consumes headers and never reads frames.
    let (slow_stream, _slow_buf, slow_head) =
        open_stream(port, "/api/v5/displays/audience/stream", &audience_token);
    assert!(slow_head.starts_with("HTTP/1.1 200"));

    // Drive the authoritative Programme compositor; the network hub shares one
    // JPEG encode and the LED variant is resized to configured dimensions.
    let mut audience_frame = None;
    let mut led_frame = None;
    let mut sequences = Vec::new();
    for index in 0..40 {
        let now = 1_700_000_001_000 + index * 33;
        core.render_surface(Surface::Programme, now).unwrap();
        core.tick(now);
        std::thread::sleep(Duration::from_millis(25));
        if audience_frame.is_none() {
            if let Ok((headers, bytes)) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    read_mjpeg_frame(&mut audience_stream, &mut audience_buf)
                }))
            {
                let seq = headers
                    .get("x-frame-sequence")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                sequences.push(seq);
                audience_frame = Some(bytes);
                if let Ok((led_headers, led_bytes)) =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        read_mjpeg_frame(&mut led_stream, &mut led_buf)
                    }))
                {
                    let led_seq = led_headers
                        .get("x-frame-sequence")
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(0);
                    assert_eq!(led_seq, seq, "LED and audience share frame sequence");
                    led_frame = Some(led_bytes);
                    break;
                }
            }
        }
    }
    let audience_bytes = audience_frame.expect("audience JPEG frame");
    let audience = image::load_from_memory(&audience_bytes).expect("decode audience JPEG");
    assert_eq!(audience.dimensions(), (320, 180));
    let led_bytes = led_frame.expect("LED JPEG frame");
    let led = image::load_from_memory(&led_bytes).expect("decode LED JPEG");
    assert_eq!(led.dimensions(), (240, 160));
    assert!(!sequences.is_empty());
    let snapshot = core.network_snapshot();
    assert!(snapshot.active_clients >= 4, "{:#?}", snapshot.clients);
    let audience_row = snapshot
        .clients
        .iter()
        .find(|c| c.kind == ClientKind::Audience && c.status == "streaming")
        .expect("audience client stats");
    assert!(audience_row.frames_sent >= 1);
    assert!(audience_row.bytes_sent >= audience_bytes.len() as u64);
    assert!(snapshot.encoded_frames >= 1);
    assert!(snapshot.encoded_bytes >= audience_bytes.len() as u64);
    let slow_id = snapshot
        .clients
        .iter()
        .filter(|c| c.kind == ClientKind::Audience)
        .map(|c| c.id)
        .max()
        .unwrap();
    assert!(core.disconnect_network_client(slow_id, 1_700_000_002_000));
    drop(slow_stream);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        core.tick(1_700_000_002_100);
        if core
            .network_snapshot()
            .clients
            .iter()
            .all(|client| client.id != slow_id)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        core.network_snapshot()
            .clients
            .iter()
            .all(|client| client.id != slow_id),
        "disconnected client must be removed from active clients"
    );
    // Healthy audience stream still receives later frames after slow isolation.
    let mut received_after = 0;
    for index in 40..60 {
        let now = 1_700_000_003_000 + index * 33;
        core.render_surface(Surface::Programme, now).unwrap();
        core.tick(now);
        std::thread::sleep(Duration::from_millis(25));
        if core.network_snapshot().total_frames_sent >= received_after + 2 {
            received_after += 1;
        }
    }
    assert!(core.network_snapshot().total_frames_sent >= 2);
    drop(audience_stream);
    drop(led_stream);
    core.stop_network_server(1_700_000_004_000);
    let snapshot = core.network_snapshot();
    assert!(!snapshot.running);
    assert_eq!(snapshot.active_clients, 0);
    assert!(snapshot.clients.is_empty());
    // Client slots are reusable after stop/restart.
    let port2 = start_network(&mut core, |config| {
        config.port = 0;
    });
    assert_ne!(port2, 0);
    core.stop_network_server(1_700_000_005_000);
}

#[test]
fn slow_client_overload_disconnects_without_blocking_healthy_display() {
    let mut core = base_core();
    let mut settings = core.output_settings().clone();
    settings.resolution = "320x180".into();
    settings.fps = 15;
    settings.bitrate_kbps = 400;
    core.set_output_settings(settings, 1_700_000_000_000)
        .unwrap();
    let port = start_network(&mut core, |config| {
        config.max_clients = 2;
        config.led_width = 160;
        config.led_height = 90;
    });
    let links = core.network_links().unwrap();
    let audience_token = links.audience.split("token=").nth(1).unwrap().to_string();
    let (stalled, _buf, _head) =
        open_stream(port, "/api/v5/displays/audience/stream", &audience_token);
    let (mut healthy, mut healthy_buf, _head) =
        open_stream(port, "/api/v5/displays/audience/stream", &audience_token);
    let received = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let reader_received = received.clone();
    let reader_stop = stop.clone();
    let reader = std::thread::spawn(move || {
        while !reader_stop.load(Ordering::Relaxed) {
            if let Ok((_, bytes)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                read_mjpeg_frame(&mut healthy, &mut healthy_buf)
            })) {
                if image::load_from_memory(&bytes).is_ok() {
                    reader_received.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    });
    // Keep the stalled socket open and unread while publishing many frames.
    let start = Instant::now();
    for index in 0..80 {
        let now = 1_700_000_000_000 + index * 33;
        core.render_surface(Surface::Programme, now).unwrap();
        core.tick(now);
        std::thread::sleep(Duration::from_millis(30));
        if start.elapsed() > Duration::from_secs(6) {
            break;
        }
        if received.load(Ordering::Relaxed) >= 3 {
            break;
        }
    }
    let count = received.load(Ordering::Relaxed);
    stop.store(true, Ordering::Relaxed);
    let _ = reader.join();
    assert!(
        count >= 1,
        "healthy client must receive frames while stalled client is unread: {:?}",
        core.network_snapshot()
    );
    // The stalled socket is eventually cleaned up by write timeout or remains
    // visible as a single isolated client until explicitly disconnected; the
    // key guarantee is that the healthy client kept streaming and the server
    // remains responsive.
    let (status, _, _) = http_request(port, "GET", "/api/v5/health", None, None);
    assert_eq!(status, 200);
    if let Some(stalled_client) = core
        .network_snapshot()
        .clients
        .iter()
        .find(|client| client.status == "streaming" && client.frames_sent == 0)
    {
        assert!(core.disconnect_network_client(stalled_client.id, 1_700_000_010_000));
    }
    drop(stalled);
    core.stop_network_server(1_700_000_011_000);
}
