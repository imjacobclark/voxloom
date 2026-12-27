//! ebook2audiobook and other command-line generators.
//!
//! See [`crate::process::CommandGenerator`]: audiobook generation is delegated to the
//! upstream CLI through a configurable argument template; nothing about its flags is
//! hard-coded here. Example templates live in `config/examples/`.

pub use crate::process::{CommandGenerator, CommandSpec};
