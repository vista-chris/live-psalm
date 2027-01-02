//! Typed commands, handlers and typed results.
//!
//! The UI never edits application state directly. It submits an
//! [`AppCommand`] through the core's in-process channel; the core resolves it
//! with a [`CommandHandler`], persists and applies changes under its state
//! lock, and publishes events through [`app_events::EventBus`].

mod command;
mod content_action;
mod error;
mod handler;
mod outcome;

pub use command::{AppCommand, CommandEnvelope, CommandKind, CommandSource};
pub use content_action::{ContentAction, PresentationEdit};
pub use error::{CommandError, CommandErrorCode};
pub use handler::{CommandContext, CommandDispatcher, CommandHandler};
pub use outcome::CommandOutcome;
