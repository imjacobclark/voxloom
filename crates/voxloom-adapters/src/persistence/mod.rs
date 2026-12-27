//! SQLite persistence (SQLx). Implements every repository port on one pool.

mod sqlite;

pub use sqlite::SqliteStore;
