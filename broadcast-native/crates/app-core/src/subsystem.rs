//! Subsystem registration and initialization ledger.

use app_state::{SubsystemState, SubsystemStatus};

use crate::CoreError;

/// Ordered registry of core subsystems.
#[derive(Debug, Default)]
pub(crate) struct SubsystemRegistry {
    entries: Vec<SubsystemState>,
}

impl SubsystemRegistry {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Register a subsystem in the pending state.
    pub(crate) fn register(
        &mut self,
        id: &str,
        name: &str,
        description: &str,
        version: &str,
    ) -> Result<(), CoreError> {
        if self.entries.iter().any(|entry| entry.id == id) {
            return Err(CoreError::Internal(format!(
                "subsystem {id} is already registered"
            )));
        }
        self.entries
            .push(SubsystemState::pending(id, name, description, version));
        tracing::debug!(subsystem = id, "subsystem registered");
        Ok(())
    }

    /// Mark a registered subsystem initialized and log the result.
    pub(crate) fn initialize(&mut self, id: &str, detail: Option<String>) -> Result<(), CoreError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.id == id)
            .ok_or_else(|| CoreError::Internal(format!("subsystem {id} is not registered")))?;
        if entry.status != SubsystemStatus::Pending {
            return Err(CoreError::Internal(format!(
                "subsystem {id} was initialized more than once"
            )));
        }
        entry.status = SubsystemStatus::Initialized;
        entry.detail.clone_from(&detail);
        tracing::info!(
            subsystem = id,
            name = entry.name,
            version = entry.version,
            detail = detail.as_deref().unwrap_or(""),
            "subsystem initialized"
        );
        Ok(())
    }

    /// Consume the registry for publication in application state.
    pub(crate) fn finish(self) -> Vec<SubsystemState> {
        self.entries
    }
}
