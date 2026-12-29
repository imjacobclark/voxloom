//! Import the complete, cleaned ebook text into a persistent, searchable notebook.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use url::Url;
use voxloom_core::domain::catalogue::{Book, BookId, SourceName};
use voxloom_core::errors::StageError;
use voxloom_core::ports::{BookSource, MediaGenerator, StageContext};

use crate::http::client;
use crate::secret::Secret;
use crate::text::TextExtractor;
use crate::url_guard::join;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotebookLink {
    pub notebook_id: String,
    pub source_id: String,
    pub notebook_url: String,
    pub source_url: String,
}

pub struct NotebookLibrary {
    base: Url,
    public_base: Url,
    key: Option<Secret>,
    source: Arc<dyn BookSource>,
    extractor: TextExtractor,
    work_root: PathBuf,
    links_root: PathBuf,
    http: Client,
    /// Serialize source embedding with media synthesis on shared GPU hardware.
    gate: Mutex<()>,
}

#[derive(Deserialize)]
struct Notebook {
    id: String,
    description: String,
}

#[derive(Deserialize)]
struct Source {
    id: String,
    title: Option<String>,
    #[serde(default)]
    full_text: Option<String>,
    #[serde(default)]
    embedded: bool,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    notebooks: Option<Vec<String>>,
}

impl Source {
    fn ready(&self) -> bool {
        matches!(self.status.as_deref(), None | Some("completed"))
            && self.embedded
            && self
                .full_text
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty())
    }
}

fn error(message: impl Into<String>) -> StageError {
    StageError::retryable(message)
}

fn identity(book: &Book) -> String {
    format!(
        "Voxloom ebook {}:{}",
        book.source.as_str(),
        book.external_id.as_str()
    )
}

fn fingerprint(book: &Book) -> String {
    hex::encode(Sha256::digest(identity(book).as_bytes()))
}

impl NotebookLibrary {
    pub fn new(
        base: Url,
        public_base: Url,
        key: Option<Secret>,
        source: Arc<dyn BookSource>,
        extractor: TextExtractor,
        work_root: PathBuf,
        links_root: PathBuf,
    ) -> reqwest::Result<Self> {
        Ok(Self {
            base,
            public_base,
            key,
            source,
            extractor,
            work_root,
            links_root,
            http: client(Duration::from_secs(3600))?,
            gate: Mutex::new(()),
        })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self.http.request(method, join(&self.base, path));
        if let Some(key) = &self.key {
            request.bearer_auth(key.expose())
        } else {
            request
        }
    }

    async fn send<T: serde::de::DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, StageError> {
        let r = request
            .send()
            .await
            .map_err(|_| error("Open Notebook library request failed"))?;
        if !r.status().is_success() {
            return Err(error(format!(
                "Open Notebook library returned HTTP {}",
                r.status().as_u16()
            )));
        }
        r.json()
            .await
            .map_err(|_| error("unexpected Open Notebook library response"))
    }

    fn cache_path(&self, book: &Book) -> PathBuf {
        self.links_root.join(format!("{}.json", fingerprint(book)))
    }

    pub async fn cached_link(&self, book: &Book) -> Option<NotebookLink> {
        let contents = tokio::fs::read(self.cache_path(book)).await.ok()?;
        serde_json::from_slice(&contents).ok()
    }

    async fn save_link(&self, book: &Book, link: &NotebookLink) -> Result<(), StageError> {
        tokio::fs::create_dir_all(&self.links_root)
            .await
            .map_err(|e| error(e.to_string()))?;
        let path = self.cache_path(book);
        let partial = path.with_extension("partial");
        tokio::fs::write(
            &partial,
            serde_json::to_vec(link).map_err(|e| error(e.to_string()))?,
        )
        .await
        .map_err(|e| error(e.to_string()))?;
        tokio::fs::rename(partial, path)
            .await
            .map_err(|e| error(e.to_string()))
    }

