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
use serde_json::Value;
use tokio_util::io::ReaderStream;
use url::Url;
use voxloom_core::domain::media::PublishedMedia;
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
        let mut url = join(&self.base, &format!("/api/libraries/{library_id}/search"));
        url.query_pairs_mut().append_pair("q", title);
        let resp = self
            .http
            .get(url)
            .bearer_auth(self.token.expose())
            .send()
            .await
            .map_err(map_req)?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let v: Value = resp.json().await.map_err(map_req)?;
        for group in ["book", "podcast"] {
            if let Some(id) = v
                .get(group)
                .and_then(|g| g.get(0))
                .and_then(|i| i.pointer("/libraryItem/id"))
                .and_then(Value::as_str)
            {
                return Ok(Some(id.to_owned()));
            }
        }
        Ok(None)
    }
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
        // Audiobookshelf indexes the upload asynchronously (observed against a real server), so poll briefly.
        let mut item_id = None;
        for attempt in 0..10 {
            item_id = self
                .find_item(&target.library_id, &title)
                .await
                .unwrap_or(None);
            if item_id.is_some() {
                break;
            }
            if attempt < 9 {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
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
