//! Model Configuration context: profiles and processing windows.

use serde::{Deserialize, Serialize};

use crate::domain::{
    bounded_text,
    podcast::{Speaker, MAX_SPEAKERS},
    slug,
};
use crate::errors::ValidationError;

/// Identifier of a generation profile.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProfileId(String);

impl ProfileId {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        slug("profile_id", value, 64).map(Self)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for ProfileId {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}
impl From<ProfileId> for String {
    fn from(v: ProfileId) -> Self {
        v.0
    }
}
impl std::fmt::Display for ProfileId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKind {
    Audiobook,
    Podcast,
    Research,
}

/// A named, reusable choice of language, models and voices.
///
/// Profiles refer to providers **by name**. Endpoint URLs live only in operator
/// configuration, so API callers can never point Voxloom at arbitrary hosts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub kind: ProfileKind,
    pub name: String,
    pub language: String,
    /// Name of a configured TTS provider, if the profile pins one.
    pub tts_provider: Option<String>,
    pub tts_voice: Option<String>,
    /// Name of a configured LLM provider (podcast profiles).
    pub llm_provider: Option<String>,
    pub llm_model: Option<String>,
    pub speakers: Vec<Speaker>,
}

impl Profile {
    pub fn validate(&self) -> Result<(), ValidationError> {
        bounded_text("name", &self.name, 128)?;
        bounded_text("language", &self.language, 16)?;
        for (field, v) in [
            ("tts_provider", &self.tts_provider),
            ("tts_voice", &self.tts_voice),
            ("llm_provider", &self.llm_provider),
            ("llm_model", &self.llm_model),
        ] {
            if let Some(v) = v {
                bounded_text(field, v, 128)?;
            }
        }
        if self.speakers.len() > MAX_SPEAKERS {
            return Err(ValidationError::TooLong {
                field: "speakers",
                max: MAX_SPEAKERS,
            });
        }
        if self.kind == ProfileKind::Podcast && self.speakers.len() == 1 {
            return Err(ValidationError::Malformed {
                field: "speakers",
                reason:
                    "a conversational podcast needs at least two speakers (or none to use defaults)"
                        .into(),
            });
        }
        Ok(())
    }
}

/// Daily UTC window in which new work may be claimed. `start == end` means always.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessingWindow {
    pub start_hour: u8,
    pub end_hour: u8,
}

impl ProcessingWindow {
    pub const ALWAYS: Self = Self {
        start_hour: 0,
        end_hour: 0,
    };

    pub fn new(start_hour: u8, end_hour: u8) -> Result<Self, ValidationError> {
        if start_hour > 23 || end_hour > 24 {
            return Err(ValidationError::Malformed {
                field: "window",
                reason: "hours must be within 0..=24".into(),
            });
        }
        Ok(Self {
            start_hour,
            end_hour,
        })
    }

    pub fn contains_hour(&self, hour: u8) -> bool {
        if self.start_hour == self.end_hour {
            return true;
        }
        if self.start_hour < self.end_hour {
            hour >= self.start_hour && hour < self.end_hour
        } else {
            hour >= self.start_hour || hour < self.end_hour
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_wraps_midnight() {
        let w = ProcessingWindow::new(22, 6).unwrap();
        assert!(w.contains_hour(23));
        assert!(w.contains_hour(3));
        assert!(!w.contains_hour(12));
        assert!(ProcessingWindow::ALWAYS.contains_hour(12));
    }
}