    async fn notebook_for(&self, book: &Book) -> Result<Notebook, StageError> {
        let marker = identity(book);
        let notebooks: Vec<Notebook> = self
            .send(self.request(Method::GET, "/api/notebooks"))
            .await?;
        if let Some(notebook) = notebooks
            .into_iter()
            .find(|n| n.description.lines().next() == Some(marker.as_str()))
        {
            return Ok(notebook);
        }
        self.send(self.request(Method::POST, "/api/notebooks").json(&json!({
            "name": book.title.as_str(),
            "description": format!("{marker}\nImported from the ebook library. Author: {}. The source is shared by Voxloom audiobook and podcast generation.", book.authors.join(", ")),
        }))).await
    }

    async fn get_source(&self, id: &str) -> Result<Option<Source>, StageError> {
        let response = self
            .request(Method::GET, &format!("/api/sources/{id}"))
            .send()
            .await
            .map_err(|_| error("Open Notebook source lookup failed"))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(error(format!(
                "Open Notebook source lookup returned HTTP {}",
                response.status().as_u16()
            )));
        }
        response
            .json()
            .await
            .map(Some)
            .map_err(|_| error("unexpected Open Notebook source response"))
    }

    async fn wait_for_source(&self, id: &str) -> Result<Source, StageError> {
        let deadline = Instant::now() + Duration::from_secs(604800);
        loop {
            match self.get_source(id).await {
                Ok(Some(source)) if source.ready() => return Ok(source),
                Ok(Some(source))
                    if matches!(
                        source.status.as_deref(),
                        Some("failed" | "error" | "canceled" | "cancelled")
                    ) =>
                {
                    return Err(error("Open Notebook ebook processing or embedding failed"));
                }
                Ok(Some(source)) if source.status.as_deref() == Some("completed") => {
                    return Err(error(
                        "Open Notebook ebook processing completed without searchable text",
                    ));
                }
                Ok(None) => return Err(error("Open Notebook ebook source disappeared")),
                _ if Instant::now() >= deadline => {
                    return Err(error(
                        "Open Notebook ebook source did not become searchable",
                    ))
                }
                _ => tokio::time::sleep(Duration::from_secs(5)).await,
            }
        }
    }

    /// Must be called with the generation/source gate held; the same marker
    /// and source title make retries and catalogue backfills idempotent.
    async fn ensure(&self, book: &Book, text: Option<&Path>) -> Result<NotebookLink, StageError> {
        if let Some(link) = self.cached_link(book).await {
            if self
                .get_source(&link.source_id)
                .await?
                .is_some_and(|source| {
                    source.ready()
                        && source
                            .notebooks
                            .as_ref()
                            .is_some_and(|ids| ids.contains(&link.notebook_id))
                })
            {
                return Ok(link);
            }
        }
        let notebook = self.notebook_for(book).await?;
        let title = format!("{} — Ebook source", book.title.as_str());
        let mut url = join(&self.base, "/api/sources");
        url.query_pairs_mut()
            .append_pair("notebook_id", &notebook.id)
            .append_pair("limit", "100");
        let mut query = self.http.get(url);
        if let Some(key) = &self.key {
            query = query.bearer_auth(key.expose());
        }
        let sources: Vec<Source> = self.send(query).await?;
        let existing = sources
            .into_iter()
            .find(|source| source.title.as_deref() == Some(title.as_str()));
        let source_id = if let Some(source) = existing {
            if matches!(
                source.status.as_deref(),
                Some("failed" | "error" | "canceled" | "cancelled")
            ) || (!source.embedded
                && matches!(source.status.as_deref(), None | Some("completed")))
            {
                let response = self
                    .request(Method::POST, &format!("/api/sources/{}/retry", source.id))
                    .send()
                    .await
                    .map_err(|_| error("Open Notebook source retry failed"))?;
                if !response.status().is_success() {
                    return Err(error("Open Notebook could not retry the ebook source"));
                }
            }
            source.id
        } else {
            let scratch = self
                .work_root
                .join(".notebook-import")
                .join(fingerprint(book));
            let owned_text;
            let text_path = if let Some(path) = text {
                path
            } else {
                let input = scratch.join("input");
                tokio::fs::create_dir_all(&input)
                    .await
                    .map_err(|e| error(e.to_string()))?;
                let filename = self.source.fetch(book, &input).await?;
                owned_text = self
                    .extractor
                    .extract(&input.join(filename), &scratch)
                    .await?
                    .book;
                &owned_text
            };
            let bytes = tokio::fs::read(text_path)
                .await
                .map_err(|e| error(e.to_string()))?;
            if bytes.is_empty() {
                return Err(StageError::permanent(
                    "ebook has no extractable text for Open Notebook",
                ));
            }
            let part = Part::bytes(bytes)
                .file_name("ebook.txt")
                .mime_str("text/plain")
                .map_err(|e| error(e.to_string()))?;
            let form = Form::new()
                .text("type", "upload")
                .text("notebooks", json!([notebook.id]).to_string())
                .text("title", title)
                .text("embed", "true")
                .text("async_processing", "true")
                .text("delete_source", "false")
                .part("file", part);
            let source: Source = self
                .send(self.request(Method::POST, "/api/sources").multipart(form))
                .await?;
            if text.is_none() {
                let _ = tokio::fs::remove_dir_all(&scratch).await;
            }
            source.id
        };
        let source = self.wait_for_source(&source_id).await?;
        if !source
            .notebooks
            .as_ref()
            .is_some_and(|ids| ids.contains(&notebook.id))
        {
            return Err(error(
                "Open Notebook ebook source is not linked to its notebook",
            ));
        }
        let link = NotebookLink {
            notebook_url: join(&self.public_base, &format!("/notebooks/{}", notebook.id))
                .to_string(),
            source_url: join(&self.public_base, &format!("/sources/{}", source.id)).to_string(),
            notebook_id: notebook.id,
            source_id: source.id,
        };
        self.save_link(book, &link).await?;
        tracing::info!(book = %book.id, "ebook source linked and embedded in Open Notebook");
        Ok(link)
    }

    /// Backfill all ebooks in the source library, even those with existing audiobooks.
    pub async fn sync_all(&self) -> Result<(), StageError> {
        let source_name = SourceName::new(self.source.name())
            .map_err(|e| StageError::permanent(e.to_string()))?;
        for found in self.source.discover_for_notebooks().await? {
            let book = Book {
                id: BookId::new(),
                source: source_name.clone(),
                external_id: found.external_id,
                title: found.title,
                authors: found.authors,
                language: found.language,
                content_hash: found.content_hash,
                file_ref: found.file_ref,
                discovered_at: chrono::Utc::now(),
            };
            if self.cached_link(&book).await.is_some() {
                continue;
            }
            let _guard = self.gate.lock().await;
            if let Err(e) = self.ensure(&book, None).await {
                tracing::warn!(book = %book.id, error = %e.message, "ebook notebook import failed; will retry on next sync");
            }
        }
        Ok(())
    }
}

