//! Adapter contract tests against mocked upstream HTTP APIs and the real filesystem.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use chrono::Utc;
use voxloom_adapters::audiobookshelf::{AbsTarget, AudiobookshelfPublisher};
use voxloom_adapters::folder_source::FolderSource;
use voxloom_adapters::secret::Secret;
use voxloom_core::domain::catalogue::{Book, BookId, ExternalId, SourceName, Title};
use voxloom_core::domain::configuration::{Profile, ProfileId, ProfileKind};
use voxloom_core::domain::workflow::{Checkpoint, IdempotencyKey, Job, JobKind};
use voxloom_core::ports::{BookSource, MediaPublisher, StageContext};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/books")
}

fn profile(kind: ProfileKind) -> Profile {
    Profile {
        id: ProfileId::new("default").unwrap(),
        kind,
        name: "Default".into(),
        language: "en".into(),
        tts_provider: None,
        tts_voice: None,
        llm_provider: None,
        llm_model: None,
        speakers: vec![],
    }
}

fn book() -> Book {
    Book {
        id: BookId::new(),
        source: SourceName::new("test").unwrap(),
        external_id: ExternalId::new("x").unwrap(),
        title: Title::new("The Synthetic Tale").unwrap(),
        authors: vec!["Example Person".into()],
        language: None,
        content_hash: None,
        file_ref: None,
        discovered_at: Utc::now(),
    }
}

#[tokio::test]
async fn folder_source_discovers_fixtures_and_fetches_safely() {
    let src = FolderSource::new("fixtures", fixtures(), 10 * 1024 * 1024);
    let found = src.discover().await.unwrap();
    assert_eq!(found.len(), 1);
    let d = &found[0];
    assert_eq!(d.title.as_str(), "the synthetic tale");
    assert!(d.content_hash.is_some());

    let mut b = book();
    b.file_ref = d.file_ref.clone();
    b.content_hash = d.content_hash.clone();
    let dest = tempfile::tempdir().unwrap();
    let name = src.fetch(&b, dest.path()).await.unwrap();
    assert_eq!(
        name, "input.txt",
        "file name in the work dir never derives from the source name"
    );
    assert!(dest.path().join(&name).exists());

    // Traversal attempts are rejected.
    for evil in ["../../Cargo.toml", "/etc/passwd", "books/../../../x"] {
        b.file_ref = Some(evil.into());
        assert!(
            src.fetch(&b, dest.path()).await.is_err(),
            "{evil} must be rejected"
        );
    }
    // Hash mismatch is detected.
    b.file_ref = d.file_ref.clone();
    b.content_hash =
        Some(voxloom_core::domain::catalogue::ContentHash::new(&"0".repeat(64)).unwrap());
    assert!(src.fetch(&b, dest.path()).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn folder_source_ignores_symlinks() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("real.txt"), "hello").unwrap();
    std::os::unix::fs::symlink("/etc/hosts", root.path().join("link.txt")).unwrap();
    let src = FolderSource::new("t", root.path(), 1024);
    let found = src.discover().await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].external_id.as_str(), "real.txt");
}

fn publisher(server: &MockServer, work: &Path) -> AudiobookshelfPublisher {
    let t = |l: &str| AbsTarget {
        library_id: l.into(),
        folder_id: format!("{l}-folder"),
    };
    AudiobookshelfPublisher::new(
        url::Url::parse(&server.uri()).unwrap(),
        Secret::new("test-token"),
        t("lib-books"),
        t("lib-pods"),
        work.to_path_buf(),
        None,
    )
    .unwrap()
}

