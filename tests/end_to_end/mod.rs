//! End-to-end workflow tests: real config → real SQLite → real subprocess generator →
//! mocked Audiobookshelf, driven through the HTTP API. Also covers crash recovery.
//!
//! The "generators" are tiny `/bin/sh` scripts that copy the ebook to a fake audio file, so these
//! tests are CPU-only and need no models, GPU or network.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use voxloom_server::composition::{build, App};
use voxloom_server::Config;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixtures() -> String {
    format!("{}/../../tests/fixtures/books", env!("CARGO_MANIFEST_DIR"))
}

fn config_toml(data: &Path, abs: &str, gen_extra: &str) -> String {
    format!(
        r#"
[storage]
data_dir = "{data}"

[worker]
poll_interval_secs = 1
retry_base_secs = 1
max_attempts = 2

[source]
kind = "folder"
name = "fixtures"
path = "{fixtures}"

[audiobookshelf]
base_url = "{abs}"
api_token = {{ env = "VOXLOOM_E2E_ABS_TOKEN" }}
audiobook_library_id = "lib-books"
audiobook_folder_id = "folder-books"
podcast_library_id = "lib-pods"
podcast_folder_id = "folder-pods"

[providers.local-tts]
kind = "tts"
base_url = "{abs}/v1"

[generators.audiobook.command]
program = "/bin/sh"
args = ["-c", "cp \"$1\" \"$2/book.m4b\"", "sh", "{{input}}", "{{output_dir}}"]
{gen_extra}

[generators.podcast.command]
program = "/bin/sh"
args = ["-c", "cp \"$1\" \"$2/episode.mp3\"", "sh", "{{input}}", "{{output_dir}}"]
"#,
        data = data.display(),
        fixtures = fixtures(),
    )
}

async fn mock_abs() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/upload"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"^/api/libraries/[^/]+/scan$"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/libraries/[^/]+/search$"))
        .respond_with(|request: &wiremock::Request| {
            let title = request.url.query_pairs().find(|(key, _)| key == "q").unwrap().1;
            let library = request.url.path().split('/').nth(3).unwrap();
            ResponseTemplate::new(200).set_body_json(json!({"book":[{"libraryItem":{"id":"li_1", "libraryId":library, "media":{"metadata":{"title":title}}}}],"podcast":[]}))
        })
        .mount(&server)
        .await;
    server
}

