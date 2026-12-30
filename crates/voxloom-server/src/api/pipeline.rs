use crate::{api::jobs::with_generation_status, error::ApiError, state::AppState};
use axum::{
    extract::{Path, State},
    Json,
};
use serde_json::{json, Value};
use voxloom_core::domain::{catalogue::BookId, workflow::JobId};
use voxloom_core::ports::{JobFilter, JobRepository};

fn missing() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::NOT_FOUND,
        "not_found",
        "Pipeline step not found",
    )
}

async fn steps(root: &std::path::Path) -> Vec<Value> {
    let Ok(mut entries) = tokio::fs::read_dir(root).await else {
        return vec![];
    };
    let mut out = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        if entry.path().extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = tokio::fs::read(entry.path()).await else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        out.push(json!({"id":value["id"],"stage":value["stage"],"model":value["model"],"status":value["status"],"started_at":value["started_at"],"finished_at":value["finished_at"],"error":value["error"]}));
    }
    out.sort_by(|a, b| a["started_at"].as_str().cmp(&b["started_at"].as_str()));
    out
}

#[utoipa::path(get,path="/api/v1/books/{id}/pipeline",params(("id"=String,Path)),security(("bearer"=[])),responses((status=200,description="Item execution timeline and job status")))]
pub async fn book(
    State(s): State<AppState>,
    Path(raw): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let id: BookId = raw.parse()?;
    let Json(input) = crate::api::books::get_book(State(s.clone()), Path(raw)).await?;
    let jobs = JobRepository::list(
        &s.store,
        &JobFilter {
            book_id: Some(id),
            limit: Some(500),
            ..Default::default()
        },
    )
    .await?;
    let mut out = Vec::new();
    for job in jobs {
        let entries =
            steps(&voxloom_adapters::pipeline::root(&s.work_dir).join(job.id.to_string())).await;
        out.push(json!({"job":with_generation_status(&s,job).await,"steps":entries}));
    }
    let paste = if let Some(pastes) = &s.pastes {
        if let Some(p) = pastes
            .list()
            .await?
            .into_iter()
            .find(|p| p.book_id == Some(id))
        {
            let entries = steps(&voxloom_adapters::pipeline::root(&s.work_dir).join(&p.id)).await;
            Some(json!({"item":p.view(),"steps":entries}))
        } else {
            None
        }
    } else {
        None
    };
    Ok(Json(json!({"jobs":out,"paste":paste,"input":input})))
}

#[utoipa::path(get,path="/api/v1/jobs/{id}/pipeline/{step}",params(("id"=String,Path),("step"=String,Path)),security(("bearer"=[])),responses((status=200,description="Recorded step prompt, model, input and output")))]
pub async fn step(
    State(s): State<AppState>,
    Path((job, raw)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let job: JobId = job.parse()?;
    s.jobs.get(&job).await?;
    let id = uuid::Uuid::parse_str(&raw).map_err(|_| missing())?;
    let path = voxloom_adapters::pipeline::root(&s.work_dir)
        .join(job.to_string())
        .join(format!("{id}.json"));
    let raw = tokio::fs::read(path).await.map_err(|_| missing())?;
    Ok(Json(serde_json::from_slice(&raw).map_err(|_| missing())?))
}

#[utoipa::path(get,path="/api/v1/content/pastes/{id}/pipeline/{step}",params(("id"=String,Path),("step"=String,Path)),security(("bearer"=[])),responses((status=200,description="Original submitted text or intake step")))]
pub async fn paste_step(
    State(s): State<AppState>,
    Path((paste, raw)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let record = s
        .pastes
        .as_ref()
        .ok_or_else(missing)?
        .list()
        .await?
        .into_iter()
        .find(|p| p.id == paste)
        .ok_or_else(missing)?;
    if raw == "original" {
        return Ok(Json(
            json!({"stage":"Original pasted text","status":"completed","input":record.text,"started_at":record.created_at,"output":record.view()}),
        ));
    }
    let id = uuid::Uuid::parse_str(&raw).map_err(|_| missing())?;
    let path = voxloom_adapters::pipeline::root(&s.work_dir)
        .join(record.id)
        .join(format!("{id}.json"));
    let raw = tokio::fs::read(path).await.map_err(|_| missing())?;
    Ok(Json(serde_json::from_slice(&raw).map_err(|_| missing())?))
}