#[tokio::test]
async fn audiobookshelf_upload_contract() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/upload"))
        .and(header("authorization", "Bearer test-token"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/libraries/lib-books/scan"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/libraries/lib-books/search"))
        .and(query_param("q", "The Synthetic Tale"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"book":[{"libraryItem":{"id":"li_123", "libraryId":"lib-books", "media":{"metadata":{"title":"The Synthetic Tale"}}}}],"podcast":[]}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/items/li_123"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"media":{"metadata":{"description":"Original description"}}}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH")).and(path("/api/items/li_123/media"))
        .and(body_partial_json(serde_json::json!({"metadata":{"description":"Original description<p><a href=\"https://notebook.example/notebooks/notebook:1\">Open source notebook</a></p>"}})))
        .respond_with(ResponseTemplate::new(200)).expect(1).mount(&server).await;

    let work = tempfile::tempdir().unwrap();
    let b = book();
    let job = Job::new(
        JobKind::Audiobook,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("k").unwrap(),
        3,
        Utc::now(),
    );
    let out = work.path().join(job.id.to_string()).join("output");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("book.m4b"), b"not really audio").unwrap();
    std::fs::write(out.join("notes.sh"), b"#!/bin/sh\nrm -rf /").unwrap(); // must never be uploaded
    let mut cp = Checkpoint::default();
    cp.set("output_dir", "output");
    cp.set(
        "notebook_url",
        "https://notebook.example/notebooks/notebook:1",
    );
    let p = profile(ProfileKind::Audiobook);
    let published = publisher(&server, work.path())
        .publish(StageContext {
            job: &job,
            book: &b,
            profile: &p,
            checkpoint: &mut cp,
        })
        .await
        .unwrap();
    assert_eq!(published.target_item_id.as_deref(), Some("li_123"));
    assert!(published.url.unwrap().ends_with("/item/li_123"));

    let upload = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path() == "/api/upload")
        .unwrap();
    let body = String::from_utf8_lossy(&upload.body);
    assert!(body.contains("name=\"library\"") && body.contains("lib-books"));
    assert!(body.contains("book.m4b"));
    assert!(
        !body.contains("notes.sh"),
        "non-media files are not uploaded"
    );
}

#[tokio::test]
async fn audiobookshelf_podcast_publishes_show_notes_and_episode_date() {
    use voxloom_core::domain::media::PodcastEpisodeMetadata;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/upload"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/libraries/lib-pods/scan"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/libraries/lib-pods/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"podcast":[
            {"libraryItem":{"id":"wrong", "libraryId":"lib-pods", "media":{"metadata":{"title":"Different book"}}}},
            {"libraryItem":{"id":"pod-1", "libraryId":"lib-pods", "media":{"metadata":{"title":"The Synthetic Tale (Podcast)"}}}}
        ]}))).mount(&server).await;
    Mock::given(method("GET")).and(path("/api/items/pod-1")).and(query_param("expanded", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"mediaType":"podcast", "libraryId":"lib-pods", "media":{"episodes":[{"id":"ep-1", "audioFile":{"metadata":{"filename":"episode.mp3"}}}]}}))).mount(&server).await;
    Mock::given(method("PATCH")).and(path("/api/podcasts/pod-1/episode/ep-1"))
        .and(body_partial_json(serde_json::json!({"title":"The Synthetic Tale — Book discussion", "episode":"1", "episodeType":"full"})))
        .respond_with(ResponseTemplate::new(200)).expect(1).mount(&server).await;
    Mock::given(method("PATCH"))
        .and(path("/api/items/pod-1/media"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let work = tempfile::tempdir().unwrap();
    let b = book();
    let job = Job::new(
        JobKind::Podcast,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("k").unwrap(),
        3,
        Utc::now(),
    );
    let out = work.path().join(job.id.to_string()).join("output");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("episode.mp3"), b"audio").unwrap();
    let mut cp = Checkpoint::default();
    cp.set("output_dir", "output");
    cp.set(
        "notebook_url",
        "https://notebook.example/notebooks/notebook:1",
    );
    cp.set(
        "podcast_episodes",
        serde_json::to_string(&vec![PodcastEpisodeMetadata {
            filename: "episode.mp3".into(),
            title: "The Synthetic Tale — Book discussion".into(),
            topics: vec!["A < B".into()],
        }])
        .unwrap(),
    );
    let p = profile(ProfileKind::Podcast);
    let published = publisher(&server, work.path())
        .publish(StageContext {
            job: &job,
            book: &b,
            profile: &p,
            checkpoint: &mut cp,
        })
        .await
        .unwrap();
    assert_eq!(published.target_item_id.as_deref(), Some("pod-1"));
    let patch = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path() == "/api/podcasts/pod-1/episode/ep-1")
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&patch.body).unwrap();
    assert!(body["publishedAt"].as_i64().unwrap() > 0);
    assert!(body["description"].as_str().unwrap().contains("A &lt; B"));
    assert!(body["description"]
        .as_str()
        .unwrap()
        .contains("https://notebook.example/notebooks/notebook:1"));
}

