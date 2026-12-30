//! BookOrbit (<https://github.com/bookorbit/bookorbit>) as a [`BookSource`].
//!
//! BookOrbit is AGPL-3.0 licensed. Voxloom only talks to it over its public HTTP API and neither
//! links against nor copies any of its code.
//!
//! Documented surface used (BookOrbit `docs/API_KEYS.md` and `packages/types`):
//! * Auth: an API key (`bok_...`) as `Authorization: Bearer`. Read-only keys limited to chosen
//!   libraries are sufficient and recommended.
//! * `POST /api/v1/libraries/{id}/books` — paged book query; body `{sort, pagination:{page(0-based),size<=200}}`,
//!   response `{items: BookCard[], total, page, size}`. Permitted for read-only keys.
//! * `GET /api/v1/books/files/{fileId}/download` — the ebook file (needs the download permission).
//! * `GET /api/v1/auth/me` — credential check, used as the health probe.
//!
//! There is **no webhook** mechanism, so new books are detected by polling. Writing generated
//! media back into BookOrbit (`POST /api/v1/books/{id}/files`) is deliberately not used because its
//! multipart contract is not pinned; the link to the Audiobookshelf item is recorded by Voxloom instead.
//! Re-validate against the target server's `/api/docs-json` before relying on new fields.

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use url::Url;
use voxloom_core::domain::catalogue::{Book, DiscoveredBook, ExternalId, Title};
use voxloom_core::errors::StageError;
use voxloom_core::ports::{BookSource, ProviderProbe};

use crate::folder_source::EBOOK_EXTENSIONS;
use crate::http::{client, HttpProbe};
use crate::secret::Secret;
use crate::url_guard::join;

const PAGE_SIZE: u32 = 100;
const MAX_PAGES: u32 = 2_000;
const AUDIO_FORMATS: [&str; 7] = ["m4b", "m4a", "mp3", "opus", "ogg", "flac", "wav"];

#[derive(Debug, Deserialize)]
struct BooksPage {
    #[serde(default)]
    items: Vec<BookCard>,
    #[serde(default)]
    total: u64,
}

#[derive(Debug, Deserialize)]
struct BookCard {
    id: u64,
    title: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    language: Option<String>,
    #[serde(default)]
    files: Vec<FileRef>,
    #[serde(default, rename = "linkedBooks")]
    linked_books: Vec<LinkedBook>,
}

#[derive(Debug, Deserialize)]
struct LinkedBook {
    #[serde(default)]
    formats: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct FileRef {
    id: u64,
    format: Option<String>,
}

#[derive(Clone)]
pub struct BookOrbitSource {
    name: String,
    base: Url,
    key: Secret,
    library_ids: Vec<u64>,
    skip_if_audiobook: bool,
    max_bytes: u64,
    http: Client,
}

impl BookOrbitSource {
    pub fn new(
        name: impl Into<String>,
        base: Url,
        key: Secret,
        library_ids: Vec<u64>,
        skip_if_audiobook: bool,
        max_bytes: u64,
    ) -> reqwest::Result<Self> {
        Ok(Self {
            name: name.into(),
            base,
            key,
            library_ids,
            skip_if_audiobook,
            max_bytes,
            http: client(Duration::from_secs(300))?,
        })
    }

    pub fn probe(base: &Url, key: Secret) -> reqwest::Result<Box<dyn ProviderProbe>> {
        Ok(Box::new(HttpProbe::new(
            "bookorbit",
            join(base, "/api/v1/auth/me"),
            Some(key),
        )?))
    }

    pub fn paste_library(&self) -> u64 { self.library_ids[0] }

    pub async fn paste_verified(&self, id: u64, marker: &str) -> Result<bool, StageError> {
        let response = self.http.get(join(&self.base, &format!("/api/v1/books/{id}")))
            .bearer_auth(self.key.expose()).send().await.map_err(http_err)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND { return Ok(false); }
        if !response.status().is_success() { return Err(status_err(response.status())); }
        let value: serde_json::Value = response.json().await.map_err(http_err)?;
        Ok(value["description"].as_str().is_some_and(|s| s.contains(marker)) &&
           value["files"].as_array().is_some_and(|files| files.iter().any(|f| f["format"] == "epub")))
    }

