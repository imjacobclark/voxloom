//! SQLite integration tests: durability, idempotency, claiming and optimistic concurrency.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use chrono::{Duration, Utc};
use voxloom_adapters::persistence::SqliteStore;
use voxloom_core::domain::catalogue::{Book, BookId, ExternalId, SourceName, Title};
use voxloom_core::domain::configuration::ProfileId;
use voxloom_core::domain::workflow::{
    IdempotencyKey, Job, JobCommand, JobKind, JobState, RetryPolicy,
};
use voxloom_core::errors::RepoError;
use voxloom_core::ports::{BookRepository, JobFilter, JobRepository};

fn book(ext: &str) -> Book {
    Book {
        id: BookId::new(),
        source: SourceName::new("test").unwrap(),
        external_id: ExternalId::new(ext).unwrap(),
        title: Title::new("Synthetic Tale").unwrap(),
        authors: vec!["Example Person".into()],
        language: Some("en".into()),
        content_hash: None,
        file_ref: Some("a.txt".into()),
        discovered_at: Utc::now(),
    }
}

fn queued_job(book: &Book, key: &str) -> Job {
    let now = Utc::now();
    let mut j = Job::new(
        JobKind::Audiobook,
        book.id,
        ProfileId::new("default").unwrap(),
        IdempotencyKey::new(key).unwrap(),
        3,
        now,
    );
    j.apply(JobCommand::Enqueue, now).unwrap();
    j
}

#[tokio::test]
async fn book_upsert_is_stable_by_source_and_external_id() {
    let s = SqliteStore::open_in_memory().await.unwrap();
    let (first, created) = s.upsert(&book("x")).await.unwrap();
    assert!(created);
    let (second, created) = s.upsert(&book("x")).await.unwrap();
    assert!(!created);
    assert_eq!(first.id, second.id);
    assert_eq!(BookRepository::list(&s, 10, 0).await.unwrap().len(), 1);
}

#[tokio::test]
async fn submission_is_idempotent() {
    let s = SqliteStore::open_in_memory().await.unwrap();
    let (b, _) = s.upsert(&book("x")).await.unwrap();
    let (j1, c1) = s.insert_if_absent(&queued_job(&b, "same")).await.unwrap();
    let (j2, c2) = s.insert_if_absent(&queued_job(&b, "same")).await.unwrap();
    assert!(c1 && !c2);
    assert_eq!(j1.id, j2.id);
}

#[tokio::test]
async fn claim_respects_order_backoff_and_is_exclusive() {
    let s = SqliteStore::open_in_memory().await.unwrap();
    let (b, _) = s.upsert(&book("x")).await.unwrap();
    let (j1, _) = s.insert_if_absent(&queued_job(&b, "1")).await.unwrap();
    let mut delayed = queued_job(&b, "2");
    delayed.not_before = Some(Utc::now() + Duration::hours(1));
    s.insert_if_absent(&delayed).await.unwrap();

    let now = Utc::now();
    let claimed = s.claim_next(now).await.unwrap().expect("one due job");
    assert_eq!(claimed.id, j1.id);
    assert_eq!(claimed.state, JobState::Extracting);
    assert_eq!(claimed.attempt, 1);
    assert!(
        s.claim_next(now).await.unwrap().is_none(),
        "delayed job is not yet due and first is taken"
    );
    assert!(
        s.claim_next(now + Duration::hours(2))
            .await
            .unwrap()
            .is_some(),
        "due after backoff"
    );
}

#[tokio::test]
async fn claim_prioritizes_measured_short_sources() {
    let s = SqliteStore::open_in_memory().await.unwrap();
    let (long, _) = s.upsert(&book("long")).await.unwrap();
    let (short, _) = s.upsert(&book("short")).await.unwrap();
    let (unknown, _) = s.upsert(&book("unknown")).await.unwrap();
    s.record_content_size(&long, 10000, 10).await.unwrap();
    s.record_content_size(&short, 100, 1).await.unwrap();
    assert_eq!(s.content_size(&short).await.unwrap(), Some((100, Some(1))));
    for b in [&long, &unknown, &short] {
        s.insert_if_absent(&queued_job(b, b.external_id.as_str())).await.unwrap();
    }
    for b in [&short, &long, &unknown] {
        assert_eq!(s.claim_next(Utc::now()).await.unwrap().unwrap().book_id, b.id);
    }
}

#[tokio::test]
async fn stale_save_conflicts_and_cancel_flag_survives_saves() {
    let s = SqliteStore::open_in_memory().await.unwrap();
    let (b, _) = s.upsert(&book("x")).await.unwrap();
    let (j, _) = s.insert_if_absent(&queued_job(&b, "1")).await.unwrap();

    let stale = j.clone();
    let mut fresh = j.clone();
    fresh.apply(JobCommand::Cancel, Utc::now()).unwrap();
    s.save(&fresh).await.unwrap();
    let mut other = stale;
    other.apply(JobCommand::Start, Utc::now()).unwrap();
    assert!(matches!(s.save(&other).await, Err(RepoError::Conflict)));

    s.set_cancel_requested(&j.id).await.unwrap();
    let cur = JobRepository::get(&s, &j.id).await.unwrap().unwrap();
    let saved = s.save(&cur).await.unwrap();
    assert!(
        saved.cancel_requested,
        "save must not clear the cancel flag"
    );
}

#[tokio::test]
async fn state_survives_reopening_the_database_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("voxloom.db");
    let id;
    {
        let s = SqliteStore::open(&path).await.unwrap();
        let (b, _) = s.upsert(&book("x")).await.unwrap();
        let (mut j, _) = s.insert_if_absent(&queued_job(&b, "1")).await.unwrap();
        j.apply(JobCommand::Start, Utc::now()).unwrap();
        j.checkpoint.mark_done(JobState::Extracting);
        j.checkpoint.set("input", "input/input.txt");
        id = s.save(&j).await.unwrap().id;
        s.close().await;
    }
    let s = SqliteStore::open(&path).await.unwrap();
    let j = JobRepository::get(&s, &id).await.unwrap().unwrap();
    assert_eq!(j.state, JobState::Extracting);
    assert!(j.checkpoint.is_done(JobState::Extracting));
    assert_eq!(j.checkpoint.get("input"), Some("input/input.txt"));
    let counts = s.count_by_state().await.unwrap();
    assert_eq!(counts, vec![(JobState::Extracting, 1)]);
}

#[tokio::test]
async fn list_filters_by_state() {
    let s = SqliteStore::open_in_memory().await.unwrap();
    let (b, _) = s.upsert(&book("x")).await.unwrap();
    s.insert_if_absent(&queued_job(&b, "1")).await.unwrap();
    let mut failed = queued_job(&b, "2");
    failed.apply(JobCommand::Start, Utc::now()).unwrap();
    failed
        .apply(
            JobCommand::Fail {
                message: "m".into(),
                retryable: true,
            },
            Utc::now(),
        )
        .unwrap();
    s.insert_if_absent(&failed).await.unwrap();
    let only_failed = JobRepository::list(
        &s,
        &JobFilter {
            states: vec![JobState::Failed],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(only_failed.len(), 1);
    let _ = RetryPolicy::default();
}