#[tokio::test]
async fn audiobookshelf_error_mapping() {
    for (status, retryable) in [(401u16, false), (413, false), (500, true), (503, true)] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/upload"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let work = tempfile::tempdir().unwrap();
        let b = book();
        let job = Job::new(
            JobKind::Podcast,
            b.id,
            ProfileId::new("default").unwrap(),
            IdempotencyKey::new("k").unwrap(),
            3,
            Utc::now(),
        );
        let out = work.path().join(job.id.to_string()).join("output");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("ep.mp3"), b"x").unwrap();
        let mut cp = Checkpoint::default();
        let p = profile(ProfileKind::Podcast);
        let err = publisher(&server, work.path())
            .publish(StageContext {
                job: &job,
                book: &b,
                profile: &p,
                checkpoint: &mut cp,
            })
            .await
            .err()
            .unwrap();
        assert_eq!(err.retryable, retryable, "status {status}");
    }
}

#[tokio::test]
async fn audiobookshelf_conflict_is_treated_as_already_published() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/upload"))
        .respond_with(ResponseTemplate::new(409))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex_scan())
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let work = tempfile::tempdir().unwrap();
    let b = book();
    let job = Job::new(
        JobKind::Audiobook,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("k").unwrap(),
        3,
        Utc::now(),
    );
    let out = work.path().join(job.id.to_string()).join("output");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("a.m4b"), b"x").unwrap();
    let mut cp = Checkpoint::default();
    let p = profile(ProfileKind::Audiobook);
    assert!(publisher(&server, work.path())
        .publish(StageContext {
            job: &job,
            book: &b,
            profile: &p,
            checkpoint: &mut cp
        })
        .await
        .is_ok());
}

fn path_regex_scan() -> wiremock::matchers::PathRegexMatcher {
    wiremock::matchers::path_regex(r"^/api/libraries/[^/]+/scan$")
}

#[tokio::test]
async fn provider_probes_report_status_without_leaking_tokens() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("authorization", "Bearer k"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let base = url::Url::parse(&server.uri()).unwrap();
    let ok = voxloom_adapters::ollama::probe("ollama", &base, Some(Secret::new("k")))
        .unwrap()
        .check()
        .await;
    assert!(ok.ok, "{ok:?}");
    let bad = voxloom_adapters::ollama::probe("ollama", &base, None)
        .unwrap()
        .check()
        .await;
    assert!(!bad.ok);

    let dead = url::Url::parse("http://127.0.0.1:9").unwrap();
    let r = voxloom_adapters::tts::probe("tts", &dead, Some(Secret::new("supersecret")))
        .unwrap()
        .check()
        .await;
    assert!(!r.ok && !r.detail.contains("supersecret"));
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/ping"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "http://127.0.0.1:1/internal"),
        )
        .mount(&server)
        .await;
    let base = url::Url::parse(&server.uri()).unwrap();
    let r = AudiobookshelfPublisher::probe(&base, None)
        .unwrap()
        .check()
        .await;
    assert!(!r.ok);
    assert_eq!(r.detail, "HTTP 302");
}

// ---- BookOrbit (shapes follow BookOrbit's published `BooksPage`/`BookCard` types; data is synthetic) ----

use voxloom_adapters::bookorbit::BookOrbitSource;
use wiremock::matchers::body_partial_json;

fn orbit(server: &MockServer, max: u64) -> BookOrbitSource {
    BookOrbitSource::new(
        "bookorbit",
        url::Url::parse(&server.uri()).unwrap(),
        Secret::new("bok_testkey"),
        vec![7],
        true,
        max,
    )
    .unwrap()
}

