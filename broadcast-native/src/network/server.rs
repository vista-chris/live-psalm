//! Authenticated LAN/internet HTTP distribution server for Phase 5.
//!
//! Implemented directly on Tokio TCP with no web framework dependency:
//! * `/display/audience|stage|led` — self-contained display pages (token passed
//!   in the URL fragment and sent only as an Authorization header);
//! * MJPEG streams for audience/LED (one shared Programme JPEG encode, LED
//!   variant cropped/letterboxed to configured dimensions);
//! * SSE state stream with stage-specific current/next/notes/countdown/cue
//!   layout (no duplicate Programme compositor);
//! * authenticated remote operator JSON command/status API (protocol v5);
//! * optional mDNS `_livepsalm._tcp.local` advertisement;
//! * per-client bounded/latest-frame delivery, slow-client skipping, rate
//!   limiting and live client/diagnostics management.

use std::collections::{BTreeMap, VecDeque};
use std::net::{IpAddr, SocketAddr, TcpListener as StdTcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::network::auth::{ClientKind, RateLimiter, TokenInfo, TokenRequirement, TokenStore};
use crate::network::discovery;
use crate::network::{NdiSummary, PROTOCOL, PROTOCOL_VERSION};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkConfig {
    /// Bind interface: `0.0.0.0` for LAN, `127.0.0.1` for reverse-proxy-only.
    pub bind_address: String,
    pub port: u16,
    pub discovery_enabled: bool,
    pub led_width: u32,
    pub led_height: u32,
    pub max_clients: usize,
    pub rate_limit_per_min: u32,
    /// Optional public HTTPS base URL when deployed behind a TLS proxy.
    #[serde(default)]
    pub public_url: Option<String>,
    /// Informational flag documenting that TLS is terminated by a reverse proxy.
    #[serde(default)]
    pub tls_terminated: bool,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            bind_address: "0.0.0.0".into(),
            port: 8080,
            discovery_enabled: true,
            led_width: 1920,
            led_height: 1080,
            max_clients: 64,
            rate_limit_per_min: 240,
            public_url: None,
            tls_terminated: false,
        }
    }
}