/// Wrap both audiobook and podcast generators so they share one searchable source.
pub struct LinkedGenerator {
    pub inner: Arc<dyn MediaGenerator>,
    pub library: Arc<NotebookLibrary>,
    pub work_root: PathBuf,
}

impl LinkedGenerator {
    async fn link(&self, ctx: &mut StageContext<'_>) -> Result<(), StageError> {
        let text = ctx
            .checkpoint
            .get("text")
            .map(|path| self.work_root.join(ctx.job.id.to_string()).join(path));
        let link = self.library.ensure(ctx.book, text.as_deref()).await?;
        ctx.checkpoint.set("notebook_id", link.notebook_id);
        ctx.checkpoint.set("notebook_source_id", link.source_id);
        ctx.checkpoint.set("notebook_url", link.notebook_url);
        ctx.checkpoint.set("notebook_source_url", link.source_url);
        Ok(())
    }
}

#[async_trait]
impl MediaGenerator for LinkedGenerator {
    async fn extract(&self, mut ctx: StageContext<'_>) -> Result<(), StageError> {
        self.inner
            .extract(StageContext {
                job: ctx.job,
                book: ctx.book,
                profile: ctx.profile,
                checkpoint: &mut *ctx.checkpoint,
            })
            .await?;
        let _guard = self.library.gate.lock().await;
        self.link(&mut ctx).await
    }
    async fn generate(&self, mut ctx: StageContext<'_>) -> Result<(), StageError> {
        let _guard = self.library.gate.lock().await;
        self.link(&mut ctx).await?;
        self.inner.generate(ctx).await
    }
    async fn validate(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        self.inner.validate(ctx).await
    }
}
