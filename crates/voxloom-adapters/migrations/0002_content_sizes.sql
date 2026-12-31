CREATE TABLE IF NOT EXISTS content_sizes (
    source TEXT NOT NULL,
    external_id TEXT NOT NULL,
    revision TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    PRIMARY KEY(source, external_id)
);
