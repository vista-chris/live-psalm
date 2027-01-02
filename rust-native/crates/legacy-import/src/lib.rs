//! Safe, read-only legacy Electron data importer.
//!
//! Source data is never modified or deleted. The importer discovers Chromium
//! Local Storage LevelDB files, exported JSON local-storage maps, media/font
//! vault manifests or files, `.worshipflow` service packages and native
//! `live-psalm-project` files, converts supported items into native content or
//! metadata, and records every outcome in a resumable SQLite import journal.
//! Unsupported/corrupt entries are reported without stopping the rest.

mod convert;
mod leveldb;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use storage::{
    LegacyImportItem, LegacyImportOutcome, LegacyImportRunStatus, Storage, StoredDocument,
};

use crate::convert::{
    ConvertedContent, convert_native_project, convert_presentation_document,
    convert_saved_data, convert_service_package,
};

/// Version of the importer conversion/journal format.
pub const IMPORTER_VERSION: u32 = 1;

/// Options controlling a legacy import run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyImportOptions {
    /// Inspect and report without writing content, metadata, files or journal.
    #[serde(default)]
    pub dry_run: bool,
    /// Destination directory for copied media files. Defaults to
    /// `<database directory>/media/legacy`.
    #[serde(default)]
    pub media_dir: Option<PathBuf>,
    /// Destination directory for copied custom font files. Defaults to
    /// `<database directory>/fonts/legacy`.
    #[serde(default)]
    pub fonts_dir: Option<PathBuf>,
}

impl Default for LegacyImportOptions {
    fn default() -> Self {
        Self {
            dry_run: false,
            media_dir: None,
            fonts_dir: None,
        }
    }
}

/// Stable outcome stored in reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportOutcome {
    Imported,
    Updated,
    Skipped,
    Unsupported,
    Corrupt,
}

impl ImportOutcome {
    fn to_storage(self) -> LegacyImportOutcome {
        match self {
            Self::Imported => LegacyImportOutcome::Imported,
            Self::Updated => LegacyImportOutcome::Updated,
            Self::Skipped => LegacyImportOutcome::Skipped,
            Self::Unsupported => LegacyImportOutcome::Unsupported,
            Self::Corrupt => LegacyImportOutcome::Corrupt,
        }
    }

    fn from_storage(outcome: LegacyImportOutcome) -> Self {
        match outcome {
            LegacyImportOutcome::Imported => Self::Imported,
            LegacyImportOutcome::Updated => Self::Updated,
            LegacyImportOutcome::Skipped => Self::Skipped,
            LegacyImportOutcome::Unsupported => Self::Unsupported,
            LegacyImportOutcome::Corrupt => Self::Corrupt,
        }
    }
}

/// Final status of a run or dry-run report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyImportStatus {
    DryRun,
    Completed,
    CompletedWithWarnings,
    Failed,
}

/// One item report row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyImportItemReport {
    pub item_key: String,
    pub kind: String,
    pub source_path: String,
    pub content_hash: String,
    pub outcome: ImportOutcome,
    #[serde(default)]
    pub target_kind: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Aggregate counts for quick display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LegacyImportCounts {
    pub imported: usize,
    pub updated: usize,
    pub skipped: usize,
    pub unsupported: usize,
    pub corrupt: usize,
    pub total: usize,
}

/// Non-secret configuration hints extracted from legacy settings for later UI
/// or bootstrap application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LegacyConfigHints {
    #[serde(default)]
    pub ui_theme: Option<String>,
    #[serde(default)]
    pub network_server_port: Option<u16>,
    #[serde(default)]
    pub default_transition: Option<String>,
    #[serde(default)]
    pub transition_duration_ms: Option<u16>,
    #[serde(default)]
    pub church_name: Option<String>,
}

/// Complete import/dry-run report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyImportReport {
    pub importer_version: u32,
    pub source_root: String,
    pub source_fingerprint: String,
    pub dry_run: bool,
    pub run_id: Option<i64>,
    pub resumed: bool,
    pub status: LegacyImportStatus,
    pub counts: LegacyImportCounts,
    pub items: Vec<LegacyImportItemReport>,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub config_hints: LegacyConfigHints,
}

/// Apply non-secret legacy setting hints to the native configuration.
///
/// Returns the list of human-readable changes. On validation failure the
/// original configuration is left untouched.
pub fn apply_config_hints(
    hints: &LegacyConfigHints,
    config: &mut app_config::AppConfig,
) -> Result<Vec<String>, app_config::ConfigError> {
    let mut next = config.clone();
    let mut changed = Vec::new();
    if let Some(theme) = hints.ui_theme.as_deref() {
        let mapped = match theme.to_ascii_lowercase().as_str() {
            "dark" => Some(app_config::ThemePreference::Dark),
            "light" => Some(app_config::ThemePreference::Light),
            _ => None,
        };
        if let Some(mapped) = mapped
            && next.appearance.theme != mapped
        {
            next.appearance.theme = mapped;
            changed.push(format!("appearance.theme = {}", mapped.as_str()));
        }
    }
    if let Some(port) = hints.network_server_port
        && port > 0
        && next.network.port != port
    {
        next.network.port = port;
        changed.push(format!("network.port = {port}"));
    }
    if let Some(transition) = hints.default_transition.as_deref() {
        let normalized = match transition.to_ascii_lowercase().as_str() {
            "cut" | "fade" | "dissolve" | "slide" | "slide_left" | "slide_right"
            | "slide_up" | "slide_down" | "zoom" => transition.to_ascii_lowercase(),
            _ => String::new(),
        };
        if !normalized.is_empty() && next.scene.default_transition != normalized {
            next.scene.default_transition = normalized.clone();
            changed.push(format!("scene.default_transition = {normalized}"));
        }
    }
    if let Some(duration) = hints.transition_duration_ms
        && duration <= 10_000
        && next.scene.default_transition_ms != duration
    {
        next.scene.default_transition_ms = duration;
        changed.push(format!("scene.default_transition_ms = {duration}"));
    }
    next.validate()?;
    *config = next;
    Ok(changed)
}

/// Importer failure (only before item processing; item errors are reported).
#[derive(Debug, thiserror::Error)]
pub enum LegacyImportError {
    #[error("legacy import source {0} does not exist or is not a directory")]
    InvalidSource(String),
    #[error("could not inspect legacy source: {0}")]
    Io(String),
    #[error("storage error: {0}")]
    Storage(#[from] storage::StorageError),
}

#[derive(Clone)]
enum FilePayload {
    Source(PathBuf),
    Bytes(Vec<u8>),
}

struct PlannedCopy {
    item_key: String,
    kind: String,
    source_path: String,
    content_hash: String,
    target_kind: String,
    target_id: String,
    target_path: PathBuf,
    payload: FilePayload,
}

struct PlannedMetadata {
    item_key: String,
    source_path: String,
    content_hash: String,
    key: String,
    value: String,
}

struct PlannedProblem {
    item_key: String,
    kind: String,
    source_path: String,
    content_hash: String,
    outcome: ImportOutcome,
    message: String,
}

struct PlannedContent {
    item_key: String,
    source_path: String,
    content_hash: String,
    kind: String,
    id: String,
    data: String,
    target_kind: String,
}

#[derive(Default)]
struct Planner {
    root: PathBuf,
    files_by_rel: HashMap<String, SourceFile>,
    converted: ConvertedContent,
    content: BTreeMap<(String, String), PlannedContent>,
    metadata: BTreeMap<String, PlannedMetadata>,
    copies: Vec<PlannedCopy>,
    problems: Vec<PlannedProblem>,
    media_map: HashMap<String, String>,
    media_index: Vec<serde_json::Value>,
    font_index: Vec<serde_json::Value>,
    media_dir: PathBuf,
    fonts_dir: PathBuf,
    seen_problem_keys: HashSet<String>,
}

#[derive(Clone)]
struct SourceFile {
    rel: String,
    abs: PathBuf,
    size: u64,
    hash: String,
}

fn hash_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn discover_files(root: &Path, warnings: &mut Vec<String>) -> Result<Vec<SourceFile>, LegacyImportError> {
    let mut files = Vec::new();
    fn visit(
        root: &Path,
        directory: &Path,
        files: &mut Vec<SourceFile>,
        warnings: &mut Vec<String>,
    ) -> Result<(), LegacyImportError> {
        let mut entries = fs::read_dir(directory)
            .map_err(|error| LegacyImportError::Io(format!("{}: {error}", directory.display())))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| LegacyImportError::Io(error.to_string()))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)
                .map_err(|error| LegacyImportError::Io(format!("{}: {error}", path.display())))?;
            if metadata.file_type().is_symlink() {
                if let Ok(relative) = path.strip_prefix(root) {
                    warnings.push(format!(
                        "Skipped symbolic link {} during read-only legacy discovery.",
                        relative.display()
                    ));
                }
                continue;
            }
            if metadata.is_dir() {
                visit(root, &path, files, warnings)?;
            } else if metadata.is_file() {
                let rel = path
                    .strip_prefix(root)
                    .map_err(|_| LegacyImportError::Io("path escaped source root".to_owned()))?
                    .to_string_lossy()
                    .replace('\\', "/");
                let hash = hash_file(&path).map_err(LegacyImportError::Io)?;
                files.push(SourceFile {
                    rel,
                    abs: path,
                    size: metadata.len(),
                    hash,
                });
            }
        }
        Ok(())
    }
    visit(root, root, &mut files, warnings)?;
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(files)
}

