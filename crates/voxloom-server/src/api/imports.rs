use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path as FilePath};
use utoipa::ToSchema;

use super::{jobs::JobDto, media::MediaDto};
use crate::{error::ApiError, state::AppState};
use voxloom_core::ports::JobFilter;

#[derive(Serialize, ToSchema)]
pub struct ImportRow {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub tags: Vec<String>,
    pub archived: bool,
    pub render_state: String,
    pub render_method: Option<String>,
    pub render_error: Option<String>,
    pub retry_at: Option<f64>,
    pub render_attempts: u64,
    pub import_state: String,
    pub import_error: Option<String>,
    pub linkding_url: String,
    pub bookorbit_url: Option<String>,
    pub book_id: Option<String>,
    pub notebook_url: Option<String>,
    pub source_url: Option<String>,
    pub research_sources: usize,
    pub jobs: Vec<JobDto>,
    pub media: Vec<MediaDto>,
}

#[derive(Serialize, ToSchema)]
pub struct Imports {
    pub enabled: bool,
    pub entries: Vec<ImportRow>,
    pub catalogue_updated_at: Option<u64>,
    pub integration_error: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct ImportAction {
    pub action: String,
}

fn unavailable(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "import_status_unavailable",
        message,
    )
}

async fn read(path: &FilePath, default: Value) -> Result<Value, ApiError> {
    match tokio::fs::read(path).await {
        Ok(raw) => {
            serde_json::from_slice(&raw).map_err(|_| unavailable("Import status is invalid"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(default),
        Err(_) => Err(unavailable("Import status could not be read")),
    }
}

fn indexed(value: Value) -> BTreeMap<u64, Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["id"].as_u64()?, entry.clone())))
        .collect()
}
fn string(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

#[utoipa::path(get, path = "/api/v1/linkding/imports", security(("bearer" = [])), responses((status = 200, body = Imports)))]
pub async fn list(State(app): State<AppState>) -> Result<Json<Imports>, ApiError> {
    let Some((mapping, public)) = &app.linkding_public else {
        return Ok(Json(Imports {
            enabled: false,
            entries: vec![],
            catalogue_updated_at: None,
            integration_error: None,
        }));
    };
    let directory = mapping
        .parent()
        .ok_or_else(|| unavailable("Import directory missing"))?;
    let bookmarks = indexed(read(&directory.join("bookmarks.json"), json!([])).await?);
    let rendered = indexed(read(&directory.join("manifest.json"), json!([])).await?);
    let imported = indexed(read(mapping, json!([])).await?);
    let failures = read(&directory.join("browser-failures.json"), json!({})).await?;
    let statuses = read(&directory.join("import-status.json"), json!({})).await?;
    let health = read(&directory.join("import-health.json"), json!({})).await?;
    let render_health = read(&directory.join("render-health.json"), json!({})).await?;
    let mut ids: std::collections::BTreeSet<_> = bookmarks.keys().copied().collect();
    ids.extend(imported.keys().copied());
    let mut books = BTreeMap::new();
    for offset in (0..).step_by(500) {
        let page = app.books.list(500, offset).await?;
        let count = page.len();
        for book in page {
            books.insert(book.external_id.as_str().to_owned(), book);
        }
        if count < 500 {
            break;
        }
    }
    let mut entries = Vec::with_capacity(ids.len());
    for id in ids {
        let bookmark = bookmarks.get(&id);
        let old = imported.get(&id).unwrap_or(&Value::Null);
        let current = bookmark.unwrap_or(old);
        let key = id.to_string();
        let failure = &failures[&key];
        let status = &statuses[&key];
        let replacement = read(
            &directory.join("replacements").join(format!("{id}.json")),
            json!({}),
        )
        .await?;
        let ready = rendered.get(&id).is_some_and(|entry| {
            entry["url"] == current["url"] && entry["title"] == current["title"]
        });
        let failed = !failure.is_null() && failure["url"] == current["url"];
        let render_state = if bookmark.is_none() {
            "removed"
        } else if failed {
            "failed"
        } else if ready {
            "ready"
        } else {
            "pending"
        };
        let import_state = if bookmark.is_none() {
            "removed"
        } else if matches!(
            replacement["state"].as_str(),
            Some("queued" | "running" | "published" | "failed")
        ) {
            replacement["state"].as_str().unwrap_or("replacing")
        } else if let Some(value) = status["state"].as_str() {
            value
        } else if old["book_id"].as_u64().is_some() {
            "imported"
        } else {
            "pending"
        };
        let external = old["library_id"]
            .as_u64()
            .zip(old["book_id"].as_u64())
            .map(|(library, book)| format!("{library}:{book}"));
        let book = external.as_ref().and_then(|external| books.get(external));
        let link = match (book, &app.notebook_library) {
            (Some(book), Some(library)) => library.cached_link(book).await,
            _ => None,
        };
        let mut jobs = Vec::new();
        let mut media = Vec::new();
        if let Some(book) = book {
            for item in app
                .jobs
                .list(JobFilter {
                    book_id: Some(book.id),
                    limit: Some(20),
                    ..Default::default()
                })
                .await?
            {
                jobs.push(super::jobs::with_generation_status(&app, item).await);
            }
            media = app
                .media
                .list(Some(&book.id))
                .await?
                .into_iter()
                .map(Into::into)
                .collect();
        }
        entries.push(ImportRow {
            id,
            title: string(&current["title"]).unwrap_or_default(),
            url: string(&current["url"]).unwrap_or_default(),
            tags: current["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(string)
                .collect(),
            archived: bookmark.is_none() || current["archived"].as_bool().unwrap_or(false),
            render_state: render_state.into(),
            render_method: rendered.get(&id).and_then(|entry| string(&entry["render_method"])),
            render_error: failed.then(|| {
                string(&failure["reason"])
                    .unwrap_or_else(|| "Previous Firefox extraction failed".into())
            }),
            retry_at: if failed {
                failure["next_retry"].as_f64()
            } else {
                replacement["next_retry"]
                    .as_f64()
                    .or_else(|| status["next_retry"].as_f64())
            },
            render_attempts: failure["attempts"].as_u64().unwrap_or(0),
            import_state: import_state.into(),
            import_error: string(&replacement["reason"]).or_else(|| string(&status["reason"])),
            linkding_url: voxloom_adapters::url_guard::join(
                public,
                &format!("/bookmarks/{id}/edit"),
            )
            .to_string(),
            bookorbit_url: app
                .bookorbit_public
                .as_ref()
                .zip(old["book_id"].as_u64())
                .map(|((_, base), id)| {
                    voxloom_adapters::url_guard::join(base, &format!("/book/{id}")).to_string()
                }),
            book_id: book.map(|b| b.id.to_string()),
            notebook_url: link.as_ref().map(|l| l.notebook_url.clone()),
            source_url: link.as_ref().map(|l| l.source_url.clone()),
            research_sources: link.as_ref().map_or(0, |l| l.external_source_ids.len()),
            jobs,
            media,
        });
    }
    let catalogue_updated_at = tokio::fs::metadata(directory.join("bookmarks.json"))
        .await
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|t| t.as_secs());
    Ok(Json(Imports {
        enabled: true,
        entries,
        catalogue_updated_at,
        integration_error: string(&render_health["reason"]).or_else(|| string(&health["reason"])),
    }))
}

#[utoipa::path(post, path = "/api/v1/linkding/imports/{id}/retry", request_body = ImportAction, security(("bearer" = [])), responses((status = 202)))]
pub async fn retry(
    State(app): State<AppState>,
    Path(id): Path<u64>,
    Json(request): Json<ImportAction>,
) -> Result<StatusCode, ApiError> {
    if !matches!(request.action.as_str(), "retry" | "refresh") {
        return Err(ApiError::bad_request("Choose retry or refresh"));
    }
    let (mapping, _) = app
        .linkding_public
        .as_ref()
        .ok_or_else(|| unavailable("Linkding is unavailable"))?;
    let directory = mapping
        .parent()
        .ok_or_else(|| unavailable("Import directory missing"))?;
    let existing = indexed(read(&directory.join("bookmarks.json"), json!([])).await?);
    if !existing.contains_key(&id) {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "bookmark_missing",
            "Bookmark is no longer present",
        ));
    }
    let requests = directory.join("import-requests");
    tokio::fs::create_dir_all(&requests)
        .await
        .map_err(|_| unavailable("Cannot create import retry request"))?;
    let nonce = uuid::Uuid::new_v4().to_string();
    let temp = requests.join(format!("{id}.{nonce}.partial"));
    tokio::fs::write(
        &temp,
        serde_json::to_vec(&json!({"nonce":nonce,"action":request.action}))
            .map_err(|_| unavailable("Cannot encode import retry"))?,
    )
    .await
    .map_err(|_| unavailable("Cannot write import retry"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The renderer runs as Linkding; the parent directory is restricted to
        // the two services, and the request contains no credentials or URL.
        tokio::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o644))
            .await
            .map_err(|_| unavailable("Cannot share import retry with renderer"))?;
    }
    tokio::fs::rename(temp, requests.join(format!("{id}.json")))
        .await
        .map_err(|_| unavailable("Cannot publish import retry"))?;
    Ok(StatusCode::ACCEPTED)
}
