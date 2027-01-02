//! Phase 5 network distribution subsystem: authenticated HTTP/MJPEG/SSE display
//! server, remote operator command protocol, mDNS discovery and client
//! management. It distributes the authoritative Programme output and never
//! renders its own Programme scene.

pub mod auth;
pub mod discovery;
pub mod server;

pub use auth::{ClientKind, TokenInfo};
pub use server::{
    ClientInfo, NetworkAuditEntry, NetworkCommand, NetworkConfig, NetworkLinks, NetworkServer,
    NetworkSnapshot, PendingCommand, RemoteState, StageState,
};

pub const PROTOCOL: &str = "livepsalm.network.v5";
pub const PROTOCOL_VERSION: u32 = 5;

/// Summary of an operator-visible NDI runtime/source state. Populated from the
/// media engine's real catalog (`None` runtime means no SDK was found).
#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NdiSummary {
    pub runtime: Option<String>,
    pub error: Option<String>,
    pub sources: Vec<crate::media::video::NdiSourceInfo>,
    #[serde(default)]
    pub config: crate::media::NdiReceiveConfig,
}
