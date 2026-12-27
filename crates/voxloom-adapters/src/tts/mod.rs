//! Text-to-speech engines (Kokoro, XTTS, Fish Audio S2 Pro, ...).
//!
//! Voxloom does not synthesise speech itself; engines run inside upstream tools or as
//! separate local services. This module probes OpenAI-compatible TTS servers.

use url::Url;
use voxloom_core::ports::ProviderProbe;

use crate::{http::HttpProbe, secret::Secret, url_guard};

/// `endpoint` is the API base including version, for example `http://127.0.0.1:8880/v1`.
pub fn probe(
    name: &str,
    endpoint: &Url,
    bearer: Option<Secret>,
) -> reqwest::Result<Box<dyn ProviderProbe>> {
    Ok(Box::new(HttpProbe::new(
        name,
        url_guard::join(endpoint, "/models"),
        bearer,
    )?))
}