    pub async fn recover_paste(&self, marker: &str, filename: &str) -> Result<Option<u64>, StageError> {
        let lib = self.paste_library();
        let mut found = None;
        for page in 0..MAX_PAGES {
            let response = self.http.post(join(&self.base, &format!("/api/v1/libraries/{lib}/books")))
                .bearer_auth(self.key.expose()).json(&json!({"pagination":{"page":page,"size":PAGE_SIZE}}))
                .send().await.map_err(http_err)?;
            if !response.status().is_success() { return Err(status_err(response.status())); }
            let books: BooksPage = response.json().await.map_err(http_err)?;
            for book in &books.items {
                if Self::pick_ebook(book, false).is_none() { continue; }
                let detail = self.http.get(join(&self.base, &format!("/api/v1/books/{}",book.id))).bearer_auth(self.key.expose()).send().await.map_err(http_err)?;
                if detail.status() == reqwest::StatusCode::NOT_FOUND { continue; }
                if !detail.status().is_success() { return Err(status_err(detail.status())); }
                let value: serde_json::Value = detail.json().await.map_err(http_err)?;
                let owns = value["description"].as_str().is_some_and(|s|s.contains(marker));
                let pending = value["files"].as_array().is_some_and(|files|files.iter().any(|f| f["format"] == "epub" && f["filename"] == filename));
                if owns || pending {
                    if found.is_some() { return Err(StageError::permanent("Multiple EPUBs match pasted text provenance")); }
                    found = Some(book.id);
                }
            }
            if books.items.len() < PAGE_SIZE as usize { break; }
        }
        Ok(found)
    }

    pub async fn upload_paste(&self, path: &Path) -> Result<u64, StageError> {
        let bytes = tokio::fs::read(path).await.map_err(|_| StageError::retryable("Cannot read prepared EPUB"))?;
        let filename = path.file_name().and_then(|v| v.to_str()).ok_or_else(|| StageError::permanent("Invalid EPUB filename"))?;
        let part = reqwest::multipart::Part::bytes(bytes).file_name(filename.to_owned())
            .mime_str("application/epub+zip").map_err(http_err)?;
        let response = self.http.post(join(&self.base, &format!("/api/v1/libraries/{}/upload", self.paste_library())))
            .bearer_auth(self.key.expose()).multipart(reqwest::multipart::Form::new().part("file", part))
            .send().await.map_err(http_err)?;
        if !response.status().is_success() { return Err(status_err(response.status())); }
        let value: serde_json::Value = response.json().await.map_err(http_err)?;
        value["bookId"].as_u64().ok_or_else(|| StageError::retryable("BookOrbit upload returned no book ID"))
    }

    fn pick_ebook(card: &BookCard, skip_if_audiobook: bool) -> Option<&FileRef> {
        let fmt = |f: &FileRef| f.format.as_deref().map(str::to_ascii_lowercase);
        if skip_if_audiobook
            && (card
                .files
                .iter()
                .any(|f| fmt(f).is_some_and(|x| AUDIO_FORMATS.contains(&x.as_str())))
                || card
                    .linked_books
                    .iter()
                    .flat_map(|book| &book.formats)
                    .any(|format| AUDIO_FORMATS.contains(&format.to_ascii_lowercase().as_str())))
        {
            return None;
        }
        card.files
            .iter()
            .find(|f| fmt(f).is_some_and(|x| EBOOK_EXTENSIONS.contains(&x.as_str())))
    }
}

fn http_err(e: reqwest::Error) -> StageError {
    StageError::retryable(format!(
        "bookorbit request failed: {}",
        if e.is_timeout() {
            "timeout"
        } else if e.is_connect() {
            "connection error"
        } else {
            "request error"
        }
    ))
}

fn status_err(s: reqwest::StatusCode) -> StageError {
    match s.as_u16() {
        401 => StageError::permanent("bookorbit rejected the API key (expired or revoked?)"),
        403 => {
            StageError::permanent("bookorbit API key lacks a required permission or library access")
        }
        404 => StageError::permanent("bookorbit resource not found"),
        429 => StageError::retryable("bookorbit rate limited the request"),
        c => StageError::retryable(format!("bookorbit returned HTTP {c}")),
    }
}

#[async_trait]
impl BookSource for BookOrbitSource {
    fn name(&self) -> &str {
        &self.name
    }

