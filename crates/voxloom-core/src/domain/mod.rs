//! Bounded contexts of Voxloom.

pub mod audiobook;
pub mod catalogue;
pub mod configuration;
pub mod media;
pub mod podcast;
pub mod workflow;

use crate::errors::ValidationError;

/// Validate a bounded, printable, single-line text value.
pub(crate) fn bounded_text(
    field: &'static str,
    value: &str,
    max: usize,
) -> Result<String, ValidationError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::Empty { field });
    }
    if trimmed.chars().count() > max {
        return Err(ValidationError::TooLong { field, max });
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ValidationError::BadCharacters { field });
    }
    Ok(trimmed.to_owned())
}

/// Validate a lowercase slug: `[a-z0-9][a-z0-9._-]*`.
pub(crate) fn slug(
    field: &'static str,
    value: &str,
    max: usize,
) -> Result<String, ValidationError> {
    if value.is_empty() {
        return Err(ValidationError::Empty { field });
    }
    if value.len() > max {
        return Err(ValidationError::TooLong { field, max });
    }
    let mut chars = value.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok = value
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    if !first_ok || !rest_ok {
        return Err(ValidationError::BadCharacters { field });
    }
    Ok(value.to_owned())
}