impl NetworkConfig {
    pub fn normalized(&mut self) {
        self.bind_address = self.bind_address.trim().to_string();
        if self.bind_address.is_empty() {
            self.bind_address = "0.0.0.0".into();
        }
        self.led_width = self.led_width.clamp(64, 7680) & !1;
        self.led_height = self.led_height.clamp(64, 4320) & !1;
        self.max_clients = self.max_clients.clamp(1, 256);
        self.rate_limit_per_min = self.rate_limit_per_min.clamp(10, 10_000);
        self.public_url = self
            .public_url
            .as_ref()
            .map(|value| value.trim().trim_end_matches('/').to_string())
            .filter(|value| !value.is_empty());
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub id: u64,
    pub kind: ClientKind,
    pub client_type: String,
    pub remote_addr: String,
    pub path: String,
    pub transport: String,
    pub status: String,
    pub connected_at_ms: u64,
    pub last_activity_ms: u64,
    pub frames_sent: u64,
    pub frames_dropped: u64,
    pub bytes_sent: u64,
    pub delivery_latency_ms: f32,
    pub frame_rate: f32,
    pub queue_pressure: f32,
}

impl Default for ClientKind {
    fn default() -> Self {
        Self::Operator
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StageState {
    pub current_scene_id: String,
    pub current_scene_name: String,
    pub current_text: String,
    pub next_scene_id: String,
    pub next_scene_name: String,
    pub next_text: String,
    #[serde(default)]
    pub programme_source: String,
    #[serde(default)]
    pub current_reference: String,
    #[serde(default)]
    pub current_subtitle: String,
    #[serde(default)]
    pub current_translation: String,
    #[serde(default)]
    pub current_section: String,
    #[serde(default)]
    pub current_notes: String,
    #[serde(default)]
    pub next_reference: String,
    #[serde(default)]
    pub next_subtitle: String,
    #[serde(default)]
    pub next_translation: String,
    #[serde(default)]
    pub next_section: String,
    pub notes: String,
    pub stage_message: Option<String>,
    pub stage_message_flash: bool,
    pub countdown_remaining: i64,
    pub countdown_running: bool,
    pub countdown_target: String,
    pub countdown_title: String,
    pub broadcast_phase: String,
    pub recording_status: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RemoteState {
    pub protocol: String,
    pub version: u32,
    pub updated_at_ms: u64,
    pub session_live: bool,
    pub programme_scene_id: String,
    pub programme_scene_name: String,
    pub programme_text: String,
    pub preview_scene_id: String,
    pub preview_scene_name: String,
    pub preview_text: String,
    pub broadcast_phase: String,
    pub streaming_destinations: usize,
    pub recording_status: String,
    pub recording_path: Option<String>,
    pub stage: StageState,
    pub diagnostics_tail: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSnapshot {
    pub running: bool,
    pub protocol: String,
    pub version: u32,
    pub bind_address: String,
    pub port: u16,
    pub listening_addr: Option<String>,
    pub uptime_ms: u64,
    pub active_clients: usize,
    pub total_connections: u64,
    pub total_bytes_sent: u64,
    pub total_frames_sent: u64,
    pub total_frames_dropped: u64,
    pub encoded_frames: u64,
    pub encoded_bytes: u64,
    pub errors: Vec<String>,
    pub clients: Vec<ClientInfo>,
    pub tokens: Vec<TokenInfo>,
    pub discovery_enabled: bool,
    pub discovery_status: String,
    pub discovery_service: String,
    pub led_width: u32,
    pub led_height: u32,
    pub tls_terminated: bool,
    pub public_url: Option<String>,
    pub ndi: NdiSummary,
    #[serde(default)]
    pub stage: StageState,
    #[serde(default)]
    pub audit: Vec<NetworkAuditEntry>,
}

/// Redacted remote-control / credential audit entry. Token values are never
/// included; only role metadata, action and outcome are recorded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAuditEntry {
    pub id: u64,
    pub timestamp_ms: u64,
    pub remote_addr: String,
    pub role: Option<ClientKind>,
    pub action: String,
    pub outcome: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkLinks {
    pub base_url: String,
    pub audience: String,
    pub stage: String,
    pub led: String,
    pub operator_token: String,
    pub protocol: String,
    pub deployed_behind_tls_proxy: bool,
}

#[derive(Clone, Debug)]
pub enum NetworkCommand {
    TakeLive,
    SelectPreview(String),
    StartStreaming,
    StopStreaming,
    StartRecording,
    StopRecording,
    StageMessage {
        message: Option<String>,
        flash: bool,
    },
    SpeakerNotes(String),
    Countdown {
        remaining: i64,
        running: bool,
        target: String,
        title: String,
    },
    RefreshDevices,
}

pub struct PendingCommand {
    pub command: NetworkCommand,
    pub reply: tokio::sync::oneshot::Sender<Result<Value, String>>,
}

#[derive(Clone)]
struct RawFrame {
    width: u32,
    height: u32,
    rgba: Arc<[u8]>,
    sequence: u64,
    timestamp_ms: u64,
}

#[derive(Clone)]
struct EncodedJpeg {
    sequence: u64,
    timestamp_ms: u64,
    bytes: Arc<Vec<u8>>,
}

struct ClientEntry {
    info: ClientInfo,
    cancel: Arc<tokio::sync::Notify>,
}

struct SharedState {
    running: bool,
    config: NetworkConfig,
    listening_addr: Option<String>,
    started_at_ms: u64,
    total_connections: u64,
    total_bytes_sent: u64,
    total_frames_sent: u64,
    total_frames_dropped: u64,
    encoded_frames: u64,
    encoded_bytes: u64,
    errors: VecDeque<String>,
    tokens: TokenStore,
    clients: BTreeMap<u64, ClientEntry>,
    next_client_id: u64,
    remote: RemoteState,
    state_revision: u64,
    raw_frame: Option<RawFrame>,
    encoded_sequence: u64,
    jpeg_audience: Option<EncodedJpeg>,
    jpeg_led: Option<EncodedJpeg>,
    active_streams: usize,
    discovery_status: String,
    ndi: NdiSummary,
    rate_limiter: RateLimiter,
    audit: VecDeque<NetworkAuditEntry>,
    next_audit_id: u64,
}

impl SharedState {
    fn record_error(&mut self, message: impl Into<String>) {
        self.errors.push_back(message.into());
        while self.errors.len() > 32 {
            self.errors.pop_front();
        }
    }
}

struct Shared {
    state: Mutex<SharedState>,
    media_notify: tokio::sync::Notify,
    state_tx: Mutex<tokio::sync::watch::Sender<u64>>,
    media_cv: Condvar,
    encoder_stop: AtomicBool,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

struct RuntimeHandle {
    shutdown: tokio::sync::watch::Sender<bool>,
    join: Option<JoinHandle<()>>,
}

/// Owned by `BroadcastCore`. The network runtime thread is independent of GPUI.
pub struct NetworkServer {
    shared: Arc<Shared>,
    runtime: Option<RuntimeHandle>,
    command_rx: Receiver<PendingCommand>,
    vault_path: Option<PathBuf>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn record_audit(
    state: &mut SharedState,
    remote_addr: &str,
    role: Option<ClientKind>,
    action: &str,
    outcome: &str,
    detail: impl Into<String>,
) {
    let id = state.next_audit_id;
    state.next_audit_id = state.next_audit_id.wrapping_add(1).max(1);
    state.audit.push_back(NetworkAuditEntry {
        id,
        timestamp_ms: now_ms(),
        remote_addr: remote_addr.to_string(),
        role,
        action: action.to_string(),
        outcome: outcome.to_string(),
        detail: detail.into(),
    });
    while state.audit.len() > 200 {
        state.audit.pop_front();
    }
}

impl Default for NetworkServer {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkServer {
    pub fn new() -> Self {
        let (state_tx, _) = tokio::sync::watch::channel(0u64);
        let (_tx, rx) = mpsc::channel();
        let mut shared_state = SharedState {
            running: false,
            config: NetworkConfig::default(),
            listening_addr: None,
            started_at_ms: 0,
            total_connections: 0,
            total_bytes_sent: 0,
            total_frames_sent: 0,
            total_frames_dropped: 0,
            encoded_frames: 0,
            encoded_bytes: 0,
            errors: VecDeque::new(),
            tokens: TokenStore::new(),
            clients: BTreeMap::new(),
            next_client_id: 1,
            remote: RemoteState {
                protocol: PROTOCOL.into(),
                version: PROTOCOL_VERSION,
                ..RemoteState::default()
            },
            state_revision: 0,
            raw_frame: None,
            encoded_sequence: 0,
            jpeg_audience: None,
            jpeg_led: None,
            active_streams: 0,
            discovery_status: "Stopped".into(),
            ndi: NdiSummary::default(),
            rate_limiter: RateLimiter::new(240, 60_000),
            audit: VecDeque::new(),
            next_audit_id: 1,
        };
        shared_state.tokens.ensure_defaults();
        let shared = Arc::new(Shared {
            state: Mutex::new(shared_state),
            media_notify: tokio::sync::Notify::new(),
            state_tx: Mutex::new(state_tx),
            media_cv: Condvar::new(),
            encoder_stop: AtomicBool::new(true),
        });
        Self {
            shared,
            runtime: None,
            command_rx: rx,
            vault_path: None,
        }
    }

    pub fn config(&self) -> NetworkConfig {
        self.shared.lock().config.clone()
    }

    pub fn snapshot(&self) -> NetworkSnapshot {
        snapshot_shared(&self.shared)
    }

    #[allow(dead_code)]
    fn snapshot_unused(&self) -> NetworkSnapshot {
        let state = self.shared.lock();
        let uptime_ms = if state.running && state.started_at_ms > 0 {
            now_ms().saturating_sub(state.started_at_ms)
        } else {
            0
        };
        let clients: Vec<ClientInfo> = state
            .clients
            .values()
            .map(|entry| entry.info.clone())
            .collect();
        let tokens = state.tokens.info();
        let base_url = compute_base_url(&state.config, state.listening_addr.as_deref());
        NetworkSnapshot {
            running: state.running,
            protocol: PROTOCOL.into(),
            version: PROTOCOL_VERSION,
            bind_address: state.config.bind_address.clone(),
            port: state.config.port,
            listening_addr: state.listening_addr.clone(),
            uptime_ms,
            active_clients: clients.len(),
            total_connections: state.total_connections,
            total_bytes_sent: state.total_bytes_sent,
            total_frames_sent: state.total_frames_sent,
            total_frames_dropped: state.total_frames_dropped,
            encoded_frames: state.encoded_frames,
            encoded_bytes: state.encoded_bytes,
            errors: state.errors.iter().cloned().collect(),
            clients,
            tokens,
            discovery_enabled: state.config.discovery_enabled,
            discovery_status: state.discovery_status.clone(),
            discovery_service: discovery::SERVICE_TYPE.into(),
            led_width: state.config.led_width,
            led_height: state.config.led_height,
            tls_terminated: state.config.tls_terminated,
            public_url: state.config.public_url.clone(),
            ndi: state.ndi.clone(),
            stage: state.remote.stage.clone(),
            audit: state.audit.iter().cloned().collect(),
        }
        .with_base(base_url)
    }

    /// Configure the local owner-only credential vault. Loading restores
    /// unexpired tokens across restarts; the file contains token values and is
    /// never written to TOML, SQLite metadata or logs.
    pub fn set_token_vault_path(&mut self, path: Option<PathBuf>) -> Result<(), String> {
        match path {
            Some(path) => {
                if let Some(store) = TokenStore::load_from_path(&path)? {
                    let mut state = self.shared.lock();
                    state.tokens = store;
                    state.tokens.prune_expired();
                    state.tokens.ensure_defaults();
                }
                self.vault_path = Some(path);
                self.persist_tokens()?;
            }
            None => {
                self.vault_path = None;
            }
        }
        Ok(())
    }

    pub fn token_vault_path(&self) -> Option<&std::path::Path> {
        self.vault_path.as_deref()
    }

    fn persist_tokens(&self) -> Result<(), String> {
        let Some(path) = &self.vault_path else {
            return Ok(());
        };
        let store = self.shared.lock().tokens.clone();
        store.save_to_path(path)
    }

    pub fn links(&self) -> Option<NetworkLinks> {
        let state = self.shared.lock();
        let base = compute_base_url(&state.config, state.listening_addr.as_deref());
        let audience_token = state.tokens.token_for_role(ClientKind::Audience)?;
        let stage_token = state.tokens.token_for_role(ClientKind::Stage)?;
        let led_token = state.tokens.token_for_role(ClientKind::Led)?;
        let operator_token = state.tokens.token_for_role(ClientKind::Operator)?;
        Some(NetworkLinks {
            audience: format!("{base}/display/audience#token={audience_token}"),
            stage: format!("{base}/display/stage#token={stage_token}"),
            led: format!("{base}/display/led#token={led_token}"),
            operator_token,
            base_url: base,
            protocol: PROTOCOL.into(),
            deployed_behind_tls_proxy: state.config.public_url.is_some(),
        })
    }

    pub fn set_config(&mut self, mut config: NetworkConfig) -> Result<(), String> {
        if self.runtime.is_some() {
            return Err("Stop the network server before changing its configuration.".into());
        }
        config.normalized();
        config
            .bind_address
            .parse::<IpAddr>()
            .map_err(|_| "Network bind address must be an IPv4 or IPv6 address.".to_string())?;
        if config.port == 0 && config.public_url.is_some() {
            return Err("Set a fixed port when a public URL is configured.".into());
        }
        {
            let mut state = self.shared.lock();
            state.config = config.clone();
            state.rate_limiter = RateLimiter::new(config.rate_limit_per_min, 60_000);
        }
        Ok(())
    }

    pub fn start(&mut self, mut config: NetworkConfig) -> Result<(), String> {
        if self.runtime.is_some() {
            return Err("Network server is already running.".into());
        }
        config.normalized();
        let ip: IpAddr = config
            .bind_address
            .parse()
            .map_err(|_| "Network bind address must be an IPv4 or IPv6 address.".to_string())?;
        let std_listener =
            StdTcpListener::bind(SocketAddr::new(ip, config.port)).map_err(|error| {
                format!(
                    "Could not bind {}:{}: {error}",
                    config.bind_address, config.port
                )
            })?;
        let local_port = std_listener
            .local_addr()
            .map_err(|error| format!("Could not read bound address: {error}"))?
            .port();
        config.port = local_port;
        std_listener
            .set_nonblocking(true)
            .map_err(|error| format!("Could not configure listener: {error}"))?;
        let (command_tx, command_rx) = mpsc::channel();
        self.command_rx = command_rx;
        {
            let mut state = self.shared.lock();
            state.tokens.ensure_defaults();
            state.rate_limiter = RateLimiter::new(config.rate_limit_per_min, 60_000);
            state.config = config.clone();
            state.errors.clear();
            state.listening_addr = Some(format!("{}:{local_port}", config.bind_address));
            state.started_at_ms = now_ms();
            state.running = true;
            state.discovery_status = if config.discovery_enabled {
                "Starting discovery…".into()
            } else {
                "Discovery disabled".into()
            };
        }
        self.persist_tokens()?;
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        self.shared.encoder_stop.store(false, Ordering::Release);
        let shared = self.shared.clone();
        let runtime_shared = self.shared.clone();
        let join = thread::Builder::new()
            .name("broadcast-network-runtime".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let mut state = shared.lock();
                        state.running = false;
                        state.record_error(format!("Could not start network runtime: {error}"));
                        return;
                    }
                };
                runtime.block_on(async move {
                    match TcpListener::from_std(std_listener) {
                        Ok(listener) => {
                            run_server(
                                listener,
                                config,
                                runtime_shared.clone(),
                                command_tx,
                                shutdown_rx,
                            )
                            .await;
                        }
                        Err(error) => {
                            let mut state = runtime_shared.lock();
                            state.running = false;
                            state.record_error(format!("Could not start Tokio listener: {error}"));
                        }
                    }
                });
                shared.encoder_stop.store(true, Ordering::Release);
                shared.media_cv.notify_all();
                let mut state = shared.lock();
                state.running = false;
                state.listening_addr = None;
                for entry in state.clients.values() {
                    entry.cancel.notify_waiters();
                }
                state.clients.clear();
                state.active_streams = 0;
            })
            .map_err(|error| format!("Could not spawn network runtime thread: {error}"))?;
        self.runtime = Some(RuntimeHandle {
            shutdown: shutdown_tx,
            join: Some(join),
        });
        Ok(())
    }

    pub fn stop(&mut self) {
        let Some(mut handle) = self.runtime.take() else {
            return;
        };
        let _ = handle.shutdown.send(true);
        self.shared.encoder_stop.store(true, Ordering::Release);
        self.shared.media_cv.notify_all();
        if let Some(join) = handle.join.take() {
            let _ = join.join();
        }
        let mut state = self.shared.lock();
        state.running = false;
        state.listening_addr = None;
        for entry in state.clients.values() {
            entry.cancel.notify_waiters();
        }
        state.clients.clear();
        state.active_streams = 0;
        state.discovery_status = "Stopped".into();
    }

    pub fn publish_frame(
        &self,
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
        sequence: u64,
        timestamp_ms: u64,
    ) {
        if !self.shared.lock().running {
            return;
        }
        let mut state = self.shared.lock();
        state.raw_frame = Some(RawFrame {
            width,
            height,
            rgba,
            sequence,
            timestamp_ms,
        });
        drop(state);
        self.shared.media_cv.notify_all();
    }

    pub fn update_remote_state(&self, remote: RemoteState) {
        let mut state = self.shared.lock();
        if state.remote != remote {
            state.remote = remote;
            state.state_revision = state.state_revision.wrapping_add(1);
            let revision = state.state_revision;
            if let Ok(tx) = self.shared.state_tx.lock() {
                tx.send_replace(revision);
            }
        }
    }

    pub fn set_ndi_summary(&self, summary: NdiSummary) {
        self.shared.lock().ndi = summary;
    }

    pub fn poll_commands(&mut self) -> Vec<PendingCommand> {
        let mut commands = Vec::new();
        while let Ok(command) = self.command_rx.try_recv() {
            commands.push(command);
        }
        commands
    }

    pub fn generate_token(
        &mut self,
        role: ClientKind,
        label: &str,
        ttl_ms: u64,
    ) -> Result<String, String> {
        let token = {
            let mut state = self.shared.lock();
            let token = state
                .tokens
                .issue(role, label.trim().to_string(), ttl_ms.max(60_000))?;
            record_audit(
                &mut state,
                "local operator",
                Some(ClientKind::Operator),
                "credential.generate",
                "success",
                format!("Generated {} credential", role.label()),
            );
            token
        };
        self.persist_tokens()?;
        Ok(token)
    }

    /// Rotate a role: revoke existing credentials for that role and issue a
    /// new credential in one audited operation.
    pub fn rotate_token(
        &mut self,
        role: ClientKind,
        label: &str,
        ttl_ms: u64,
    ) -> Result<String, String> {
        let token = {
            let mut state = self.shared.lock();
            let token = state
                .tokens
                .rotate(role, label.trim().to_string(), ttl_ms.max(60_000))?;
            record_audit(
                &mut state,
                "local operator",
                Some(ClientKind::Operator),
                "credential.rotate",
                "success",
                format!("Rotated {} credential", role.label()),
            );
            token
        };
        self.persist_tokens()?;
        Ok(token)
    }

    pub fn revoke_token(&mut self, id: u64) -> bool {
        let revoked = {
            let mut state = self.shared.lock();
            let revoked = state.tokens.revoke(id);
            if revoked {
                record_audit(
                    &mut state,
                    "local operator",
                    Some(ClientKind::Operator),
                    "credential.revoke",
                    "success",
                    format!("Revoked credential id {id}"),
                );
            }
            revoked
        };
        if revoked {
            let _ = self.persist_tokens();
        }
        revoked
    }

    pub fn token_value(&self, id: u64) -> Option<String> {
        self.shared.lock().tokens.token_by_id(id)
    }

    pub fn disconnect_client(&mut self, id: u64) -> bool {
        let mut state = self.shared.lock();
        if let Some(entry) = state.clients.get_mut(&id) {
            entry.info.status = "disconnected".into();
            let remote = entry.info.remote_addr.clone();
            let kind = entry.info.kind;
            entry.cancel.notify_waiters();
            record_audit(
                &mut state,
                &remote,
                Some(kind),
                "client.disconnect",
                "success",
                format!("Disconnected client #{id}"),
            );
            true
        } else {
            false
        }
    }
}

impl Drop for NetworkServer {
    fn drop(&mut self) {
        self.stop();
    }
}

impl NetworkSnapshot {
    fn with_base(self, _base: String) -> Self {
        self
    }
}

fn snapshot_shared(shared: &Arc<Shared>) -> NetworkSnapshot {
    let state = shared.lock();
    let uptime_ms = if state.running && state.started_at_ms > 0 {
        now_ms().saturating_sub(state.started_at_ms)
    } else {
        0
    };
    let clients: Vec<ClientInfo> = state
        .clients
        .values()
        .map(|entry| entry.info.clone())
        .collect();
    NetworkSnapshot {
        running: state.running,
        protocol: PROTOCOL.into(),
        version: PROTOCOL_VERSION,
        bind_address: state.config.bind_address.clone(),
        port: state.config.port,
        listening_addr: state.listening_addr.clone(),
        uptime_ms,
        active_clients: clients.len(),
        total_connections: state.total_connections,
        total_bytes_sent: state.total_bytes_sent,
        total_frames_sent: state.total_frames_sent,
        total_frames_dropped: state.total_frames_dropped,
        encoded_frames: state.encoded_frames,
        encoded_bytes: state.encoded_bytes,
        errors: state.errors.iter().cloned().collect(),
        clients,
        tokens: state.tokens.info(),
        discovery_enabled: state.config.discovery_enabled,
        discovery_status: state.discovery_status.clone(),
        discovery_service: discovery::SERVICE_TYPE.into(),
        led_width: state.config.led_width,
        led_height: state.config.led_height,
        tls_terminated: state.config.tls_terminated,
        public_url: state.config.public_url.clone(),
        ndi: state.ndi.clone(),
        stage: state.remote.stage.clone(),
        audit: state.audit.iter().cloned().collect(),
    }
}

fn compute_base_url(config: &NetworkConfig, listening_addr: Option<&str>) -> String {
    if let Some(public_url) = &config.public_url {
        return public_url.trim_end_matches('/').to_string();
    }
    let port = config.port;
    let host = match config.bind_address.as_str() {
        "0.0.0.0" | "::" | "[::]" => discover_local_ipv4()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".into()),
        address => address.to_string(),
    };
    let _ = listening_addr;
    if host.contains(':') {
        format!("http://[{host}]:{port}")
    } else {
        format!("http://{host}:{port}")
    }
}

fn discover_local_ipv4() -> Option<std::net::Ipv4Addr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    match socket.local_addr().ok()? {
        SocketAddr::V4(addr) if !addr.ip().is_loopback() => Some(*addr.ip()),
        _ => None,
    }
}

async fn run_server(
    listener: TcpListener,
    config: NetworkConfig,
    shared: Arc<Shared>,
    command_tx: mpsc::Sender<PendingCommand>,
    shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let encoder_thread = thread::Builder::new()
        .name("broadcast-network-mjpeg-audience".into())
        .spawn({
            let shared = shared.clone();
            move || media_ffmpeg_worker(shared, false)
        })
        .ok();
    let encoder_led_thread = thread::Builder::new()
        .name("broadcast-network-mjpeg-led".into())
        .spawn({
            let shared = shared.clone();
            move || media_ffmpeg_worker(shared, true)
        })
        .ok();
    let mut shutdown_for_discovery = shutdown.clone();
    let discovery_task = if config.discovery_enabled {
        let port = config.port;
        let host_label = format!(
            "livepsalm-{}",
            std::env::var("HOSTNAME")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "host".into())
                .split('.')
                .next()
                .unwrap_or("host")
                .to_ascii_lowercase()
                .chars()
                .map(|ch| if ch.is_ascii_alphanumeric() || ch == '-' {
                    ch
                } else {
                    '-'
                })
                .collect::<String>()
        );
        let instance = format!("Live Psalm {host_label}._livepsalm._tcp.local");
        let host = format!("{host_label}.local");
        let status = Arc::new(Mutex::new("Starting discovery…".to_string()));
        let status_thread = status.clone();
        let shared_status = shared.clone();
        let discovery_shutdown = shutdown_for_discovery.clone();
        let task = tokio::spawn(async move {
            discovery::run_responder(port, instance, host, discovery_shutdown, status_thread).await;
        });
        let watcher = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(500));
            loop {
                tokio::select! {
                    _ = shutdown_for_discovery.changed() => {
                        if *shutdown_for_discovery.borrow() { break; }
                    }
                    _ = interval.tick() => {
                        let text = status.lock().map(|guard| guard.clone()).unwrap_or_default();
                        if let Ok(mut state) = shared_status.state.lock() {
                            state.discovery_status = text;
                        }
                    }
                }
            }
        });
        Some((task, watcher))
    } else {
        None
    };
    let mut shutdown_accept = shutdown.clone();
    loop {
        tokio::select! {
            changed = shutdown_accept.changed() => {
                if changed.is_err() || *shutdown_accept.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, addr)) => {
                        let shared = shared.clone();
                        let command_tx = command_tx.clone();
                        let shutdown = shutdown.clone();
                        {
                            let mut state = shared.lock();
                            state.total_connections = state.total_connections.saturating_add(1);
                        }
                        tokio::spawn(async move {
                            handle_connection(stream, addr, shared, command_tx, shutdown).await;
                        });
                    }
                    Err(error) => {
                        if let Ok(mut state) = shared.state.lock() {
                            state.record_error(format!("accept failed: {error}"));
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        }
    }
    shared.encoder_stop.store(true, Ordering::Release);
    shared.media_cv.notify_all();
    if let Some(thread) = encoder_thread {
        let _ = thread.join();
    }
    if let Some(thread) = encoder_led_thread {
        let _ = thread.join();
    }
    if let Some((task, watcher)) = discovery_task {
        task.abort();
        watcher.abort();
    }
    let mut state = shared.lock();
    state.running = false;
    state.listening_addr = None;
    for entry in state.clients.values() {
        entry.cancel.notify_waiters();
    }
    state.clients.clear();
    state.active_streams = 0;
    state.discovery_status = "Stopped".into();
}

#[allow(dead_code)]
fn encode_jpeg(width: u32, height: u32, rgba: &[u8], quality: u8) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return Err("invalid raw frame for JPEG encode".into());
    }
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for px in rgba.chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut output = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, quality);
    encoder
        .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|error| format!("JPEG encode failed: {error}"))?;
    Ok(output)
}

