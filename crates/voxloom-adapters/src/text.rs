//! Plain-text extraction and chapter splitting for podcast generation.
//!
//! Ebook parsing is delegated to Calibre's `ebook-convert` (the one place Calibre is required);
//! plain `.txt` input needs no external tool. The extracted text is **untrusted**: it is
//! stripped of control characters and bounded in size before anything else sees it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use voxloom_core::errors::StageError;

use crate::process::{run, CommandSpec};

/// Result of extraction: the whole text and per-chapter files, all inside the job work directory.
#[derive(Debug, Clone)]
pub struct ExtractedText {
    pub book: PathBuf,
    pub chapters_dir: PathBuf,
    pub chapter_count: usize,
}

#[derive(Debug, Clone)]
pub struct TextExtractor {
    /// Absolute path of Calibre's `ebook-convert`; required for anything but `.txt`.
    pub ebook_convert: Option<PathBuf>,
    pub chapter_extractor: Option<PathBuf>,
    pub max_chars: usize,
    pub max_chapters: usize,
    pub timeout_secs: u64,
}

impl TextExtractor {
    pub async fn extract(&self, input: &Path, work: &Path) -> Result<ExtractedText, StageError> {
        let text_dir = work.join("text");
        tokio::fs::create_dir_all(&text_dir)
            .await
            .map_err(|e| StageError::retryable(format!("creating text dir: {e}")))?;
        let ext = input
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "txt" {
            if let Some(program) = &self.chapter_extractor {
                let epub = if ext == "epub" {
                    input.to_path_buf()
                } else {
                    let tool = self.ebook_convert.clone().ok_or_else(|| {
                        StageError::permanent("Calibre is required to convert this ebook to EPUB")
                    })?;
                    let out = text_dir.join("converted.epub");
                    let spec = CommandSpec {
                        program: tool,
                        args: vec!["{in}".into(), "{out}".into()],
                        timeout_secs: self.timeout_secs,
                        env: BTreeMap::new(),
                        env_passthrough: vec!["PATH".into(), "HOME".into(), "LANG".into()],
                    };
                    let result = run(
                        &spec,
                        &[
                            ("in", &input.to_string_lossy()),
                            ("out", &out.to_string_lossy()),
                        ],
                        work,
                    )
                    .await?;
                    if !result.status_ok {
                        return Err(StageError::permanent(format!(
                            "ebook conversion failed: {}",
                            result.tail.trim()
                        )));
                    }
                    out
                };
                let spec = CommandSpec {
                    program: program.clone(),
                    args: vec!["{in}".into(), "{out}".into(), self.max_chars.to_string()],
                    timeout_secs: self.timeout_secs,
                    env: BTreeMap::new(),
                    env_passthrough: vec![],
                };
                let result = run(
                    &spec,
                    &[
                        ("in", &epub.to_string_lossy()),
                        ("out", &text_dir.to_string_lossy()),
                    ],
                    work,
                )
                .await?;
                if !result.status_ok {
                    return Err(StageError::permanent(format!(
                        "structured ebook extraction failed: {}",
                        result.tail.trim()
                    )));
                }
                let manifest = tokio::fs::read(text_dir.join("manifest.json"))
                    .await
                    .map_err(|e| StageError::retryable(e.to_string()))?;
                let manifest: serde_json::Value = serde_json::from_slice(&manifest)
                    .map_err(|e| StageError::permanent(e.to_string()))?;
                let chapter_count = manifest["chapters"]
                    .as_array()
                    .map(Vec::len)
                    .filter(|n| *n > 0)
                    .ok_or_else(|| StageError::permanent("missing chapters in ebook manifest"))?;
                return Ok(ExtractedText {
                    book: text_dir.join("book.txt"),
                    chapters_dir: text_dir.join("chapters"),
                    chapter_count,
                });
            }
        }
        let raw_path = if ext == "txt" {
            input.to_path_buf()
        } else {
            let tool = self.ebook_convert.clone().ok_or_else(|| {
                StageError::permanent(
                    "text extraction needs [extraction].ebook_convert (Calibre) for this file type",
                )
            })?;
            let out = text_dir.join("converted.txt");
            let spec = CommandSpec {
                program: tool,
                args: vec!["{in}".into(), "{out}".into()],
                timeout_secs: self.timeout_secs,
                env: BTreeMap::new(),
                env_passthrough: vec!["PATH".into(), "HOME".into(), "LANG".into()],
            };
            let (i, o) = (
                input.to_string_lossy().into_owned(),
                out.to_string_lossy().into_owned(),
            );
            let r = run(&spec, &[("in", i.as_str()), ("out", o.as_str())], work).await?;
            if !r.status_ok {
                // A document Calibre cannot parse will not parse on retry.
                return Err(StageError::permanent(format!(
                    "ebook-convert failed: {}",
                    r.tail.trim()
                )));
            }
            out
        };
        let bytes = tokio::fs::read(&raw_path)
            .await
            .map_err(|e| StageError::retryable(format!("reading text: {e}")))?;
        let text = clean(&String::from_utf8_lossy(&bytes), self.max_chars);
        if text.trim().is_empty() {
            return Err(StageError::permanent(
                "no text could be extracted from the ebook",
            ));
        }
        let book = text_dir.join("book.txt");
        tokio::fs::write(&book, &text)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        let chapters_dir = text_dir.join("chapters");
        let _ = tokio::fs::remove_dir_all(&chapters_dir).await;
        tokio::fs::create_dir_all(&chapters_dir)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        let chapters = split_chapters(&text, self.max_chapters);
        for (i, c) in chapters.iter().enumerate() {
            tokio::fs::write(chapters_dir.join(format!("{:03}.txt", i + 1)), c)
                .await
                .map_err(|e| StageError::retryable(e.to_string()))?;
        }
        let manifest = serde_json::json!({"version": 1, "chapters": chapters.iter().enumerate().map(|(i, text)| {
            let id = format!("{:03}", i + 1);
            let title = text.lines().find(|line| is_heading(line)).unwrap_or("Opening section");
            serde_json::json!({"id":id,"title":title,"file":format!("chapters/{id}.txt")})
        }).collect::<Vec<_>>()});
        tokio::fs::write(text_dir.join("manifest.json"), manifest.to_string())
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        Ok(ExtractedText {
            book,
            chapters_dir,
            chapter_count: chapters.len(),
        })
    }
}

