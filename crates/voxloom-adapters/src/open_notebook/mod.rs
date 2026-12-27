//! Open Notebook / podcast-creator.
//!
//! Status: **health probe only.** Podcast generation currently runs through the generic
//! command generator (see ADR-0004) wrapping `podcast-creator`. A native HTTP adapter will
//! be added once the Open Notebook REST contract is pinned and covered by contract tests;
//! no endpoints are assumed here.

use url::Url;
use voxloom_core::ports::ProviderProbe;

use crate::{http::HttpProbe, secret::Secret};

/// Probes the root URL of the Open Notebook API.
pub fn probe(
    name: &str,
    endpoint: &Url,
    bearer: Option<Secret>,
) -> reqwest::Result<Box<dyn ProviderProbe>> {
    Ok(Box::new(HttpProbe::new(name, endpoint.clone(), bearer)?))
}