#[allow(dead_code)]
fn resize_letterbox(
    width: u32,
    height: u32,
    rgba: &[u8],
    target_width: u32,
    target_height: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let source = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| "invalid raw Programme frame".to_string())?;
    let scale = (target_width as f32 / width.max(1) as f32)
        .min(target_height as f32 / height.max(1) as f32)
        .max(0.0001);
    let new_w = ((width as f32 * scale).round() as u32).clamp(1, target_width);
    let new_h = ((height as f32 * scale).round() as u32).clamp(1, target_height);
    let resized =
        image::imageops::resize(&source, new_w, new_h, image::imageops::FilterType::Triangle);
    let mut canvas =
        image::RgbaImage::from_pixel(target_width, target_height, image::Rgba([0, 0, 0, 255]));
    let ox = (target_width.saturating_sub(new_w)) / 2;
    let oy = (target_height.saturating_sub(new_h)) / 2;
    image::imageops::replace(&mut canvas, &resized, ox as i64, oy as i64);
    Ok((target_width, target_height, canvas.into_raw()))
}

struct MjpegProcess {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    reader: Option<thread::JoinHandle<()>>,
    stop_reader: Arc<AtomicBool>,
    metadata: Arc<Mutex<VecDeque<(u64, u64)>>>,
    width: u32,
    height: u32,
}

