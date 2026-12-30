//! Save bookmarks through Linkding's own API. The browser never receives the API token.

use crate::{http::client, url_guard::join};
use serde::Deserialize;
use serde_json::json;
use std::{path::PathBuf, time::Duration};
use tokio::sync::Mutex;
use url::Url;
use voxloom_core::errors::StageError;

pub struct BookmarkClient {
    base: Url,
    token_file: PathBuf,
    http: reqwest::Client,
    save_guard: Mutex<()>,
}

#[derive(Debug, Deserialize)]
pub struct Bookmark {
    pub id: u64,
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub tag_names: Vec<String>,
}

#[derive(Deserialize)]
struct BookmarkCheck {
    bookmark: Option<Bookmark>,
}

impl BookmarkClient {
    pub fn new(base: Url, token_file: PathBuf) -> Result<Self, reqwest::Error> {
        Ok(Self {
            base,
            token_file,
            http: client(Duration::from_secs(45))?,
            save_guard: Mutex::new(()),
        })
    }

    pub async fn check(&self) -> voxloom_core::ports::HealthReport {
        let started = std::time::Instant::now();
        let (ok, detail) = match tokio::fs::read_to_string(&self.token_file).await {
            Ok(token) if !token.trim().is_empty() => match self
                .http
                .get(join(&self.base, "/api/bookmarks/"))
                .query(&[("limit", 1)])
                .header("Authorization", format!("Token {}", token.trim()))
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                Ok(response) => (
                    response.status().is_success(),
                    format!("HTTP {}", response.status().as_u16()),
                ),
                Err(_) => (false, "Linkding API request failed".into()),
            },
            _ => (false, "Linkding API credential unavailable".into()),
        };
        voxloom_core::ports::HealthReport {
            name: "linkding".into(),
            ok,
            detail,
            latency_ms: started.elapsed().as_millis() as u64,
        }
    }

    pub async fn save(&self, url: &str, tags: Vec<String>) -> Result<Bookmark, StageError> {
        let _guard = self.save_guard.lock().await;
        let token = tokio::fs::read_to_string(&self.token_file)
            .await
            .map_err(|_| StageError::retryable("Linkding credential is not available yet"))?;
        let token = token.trim();
        if token.is_empty() {
            return Err(StageError::retryable("Linkding credential is empty"));
        }
        let auth = format!("Token {token}");
        let lookup: BookmarkCheck = self
            .http
            .get(join(&self.base, "/api/bookmarks/check/"))
            .query(&[("url", url)])
            .header("Authorization", &auth)
            .send()
            .await
            .map_err(|_| StageError::retryable("Linkding bookmark lookup failed"))?
            .error_for_status()
            .map_err(|e| {
                StageError::retryable(format!(
                    "Linkding lookup returned {}",
                    e.status().map_or(0, |s| s.as_u16())
                ))
            })?
            .json()
            .await
            .map_err(|_| StageError::retryable("Invalid Linkding bookmark lookup response"))?;
        let response = if let Some(existing) = lookup.bookmark {
            // PATCH preserves the existing title, description, notes and other flags.
            let mut merged = existing.tag_names;
            for tag in tags {
                if !merged.iter().any(|old| old.eq_ignore_ascii_case(&tag)) {
                    merged.push(tag);
                }
            }
            self.http
                .patch(join(
                    &self.base,
                    &format!("/api/bookmarks/{}/", existing.id),
                ))
                .json(&json!({"tag_names": merged}))
        } else {
            // Leave title and description absent so Linkding runs its own metadata loader.
            self.http
                .post(join(&self.base, "/api/bookmarks/"))
                .json(&json!({"url": url, "tag_names": tags}))
        };
        let response = response
            .header("Authorization", auth)
            .send()
            .await
            .map_err(|_| StageError::retryable("Linkding bookmark save failed"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(StageError::retryable(format!(
                "Linkding save returned HTTP {}",
                status.as_u16()
            )));
        }
        response
            .json()
            .await
            .map_err(|_| StageError::retryable("Invalid Linkding bookmark response"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        matchers::{body_json, header, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    #[tokio::test]
    async fn new_bookmarks_are_scraped_and_existing_tags_are_preserved() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let token_file = dir.path().join("token");
        tokio::fs::write(&token_file, "fixture-token")
            .await
            .unwrap();
        let client = BookmarkClient::new(Url::parse(&server.uri()).unwrap(), token_file).unwrap();
        let url = "https://example.org/article?chapter=1";
        Mock::given(method("GET"))
            .and(path("/api/bookmarks/check/"))
            .and(header("Authorization", "Token fixture-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"bookmark":null})))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/bookmarks/"))
            .and(header("Authorization", "Token fixture-token"))
            .and(body_json(json!({"url":url,"tag_names":["reading"]})))
            .respond_with(ResponseTemplate::new(201).set_body_json(
                json!({"id":7,"url":url,"title":"Scraped title","tag_names":["reading"]}),
            ))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            client
                .save(url, vec!["reading".into()])
                .await
                .unwrap()
                .title,
            "Scraped title"
        );
        server.reset().await;
        Mock::given(method("GET")).and(path("/api/bookmarks/check/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"bookmark":{"id":7,"url":url,"title":"Scraped title","tag_names":["reading","existing"]}}))).expect(1).mount(&server).await;
        Mock::given(method("PATCH")).and(path("/api/bookmarks/7/"))
            .and(body_json(json!({"tag_names":["reading","existing","research"]})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":7,"url":url,"title":"Scraped title","tag_names":["reading","existing","research"]}))).expect(1).mount(&server).await;
        let saved = client
            .save(url, vec!["Reading".into(), "research".into()])
            .await
            .unwrap();
        assert_eq!(saved.tag_names, vec!["reading", "existing", "research"]);
    }
}