fn source_fingerprint(files: &[SourceFile]) -> String {
    let mut digest = Sha256::new();
    digest.update(IMPORTER_VERSION.to_le_bytes());
    digest.update(b"\0");
    for file in files {
        digest.update(file.rel.as_bytes());
        digest.update(b"\0");
        digest.update(file.size.to_le_bytes());
        digest.update(b"\0");
        digest.update(file.hash.as_bytes());
        digest.update(b"\0");
    }
    digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn safe_join(root: &Path, relative: &str) -> Option<PathBuf> {
    let relative = relative.replace('\\', "/");
    let mut path = root.to_path_buf();
    for component in Path::new(&relative).components() {
        match component {
            std::path::Component::Normal(part) => path.push(part),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    path.exists().then_some(path)
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(['.', '_', '-']);
    if trimmed.is_empty() {
        "asset".to_owned()
    } else {
        trimmed.chars().take(120).collect()
    }
}

fn target_file_path(directory: &Path, hash: &str, name: &str) -> PathBuf {
    let prefix = &hash[..hash.len().min(12)];
    directory.join(format!("legacy-{prefix}-{}", sanitize_filename(name)))
}

fn decode_data_url(data_url: &str) -> Result<Vec<u8>, String> {
    let Some((metadata, data)) = data_url.split_once(',') else {
        return Err("data URL has no comma separator".to_owned());
    };
    if !metadata.starts_with("data:") {
        return Err("not a data URL".to_owned());
    }
    if metadata.contains(";base64") {
        base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|error| format!("invalid base64 data URL: {error}"))
    } else {
        Ok(data.as_bytes().to_vec())
    }
}

fn decode_utf16le(bytes: &[u8]) -> Option<String> {
    let bytes = if bytes.starts_with(&[0xff, 0xfe]) {
        &bytes[2..]
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        return None;
    } else {
        bytes
    };
    if bytes.len() < 2 || bytes.len() % 2 != 0 {
        return None;
    }
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        units.push(u16::from_le_bytes([pair[0], pair[1]]));
    }
    String::from_utf16(&units).ok()
}

fn decode_string_candidates(bytes: &[u8]) -> Vec<String> {
    let mut candidates = Vec::new();
    if bytes.is_empty() {
        candidates.push(String::new());
        return candidates;
    }
    if let Some(text) = decode_utf16le(bytes) {
        candidates.push(text);
    }
    if matches!(bytes[0], 0 | 1) && bytes.len() > 1 {
        if bytes[0] == 0
            && let Some(text) = decode_utf16le(&bytes[1..])
        {
            candidates.push(text);
        }
        if let Ok(text) = String::from_utf8(bytes[1..].to_vec()) {
            candidates.push(text);
        }
    }
    if let Ok(text) = String::from_utf8(bytes.to_vec()) {
        candidates.push(text);
    }
    candidates.push(String::from_utf8_lossy(bytes).into_owned());
    candidates
}

fn looks_like_json_or_value(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.starts_with(['{', '[', '"'])
        || matches!(trimmed, "true" | "false" | "null")
        || trimmed.starts_with(|ch: char| ch == '-' || ch.is_ascii_digit())
}

fn decode_local_storage_pair(key_bytes: &[u8], value_bytes: &[u8]) -> Option<(String, String)> {
    let key_candidates = decode_string_candidates(key_bytes);
    let key_text = key_candidates
        .iter()
        .find_map(|candidate| {
            let index = candidate.find("live_psalms_")?;
            Some(candidate[index..].to_owned())
        })
        .or_else(|| {
            let joined: String = key_bytes
                .iter()
                .filter_map(|byte| (*byte != 0).then_some(char::from(*byte)))
                .collect();
            let index = joined.find("live_psalms_")?;
            Some(joined[index..].to_owned())
        })?;
    let trimmed_key: String = key_text
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
        .collect();
    let value_candidates = decode_string_candidates(value_bytes);
    let value = value_candidates
        .iter()
        .find(|candidate| looks_like_json_or_value(candidate))
        .cloned()
        .unwrap_or_else(|| value_candidates.first().cloned().unwrap_or_default());
    Some((trimmed_key, value))
}

fn load_local_storage(
    root: &Path,
    files: &[SourceFile],
    warnings: &mut Vec<String>,
) -> BTreeMap<String, (String, String)> {
    let mut values = BTreeMap::new();

    // Exported JSON maps / direct key files.
    for candidate in ["localStorage.json", "local-storage/localStorage.json", "local-storage.json"] {
        if let Some(path) = safe_join(root, candidate)
            && let Ok(text) = fs::read_to_string(&path)
        {
            match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(serde_json::Value::Object(map)) => {
                    for (key, value) in map {
                        let text = match value {
                            serde_json::Value::String(text) => text,
                            other => other.to_string(),
                        };
                        values.insert(key, (text, candidate.to_owned()));
                    }
                }
                Ok(_) => warnings.push(format!(
                    "{candidate} is not a JSON object of localStorage key/value pairs."
                )),
                Err(error) => warnings.push(format!("{candidate} could not be parsed: {error}")),
            }
        }
    }
    for file in files {
        let lower = file.rel.to_ascii_lowercase();
        let direct_key = if let Some(name) = lower.strip_prefix("local-storage/") {
            name.strip_suffix(".json").map(ToOwned::to_owned)
        } else if !file.rel.contains('/') && lower.starts_with("live_psalms_") && lower.ends_with(".json") {
            lower.strip_suffix(".json").map(ToOwned::to_owned)
        } else {
            None
        };
        let Some(key) = direct_key else {
            continue;
        };
        if !key.starts_with("live_psalms_") {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&file.abs) {
            match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(serde_json::Value::String(inner)) => {
                    values.insert(key, (inner, file.rel.clone()));
                }
                Ok(other) => {
                    values.insert(key, (other.to_string(), file.rel.clone()));
                }
                Err(error) => warnings.push(format!("{} could not be parsed: {error}", file.rel)),
            }
        }
    }

    // Direct Chromium/Electron Local Storage LevelDB logs/tables.
    for file in files {
        let lower = file.rel.to_ascii_lowercase();
        if !lower.starts_with("local storage/leveldb/")
            && !lower.starts_with("localstorage/leveldb/")
        {
            continue;
        }
        if !(lower.ends_with(".log") || lower.ends_with(".ldb") || lower.ends_with(".sst")) {
            continue;
        }
        match leveldb::read_leveldb_file(&file.abs) {
            Ok(entries) => {
                for entry in entries {
                    if let Some((key, value)) =
                        decode_local_storage_pair(&entry.key, &entry.value)
                    {
                        values.entry(key).or_insert((value, file.rel.clone()));
                    }
                }
            }
            Err(error) => warnings.push(format!(
                "Local Storage LevelDB file {} could not be read: {error}",
                file.rel
            )),
        }
    }
    values
}

