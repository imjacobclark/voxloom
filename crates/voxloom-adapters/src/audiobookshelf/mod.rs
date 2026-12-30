//! Audiobookshelf: publishing audiobooks and podcasts, and health probing.
//!
//! API surface used (Audiobookshelf server API, bearer API token):
//! * `GET  /ping` — liveness.
//! * `POST /api/upload` — multipart upload with fields `title`, `author`, `library`, `folder`.
//! * `POST /api/libraries/{id}/scan` — trigger a scan so the item appears promptly.
//! * `GET  /api/libraries/{id}/search?q=` — locate the created item for linking.
//!
//! These calls are covered by wiremock contract tests; they must be re-validated against the
//! pinned Audiobookshelf version before each release (see `docs/operations/upstream-validation.md`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::{Body, Client, StatusCode};
use serde_json::{json, Value};
use tokio_util::io::ReaderStream;
use url::Url;
use voxloom_core::domain::media::{PodcastEpisodeMetadata, PublishedMedia};
use voxloom_core::errors::StageError;
use voxloom_core::ports::{MediaPublisher, ProviderProbe, StageContext};

use crate::http::{client, HttpProbe};
use crate::process::AUDIO_EXTENSIONS;
use crate::secret::Secret;
use crate::url_guard::join;

const IMAGE_EXTENSIONS: [&str; 3] = ["jpg", "jpeg", "png"];

#[derive(Debug, Clone)]
pub struct AbsTarget {
    pub library_id: String,
    pub folder_id: String,
}

pub struct AudiobookshelfPublisher {
    base: Url,
    token: Secret,
    audiobooks: AbsTarget,
    podcasts: AbsTarget,
    work_root: PathBuf,
    http: Client,
    /// Public URL base for links into the Audiobookshelf UI, if different from `base`.
    public_base: Option<Url>,
}

impl AudiobookshelfPublisher {
    pub fn new(
        base: Url,
        token: Secret,
        audiobooks: AbsTarget,
        podcasts: AbsTarget,
        work_root: PathBuf,
        public_base: Option<Url>,
    ) -> reqwest::Result<Self> {
        Ok(Self {
            base,
            token,
            audiobooks,
            podcasts,
            work_root,
            http: client(Duration::from_secs(6 * 3600))?,
            public_base,
        })
    }

    pub fn probe(base: &Url, token: Option<Secret>) -> reqwest::Result<Box<dyn ProviderProbe>> {
        Ok(Box::new(HttpProbe::new(
            "audiobookshelf",
            join(base, "/ping"),
            token,
        )?))
    }

