//! Route a catalogue entry to its configured origin and read Linkding's archived content.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use voxloom_core::domain::catalogue::{Book, DiscoveredBook, ExternalId, SourceName, Title};
use voxloom_core::errors::StageError;
use voxloom_core::ports::BookSource;

pub struct CompositeSource {
    pub sources: Vec<Arc<dyn BookSource>>,
}

#[async_trait]
impl BookSource for CompositeSource {
    fn name(&self) -> &str {
        "multiple"
    }

    async fn discover(&self) -> Result<Vec<DiscoveredBook>, StageError> {
        Ok(self
            .discover_sources(false)
            .await?
            .into_iter()
            .map(|(_, book)| book)
            .collect())
    }

    async fn discover_sources(
        &self,
        include_existing_audio: bool,
    ) -> Result<Vec<(SourceName, DiscoveredBook)>, StageError> {
        let mut discovered = Vec::new();
        let mut success = false;
        let mut last_error = None;
        for source in &self.sources {
            match source.discover_sources(include_existing_audio).await {
                Ok(items) => {
                    discovered.extend(items);
                    success = true;
                }
                Err(e) => {
                    tracing::warn!(source = source.name(), error = %e.message, "content source discovery failed");
                    last_error = Some(e);
                }
            }
        }
        if !success {
            return Err(last_error
                .unwrap_or_else(|| StageError::permanent("no configured content sources")));
        }
        Ok(discovered)
    }

    async fn fetch(&self, book: &Book, dest_dir: &Path) -> Result<String, StageError> {
        let source = self
            .sources
            .iter()
            .find(|source| source.name() == book.source.as_str())
            .ok_or_else(|| StageError::permanent("catalogue source is no longer configured"))?;
        source.fetch(book, dest_dir).await
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LinkdingArticle {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub file: String,
}

pub struct LinkdingSource {
    pub name: String,
    pub directory: PathBuf,
    pub max_bytes: u64,
}

#[async_trait]
impl BookSource for LinkdingSource {
    fn name(&self) -> &str {
        &self.name
    }

    async fn discover(&self) -> Result<Vec<DiscoveredBook>, StageError> {
        let raw = tokio::fs::read(self.directory.join("manifest.json"))
            .await
            .map_err(|e| StageError::retryable(format!("reading Linkding export: {e}")))?;
        let articles: Vec<LinkdingArticle> = serde_json::from_slice(&raw)
            .map_err(|e| StageError::retryable(format!("invalid Linkding export: {e}")))?;
        Ok(articles
            .into_iter()
            .filter_map(|article| {
                let url = url::Url::parse(&article.url).ok()?;
                if !matches!(url.scheme(), "http" | "https") {
                    return None;
                }
                Some(DiscoveredBook {
                    external_id: ExternalId::new(&article.id.to_string()).ok()?,
                    title: Title::new(&article.title).ok()?,
                    authors: url.host_str().map(str::to_owned).into_iter().collect(),
                    language: None,
                    content_hash: None,
                    file_ref: serde_json::to_string(&article).ok(),
                })
            })
            .collect())
    }

    async fn fetch(&self, book: &Book, dest_dir: &Path) -> Result<String, StageError> {
        let article: LinkdingArticle = serde_json::from_str(book.file_ref.as_deref().unwrap_or(""))
            .map_err(|_| StageError::permanent("invalid Linkding article reference"))?;
        if article.id.to_string() != book.external_id.as_str()
            || article.file != format!("{}.html", article.id)
        {
            return Err(StageError::permanent("invalid Linkding article filename"));
        }
        let path = self.directory.join(&article.file);
        let metadata = tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|e| StageError::retryable(format!("Linkding snapshot unavailable: {e}")))?;
        if !metadata.is_file() || metadata.len() > self.max_bytes {
            return Err(StageError::permanent(
                "Linkding snapshot is not a regular file or exceeds the size limit",
            ));
        }
        tokio::fs::create_dir_all(dest_dir)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        tokio::fs::copy(path, dest_dir.join("article.html"))
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        Ok("article.html".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder_source::FolderSource;
    use voxloom_core::domain::catalogue::BookId;

    #[tokio::test]
    async fn linkding_content_keeps_its_own_identity_and_fetches_archived_html() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("books");
        let articles = dir.path().join("articles");
        tokio::fs::create_dir_all(&folder).await.unwrap();
        tokio::fs::create_dir_all(&articles).await.unwrap();
        tokio::fs::write(folder.join("example.txt"), "Book content")
            .await
            .unwrap();
        tokio::fs::write(
            articles.join("7.html"),
            "<html><body><p>Article content</p></body></html>",
        )
        .await
        .unwrap();
        tokio::fs::write(
            articles.join("manifest.json"),
            r#"[{"id":7,"title":"Article","url":"https://example.org/article","file":"7.html"}]"#,
        )
        .await
        .unwrap();
        let source = CompositeSource {
            sources: vec![
                Arc::new(FolderSource::new("books", folder, 10000)),
                Arc::new(LinkdingSource {
                    name: "linkding".into(),
                    directory: articles,
                    max_bytes: 10000,
                }),
            ],
        };
        let items = source.discover_sources(true).await.unwrap();
        assert_eq!(items.len(), 2);
        let (name, article) = items
            .into_iter()
            .find(|(name, _)| name.as_str() == "linkding")
            .unwrap();
        let book = Book {
            id: BookId::new(),
            source: name,
            external_id: article.external_id,
            title: article.title,
            authors: article.authors,
            language: article.language,
            content_hash: article.content_hash,
            file_ref: article.file_ref,
            discovered_at: chrono::Utc::now(),
        };
        let target = dir.path().join("input");
        let filename = source.fetch(&book, &target).await.unwrap();
        assert_eq!(filename, "article.html");
        assert!(tokio::fs::read_to_string(target.join(filename))
            .await
            .unwrap()
            .contains("Article content"));
    }
}