fn sanitize_secrets(value: &serde_json::Value, redacted: &mut usize) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut output = serde_json::Map::new();
            for (key, item) in map {
                let lower = key.to_ascii_lowercase();
                if lower.contains("streamkey")
                    || lower.contains("stream_key")
                    || lower.contains("password")
                    || lower.contains("secret")
                    || lower == "token"
                    || lower.contains("apikey")
                    || lower.contains("api_key")
                {
                    *redacted += 1;
                    output.insert(key.clone(), serde_json::Value::String("[redacted]".to_owned()));
                } else {
                    output.insert(key.clone(), sanitize_secrets(item, redacted));
                }
            }
            serde_json::Value::Object(output)
        }
        serde_json::Value::Array(items) => serde_json::Value::Array(
            items
                .iter()
                .map(|item| sanitize_secrets(item, redacted))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn rewrite_converted_media(
    converted: &mut ConvertedContent,
    map: &HashMap<String, String>,
) {
    if map.is_empty() {
        return;
    }
    let rewrite_background = |background: &mut content::Background| {
        if let content::Background::Image { source, .. } = background
            && let Some(replacement) = map.get(source.as_str())
        {
            *source = replacement.clone();
        }
    };
    for theme in &mut converted.themes {
        rewrite_background(&mut theme.background);
    }
    for presentation in &mut converted.presentations {
        for slide in &mut presentation.slides {
            rewrite_background(&mut slide.background);
            for element in &mut slide.elements {
                match &mut element.kind {
                    content::ElementKind::Image(image) => {
                        if let Some(replacement) = map.get(image.source.as_str()) {
                            image.source = replacement.clone();
                        }
                    }
                    content::ElementKind::Video(video) => {
                        if let Some(replacement) = map.get(video.source.as_str()) {
                            video.source = replacement.clone();
                        }
                        if let Some(poster) = &video.poster
                            && let Some(replacement) = map.get(poster.as_str())
                        {
                            video.poster = Some(replacement.clone());
                        }
                    }
                    content::ElementKind::Text(_) | content::ElementKind::Shape(_) => {}
                }
            }
        }
    }
}

impl Planner {
    fn new(
        root: PathBuf,
        files: &[SourceFile],
        storage: &Storage,
        options: &LegacyImportOptions,
    ) -> Self {
        let data_dir = storage
            .path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let media_dir = options
            .media_dir
            .clone()
            .unwrap_or_else(|| data_dir.join("media").join("legacy"));
        let fonts_dir = options
            .fonts_dir
            .clone()
            .unwrap_or_else(|| data_dir.join("fonts").join("legacy"));
        let files_by_rel = files
            .iter()
            .map(|file| (file.rel.clone(), clone_file(file)))
            .collect();
        Self {
            root,
            files_by_rel,
            media_dir,
            fonts_dir,
            ..Self::default()
        }
    }

    fn problem(
        &mut self,
        item_key: impl Into<String>,
        kind: &str,
        source_path: impl Into<String>,
        content_hash: impl Into<String>,
        outcome: ImportOutcome,
        message: impl Into<String>,
    ) {
        let item_key = item_key.into();
        if !self.seen_problem_keys.insert(item_key.clone()) {
            return;
        }
        self.problems.push(PlannedProblem {
            item_key,
            kind: kind.to_owned(),
            source_path: source_path.into(),
            content_hash: content_hash.into(),
            outcome,
            message: message.into(),
        });
    }

    fn add_content(
        &mut self,
        kind: &str,
        id: &str,
        serialized: Result<String, serde_json::Error>,
        source_path: &str,
    ) {
        match serialized {
            Ok(data) => {
                let key = (kind.to_owned(), id.to_owned());
                let content_hash = hash_bytes(data.as_bytes());
                let item_key = format!("content:{kind}:{id}");
                if let Some(existing) = self.content.get(&key) {
                    if existing.data != data {
                        self.converted.warnings.push(format!(
                            "Conflicting legacy representation for {kind} {id}; kept the first imported copy from {}.",
                            existing.source_path
                        ));
                    }
                    return;
                }
                self.content.insert(
                    key,
                    PlannedContent {
                        item_key,
                        source_path: source_path.to_owned(),
                        content_hash,
                        kind: kind.to_owned(),
                        id: id.to_owned(),
                        data,
                        target_kind: kind.to_owned(),
                    },
                );
            }
            Err(error) => self.problem(
                format!("content:{kind}:{id}"),
                kind,
                source_path,
                "serialize-error",
                ImportOutcome::Corrupt,
                format!("Could not serialize converted {kind} {id}: {error}"),
            ),
        }
    }

    fn add_metadata(
        &mut self,
        key: &str,
        value: String,
        source_path: &str,
        item_key_suffix: Option<&str>,
    ) {
        let content_hash = hash_bytes(value.as_bytes());
        let item_key = format!(
            "metadata:{key}{}",
            item_key_suffix
                .map(|suffix| format!(":{suffix}"))
                .unwrap_or_default()
        );
        self.metadata.insert(
            key.to_owned(),
            PlannedMetadata {
                item_key,
                source_path: source_path.to_owned(),
                content_hash,
                key: key.to_owned(),
                value,
            },
        );
    }

    fn plan_media_bytes(
        &mut self,
        item_key: String,
        source_path: &str,
        source_hash: Option<String>,
        old_id: Option<String>,
        old_url: Option<String>,
        name: &str,
        kind: &str,
        category: &str,
        bytes: Vec<u8>,
    ) {
        let hash = hash_bytes(&bytes);
        if let Some(existing) = self
            .copies
            .iter()
            .find(|copy| copy.kind == "media" && copy.content_hash == hash)
        {
            let target_string = existing.target_id.clone();
            if let Some(id) = &old_id {
                self.media_map.insert(id.clone(), target_string.clone());
            }
            if let Some(url) = &old_url {
                self.media_map.insert(url.clone(), target_string.clone());
            }
            let base = name.rsplit('/').next().unwrap_or(name);
            self.media_map.insert(base.to_owned(), target_string.clone());
            self.media_index.push(serde_json::json!({
                "legacy_id": old_id,
                "legacy_url": old_url,
                "name": name,
                "kind": kind,
                "category": category,
                "native_path": target_string,
                "hash": hash,
            }));
            return;
        }
        let target = target_file_path(&self.media_dir, &hash, name);
        let target_string = target.to_string_lossy().to_string();
        if let Some(id) = &old_id {
            self.media_map.insert(id.clone(), target_string.clone());
        }
        if let Some(url) = &old_url {
            self.media_map.insert(url.clone(), target_string.clone());
        }
        let base = name.rsplit('/').next().unwrap_or(name);
        self.media_map
            .insert(base.to_owned(), target_string.clone());
        self.media_index.push(serde_json::json!({
            "legacy_id": old_id,
            "legacy_url": old_url,
            "name": name,
            "kind": kind,
            "category": category,
            "native_path": target_string,
            "hash": hash,
        }));
        self.copies.push(PlannedCopy {
            item_key,
            kind: "media".to_owned(),
            source_path: source_path.to_owned(),
            content_hash: source_hash.unwrap_or_else(|| hash.clone()),
            target_kind: "media".to_owned(),
            target_id: target_string,
            target_path: target,
            payload: FilePayload::Bytes(bytes),
        });
    }

    fn plan_media_path(
        &mut self,
        item_key: String,
        source_rel: &str,
        old_id: Option<String>,
        old_url: Option<String>,
        name: &str,
        kind: &str,
        category: &str,
    ) {
        let Some(source) = self.files_by_rel.get(source_rel).cloned() else {
            self.problem(
                item_key,
                "media",
                source_rel,
                "missing",
                ImportOutcome::Corrupt,
                format!("Media file {source_rel} was not found."),
            );
            return;
        };
        if let Some(existing) = self
            .copies
            .iter()
            .find(|copy| copy.kind == "media" && copy.content_hash == source.hash)
        {
            let target_string = existing.target_id.clone();
            if let Some(id) = &old_id {
                self.media_map.insert(id.clone(), target_string.clone());
            }
            if let Some(url) = &old_url {
                self.media_map.insert(url.clone(), target_string.clone());
            }
            self.media_index.push(serde_json::json!({
                "legacy_id": old_id,
                "legacy_url": old_url,
                "name": name,
                "kind": kind,
                "category": category,
                "native_path": target_string,
                "hash": source.hash,
            }));
            return;
        }
        let target = target_file_path(&self.media_dir, &source.hash, name);
        let target_string = target.to_string_lossy().to_string();
        if let Some(id) = &old_id {
            self.media_map.insert(id.clone(), target_string.clone());
        }
        if let Some(url) = &old_url {
            self.media_map.insert(url.clone(), target_string.clone());
        }
        self.media_index.push(serde_json::json!({
            "legacy_id": old_id,
            "legacy_url": old_url,
            "name": name,
            "kind": kind,
            "category": category,
            "native_path": target_string,
            "hash": source.hash,
        }));
        self.copies.push(PlannedCopy {
            item_key,
            kind: "media".to_owned(),
            source_path: source_rel.to_owned(),
            content_hash: source.hash,
            target_kind: "media".to_owned(),
            target_id: target_string,
            target_path: target,
            payload: FilePayload::Source(source.abs),
        });
    }

    fn plan_font_bytes(
        &mut self,
        item_key: String,
        source_path: &str,
        old_id: Option<String>,
        family: &str,
        file_name: &str,
        bytes: Vec<u8>,
    ) {
        let hash = hash_bytes(&bytes);
        if let Some(existing) = self
            .copies
            .iter()
            .find(|copy| copy.kind == "font" && copy.content_hash == hash)
        {
            let target_string = existing.target_id.clone();
            self.font_index.push(serde_json::json!({
                "legacy_id": old_id,
                "family": family,
                "file_name": file_name,
                "native_path": target_string,
                "hash": hash,
            }));
            return;
        }
        let target = target_file_path(&self.fonts_dir, &hash, file_name);
        let target_string = target.to_string_lossy().to_string();
        self.font_index.push(serde_json::json!({
            "legacy_id": old_id,
            "family": family,
            "file_name": file_name,
            "native_path": target_string,
            "hash": hash,
        }));
        self.copies.push(PlannedCopy {
            item_key,
            kind: "font".to_owned(),
            source_path: source_path.to_owned(),
            content_hash: hash,
            target_kind: "font".to_owned(),
            target_id: target_string,
            target_path: target,
            payload: FilePayload::Bytes(bytes),
        });
    }

    fn plan_font_path(
        &mut self,
        item_key: String,
        source_rel: &str,
        old_id: Option<String>,
        family: &str,
        file_name: &str,
    ) {
        let Some(source) = self.files_by_rel.get(source_rel).cloned() else {
            self.problem(
                item_key,
                "font",
                source_rel,
                "missing",
                ImportOutcome::Corrupt,
                format!("Font file {source_rel} was not found."),
            );
            return;
        };
        if let Some(existing) = self
            .copies
            .iter()
            .find(|copy| copy.kind == "font" && copy.content_hash == source.hash)
        {
            let target_string = existing.target_id.clone();
            self.font_index.push(serde_json::json!({
                "legacy_id": old_id,
                "family": family,
                "file_name": file_name,
                "native_path": target_string,
                "hash": source.hash,
            }));
            return;
        }
        let target = target_file_path(&self.fonts_dir, &source.hash, file_name);
        let target_string = target.to_string_lossy().to_string();
        self.font_index.push(serde_json::json!({
            "legacy_id": old_id,
            "family": family,
            "file_name": file_name,
            "native_path": target_string,
            "hash": source.hash,
        }));
        self.copies.push(PlannedCopy {
            item_key,
            kind: "font".to_owned(),
            source_path: source_rel.to_owned(),
            content_hash: source.hash,
            target_kind: "font".to_owned(),
            target_id: target_string,
            target_path: target,
            payload: FilePayload::Source(source.abs),
        });
    }
}

fn clone_file(file: &SourceFile) -> SourceFile {
    SourceFile {
        rel: file.rel.clone(),
        abs: file.abs.clone(),
        size: file.size,
        hash: file.hash.clone(),
    }
}

fn plan_media_from_saved_data(
    planner: &mut Planner,
    value: &serde_json::Value,
    source_path: &str,
) {
    let Some(items) = value.get("media").and_then(serde_json::Value::as_array) else {
        return;
    };
    for item in items {
        let old_id = item
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        let name = item
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Legacy media")
            .to_owned();
        let kind = item
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("image")
            .to_owned();
        let category = item
            .get("category")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Images")
            .to_owned();
        let url = item
            .get("url")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        let item_key = format!(
            "media:{}",
            old_id.clone().unwrap_or_else(|| format!("{source_path}-{name}"))
        );
        if let Some(url_value) = &url {
            if url_value.starts_with("data:") {
                match decode_data_url(url_value) {
                    Ok(bytes) => {
                        let file_name = if Path::new(&name).extension().is_some() {
                            name.clone()
                        } else {
                            format!("{name}.bin")
                        };
                        planner.plan_media_bytes(
                            item_key,
                            source_path,
                            None,
                            old_id,
                            url.clone(),
                            &file_name,
                            &kind,
                            &category,
                            bytes,
                        );
                    }
                    Err(error) => planner.problem(
                        item_key,
                        "media",
                        source_path,
                        "invalid-data-url",
                        ImportOutcome::Corrupt,
                        format!("Media asset {name:?} has an invalid data URL: {error}"),
                    ),
                }
                continue;
            }
            if url_value.starts_with("http://") || url_value.starts_with("https://") {
                planner.problem(
                    item_key,
                    "media",
                    source_path,
                    hash_bytes(url_value.as_bytes()),
                    ImportOutcome::Unsupported,
                    format!(
                        "Remote media asset {name:?} was not downloaded; add the file locally in the media phase."
                    ),
                );
                continue;
            }
            let trimmed = url_value.trim_start_matches('/');
            let candidates = [
                trimmed.to_owned(),
                format!("media/{}", Path::new(trimmed).file_name().and_then(|v| v.to_str()).unwrap_or(trimmed)),
                format!("public/{}", trimmed),
            ];
            let found = candidates.iter().find_map(|candidate| {
                planner
                    .files_by_rel
                    .contains_key(candidate)
                    .then(|| candidate.clone())
            });
            if let Some(rel) = found {
                let file_name = Path::new(&name)
                    .file_name()
                    .and_then(|value| value.to_str())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| {
                        Path::new(&rel)
                            .file_name()
                            .and_then(|value| value.to_str())
                            .unwrap_or("asset")
                            .to_owned()
                    });
                planner.plan_media_path(
                    item_key,
                    &rel,
                    old_id,
                    url.clone(),
                    &file_name,
                    &kind,
                    &category,
                );
            } else {
                planner.problem(
                    item_key,
                    "media",
                    source_path,
                    hash_bytes(url_value.as_bytes()),
                    ImportOutcome::Unsupported,
                    format!(
                        "Media asset {name:?} references {url_value:?}, which was not found in the legacy source tree."
                    ),
                );
            }
        }
    }
}