    async fn upload_files(&self, dir: &Path) -> Result<Vec<PathBuf>, StageError> {
        let mut files = Vec::new();
        let mut rd = tokio::fs::read_dir(dir)
            .await
            .map_err(|e| StageError::retryable(format!("reading output: {e}")))?;
        while let Some(e) = rd
            .next_entry()
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?
        {
            let ft = e
                .file_type()
                .await
                .map_err(|e| StageError::retryable(e.to_string()))?;
            let p = e.path();
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if ft.is_file()
                && !ft.is_symlink()
                && (AUDIO_EXTENSIONS.contains(&ext.as_str())
                    || IMAGE_EXTENSIONS.contains(&ext.as_str()))
            {
                files.push(p);
            }
        }
        files.sort();
        if !files.iter().any(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| AUDIO_EXTENSIONS.contains(&x.to_ascii_lowercase().as_str()))
        }) {
            return Err(StageError::permanent(
                "nothing to publish: no audio files in output",
            ));
        }
        Ok(files)
    }

    /// Find the item id of a freshly published title, if Audiobookshelf already lists it.
    pub async fn find_item(
        &self,
        library_id: &str,
        title: &str,
    ) -> Result<Option<String>, StageError> {
        let folder_title = upload_folder_title(title);
        for query in
            std::iter::once(folder_title.as_str()).chain((folder_title != title).then_some(title))
        {
            let mut url = join(&self.base, &format!("/api/libraries/{library_id}/search"));
            url.query_pairs_mut().append_pair("q", query);
            let resp = self
                .http
                .get(url)
                .bearer_auth(self.token.expose())
                .send()
                .await
                .map_err(map_req)?;
            if !resp.status().is_success() {
                continue;
            }
            let v: Value = resp.json().await.map_err(map_req)?;
            let item_id = ["book", "podcast"]
                .into_iter()
                .filter_map(|group| v.get(group).and_then(Value::as_array))
                .flatten()
                .filter_map(|entry| entry.get("libraryItem"))
                .find(|item| {
                    let item_title = item
                        .pointer("/media/metadata/title")
                        .and_then(Value::as_str);
                    let folder = item
                        .get("path")
                        .and_then(Value::as_str)
                        .and_then(|path| path.rsplit(['/', '\\']).next());
                    item.get("libraryId").and_then(Value::as_str) == Some(library_id)
                        && (item_title == Some(title)
                            || item_title == Some(folder_title.as_str())
                            || folder == Some(folder_title.as_str()))
                })
                .and_then(|item| item.get("id").and_then(Value::as_str))
                .map(str::to_owned);
            if item_id.is_some() {
                return Ok(item_id);
            }
        }
        Ok(None)
    }

    async fn patch(&self, path: &str, body: &Value) -> Result<(), StageError> {
        let response = self
            .http
            .patch(join(&self.base, path))
            .bearer_auth(self.token.expose())
            .json(body)
            .send()
            .await
            .map_err(map_req)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Err(StageError::retryable(
                "Audiobookshelf item or episode is not indexed yet",
            ));
        }
        if !response.status().is_success() {
            return Err(map_status(response.status()));
        }
        Ok(())
    }

    async fn enrich_podcast(
        &self,
        item_id: &str,
        target: &AbsTarget,
        ctx: &StageContext<'_>,
        episodes: &[PodcastEpisodeMetadata],
    ) -> Result<(), StageError> {
        let mut url = join(&self.base, &format!("/api/items/{item_id}"));
        url.query_pairs_mut().append_pair("expanded", "1");
        let response = self
            .http
            .get(url)
            .bearer_auth(self.token.expose())
            .send()
            .await
            .map_err(map_req)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Err(StageError::retryable(
                "Audiobookshelf podcast item is not indexed yet",
            ));
        }
        if !response.status().is_success() {
            return Err(map_status(response.status()));
        }
        let item: Value = response.json().await.map_err(map_req)?;
        if item.get("mediaType").and_then(Value::as_str) != Some("podcast")
            || item.get("libraryId").and_then(Value::as_str) != Some(target.library_id.as_str())
        {
            return Err(StageError::retryable(
                "Audiobookshelf did not return the expected podcast item",
            ));
        }
        let indexed = item
            .pointer("/media/episodes")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                StageError::retryable("Audiobookshelf podcast episodes are not indexed yet")
            })?;
        let published = chrono::Utc::now();
        for (index, episode) in episodes.iter().enumerate() {
            let indexed_episode = indexed
                .iter()
                .find(|entry| {
                    entry
                        .pointer("/audioFile/metadata/filename")
                        .and_then(Value::as_str)
                        == Some(episode.filename.as_str())
                })
                .ok_or_else(|| {
                    StageError::retryable(
                        "Audiobookshelf has not indexed a generated podcast audio file",
                    )
                })?;
            let episode_id = indexed_episode
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| StageError::retryable("Audiobookshelf episode has no identifier"))?;
            self.patch(
                &format!("/api/podcasts/{item_id}/episode/{episode_id}"),
                &json!({
                    "title": episode.title,
                    "subtitle": "Voxloom content discussion",
                    "description": show_notes(ctx.book.title.as_str(), &episode.topics, ctx.checkpoint.get("notebook_url")),
                    "episode": (index + 1).to_string(),
                    "episodeType": "full",
                    "pubDate": published.to_rfc2822(),
                    "publishedAt": published.timestamp_millis(),
                }),
            )
            .await?;
        }
        let topics: Vec<String> = episodes
            .iter()
            .flat_map(|episode| episode.topics.iter().cloned())
            .take(32)
            .collect();
        let mut metadata = json!({
            "title": if ctx.job.kind == voxloom_core::domain::workflow::JobKind::PodcastSeries { format!("{} (Podcast Series)", ctx.book.title.as_str()) } else { format!("{} (Podcast)", ctx.book.title.as_str()) },
            "author": ctx.book.authors.join(", "),
            "description": show_notes(ctx.book.title.as_str(), &topics, ctx.checkpoint.get("notebook_url")),
        });
        if let Some(language) = &ctx.book.language {
            metadata["language"] = json!(language);
        }
        self.patch(
            &format!("/api/items/{item_id}/media"),
            &json!({"metadata": metadata}),
        )
        .await
    }
}

