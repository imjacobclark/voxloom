//! Safe subprocess execution and a configurable command-line generator.
//!
//! * No shell is ever involved: the program and each argument are passed as separate argv entries,
//!   so ebook-derived text cannot inject commands.
//! * The child environment is cleared; only an explicit allow-list and configured variables pass.
//! * Every run has a wall-clock timeout and bounded captured output; the child is killed on drop.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tracing::Instrument;
use voxloom_core::errors::StageError;
use voxloom_core::ports::{BookSource, MediaGenerator, StageContext};

pub const AUDIO_EXTENSIONS: [&str; 7] = ["m4b", "m4a", "mp3", "opus", "ogg", "flac", "wav"];
const MAX_CAPTURE: usize = 16 * 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub program: PathBuf,
    /// Argument templates. `{input}`, `{output_dir}`, `{language}`, `{language3}` (ISO 639-3), `{voice}`,
    /// `{title}`, `{text}` and `{chapters_dir}` (the last two when extraction is configured) are substituted.
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    /// Fixed environment variables (non-secret).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Names of variables copied from Voxloom's own environment (for example `PATH`).
    #[serde(default = "default_passthrough")]
    pub env_passthrough: Vec<String>,
}

fn default_timeout() -> u64 {
    // Full-length audiobooks on CPU can take many hours.
    24 * 3600
}
fn default_passthrough() -> Vec<String> {
    vec!["PATH".into(), "HOME".into(), "LANG".into()]
}

pub struct Outcome {
    pub status_ok: bool,
    pub code: Option<i32>,
    pub termination: String,
    pub tail: String,
}

#[cfg(unix)]
struct ProcessGroup(Option<u32>);

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            // Shell wrappers start converter children. Kill the dedicated
            // group when a job is aborted before removing its work directory.
            let _ = std::process::Command::new("kill")
                .args(["-KILL", "--", &format!("-{pid}")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn substitute(template: &str, vars: &[(&str, &str)]) -> String {
    let mut s = template.to_owned();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

async fn read_bounded<R: AsyncReadExt + Unpin>(mut r: R, progress_file: PathBuf) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buf = [0u8; 4096];
    let mut last_progress: Option<Instant> = None;
    while let Ok(n) = r.read(&mut buf).await {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > MAX_CAPTURE * 2 {
            let cut = kept.len() - MAX_CAPTURE;
            kept.drain(..cut); // keep only the tail
        }
        if last_progress.is_none_or(|last| last.elapsed() >= Duration::from_secs(60)) {
            // Log numeric progress only, never extracted text or spoken content.
            let capture = String::from_utf8_lossy(&kept);
            if let Some(progress) = capture
                .split(['\r', '\n'])
                .rev()
                .map(str::trim)
                .find(|line| {
                    line.contains('%')
                        && line.contains('/')
                        && line
                            .chars()
                            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '.' | '%' | ':' | '/'))
                })
            {
                tracing::info!(progress, "generator progress");
                let _ = tokio::fs::write(&progress_file, progress).await;
                last_progress = Some(Instant::now());
            }
        }
    }
    kept
}

/// Run `spec` in `cwd` with template variables applied.
pub async fn run(
    spec: &CommandSpec,
    vars: &[(&str, &str)],
    cwd: &Path,
) -> Result<Outcome, StageError> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(spec.args.iter().map(|a| substitute(a, vars)))
        .current_dir(cwd)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for name in &spec.env_passthrough {
        if let Ok(v) = std::env::var(name) {
            cmd.env(name, v);
        }
    }
    cmd.envs(&spec.env);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| {
        StageError::permanent(format!("cannot start `{}`: {e}", spec.program.display()))
    })?;
    #[cfg(unix)]
    let mut group = ProcessGroup(child.id());
    let out = child
        .stdout
        .take()
        .map(|o| tokio::spawn(read_bounded(o, cwd.join("generation-progress")).in_current_span()));
    let err = child
        .stderr
        .take()
        .map(|e| tokio::spawn(read_bounded(e, cwd.join("generation-progress")).in_current_span()));
    let status =
        match tokio::time::timeout(Duration::from_secs(spec.timeout_secs), child.wait()).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => return Err(StageError::retryable(format!("waiting for child: {e}"))),
            Err(_) => {
                let _ = child.kill().await;
                return Err(StageError::retryable(format!(
                    "`{}` timed out after {}s",
                    spec.program.display(),
                    spec.timeout_secs
                )));
            }
        };
    #[cfg(unix)]
    {
        group.0 = None;
    }
    let mut tail = Vec::new();
    for h in [out, err].into_iter().flatten() {
        if let Ok(b) = h.await {
            tail.extend_from_slice(&b);
        }
    }
    let text = String::from_utf8_lossy(&tail);
    // Terminal progress is often written to stderr after the actual error.
    // Keep diagnostics rather than letting thousands of updates bury them.
    let diagnostics = text
        .split(['\r', '\n'])
        .filter(|line| {
            let line = line.trim();
            !(line.contains('%')
                && line.contains('/')
                && line
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '.' | '%' | ':' | '/')))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let text = if status.success() || diagnostics.trim().is_empty() {
        text.as_ref()
    } else {
        diagnostics.as_str()
    };
    let text: String = text
        .chars()
        .rev()
        .take(MAX_CAPTURE)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Ok(Outcome {
        status_ok: status.success(),
        code: status.code(),
        termination: status.to_string(),
        tail: text,
    })
}