impl MjpegProcess {
    fn stop(mut self) {
        self.stop_reader.store(true, Ordering::Release);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

fn spawn_mjpeg_process(
    shared: &Arc<Shared>,
    led: bool,
    width: u32,
    height: u32,
) -> Result<MjpegProcess, String> {
    let (led_w, led_h) = {
        let state = shared.lock();
        (state.config.led_width, state.config.led_height)
    };
    let mut command = std::process::Command::new("ffmpeg");
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-video_size",
        &format!("{width}x{height}"),
        "-framerate",
        "30",
        "-i",
        "pipe:0",
        "-an",
    ]);
    if led {
        command.args([
            "-vf",
            &format!(
                "scale={led_w}:{led_h}:force_original_aspect_ratio=decrease,pad={led_w}:{led_h}:(ow-iw)/2:(oh-ih)/2:color=black"
            ),
        ]);
    }
    command.args([
        "-c:v",
        "mjpeg",
        "-q:v",
        "5",
        "-pix_fmt",
        "yuvj420p",
        "-f",
        "image2pipe",
        "pipe:1",
    ]);
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start MJPEG encoder (ffmpeg): {error}"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "MJPEG encoder stdin unavailable".to_string())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "MJPEG encoder stdout unavailable".to_string())?;
    let metadata = Arc::new(Mutex::new(VecDeque::new()));
    let stop_reader = Arc::new(AtomicBool::new(false));
    let reader_shared = shared.clone();
    let reader_meta = metadata.clone();
    let reader_stop = stop_reader.clone();
    let reader = thread::Builder::new()
        .name(
            if led {
                "broadcast-mjpeg-led-reader"
            } else {
                "broadcast-mjpeg-audience-reader"
            }
            .into(),
        )
        .spawn(move || {
            use std::io::Read;
            let mut buffer: Vec<u8> = Vec::with_capacity(256 * 1024);
            let mut chunk = [0u8; 64 * 1024];
            while !reader_stop.load(Ordering::Acquire) {
                match stdout.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => {
                        buffer.extend_from_slice(&chunk[..read]);
                        loop {
                            let Some(start) = buffer.windows(2).position(|w| w == [0xff, 0xd8])
                            else {
                                if buffer.len() > 4 * 1024 * 1024 {
                                    buffer.clear();
                                }
                                break;
                            };
                            if start > 0 {
                                buffer.drain(..start);
                            }
                            let Some(end) = buffer.windows(2).position(|w| w == [0xff, 0xd9])
                            else {
                                break;
                            };
                            if end + 2 < 32 {
                                buffer.drain(..end + 2);
                                continue;
                            }
                            let jpeg = buffer[..end + 2].to_vec();
                            buffer.drain(..end + 2);
                            let (sequence, timestamp_ms) = reader_meta
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .pop_front()
                                .unwrap_or((0, 0));
                            let mut state = reader_shared.lock();
                            let entry = EncodedJpeg {
                                sequence,
                                timestamp_ms,
                                bytes: Arc::new(jpeg),
                            };
                            if led {
                                state.jpeg_led = Some(entry);
                            } else {
                                state.encoded_frames = state.encoded_frames.saturating_add(1);
                                state.encoded_bytes =
                                    state.encoded_bytes.saturating_add(entry.bytes.len() as u64);
                                state.encoded_sequence = sequence;
                                state.jpeg_audience = Some(entry);
                            }
                            drop(state);
                            reader_shared.media_notify.notify_waiters();
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })
        .map_err(|error| format!("Could not spawn MJPEG reader thread: {error}"))?;
    Ok(MjpegProcess {
        child,
        stdin,
        reader: Some(reader),
        stop_reader,
        metadata,
        width,
        height,
    })
}

fn media_ffmpeg_worker(shared: Arc<Shared>, led: bool) {
    use std::io::Write;
    let mut last_encoded_sequence = 0u64;
    let mut process: Option<MjpegProcess> = None;
    let mut last_error_log = Instant::now() - Duration::from_secs(10);
    while !shared.encoder_stop.load(Ordering::Acquire) {
        let frame = {
            let mut state = shared.lock();
            let due = state.active_streams > 0
                && state
                    .raw_frame
                    .as_ref()
                    .is_some_and(|frame| frame.sequence != last_encoded_sequence);
            if !due {
                let (guard, _) = shared
                    .media_cv
                    .wait_timeout(state, Duration::from_millis(50))
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state = guard;
            }
            if state.active_streams == 0 {
                if let Some(existing) = process.take() {
                    existing.stop();
                }
                drop(state);
                continue;
            }
            let Some(frame) = state.raw_frame.clone() else {
                drop(state);
                continue;
            };
            if frame.sequence == last_encoded_sequence {
                drop(state);
                continue;
            }
            frame
        };
        last_encoded_sequence = frame.sequence;
        if frame.width == 0
            || frame.height == 0
            || frame.rgba.len() != frame.width as usize * frame.height as usize * 4
        {
            continue;
        }
        let needs_restart = process
            .as_ref()
            .is_some_and(|proc| proc.width != frame.width || proc.height != frame.height);
        if needs_restart {
            if let Some(existing) = process.take() {
                existing.stop();
            }
        }
        if process.is_none() {
            match spawn_mjpeg_process(&shared, led, frame.width, frame.height) {
                Ok(spawned) => process = Some(spawned),
                Err(error) => {
                    if last_error_log.elapsed() > Duration::from_secs(2) {
                        last_error_log = Instant::now();
                        shared.lock().record_error(error);
                    }
                    thread::sleep(Duration::from_millis(100));
                    continue;
                }
            }
        }
        if let Some(proc) = process.as_mut() {
            proc.metadata
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push_back((frame.sequence, frame.timestamp_ms));
            if proc.stdin.write_all(&frame.rgba).is_err() || proc.stdin.flush().is_err() {
                proc.metadata
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .pop_back();
                if let Some(failed) = process.take() {
                    failed.stop();
                }
                if last_error_log.elapsed() > Duration::from_secs(2) {
                    last_error_log = Instant::now();
                    shared
                        .lock()
                        .record_error("MJPEG encoder restarted after pipe failure");
                }
                continue;
            }
        }
    }
    if let Some(process) = process.take() {
        process.stop();
    }
}

struct ParsedRequest {
    method: String,
    path: String,
    _query: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

async fn read_request(stream: &mut TcpStream) -> Result<ParsedRequest, (u16, &'static str)> {
    let mut buffer = Vec::with_capacity(4096);
    let mut temp = [0u8; 2048];
    let header_end = loop {
        if buffer.len() > 16 * 1024 {
            return Err((431, "Request headers too large"));
        }
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut temp))
            .await
            .map_err(|_| (408, "Request timed out"))?
            .map_err(|_| (400, "Connection read failed"))?;
        if read == 0 {
            return Err((400, "Empty request"));
        }
        buffer.extend_from_slice(&temp[..read]);
        if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break pos;
        }
    };
    let header_text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("/");
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target.to_string(), String::new()),
    };
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > 512 * 1024 {
        return Err((413, "Request body too large"));
    }
    let mut body = buffer[(header_end + 4).min(buffer.len())..].to_vec();
    while body.len() < content_length {
        let needed = content_length - body.len();
        let mut chunk = vec![0u8; needed.min(8192)];
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .map_err(|_| (408, "Request body timed out"))?
            .map_err(|_| (400, "Request body read failed"))?;
        if read == 0 {
            return Err((400, "Incomplete request body"));
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(content_length);
    Ok(ParsedRequest {
        method,
        path,
        _query: query,
        headers,
        body,
    })
}

async fn write_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in extra_headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.shutdown().await;
}