/// Match the directory title produced by Audiobookshelf's upload sanitization.
fn upload_folder_title(title: &str) -> String {
    let replaced = title.replacen(':', " - ", 1);
    let cleaned: String = replaced
        .chars()
        .filter(|c| !c.is_control() && !['/', '?', '<', '>', '\\', ':', '*', '|', '"'].contains(c))
        .collect();
    let cleaned = cleaned
        .trim_end_matches(['.', ' '])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut units = 0;
    cleaned
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 127
        })
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn show_notes(title: &str, topics: &[String], notebook_url: Option<&str>) -> String {
    let mut notes = format!(
        "<p>A source-grounded discussion of {}.</p>",
        escape_html(title)
    );
    if !topics.is_empty() {
        notes.push_str("<p>Topics covered:</p><ul>");
        for topic in topics {
            notes.push_str(&format!("<li>{}</li>", escape_html(topic)));
        }
        notes.push_str("</ul>");
    }
    if let Some(url) = notebook_url {
        notes.push_str(&format!(
            "<p><a href=\"{}\">Open source notebook</a></p>",
            escape_html(url).replace('"', "&quot;")
        ));
    }
    notes
}

fn map_req(e: reqwest::Error) -> StageError {
    // Network-level problems are transient by nature. The message never includes headers.
    StageError::retryable(format!(
        "audiobookshelf request failed: {}",
        if e.is_timeout() {
            "timeout"
        } else if e.is_connect() {
            "connection error"
        } else {
            "request error"
        }
    ))
}

fn map_status(s: StatusCode) -> StageError {
    match s.as_u16() {
        401 | 403 => StageError::permanent("audiobookshelf rejected the API token"),
        400 | 404 | 413 | 422 => StageError::permanent(format!(
            "audiobookshelf refused the upload (HTTP {})",
            s.as_u16()
        )),
        _ => StageError::retryable(format!("audiobookshelf returned HTTP {}", s.as_u16())),
    }
}

#[async_trait]
impl MediaPublisher for AudiobookshelfPublisher {
    fn name(&self) -> &str {
        "audiobookshelf"
    }

