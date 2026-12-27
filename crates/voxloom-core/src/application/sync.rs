use std::sync::Arc;

use crate::domain::catalogue::{Book, BookId};
use crate::errors::CoreError;
use crate::ports::{BookRepository, BookSource, Clock};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub seen: usize,
    /// Newly discovered books, to be considered for automatic generation.
    pub new_books: Vec<BookId>,
}

/// Pulls book metadata from a [`BookSource`] into the catalogue.
#[derive(Clone)]
pub struct SyncService {
    pub source: Arc<dyn BookSource>,
    pub books: Arc<dyn BookRepository>,
    pub clock: Arc<dyn Clock>,
}

impl SyncService {
    pub async fn sync(&self) -> Result<SyncReport, CoreError> {
        let discovered = self
            .source
            .discover()
            .await
            .map_err(|e| CoreError::Source(e.message))?;
        let source = crate::domain::catalogue::SourceName::new(self.source.name())?;
        let mut report = SyncReport {
            seen: discovered.len(),
            ..Default::default()
        };
        for d in discovered {
            let book = Book {
                id: BookId::new(),
                source: source.clone(),
                external_id: d.external_id,
                title: d.title,
                authors: d.authors,
                language: d.language,
                content_hash: d.content_hash,
                file_ref: d.file_ref,
                discovered_at: self.clock.now(),
            };
            let (stored, created) = self.books.upsert(&book).await?;
            if created {
                report.new_books.push(stored.id);
            }
        }
        Ok(report)
    }
}
