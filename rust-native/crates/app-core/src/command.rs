//! Core command actor and its handles.

use std::sync::{Arc, Mutex};

use app_commands::{
    AppCommand, CommandContext, CommandDispatcher, CommandEnvelope, CommandError, CommandOutcome,
    CommandSource,
};
use app_config::ConfigStore;
use app_events::{AppEvent, CorrelationId, EventBus, EventSubscription};
use app_state::{AppSnapshot, AppState};
use storage::Storage;
use tokio::sync::{mpsc, oneshot};

use crate::CoreError;

/// Bounded command queue length. A full queue surfaces [`CoreError::Busy`] to
/// the caller rather than accumulating unbounded requests.
pub(crate) const COMMAND_QUEUE_CAPACITY: usize = 64;

/// State and services shared by the actor and read-only handle methods.
pub(crate) struct CoreShared {
    pub(crate) state: Mutex<AppState>,
    pub(crate) config: ConfigStore,
    pub(crate) storage: Storage,
    pub(crate) events: EventBus,
    pub(crate) dispatcher: CommandDispatcher,
}

pub(crate) struct CoreRequest {
    pub(crate) envelope: CommandEnvelope,
    pub(crate) reply: Option<oneshot::Sender<Result<CommandOutcome, CommandError>>>,
}

/// Cloneable client for the application core.
///
/// The handle can submit fire-and-forget UI commands, await typed results, read
/// an immutable snapshot, and subscribe to events. It cannot mutate state.
#[derive(Clone)]
pub struct CoreHandle {
    pub(crate) sender: mpsc::Sender<CoreRequest>,
    pub(crate) shared: Arc<CoreShared>,
}

impl CoreHandle {
    /// Queue a UI command without blocking the caller. The command's
    /// correlation identifier is returned. Confirmed changes and failures
    /// arrive as events, so no reply channel is needed for Slint callbacks.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Busy`] when the bounded queue is full or
    /// [`CoreError::Stopped`] when the actor has stopped.
    pub fn submit(&self, command: AppCommand) -> Result<CorrelationId, CoreError> {
        let envelope = CommandEnvelope::new(CommandSource::Ui, command);
        let correlation_id = envelope.id;
        match self.sender.try_send(CoreRequest {
            envelope,
            reply: None,
        }) {
            Ok(()) => Ok(correlation_id),
            Err(mpsc::error::TrySendError::Full(_)) => Err(CoreError::Busy),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(CoreError::Stopped),
        }
    }

    /// Submit a command and await its typed result.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Stopped`] if the actor stops before replying, or
    /// [`CoreError::Command`] with the typed command failure.
    pub async fn execute(&self, command: AppCommand) -> Result<CommandOutcome, CoreError> {
        self.execute_from(CommandSource::Api, command).await
    }

    pub(crate) async fn execute_from(
        &self,
        source: CommandSource,
        command: AppCommand,
    ) -> Result<CommandOutcome, CoreError> {
        let envelope = CommandEnvelope::new(source, command);
        let (reply, response) = oneshot::channel();
        self.sender
            .send(CoreRequest {
                envelope,
                reply: Some(reply),
            })
            .await
            .map_err(|_| CoreError::Stopped)?;
        match response.await {
            Ok(result) => result.map_err(CoreError::Command),
            Err(_) => Err(CoreError::Stopped),
        }
    }

    /// Read an immutable snapshot of authoritative state.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::StateUnavailable`] when the state lock is poisoned.
    pub fn snapshot(&self) -> Result<AppSnapshot, CoreError> {
        let state = self
            .shared
            .state
            .lock()
            .map_err(|_| CoreError::StateUnavailable("state lock is poisoned".to_owned()))?;
        Ok(state.snapshot())
    }

    /// Subscribe to future events plus the bounded history that exists now.
    #[must_use]
    pub fn subscribe_events(&self) -> EventSubscription {
        self.shared.events.subscribe_with_history()
    }
}

/// Build a bounded command channel pair for the actor.
pub(crate) fn command_channel() -> (mpsc::Sender<CoreRequest>, mpsc::Receiver<CoreRequest>) {
    mpsc::channel(COMMAND_QUEUE_CAPACITY)
}

/// Actor loop: execute queued commands one at a time in arrival order.
pub(crate) async fn run_actor(shared: Arc<CoreShared>, mut requests: mpsc::Receiver<CoreRequest>) {
    tracing::debug!("command actor started");
    while let Some(request) = requests.recv().await {
        let (result, stop) = process_command(&shared, &request.envelope);
        if let Some(reply) = request.reply
            && reply.send(result).is_err()
        {
            tracing::debug!(
                correlation_id = %request.envelope.id,
                "command reply receiver was dropped"
            );
        }
        if stop {
            break;
        }
    }
    tracing::debug!("command actor stopped");
}

fn process_command(
    shared: &Arc<CoreShared>,
    envelope: &CommandEnvelope,
) -> (Result<CommandOutcome, CommandError>, bool) {
    tracing::debug!(
        command = envelope.command.name(),
        source = envelope.source.as_str(),
        correlation_id = %envelope.id,
        "command received"
    );

    let mut state = match shared.state.lock() {
        Ok(state) => state,
        Err(_) => {
            let error = CommandError::internal("application state lock is poisoned");
            publish_failure(shared, envelope, &error);
            return (Err(error), true);
        }
    };

    let mut context = CommandContext {
        state: &mut state,
        config: &shared.config,
        storage: &shared.storage,
        events: &shared.events,
        correlation_id: envelope.id,
    };
    let result = shared.dispatcher.dispatch(&mut context, envelope);
    drop(state);

    match &result {
        Ok(outcome) => {
            tracing::info!(
                command = envelope.command.name(),
                source = envelope.source.as_str(),
                correlation_id = %envelope.id,
                outcome = outcome.name(),
                "command completed"
            );
        }
        Err(error) => {
            publish_failure(shared, envelope, error);
        }
    }

    let stop = matches!(envelope.command, AppCommand::Shutdown) && result.is_ok();
    (result, stop)
}

fn publish_failure(shared: &Arc<CoreShared>, envelope: &CommandEnvelope, error: &CommandError) {
    tracing::warn!(
        command = envelope.command.name(),
        correlation_id = %envelope.id,
        code = error.code.as_str(),
        error = %error.message,
        "command failed"
    );
    let failure = AppEvent::CommandFailed {
        command: envelope.command.name().to_owned(),
        error: error.failure_info(),
    };
    if let Err(bus_error) = shared.events.emit(failure, Some(envelope.id)) {
        tracing::error!(
            correlation_id = %envelope.id,
            error = %bus_error,
            "could not publish command failure event"
        );
    }
}
