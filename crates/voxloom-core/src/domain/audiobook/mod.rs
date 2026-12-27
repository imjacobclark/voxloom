//! Audiobook Generation context.

use serde::{Deserialize, Serialize};

/// Output container formats Voxloom is willing to publish for audiobooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudiobookFormat {
    M4b,
    Mp3,
    Opus,
}

impl AudiobookFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::M4b => "m4b",
            Self::Mp3 => "mp3",
            Self::Opus => "opus",
        }
    }
}