async fn write_json(stream: &mut TcpStream, status: u16, reason: &str, value: Value) {
    let body = value.to_string();
    write_response(
        stream,
        status,
        reason,
        "application/json; charset=utf-8",
        &[],
        body.as_bytes(),
    )
    .await;
}

fn extract_token(headers: &BTreeMap<String, String>) -> Option<String> {
    if let Some(value) = headers.get("x-lp-token") {
        if !value.trim().is_empty() {
            return Some(value.trim().to_string());
        }
    }
    if let Some(value) = headers.get("authorization") {
        let trimmed = value.trim();
        if trimmed.len() > 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
            let token = trimmed[7..].trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    None
}

fn authorize(
    shared: &Shared,
    headers: &BTreeMap<String, String>,
    required: TokenRequirement,
) -> Result<TokenInfo, (u16, &'static str)> {
    let token = extract_token(headers).ok_or((401, "Missing bearer token"))?;
    let mut state = shared.lock();
    let Some(info) = state.tokens.verify(&token) else {
        return Err((401, "Invalid or expired token"));
    };
    if !state.tokens.allows(&info, required) {
        return Err((403, "This token does not grant access to this endpoint"));
    }
    Ok(info)
}

fn check_rate_limit(shared: &Shared, remote: SocketAddr) -> bool {
    let mut state = shared.lock();
    state.rate_limiter.allow(&remote.ip().to_string())
}

async fn handle_connection(
    mut stream: TcpStream,
    remote: SocketAddr,
    shared: Arc<Shared>,
    command_tx: mpsc::Sender<PendingCommand>,
    shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let _ = stream.set_nodelay(true);
    let request = match read_request(&mut stream).await {
        Ok(request) => request,
        Err((status, message)) => {
            let reason = match status {
                408 => "Request Timeout",
                413 => "Payload Too Large",
                431 => "Request Header Fields Too Large",
                _ => "Bad Request",
            };
            write_json(
                &mut stream,
                status,
                reason,
                json!({ "ok": false, "error": message }),
            )
            .await;
            return;
        }
    };
    if request.method == "OPTIONS" {
        write_response(&mut stream, 204, "No Content", "text/plain", &[], b"").await;
        return;
    }
    let path = request.path.as_str();
    if path == "/api/v5/health" && request.method == "GET" {
        write_json(
            &mut stream,
            200,
            "OK",
            json!({
                "ok": true,
                "service": "livepsalm-network",
                "protocol": PROTOCOL,
                "version": PROTOCOL_VERSION
            }),
        )
        .await;
        return;
    }
    if path == "/" && request.method == "GET" {
        write_response(
            &mut stream,
            200,
            "OK",
            "text/html; charset=utf-8",
            &[],
            LANDING_HTML.as_bytes(),
        )
        .await;
        return;
    }
    if let Some(kind) = path.strip_prefix("/display/") {
        if request.method == "GET" {
            let kind = kind.trim_end_matches('/');
            let html = match kind {
                "audience" | "led" => audience_html(kind == "led"),
                "stage" => stage_html().to_string(),
                _ => "".to_string(),
            };
            if !html.is_empty() {
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "text/html; charset=utf-8",
                    &[("Referrer-Policy", "no-referrer")],
                    html.as_bytes(),
                )
                .await;
                return;
            }
        }
    }
    if path.starts_with("/api/") && !check_rate_limit(&shared, remote) {
        write_json(
            &mut stream,
            429,
            "Too Many Requests",
            json!({ "ok": false, "error": "Too many requests. Slow down and try again." }),
        )
        .await;
        return;
    }
    if path == "/api/v5/status" && request.method == "GET" {
        if let Err((status, message)) =
            authorize(&shared, &request.headers, TokenRequirement::Operator)
        {
            {
                let mut state = shared.lock();
                record_audit(
                    &mut state,
                    &remote.to_string(),
                    None,
                    "remote.status",
                    "denied",
                    message,
                );
            }
            let reason = if status == 401 {
                "Unauthorized"
            } else {
                "Forbidden"
            };
            write_json(
                &mut stream,
                status,
                reason,
                json!({ "ok": false, "error": message }),
            )
            .await;
            return;
        }
        let snapshot = shared.lock().remote.clone();
        let info = snapshot_shared(&shared);
        write_json(
            &mut stream,
            200,
            "OK",
            json!({ "ok": true, "protocol": PROTOCOL, "version": PROTOCOL_VERSION, "state": snapshot, "server": info }),
        )
        .await;
        return;
    }
    if path == "/api/v5/commands" && request.method == "POST" {
        let actor = match authorize(&shared, &request.headers, TokenRequirement::Operator) {
            Ok(actor) => actor,
            Err((status, message)) => {
                {
                    let mut state = shared.lock();
                    record_audit(
                        &mut state,
                        &remote.to_string(),
                        None,
                        "remote.command",
                        "denied",
                        message,
                    );
                }
                let reason = if status == 401 {
                    "Unauthorized"
                } else {
                    "Forbidden"
                };
                write_json(
                    &mut stream,
                    status,
                    reason,
                    json!({ "ok": false, "error": message }),
                )
                .await;
                return;
            }
        };
        let body: Value = match serde_json::from_slice(&request.body) {
            Ok(value) => value,
            Err(_) => {
                write_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    json!({ "ok": false, "error": "Invalid JSON body." }),
                )
                .await;
                return;
            }
        };
        let version = body
            .get("version")
            .and_then(Value::as_u64)
            .unwrap_or(PROTOCOL_VERSION as u64);
        let protocol_ok = body
            .get("protocol")
            .and_then(Value::as_str)
            .is_none_or(|value| value == PROTOCOL);
        if version != PROTOCOL_VERSION as u64 || !protocol_ok {
            write_json(
                &mut stream,
                400,
                "Bad Request",
                json!({ "ok": false, "error": "Unsupported remote control protocol version." }),
            )
            .await;
            return;
        }
        let command_name = body
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let command = match parse_command(&body) {
            Ok(command) => command,
            Err(error) => {
                {
                    let mut state = shared.lock();
                    record_audit(
                        &mut state,
                        &remote.to_string(),
                        Some(actor.role),
                        &format!("remote.command.{command_name}"),
                        "invalid",
                        error.clone(),
                    );
                }
                write_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    json!({ "ok": false, "error": error }),
                )
                .await;
                return;
            }
        };
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        if command_tx
            .send(PendingCommand {
                command,
                reply: reply_tx,
            })
            .is_err()
        {
            write_json(
                &mut stream,
                503,
                "Service Unavailable",
                json!({ "ok": false, "error": "Broadcast core is unavailable." }),
            )
            .await;
            return;
        }
        match tokio::time::timeout(Duration::from_secs(5), reply_rx).await {
            Ok(Ok(Ok(result))) => {
                {
                    let mut state = shared.lock();
                    record_audit(
                        &mut state,
                        &remote.to_string(),
                        Some(actor.role),
                        &format!("remote.command.{command_name}"),
                        "success",
                        "Command applied by core",
                    );
                }
                write_json(&mut stream, 200, "OK", json!({ "ok": true, "protocol": PROTOCOL, "version": PROTOCOL_VERSION, "result": result })).await;
            }
            Ok(Ok(Err(error))) => {
                {
                    let mut state = shared.lock();
                    record_audit(
                        &mut state,
                        &remote.to_string(),
                        Some(actor.role),
                        &format!("remote.command.{command_name}"),
                        "conflict",
                        error.clone(),
                    );
                }
                write_json(
                    &mut stream,
                    409,
                    "Conflict",
                    json!({ "ok": false, "error": error }),
                )
                .await;
            }
            _ => {
                {
                    let mut state = shared.lock();
                    record_audit(
                        &mut state,
                        &remote.to_string(),
                        Some(actor.role),
                        &format!("remote.command.{command_name}"),
                        "timeout",
                        "Broadcast core did not answer",
                    );
                }
                write_json(
                    &mut stream,
                    504,
                    "Gateway Timeout",
                    json!({ "ok": false, "error": "Broadcast core did not answer." }),
                )
                .await;
            }
        }
        return;
    }
    if let Some(rest) = path.strip_prefix("/api/v5/displays/") {
        let mut parts = rest.split('/');
        let kind_id = parts.next().unwrap_or("");
        let action = parts.next().unwrap_or("");
        let Some(kind) = ClientKind::parse_id(kind_id).filter(|kind| kind.is_display()) else {
            write_json(
                &mut stream,
                404,
                "Not Found",
                json!({ "ok": false, "error": "Unknown display type." }),
            )
            .await;
            return;
        };
        if action == "snapshot.jpg" && request.method == "GET" {
            if let Err((status, message)) =
                authorize(&shared, &request.headers, TokenRequirement::Display(kind))
            {
                let reason = if status == 401 {
                    "Unauthorized"
                } else {
                    "Forbidden"
                };
                write_json(
                    &mut stream,
                    status,
                    reason,
                    json!({ "ok": false, "error": message }),
                )
                .await;
                return;
            }
            let jpeg = {
                let state = shared.lock();
                if kind == ClientKind::Led {
                    state
                        .jpeg_led
                        .clone()
                        .or_else(|| state.jpeg_audience.clone())
                } else {
                    state.jpeg_audience.clone()
                }
            };
            let Some(jpeg) = jpeg else {
                write_json(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    json!({ "ok": false, "error": "No Programme frame available yet." }),
                )
                .await;
                return;
            };
            let seq = jpeg.sequence.to_string();
            let timestamp = jpeg.timestamp_ms.to_string();
            write_response(
                &mut stream,
                200,
                "OK",
                "image/jpeg",
                &[
                    ("Cache-Control", "no-store"),
                    ("X-Frame-Sequence", &seq),
                    ("X-Frame-Timestamp-Ms", &timestamp),
                ],
                &jpeg.bytes,
            )
            .await;
            return;
        }
        if action == "stream" && request.method == "GET" {
            if let Err((status, message)) =
                authorize(&shared, &request.headers, TokenRequirement::Display(kind))
            {
                let reason = if status == 401 {
                    "Unauthorized"
                } else {
                    "Forbidden"
                };
                write_json(
                    &mut stream,
                    status,
                    reason,
                    json!({ "ok": false, "error": message }),
                )
                .await;
                return;
            }
            serve_mjpeg(stream, remote, kind, shared, shutdown).await;
            return;
        }
        if action == "events" && request.method == "GET" {
            if let Err((status, message)) =
                authorize(&shared, &request.headers, TokenRequirement::Display(kind))
            {
                let reason = if status == 401 {
                    "Unauthorized"
                } else {
                    "Forbidden"
                };
                write_json(
                    &mut stream,
                    status,
                    reason,
                    json!({ "ok": false, "error": message }),
                )
                .await;
                return;
            }
            serve_sse(stream, remote, kind, shared, shutdown).await;
            return;
        }
    }
    write_json(
        &mut stream,
        404,
        "Not Found",
        json!({ "ok": false, "error": "Not found." }),
    )
    .await;
}