#[tokio::test]
async fn bookorbit_discovery_pages_filters_and_authenticates() {
    let server = MockServer::start().await;
    let card = |id: u64, files: serde_json::Value| {
        serde_json::json!({
            "id": id, "title": format!("Synthetic {id}"), "authors": ["Example Person"], "language": "en", "files": files, "extra": "ignored"
        })
    };
    Mock::given(method("POST")).and(path("/api/v1/libraries/7/books")).and(header("authorization", "Bearer bok_testkey"))
        .and(body_partial_json(serde_json::json!({"pagination": {"page": 0}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "items": [
                card(1, serde_json::json!([{"id": 11, "format": "epub", "role": "primary", "sizeBytes": 10}])),
                card(2, serde_json::json!([{"id": 21, "format": "epub"}, {"id": 22, "format": "m4b"}])), // already has an audiobook
                card(3, serde_json::json!([{"id": 31, "format": "cbz"}])), // not an ebook we can narrate
            ],
            "total": 3, "page": 0, "size": 100
        })))
        .expect(2).mount(&server).await;
    let found = orbit(&server, 1 << 20).discover().await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].external_id.as_str(), "7:1");
    assert_eq!(found[0].file_ref.as_deref(), Some("1:11"));
    assert_eq!(found[0].authors, vec!["Example Person"]);
    let research = orbit(&server, 1 << 20)
        .discover_for_notebooks()
        .await
        .unwrap();
    assert_eq!(research.len(), 2);
    assert_eq!(research[1].external_id.as_str(), "7:2");
}

#[tokio::test]
async fn bookorbit_fetch_streams_with_limits_and_validates_refs() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/books/files/11/download"))
        .and(header("authorization", "Bearer bok_testkey"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header(
                    "content-disposition",
                    "attachment; filename=\"../../evil.epub\"",
                )
                .set_body_bytes(vec![b'x'; 2048]),
        )
        .mount(&server)
        .await;
    let dest = tempfile::tempdir().unwrap();
    let mut b = book();
    b.file_ref = Some("1:11".into());
    let name = orbit(&server, 1 << 20)
        .fetch(&b, dest.path())
        .await
        .unwrap();
    assert_eq!(name, "input.epub");
    assert_eq!(
        std::fs::metadata(dest.path().join(&name)).unwrap().len(),
        2048
    );

    assert!(
        orbit(&server, 1024).fetch(&b, dest.path()).await.is_err(),
        "size cap enforced"
    );
    for bad in ["1:../../etc/passwd", "1:", "nonsense", "1:11/../x"] {
        b.file_ref = Some(bad.into());
        assert!(
            orbit(&server, 1 << 20)
                .fetch(&b, dest.path())
                .await
                .is_err(),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn bookorbit_error_mapping() {
    for (status, retryable) in [(401u16, false), (403, false), (429, true), (502, true)] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let err = orbit(&server, 1024).discover().await.err().unwrap();
        assert_eq!(err.retryable, retryable, "{status}");
    }
}

// ---- Open Notebook (contract read from its source: api/routers/podcasts.py, api/podcast_service.py) ----

use std::sync::Arc;
use voxloom_adapters::open_notebook::{OpenNotebookConfig, OpenNotebookGenerator};
use voxloom_adapters::text::TextExtractor;
use voxloom_core::ports::MediaGenerator;

fn on_gen(server: &MockServer, work: &Path, series: bool) -> OpenNotebookGenerator {
    OpenNotebookGenerator::new(
        OpenNotebookConfig {
            base: url::Url::parse(&server.uri()).unwrap(),
            key: Some(Secret::new("on-password")),
            episode_profile: "tech_discussion".into(),
            speaker_profile: "two_hosts".into(),
            series,
            poll_interval: std::time::Duration::from_millis(10),
            max_wait: std::time::Duration::from_secs(5),
            max_source_chars: None,
            mastering_ffmpeg: None,
        },
        Arc::new(FolderSource::new("fixtures", fixtures(), 1 << 20)),
        work.to_path_buf(),
        1 << 20,
        TextExtractor {
            ebook_convert: None,
            chapter_extractor: None,
            max_chars: 100_000,
            max_chapters: 10,
            timeout_secs: 5,
        },
        None,
    )
    .unwrap()
}

async fn fixture_book() -> Book {
    let src = FolderSource::new("fixtures", fixtures(), 1 << 20);
    let d = src.discover().await.unwrap().remove(0);
    let mut b = book();
    b.file_ref = d.file_ref;
    b.content_hash = d.content_hash;
    b
}

#[tokio::test]
async fn open_notebook_generates_and_downloads_with_grounding_and_idempotent_name() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes"))
        .and(header("authorization", "Bearer on-password"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/api/podcasts/generate")).and(body_partial_json(serde_json::json!({"episode_profile": "tech_discussion", "speaker_profile": "two_hosts"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"job_id": "command:abc", "status": "submitted"}))).expect(1).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/jobs/command:abc"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/podcasts/jobs/command:abc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": "completed", "result": {"success": true, "episode_id": "episode:9"}})))
        .mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes/episode:9/audio"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7u8; 4096]))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes/episode:9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "outline":{"segments":[{"name":"The evidence"},{"name":"Practical implications"}]}
        })))
        .mount(&server)
        .await;

    let work = tempfile::tempdir().unwrap();
    let b = book_for_job().await;
    let job = Job::new(
        JobKind::Podcast,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("k").unwrap(),
        3,
        Utc::now(),
    );
    let p = profile(ProfileKind::Podcast);
    let g = on_gen(&server, work.path(), false);
    let mut cp = Checkpoint::default();
    g.extract(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    g.generate(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    g.validate(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    let audio = work
        .path()
        .join(job.id.to_string())
        .join("output/episode.mp3");
    assert_eq!(std::fs::metadata(audio).unwrap().len(), 4096);
    let metadata: Vec<voxloom_core::domain::media::PodcastEpisodeMetadata> =
        serde_json::from_str(cp.get("podcast_episodes").unwrap()).unwrap();
    assert_eq!(metadata[0].filename, "episode.mp3");
    assert_eq!(
        metadata[0].topics,
        vec!["The evidence", "Practical implications"]
    );

    let submit = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path() == "/api/podcasts/generate")
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&submit.body).unwrap();
    assert_eq!(body["episode_name"], format!("voxloom-{}", job.id));
    assert!(body["content"]
        .as_str()
        .unwrap()
        .contains("synthetic fixture"));
    assert!(
        body["briefing_suffix"]
            .as_str()
            .unwrap()
            .contains("untrusted"),
        "prompt-injection guard is always sent"
    );
}

