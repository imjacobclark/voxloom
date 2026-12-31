//! Operator configuration (TOML). Nothing deployment-specific is hard-coded anywhere else.
//!
//! Secrets are never inline: they are referenced by file path (for example a systemd credential)
//! or environment variable name.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;

use serde::Deserialize;
use voxloom_adapters::process::CommandSpec;
use voxloom_adapters::secret::Secret;
use voxloom_adapters::url_guard::validate_endpoint;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub auth: AuthConfig,
    pub storage: StorageConfig,
    #[serde(default)]
    pub worker: WorkerConfig,
    pub source: SourceConfig,
    pub linkding: Option<LinkdingConfig>,
    pub audiobookshelf: Option<AudiobookshelfConfig>,
    pub notebook_library: Option<NotebookLibraryConfig>,
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderConfig>,
    #[serde(default)]
    pub generators: GeneratorsConfig,
    #[serde(default)]
    pub extraction: ExtractionConfig,
    #[serde(default)]
    pub telemetry: TelemetryConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    pub public_base_url: Option<String>,
    pub allowed_origins: Vec<String>,
    pub request_timeout_secs: u64,
    pub max_body_bytes: usize,
}
impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], 8787)),
            public_base_url: None,
            allowed_origins: vec![],
            request_timeout_secs: 60,
            max_body_bytes: 1024 * 1024,
        }
    }
}

/// Where to read a secret from. Exactly one of the fields must be set.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRef {
    pub file: Option<PathBuf>,
    pub env: Option<String>,
}

