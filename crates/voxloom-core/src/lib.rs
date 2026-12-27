//! `voxloom-core`: domain model and application services for Voxloom.
//!
//! This crate has no dependency on HTTP frameworks, databases or any external
//! application. Everything it needs from the outside world is expressed as a
//! trait in [`ports`] and implemented in `voxloom-adapters`.

pub mod application;
pub mod domain;
pub mod errors;
pub mod events;
pub mod ports;

pub use errors::{CoreError, RepoError, StageError, TransitionError, ValidationError};