fn plan_media_vault(planner: &mut Planner, files: &[SourceFile]) {
    for candidate in [
        "media-vault/manifest.json",
        "media-vault.json",
        "media-vault/index.json",
    ] {
        let Some(file) = files.iter().find(|file| file.rel == candidate) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(&file.abs) else {
            planner.problem(
                format!("media-manifest:{candidate}"),
                "media",
                candidate,
                file.hash.clone(),
                ImportOutcome::Corrupt,
                "Media vault manifest could not be read.",
            );
            continue;
        };
        let value = match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(value) => value,
            Err(error) => {
                planner.problem(
                    format!("media-manifest:{candidate}"),
                    "media",
                    candidate,
                    file.hash.clone(),
                    ImportOutcome::Corrupt,
                    format!("Media vault manifest JSON is invalid: {error}"),
                );
                continue;
            }
        };
        let items = value
            .as_array()
            .cloned()
            .or_else(|| {
                value
                    .get("items")
                    .or_else(|| value.get("records"))
                    .and_then(serde_json::Value::as_array)
                    .cloned()
            })
            .unwrap_or_default();
        for (index, item) in items.iter().enumerate() {
            let id = item
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned);
            let name = item
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Legacy media")
                .to_owned();
            let kind = item
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("image")
                .to_owned();
            let category = item
                .get("category")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Media")
                .to_owned();
            let item_key = format!(
                "media:{}",
                id.clone()
                    .unwrap_or_else(|| format!("manifest-{candidate}-{index}"))
            );
            if let Some(data_url) = item.get("dataUrl").and_then(serde_json::Value::as_str) {
                match decode_data_url(data_url) {
                    Ok(bytes) => {
                        let file_name = item
                            .get("fileName")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or(&name)
                            .to_owned();
                        planner.plan_media_bytes(
                            item_key,
                            candidate,
                            None,
                            id,
                            Some(format!("vault:{index}")),
                            &file_name,
                            &kind,
                            &category,
                            bytes,
                        );
                    }
                    Err(error) => planner.problem(
                        item_key,
                        "media",
                        candidate,
                        file.hash.clone(),
                        ImportOutcome::Corrupt,
                        format!("Media vault entry {name:?} has invalid data URL: {error}"),
                    ),
                }
                continue;
            }
            let Some(file_name) = item
                .get("file")
                .or_else(|| item.get("fileName"))
                .and_then(serde_json::Value::as_str)
            else {
                planner.problem(
                    item_key,
                    "media",
                    candidate,
                    file.hash.clone(),
                    ImportOutcome::Unsupported,
                    format!("Media vault entry {name:?} has no file reference or data URL."),
                );
                continue;
            };
            let manifest_dir = Path::new(candidate).parent().unwrap_or_else(|| Path::new(""));
            let rel_candidates = [
                format!("media-vault/files/{file_name}"),
                file_name.to_owned(),
                format!("media/{file_name}"),
                manifest_dir.join(file_name).to_string_lossy().replace('\\', "/"),
                format!("media-vault/{file_name}"),
            ];
            if let Some(rel) = rel_candidates
                .into_iter()
                .find(|candidate| planner.files_by_rel.contains_key(candidate))
            {
                planner.plan_media_path(item_key, &rel, id, Some(file_name.to_owned()), file_name, &kind, &category);
            } else {
                planner.problem(
                    item_key,
                    "media",
                    candidate,
                    hash_bytes(file_name.as_bytes()),
                    ImportOutcome::Corrupt,
                    format!("Media vault file {file_name:?} was not found in the legacy source tree."),
                );
            }
        }
    }

    // Direct media files in conventional legacy directories.
    let direct_files = files
        .iter()
        .filter(|file| {
            let lower = file.rel.to_ascii_lowercase();
            (lower.starts_with("media/") || lower.starts_with("media-vault/files/"))
                && is_media_extension(&lower)
        })
        .cloned()
        .collect::<Vec<_>>();
    for file in direct_files {
        if planner.copies.iter().any(|copy| copy.source_path == file.rel) {
            continue;
        }
        let name = Path::new(&file.rel)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("asset")
            .to_owned();
        let kind = media_kind_from_name(&name);
        planner.plan_media_path(
            format!("media:file:{}", file.rel),
            &file.rel,
            None,
            None,
            &name,
            kind,
            "Media",
        );
    }
}

