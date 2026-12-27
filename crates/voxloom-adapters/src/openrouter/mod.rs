//! OpenRouter and any other OpenAI-compatible hosted API.

use url::Url;
use voxloom_core::ports::ProviderProbe;

use crate::{http::HttpProbe, secret::Secret, url_guard};

/// `endpoint` is the API base including version, for example `https://openrouter.ai/api/v1`.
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
