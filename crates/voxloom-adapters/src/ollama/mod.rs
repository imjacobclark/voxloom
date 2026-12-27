//! Ollama: local LLM inference.
//!
//! Voxloom talks to Ollama through its OpenAI-compatible API (`<endpoint>/v1`). Voxloom
//! itself only *probes* it; the upstream podcast tooling performs the inference.

use url::Url;
use voxloom_core::ports::ProviderProbe;

use crate::{http::HttpProbe, secret::Secret, url_guard};

/// `endpoint` is the server root, for example `http://127.0.0.1:11434`.
pub fn probe(
    name: &str,
    endpoint: &Url,
    bearer: Option<Secret>,
) -> reqwest::Result<Box<dyn ProviderProbe>> {
    Ok(Box::new(HttpProbe::new(
        name,
        url_guard::join(endpoint, "/v1/models"),
        bearer,
    )?))
}
