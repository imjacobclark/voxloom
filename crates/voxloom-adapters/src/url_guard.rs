//! Validation of operator-configured endpoint URLs.
//!
//! Endpoints come only from operator configuration, never from API callers or book
//! content. Private/LAN/loopback hosts are legitimate targets (Ollama, TTS servers), so
//! SSRF defence here is structural: fixed endpoints, no redirects (see [`crate::http`]),
//! no credentials embedded in URLs, and http(s) only.

use thiserror::Error;
use url::Url;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EndpointError {
    #[error("not a valid URL: {0}")]
    Invalid(String),
    #[error("scheme `{0}` is not allowed; use http or https")]
    Scheme(String),
    #[error("URLs must not embed credentials")]
    Credentials,
    #[error("URL has no host")]
    NoHost,
    #[error("URLs must not contain a fragment or query")]
    FragmentOrQuery,
}

pub fn validate_endpoint(raw: &str) -> Result<Url, EndpointError> {
    let url = Url::parse(raw).map_err(|e| EndpointError::Invalid(e.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(EndpointError::Scheme(url.scheme().to_owned()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(EndpointError::Credentials);
    }
    if url.host().is_none() {
        return Err(EndpointError::NoHost);
    }
    if url.fragment().is_some() || url.query().is_some() {
        return Err(EndpointError::FragmentOrQuery);
    }
    Ok(url)
}

/// Join a relative path onto a base endpoint, preserving the base path prefix.
pub fn join(base: &Url, path: &str) -> Url {
    let mut u = base.clone();
    let mut p = u.path().trim_end_matches('/').to_owned();
    p.push('/');
    p.push_str(path.trim_start_matches('/'));
    u.set_path(&p);
    u
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_http_and_https() {
        assert!(validate_endpoint("http://127.0.0.1:11434").is_ok());
        assert!(validate_endpoint("https://example.com/api/v1").is_ok());
    }

    #[test]
    fn rejects_dangerous_forms() {
        assert!(matches!(
            validate_endpoint("file:///etc/passwd"),
            Err(EndpointError::Scheme(_))
        ));
        assert!(matches!(
            validate_endpoint("ftp://example.com"),
            Err(EndpointError::Scheme(_))
        ));
        assert_eq!(
            validate_endpoint("http://user:pw@example.com"),
            Err(EndpointError::Credentials)
        );
        assert_eq!(
            validate_endpoint("http://example.com/?x=1"),
            Err(EndpointError::FragmentOrQuery)
        );
        assert!(validate_endpoint("nonsense").is_err());
    }

    #[test]
    fn join_keeps_prefix() {
        let b = Url::parse("https://example.com/api/v1/").unwrap();
        assert_eq!(
            join(&b, "/models").as_str(),
            "https://example.com/api/v1/models"
        );
        let b = Url::parse("http://example.com").unwrap();
        assert_eq!(join(&b, "ping").as_str(), "http://example.com/ping");
    }
}