/// Remove control characters (keeping newlines/tabs) and cap the length on a char boundary.
pub fn clean(text: &str, max_chars: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(max_chars)
        .collect()
}

fn is_heading(line: &str) -> bool {
    let l = line.trim();
    if l.is_empty() || l.chars().count() > 80 {
        return false;
    }
    let lower = l.to_ascii_lowercase();
    ["chapter ", "part ", "book "].iter().any(|p| {
        lower.strip_prefix(p).is_some_and(|rest| {
            rest.chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || "ivxlcdm".contains(c.to_ascii_lowercase()))
        })
    })
}

/// Split on chapter-like headings; if there are none, into at most `max_chapters` equal chunks
/// on paragraph boundaries. Always returns between 1 and `max_chapters` non-empty pieces.
pub fn split_chapters(text: &str, max_chapters: usize) -> Vec<String> {
    let max_chapters = max_chapters.max(1);
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for line in text.lines() {
        if is_heading(line) && !cur.trim().is_empty() {
            parts.push(std::mem::take(&mut cur));
        }
        cur.push_str(line);
        cur.push('\n');
    }
    if !cur.trim().is_empty() {
        parts.push(cur);
    }
    if parts.len() <= 1 {
        // No headings: chunk by size on paragraph boundaries.
        let total = text.chars().count();
        let target = (total / max_chapters).max(2000);
        parts.clear();
        let mut cur = String::new();
        for para in text.split("\n\n") {
            if cur.chars().count() + para.chars().count() > target && !cur.trim().is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            cur.push_str(para);
            cur.push_str("\n\n");
        }
        if !cur.trim().is_empty() {
            parts.push(cur);
        }
    }
    // Merge the tail if there are too many pieces.
    while parts.len() > max_chapters {
        let last = parts.pop().unwrap_or_default();
        if let Some(prev) = parts.last_mut() {
            prev.push_str(&last);
        }
    }
    if parts.is_empty() {
        parts.push(text.to_owned());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_strips_controls_and_caps() {
        assert_eq!(clean("a\u{0}b\u{7}c\nd", 100), "abc\nd");
        assert_eq!(clean("héllo", 2), "hé");
    }

    #[test]
    fn splits_on_headings() {
        let t = "Preface\nintro\nChapter 1. One\nfoo\nChapter 2. Two\nbar\nCHAPTER III\nbaz\n";
        let c = split_chapters(t, 10);
        assert_eq!(c.len(), 4);
        assert!(c[1].starts_with("Chapter 1"));
        assert!(c[3].starts_with("CHAPTER III"));
    }

    #[test]
    fn falls_back_to_size_and_respects_cap() {
        let t = (0..400)
            .map(|i| format!("paragraph {i} {}", "x".repeat(200)))
            .collect::<Vec<_>>()
            .join("\n\n");
        let c = split_chapters(&t, 5);
        assert!(!c.is_empty() && c.len() <= 5, "{}", c.len());
        let many = (1..=100)
            .map(|i| format!("Chapter {i}\ntext\n"))
            .collect::<String>();
        assert_eq!(split_chapters(&many, 7).len(), 7);
    }

    #[test]
    fn headings_need_a_number() {
        assert!(!is_heading("Chapters of the Law"));
        assert!(!is_heading("Part of the problem"));
        assert!(is_heading("Part IV"));
    }

    #[tokio::test]
    async fn extracts_txt_without_external_tools() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.txt");
        std::fs::write(&input, "Chapter 1\nhello\nChapter 2\nworld\n").unwrap();
        let ex = TextExtractor {
            ebook_convert: None,
            chapter_extractor: None,
            max_chars: 1000,
            max_chapters: 10,
            timeout_secs: 5,
        };
        let r = ex.extract(&input, dir.path()).await.unwrap();
        assert_eq!(r.chapter_count, 2);
        assert!(r.chapters_dir.join("002.txt").exists());
        let epub = dir.path().join("input.epub");
        std::fs::write(&epub, "x").unwrap();
        assert!(
            ex.extract(&epub, dir.path()).await.is_err(),
            "non-txt needs Calibre configured"
        );
    }
}
