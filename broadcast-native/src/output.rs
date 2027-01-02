//! Output state: destinations, per-destination status and recording lifecycle.
//!
//! Foundation for the streaming/output settings screen. Network transport and
//! recording writers are mocked; the state machine, validation and
//! file naming rules are real.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::{
    ConfigError, Destination, DestinationPlatform, OutputSettings, RecordingFormat,
    RecordingQuality, StreamProtocol,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DestinationStatus {
    #[default]
    Offline,
    Connecting,
    Live,
    Reconnecting,
    Error,
}

impl DestinationStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => "Offline",
            Self::Connecting => "Connecting",
            Self::Live => "Live",
            Self::Reconnecting => "Reconnecting",
            Self::Error => "Error",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Connecting | Self::Live | Self::Reconnecting)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationOutputState {
    pub destination_id: String,
    pub name: String,
    pub platform: DestinationPlatform,
    pub protocol: StreamProtocol,
    pub masked_key: String,
    pub status: DestinationStatus,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RecordingStatus {
    #[default]
    Stopped,
    Recording,
    Finalizing,
    Finalized,
    Failed,
}

impl RecordingStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Recording => "Recording",
            Self::Finalizing => "Finalizing",
            Self::Finalized => "Finalized",
            Self::Failed => "Failed",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Recording | Self::Finalizing)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingState {
    pub status: RecordingStatus,
    pub path: Option<String>,
    pub started_at_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
    pub error: Option<String>,
    /// The mock writer never writes the file; the path is the planned location.
    pub simulated: bool,
}

impl Default for RecordingState {
    fn default() -> Self {
        Self {
            status: RecordingStatus::Stopped,
            path: None,
            started_at_ms: None,
            ended_at_ms: None,
            error: None,
            simulated: true,
        }
    }
}

pub struct OutputManager {
    destinations: Vec<Destination>,
    selected_destination_id: String,
    states: HashMap<String, DestinationOutputState>,
    recording: RecordingState,
}

impl Default for OutputManager {
    fn default() -> Self {
        Self::with_samples()
    }
}

impl OutputManager {
    /// Two sample destinations so the UI has a working list immediately. Their
    /// stream keys are explicitly mock values.
    pub fn with_samples() -> Self {
        let destinations = vec![Destination::sample_youtube(), Destination::sample_custom()];
        let selected_destination_id = destinations[0].id.clone();
        let mut manager = Self {
            destinations,
            selected_destination_id,
            states: HashMap::new(),
            recording: RecordingState::default(),
        };
        manager.rebuild_states();
        manager
    }

    pub fn new(destinations: Vec<Destination>, selected_id: Option<&str>) -> Self {
        let mut manager = Self {
            destinations: Vec::new(),
            selected_destination_id: String::new(),
            states: HashMap::new(),
            recording: RecordingState::default(),
        };
        for destination in destinations {
            manager.insert_destination_state(&destination);
            manager.destinations.push(destination);
        }
        if manager.destinations.is_empty() {
            let sample = Destination::sample_youtube();
            manager.insert_destination_state(&sample);
            manager.destinations.push(sample);
        }
        manager.selected_destination_id = selected_id
            .filter(|id| manager.destinations.iter().any(|d| d.id == **id))
            .map(str::to_string)
            .unwrap_or_else(|| manager.destinations[0].id.clone());
        manager
    }

    fn insert_destination_state(&mut self, destination: &Destination) {
        self.states.insert(
            destination.id.clone(),
            DestinationOutputState {
                destination_id: destination.id.clone(),
                name: destination.name.clone(),
                platform: destination.platform,
                protocol: destination.protocol,
                masked_key: destination.masked_key(),
                status: DestinationStatus::Offline,
                error: None,
            },
        );
    }

    fn rebuild_states(&mut self) {
        let existing = std::mem::take(&mut self.states);
        for destination in &self.destinations {
            self.states.insert(
                destination.id.clone(),
                existing
                    .get(&destination.id)
                    .cloned()
                    .unwrap_or_else(|| DestinationOutputState {
                        destination_id: destination.id.clone(),
                        name: destination.name.clone(),
                        platform: destination.platform,
                        protocol: destination.protocol,
                        masked_key: destination.masked_key(),
                        status: DestinationStatus::Offline,
                        error: None,
                    }),
            );
        }
    }

    pub fn destinations(&self) -> &[Destination] {
        &self.destinations
    }

    pub fn selected_destination_id(&self) -> &str {
        &self.selected_destination_id
    }

    pub fn selected_destination(&self) -> Option<&Destination> {
        self.destination(&self.selected_destination_id)
    }

    pub fn destination(&self, id: &str) -> Option<&Destination> {
        self.destinations.iter().find(|d| d.id == id)
    }

    /// Select the destination for the next stream. Returns an error if the
    /// destination is currently carrying a live/connecting output.
    pub fn select_destination(&mut self, id: &str) -> Result<(), ConfigError> {
        if !self.destinations.iter().any(|d| d.id == id) {
            return Err(ConfigError::new(
                "destination",
                "That destination no longer exists.",
            ));
        }
        // Only one destination is live at a time; switching the selected
        // destination while any output is active would orphan that output.
        if self.selected_destination_id != id
            && self.states.values().any(|state| state.status.is_active())
        {
            return Err(ConfigError::new(
                "destination",
                "Stop the current output before switching destinations.",
            ));
        }
        self.selected_destination_id = id.to_string();
        Ok(())
    }