fn parse_command(body: &Value) -> Result<NetworkCommand, String> {
    let name = body.get("command").and_then(Value::as_str).unwrap_or("");
    Ok(match name {
        "take_live" => NetworkCommand::TakeLive,
        "select_preview" => NetworkCommand::SelectPreview(
            body.get("scene_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| "select_preview requires scene_id.".to_string())?,
        ),
        "start_streaming" => NetworkCommand::StartStreaming,
        "stop_streaming" => NetworkCommand::StopStreaming,
        "start_recording" => NetworkCommand::StartRecording,
        "stop_recording" => NetworkCommand::StopRecording,
        "stage_message" => NetworkCommand::StageMessage {
            message: body
                .get("message")
                .and_then(Value::as_str)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            flash: body.get("flash").and_then(Value::as_bool).unwrap_or(false),
        },
        "speaker_notes" => NetworkCommand::SpeakerNotes(
            body.get("notes")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ),
        "countdown" => NetworkCommand::Countdown {
            remaining: body.get("remaining").and_then(Value::as_i64).unwrap_or(0),
            running: body
                .get("running")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            target: body
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("both")
                .to_string(),
            title: body
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("SERVICE STARTING IN")
                .to_string(),
        },
        "refresh_devices" => NetworkCommand::RefreshDevices,
        other => return Err(format!("Unknown command '{other}'.")),
    })
}

fn register_client(
    shared: &Shared,
    kind: ClientKind,
    remote: SocketAddr,
    path: &str,
    transport: &str,
) -> Option<(u64, Arc<tokio::sync::Notify>)> {
    let mut state = shared.lock();
    if state.clients.len() >= state.config.max_clients {
        state.record_error(format!("Connection limit reached; rejected {remote}"));
        return None;
    }
    let id = state.next_client_id;
    state.next_client_id = state.next_client_id.wrapping_add(1).max(1);
    let cancel = Arc::new(tokio::sync::Notify::new());
    let now = now_ms();
    record_audit(
        &mut state,
        &remote.to_string(),
        Some(kind),
        "client.connect",
        "allowed",
        format!("{transport} {path}"),
    );
    state.clients.insert(
        id,
        ClientEntry {
            info: ClientInfo {
                id,
                kind,
                client_type: kind.label().into(),
                remote_addr: remote.to_string(),
                path: path.to_string(),
                transport: transport.to_string(),
                status: "connected".into(),
                connected_at_ms: now,
                last_activity_ms: now,
                ..ClientInfo::default()
            },
            cancel: cancel.clone(),
        },
    );
    Some((id, cancel))
}

async fn serve_mjpeg(
    mut stream: TcpStream,
    remote: SocketAddr,
    kind: ClientKind,
    shared: Arc<Shared>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let path = format!("/api/v5/displays/{}/stream", kind.id());
    let Some((client_id, cancel)) = register_client(&shared, kind, remote, &path, "MJPEG") else {
        let body = json!({ "ok": false, "error": "Server client limit reached." }).to_string();
        write_response(
            &mut stream,
            503,
            "Service Unavailable",
            "application/json",
            &[],
            body.as_bytes(),
        )
        .await;
        return;
    };
    {
        let mut state = shared.lock();
        state.active_streams = state.active_streams.saturating_add(1);
        shared.media_cv.notify_all();
    }
    let headers = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: multipart/x-mixed-replace; boundary=lpframe\r\n",
        "Cache-Control: no-cache, no-transform\r\n",
        "Pragma: no-cache\r\n",
        "X-Accel-Buffering: no\r\n",
        "Connection: close\r\n\r\n"
    );
    if stream.write_all(headers.as_bytes()).await.is_err() {
        finish_client(&shared, client_id, true);
        return;
    }
    let mut sent_sequence = 0u64;
    let mut last_send = Instant::now();
    let mut sent_count = 0u64;
    loop {
        if *shutdown.borrow() {
            break;
        }
        let candidate = {
            let state = shared.lock();
            if kind == ClientKind::Led {
                state
                    .jpeg_led
                    .clone()
                    .or_else(|| state.jpeg_audience.clone())
            } else {
                state.jpeg_audience.clone()
            }
        };
        let should_send = candidate
            .as_ref()
            .is_some_and(|jpeg| jpeg.sequence != sent_sequence);
        if should_send {
            let jpeg = candidate.unwrap();
            let dropped = jpeg
                .sequence
                .saturating_sub(sent_sequence.saturating_add(1));
            let part_head = format!(
                "--lpframe\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nX-Frame-Sequence: {}\r\nX-Frame-Timestamp-Ms: {}\r\n\r\n",
                jpeg.bytes.len(),
                jpeg.sequence,
                jpeg.timestamp_ms
            );
            let write_result = tokio::time::timeout(Duration::from_secs(2), async {
                stream.write_all(part_head.as_bytes()).await?;
                stream.write_all(&jpeg.bytes).await?;
                stream.write_all(b"\r\n").await
            })
            .await;
            match write_result {
                Ok(Ok(())) => {
                    let now = Instant::now();
                    let elapsed = now.duration_since(last_send).as_secs_f32();
                    let instant_fps = if elapsed > 0.0 { 1.0 / elapsed } else { 0.0 };
                    last_send = now;
                    sent_count += 1;
                    sent_sequence = jpeg.sequence;
                    let now_wall = now_ms();
                    let latency = now_wall.saturating_sub(jpeg.timestamp_ms) as f32;
                    let mut state = shared.lock();
                    state.total_frames_sent = state.total_frames_sent.saturating_add(1);
                    state.total_bytes_sent = state
                        .total_bytes_sent
                        .saturating_add(jpeg.bytes.len() as u64);
                    if let Some(entry) = state.clients.get_mut(&client_id) {
                        entry.info.status = "streaming".into();
                        entry.info.frames_sent = sent_count;
                        entry.info.frames_dropped =
                            entry.info.frames_dropped.saturating_add(dropped);
                        entry.info.bytes_sent = entry
                            .info
                            .bytes_sent
                            .saturating_add(jpeg.bytes.len() as u64);
                        entry.info.last_activity_ms = now_wall;
                        entry.info.delivery_latency_ms = latency;
                        entry.info.frame_rate = entry.info.frame_rate * 0.8 + instant_fps * 0.2;
                        entry.info.queue_pressure = 0.0;
                    }
                    state.total_frames_dropped = state.total_frames_dropped.saturating_add(dropped);
                }
                _ => {
                    let mut state = shared.lock();
                    state.total_frames_dropped = state.total_frames_dropped.saturating_add(1);
                    state.record_error(format!(
                        "Slow display client {client_id} disconnected after write timeout"
                    ));
                    break;
                }
            }
        } else {
            let wait =
                tokio::time::timeout(Duration::from_millis(33), shared.media_notify.notified());
            tokio::select! {
                _ = wait => {}
                _ = cancel.notified() => break,
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
            }
        }
        if let Ok(state) = shared.state.lock() {
            if state
                .clients
                .get(&client_id)
                .is_none_or(|entry| entry.info.status == "disconnected")
            {
                break;
            }
        }
    }
    finish_client(&shared, client_id, true);
    let _ = stream.shutdown().await;
}

