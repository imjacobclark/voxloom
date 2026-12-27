CREATE TABLE books (
    id           TEXT PRIMARY KEY,
    source       TEXT NOT NULL,
    external_id  TEXT NOT NULL,
    title        TEXT NOT NULL,
    authors      TEXT NOT NULL,
    language     TEXT,
    content_hash TEXT,
    file_ref     TEXT,
    discovered_at TEXT NOT NULL,
    UNIQUE (source, external_id)
);

CREATE TABLE jobs (
    id               TEXT PRIMARY KEY,
    kind             TEXT NOT NULL,
    book_id          TEXT NOT NULL REFERENCES books(id),
    profile_id       TEXT NOT NULL,
    idempotency_key  TEXT NOT NULL UNIQUE,
    state            TEXT NOT NULL,
    attempt          INTEGER NOT NULL,
    max_attempts     INTEGER NOT NULL,
    not_before       TEXT,
    checkpoint       TEXT NOT NULL,
    failure          TEXT,
    cancel_requested INTEGER NOT NULL DEFAULT 0,
    version          INTEGER NOT NULL DEFAULT 0,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);
CREATE INDEX jobs_claim_idx ON jobs (state, not_before, created_at);
CREATE INDEX jobs_book_idx ON jobs (book_id);

CREATE TABLE profiles (
    id   TEXT PRIMARY KEY,
    body TEXT NOT NULL
);

CREATE TABLE media (
    id         TEXT PRIMARY KEY,
    job_id     TEXT NOT NULL REFERENCES jobs(id),
    book_id    TEXT NOT NULL REFERENCES books(id),
    body       TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX media_book_idx ON media (book_id);
