//! Book Catalogue context: what books exist and where they came from.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::{bounded_text, slug};
use crate::errors::ValidationError;

/// Stable Voxloom identifier of a book.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BookId(pub Uuid);

impl BookId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
impl Default for BookId {
    fn default() -> Self {
        Self::new()
    }
}
impl std::fmt::Display for BookId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::str::FromStr for BookId {
    type Err = ValidationError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s)
            .map(Self)
            .map_err(|e| ValidationError::Malformed {
                field: "book_id",
                reason: e.to_string(),
            })
    }
}

/// Name of a configured book source (for example `library` or `watch-folder`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SourceName(String);

impl SourceName {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        slug("source", value, 64).map(Self)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for SourceName {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}
impl From<SourceName> for String {
    fn from(v: SourceName) -> Self {
        v.0
    }
}

/// Identifier of a book inside its source system. Opaque to Voxloom.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ExternalId(String);

impl ExternalId {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        bounded_text("external_id", value, 512).map(Self)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for ExternalId {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}
impl From<ExternalId> for String {
    fn from(v: ExternalId) -> Self {
        v.0
    }
}

/// Book title, bounded and free of control characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Title(String);

impl Title {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        bounded_text("title", value, 512).map(Self)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Title {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}
impl From<Title> for String {
    fn from(v: Title) -> Self {
        v.0
    }
}

/// SHA-256 of the ebook file, lowercase hex.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ContentHash(String);

impl ContentHash {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        let ok = value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if ok {
            Ok(Self(value.to_owned()))
        } else {
            Err(ValidationError::Malformed {
                field: "content_hash",
                reason: "expected 64 lowercase hex characters".into(),
            })
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for ContentHash {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}
impl From<ContentHash> for String {
    fn from(v: ContentHash) -> Self {
        v.0
    }
}

/// A book known to Voxloom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub id: BookId,
    pub source: SourceName,
    pub external_id: ExternalId,
    pub title: Title,
    pub authors: Vec<String>,
    /// BCP-47-ish language tag as reported by the source, for example `en`.
    pub language: Option<String>,
    pub content_hash: Option<ContentHash>,
    /// Opaque reference the source can resolve to the ebook file. Never exposed over the API.
    pub file_ref: Option<String>,
    pub discovered_at: DateTime<Utc>,
}

/// Book metadata as reported by a [`crate::ports::BookSource`] before it is assigned an id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredBook {
    pub external_id: ExternalId,
    pub title: Title,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub content_hash: Option<ContentHash>,
    pub file_ref: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_validation() {
        assert!(ContentHash::new(&"a".repeat(64)).is_ok());
        assert!(ContentHash::new(&"A".repeat(64)).is_err());
        assert!(ContentHash::new("abc").is_err());
    }

    #[test]
    fn title_rejects_control_chars_and_blank() {
        assert!(Title::new("  ").is_err());
        assert!(Title::new("a\nb").is_err());
        assert_eq!(Title::new("  A Tale ").unwrap().as_str(), "A Tale");
    }

    #[test]
    fn source_name_is_slug() {
        assert!(SourceName::new("watch-folder").is_ok());
        assert!(SourceName::new("Bad Name").is_err());
        assert!(SourceName::new("../x").is_err());
    }
}
