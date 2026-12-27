//! Podcast Generation context.

use serde::{Deserialize, Serialize};

use crate::domain::bounded_text;
use crate::errors::ValidationError;

/// A named podcast speaker bound to a voice identifier understood by the TTS engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Speaker {
    pub name: String,
    pub voice: String,
}

impl Speaker {
    pub fn new(name: &str, voice: &str) -> Result<Self, ValidationError> {
        Ok(Self {
            name: bounded_text("speaker.name", name, 64)?,
            voice: bounded_text("speaker.voice", voice, 128)?,
        })
    }
}

/// Maximum speakers in one episode; bounds prompt size and TTS cost.
pub const MAX_SPEAKERS: usize = 4;