fn finish_client(shared: &Shared, client_id: u64, was_stream: bool) {
    let mut state = shared.lock();
    state.clients.remove(&client_id);
    if was_stream {
        state.active_streams = state.active_streams.saturating_sub(1);
        shared.media_cv.notify_all();
    }
}

async fn serve_sse(
    mut stream: TcpStream,
    remote: SocketAddr,
    kind: ClientKind,
    shared: Arc<Shared>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let path = format!("/api/v5/displays/{}/events", kind.id());
    let Some((client_id, cancel)) = register_client(&shared, kind, remote, &path, "SSE") else {
        let body = json!({ "ok": false, "error": "Server client limit reached." }).to_string();
        write_response(
            &mut stream,
            503,
            "Service Unavailable",
            "application/json",
            &[],
            body.as_bytes(),
        )
        .await;
        return;
    };
    let headers = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: text/event-stream\r\n",
        "Cache-Control: no-cache, no-transform\r\n",
        "X-Accel-Buffering: no\r\n",
        "Connection: keep-alive\r\n\r\n"
    );
    if stream.write_all(headers.as_bytes()).await.is_err() {
        finish_client(&shared, client_id, false);
        return;
    }
    let mut state_rx = {
        let guard = shared
            .state_tx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.subscribe()
    };
    let mut last_revision = u64::MAX;
    let mut last_keepalive = Instant::now();
    loop {
        if *shutdown.borrow() {
            break;
        }
        let current_revision = shared.lock().state_revision;
        if current_revision != last_revision {
            last_revision = current_revision;
            let payload = {
                let state = shared.lock();
                json!({
                    "type": "state",
                    "protocol": PROTOCOL,
                    "version": PROTOCOL_VERSION,
                    "revision": state.state_revision,
                    "display": kind.id(),
                    "state": state.remote,
                    "serverTimeMs": now_ms()
                })
            };
            let event = format!("event: state\ndata: {payload}\n\n");
            match tokio::time::timeout(Duration::from_secs(5), stream.write_all(event.as_bytes()))
                .await
            {
                Ok(Ok(())) => {
                    if let Ok(mut state) = shared.state.lock() {
                        if let Some(entry) = state.clients.get_mut(&client_id) {
                            entry.info.status = "streaming".into();
                            entry.info.frames_sent = entry.info.frames_sent.saturating_add(1);
                            entry.info.bytes_sent =
                                entry.info.bytes_sent.saturating_add(event.len() as u64);
                            entry.info.last_activity_ms = now_ms();
                            entry.info.delivery_latency_ms = 0.0;
                            entry.info.frame_rate = 1.0;
                            entry.info.queue_pressure = 0.0;
                        }
                        state.total_bytes_sent =
                            state.total_bytes_sent.saturating_add(event.len() as u64);
                    }
                }
                _ => {
                    shared.lock().record_error(format!(
                        "Slow SSE client {client_id} disconnected after write timeout"
                    ));
                    break;
                }
            }
        }
        if last_keepalive.elapsed() >= Duration::from_secs(15) {
            if tokio::time::timeout(Duration::from_secs(2), stream.write_all(b": keepalive\n\n"))
                .await
                .is_err()
            {
                break;
            }
            last_keepalive = Instant::now();
        }
        tokio::select! {
            changed = state_rx.changed() => {
                if changed.is_err() {
                    // Sender still lives in Shared; reset subscription if needed.
                    state_rx = shared.state_tx.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).subscribe();
                }
            }
            _ = cancel.notified() => break,
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() { break; }
            }
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
        if let Ok(state) = shared.state.lock() {
            if state
                .clients
                .get(&client_id)
                .is_none_or(|entry| entry.info.status == "disconnected")
            {
                break;
            }
        }
    }
    finish_client(&shared, client_id, false);
    let _ = stream.shutdown().await;
}

