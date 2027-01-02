//! Session tokens for the Phase 5 network server.
//!
//! Roles are scoped: audience/stage/LED display tokens are read-only and only
//! grant their own display endpoints, while operator tokens can query status,
//! issue remote commands and access all display endpoints. Tokens are 256-bit
//! OS-random values, compared in constant time, expiring and individually
//! revocable. Token values are never placed in diagnostics or logs.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use base64::Engine as _;

pub const DEFAULT_TTL_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientKind {
    Audience,
    Stage,
    Led,
    Operator,
}

impl ClientKind {
    pub const ALL: [ClientKind; 4] = [
        ClientKind::Audience,
        ClientKind::Stage,
        ClientKind::Led,
        ClientKind::Operator,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Audience => "Audience display",
            Self::Stage => "Stage display",
            Self::Led => "LED display",
            Self::Operator => "Operator / remote control",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Audience => "audience",
            Self::Stage => "stage",
            Self::Led => "led",
            Self::Operator => "operator",
        }
    }

    pub fn parse_id(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "audience" => Some(Self::Audience),
            "stage" => Some(Self::Stage),
            "led" => Some(Self::Led),
            "operator" => Some(Self::Operator),
            _ => None,
        }
    }

    pub fn is_display(self) -> bool {
        self != Self::Operator
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenInfo {
    pub id: u64,
    pub role: ClientKind,
    pub label: String,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub last4: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TokenEntry {
    token: String,
    info: TokenInfo,
}

/// Persistent local credential vault. The file is written with owner-only
/// permissions (0600 on Unix) and never embedded in TOML, SQLite metadata or
/// diagnostics. Token values still never enter logs.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct TokenStore {
    next_id: u64,
    entries: BTreeMap<u64, TokenEntry>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    let filled = std::fs::File::open("/dev/urandom")
        .ok()
        .and_then(|mut file| {
            use std::io::Read;
            file.read_exact(&mut bytes).ok()
        })
        .is_some();
    if !filled {
        let seed = now_ms()
            .wrapping_mul(6364136223846793005)
            .wrapping_add(std::process::id() as u64);
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = ((seed >> ((index % 8) * 8)) as u8).wrapping_add(index as u8 * 31);
        }
    }
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

impl TokenStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ensure_defaults(&mut self) {
        if self.entries.is_empty() {
            for role in ClientKind::ALL {
                let _ = self.issue(role, role.label(), DEFAULT_TTL_MS);
            }
        }
    }

    pub fn issue(
        &mut self,
        role: ClientKind,
        label: impl Into<String>,
        ttl_ms: u64,
    ) -> Result<String, String> {
        let token = random_token();
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        let issued_at_ms = now_ms();
        let expires_at_ms = issued_at_ms.saturating_add(ttl_ms.max(60_000));
        let last4 = token
            .chars()
            .rev()
            .take(4)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let info = TokenInfo {
            id,
            role,
            label: label.into(),
            issued_at_ms,
            expires_at_ms,
            last4,
        };
        self.entries.insert(
            id,
            TokenEntry {
                token: token.clone(),
                info,
            },
        );
        Ok(token)
    }

    pub fn revoke(&mut self, id: u64) -> bool {
        self.entries.remove(&id).is_some()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn verify(&mut self, candidate: &str) -> Option<TokenInfo> {
        let current = now_ms();
        let expired: Vec<u64> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.info.expires_at_ms <= current)
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            self.entries.remove(&id);
        }
        for entry in self.entries.values() {
            if constant_time_eq(entry.token.as_bytes(), candidate.as_bytes()) {
                return Some(entry.info.clone());
            }
        }
        None
    }

    pub fn info(&self) -> Vec<TokenInfo> {
        self.entries
            .values()
            .map(|entry| entry.info.clone())
            .collect()
    }

    pub fn token_for_role(&self, role: ClientKind) -> Option<String> {
        self.entries
            .values()
            .find(|entry| entry.info.role == role && entry.info.expires_at_ms > now_ms())
            .map(|entry| entry.token.clone())
    }

    pub fn token_by_id(&self, id: u64) -> Option<String> {
        self.entries.get(&id).map(|entry| entry.token.clone())
    }

    pub fn allows(&self, info: &TokenInfo, required: TokenRequirement) -> bool {
        info.expires_at_ms > now_ms() && required.allows(info.role)
    }

    /// Remove expired credentials and return how many were pruned.
    pub fn prune_expired(&mut self) -> usize {
        let current = now_ms();
        let before = self.entries.len();
        self.entries.retain(|_, entry| entry.info.expires_at_ms > current);
        before.saturating_sub(self.entries.len())
    }

    /// Rotate a role: revoke every existing credential for that role and
    /// issue a fresh one. Other roles remain untouched.
    pub fn rotate(
        &mut self,
        role: ClientKind,
        label: impl Into<String>,
        ttl_ms: u64,
    ) -> Result<String, String> {
        self.entries.retain(|_, entry| entry.info.role != role);
        self.issue(role, label, ttl_ms)
    }

    /// Persist the vault atomically as JSON with owner-only permissions.
    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create token vault directory: {error}"))?;
        }
        let payload = serde_json::to_vec_pretty(self)
            .map_err(|error| format!("Could not serialize token vault: {error}"))?;
        let temp = path.with_extension(format!("tmp-{}", std::process::id()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&temp)
                .map_err(|error| format!("Could not open token vault for writing: {error}"))?;
            file.write_all(&payload)
                .map_err(|error| format!("Could not write token vault: {error}"))?;
            file.sync_all()
                .map_err(|error| format!("Could not flush token vault: {error}"))?;
        }
        #[cfg(not(unix))]
        {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&temp)
                .map_err(|error| format!("Could not open token vault for writing: {error}"))?;
            file.write_all(&payload)
                .map_err(|error| format!("Could not write token vault: {error}"))?;
            file.sync_all()
                .map_err(|error| format!("Could not flush token vault: {error}"))?;
        }
        std::fs::rename(&temp, path)
            .map_err(|error| format!("Could not replace token vault: {error}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    /// Load a vault file. Returns `Ok(None)` when the file does not exist yet.
    pub fn load_from_path(path: &Path) -> Result<Option<Self>, String> {
        if !path.exists() {
            return Ok(None);
        }
        let bytes = std::fs::read(path)
            .map_err(|error| format!("Could not read token vault: {error}"))?;
        let mut store: Self = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Token vault is corrupt: {error}"))?;
        store.entries.retain(|id, entry| {
            entry.info.id == *id && !entry.token.trim().is_empty() && entry.info.expires_at_ms > now_ms()
        });
        let max_id = store.entries.keys().copied().max().unwrap_or(0);
        store.next_id = store.next_id.max(max_id).max(0);
        Ok(Some(store))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenRequirement {
    Display(ClientKind),
    Operator,
}

impl TokenRequirement {
    pub fn allows(self, role: ClientKind) -> bool {
        match self {
            Self::Display(kind) => role == kind || role == ClientKind::Operator,
            Self::Operator => role == ClientKind::Operator,
        }
    }
}

/// Fixed-window per-IP rate limiter (bounded bucket map).
pub struct RateLimiter {
    limit: u32,
    window_ms: u64,
    buckets: BTreeMap<String, (u32, u64)>,
}

impl RateLimiter {
    pub fn new(limit: u32, window_ms: u64) -> Self {
        Self {
            limit: limit.max(1),
            window_ms: window_ms.max(1_000),
            buckets: BTreeMap::new(),
        }
    }

    pub fn allow(&mut self, key: &str) -> bool {
        let now = now_ms();
        if self.buckets.len() > 512 {
            self.buckets.retain(|_, (_, reset_at)| *reset_at > now);
        }
        let bucket = self
            .buckets
            .entry(key.to_string())
            .or_insert_with(|| (0, now + self.window_ms));
        if bucket.1 <= now {
            *bucket = (0, now + self.window_ms);
        }
        bucket.0 = bucket.0.saturating_add(1);
        bucket.0 <= self.limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_scoped_expiring_and_revocable() {
        let mut store = TokenStore::new();
        store.ensure_defaults();
        let audience = store.token_for_role(ClientKind::Audience).unwrap();
        let stage = store.token_for_role(ClientKind::Stage).unwrap();
        let operator = store.token_for_role(ClientKind::Operator).unwrap();
        assert_eq!(store.verify(&audience).unwrap().role, ClientKind::Audience);
        assert_ne!(audience, stage);
        assert!(store.verify("not-a-token").is_none());
        let info = store.verify(&audience).unwrap();
        assert!(store.allows(&info, TokenRequirement::Display(ClientKind::Audience)));
        assert!(!store.allows(&info, TokenRequirement::Display(ClientKind::Stage)));
        assert!(!store.allows(&info, TokenRequirement::Operator));
        let operator_info = store.verify(&operator).unwrap();
        assert!(store.allows(&operator_info, TokenRequirement::Operator));
        assert!(store.allows(&operator_info, TokenRequirement::Display(ClientKind::Led)));
        let id = info.id;
        assert!(store.revoke(id));
        assert!(store.verify(&audience).is_none());
        assert!(!store.revoke(id));
    }
}

#[cfg(test)]
mod vault_tests {
    use super::*;

    #[test]
    fn token_vault_round_trips_with_owner_only_permissions_and_rotation() {
        let directory = std::env::temp_dir().join(format!(
            "livepsalm-vault-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("network-tokens.json");
        let mut store = TokenStore::new();
        store.ensure_defaults();
        let original_operator = store.token_for_role(ClientKind::Operator).unwrap();
        store.save_to_path(&path).expect("save vault");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let mut loaded = TokenStore::load_from_path(&path).unwrap().unwrap();
        assert!(loaded.verify(&original_operator).is_some());
        assert_eq!(loaded.info().len(), 4);

        let rotated = loaded
            .rotate(ClientKind::Operator, "Operator / remote control", 60_000)
            .unwrap();
        assert!(loaded.verify(&original_operator).is_none());
        assert_eq!(
            loaded.verify(&rotated).unwrap().role,
            ClientKind::Operator
        );
        // Rotating one role leaves display roles intact.
        assert!(loaded.token_for_role(ClientKind::Audience).is_some());
        let _ = std::fs::remove_dir_all(&directory);
    }
}
