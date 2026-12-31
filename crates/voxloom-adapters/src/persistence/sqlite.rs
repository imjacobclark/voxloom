use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow, SqliteSynchronous,
};
use sqlx::{QueryBuilder, Row, SqlitePool};
use voxloom_core::domain::catalogue::{Book, BookId, ContentHash, ExternalId, SourceName, Title};
use voxloom_core::domain::configuration::{Profile, ProfileId};
use voxloom_core::domain::media::MediaItem;
use voxloom_core::domain::workflow::{IdempotencyKey, Job, JobCommand, JobId, JobKind, JobState};
use voxloom_core::errors::RepoError;
use voxloom_core::ports::{
    BookRepository, JobFilter, JobRepository, MediaRepository, ProfileRepository,
};

#[derive(Clone)]
pub struct SqliteStore {
    pool: SqlitePool,
}

fn be(e: impl std::fmt::Display) -> RepoError {
    RepoError::Backend(e.to_string())
}

/// RFC 3339 with fixed millisecond precision, so text comparison orders chronologically.
fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_ts(s: &str) -> Result<DateTime<Utc>, RepoError> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(be)
}

impl SqliteStore {
    /// Open (creating if needed) the database file and run migrations.
    pub async fn open(path: &Path) -> Result<Self, RepoError> {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(10));
        Self::connect(opts, 8).await
    }

    /// Private in-memory database (single connection), for tests.
    pub async fn open_in_memory() -> Result<Self, RepoError> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .map_err(be)?
            .foreign_keys(true);
        Self::connect(opts, 1).await
    }

    async fn connect(opts: SqliteConnectOptions, max: u32) -> Result<Self, RepoError> {
        let pool = SqlitePoolOptions::new()
            .max_connections(max)
            .connect_with(opts)
            .await
            .map_err(be)?;
        warn_if_sqlite_outdated(&pool).await;
        migrate(&pool).await?;
        Ok(Self { pool })
    }

    pub async fn ping(&self) -> Result<(), RepoError> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(be)
    }

    pub async fn content_size(&self, book: &Book) -> Result<Option<(u64, Option<usize>)>, RepoError> {
        let revision = book.content_hash.as_ref().map(ContentHash::as_str).or(book.file_ref.as_deref()).unwrap_or("");
        let measurement: Option<(i64, Option<i64>)> = sqlx::query_as("SELECT bytes, chapter_count FROM content_sizes WHERE source=? AND external_id=? AND revision=?")
            .bind(book.source.as_str()).bind(book.external_id.as_str()).bind(revision)
            .fetch_optional(&self.pool).await.map_err(be)?;
        Ok(measurement.map(|(bytes, chapters)| (bytes as u64, chapters.map(|n| n as usize))))
    }

    pub async fn record_content_size(&self, book: &Book, bytes: u64, chapters: usize) -> Result<(), RepoError> {
        let revision = book.content_hash.as_ref().map(ContentHash::as_str).or(book.file_ref.as_deref()).unwrap_or("");
        sqlx::query("INSERT INTO content_sizes(source, external_id, revision, bytes, chapter_count) VALUES (?,?,?,?,?)
                    ON CONFLICT(source, external_id) DO UPDATE SET revision=excluded.revision, bytes=excluded.bytes, chapter_count=excluded.chapter_count")
            .bind(book.source.as_str()).bind(book.external_id.as_str()).bind(revision).bind(bytes as i64).bind(chapters as i64)
            .execute(&self.pool).await.map_err(be)?;
        Ok(())
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

/// Voxloom links the system SQLite (see ADR-0006). Releases before 3.54.0 are affected by
/// CVE-2026-119375 (stale memory exposure when a database is opened with a crafted `-wal` file).
async fn warn_if_sqlite_outdated(pool: &SqlitePool) {
    let Ok(version) = sqlx::query_scalar::<_, String>("SELECT sqlite_version()")
        .fetch_one(pool)
        .await
    else {
        return;
    };
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    if (major, minor) < (3, 54) {
        tracing::warn!(%version, "system SQLite is older than 3.54.0 (CVE-2026-119375); keep the data directory private to the service user and update SQLite");
    }
}

/// Ordered, append-only schema migrations. Never edit an applied entry; add a new one.
const MIGRATIONS: [(i64, &str); 3] = [
    (1, include_str!("../../migrations/0001_init.sql")),
    (2, include_str!("../../migrations/0002_content_sizes.sql")),
    (3, include_str!("../../migrations/0003_content_chapters.sql")),
];

async fn migrate(pool: &SqlitePool) -> Result<(), RepoError> {
    sqlx::query("CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)")
        .execute(pool)
        .await
        .map_err(be)?;
    for (version, sql) in MIGRATIONS {
        let applied: Option<i64> =
            sqlx::query_scalar("SELECT version FROM schema_migrations WHERE version = ?")
                .bind(version)
                .fetch_optional(pool)
                .await
                .map_err(be)?;
        if applied.is_some() {
            continue;
        }
        // One transaction per migration: a crash mid-way leaves no half-applied schema.
        let mut tx = pool.begin().await.map_err(be)?;
        for statement in sql.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            sqlx::query(statement).execute(&mut *tx).await.map_err(be)?;
        }
        sqlx::query("INSERT INTO schema_migrations (version, applied_at) VALUES (?, ?)")
            .bind(version)
            .bind(ts(Utc::now()))
            .execute(&mut *tx)
            .await
            .map_err(be)?;
        tx.commit().await.map_err(be)?;
    }
    Ok(())
}

fn row_to_job(row: &SqliteRow) -> Result<Job, RepoError> {
    let get = |c: &str| row.try_get::<String, _>(c).map_err(be);
    let opt = |c: &str| row.try_get::<Option<String>, _>(c).map_err(be);
    Ok(Job {
        id: get("id")?.parse::<JobId>().map_err(be)?,
        kind: get("kind")?.parse::<JobKind>().map_err(be)?,
        book_id: get("book_id")?.parse::<BookId>().map_err(be)?,
        profile_id: ProfileId::new(&get("profile_id")?).map_err(be)?,
        idempotency_key: IdempotencyKey::new(&get("idempotency_key")?).map_err(be)?,
        state: get("state")?.parse::<JobState>().map_err(be)?,
        attempt: row.try_get::<i64, _>("attempt").map_err(be)? as u32,
        max_attempts: row.try_get::<i64, _>("max_attempts").map_err(be)? as u32,
        not_before: opt("not_before")?.map(|s| parse_ts(&s)).transpose()?,
        checkpoint: serde_json::from_str(&get("checkpoint")?).map_err(be)?,
        failure: opt("failure")?
            .map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(be)?,
        cancel_requested: row.try_get::<i64, _>("cancel_requested").map_err(be)? != 0,
        version: row.try_get("version").map_err(be)?,
        created_at: parse_ts(&get("created_at")?)?,
        updated_at: parse_ts(&get("updated_at")?)?,
    })
}

fn row_to_book(row: &SqliteRow) -> Result<Book, RepoError> {
    let get = |c: &str| row.try_get::<String, _>(c).map_err(be);
    let opt = |c: &str| row.try_get::<Option<String>, _>(c).map_err(be);
    Ok(Book {
        id: get("id")?.parse::<BookId>().map_err(be)?,
        source: SourceName::new(&get("source")?).map_err(be)?,
        external_id: ExternalId::new(&get("external_id")?).map_err(be)?,
        title: Title::new(&get("title")?).map_err(be)?,
        authors: serde_json::from_str(&get("authors")?).map_err(be)?,
        language: opt("language")?,
        content_hash: opt("content_hash")?
            .map(|h| ContentHash::new(&h))
            .transpose()
            .map_err(be)?,
        file_ref: opt("file_ref")?,
        discovered_at: parse_ts(&get("discovered_at")?)?,
    })
}

#[async_trait]
impl JobRepository for SqliteStore {
    async fn insert_if_absent(&self, job: &Job) -> Result<(Job, bool), RepoError> {
        let res = sqlx::query(
            "INSERT INTO jobs (id, kind, book_id, profile_id, idempotency_key, state, attempt, max_attempts,
                               not_before, checkpoint, failure, cancel_requested, version, created_at, updated_at)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,0,0,?,?)
             ON CONFLICT(idempotency_key) DO NOTHING",
        )
        .bind(job.id.to_string())
        .bind(job.kind.as_str())
        .bind(job.book_id.to_string())
        .bind(job.profile_id.as_str())
        .bind(job.idempotency_key.as_str())
        .bind(job.state.as_str())
        .bind(job.attempt as i64)
        .bind(job.max_attempts as i64)
        .bind(job.not_before.map(ts))
        .bind(serde_json::to_string(&job.checkpoint).map_err(be)?)
        .bind(job.failure.as_ref().map(serde_json::to_string).transpose().map_err(be)?)
        .bind(ts(job.created_at))
        .bind(ts(job.updated_at))
        .execute(&self.pool)
        .await
        .map_err(be)?;
        let created = res.rows_affected() == 1;
        let row = sqlx::query("SELECT * FROM jobs WHERE idempotency_key = ?")
            .bind(job.idempotency_key.as_str())
            .fetch_one(&self.pool)
            .await
            .map_err(be)?;
        Ok((row_to_job(&row)?, created))
    }

    async fn get(&self, id: &JobId) -> Result<Option<Job>, RepoError> {
        let row = sqlx::query("SELECT * FROM jobs WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(be)?;
        row.as_ref().map(row_to_job).transpose()
    }

    async fn list(&self, filter: &JobFilter) -> Result<Vec<Job>, RepoError> {
        let mut qb = QueryBuilder::new("SELECT * FROM jobs WHERE 1=1");
        if !filter.states.is_empty() {
            qb.push(" AND state IN (");
            let mut sep = qb.separated(", ");
            for s in &filter.states {
                sep.push_bind(s.as_str());
            }
            qb.push(")");
        }
        if let Some(b) = &filter.book_id {
            qb.push(" AND book_id = ").push_bind(b.to_string());
        }
        qb.push(" ORDER BY created_at DESC, id LIMIT ")
            .push_bind(filter.limit.unwrap_or(100).min(500) as i64)
            .push(" OFFSET ")
            .push_bind(filter.offset.unwrap_or(0) as i64);
        let rows = qb.build().fetch_all(&self.pool).await.map_err(be)?;
        rows.iter().map(row_to_job).collect()
    }

    async fn save(&self, job: &Job) -> Result<Job, RepoError> {
        let res = sqlx::query(
            "UPDATE jobs SET state=?, attempt=?, max_attempts=?, not_before=?, checkpoint=?, failure=?,
                             version=version+1, updated_at=?
             WHERE id=? AND version=?",
        )
        .bind(job.state.as_str())
        .bind(job.attempt as i64)
        .bind(job.max_attempts as i64)
        .bind(job.not_before.map(ts))
        .bind(serde_json::to_string(&job.checkpoint).map_err(be)?)
        .bind(job.failure.as_ref().map(serde_json::to_string).transpose().map_err(be)?)
        .bind(ts(job.updated_at))
        .bind(job.id.to_string())
        .bind(job.version)
        .execute(&self.pool)
        .await
        .map_err(be)?;
        if res.rows_affected() == 0 {
            return if JobRepository::get(self, &job.id).await?.is_some() {
                Err(RepoError::Conflict)
            } else {
                Err(RepoError::NotFound)
            };
        }
        JobRepository::get(self, &job.id)
            .await?
            .ok_or(RepoError::NotFound)
    }

    async fn claim_next(&self, now: DateTime<Utc>) -> Result<Option<Job>, RepoError> {
        for _ in 0..8 {
            let row = sqlx::query(
                "SELECT j.* FROM jobs j JOIN books b ON j.book_id=b.id
                 LEFT JOIN content_sizes s ON s.source=b.source AND s.external_id=b.external_id
                    AND s.revision=COALESCE(b.content_hash,b.file_ref,'')
                 WHERE j.state='queued' AND (j.not_before IS NULL OR j.not_before <= ?)
                 ORDER BY s.bytes IS NULL, s.bytes, j.created_at, j.id LIMIT 1",
            )
            .bind(ts(now))
            .fetch_optional(&self.pool)
            .await
            .map_err(be)?;
            let Some(row) = row else { return Ok(None) };
            let mut job = row_to_job(&row)?;
            job.apply(JobCommand::Start, now).map_err(be)?;
            let res = sqlx::query(
                "UPDATE jobs SET state=?, attempt=?, not_before=NULL, failure=NULL, version=version+1, updated_at=?
                 WHERE id=? AND version=? AND state='queued'",
            )
            .bind(job.state.as_str())
            .bind(job.attempt as i64)
            .bind(ts(now))
            .bind(job.id.to_string())
            .bind(job.version)
            .execute(&self.pool)
            .await
            .map_err(be)?;
            if res.rows_affected() == 1 {
                job.version += 1;
                return Ok(Some(job));
            }
        }
        Ok(None)
    }

    async fn set_cancel_requested(&self, id: &JobId) -> Result<(), RepoError> {
        let res = sqlx::query("UPDATE jobs SET cancel_requested = 1 WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(be)?;
        if res.rows_affected() == 0 {
            Err(RepoError::NotFound)
        } else {
            Ok(())
        }
    }

    async fn is_cancel_requested(&self, id: &JobId) -> Result<bool, RepoError> {
        let v: Option<i64> = sqlx::query_scalar("SELECT cancel_requested FROM jobs WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(be)?;
        v.map(|v| v != 0).ok_or(RepoError::NotFound)
    }

    async fn count_by_state(&self) -> Result<Vec<(JobState, u64)>, RepoError> {
        let rows = sqlx::query("SELECT state, COUNT(*) AS n FROM jobs GROUP BY state")
            .fetch_all(&self.pool)
            .await
            .map_err(be)?;
        rows.iter()
            .map(|r| {
                let s: String = r.try_get("state").map_err(be)?;
                let n: i64 = r.try_get("n").map_err(be)?;
                Ok((s.parse::<JobState>().map_err(be)?, n as u64))
            })
            .collect()
    }
}

#[async_trait]
impl BookRepository for SqliteStore {
    async fn upsert(&self, book: &Book) -> Result<(Book, bool), RepoError> {
        let res = sqlx::query(
            "INSERT INTO books (id, source, external_id, title, authors, language, content_hash, file_ref, discovered_at)
             VALUES (?,?,?,?,?,?,?,?,?)
             ON CONFLICT(source, external_id) DO UPDATE SET
               title=excluded.title, authors=excluded.authors, language=excluded.language,
               content_hash=excluded.content_hash, file_ref=excluded.file_ref",
        )
        .bind(book.id.to_string())
        .bind(book.source.as_str())
        .bind(book.external_id.as_str())
        .bind(book.title.as_str())
        .bind(serde_json::to_string(&book.authors).map_err(be)?)
        .bind(&book.language)
        .bind(book.content_hash.as_ref().map(|h| h.as_str().to_owned()))
        .bind(&book.file_ref)
        .bind(ts(book.discovered_at))
        .execute(&self.pool)
        .await
        .map_err(be)?;
        let row = sqlx::query("SELECT * FROM books WHERE source=? AND external_id=?")
            .bind(book.source.as_str())
            .bind(book.external_id.as_str())
            .fetch_one(&self.pool)
            .await
            .map_err(be)?;
        let stored = row_to_book(&row)?;
        // An upsert that updated an existing row keeps the original id.
        let created = stored.id == book.id && res.rows_affected() > 0;
        Ok((stored, created))
    }

    async fn get(&self, id: &BookId) -> Result<Option<Book>, RepoError> {
        let row = sqlx::query("SELECT * FROM books WHERE id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(be)?;
        row.as_ref().map(row_to_book).transpose()
    }

    async fn list(&self, limit: u32, offset: u32) -> Result<Vec<Book>, RepoError> {
        let rows =
            sqlx::query("SELECT * FROM books ORDER BY discovered_at DESC, id LIMIT ? OFFSET ?")
                .bind(limit.min(500) as i64)
                .bind(offset as i64)
                .fetch_all(&self.pool)
                .await
                .map_err(be)?;
        rows.iter().map(row_to_book).collect()
    }
}

#[async_trait]
impl ProfileRepository for SqliteStore {
    async fn put(&self, profile: &Profile) -> Result<(), RepoError> {
        sqlx::query("INSERT INTO profiles (id, body) VALUES (?,?) ON CONFLICT(id) DO UPDATE SET body=excluded.body")
            .bind(profile.id.as_str())
            .bind(serde_json::to_string(profile).map_err(be)?)
            .execute(&self.pool)
            .await
            .map_err(be)?;
        Ok(())
    }

    async fn get(&self, id: &ProfileId) -> Result<Option<Profile>, RepoError> {
        let body: Option<String> = sqlx::query_scalar("SELECT body FROM profiles WHERE id=?")
            .bind(id.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(be)?;
        body.map(|b| serde_json::from_str(&b).map_err(be))
            .transpose()
    }

    async fn list(&self) -> Result<Vec<Profile>, RepoError> {
        let bodies: Vec<String> = sqlx::query_scalar("SELECT body FROM profiles ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .map_err(be)?;
        bodies
            .iter()
            .map(|b| serde_json::from_str(b).map_err(be))
            .collect()
    }
}

#[async_trait]
impl MediaRepository for SqliteStore {
    async fn record(&self, item: &MediaItem) -> Result<(), RepoError> {
        sqlx::query("INSERT INTO media (id, job_id, book_id, body, created_at) VALUES (?,?,?,?,?) ON CONFLICT(id) DO NOTHING")
            .bind(item.id.to_string())
            .bind(item.job_id.to_string())
            .bind(item.book_id.to_string())
            .bind(serde_json::to_string(item).map_err(be)?)
            .bind(ts(item.created_at))
            .execute(&self.pool)
            .await
            .map_err(be)?;
        Ok(())
    }

    async fn list(&self, book: Option<&BookId>) -> Result<Vec<MediaItem>, RepoError> {
        let rows: Vec<String> = match book {
            Some(b) => {
                sqlx::query_scalar(
                    "SELECT body FROM media WHERE book_id=? ORDER BY created_at DESC",
                )
                .bind(b.to_string())
                .fetch_all(&self.pool)
                .await
            }
            None => {
                sqlx::query_scalar("SELECT body FROM media ORDER BY created_at DESC LIMIT 500")
                    .fetch_all(&self.pool)
                    .await
            }
        }
        .map_err(be)?;
        rows.iter()
            .map(|b| serde_json::from_str(b).map_err(be))
            .collect()
    }
}