/// Generator that delegates synthesis to an external command (ebook2audiobook, podcast-creator, ...).
pub struct CommandGenerator {
    pub label: String,
    pub spec: CommandSpec,
    pub source: Arc<dyn BookSource>,
    pub work_root: PathBuf,
    pub max_input_bytes: u64,
    /// Optional `ffprobe` binary used to verify output and measure duration.
    pub ffprobe: Option<PathBuf>,
    /// When set, plain text and per-chapter files are extracted for `{text}` / `{chapters_dir}`.
    pub extractor: Option<crate::text::TextExtractor>,
}

/// ISO 639-1/BCP-47 to ISO 639-3, for tools (ebook2audiobook) that want three-letter codes.
/// Unknown input is passed through unchanged so a value that is already ISO 639-3 keeps working.
pub fn iso639_3(tag: &str) -> String {
    let primary = tag
        .split(['-', '_'])
        .next()
        .unwrap_or(tag)
        .to_ascii_lowercase();
    let code = match primary.as_str() {
        "en" => "eng",
        "fr" => "fra",
        "de" => "deu",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "nl" => "nld",
        "sv" => "swe",
        "no" | "nb" | "nn" => "nor",
        "da" => "dan",
        "fi" => "fin",
        "pl" => "pol",
        "cs" => "ces",
        "ru" => "rus",
        "uk" => "ukr",
        "tr" => "tur",
        "ar" => "ara",
        "he" => "heb",
        "hi" => "hin",
        "ja" => "jpn",
        "ko" => "kor",
        "zh" => "zho",
        "el" => "ell",
        "hu" => "hun",
        "ro" => "ron",
        "id" => "ind",
        "vi" => "vie",
        "th" => "tha",
        "ca" => "cat",
        "bg" => "bul",
        "hr" => "hrv",
        "sk" => "slk",
        "sl" => "slv",
        "sr" => "srp",
        other => other,
    };
    code.to_owned()
}

impl CommandGenerator {
    fn workdir(&self, ctx: &StageContext<'_>) -> PathBuf {
        self.work_root.join(ctx.job.id.to_string())
    }
}

async fn audio_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut v = Vec::new();
    let mut rd = tokio::fs::read_dir(dir).await?;
    while let Some(e) = rd.next_entry().await? {
        let ft = e.file_type().await?;
        let p = e.path();
        let ok_ext = p
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| AUDIO_EXTENSIONS.contains(&x.to_ascii_lowercase().as_str()));
        if ft.is_file() && !ft.is_symlink() && ok_ext {
            v.push(p);
        }
    }
    v.sort();
    Ok(v)
}

#[async_trait]
impl MediaGenerator for CommandGenerator {
    async fn extract(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        let dir = self.workdir(&ctx);
        let input_dir = dir.join("input");
        tokio::fs::create_dir_all(&input_dir)
            .await
            .map_err(|e| StageError::retryable(format!("creating work dir: {e}")))?;
        let name = self.source.fetch(ctx.book, &input_dir).await?;
        let meta = tokio::fs::metadata(input_dir.join(&name))
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        if meta.len() == 0 || meta.len() > self.max_input_bytes {
            return Err(StageError::permanent(
                "ebook is empty or exceeds the size limit",
            ));
        }
        ctx.checkpoint.set("input", format!("input/{name}"));
        if let Some(ex) = &self.extractor {
            let t = ex.extract(&input_dir.join(&name), &dir).await?;
            ctx.checkpoint.set("text", "text/book.txt");
            ctx.checkpoint.set("chapters_dir", "text/chapters");
            ctx.checkpoint
                .set("chapter_count", t.chapter_count.to_string());
        }
        Ok(())
    }

