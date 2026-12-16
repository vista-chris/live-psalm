//! Authoritative application core.
//!
//! The core owns initialization, the lifecycle state machine, subsystem
//! registration, configuration loading, storage, the typed command handler
//! registry, event publication and graceful shutdown. It is UI-agnostic: the
//! Slint application talks to it through [`CoreHandle`] using in-process
//! channels only.

mod bootstrap;
mod command;
mod error;
mod host;
mod subsystem;

pub use command::CoreHandle;
pub use error::CoreError;
pub use host::{CoreHost, CoreOptions, ShutdownReport};