    async fn publish(&self, ctx: StageContext<'_>) -> Result<PublishedMedia, StageError> {
        use voxloom_core::domain::workflow::JobKind;
        let target = match ctx.job.kind {
            JobKind::Audiobook => &self.audiobooks,
            JobKind::Podcast | JobKind::PodcastSeries => &self.podcasts,
            JobKind::Research => return Err(StageError::permanent("Research has no audio to publish")),
        };
        let out_dir = self
            .work_root
            .join(ctx.job.id.to_string())
            .join(ctx.checkpoint.get("output_dir").unwrap_or("output"));
        let files = self.upload_files(&out_dir).await?;

        // Distinct titles keep an audiobook and its podcast from colliding in one folder.
        let title = match ctx.job.kind {
            JobKind::Audiobook => ctx.book.title.as_str().to_owned(),
            JobKind::Podcast => format!("{} (Podcast)", ctx.book.title.as_str()),
            JobKind::PodcastSeries => format!("{} (Podcast Series)", ctx.book.title.as_str()),
            JobKind::Research => return Err(StageError::permanent("Research has no audio to publish")),
        };
        let author = ctx.book.authors.join(", ");
        let mut form = Form::new()
            .text("title", title.clone())
            .text("author", author)
            .text("library", target.library_id.clone())
            .text("folder", target.folder_id.clone());
        for (i, path) in files.iter().enumerate() {
            let file = tokio::fs::File::open(path)
                .await
                .map_err(|e| StageError::retryable(format!("opening output: {e}")))?;
            let len = file
                .metadata()
                .await
                .map_err(|e| StageError::retryable(e.to_string()))?
                .len();
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_owned();
            let part = Part::stream_with_length(Body::wrap_stream(ReaderStream::new(file)), len)
                .file_name(fname);
            form = form.part(i.to_string(), part);
        }
        let resp = self
            .http
            .post(join(&self.base, "/api/upload"))
            .bearer_auth(self.token.expose())
            .multipart(form)
            .send()
            .await
            .map_err(map_req)?;
        let status = resp.status();
        // A 409 means the target folder already exists: an earlier attempt published it before a crash.
        if !status.is_success() && status != StatusCode::CONFLICT {
            return Err(map_status(status));
        }

        // Best effort: ask for a scan and look the item up so Voxloom can link to it.
        let scan = join(
            &self.base,
            &format!("/api/libraries/{}/scan", target.library_id),
        );
        let _ = self
            .http
            .post(scan)
            .bearer_auth(self.token.expose())
            .send()
            .await;
        // Audiobookshelf indexes uploads asynchronously. Podcasts with outline
        // metadata must be indexed before their episode can be published fully.
        let podcast_metadata: Option<Vec<PodcastEpisodeMetadata>> = ctx
            .checkpoint
            .get("podcast_episodes")
            .map(serde_json::from_str)
            .transpose()
            .map_err(|e| StageError::permanent(format!("invalid podcast metadata: {e}")))?;
        let needs_metadata =
            podcast_metadata.is_some() || ctx.checkpoint.get("notebook_url").is_some();
        let attempts = if needs_metadata { 60 } else { 10 };
        let mut item_id = None;
        for attempt in 0..attempts {
            item_id = self
                .find_item(&target.library_id, &title)
                .await
                .unwrap_or(None);
            if item_id.is_some() {
                break;
            }
            if attempt + 1 < attempts {
                tokio::time::sleep(std::time::Duration::from_millis(if needs_metadata {
                    2000
                } else {
                    500
                }))
                .await;
            }
        }
        if let Some(episodes) = podcast_metadata {
            let id = item_id.as_deref().ok_or_else(|| {
                StageError::retryable("Audiobookshelf has not indexed the podcast yet")
            })?;
            self.enrich_podcast(id, target, &ctx, &episodes).await?;
        } else if let Some(notebook_url) = ctx.checkpoint.get("notebook_url") {
            let id = item_id.as_deref().ok_or_else(|| {
                StageError::retryable("Audiobookshelf has not indexed the audiobook yet")
            })?;
            let response = self
                .http
                .get(join(&self.base, &format!("/api/items/{id}")))
                .bearer_auth(self.token.expose())
                .send()
                .await
                .map_err(map_req)?;
            if !response.status().is_success() {
                return Err(map_status(response.status()));
            }
            let item: Value = response.json().await.map_err(map_req)?;
            let description = item
                .pointer("/media/metadata/description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let link = format!(
                "<p><a href=\"{}\">Open source notebook</a></p>",
                escape_html(notebook_url).replace('"', "&quot;")
            );
            if !description.contains(&link) {
                self.patch(
                    &format!("/api/items/{id}/media"),
                    &json!({"metadata": {
                        "description": format!("{description}{link}")
                    }}),
                )
                .await?;
            }
        }
        let base = self.public_base.as_ref().unwrap_or(&self.base);
        let url = item_id
            .as_ref()
            .map(|id| join(base, &format!("/item/{id}")).to_string());
        Ok(PublishedMedia {
            target: "audiobookshelf".into(),
            target_item_id: item_id,
            url,
        })
    }
}
