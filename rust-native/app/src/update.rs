//! Offline-safe update manifest checking.
//!
//! The native app never downloads or executes an update automatically. It
//! reads a signed/distributed JSON manifest from an explicit local path
//! (`LIVEPSALM_UPDATE_MANIFEST` or `<config-dir>/update.json`), compares
//! semantic versions and reports availability in the UI. Distribution channels
//! (installer/package repository) remain responsible for authentication and
//! delivery.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate {
        current: String,
        latest: String,
    },
    Available {
        current: String,
        latest: String,
        notes: String,
        url: Option<String>,
    },
}

impl UpdateCheck {
    pub fn summary(&self) -> String {
        match self {
            Self::UpToDate { current, latest } => {
                format!("Up to date: current {current}, latest {latest}.")
            }
            Self::Available {
                current,
                latest,
                notes,
                url,
            } => {
                let mut text = format!("Update available: {current} → {latest}.");
                if !notes.trim().is_empty() {
                    text.push(' ');
                    text.push_str(notes.trim());
                }
                if let Some(url) = url.as_deref().filter(|url| !url.trim().is_empty()) {
                    text.push_str(&format!(" Download: {url}"));
                }
                text
            }
        }
    }
}

fn parse_version(value: &str) -> Option<Vec<u64>> {
    let core = value
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    if core.is_empty() {
        return None;
    }
    core.split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect()
}

pub fn is_newer(candidate: &str, current: &str) -> Option<bool> {
    let candidate = parse_version(candidate)?;
    let current = parse_version(current)?;
    let length = candidate.len().max(current.len());
    for index in 0..length {
        let left = candidate.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return Some(left > right);
        }
    }
    Some(false)
}

pub fn check_manifest_text(text: &str, current: &str) -> Result<UpdateCheck, String> {
    if parse_version(current).is_none() {
        return Err(format!("Current app version is invalid: {current}"));
    }
    let manifest: UpdateManifest = serde_json::from_str(text)
        .map_err(|error| format!("Update manifest is invalid JSON: {error}"))?;
    if manifest.version.trim().is_empty() || parse_version(&manifest.version).is_none() {
        return Err("Update manifest version is missing or invalid.".to_owned());
    }
    let newer = is_newer(&manifest.version, current)
        .ok_or_else(|| "Could not compare update versions.".to_owned())?;
    if newer {
        Ok(UpdateCheck::Available {
            current: current.to_owned(),
            latest: manifest.version.trim().to_owned(),
            notes: manifest.notes,
            url: manifest.url,
        })
    } else {
        Ok(UpdateCheck::UpToDate {
            current: current.to_owned(),
            latest: manifest.version.trim().to_owned(),
        })
    }
}

pub fn default_manifest_path(config_path: &Path) -> PathBuf {
    if let Ok(path) = std::env::var("LIVEPSALM_UPDATE_MANIFEST")
        && !path.trim().is_empty()
    {
        return PathBuf::from(path);
    }
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("update.json")
}

pub fn check_from_path(path: &Path, current: &str) -> Result<UpdateCheck, String> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        format!(
            "No update manifest available at {} ({error}). Set LIVEPSALM_UPDATE_MANIFEST or place update.json beside config.toml.",
            path.display()
        )
    })?;
    check_manifest_text(&text, current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_and_manifest_checks() {
        assert_eq!(is_newer("0.2.0", "0.1.0"), Some(true));
        assert_eq!(is_newer("0.1.0", "0.1.0"), Some(false));
        assert_eq!(is_newer("0.1.0", "0.1.0-beta"), Some(false));
        assert_eq!(is_newer("v0.10.0", "0.9.9"), Some(true));
        assert_eq!(is_newer("bad", "0.1.0"), None);

        let available = check_manifest_text(
            r#"{"version":"0.2.0","notes":"Faster startup","url":"https://example.invalid/app"}"#,
            "0.1.0",
        )
        .unwrap();
        assert!(matches!(available, UpdateCheck::Available { .. }));
        assert!(available.summary().contains("0.1.0 → 0.2.0"));
        assert!(available.summary().contains("Faster startup"));

        let current = check_manifest_text(r#"{"version":"0.1.0"}"#, "0.1.0").unwrap();
        assert!(matches!(current, UpdateCheck::UpToDate { .. }));
        assert!(check_manifest_text("not json", "0.1.0").is_err());
        assert!(check_manifest_text(r#"{"version":"0.2.0"}"#, "bad").is_err());
    }
}