const LANDING_HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Live Psalm Network</title><style>body{background:#0e0e10;color:#e4e4e8;font-family:system-ui,sans-serif;margin:0;padding:32px;line-height:1.5}a{color:#8ab4f8}.card{max-width:560px;margin:0 auto;background:#151517;border:1px solid #28282b;border-radius:8px;padding:24px}</style></head><body><div class="card"><h1>Live Psalm Network</h1><p>Authenticated display outputs: <a href="/display/audience">Audience</a>, <a href="/display/stage">Stage</a>, <a href="/display/led">LED</a>.</p><p>Append <code>#token=&lt;display-token&gt;</code> to the display link. Tokens are sent only in the <code>Authorization</code> header by the display client. Remote operator commands use the versioned <code>/api/v5/commands</code> endpoint with an operator bearer token.</p></div></body></html>"#;

fn audience_html(is_led: bool) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Live Psalm {}</title><style>html,body{{margin:0;height:100%;background:#000;overflow:hidden}}img{{width:100vw;height:100vh;object-fit:contain;display:block}}#status{{position:fixed;left:12px;top:10px;color:#fff;background:#000a;font:12px system-ui;padding:4px 8px;border-radius:4px;z-index:2}}#msg{{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;color:#bbb;font:16px system-ui;text-align:center;padding:24px;z-index:3}}</style></head><body><div id="status">Connecting…</div><div id="msg">Open this link with #token=&lt;{} display token&gt;</div><img id="frame" alt=""><script>
const kind='{}'; const img=document.getElementById('frame'); const statusEl=document.getElementById('status'); const msg=document.getElementById('msg');
const hash=new URLSearchParams(location.hash.slice(1)); const token=hash.get('token')||'';
if(!token){{ statusEl.textContent='Missing token'; }} else {{
 msg.style.display='none'; let delay=500;
 async function connect(){{
  try {{
   statusEl.textContent='Connecting…';
   const res=await fetch(`/api/v5/displays/${{kind}}/stream`,{{headers:{{'Authorization':'Bearer '+token}},cache:'no-store'}});
   if(!res.ok) throw new Error('HTTP '+res.status); delay=500; statusEl.textContent='Live';
   const reader=res.body.getReader(); let buffer=new Uint8Array(0);
   while(true){{
    const {{value,done}}=await reader.read(); if(done) break;
    const merged=new Uint8Array(buffer.length+value.length); merged.set(buffer); merged.set(value,buffer.length); buffer=merged;
    while(true){{
     const headerEnd=findHeaderEnd(buffer); if(headerEnd<0) break;
     const head=new TextDecoder().decode(buffer.slice(0,headerEnd));
     const m=head.match(/content-length:\s*(\d+)/i); if(!m){{buffer=buffer.slice(headerEnd+4);continue;}}
     const len=parseInt(m[1],10); const partStart=headerEnd+4;
     if(buffer.length<partStart+len+2) break;
     const bytes=buffer.slice(partStart,partStart+len);
     const url=URL.createObjectURL(new Blob([bytes],{{type:'image/jpeg'}}));
     const old=img.dataset.url; img.onload=()=>{{ if(old) URL.revokeObjectURL(old); }}; img.src=url; img.dataset.url=url;
     buffer=buffer.slice(partStart+len+2);
    }}
   }}
  }} catch(e) {{ statusEl.textContent='Reconnecting…'; }}
  setTimeout(connect,delay); delay=Math.min(5000,delay*2);
 }}
 function findHeaderEnd(buf){{ for(let i=0;i+3<buf.length;i++){{ if(buf[i]===13&&buf[i+1]===10&&buf[i+2]===13&&buf[i+3]===10) return i; }} return -1; }}
 document.body.addEventListener('click',()=>{{ if(!document.fullscreenElement) document.documentElement.requestFullscreen?.().catch(()=>{{}}); }});
 connect();
}}
</script></body></html>"#,
        if is_led {
            "LED Display"
        } else {
            "Audience Display"
        },
        if is_led { "led" } else { "audience" },
        if is_led { "led" } else { "audience" },
    )
}

fn stage_html() -> &'static str {
    r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Live Psalm Stage Display</title><style>
*{box-sizing:border-box}html,body{margin:0;height:100%;background:#08080a;color:#fff;font-family:system-ui,sans-serif;overflow:hidden}
body{display:flex;flex-direction:column}.header{display:flex;justify-content:space-between;align-items:baseline;padding:2vh 2vw;border-bottom:1px solid #ffffff1a;flex:none}
.label{font-size:1.5vh;font-weight:600;letter-spacing:.08em;text-transform:uppercase;color:#ffffff59}.reference{font-size:3.4vh;font-weight:600;margin-left:1.2vw}.meta{font-size:2vh;color:#ffffff66}.clock{font-family:ui-monospace,monospace;font-size:4.2vh}
.cue{display:none;padding:1.2vh 2vw;border-bottom:1px solid #d5343459;background:#d534341a;font-size:3vh;gap:1.2vw}.cue.on{display:flex}.cue.flash{background:#d53434;border-color:#d53434}.cue .tag{color:#d53434;font-weight:700;letter-spacing:.08em;text-transform:uppercase}.cue.flash .tag{color:#fff}
.main{flex:1;min-height:0;display:flex;align-items:center;justify-content:center;padding:2vh 3vw;overflow:hidden}.current{font-size:7vh;font-weight:650;line-height:1.2;text-align:center;white-space:pre-line;max-width:100%}
.panels{display:grid;grid-template-columns:1fr 1fr;border-top:1px solid #ffffff1a;flex:none;height:30vh}.panel{padding:1.6vh 2vw;border-right:1px solid #ffffff1a;min-height:0;display:flex;flex-direction:column;gap:1vh}.panel:last-child{border-right:0}.panel-title{display:flex;align-items:baseline;justify-content:space-between;gap:1vw;font-size:1.5vh;font-weight:600;letter-spacing:.08em;text-transform:uppercase;color:#ffffff59}.panel-meta{font-size:1.6vh;font-weight:400;letter-spacing:0;text-transform:none;color:#ffffff73;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.panel-text{font-size:2.8vh;line-height:1.35;white-space:pre-line;overflow:auto;color:#ffffffbf}
</style></head><body>
<header class="header"><div style="display:flex;align-items:baseline;min-width:0"><span class="label">Stage</span><span id="reference" class="reference">Nothing live</span><span id="subtitle" class="meta" style="margin-left:1vw"></span></div><div style="display:flex;align-items:baseline;gap:.8vw"><span id="timer-label" class="label">Time</span><span id="clock" class="clock">--:--:--</span></div></header>
<div id="cue" class="cue"><span class="tag">Cue</span><span id="cue-text"></span></div>
<main class="main"><div id="current" class="current">The screen is clear</div></main>
<div class="panels"><section class="panel"><div class="panel-title"><span>Next</span><span id="next-reference" class="panel-meta"></span></div><div id="next" class="panel-text">End of this item</div></section><section class="panel"><div class="panel-title"><span>Notes</span><span id="notes-meta" class="panel-meta"></span></div><div id="notes" class="panel-text">No notes yet</div></section></div>
<script>
const token=new URLSearchParams(location.hash.slice(1)).get('token')||''; let state=null; let delay=500; let countdown=0; let countdownRunning=false;
const $=id=>document.getElementById(id);
function tickClock(){$('clock').textContent=new Date().toLocaleTimeString([],{hour:'2-digit',minute:'2-digit',second:'2-digit'});}
function formatCountdown(secs){const neg=secs<0; const s=Math.abs(secs); const m=Math.floor(s/60); const r=s%60; return (neg?'+':'')+String(m).padStart(2,'0')+':'+String(r).padStart(2,'0');}
function render(){ if(!state) return; const st=state.stage||{}; $('reference').textContent=st.currentReference||st.currentSceneName||state.programmeSceneName||'Nothing live'; $('current').textContent=st.currentText||state.programmeText||'The screen is clear'; $('next').textContent=st.nextText||'End of this item'; $('next-reference').textContent=st.nextReference||st.nextSceneName||''; $('notes').textContent=st.notes||st.currentNotes||'No notes yet'; $('notes-meta').textContent=st.currentSection||''; const cue=$('cue'); if(st.stageMessage){cue.classList.add('on'); cue.classList.toggle('flash',!!st.stageMessageFlash); $('cue-text').textContent=st.stageMessage;}else cue.classList.remove('on'); countdown=st.countdownRemaining||0; countdownRunning=!!st.countdownRunning; $('subtitle').textContent=st.currentTranslation||st.currentSubtitle||(st.programmeSource?st.programmeSource:'')||''; updateTimer(); }
function updateTimer(){ if(countdownRunning||countdown!==0){$('timer-label').textContent=countdown<0?'Overtime':'Time left'; $('clock').textContent=formatCountdown(countdown);} else tickClock(); }
async function connect(){ if(!token){{$('current').textContent='Open with #token=<stage display token>'; return;}} try{ const res=await fetch('/api/v5/displays/stage/events',{{headers:{{'Authorization':'Bearer '+token}},cache:'no-store'}}); if(!res.ok) throw new Error('HTTP '+res.status); delay=500; const reader=res.body.getReader(); const dec=new TextDecoder(); let buf=''; while(true){{ const {{value,done}}=await reader.read(); if(done) break; buf+=dec.decode(value,{{stream:true}}); let idx; while((idx=buf.indexOf('\n\n'))>=0){{ const block=buf.slice(0,idx); buf=buf.slice(idx+2); const data=block.split('\n').filter(l=>l.startsWith('data:')).map(l=>l.slice(5).trim()).join(''); if(data){{ try{{ const event=JSON.parse(data); if(event.state){{ state=event.state; render(); }} }}catch(e){{}} }} }} }} }}catch(e){{}} setTimeout(connect,delay); delay=Math.min(5000,delay*2); }}
document.body.addEventListener('click',()=>{{ if(!document.fullscreenElement) document.documentElement.requestFullscreen?.().catch(()=>{{}}); }});
setInterval(()=>{{ tickClock(); }},1000); setInterval(()=>{{ if(countdownRunning){{ countdown-=1; updateTimer(); }} }},1000); connect();
</script></body></html>"#
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_normalizes_and_base_url_prefers_public_url() {
        let mut config = NetworkConfig {
            led_width: 1001,
            led_height: 10,
            max_clients: 0,
            public_url: Some(" https://broadcast.example.com/ ".into()),
            ..NetworkConfig::default()
        };
        config.normalized();
        assert_eq!(config.led_width, 1000);
        assert_eq!(config.led_height, 64);
        assert_eq!(config.max_clients, 1);
        assert_eq!(
            compute_base_url(&config, None),
            "https://broadcast.example.com"
        );
    }

    #[test]
    fn letterbox_resize_preserves_aspect_and_dimensions() {
        let rgba = vec![255u8; 4 * 4 * 4];
        let (w, h, out) = resize_letterbox(4, 4, &rgba, 8, 4).unwrap();
        assert_eq!((w, h), (8, 4));
        assert_eq!(out.len(), 8 * 4 * 4);
        // Black pillar bars on left/right of the centered 4x4 image.
        assert_eq!(&out[0..4], &[0, 0, 0, 255]);
        assert_eq!(
            &out[(2 * 8 + 2) * 4..(2 * 8 + 2) * 4 + 4],
            &[255, 255, 255, 255]
        );
    }

    #[test]
    fn authorizes_roles_and_rejects_missing_or_wrong_tokens() {
        let server = NetworkServer::new();
        let headers = BTreeMap::new();
        assert!(matches!(
            authorize(
                &server.shared,
                &headers,
                TokenRequirement::Display(ClientKind::Audience)
            ),
            Err((401, _))
        ));
        let links = server.links().unwrap();
        let token = links.audience.split("token=").nth(1).unwrap();
        let mut headers = BTreeMap::new();
        headers.insert("authorization".into(), format!("Bearer {token}"));
        let info = authorize(
            &server.shared,
            &headers,
            TokenRequirement::Display(ClientKind::Audience),
        )
        .unwrap();
        assert_eq!(info.role, ClientKind::Audience);
        assert!(matches!(
            authorize(
                &server.shared,
                &headers,
                TokenRequirement::Display(ClientKind::Stage)
            ),
            Err((403, _))
        ));
        assert!(matches!(
            authorize(&server.shared, &headers, TokenRequirement::Operator),
            Err((403, _))
        ));
    }
}
