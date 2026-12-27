//! Shared HTTP client construction and a generic health probe.

use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::{redirect::Policy, Client};
use url::Url;
use voxloom_core::ports::{HealthReport, ProviderProbe};

use crate::secret::Secret;

/// Client that never follows redirects (SSRF hardening) and always has timeouts.
pub fn client(timeout: Duration) -> reqwest::Result<Client> {
    Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .user_agent(concat!("voxloom/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// `GET url` and report whether it answered 2xx.
pub struct HttpProbe {
    name: String,
    url: Url,
    bearer: Option<Secret>,
    client: Client,
}

impl HttpProbe {
    pub fn new(name: impl Into<String>, url: Url, bearer: Option<Secret>) -> reqwest::Result<Self> {
        Ok(Self {
            name: name.into(),
            url,
            bearer,
            client: client(Duration::from_secs(5))?,
        })
    }
}

#[async_trait]
impl ProviderProbe for HttpProbe {
    fn name(&self) -> &str {
        &self.name
    }

    async fn check(&self) -> HealthReport {
        let started = Instant::now();
        let mut req = self.client.get(self.url.clone());
        if let Some(t) = &self.bearer {
            req = req.bearer_auth(t.expose());
        }
        let (ok, detail) = match req.send().await {
            Ok(r) if r.status().is_success() => (true, format!("HTTP {}", r.status().as_u16())),
            Ok(r) => (false, format!("HTTP {}", r.status().as_u16())),
            // Error text can contain the URL but never headers; URLs carry no credentials (url_guard).
            Err(e) if e.is_timeout() => (false, "timed out".to_owned()),
            Err(e) if e.is_connect() => (false, "connection failed".to_owned()),
            Err(_) => (false, "request failed".to_owned()),
        };
        HealthReport {
            name: self.name.clone(),
            ok,
            detail,
            latency_ms: started.elapsed().as_millis() as u64,
        }
    }
}