fn is_media_extension(lower: &str) -> bool {
    [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".tif", ".tiff", ".mp4", ".webm",
        ".mov", ".mkv", ".m4v", ".mp3", ".wav", ".ogg", ".m4a", ".flac",
    ]
    .iter()
    .any(|extension| lower.ends_with(extension))
}

fn media_kind_from_name(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if [".mp4", ".webm", ".mov", ".mkv", ".m4v"]
        .iter()
        .any(|extension| lower.ends_with(extension))
    {
        "video"
    } else if [".mp3", ".wav", ".ogg", ".m4a", ".flac"]
        .iter()
        .any(|extension| lower.ends_with(extension))
    {
        "audio"
    } else {
        "image"
    }
}

fn plan_font_vault(planner: &mut Planner, files: &[SourceFile]) {
    for candidate in ["font-vault/manifest.json", "font-vault.json", "font-vault/index.json"] {
        let Some(file) = files.iter().find(|file| file.rel == candidate) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(&file.abs) else {
            planner.problem(
                format!("font-manifest:{candidate}"),
                "font",
                candidate,
                file.hash.clone(),
                ImportOutcome::Corrupt,
                "Font vault manifest could not be read.",
            );
            continue;
        };
        let value = match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(value) => value,
            Err(error) => {
                planner.problem(
                    format!("font-manifest:{candidate}"),
                    "font",
                    candidate,
                    file.hash.clone(),
                    ImportOutcome::Corrupt,
                    format!("Font vault manifest JSON is invalid: {error}"),
                );
                continue;
            }
        };
        let items = value
            .as_array()
            .cloned()
            .or_else(|| {
                value
                    .get("fonts")
                    .or_else(|| value.get("items"))
                    .and_then(serde_json::Value::as_array)
                    .cloned()
            })
            .unwrap_or_default();
        for (index, item) in items.iter().enumerate() {
            let id = item
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned);
            let file_name = item
                .get("fileName")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("font.ttf")
                .to_owned();
            let family = item
                .get("family")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| {
                    Path::new(&file_name)
                        .file_stem()
                        .and_then(|value| value.to_str())
                        .unwrap_or("Custom Font")
                })
                .to_owned();
            let item_key = format!(
                "font:{}",
                id.clone().unwrap_or_else(|| format!("manifest-{candidate}-{index}"))
            );
            if let Some(data_url) = item.get("dataUrl").and_then(serde_json::Value::as_str) {
                match decode_data_url(data_url) {
                    Ok(bytes) => planner.plan_font_bytes(
                        item_key,
                        candidate,
                        id,
                        &family,
                        &file_name,
                        bytes,
                    ),
                    Err(error) => planner.problem(
                        item_key,
                        "font",
                        candidate,
                        file.hash.clone(),
                        ImportOutcome::Corrupt,
                        format!("Font vault entry {family:?} has invalid data URL: {error}"),
                    ),
                }
                continue;
            }
            if let Some(rel) = item.get("file").and_then(serde_json::Value::as_str) {
                let rel_candidates = [
                    format!("font-vault/files/{rel}"),
                    rel.to_owned(),
                    format!("fonts/{rel}"),
                    format!("font-vault/{rel}"),
                ];
                if let Some(found) = rel_candidates
                    .into_iter()
                    .find(|candidate| planner.files_by_rel.contains_key(candidate))
                {
                    planner.plan_font_path(item_key, &found, id, &family, &file_name);
                } else {
                    planner.problem(
                        item_key,
                        "font",
                        candidate,
                        hash_bytes(rel.as_bytes()),
                        ImportOutcome::Corrupt,
                        format!("Font vault file {rel:?} was not found in the legacy source tree."),
                    );
                }
            }
        }
    }
    let direct_fonts = files
        .iter()
        .filter(|file| {
            let lower = file.rel.to_ascii_lowercase();
            (lower.starts_with("fonts/") || lower.starts_with("font-vault/files/"))
                && [".ttf", ".otf", ".woff", ".woff2"]
                    .iter()
                    .any(|extension| lower.ends_with(extension))
        })
        .cloned()
        .collect::<Vec<_>>();
    for file in direct_fonts {
        if planner.copies.iter().any(|copy| copy.source_path == file.rel) {
            continue;
        }
        let name = Path::new(&file.rel)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("font.ttf")
            .to_owned();
        let family = Path::new(&name)
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("Custom Font")
            .to_owned();
        planner.plan_font_path(
            format!("font:file:{}", file.rel),
            &file.rel,
            None,
            &family,
            &name,
        );
    }
}

fn push_converted(planner: &mut Planner, source_path: &str, converted: ConvertedContent) {
    planner.converted.warnings.extend(converted.warnings.clone());
    planner.converted.skipped_shapes += converted.skipped_shapes;
    for song in converted.songs {
        let id = song.id.clone();
        planner.add_content(
            content::workspace::RECORD_SONG,
            &id,
            serde_json::to_string(&song),
            source_path,
        );
    }
    for theme in converted.themes {
        let id = theme.id.clone();
        planner.add_content(
            content::workspace::RECORD_THEME,
            &id,
            serde_json::to_string(&theme),
            source_path,
        );
    }
    for presentation in converted.presentations {
        let id = presentation.id.clone();
        planner.add_content(
            content::workspace::RECORD_PRESENTATION,
            &id,
            serde_json::to_string(&presentation),
            source_path,
        );
    }
    for service in converted.services {
        let id = service.id.clone();
        planner.add_content(
            content::workspace::RECORD_SERVICE,
            &id,
            serde_json::to_string(&service),
            source_path,
        );
    }
}