    /// Validate and add a destination, selecting it. A duplicate or empty id is
    /// replaced with a fresh id.
    pub fn add_destination(&mut self, mut destination: Destination) -> Result<String, ConfigError> {
        destination.validate()?;
        if destination.id.trim().is_empty()
            || self.destinations.iter().any(|d| d.id == destination.id)
        {
            destination.id = crate::scene::model::create_id("dest");
        }
        let id = destination.id.clone();
        self.insert_destination_state(&destination);
        self.destinations.push(destination);
        self.selected_destination_id = id.clone();
        Ok(id)
    }

    /// Validate and update an existing destination. Keeps its output status.
    pub fn update_destination(&mut self, destination: Destination) -> Result<(), ConfigError> {
        destination.validate()?;
        let Some(existing) = self
            .destinations
            .iter_mut()
            .find(|d| d.id == destination.id)
        else {
            return Err(ConfigError::new(
                "destination",
                "That destination no longer exists.",
            ));
        };
        *existing = destination.clone();
        let masked_key = destination.masked_key();
        if let Some(state) = self.states.get_mut(&destination.id) {
            state.name = destination.name;
            state.platform = destination.platform;
            state.protocol = destination.protocol;
            state.masked_key = masked_key;
        }
        Ok(())
    }

    pub fn remove_destination(&mut self, id: &str) -> Result<(), ConfigError> {
        if self.destinations.len() <= 1 {
            return Err(ConfigError::new(
                "destinations",
                "Keep at least one destination in the list.",
            ));
        }
        let Some(index) = self.destinations.iter().position(|d| d.id == id) else {
            return Err(ConfigError::new(
                "destination",
                "That destination no longer exists.",
            ));
        };
        if self
            .states
            .get(id)
            .is_some_and(|state| state.status.is_active())
        {
            return Err(ConfigError::new(
                "destination",
                "Stop the current output before removing its destination.",
            ));
        }
        self.destinations.remove(index);
        self.states.remove(id);
        if self.selected_destination_id == id {
            self.selected_destination_id = self.destinations[0].id.clone();
        }
        Ok(())
    }

    pub fn set_destination_status(
        &mut self,
        id: &str,
        status: DestinationStatus,
        error: Option<String>,
    ) {
        if let Some(state) = self.states.get_mut(id) {
            state.status = status;
            state.error = error;
        }
    }

    pub fn reset_all_outputs(&mut self) {
        for state in self.states.values_mut() {
            if state.status != DestinationStatus::Offline {
                state.status = DestinationStatus::Offline;
                state.error = None;
            }
        }
    }

    pub fn destination_states(&self) -> Vec<DestinationOutputState> {
        self.destinations
            .iter()
            .filter_map(|d| self.states.get(&d.id).cloned())
            .collect()
    }

    pub fn destination_state(&self, id: &str) -> Option<&DestinationOutputState> {
        self.states.get(id)
    }

    pub fn active_destination(&self) -> Option<&DestinationOutputState> {
        self.states.values().find(|state| state.status.is_active())
    }

    // ----- Recording --------------------------------------------------------

    pub fn recording(&self) -> &RecordingState {
        &self.recording
    }

    /// Planned recording path (`<dir>/recording-<timestamp>.<ext>`). The
    /// directory is kept as written (including `~`) because the mock writer does not
    /// touch the filesystem.
    pub fn planned_recording_path(
        settings: &OutputSettings,
        started_at_ms: u64,
    ) -> Result<String, ConfigError> {
        let dir = settings.recording_dir.trim();
        if dir.is_empty() {
            return Err(ConfigError::new(
                "recording_dir",
                "Choose a folder for recordings before starting a recording.",
            ));
        }
        let custom = settings.recording_filename.trim();
        let filename = if custom.is_empty() {
            format!(
                "recording-{}.{}",
                started_at_ms / 1000,
                settings.recording_format.extension()
            )
        } else if std::path::Path::new(custom).extension().is_some() {
            custom.to_string()
        } else {
            format!("{custom}.{}", settings.recording_format.extension())
        };
        let mut path = PathBuf::from(dir);
        path.push(filename);
        Ok(path.to_string_lossy().into_owned())
    }

    pub fn begin_recording(
        &mut self,
        settings: &OutputSettings,
        started_at_ms: u64,
    ) -> Result<RecordingState, ConfigError> {
        if self.recording.status.is_active() {
            return Err(ConfigError::new(
                "recording",
                "A recording is already in progress.",
            ));
        }
        settings.validate()?;
        let path = Self::planned_recording_path(settings, started_at_ms)?;
        self.recording = RecordingState {
            status: RecordingStatus::Recording,
            path: Some(path),
            started_at_ms: Some(started_at_ms),
            ended_at_ms: None,
            error: None,
            simulated: true,
        };
        Ok(self.recording.clone())
    }

    pub fn finish_recording(&mut self, ended_at_ms: u64) -> Result<RecordingState, ConfigError> {
        if self.recording.status != RecordingStatus::Recording {
            return Err(ConfigError::new(
                "recording",
                "There is no active recording to stop.",
            ));
        }
        self.recording.status = RecordingStatus::Finalized;
        self.recording.ended_at_ms = Some(ended_at_ms);
        self.recording.error = None;
        Ok(self.recording.clone())
    }

    pub fn fail_recording(&mut self, message: impl Into<String>, ended_at_ms: u64) {
        self.recording.status = RecordingStatus::Failed;
        self.recording.ended_at_ms = Some(ended_at_ms);
        self.recording.error = Some(message.into());
    }

    /// Reset a finished/failed recording back to stopped (for a fresh take).
    pub fn clear_recording(&mut self) {
        if !self.recording.status.is_active() {
            self.recording = RecordingState::default();
        }
    }
}

/// Recording output summary used by tests and diagnostics.
pub fn recording_format_choices() -> [RecordingFormat; 3] {
    RecordingFormat::ALL
}

pub fn recording_quality_choices() -> [RecordingQuality; 2] {
    RecordingQuality::ALL
}
