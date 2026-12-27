//! A [`BookSource`] that watches a directory of ebook files.
//!
//! This is the integration point for any library application that can export or sync
//! ebooks to a folder. Metadata is limited to what the filesystem offers (title from the
//! file name); richer metadata requires a source adapter that speaks a supported API.
//!
//! Security: the directory is untrusted input. Symlinks are skipped, relative references
//! are resolved without `..`, and every opened path is re-checked against the canonical root.

use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use voxloom_core::domain::catalogue::{Book, ContentHash, DiscoveredBook, ExternalId, Title};
use voxloom_core::errors::StageError;
use voxloom_core::ports::BookSource;

pub const EBOOK_EXTENSIONS: [&str; 8] =
    ["epub", "mobi", "azw3", "fb2", "txt", "pdf", "kepub", "docx"];

pub struct FolderSource {
    name: String,
    root: PathBuf,
    max_bytes: u64,
}

impl FolderSource {
    pub fn new(name: impl Into<String>, root: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            name: name.into(),
            root: root.into(),
            max_bytes,
        }
    }
}

/// Resolve `rel` under `root` without allowing escape. Rejects absolute paths and `..`.
pub fn safe_join(root: &Path, rel: &str) -> Result<PathBuf, StageError> {
    let rel_path = Path::new(rel);
    if rel.is_empty() || rel_path.is_absolute() {
        return Err(StageError::permanent("invalid file reference"));
    }
    if !rel_path
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(StageError::permanent(
            "file reference escapes the library root",
        ));
    }
    Ok(root.join(rel_path))
}

fn has_ebook_extension(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EBOOK_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

async fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[async_trait]
impl BookSource for FolderSource {
    fn name(&self) -> &str {
        &self.name
    }

    async fn discover(&self) -> Result<Vec<DiscoveredBook>, StageError> {
        let mut out = Vec::new();
        let mut dirs = vec![(self.root.clone(), 0u8)];
        let mut visited = 0usize;
        while let Some((dir, depth)) = dirs.pop() {
            let mut rd = tokio::fs::read_dir(&dir)
                .await
                .map_err(|e| StageError::retryable(format!("reading library folder: {e}")))?;
            while let Some(entry) = rd
                .next_entry()
                .await
                .map_err(|e| StageError::retryable(e.to_string()))?
            {
                visited += 1;
                if visited > 100_000 {
                    return Err(StageError::permanent("library folder has too many entries"));
                }
                let path = entry.path();
                let Ok(ft) = entry.file_type().await else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    if depth < 3 {
                        dirs.push((path, depth + 1));
                    }
                    continue;
                }
                if !ft.is_file() || !has_ebook_extension(&path) {
                    continue;
                }
                let Ok(rel) = path.strip_prefix(&self.root) else {
                    continue;
                };
                let Some(rel_str) = rel.to_str() else {
                    continue;
                };
                let Ok(meta) = entry.metadata().await else {
                    continue;
                };
                if meta.len() == 0 || meta.len() > self.max_bytes {
                    continue;
                }
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("untitled")
                    .replace(['_', '.', '-'], " ");
                let (Ok(external_id), Ok(title)) = (ExternalId::new(rel_str), Title::new(&stem))
                else {
                    continue;
                };
                let hash = sha256_file(&path)
                    .await
                    .ok()
                    .and_then(|h| ContentHash::new(&h).ok());
                out.push(DiscoveredBook {
                    external_id,
                    title,
                    authors: vec![],
                    language: None,
                    content_hash: hash,
                    file_ref: Some(rel_str.to_owned()),
                });
            }
        }
        out.sort_by(|a, b| a.external_id.as_str().cmp(b.external_id.as_str()));
        Ok(out)
    }

    async fn fetch(&self, book: &Book, dest_dir: &Path) -> Result<String, StageError> {
        let rel = book
            .file_ref
            .as_deref()
            .ok_or_else(|| StageError::permanent("book has no file reference"))?;
        let src = safe_join(&self.root, rel)?;
        let canon_root = tokio::fs::canonicalize(&self.root)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        let meta = tokio::fs::symlink_metadata(&src)
            .await
            .map_err(|e| StageError::permanent(format!("ebook missing: {e}")))?;
        if !meta.is_file() {
            return Err(StageError::permanent("ebook is not a regular file"));
        }
        let canon_src = tokio::fs::canonicalize(&src)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        if !canon_src.starts_with(&canon_root) {
            return Err(StageError::permanent(
                "ebook resolves outside the library root",
            ));
        }
        if meta.len() > self.max_bytes {
            return Err(StageError::permanent(
                "ebook exceeds the configured size limit",
            ));
        }
        if let Some(expected) = &book.content_hash {
            let actual = sha256_file(&canon_src)
                .await
                .map_err(|e| StageError::retryable(e.to_string()))?;
            if actual != expected.as_str() {
                return Err(StageError::permanent(
                    "ebook changed since discovery; re-sync the library",
                ));
            }
        }
        let ext = canon_src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("bin")
            .to_ascii_lowercase();
        // Never reuse the source file name inside the work dir: it is attacker-controlled.
        let name = format!("input.{ext}");
        tokio::fs::copy(&canon_src, dest_dir.join(&name))
            .await
            .map_err(|e| StageError::retryable(format!("copying ebook: {e}")))?;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_join_rejects_escapes() {
        let root = Path::new("/lib");
        assert!(safe_join(root, "a/b.epub").is_ok());
        assert!(safe_join(root, "../b.epub").is_err());
        assert!(safe_join(root, "a/../../b.epub").is_err());
        assert!(safe_join(root, "/etc/passwd").is_err());
        assert!(safe_join(root, "").is_err());
    }
}