fn extract_config_hints(settings: &serde_json::Value, hints: &mut LegacyConfigHints) {
    if let Some(theme) = settings.get("uiTheme").and_then(serde_json::Value::as_str) {
        hints.ui_theme = Some(theme.to_owned());
    }
    if let Some(port) = settings
        .get("networkServerPort")
        .and_then(serde_json::Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
    {
        hints.network_server_port = Some(port);
    }
    if let Some(transition) = settings
        .get("defaultTransition")
        .and_then(serde_json::Value::as_str)
    {
        hints.default_transition = Some(transition.to_owned());
    }
    if let Some(duration) = settings
        .get("transitionDurationMs")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
    {
        hints.transition_duration_ms = Some(duration);
    }
    if let Some(name) = settings
        .get("churchProfile")
        .and_then(|profile| profile.get("name"))
        .and_then(serde_json::Value::as_str)
    {
        hints.church_name = Some(name.to_owned());
    }
}

fn plan_sources(
    planner: &mut Planner,
    storage: &Storage,
    files: &[SourceFile],
    warnings: &mut Vec<String>,
    hints: &mut LegacyConfigHints,
) {
    let local_storage = load_local_storage(&planner.root, files, warnings);

    // Process media/font vaults before content so asset references can be
    // rewritten to copied native paths.
    plan_media_vault(planner, files);
    plan_font_vault(planner, files);

    let mut remaining_local = serde_json::Map::new();
    let mut consumed_files = HashSet::new();
    consumed_files.insert("localStorage.json".to_owned());
    consumed_files.insert("local-storage/localStorage.json".to_owned());
    consumed_files.insert("local-storage.json".to_owned());

    if let Some((raw, source_path)) = local_storage.get("live_psalms_data_v1") {
        consumed_files.insert(source_path.clone());
        match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(value) => {
                // Plan media files first and build old-id/url -> native path map.
                plan_media_from_saved_data(planner, &value, source_path);
                let mut converted = ConvertedContent::default();
                match convert_saved_data(&value, &mut converted) {
                    Ok(()) => {
                        rewrite_converted_media(&mut converted, &planner.media_map);
                        push_converted(planner, source_path, converted);
                    }
                    Err(error) => planner.problem(
                        "localStorage:live_psalms_data_v1",
                        "content",
                        source_path,
                        hash_bytes(raw.as_bytes()),
                        ImportOutcome::Corrupt,
                        format!("Legacy saved data could not be converted: {error}"),
                    ),
                }
            }
            Err(error) => planner.problem(
                "localStorage:live_psalms_data_v1",
                "content",
                source_path,
                hash_bytes(raw.as_bytes()),
                ImportOutcome::Corrupt,
                format!("Legacy saved data JSON is invalid: {error}"),
            ),
        }
    }

    if let Some((raw, source_path)) = local_storage.get("live_psalms_presentation_library_v1") {
        consumed_files.insert(source_path.clone());
        match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(value) => {
                let mut converted = ConvertedContent::default();
                let mut failed = false;
                if let Some(presentations) = value.get("presentations").and_then(serde_json::Value::as_array) {
                    for (index, document) in presentations.iter().enumerate() {
                        match convert_presentation_document(
                            document,
                            "legacy-pres",
                            &mut converted,
                            true,
                        ) {
                            Ok(presentation) => converted.presentations.push(presentation),
                            Err(error) => {
                                failed = true;
                                planner.problem(
                                    format!("localStorage:presentation-library:{index}"),
                                    "presentation",
                                    source_path,
                                    hash_bytes(document.to_string().as_bytes()),
                                    ImportOutcome::Corrupt,
                                    error,
                                );
                            }
                        }
                    }
                }
                rewrite_converted_media(&mut converted, &planner.media_map);
                push_converted(planner, source_path, converted);
                if failed {
                    warnings.push(format!(
                        "One or more presentations in {source_path} could not be converted."
                    ));
                }
            }
            Err(error) => planner.problem(
                "localStorage:live_psalms_presentation_library_v1",
                "presentation",
                source_path,
                hash_bytes(raw.as_bytes()),
                ImportOutcome::Corrupt,
                format!("Legacy presentation library JSON is invalid: {error}"),
            ),
        }
    }

    if let Some((raw, source_path)) = local_storage.get("live_psalms_broadcast_studio_v3") {
        consumed_files.insert(source_path.clone());
        match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(value) => {
                let mut redacted = 0usize;
                let sanitized = sanitize_secrets(&value, &mut redacted);
                if redacted > 0 {
                    warnings.push(format!(
                        "{redacted} secret field(s) in legacy broadcast studio data were redacted before storage/reporting."
                    ));
                }
                planner.add_metadata(
                    "legacy.broadcast_studio",
                    serde_json::to_string_pretty(&sanitized).unwrap_or_else(|_| "{}".to_owned()),
                    source_path,
                    None,
                );
            }
            Err(error) => planner.problem(
                "localStorage:live_psalms_broadcast_studio_v3",
                "setting",
                source_path,
                hash_bytes(raw.as_bytes()),
                ImportOutcome::Corrupt,
                format!("Legacy broadcast studio JSON is invalid: {error}"),
            ),
        }
    }

    if let Some((_raw, source_path)) = local_storage.get("live_psalms_stream_keys_v1") {
        consumed_files.insert(source_path.clone());
        planner.problem(
            "localStorage:live_psalms_stream_keys_v1",
            "credential",
            source_path,
            "redacted-secret-store",
            ImportOutcome::Unsupported,
            "Legacy stream keys were intentionally not copied into TOML/SQLite or logs; re-enter stream credentials in native destination settings.",
        );
    }

    for (key, (raw, source_path)) in &local_storage {
        if key == "live_psalms_stream_keys_v1"
            || key == "live_psalms_data_v1"
            || key == "live_psalms_presentation_library_v1"
            || key == "live_psalms_broadcast_studio_v3"
            || key == "live_psalms_media_vault_v1"
        {
            continue;
        }
        consumed_files.insert(source_path.clone());
        let parsed = serde_json::from_str::<serde_json::Value>(raw)
            .unwrap_or_else(|_| serde_json::Value::String(raw.clone()));
        let sanitized_meta = match key.as_str() {
            "live_psalms_app_settings_v1" => {
                extract_config_hints(&parsed, hints);
                let mut redacted = 0;
                let sanitized = sanitize_secrets(&parsed, &mut redacted);
                planner.add_metadata(
                    "legacy.app_settings",
                    serde_json::to_string_pretty(&sanitized).unwrap_or_else(|_| "{}".to_owned()),
                    source_path,
                    None,
                );
                true
            }
            "live_psalms_church_profile_v1" => {
                if let Some(name) = parsed.get("name").and_then(serde_json::Value::as_str) {
                    hints.church_name.get_or_insert_with(|| name.to_owned());
                }
                planner.add_metadata(
                    "legacy.church_profile",
                    serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| "{}".to_owned()),
                    source_path,
                    None,
                );
                true
            }
            "live_psalms_announcements_v1" => {
                planner.add_metadata(
                    "legacy.announcements",
                    serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| "[]".to_owned()),
                    source_path,
                    None,
                );
                true
            }
            "live_psalms_custom_bibles_v1" => {
                planner.add_metadata(
                    "legacy.custom_bibles",
                    serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| "[]".to_owned()),
                    source_path,
                    None,
                );
                planner.problem(
                    format!("localStorage:{key}"),
                    "bible",
                    source_path,
                    hash_bytes(raw.as_bytes()),
                    ImportOutcome::Unsupported,
                    "Legacy custom Bible translation data was preserved in metadata; native activation follows the manifest/licensing Bible phase.",
                );
                true
            }
            "live_psalms_audio_monitor_v1" | "live_psalms_audio_monitor_out_v1" => {
                let metadata_key = if key.ends_with("_out_v1") {
                    "legacy.audio_monitor_out"
                } else {
                    "legacy.audio_monitor"
                };
                planner.add_metadata(
                    metadata_key,
                    serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| "{}".to_owned()),
                    source_path,
                    None,
                );
                true
            }
            "live_psalms_bible_bg_v1" => {
                planner.add_metadata(
                    "legacy.bible_background",
                    serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| "{}".to_owned()),
                    source_path,
                    None,
                );
                true
            }
            _ => false,
        };
        if !sanitized_meta {
            remaining_local.insert(key.clone(), parsed);
            if key.starts_with("live_psalms_") {
                planner.problem(
                    format!("localStorage:{key}"),
                    "setting",
                    source_path,
                    hash_bytes(raw.as_bytes()),
                    ImportOutcome::Unsupported,
                    "Legacy setting preserved in legacy.local_storage metadata; no native consumer is connected yet.",
                );
            }
        }
    }
    if !remaining_local.is_empty() {
        planner.add_metadata(
            "legacy.local_storage",
            serde_json::to_string_pretty(&serde_json::Value::Object(remaining_local))
                .unwrap_or_else(|_| "{}".to_owned()),
            "local-storage",
            None,
        );
    }
    if !planner.media_index.is_empty() {
        planner.add_metadata(
            "legacy.media_index",
            serde_json::to_string_pretty(&serde_json::Value::Array(planner.media_index.clone()))
                .unwrap_or_else(|_| "[]".to_owned()),
            "media-vault",
            None,
        );
    }
    if !planner.font_index.is_empty() {
        planner.add_metadata(
            "legacy.font_index",
            serde_json::to_string_pretty(&serde_json::Value::Array(planner.font_index.clone()))
                .unwrap_or_else(|_| "[]".to_owned()),
            "font-vault",
            None,
        );
    }
    let hints_json = serde_json::to_string_pretty(hints).unwrap_or_else(|_| "{}".to_owned());
    if hints.ui_theme.is_some()
        || hints.network_server_port.is_some()
        || hints.default_transition.is_some()
        || hints.transition_duration_ms.is_some()
        || hints.church_name.is_some()
    {
        planner.add_metadata("legacy.config_hints", hints_json, "local-storage", None);
    }

    // Project and service-package files.
    for file in files {
        if consumed_files.contains(&file.rel) {
            continue;
        }
        let lower = file.rel.to_ascii_lowercase();
        if lower.starts_with("local storage/")
            || lower.starts_with("indexeddb/")
            || lower == "localstorage.json"
            || lower == "local-storage/localstorage.json"
            || lower.ends_with("media-vault/manifest.json")
            || lower.ends_with("font-vault/manifest.json")
            || lower.starts_with("media/")
            || lower.starts_with("media-vault/")
            || lower.starts_with("fonts/")
            || lower.starts_with("font-vault/")
        {
            continue;
        }
        let is_worshipflow = lower.ends_with(".worshipflow");
        let is_json = lower.ends_with(".json");
        if !is_worshipflow && !is_json {
            continue;
        }
        let Ok(text) = fs::read_to_string(&file.abs) else {
            if is_worshipflow {
                planner.problem(
                    format!("file:{}", file.rel),
                    "project",
                    &file.rel,
                    file.hash.clone(),
                    ImportOutcome::Corrupt,
                    "Legacy project file could not be read as UTF-8 text.",
                );
            }
            continue;
        };
        let value = match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(value) => value,
            Err(error) => {
                if is_worshipflow {
                    planner.problem(
                        format!("file:{}", file.rel),
                        "project",
                        &file.rel,
                        file.hash.clone(),
                        ImportOutcome::Corrupt,
                        format!("Legacy service package JSON is invalid: {error}"),
                    );
                }
                continue;
            }
        };
        let format = value
            .get("format")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if format == content::project::PROJECT_FORMAT {
            let mut converted = ConvertedContent::default();
            match convert_native_project(&value, &mut converted) {
                Ok(()) => push_converted(planner, &file.rel, converted),
                Err(error) => planner.problem(
                    format!("file:{}", file.rel),
                    "project",
                    &file.rel,
                    file.hash.clone(),
                    ImportOutcome::Corrupt,
                    error,
                ),
            }
        } else if is_worshipflow
            || (value.get("playlist").is_some()
                && value.get("serviceTitle").is_some()
                && value.get("songs").is_some())
        {
            let mut converted = ConvertedContent::default();
            let seed = format!("package-{}", &file.hash[..file.hash.len().min(12)]);
            match convert_service_package(&value, &seed, &mut converted) {
                Ok(()) => push_converted(planner, &file.rel, converted),
                Err(error) => planner.problem(
                    format!("file:{}", file.rel),
                    "project",
                    &file.rel,
                    file.hash.clone(),
                    ImportOutcome::Corrupt,
                    error,
                ),
            }
        }
    }

    // Preserve legacy IndexedDB database presence as an unsupported report when
    // direct structured-clone decoding is not available; exported vault
    // manifests/files above are imported directly.
    if files
        .iter()
        .any(|file| file.rel.to_ascii_lowercase().starts_with("indexeddb/"))
    {
        planner.problem(
            "indexeddb:detected",
            "indexeddb",
            "IndexedDB/",
            "indexeddb-present",
            ImportOutcome::Unsupported,
            "Raw Chromium IndexedDB structured-clone files were detected. Export vault manifests/files (media-vault, font-vault) for direct import; no Electron data was modified.",
        );
    }

    for warning in &planner.converted.warnings.clone() {
        warnings.push(warning.clone());
    }
    let _ = storage;
}