    async fn generate(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        let dir = self.workdir(&ctx);
        let input = ctx
            .checkpoint
            .get("input")
            .ok_or_else(|| StageError::permanent("missing extract checkpoint"))?;
        let input_path = dir.join(input);
        // Write into a sibling directory and rename on success: output appears atomically or not at all.
        let partial = dir.join("output.partial");
        let done = dir.join("output");
        let _ = tokio::fs::remove_file(dir.join("generation-progress")).await;
        let _ = tokio::fs::remove_file(dir.join("generation-device")).await;
        let _ = tokio::fs::remove_dir_all(&partial).await;
        let _ = tokio::fs::remove_dir_all(&done).await;
        tokio::fs::create_dir_all(&partial)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        let lang = ctx.profile.language.clone();
        let voice = ctx.profile.tts_voice.clone().unwrap_or_default();
        let text = ctx
            .checkpoint
            .get("text")
            .map(|p| dir.join(p).to_string_lossy().into_owned())
            .unwrap_or_default();
        let chapters = ctx
            .checkpoint
            .get("chapters_dir")
            .map(|p| dir.join(p).to_string_lossy().into_owned())
            .unwrap_or_default();
        let lang3 = iso639_3(&ctx.profile.language);
        let vars = [
            ("text", text),
            ("chapters_dir", chapters),
            ("language3", lang3),
            ("input", input_path.to_string_lossy().into_owned()),
            ("output_dir", partial.to_string_lossy().into_owned()),
            ("language", lang),
            ("voice", voice),
            ("title", ctx.book.title.as_str().to_owned()),
        ];
        let vars_ref: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let mut spec = self.spec.clone();
        if ctx.checkpoint.get("turbo_model_id").is_some() && ctx.checkpoint.get("generation_mode").unwrap_or("turbo") == "turbo" {
            spec.env.insert("VOXLOOM_FISH_MODEL".into(), "fish-audio/s2-pro".into());
        }
        let out = run(&spec, &vars_ref, &dir).await?;
        if !out.status_ok {
            // Failure of the tool itself is usually deterministic for a given input, but GPU OOM
            // and the like are transient; allow the retry budget to decide.
            return Err(StageError::retryable(format!(
                "{} exited with {}: {}",
                self.label,
                out.termination,
                generator_diagnostic(&out.tail)
            )));
        }
        // Tools such as ebook2audiobook nest output in subfolders; publish expects a flat directory.
        flatten_audio(&partial)
            .await
            .map_err(|e| StageError::retryable(format!("collecting output: {e}")))?;
        tokio::fs::rename(&partial, &done)
            .await
            .map_err(|e| StageError::retryable(format!("finalising output: {e}")))?;
        ctx.checkpoint.set("output_dir", "output");
        Ok(())
    }

    async fn validate(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        let dir = self.workdir(&ctx);
        let out_dir = dir.join(ctx.checkpoint.get("output_dir").unwrap_or("output"));
        if let Some(total) = validate_audio_dir(&out_dir, self.ffprobe.as_deref(), &dir).await? {
            ctx.checkpoint.set("duration_secs", format!("{total:.3}"));
        }
        Ok(())
    }
}

/// Keep converter diagnostics concise and omit the narration printed by E2A.
fn generator_diagnostic(output: &str) -> String {
    let lines = output
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty() && !line.starts_with(':') && !line.starts_with("TTS worker still busy")
        })
        .collect::<Vec<_>>();
    lines
        .iter()
        .rev()
        .take(6)
        .rev()
        .map(|line| line.chars().take(300).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Some tools write into a sub-folder. Move audio files found up to three levels down to the top of `root`
/// (symlinks are ignored), so validation and publishing see one flat directory.
async fn flatten_audio(root: &Path) -> std::io::Result<()> {
    let mut stack = vec![(root.to_path_buf(), 0u8)];
    while let Some((dir, depth)) = stack.pop() {
        let mut rd = tokio::fs::read_dir(&dir).await?;
        while let Some(e) = rd.next_entry().await? {
            let ft = e.file_type().await?;
            let p = e.path();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if depth < 3 {
                    stack.push((p, depth + 1));
                }
            } else if dir != root && ft.is_file() {
                let ok = p
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| AUDIO_EXTENSIONS.contains(&x.to_ascii_lowercase().as_str()));
                if ok {
                    let mut dest = root.join(p.file_name().unwrap_or_default());
                    let mut n = 1;
                    while tokio::fs::try_exists(&dest).await? {
                        dest = root.join(format!(
                            "{n}-{}",
                            p.file_name().unwrap_or_default().to_string_lossy()
                        ));
                        n += 1;
                    }
                    tokio::fs::rename(&p, &dest).await?;
                }
            }
        }
    }
    Ok(())
}