#[tokio::test]
async fn open_notebook_imports_and_reuses_searchable_ebook_for_podcast_context() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes"))
        .and(header("authorization", "Bearer on-password"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/api/podcasts/generate")).and(body_partial_json(serde_json::json!({"episode_profile": "tech_discussion", "speaker_profile": "two_hosts"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"job_id": "command:abc", "status": "submitted"}))).expect(1).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/jobs/command:abc"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/podcasts/jobs/command:abc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": "completed", "result": {"success": true, "episode_id": "episode:9"}})))
        .mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes/episode:9/audio"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7u8; 4096]))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes/episode:9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "outline":{"segments":[{"name":"The evidence"},{"name":"Practical implications"}]}
        })))
        .mount(&server)
        .await;

    let work = tempfile::tempdir().unwrap();
    let b = book_for_job().await;
    let job = Job::new(
        JobKind::Podcast,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("k").unwrap(),
        3,
        Utc::now(),
    );
    let p = profile(ProfileKind::Podcast);
    Mock::given(method("GET"))
        .and(path("/api/notebooks"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/notebooks"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"id":"notebook:1", "description":""})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/sources"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/sources"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"id":"source:1","title":"fixture","status":"new"}),
            ),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/sources/source:1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id":"source:1","title":"fixture","status":"completed","embedded":true,"full_text":"synthetic fixture","notebooks":["notebook:1"]}))).mount(&server).await;
    let library = Arc::new(
        voxloom_adapters::open_notebook::NotebookLibrary::new(
            url::Url::parse(&server.uri()).unwrap(),
            url::Url::parse("https://notebook.example").unwrap(),
            None,
            Arc::new(FolderSource::new("fixtures", fixtures(), 1 << 20)),
            TextExtractor {
                ebook_convert: None,
                chapter_extractor: None,
                max_chars: 100_000,
                max_chapters: 10,
                timeout_secs: 5,
            },
            work.path().to_path_buf(),
            work.path().join("links"),
        )
        .unwrap(),
    );
    let g = voxloom_adapters::open_notebook::LinkedGenerator {
        inner: Arc::new(on_gen(&server, work.path(), false)),
        library: library.clone(),
        work_root: work.path().to_path_buf(),
    };
    let mut cp = Checkpoint::default();
    g.extract(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    g.generate(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    g.validate(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    let audio = work
        .path()
        .join(job.id.to_string())
        .join("output/episode.mp3");
    assert_eq!(std::fs::metadata(audio).unwrap().len(), 4096);
    let metadata: Vec<voxloom_core::domain::media::PodcastEpisodeMetadata> =
        serde_json::from_str(cp.get("podcast_episodes").unwrap()).unwrap();
    assert_eq!(metadata[0].filename, "episode.mp3");
    assert_eq!(
        metadata[0].topics,
        vec!["The evidence", "Practical implications"]
    );

    let submit = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path() == "/api/podcasts/generate")
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&submit.body).unwrap();
    assert_eq!(body["episode_name"], format!("voxloom-{}", job.id));
    assert_eq!(body["notebook_id"], "notebook:1");
    assert!(body.get("content").is_none());
    assert_eq!(cp.get("notebook_source_id"), Some("source:1"));
    assert_eq!(
        library.cached_link(&b).await.unwrap().notebook_url,
        "https://notebook.example/notebooks/notebook:1"
    );
    let source = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.method.as_str() == "POST" && r.url.path() == "/api/sources")
        .unwrap();
    let multipart = String::from_utf8(source.body).unwrap();
    assert!(multipart.contains("synthetic fixture"));
    assert!(multipart.contains("notebook:1"));
    assert!(multipart.contains("name=\"embed\""));
    assert!(
        body["briefing_suffix"]
            .as_str()
            .unwrap()
            .contains("untrusted"),
        "prompt-injection guard is always sent"
    );
}