fn update_existing_docs(
    existing: &mut HashMap<(String, String), StoredDocument>,
    doc: &StoredDocument,
) {
    existing.insert((doc.kind.clone(), doc.id.clone()), doc.clone());
}

/// Execute or dry-run a legacy Electron import against native storage.
///
/// # Errors
///
/// Returns errors only for invalid source roots, discovery I/O failures or
/// storage failures starting/recording the run. Per-item bad data is reported
/// in the returned report as `corrupt`/`unsupported`.
pub fn import_legacy_electron(
    source_root: &Path,
    storage: &Storage,
    options: &LegacyImportOptions,
) -> Result<LegacyImportReport, LegacyImportError> {
    if !source_root.is_dir() {
        return Err(LegacyImportError::InvalidSource(
            source_root.display().to_string(),
        ));
    }
    let root = fs::canonicalize(source_root)
        .map_err(|error| LegacyImportError::Io(format!("{}: {error}", source_root.display())))?;
    let source_root_text = root.display().to_string();
    let mut warnings = Vec::new();
    let files = discover_files(&root, &mut warnings)?;
    let fingerprint = source_fingerprint(&files);
    let mut hints = LegacyConfigHints::default();
    let mut planner = Planner::new(root, &files, storage, options);
    plan_sources(&mut planner, storage, &files, &mut warnings, &mut hints);

    let existing_docs = storage
        .list_content_documents()?
        .into_iter()
        .map(|doc| ((doc.kind.clone(), doc.id.clone()), doc))
        .collect::<HashMap<_, _>>();
    let existing_metadata = storage
        .list_metadata()?
        .into_iter()
        .map(|entry| (entry.key, entry.value))
        .collect::<BTreeMap<_, _>>();

    let options_json = serde_json::to_string(options).unwrap_or_else(|_| "{}".to_owned());
    let (run_id, resumed, mut journal) = if options.dry_run {
        (None, false, BTreeMap::new())
    } else {
        let run = storage.begin_legacy_import(
            IMPORTER_VERSION,
            &source_root_text,
            &fingerprint,
            &options_json,
        )?;
        let items = storage.list_legacy_import_items(run.id)?;
        let resumed = !items.is_empty() || run.resume_cursor.is_some();
        let journal = items
            .into_iter()
            .map(|item| (item.item_key.clone(), item))
            .collect::<BTreeMap<_, _>>();
        (Some(run.id), resumed, journal)
    };

    enum Op {
        Content(PlannedContent),
        Metadata(PlannedMetadata),
        Copy(PlannedCopy),
        Problem(PlannedProblem),
    }

    let mut ops = Vec::new();
    ops.extend(planner.content.into_values().map(Op::Content));
    ops.extend(planner.metadata.into_values().map(Op::Metadata));
    ops.extend(planner.copies.into_iter().map(Op::Copy));
    ops.extend(planner.problems.into_iter().map(Op::Problem));
    fn op_key(op: &Op) -> &str {
        match op {
            Op::Content(item) => item.item_key.as_str(),
            Op::Metadata(item) => item.item_key.as_str(),
            Op::Copy(item) => item.item_key.as_str(),
            Op::Problem(item) => item.item_key.as_str(),
        }
    }
    ops.sort_by(|a, b| op_key(a).cmp(op_key(b)));

    let mut existing_docs = existing_docs;
    let mut existing_metadata = existing_metadata;
    let mut items = Vec::new();
    for (index, op) in ops.into_iter().enumerate() {
        let item_key = match &op {
            Op::Content(item) => item.item_key.clone(),
            Op::Metadata(item) => item.item_key.clone(),
            Op::Copy(item) => item.item_key.clone(),
            Op::Problem(item) => item.item_key.clone(),
        };
        let content_hash = match &op {
            Op::Content(item) => item.content_hash.clone(),
            Op::Metadata(item) => item.content_hash.clone(),
            Op::Copy(item) => item.content_hash.clone(),
            Op::Problem(item) => item.content_hash.clone(),
        };
        if let Some(existing) = journal.get(&item_key)
            && existing.content_hash == content_hash
        {
            let report_item = LegacyImportItemReport {
                item_key: existing.item_key.clone(),
                kind: existing.kind.clone(),
                source_path: existing.source_path.clone(),
                content_hash: existing.content_hash.clone(),
                outcome: ImportOutcome::from_storage(existing.outcome),
                target_kind: existing.target_kind.clone(),
                target_id: existing.target_id.clone(),
                message: existing.message.clone(),
            };
            items.push(report_item);
            if let Some(run_id) = run_id {
                let _ = storage.update_legacy_import_cursor(
                    run_id,
                    &format!(r#"{{"completed":{}}}"#, index + 1),
                );
            }
            continue;
        }

        let report_item = match op {
            Op::Content(item) => {
                let key = (item.kind.clone(), item.id.clone());
                let outcome = match existing_docs.get(&key) {
                    None => ImportOutcome::Imported,
                    Some(existing) if existing.data == item.data => ImportOutcome::Skipped,
                    Some(_) => ImportOutcome::Updated,
                };
                if !options.dry_run && outcome != ImportOutcome::Skipped {
                    let stored = StoredDocument {
                        kind: item.kind.clone(),
                        id: item.id.clone(),
                        schema_version: 1,
                        data: item.data.clone(),
                        updated_at: content::presentation::now_utc(),
                    };
                    storage.apply_content_changes(std::slice::from_ref(&stored), &[])?;
                    update_existing_docs(&mut existing_docs, &stored);
                } else if outcome == ImportOutcome::Imported {
                    let stored = StoredDocument {
                        kind: item.kind.clone(),
                        id: item.id.clone(),
                        schema_version: 1,
                        data: item.data.clone(),
                        updated_at: content::presentation::now_utc(),
                    };
                    update_existing_docs(&mut existing_docs, &stored);
                }
                LegacyImportItemReport {
                    item_key: item.item_key,
                    kind: item.kind.clone(),
                    source_path: item.source_path,
                    content_hash: item.content_hash,
                    outcome,
                    target_kind: Some(item.target_kind),
                    target_id: Some(item.id),
                    message: if outcome == ImportOutcome::Skipped {
                        Some("Identical native content already exists.".to_owned())
                    } else {
                        None
                    },
                }
            }
            Op::Metadata(item) => {
                let outcome = match existing_metadata.get(&item.key) {
                    None => ImportOutcome::Imported,
                    Some(existing) if existing == &item.value => ImportOutcome::Skipped,
                    Some(_) => ImportOutcome::Updated,
                };
                if !options.dry_run && outcome != ImportOutcome::Skipped {
                    storage.set_metadata(&item.key, &item.value)?;
                }
                if outcome != ImportOutcome::Skipped || options.dry_run {
                    existing_metadata.insert(item.key.clone(), item.value);
                }
                LegacyImportItemReport {
                    item_key: item.item_key,
                    kind: "setting".to_owned(),
                    source_path: item.source_path,
                    content_hash: item.content_hash,
                    outcome,
                    target_kind: Some("metadata".to_owned()),
                    target_id: Some(item.key),
                    message: None,
                }
            }
            Op::Copy(item) => {
                let source_hash = match &item.payload {
                    FilePayload::Bytes(bytes) => hash_bytes(bytes),
                    FilePayload::Source(path) => {
                        hash_file(path).unwrap_or_else(|_| item.content_hash.clone())
                    }
                };
                let target_hash = hash_file(&item.target_path).ok();
                let outcome = match target_hash {
                    None => ImportOutcome::Imported,
                    Some(existing) if existing == source_hash => ImportOutcome::Skipped,
                    Some(_) => ImportOutcome::Updated,
                };
                if !options.dry_run && outcome != ImportOutcome::Skipped {
                    if let Some(parent) = item.target_path.parent() {
                        fs::create_dir_all(parent).map_err(|error| {
                            LegacyImportError::Io(format!("{}: {error}", parent.display()))
                        })?;
                    }
                    let temp = item.target_path.with_extension(format!(
                        "{}.tmp-{}",
                        item.target_path
                            .extension()
                            .and_then(|value| value.to_str())
                            .unwrap_or("tmp"),
                        std::process::id()
                    ));
                    match &item.payload {
                        FilePayload::Bytes(bytes) => {
                            fs::write(&temp, bytes).map_err(|error| {
                                LegacyImportError::Io(format!("{}: {error}", temp.display()))
                            })?;
                        }
                        FilePayload::Source(source) => {
                            fs::copy(source, &temp).map_err(|error| {
                                LegacyImportError::Io(format!(
                                    "copy {} -> {}: {error}",
                                    source.display(),
                                    temp.display()
                                ))
                            })?;
                        }
                    }
                    if item.target_path.exists() {
                        let _ = fs::remove_file(&item.target_path);
                    }
                    fs::rename(&temp, &item.target_path).map_err(|error| {
                        let _ = fs::remove_file(&temp);
                        LegacyImportError::Io(format!("{}: {error}", item.target_path.display()))
                    })?;
                }
                LegacyImportItemReport {
                    item_key: item.item_key,
                    kind: item.kind,
                    source_path: item.source_path,
                    content_hash: item.content_hash,
                    outcome,
                    target_kind: Some(item.target_kind),
                    target_id: Some(item.target_id),
                    message: None,
                }
            }
            Op::Problem(item) => LegacyImportItemReport {
                item_key: item.item_key,
                kind: item.kind,
                source_path: item.source_path,
                content_hash: item.content_hash,
                outcome: item.outcome,
                target_kind: None,
                target_id: None,
                message: Some(item.message),
            },
        };

        if let Some(run_id) = run_id {
            storage.record_legacy_import_item(&LegacyImportItem {
                run_id,
                item_key: report_item.item_key.clone(),
                kind: report_item.kind.clone(),
                source_path: report_item.source_path.clone(),
                content_hash: report_item.content_hash.clone(),
                outcome: report_item.outcome.to_storage(),
                target_kind: report_item.target_kind.clone(),
                target_id: report_item.target_id.clone(),
                message: report_item.message.clone(),
                recorded_at: Utc::now(),
            })?;
            storage.update_legacy_import_cursor(
                run_id,
                &format!(r#"{{"completed":{}}}"#, index + 1),
            )?;
            journal.insert(report_item.item_key.clone(), LegacyImportItem {
                run_id,
                item_key: report_item.item_key.clone(),
                kind: report_item.kind.clone(),
                source_path: report_item.source_path.clone(),
                content_hash: report_item.content_hash.clone(),
                outcome: report_item.outcome.to_storage(),
                target_kind: report_item.target_kind.clone(),
                target_id: report_item.target_id.clone(),
                message: report_item.message.clone(),
                recorded_at: Utc::now(),
            });
        }
        items.push(report_item);
    }

    items.sort_by(|a, b| a.item_key.cmp(&b.item_key));
    let mut counts = LegacyImportCounts::default();
    for item in &items {
        counts.total += 1;
        match item.outcome {
            ImportOutcome::Imported => counts.imported += 1,
            ImportOutcome::Updated => counts.updated += 1,
            ImportOutcome::Skipped => counts.skipped += 1,
            ImportOutcome::Unsupported => counts.unsupported += 1,
            ImportOutcome::Corrupt => counts.corrupt += 1,
        }
        if matches!(item.outcome, ImportOutcome::Unsupported | ImportOutcome::Corrupt)
            && let Some(message) = &item.message
        {
            warnings.push(format!("{}: {message}", item.item_key));
        }
    }
    for item in &items {
        if item.outcome == ImportOutcome::Updated {
            warnings.push(format!(
                "{} was updated from a newer legacy representation.",
                item.item_key
            ));
        }
    }
    warnings.sort();
    warnings.dedup();
    let status = if options.dry_run {
        LegacyImportStatus::DryRun
    } else if counts.unsupported > 0 || counts.corrupt > 0 {
        LegacyImportStatus::CompletedWithWarnings
    } else {
        LegacyImportStatus::Completed
    };
    let report = LegacyImportReport {
        importer_version: IMPORTER_VERSION,
        source_root: source_root_text,
        source_fingerprint: fingerprint,
        dry_run: options.dry_run,
        run_id,
        resumed,
        status,
        counts,
        items,
        warnings,
        config_hints: hints,
    };
    if let Some(run_id) = run_id {
        let report_json = serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_owned());
        let run_status = match status {
            LegacyImportStatus::Completed => LegacyImportRunStatus::Completed,
            LegacyImportStatus::CompletedWithWarnings => {
                LegacyImportRunStatus::CompletedWithWarnings
            }
            LegacyImportStatus::Failed => LegacyImportRunStatus::Failed,
            LegacyImportStatus::DryRun => LegacyImportRunStatus::Completed,
        };
        storage.finish_legacy_import(run_id, run_status, &report_json)?;
    }
    Ok(report)
}