async fn app(data: &Path, abs: &str, gen_extra: &str) -> App {
    std::env::set_var("VOXLOOM_E2E_ABS_TOKEN", "e2e-token");
    build(Config::from_toml(&config_toml(data, abs, gen_extra)).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn pasted_content_is_deduplicated_and_research_releases_selected_outputs() {
    use sha2::{Digest,Sha256};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use voxloom_core::{domain::workflow::{JobCommand,JobKind}, ports::{JobFilter,JobRepository}};
    for (outputs, want) in [("both",2),("podcast",1),("audiobook",1),("research",0)] {
        let server = mock_abs().await;
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("token"); std::fs::write(&secret,"test-token").unwrap();
        let packaging = dir.path().join("package.sh");
        std::fs::write(&packaging,"#!/bin/sh\ncat >/dev/null\nprintf fixture > \"$1\"\n").unwrap();
        std::fs::set_permissions(&packaging,std::fs::Permissions::from_mode(0o700)).unwrap();
        let uploaded = Arc::new(AtomicBool::new(false));
        let status = uploaded.clone();
        Mock::given(method("POST")).and(path("/api/v1/libraries/1/books")).respond_with(move |_: &wiremock::Request| {
            let items = if status.load(Ordering::SeqCst) { json!([{"id":42,"title":"Pasted fixture","authors":[],"files":[{"id":7,"format":"epub"}]}]) } else { json!([]) };
            ResponseTemplate::new(200).set_body_json(json!({"total":items.as_array().unwrap().len(),"items":items}))
        }).mount(&server).await;
        let status = uploaded.clone();
        let uncertain = outputs == "research";
        Mock::given(method("POST")).and(path("/api/v1/libraries/1/upload")).respond_with(move |_: &wiremock::Request| {
            status.store(true, Ordering::SeqCst);
            if uncertain { ResponseTemplate::new(500) } else { ResponseTemplate::new(200).set_body_json(json!({"bookId":42})) }
        }).expect(1).mount(&server).await;
        let marker = format!("Voxloom pasted text {:x}.",Sha256::digest(b"Original pasted fixture."));
        Mock::given(method("GET")).and(path("/api/v1/books/42")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"description":marker,"files":[{"id":7,"format":"epub"}]}))).mount(&server).await;
        std::env::set_var("VOXLOOM_E2E_ABS_TOKEN","e2e-token");
        let toml = config_toml(dir.path(),&server.uri(),"")
            .replace("[storage]", &format!("[storage]\npaste_epub_command = \"{}\"",packaging.display()))
            .replace("[worker]","[worker]\nauto_generate = [\"podcast\",\"audiobook\"]")
            .replace(&format!("kind = \"folder\"\nname = \"fixtures\"\npath = \"{}\"",fixtures()),&format!("kind = \"bookorbit\"\nbase_url = \"{}\"\napi_key = {{ file = \"{}\" }}\nlibrary_ids = [1]",server.uri(),secret.display()))
            + &format!("\n[providers.notebook]\nkind = \"open_notebook\"\nbase_url = \"{}\"\n[notebook_library]\nprovider = \"notebook\"\npublic_base_url = \"{}\"\n",server.uri(),server.uri());
        let app = build(Config::from_toml(&toml).unwrap()).await.unwrap();
        let router = voxloom_server::api::router(app.state.clone(), &app.config.server);
        let input = json!({"title":"Pasted fixture","text":"Original pasted fixture.","outputs":outputs});
        let (status,paste) = call(&router,"POST","/api/v1/content/pastes",Some(input.clone())).await;
        assert_eq!(status,StatusCode::ACCEPTED);
        let (_,duplicate) = call(&router,"POST","/api/v1/content/pastes",Some(input)).await;
        assert_eq!(paste["id"],duplicate["id"]);
        app.state.sync_and_enqueue().await.unwrap();
        if uncertain {
            assert!(JobRepository::list(&app.state.store,&JobFilter::default()).await.unwrap().is_empty());
            app.state.sync_and_enqueue().await.unwrap();
        }
        let jobs = JobRepository::list(&app.state.store,&JobFilter::default()).await.unwrap();
        assert_eq!(jobs.len(),1); assert_eq!(jobs[0].kind,JobKind::Research);
        let mut job = app.state.store.claim_next(chrono::Utc::now()).await.unwrap().unwrap();
        for _ in 0..4 { job.apply(JobCommand::Advance,chrono::Utc::now()).unwrap(); job=app.state.store.save(&job).await.unwrap(); }
        app.state.sync_and_enqueue().await.unwrap();
        app.state.sync_and_enqueue().await.unwrap();
        let jobs = JobRepository::list(&app.state.store,&JobFilter::default()).await.unwrap();
        assert_eq!(jobs.len(),1+want);
        let trace=voxloom_adapters::pipeline::Step::start(&app.state.work_dir,job.id,"Fixture trace",Some("local-model"),json!({"prompt":"test"}));
        trace.finish(json!({"answer":"result"}));
        let (_,pipeline)=call(&router,"GET",&format!("/api/v1/books/{}/pipeline",job.book_id),None).await;
        let step=pipeline["jobs"].as_array().unwrap().iter().find(|j|j["job"]["id"]==job.id.to_string()).unwrap()["steps"][0]["id"].as_str().unwrap();
        let (_,details)=call(&router,"GET",&format!("/api/v1/jobs/{}/pipeline/{step}",job.id),None).await;
        assert_eq!(details["output"]["answer"],"result");
    }
}