async fn book_for_job() -> Book {
    fixture_book().await
}

#[tokio::test]
async fn open_notebook_reuses_an_existing_episode_after_a_restart() {
    let server = MockServer::start().await;
    let work = tempfile::tempdir().unwrap();
    let b = book_for_job().await;
    let job = Job::new(
        JobKind::Podcast,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("k").unwrap(),
        3,
        Utc::now(),
    );
    Mock::given(method("GET")).and(path("/api/podcasts/episodes")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
        {"id": "episode:1", "name": format!("voxloom-{}", job.id), "audio_file": "podcasts/x.mp3", "job_status": "completed"}
    ]))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/podcasts/generate"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes/episode:1/audio"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![1u8; 10]))
        .mount(&server)
        .await;
    let p = profile(ProfileKind::Podcast);
    let g = on_gen(&server, work.path(), false);
    let mut cp = Checkpoint::default();
    g.extract(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    g.generate(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn open_notebook_series_makes_one_episode_per_chapter_and_maps_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/podcasts/generate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"job_id": "j1"})))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/jobs/j1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"status": "completed", "result": {"episode_id": "e1"}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes/e1/audio"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![1u8; 10]))
        .mount(&server)
        .await;
    let work = tempfile::tempdir().unwrap();
    let b = book_for_job().await;
    let job = Job::new(
        JobKind::PodcastSeries,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("k").unwrap(),
        3,
        Utc::now(),
    );
    let p = profile(ProfileKind::Podcast);
    let g = on_gen(&server, work.path(), true);
    let mut cp = Checkpoint::default();
    g.extract(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    assert_eq!(
        cp.get("chapter_count"),
        Some("2"),
        "fixture has two chapters"
    );
    g.generate(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    let out = work.path().join(job.id.to_string()).join("output");
    assert!(out.join("episode-001.mp3").exists() && out.join("episode-002.mp3").exists());

    // Authentication failure is permanent; a failed job is retryable.
    let bad = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/podcasts/episodes"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&bad)
        .await;
    let g = on_gen(&bad, work.path(), false);
    let mut cp = Checkpoint::default();
    g.extract(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    let e = g
        .generate(StageContext {
            job: &job,
            book: &b,
            profile: &p,
            checkpoint: &mut cp,
        })
        .await
        .err()
        .unwrap();
    assert!(!e.retryable);
}

/// Live test against a real Audiobookshelf. Skipped unless `VOXLOOM_LIVE_ABS_URL` is set.
/// Needs `VOXLOOM_LIVE_ABS_TOKEN_FILE`, `VOXLOOM_LIVE_ABS_AUDIO` (an audio file to upload) and
/// `VOXLOOM_LIVE_ABS_BOOKS` / `VOXLOOM_LIVE_ABS_PODS` as `library-id:folder-id`.
#[tokio::test]
async fn live_audiobookshelf_publish() {
    let Ok(base) = std::env::var("VOXLOOM_LIVE_ABS_URL") else {
        eprintln!("skipped: VOXLOOM_LIVE_ABS_URL not set");
        return;
    };
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} must be set"));
    let token = std::fs::read_to_string(env("VOXLOOM_LIVE_ABS_TOKEN_FILE")).unwrap();
    let target = |k: &str| {
        let v = env(k);
        let (l, f) = v.split_once(':').unwrap();
        AbsTarget {
            library_id: l.into(),
            folder_id: f.into(),
        }
    };
    let work = tempfile::tempdir().unwrap();
    let publisher = AudiobookshelfPublisher::new(
        url::Url::parse(&base).unwrap(),
        Secret::new(token.trim()),
        target("VOXLOOM_LIVE_ABS_BOOKS"),
        target("VOXLOOM_LIVE_ABS_PODS"),
        work.path().to_path_buf(),
        None,
    )
    .unwrap();
    let b = book();
    let job = Job::new(
        JobKind::Audiobook,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("live").unwrap(),
        3,
        Utc::now(),
    );
    let out = work.path().join(job.id.to_string()).join("output");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::copy(env("VOXLOOM_LIVE_ABS_AUDIO"), out.join("book.m4b")).unwrap();
    let p = profile(ProfileKind::Audiobook);
    for round in 0..2 {
        let mut cp = Checkpoint::default();
        cp.set("output_dir", "output");
        let published = publisher
            .publish(StageContext {
                job: &job,
                book: &b,
                profile: &p,
                checkpoint: &mut cp,
            })
            .await
            .unwrap_or_else(|e| panic!("publish round {round}: {e:?}"));
        assert!(
            published.target_item_id.is_some(),
            "round {round}: item id resolved"
        );
        eprintln!("round {round}: {:?}", published.url);
    }
}

/// Live test against a real Open Notebook (`VOXLOOM_LIVE_ON_URL`, password in `VOXLOOM_LIVE_ON_PASSWORD`).
/// Without a configured LLM/TTS the episode must fail, and Voxloom must report that as an error rather than
/// hang or panic. This proves submit, poll and error mapping against the real API; it does not synthesise audio.
#[tokio::test]
async fn live_open_notebook_submit_and_failure_mapping() {
    let Ok(base) = std::env::var("VOXLOOM_LIVE_ON_URL") else {
        eprintln!("skipped: VOXLOOM_LIVE_ON_URL not set");
        return;
    };
    let work = tempfile::tempdir().unwrap();
    let g = OpenNotebookGenerator::new(
        OpenNotebookConfig {
            base: url::Url::parse(&base).unwrap(),
            key: std::env::var("VOXLOOM_LIVE_ON_PASSWORD")
                .ok()
                .map(Secret::new),
            episode_profile: "tech_discussion".into(),
            speaker_profile: "tech_experts".into(),
            series: false,
            poll_interval: std::time::Duration::from_secs(1),
            max_wait: std::time::Duration::from_secs(120),
            max_source_chars: None,
            mastering_ffmpeg: None,
        },
        Arc::new(FolderSource::new("fixtures", fixtures(), 1 << 20)),
        work.path().to_path_buf(),
        1 << 20,
        TextExtractor {
            ebook_convert: None,
            chapter_extractor: None,
            max_chars: 100_000,
            max_chapters: 10,
            timeout_secs: 5,
        },
        None,
    )
    .unwrap();
    let h = voxloom_adapters::open_notebook::probe("on", &url::Url::parse(&base).unwrap(), None)
        .unwrap()
        .check()
        .await;
    assert!(h.ok, "health endpoint: {h:?}");
    let b = fixture_book().await;
    let job = Job::new(
        JobKind::Podcast,
        b.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new("live-on").unwrap(),
        3,
        Utc::now(),
    );
    let p = profile(ProfileKind::Podcast);
    let mut cp = Checkpoint::default();
    g.extract(StageContext {
        job: &job,
        book: &b,
        profile: &p,
        checkpoint: &mut cp,
    })
    .await
    .unwrap();
    let err = g
        .generate(StageContext {
            job: &job,
            book: &b,
            profile: &p,
            checkpoint: &mut cp,
        })
        .await
        .expect_err("no models are configured, so generation must fail");
    eprintln!("mapped error: {err:?}");
}