/// Check that `out_dir` holds non-empty audio files; with `ffprobe`, that each has a positive duration.
/// Returns the total duration in seconds when `ffprobe` was used.
pub async fn validate_audio_dir(
    out_dir: &Path,
    ffprobe: Option<&Path>,
    cwd: &Path,
) -> Result<Option<f64>, StageError> {
    let files = audio_files(out_dir)
        .await
        .map_err(|e| StageError::retryable(format!("reading output: {e}")))?;
    if files.is_empty() {
        return Err(StageError::retryable("generator produced no audio files"));
    }
    let mut total = 0.0f64;
    for f in &files {
        let len = tokio::fs::metadata(f)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?
            .len();
        if len == 0 {
            return Err(StageError::retryable(format!(
                "empty audio file {}",
                f.file_name().unwrap_or_default().to_string_lossy()
            )));
        }
        if let Some(ffprobe) = ffprobe {
            let spec = CommandSpec {
                program: ffprobe.to_path_buf(),
                args: [
                    "-v",
                    "error",
                    "-show_entries",
                    "format=duration",
                    "-of",
                    "csv=p=0",
                    "{file}",
                ]
                .map(String::from)
                .to_vec(),
                timeout_secs: 120,
                env: BTreeMap::new(),
                env_passthrough: default_passthrough(),
            };
            let path = f.to_string_lossy().into_owned();
            let r = run(&spec, &[("file", path.as_str())], cwd).await?;
            let secs: f64 = r
                .tail
                .trim()
                .lines()
                .last()
                .unwrap_or("")
                .trim()
                .parse()
                .unwrap_or(0.0);
            if !r.status_ok || secs <= 0.0 {
                return Err(StageError::retryable(
                    "ffprobe could not read a positive duration from the output",
                ));
            }
            total += secs;
        }
    }
    Ok(ffprobe.map(|_| total))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn flatten_moves_nested_audio_up() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        std::fs::write(dir.path().join("a/b/book.m4b"), "x").unwrap();
        std::fs::write(dir.path().join("book.m4b"), "y").unwrap();
        std::fs::write(dir.path().join("a/notes.txt"), "z").unwrap();
        flatten_audio(dir.path()).await.unwrap();
        assert!(dir.path().join("book.m4b").exists() && dir.path().join("1-book.m4b").exists());
        assert!(
            dir.path().join("a/notes.txt").exists(),
            "non-audio files stay put"
        );
    }

    #[test]
    fn language_codes() {
        assert_eq!(iso639_3("en"), "eng");
        assert_eq!(iso639_3("pt-BR"), "por");
        assert_eq!(iso639_3("deu"), "deu");
    }

    fn spec(args: &[&str], timeout: u64) -> CommandSpec {
        CommandSpec {
            program: "/bin/sh".into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            timeout_secs: timeout,
            env: BTreeMap::new(),
            env_passthrough: vec!["PATH".into()],
        }
    }

    #[tokio::test]
    async fn arguments_are_not_interpreted_by_a_shell() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("pwned");
        // The "title" is hostile; it is passed as a single positional parameter, never parsed.
        let hostile = format!("x; touch {}", marker.display());
        let s = spec(&["-c", "printf %s \"$1\"", "sh", "{title}"], 10);
        let out = run(&s, &[("title", hostile.as_str())], dir.path())
            .await
            .unwrap();
        assert!(out.status_ok);
        assert_eq!(out.tail, hostile);
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn environment_is_cleared() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("VOXLOOM_TEST_SECRET", "s3cret");
        let s = spec(&["-c", "printf %s \"${VOXLOOM_TEST_SECRET:-unset}\""], 10);
        let out = run(&s, &[], dir.path()).await.unwrap();
        assert_eq!(out.tail, "unset");
    }

    #[tokio::test]
    async fn timeout_kills_the_child() {
        let dir = tempfile::tempdir().unwrap();
        let s = spec(&["-c", "sleep 30"], 1);
        let err = run(&s, &[], dir.path())
            .await
            .err()
            .expect("should time out");
        assert!(err.retryable && err.message.contains("timed out"));
    }
}