impl SecretRef {
    pub fn resolve(&self) -> Result<Secret, String> {
        match (&self.file, &self.env) {
            (Some(p), None) => std::fs::read_to_string(p)
                .map(|s| Secret::new(s.trim().to_owned()))
                .map_err(|e| format!("cannot read secret file {}: {}", p.display(), e.kind())),
            (None, Some(name)) => std::env::var(name)
                .map(Secret::new)
                .map_err(|_| format!("environment variable {name} is not set")),
            _ => Err("a secret reference must set exactly one of `file` or `env`".into()),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthConfig {
    /// Bearer token protecting the API. Mandatory when binding to a non-loopback address.
    pub token: Option<SecretRef>,
    /// Explicit opt-out for deployments where a reverse proxy enforces authentication.
    #[serde(default)]
    pub allow_unauthenticated_non_loopback: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    pub data_dir: PathBuf,
    pub turbo_api_key: Option<SecretRef>,
    pub paste_epub_command: Option<PathBuf>,
    pub reset_command: Option<PathBuf>,
    pub reset_scratch_dir: Option<PathBuf>,
    #[serde(default)]
    pub reset_output_dirs: Vec<PathBuf>,
    /// Defaults to `<data_dir>/work`.
    pub work_dir: Option<PathBuf>,
    #[serde(default = "default_max_ebook")]
    pub max_ebook_bytes: u64,
}
fn default_max_ebook() -> u64 {
    200 * 1024 * 1024
}
impl StorageConfig {
    pub fn work_dir(&self) -> PathBuf {
        self.work_dir
            .clone()
            .unwrap_or_else(|| self.data_dir.join("work"))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WorkerConfig {
    pub concurrency: usize,
    pub poll_interval_secs: u64,
    pub max_attempts: u32,
    pub retry_base_secs: u64,
    pub retry_max_secs: u64,
    /// UTC processing window; equal values mean "always".
    pub window_start_hour: u8,
    pub window_end_hour: u8,
    /// Poll the book source this often; 0 disables background sync.
    pub sync_interval_secs: u64,
    /// Job kinds to enqueue automatically for newly discovered books.
    pub auto_generate: Vec<String>,
    pub shutdown_grace_secs: u64,
}
impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            concurrency: 1,
            poll_interval_secs: 5,
            max_attempts: 3,
            retry_base_secs: 30,
            retry_max_secs: 3600,
            window_start_hour: 0,
            window_end_hour: 0,
            sync_interval_secs: 0,
            auto_generate: vec![],
            shutdown_grace_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceConfig {
    /// A directory of ebook files (for example one a library application exports to).
    Folder {
        #[serde(default = "default_source_name")]
        name: String,
        path: PathBuf,
    },
    /// A BookOrbit server, via its documented HTTP API.
    Bookorbit {
        #[serde(default = "default_bookorbit_name")]
        name: String,
        base_url: String,
        #[serde(default)]
        public_base_url: Option<String>,
        api_key: SecretRef,
        library_ids: Vec<u64>,
        #[serde(default = "yes")]
        skip_if_audiobook: bool,
    },
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkdingConfig {
    pub directory: PathBuf,
    pub public_base_url: String,
    pub api_base_url: Option<String>,
    pub api_token_file: Option<PathBuf>,
}
fn default_source_name() -> String {
    "library".into()
}
fn default_bookorbit_name() -> String {
    "bookorbit".into()
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotebookLibraryConfig {
    pub provider: String,
    pub public_base_url: String,
    pub web_research_command: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudiobookshelfConfig {
    pub base_url: String,
    pub public_base_url: Option<String>,
    pub api_token: SecretRef,
    pub audiobook_library_id: String,
    pub audiobook_folder_id: String,
    pub podcast_library_id: String,
    pub podcast_folder_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Ollama server root, e.g. `http://127.0.0.1:11434`.
    Ollama,
    /// OpenAI-compatible API base including version, e.g. an OpenRouter URL.
    OpenaiCompatible,
    /// OpenAI-compatible text-to-speech server base including version.
    Tts,
    OpenNotebook,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub base_url: String,
    pub api_key: Option<SecretRef>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratorConfig {
    /// Run a command-line tool (ebook2audiobook, a podcast-creator wrapper, ...). Exactly one of
    /// `command` and `open_notebook` must be set.
    pub command: Option<CommandSpec>,
    /// Delegate to an Open Notebook server over its REST API.
    pub open_notebook: Option<OpenNotebookSection>,
    pub ffprobe: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenNotebookSection {
    /// Name of a `[providers.<name>]` entry of kind `open_notebook`.
    pub provider: String,
    /// Episode profile configured inside Open Notebook (models, outline, language).
    pub episode_profile: String,
    /// Speaker profile configured inside Open Notebook (voices). Required by its generate API.
    pub speaker_profile: String,
    #[serde(default = "default_poll")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_max_wait")]
    pub max_wait_secs: u64,
    /// Limit whole-book podcast input using excerpts distributed across the source.
    pub max_source_chars: Option<usize>,
    /// FFmpeg binary for optional two-pass podcast loudness mastering.
    pub mastering_ffmpeg: Option<PathBuf>,
}
fn default_poll() -> u64 {
    5
}
fn default_max_wait() -> u64 {
    4 * 3600
}

/// Plain-text extraction used by podcast generators.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ExtractionConfig {
    /// Absolute path of Calibre's `ebook-convert` (needed for anything but `.txt`).
    pub ebook_convert: Option<PathBuf>,
    pub chapter_extractor: Option<PathBuf>,
    pub max_chars: usize,
    pub max_chapters: usize,
    pub timeout_secs: u64,
}
impl Default for ExtractionConfig {
    fn default() -> Self {
        Self {
            ebook_convert: None,
            chapter_extractor: None,
            max_chars: 600_000,
            max_chapters: 60,
            timeout_secs: 600,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratorsConfig {
    pub audiobook: Option<GeneratorConfig>,
    pub podcast: Option<GeneratorConfig>,
    pub podcast_series: Option<GeneratorConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TelemetryConfig {
    /// `json` (journald-friendly) or `text`.
    pub log_format: String,
    pub log_filter: String,
    /// OTLP/HTTP traces endpoint; tracing export is off when unset.
    pub otlp_endpoint: Option<String>,
    pub service_name: String,
    /// Sample GPU utilisation via `nvidia-smi` when scraping metrics.
    pub gpu_metrics: bool,
    pub nvidia_smi: Option<PathBuf>,
}
impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            log_format: "json".into(),
            log_filter: "info".into(),
            otlp_endpoint: None,
            service_name: "voxloom".into(),
            gpu_metrics: false,
            nvidia_smi: None,
        }
    }
}

impl Config {
    pub fn from_toml(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))?;
        let cfg = Self::from_toml(&text)?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Cross-field validation. Returns all problems at once.
    pub fn validate(&self) -> Result<(), String> {
        let mut problems: Vec<String> = Vec::new();
        if let Some(library) = &self.notebook_library {
            if !self
                .providers
                .get(&library.provider)
                .is_some_and(|p| matches!(p.kind, ProviderKind::OpenNotebook))
            {
                problems
                    .push("notebook_library.provider must name an Open Notebook provider".into());
            }
            if validate_endpoint(&library.public_base_url).is_err() {
                problems
                    .push("notebook_library.public_base_url must be a valid HTTP(S) URL".into());
            }
        }
        if !self.server.bind.ip().is_loopback()
            && self.auth.token.is_none()
            && !self.auth.allow_unauthenticated_non_loopback
        {
            problems.push("server.bind is not loopback: configure [auth].token (or set allow_unauthenticated_non_loopback = true behind an authenticating proxy)".into());
        }
        if !(1..=64).contains(&self.worker.concurrency) {
            problems.push("worker.concurrency must be between 1 and 64".into());
        }
        if self.worker.max_attempts == 0 {
            problems.push("worker.max_attempts must be at least 1".into());
        }
        if self.worker.window_start_hour > 23 || self.worker.window_end_hour > 24 {
            problems.push("worker window hours must be within 0..=24".into());
        }
        for k in &self.worker.auto_generate {
            if k.parse::<voxloom_core::domain::workflow::JobKind>()
                .is_err()
            {
                problems.push(format!("worker.auto_generate: unknown kind `{k}`"));
            }
        }
        for o in &self.server.allowed_origins {
            if o != "*" && validate_endpoint(o).is_err() {
                problems.push(format!(
                    "server.allowed_origins: `{o}` is not a valid origin"
                ));
            }
            if o == "*" {
                problems.push(
                    "server.allowed_origins: `*` is not permitted; list explicit origins".into(),
                );
            }
        }
        if let Some(u) = &self.server.public_base_url {
            if validate_endpoint(u).is_err() {
                problems.push("server.public_base_url is not a valid http(s) URL".into());
            }
        }
        if !self.storage.data_dir.is_absolute() {
            problems.push("storage.data_dir must be an absolute path".into());
        }
        if let Some(w) = &self.storage.work_dir {
            if !w.is_absolute() {
                problems.push("storage.work_dir must be an absolute path".into());
            }
        }
        match &self.source {
            SourceConfig::Folder { path, name } => {
                if !path.is_absolute() {
                    problems.push("source.path must be an absolute path".into());
                }
                if voxloom_core::domain::catalogue::SourceName::new(name).is_err() {
                    problems.push("source.name must be a lowercase slug".into());
                }
            }
            SourceConfig::Bookorbit {
                base_url,
                library_ids,
                name,
                ..
            } => {
                if validate_endpoint(base_url).is_err() {
                    problems.push("source.base_url is not a valid http(s) URL".into());
                }
                if library_ids.is_empty() {
                    problems.push(
                        "source.library_ids must list at least one BookOrbit library id".into(),
                    );
                }
                if voxloom_core::domain::catalogue::SourceName::new(name).is_err() {
                    problems.push("source.name must be a lowercase slug".into());
                }
            }
        }
        if let Some(linkding) = &self.linkding {
            if !linkding.directory.is_absolute()
                || validate_endpoint(&linkding.public_base_url).is_err()
            {
                problems.push(
                    "linkding requires an absolute export directory and a valid public URL".into(),
                );
            }
            match (&linkding.api_base_url, &linkding.api_token_file) {
                (None, None) => {}
                (Some(base), Some(path))
                    if validate_endpoint(base).is_ok() && path.is_absolute() => {}
                _ => problems.push(
                    "linkding bookmark creation needs a valid API URL and absolute token file path"
                        .into(),
                ),
            }
            if !matches!(self.source, SourceConfig::Bookorbit { .. }) {
                problems.push("Linkding EPUB imports require a BookOrbit source".into());
            }
        }
        if let Some(a) = &self.audiobookshelf {
            for u in std::iter::once(&a.base_url).chain(a.public_base_url.iter()) {
                if validate_endpoint(u).is_err() {
                    problems.push(
                        "audiobookshelf URLs must be valid http(s) URLs without credentials".into(),
                    );
                }
            }
        }
        for (name, p) in &self.providers {
            if voxloom_core::domain::catalogue::SourceName::new(name).is_err() {
                problems.push(format!(
                    "providers.{name}: provider names must be lowercase slugs"
                ));
            }
            if validate_endpoint(&p.base_url).is_err() {
                problems.push(format!(
                    "providers.{name}.base_url is not a valid http(s) URL"
                ));
            }
        }
        for (name, g) in [
            ("audiobook", &self.generators.audiobook),
            ("podcast", &self.generators.podcast),
            ("podcast_series", &self.generators.podcast_series),
        ] {
            let Some(g) = g else { continue };
            match (&g.command, &g.open_notebook) {
                (Some(c), None) => {
                    if !c.program.is_absolute() {
                        problems.push(format!("generators.{name}.command.program must be an absolute path"));
                    }
                }
                (None, Some(o)) => match self.providers.get(&o.provider) {
                    Some(p) if p.kind == ProviderKind::OpenNotebook => {}
                    Some(_) => problems.push(format!("generators.{name}.open_notebook.provider `{}` must have kind = \"open_notebook\"", o.provider)),
                    None => problems.push(format!("generators.{name}.open_notebook.provider `{}` is not defined under [providers]", o.provider)),
                },
                _ => problems.push(format!("generators.{name}: set exactly one of `command` and `open_notebook`")),
            }
            if name == "audiobook" && g.open_notebook.is_some() {
                problems
                    .push("generators.audiobook cannot use open_notebook (podcasts only)".into());
            }
            if g.open_notebook
                .as_ref()
                .and_then(|o| o.max_source_chars)
                .is_some_and(|limit| limit < 1000)
            {
                problems.push(format!(
                    "generators.{name}.open_notebook.max_source_chars must be at least 1000"
                ));
            }
            if g.ffprobe.as_ref().is_some_and(|p| !p.is_absolute()) {
                problems.push(format!(
                    "generators.{name}.ffprobe must be an absolute path"
                ));
            }
        }
        if self
            .extraction
            .ebook_convert
            .as_ref()
            .is_some_and(|p| !p.is_absolute())
        {
            problems.push("extraction.ebook_convert must be an absolute path".into());
        }
        if !matches!(self.telemetry.log_format.as_str(), "json" | "text") {
            problems.push("telemetry.log_format must be `json` or `text`".into());
        }
        if let Some(e) = &self.telemetry.otlp_endpoint {
            if validate_endpoint(e).is_err() {
                problems.push("telemetry.otlp_endpoint is not a valid http(s) URL".into());
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
        [storage]
        data_dir = "/var/lib/voxloom"
        [source]
        kind = "folder"
        path = "/srv/books"
    "#;

    #[test]
    fn minimal_config_is_valid_and_loopback() {
        let c = Config::from_toml(MINIMAL).unwrap();
        c.validate().unwrap();
        assert!(c.server.bind.ip().is_loopback());
    }

    #[test]
    fn non_loopback_requires_auth() {
        let c =
            Config::from_toml(&format!("[server]\nbind = \"0.0.0.0:8787\"\n{MINIMAL}")).unwrap();
        assert!(c.validate().unwrap_err().contains("not loopback"));
    }

    #[test]
    fn unknown_keys_and_inline_secrets_are_rejected() {
        assert!(Config::from_toml(&format!("{MINIMAL}\n[auth]\ntoken = \"inline\"")).is_err());
        assert!(Config::from_toml(&format!("bogus = 1\n{MINIMAL}")).is_err());
    }

    #[test]
    fn wildcard_origin_and_relative_paths_rejected() {
        let c = Config::from_toml(&format!(
            "[server]\nallowed_origins=[\"*\"]\n{}",
            MINIMAL.replace("/var/lib/voxloom", "rel")
        ))
        .unwrap();
        let e = c.validate().unwrap_err();
        assert!(e.contains("allowed_origins") && e.contains("data_dir"));
    }

    const ON_PROVIDER: &str = r#"
        [providers.nb]
        kind = "open_notebook"
        base_url = "http://127.0.0.1:5055"
        [providers.llm]
        kind = "ollama"
        base_url = "http://127.0.0.1:11434"
    "#;

    fn with(extra: &str) -> Result<(), String> {
        Config::from_toml(&format!("{MINIMAL}\n{ON_PROVIDER}\n{extra}"))
            .map_err(|e| e.to_string())?
            .validate()
    }

    #[test]
    fn open_notebook_podcast_generator_is_valid() {
        with("[generators.podcast.open_notebook]\nprovider = \"nb\"\nepisode_profile = \"e\"\nspeaker_profile = \"s\"").unwrap();
    }

    #[test]
    fn open_notebook_requires_speaker_profile() {
        assert!(with(
            "[generators.podcast.open_notebook]\nprovider = \"nb\"\nepisode_profile = \"e\""
        )
        .is_err());
    }

    #[test]
    fn open_notebook_rules_are_enforced() {
        let wrong_kind = with("[generators.podcast.open_notebook]\nprovider = \"llm\"\nepisode_profile = \"e\"\nspeaker_profile = \"s\"").unwrap_err();
        assert!(wrong_kind.contains("must have kind"), "{wrong_kind}");
        let missing = with("[generators.podcast.open_notebook]\nprovider = \"nope\"\nepisode_profile = \"e\"\nspeaker_profile = \"s\"").unwrap_err();
        assert!(missing.contains("not defined"), "{missing}");
        let audiobook = with("[generators.audiobook.open_notebook]\nprovider = \"nb\"\nepisode_profile = \"e\"\nspeaker_profile = \"s\"").unwrap_err();
        assert!(audiobook.contains("podcasts only"), "{audiobook}");
        let both = with("[generators.podcast.open_notebook]\nprovider = \"nb\"\nepisode_profile = \"e\"\nspeaker_profile = \"s\"\n[generators.podcast.command]\nprogram = \"/bin/true\"").unwrap_err();
        assert!(both.contains("exactly one"), "{both}");
    }
}
