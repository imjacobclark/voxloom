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
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use voxloom_core::errors::StageError;
use voxloom_core::ports::{BookSource, MediaGenerator, StageContext};

pub const AUDIO_EXTENSIONS: [&str; 7] = ["m4b", "m4a", "mp3", "opus", "ogg", "flac", "wav"];
const MAX_CAPTURE: usize = 16 * 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub program: PathBuf,
    /// Argument templates. `{input}`, `{output_dir}`, `{language}`, `{voice}`, `{title}` are substituted.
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
    pub tail: String,
}

fn substitute(template: &str, vars: &[(&str, &str)]) -> String {
    let mut s = template.to_owned();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

async fn read_bounded<R: AsyncReadExt + Unpin>(mut r: R) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n) = r.read(&mut buf).await {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > MAX_CAPTURE * 2 {
            let cut = kept.len() - MAX_CAPTURE;
            kept.drain(..cut); // keep only the tail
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
    let mut child = cmd.spawn().map_err(|e| {
        StageError::permanent(format!("cannot start `{}`: {e}", spec.program.display()))
    })?;
    let out = child.stdout.take().map(|o| tokio::spawn(read_bounded(o)));
    let err = child.stderr.take().map(|e| tokio::spawn(read_bounded(e)));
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
    let mut tail = Vec::new();
    for h in [out, err].into_iter().flatten() {
        if let Ok(b) = h.await {
            tail.extend_from_slice(&b);
        }
    }
    let text = String::from_utf8_lossy(&tail);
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
        let _ = tokio::fs::remove_dir_all(&partial).await;
        let _ = tokio::fs::remove_dir_all(&done).await;
        tokio::fs::create_dir_all(&partial)
            .await
            .map_err(|e| StageError::retryable(e.to_string()))?;
        let lang = ctx.profile.language.clone();
        let voice = ctx.profile.tts_voice.clone().unwrap_or_default();
        let vars = [
            ("input", input_path.to_string_lossy().into_owned()),
            ("output_dir", partial.to_string_lossy().into_owned()),
            ("language", lang),
            ("voice", voice),
            ("title", ctx.book.title.as_str().to_owned()),
        ];
        let vars_ref: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let out = run(&self.spec, &vars_ref, &dir).await?;
        if !out.status_ok {
            // Failure of the tool itself is usually deterministic for a given input, but GPU OOM
            // and the like are transient; allow the retry budget to decide.
            return Err(StageError::retryable(format!(
                "{} exited with {:?}: {}",
                self.label,
                out.code,
                out.tail.trim()
            )));
        }
        tokio::fs::rename(&partial, &done)
            .await
            .map_err(|e| StageError::retryable(format!("finalising output: {e}")))?;
        ctx.checkpoint.set("output_dir", "output");
        Ok(())
    }

    async fn validate(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        let dir = self.workdir(&ctx);
        let out_dir = dir.join(ctx.checkpoint.get("output_dir").unwrap_or("output"));
        let files = audio_files(&out_dir)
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
            if let Some(ffprobe) = &self.ffprobe {
                let spec = CommandSpec {
                    program: ffprobe.clone(),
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
                let r = run(&spec, &[("file", path.as_str())], &dir).await?;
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
        if self.ffprobe.is_some() {
            ctx.checkpoint.set("duration_secs", format!("{total:.3}"));
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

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