#[tokio::test]
async fn linkding_import_status_exposes_failures_and_queues_explicit_retry() {
    let abs = mock_abs().await;
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("linkding");
    std::fs::create_dir(&input).unwrap();
    std::fs::write(input.join("bookmarks.json"), serde_json::to_vec(&json!([{"id":2,"title":"Fixture","url":"https://example.org/article","tags":["reading"]}])).unwrap()).unwrap();
    std::fs::write(input.join("browser-failures.json"), serde_json::to_vec(&json!({"2":{"url":"https://example.org/article","reason":"No visible text","next_retry":100.0,"attempts":2}})).unwrap()).unwrap();
    std::env::set_var("VOXLOOM_E2E_ABS_TOKEN", "e2e-token");
    let secret = dir.path().join("bookorbit-token");
    std::fs::write(&secret, "test-token").unwrap();
    let toml = config_toml(dir.path(), &abs.uri(), "")
        .replace(&format!("kind = \"folder\"\nname = \"fixtures\"\npath = \"{}\"", fixtures()),
            &format!("kind = \"bookorbit\"\nbase_url = \"{}\"\napi_key = {{ file = \"{}\" }}\nlibrary_ids = [1]", abs.uri(), secret.display()))
        + &format!("\n[linkding]\ndirectory = \"{}\"\npublic_base_url = \"https://bookmarks.example.org\"\n", input.display());
    let app = build(Config::from_toml(&toml).unwrap()).await.unwrap();
    let router = voxloom_server::api::router(app.state.clone(), &app.config.server);
    let (status, body) = call(&router, "GET", "/api/v1/linkding/imports", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["entries"][0]["render_state"], "failed");
    assert_eq!(body["entries"][0]["render_error"], "No visible text");
    let (status, _) = call(
        &router,
        "POST",
        "/api/v1/linkding/imports/2/retry",
        Some(json!({"action":"refresh"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let request: Value =
        serde_json::from_slice(&std::fs::read(input.join("import-requests/2.json")).unwrap())
            .unwrap();
    assert_eq!(request["action"], "refresh");
    let (status, _) = call(
        &router,
        "POST",
        "/api/v1/linkding/imports/999/retry",
        Some(json!({"action":"retry"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn library_reset_requires_explicit_confirmation_and_resumes_once() {
    use std::os::unix::fs::PermissionsExt;
    let abs = mock_abs().await;
    let dir = tempfile::tempdir().unwrap();
    let command = dir.path().join("reset.sh");
    let counter = dir.path().join("reset-count");
    let secret = dir.path().join("token");
    std::fs::write(&secret, "test-token").unwrap();
    std::fs::write(
        &command,
        format!(
            "#!/bin/sh\ncat >/dev/null\necho reset >> '{}'\n",
            counter.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o700)).unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v1/libraries/1/books"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[],"total":0})))
        .mount(&abs)
        .await;
    std::env::set_var("VOXLOOM_E2E_ABS_TOKEN", "e2e-token");
    let toml = config_toml(dir.path(), &abs.uri(), "")
        .replace("[worker]", &format!("reset_command = \"{}\"\n[worker]", command.display()))
        .replace(&format!("kind = \"folder\"\nname = \"fixtures\"\npath = \"{}\"", fixtures()),
            &format!("kind = \"bookorbit\"\nbase_url = \"{}\"\napi_key = {{ file = \"{}\" }}\nlibrary_ids = [1]", abs.uri(), secret.display()))
        + &format!("\n[providers.notebook]\nkind = \"open_notebook\"\nbase_url = \"{}\"\n[notebook_library]\nprovider = \"notebook\"\npublic_base_url = \"{}\"\n", abs.uri(), abs.uri());
    let app = build(Config::from_toml(&toml).unwrap()).await.unwrap();
    let router = voxloom_server::api::router(app.state.clone(), &app.config.server);
    let (_, status) = call(&router, "GET", "/api/v1/library/reset", None).await;
    assert_eq!(status["state"], "idle");
    assert_eq!(status["turbo_enabled"], false);
    assert!(!counter.exists());
    let (code, _) = call(&router, "POST", "/api/v1/library/reset", Some(json!({"confirmation":"RESET TURBO","turbo":true}))).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert!(!counter.exists());
    let (code, _) = call(&router, "POST", "/api/v1/library/reset", Some(json!({"confirmation":"RESET HYBRID","mode":"hybrid"}))).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert!(!counter.exists());
    let (code, _) = call(
        &router,
        "POST",
        "/api/v1/library/reset",
        Some(json!({"confirmation":"wrong"})),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let (code, _) = call(
        &router,
        "POST",
        "/api/v1/library/reset",
        Some(json!({"confirmation":"RESET"})),
    )
    .await;
    assert_eq!(code, StatusCode::ACCEPTED);
    for _ in 0..100 {
        let (_, status) = call(&router, "GET", "/api/v1/library/reset", None).await;
        if status["state"] == "completed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_, status) = call(&router, "GET", "/api/v1/library/reset", None).await;
    assert_eq!(status["state"], "completed", "{status}");
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "reset\n");
    app.state.reset.resume(app.state.clone()).await;
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "reset\n");
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if body.is_some() {
        req = req.header("content-type", "application/json");
    }
    let req = req
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn wait_for_state(router: &axum::Router, job: &str, want: &str) -> Value {
    for _ in 0..150 {
        let (_, j) = call(router, "GET", &format!("/api/v1/jobs/{job}"), None).await;
        if j["state"] == want {
            return j;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("job {job} never reached {want}");
}

#[tokio::test]
async fn detects_book_generates_both_outputs_and_publishes() {
    let abs = mock_abs().await;
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path(), &abs.uri(), "").await;
    let router = voxloom_server::api::router(app.state.clone(), &app.config.server);
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let worker = tokio::spawn(app.worker.run(stop_rx));

    // 1. A new ebook is detected.
    let (st, sync) = call(&router, "POST", "/api/v1/books/sync", None).await;
    assert_eq!(st, StatusCode::OK, "{sync}");
    assert_eq!(sync["new_books"].as_array().unwrap().len(), 1);
    let (_, books) = call(&router, "GET", "/api/v1/books", None).await;
    let book = books[0]["id"].as_str().unwrap().to_owned();
    assert!(
        books[0].get("file_ref").is_none(),
        "internal file references are never exposed"
    );
    // Re-sync finds nothing new.
    let (_, again) = call(&router, "POST", "/api/v1/books/sync", None).await;
    assert_eq!(again["new_books"].as_array().unwrap().len(), 0);

    // 2+3. Combined generation yields two jobs; resubmission is idempotent.
    let (st, sub) = call(
        &router,
        "POST",
        &format!("/api/v1/books/{book}/generate"),
        Some(json!({"idempotency_key": "e2e-1"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{sub}");
    let jobs = sub["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 2);
    let (st, dup) = call(
        &router,
        "POST",
        &format!("/api/v1/books/{book}/generate"),
        Some(json!({"idempotency_key": "e2e-1"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dup["jobs"][0]["job"]["id"], jobs[0]["job"]["id"]);
    assert!(dup["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|j| j["created"] == false));

    // 4. Both complete and are published, with a link back to the book.
    for j in jobs {
        let done = wait_for_state(&router, j["job"]["id"].as_str().unwrap(), "completed").await;
        assert_eq!(done["completed_stages"].as_array().unwrap().len(), 4);
    }
    let (_, media) = call(
        &router,
        "GET",
        &format!("/api/v1/media?book_id={book}"),
        None,
    )
    .await;
    let kinds: Vec<&str> = media
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"audiobook") && kinds.contains(&"podcast"),
        "{media}"
    );
    assert!(media[0]["url"].as_str().unwrap().ends_with("/item/li_1"));
    assert_eq!(
        abs.received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/api/upload")
            .count(),
        2
    );

    // Observability.
    let resp = router
        .clone()
        .oneshot(Request::get("/api/v1/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = String::from_utf8(
        resp.into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(
        text.contains("voxloom_jobs_completed_total{kind=\"audiobook\"} 1"),
        "{text}"
    );
    assert!(text.contains("voxloom_publications_total"));
    let (st, providers) = call(&router, "GET", "/api/v1/providers?check=true", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(providers
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["name"] == "local-tts"));
    assert!(!providers.to_string().contains("e2e-token"));

    // OpenAPI is served and lists the job endpoints.
    let (_, spec) = call(&router, "GET", "/api/v1/openapi.json", None).await;
    assert!(spec["paths"]["/api/v1/jobs/{id}/retry"].is_object());

    stop_tx.send(true).unwrap();
    worker.await.unwrap();
}

#[tokio::test]
async fn failures_are_visible_retried_and_manually_retryable() {
    let abs = mock_abs().await;
    let dir = tempfile::tempdir().unwrap();
    // Replace the audiobook generator with one that always fails.
    let toml = config_toml(dir.path(), &abs.uri(), "")
        .replace("cp \\\"$1\\\" \\\"$2/book.m4b\\\"", "echo boom >&2; exit 3");
    std::env::set_var("VOXLOOM_E2E_ABS_TOKEN", "e2e-token");
    let app = build(Config::from_toml(&toml).unwrap()).await.unwrap();
    let router = voxloom_server::api::router(app.state.clone(), &app.config.server);
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let worker = tokio::spawn(app.worker.run(stop_rx));

    call(&router, "POST", "/api/v1/books/sync", None).await;
    let (_, books) = call(&router, "GET", "/api/v1/books", None).await;
    let book = books[0]["id"].as_str().unwrap().to_owned();
    let (_, sub) = call(
        &router,
        "POST",
        &format!("/api/v1/books/{book}/audiobook"),
        None,
    )
    .await;
    let job = sub["jobs"][0]["job"]["id"].as_str().unwrap().to_owned();

    // max_attempts = 2: fails, backs off, fails again and stays failed with an explanation.
    let mut failed = Value::Null;
    for _ in 0..80 {
        let (_, j) = call(&router, "GET", &format!("/api/v1/jobs/{job}"), None).await;
        if j["state"] == "failed" && j["attempt"] == 2 {
            failed = j;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(failed["failure"]["stage"], "generating", "{failed}");
    assert!(failed["failure"]["message"]
        .as_str()
        .unwrap()
        .contains("boom"));
    assert!(
        failed["completed_stages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "extracting"),
        "checkpoint kept"
    );

    // Plain retry is refused (budget spent); forced retry re-queues.
    let (st, _) = call(&router, "POST", &format!("/api/v1/jobs/{job}/retry"), None).await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, j) = call(
        &router,
        "POST",
        &format!("/api/v1/jobs/{job}/retry?force=true"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["state"], "queued");
    // Cancel it.
    let (st, c) = call(&router, "POST", &format!("/api/v1/jobs/{job}/cancel"), None).await;
    assert!(
        st == StatusCode::OK && (c["state"] == "cancelled" || c["cancel_requested"] == true),
        "{c}"
    );

    stop_tx.send(true).unwrap();
    worker.await.unwrap();
}

#[tokio::test]
async fn jobs_survive_a_crash_and_resume_from_checkpoint() {
    let abs = mock_abs().await;
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("generate-started");
    // The first generate run signals and then hangs, simulating a process killed mid-synthesis.
    // On the second run (marker exists) it completes. `extract` must not be repeated.
    let toml = config_toml(dir.path(), &abs.uri(), "").replace(
        "cp \\\"$1\\\" \\\"$2/book.m4b\\\"",
        &format!(
            "if [ -e {m} ]; then cp \\\"$1\\\" \\\"$2/book.m4b\\\"; else touch {m}; sleep 600; fi",
            m = marker.display()
        ),
    );
    std::env::set_var("VOXLOOM_E2E_ABS_TOKEN", "e2e-token");

    let job;
    {
        let app = build(Config::from_toml(&toml).unwrap()).await.unwrap();
        let router = voxloom_server::api::router(app.state.clone(), &app.config.server);
        let (_stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let worker = tokio::spawn(app.worker.run(stop_rx));
        call(&router, "POST", "/api/v1/books/sync", None).await;
        let (_, books) = call(&router, "GET", "/api/v1/books", None).await;
        let book = books[0]["id"].as_str().unwrap().to_owned();
        let (_, sub) = call(
            &router,
            "POST",
            &format!("/api/v1/books/{book}/audiobook"),
            None,
        )
        .await;
        job = sub["jobs"][0]["job"]["id"].as_str().unwrap().to_owned();
        for _ in 0..100 {
            if marker.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(marker.exists(), "generator never started");
        let work = app.state.work_dir.join(&job);
        tokio::fs::write(work.join("generation-progress"), "10%: 1/10")
            .await
            .unwrap();
        tokio::fs::write(work.join("generation-device"), "CPU")
            .await
            .unwrap();
        let (_, j) = call(&router, "GET", &format!("/api/v1/jobs/{job}"), None).await;
        assert_eq!(j["state"], "generating");
        assert_eq!(j["generation_progress"], "10%: 1/10");
        assert_eq!(j["generation_device"], "CPU");
        let (_, jobs) = call(&router, "GET", "/api/v1/jobs?state=generating", None).await;
        assert_eq!(jobs[0]["generation_progress"], "10%: 1/10");
        assert_eq!(jobs[0]["generation_device"], "CPU");
        // Crash: abort everything without any graceful shutdown.
        worker.abort();
        let _ = worker.await;
        app.state.store.close().await;
    }

    // "Restart": a brand-new process-equivalent on the same data directory.
    let app = build(Config::from_toml(&toml).unwrap()).await.unwrap();
    let router = voxloom_server::api::router(app.state.clone(), &app.config.server);
    let (_, before) = call(&router, "GET", &format!("/api/v1/jobs/{job}"), None).await;
    assert_eq!(
        before["state"], "generating",
        "state is durable across restarts"
    );
    assert_eq!(
        before["completed_stages"],
        json!(["extracting"]),
        "checkpoint is durable across restarts"
    );
    let (_stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let _worker = tokio::spawn(app.worker.run(stop_rx));
    let done = wait_for_state(&router, &job, "completed").await;
    assert_eq!(
        done["attempt"], 2,
        "the interrupted run counts as an attempt"
    );
    let _ = Arc::new(0); // keep Arc import used on all cfgs
}

#[tokio::test]
async fn api_requires_token_when_configured_and_validates_input() {
    let abs = mock_abs().await;
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("VOXLOOM_E2E_API_TOKEN", "api-secret");
    let toml = format!(
        "[auth]\ntoken = {{ env = \"VOXLOOM_E2E_API_TOKEN\" }}\n{}",
        config_toml(dir.path(), &abs.uri(), "")
    );
    std::env::set_var("VOXLOOM_E2E_ABS_TOKEN", "e2e-token");
    let app = build(Config::from_toml(&toml).unwrap()).await.unwrap();
    let router = voxloom_server::api::router(app.state.clone(), &app.config.server);

    assert_eq!(
        call(&router, "GET", "/api/v1/jobs", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let bad = Request::get("/api/v1/jobs")
        .header("authorization", "Bearer wrong")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(bad).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let good = Request::get("/api/v1/jobs")
        .header("authorization", "Bearer api-secret")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(good).await.unwrap().status(),
        StatusCode::OK
    );
    // Health stays open for probes.
    assert_eq!(
        call(&router, "GET", "/api/v1/health/live", None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(&router, "GET", "/api/v1/health/ready", None).await.0,
        StatusCode::OK
    );

    let auth = |m: &str, u: &str, b: Option<Value>| {
        let mut r = Request::builder()
            .method(m)
            .uri(u)
            .header("authorization", "Bearer api-secret");
        if b.is_some() {
            r = r.header("content-type", "application/json");
        }
        let r = r
            .body(b.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        router.clone().oneshot(r)
    };
    assert_eq!(
        auth("GET", "/api/v1/jobs/not-a-uuid", None)
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        auth(
            "POST",
            "/api/v1/books/00000000-0000-0000-0000-000000000000/audiobook",
            None
        )
        .await
        .unwrap()
        .status(),
        StatusCode::NOT_FOUND
    );
    // Profiles may only reference configured providers, never URLs.
    let put = |tts: &str| json!({"kind":"podcast","name":"P","language":"en","tts_provider":tts,"speakers":[{"name":"A","voice":"v"},{"name":"B","voice":"w"}]});
    assert_eq!(
        auth(
            "PUT",
            "/api/v1/profiles/mine",
            Some(put("http://169.254.169.254/"))
        )
        .await
        .unwrap()
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        auth("PUT", "/api/v1/profiles/mine", Some(put("local-tts")))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    // Unknown JSON fields are rejected rather than silently ignored.
    let r = auth(
        "PUT",
        "/api/v1/profiles/x",
        Some(json!({"kind":"audiobook","name":"x","language":"en","endpoint":"http://x"})),
    )
    .await
    .unwrap();
    assert!(r.status().is_client_error());
}
