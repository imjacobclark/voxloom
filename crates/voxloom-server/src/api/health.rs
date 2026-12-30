use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::error::ApiError;
use crate::metrics::Gauges;
use crate::state::AppState;

#[derive(Serialize, ToSchema)]
pub struct Liveness {
    pub status: &'static str,
    pub version: &'static str,
}

#[derive(Serialize, ToSchema)]
pub struct CheckResult {
    pub name: String,
    pub ok: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Readiness {
    pub ready: bool,
    pub checks: Vec<CheckResult>,
}

/// Process is up.
#[utoipa::path(get, path = "/api/v1/health/live", responses((status = 200, body = Liveness)))]
pub async fn live() -> Json<Liveness> {
    Json(Liveness {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

/// Ready to serve: the database answers. Upstream integrations are reported by `/providers`, not here,
/// so an unavailable TTS server does not take the whole API out of rotation.
#[utoipa::path(get, path = "/api/v1/health/ready", responses((status = 200, body = Readiness), (status = 503, body = Readiness)))]
pub async fn ready(State(s): State<AppState>) -> (StatusCode, Json<Readiness>) {
    let db = s.store.ping().await.is_ok();
    let status = if db {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(Readiness {
            ready: db,
            checks: vec![CheckResult {
                name: "database".into(),
                ok: db,
            }],
        }),
    )
}

#[derive(Deserialize, IntoParams)]
pub struct ProviderQuery {
    /// Actively probe each integration.
    #[serde(default)]
    pub check: bool,
}

#[derive(Serialize, ToSchema)]
pub struct ProviderView {
    pub name: String,
    pub kind: String,
    pub endpoint: String,
    pub healthy: Option<bool>,
    pub detail: Option<String>,
    pub latency_ms: Option<u64>,
}

/// Configured integrations (never including credentials), optionally probed.
#[utoipa::path(get, path = "/api/v1/providers", params(ProviderQuery), security(("bearer" = [])), responses((status = 200, body = Vec<ProviderView>)))]
pub async fn providers(
    State(s): State<AppState>,
    Query(q): Query<ProviderQuery>,
) -> Json<Vec<ProviderView>> {
    let mut reports = std::collections::HashMap::new();
    if q.check {
        let results = futures_join(&s).await;
        for r in results {
            reports.insert(r.name.clone(), r);
        }
    }
    Json(
        s.provider_info
            .iter()
            .map(|p| {
                let r = reports.get(&p.name);
                ProviderView {
                    name: p.name.clone(),
                    kind: p.kind.clone(),
                    endpoint: p.endpoint.clone(),
                    healthy: r.map(|r| r.ok),
                    detail: r.map(|r| r.detail.clone()),
                    latency_ms: r.map(|r| r.latency_ms),
                }
            })
            .collect(),
    )
}

async fn futures_join(s: &AppState) -> Vec<voxloom_core::ports::HealthReport> {
    let mut out = Vec::new();
    for p in s.probes.iter() {
        out.push(p.check().await);
    }
    if let Some(linkding) = &s.linkding_bookmarks {
        out.push(linkding.check().await);
    }
    out
}

/// Prometheus text exposition.
#[utoipa::path(get, path = "/api/v1/metrics", security(("bearer" = [])), responses((status = 200, content_type = "text/plain", body = String)))]
pub async fn metrics(State(s): State<AppState>) -> Result<Response, ApiError> {
    use voxloom_core::ports::JobRepository;
    let mut gauges = Gauges {
        jobs_by_state: s.store.count_by_state().await?,
        ..Default::default()
    };
    gauges.storage_bytes = Some(dir_size(&s.work_dir).await);
    if let Some(bin) = &s.gpu_metrics {
        gauges.gpu_utilization = gpu_utilisation(bin).await;
    }
    let body = s.metrics.render(&gauges);
    Ok(([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], body).into_response())
}

/// Bounded recursive size; stops after a fixed number of entries so a huge tree cannot stall a scrape.
async fn dir_size(root: &std::path::Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(d) = stack.pop() {
        let Ok(mut rd) = tokio::fs::read_dir(&d).await else {
            continue;
        };
        while let Ok(Some(e)) = rd.next_entry().await {
            seen += 1;
            if seen > 200_000 {
                return total;
            }
            let Ok(ft) = e.file_type().await else {
                continue;
            };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                total += e.metadata().await.map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    total
}

async fn gpu_utilisation(bin: &std::path::Path) -> Vec<(String, f64)> {
    use voxloom_adapters::process::{run, CommandSpec};
    let spec = CommandSpec {
        program: bin.to_path_buf(),
        args: [
            "--query-gpu=utilization.gpu",
            "--format=csv,noheader,nounits",
        ]
        .map(String::from)
        .to_vec(),
        timeout_secs: Duration::from_secs(5).as_secs(),
        env: Default::default(),
        env_passthrough: vec!["PATH".into()],
    };
    let Ok(out) = run(&spec, &[], std::path::Path::new("/")).await else {
        return vec![];
    };
    if !out.status_ok {
        return vec![];
    }
    out.tail
        .lines()
        .enumerate()
        .filter_map(|(i, l)| l.trim().parse::<f64>().ok().map(|v| (i.to_string(), v)))
        .collect()
}
