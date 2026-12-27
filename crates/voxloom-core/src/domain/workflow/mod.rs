//! Workflow Orchestration context.
//!
//! A [`Job`] moves through an explicit state machine:
//!
//! ```text
//! Discovered → Queued → Extracting → Generating → Validating → Publishing → Completed
//!                 ▲          │ any active state
//!                 │          ▼
//!                 └──── Failed (retryable) ;  Cancelled from any non-completed state
//! ```
//!
//! All transitions go through [`Job::apply`], which is pure and unit/property tested.

mod job;
mod retry;

pub use job::{Checkpoint, Failure, IdempotencyKey, Job, JobCommand, JobId, JobKind, JobState};
pub use retry::RetryPolicy;