    async fn discover_for_notebooks(&self) -> Result<Vec<DiscoveredBook>, StageError> {
        let mut all_ebooks = self.clone();
        all_ebooks.skip_if_audiobook = false;
        all_ebooks.discover().await
    }

    async fn discover(&self) -> Result<Vec<DiscoveredBook>, StageError> {
        let mut out = Vec::new();
        for lib in &self.library_ids {
            let url = join(&self.base, &format!("/api/v1/libraries/{lib}/books"));
            let mut seen = 0u64;
            for page in 0..MAX_PAGES {
                let body = json!({
                    "sort": [{"field": "addedAt", "dir": "desc"}],
                    "pagination": {"page": page, "size": PAGE_SIZE},
                });
                let resp = self
                    .http
                    .post(url.clone())
                    .bearer_auth(self.key.expose())
                    .json(&body)
                    .send()
                    .await
                    .map_err(http_err)?;
                if !resp.status().is_success() {
                    return Err(status_err(resp.status()));
                }
                let parsed: BooksPage = resp
                    .json()
                    .await
                    .map_err(|_| StageError::permanent("unexpected bookorbit response shape"))?;
                let n = parsed.items.len() as u64;
                for card in &parsed.items {
                    let Some(file) = Self::pick_ebook(card, self.skip_if_audiobook) else {
                        continue;
                    };
                    let title = card
                        .title
                        .clone()
                        .unwrap_or_else(|| format!("Untitled {}", card.id));
                    let (Ok(external_id), Ok(title)) = (
                        ExternalId::new(&format!("{lib}:{}", card.id)),
                        Title::new(&title),
                    ) else {
                        continue;
                    };
                    out.push(DiscoveredBook {
                        external_id,
                        title,
                        authors: card.authors.iter().take(16).cloned().collect(),
                        language: card.language.clone().filter(|l| l.len() <= 16),
                        content_hash: None,
                        file_ref: Some(format!("{}:{}", card.id, file.id)),
                    });
                }
                seen += n;
                if n < PAGE_SIZE as u64 || seen >= parsed.total {
                    break;
                }
            }
        }
        Ok(out)
    }

    async fn fetch(&self, book: &Book, dest_dir: &Path) -> Result<String, StageError> {
        let file_ref = book
            .file_ref
            .as_deref()
            .ok_or_else(|| StageError::permanent("book has no file reference"))?;
        // `<bookId>:<fileId>`; only digits are accepted so nothing attacker-controlled reaches the URL path.
        let file_id = file_ref
            .split_once(':')
            .map(|(_, f)| f)
            .filter(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| StageError::permanent("malformed file reference"))?;
        let url = join(
            &self.base,
            &format!("/api/v1/books/files/{file_id}/download"),
        );
        let mut resp = self
            .http
            .get(url)
            .bearer_auth(self.key.expose())
            .send()
            .await
            .map_err(http_err)?;
        if !resp.status().is_success() {
            return Err(status_err(resp.status()));
        }
        if resp.content_length().is_some_and(|l| l > self.max_bytes) {
            return Err(StageError::permanent(
                "ebook exceeds the configured size limit",
            ));
        }
        // Format comes from our own catalogue discovery, not from the response; re-derive a safe extension.
        let ext = resp
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('.').next())
            .map(|e| {
                e.trim_matches(|c: char| !c.is_ascii_alphanumeric())
                    .to_ascii_lowercase()
            })
            .filter(|e| EBOOK_EXTENSIONS.contains(&e.as_str()))
            .unwrap_or_else(|| "epub".to_owned());
        let name = format!("input.{ext}");
        let tmp = dest_dir.join(format!("{name}.part"));
        let mut f = tokio::fs::File::create(&tmp)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        let mut total = 0u64;
        while let Some(chunk) = resp.chunk().await.map_err(http_err)? {
            total += chunk.len() as u64;
            if total > self.max_bytes {
                drop(f);
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(StageError::permanent(
                    "ebook exceeds the configured size limit",
                ));
            }
            f.write_all(&chunk)
                .await
                .map_err(|e| StageError::retryable(e.to_string()))?;
        }
        f.flush()
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        drop(f);
        tokio::fs::rename(&tmp, dest_dir.join(&name))
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        Ok(name)
    }
}
