//! Composition root: the only place where concrete adapters are chosen.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::Notify;
use url::Url;
use voxloom_adapters::audiobookshelf::{AbsTarget, AudiobookshelfPublisher};
use voxloom_adapters::bookorbit::BookOrbitSource;
use voxloom_adapters::folder_source::FolderSource;
use voxloom_adapters::open_notebook::{
    LinkedGenerator, NotebookLibrary, OpenNotebookConfig, OpenNotebookGenerator,
};
use voxloom_adapters::persistence::SqliteStore;
use voxloom_adapters::process::{CommandGenerator, CommandSpec};
use voxloom_adapters::secret::Secret;
use voxloom_adapters::text::TextExtractor;
use voxloom_adapters::{ollama, open_notebook, openrouter, tts};
use voxloom_core::application::{Engine, JobService, SyncService};
use voxloom_core::domain::catalogue::SourceName;
use voxloom_core::domain::configuration::{ProcessingWindow, Profile, ProfileId, ProfileKind};
use voxloom_core::domain::media::PublishedMedia;
use voxloom_core::domain::workflow::{JobKind, RetryPolicy};
use voxloom_core::errors::StageError;
use voxloom_core::ports::{
    BookSource, Clock, GeneratorRegistry, MediaPublisher, ProfileRepository, ProviderProbe,
    StageContext, SystemClock,
};

use crate::config::{Config, GeneratorConfig, ProviderKind, SourceConfig};
use crate::metrics::Metrics;
use crate::state::{
    AppState, ProviderInfo, DEFAULT_AUDIOBOOK_PROFILE, DEFAULT_PODCAST_PROFILE,
    DEFAULT_SERIES_PROFILE, DEFAULT_RESEARCH_PROFILE,
};
use crate::worker::Worker;

pub struct App {
    pub state: AppState,
    pub worker: Worker,
    pub config: Config,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct BuildError(pub String);

impl<E: std::fmt::Display> From<(&str, E)> for BuildError {
    fn from((what, e): (&str, E)) -> Self {
        BuildError(format!("{what}: {e}"))
    }
}

/// Used when no media server is configured: jobs stop with a clear, permanent error at publishing.
struct NoPublisher;

#[async_trait]
impl MediaPublisher for NoPublisher {
    fn name(&self) -> &str {
        "none"
    }
    async fn publish(&self, _ctx: StageContext<'_>) -> Result<PublishedMedia, StageError> {
        Err(StageError::permanent(
            "no publisher configured: add an [audiobookshelf] section",
        ))
    }
}

fn url(s: &str) -> Result<Url, BuildError> {
    voxloom_adapters::url_guard::validate_endpoint(s).map_err(|e| BuildError(format!("{s}: {e}")))
}

fn default_profile(
    id: &str,
    kind: ProfileKind,
    name: &str,
    with_speakers: bool,
) -> Result<Profile, BuildError> {
    use voxloom_core::domain::podcast::Speaker;
    let bad = |e: voxloom_core::ValidationError| BuildError::from(("default profile", e));
    Ok(Profile {
        id: ProfileId::new(id).map_err(bad)?,
        kind,
        name: name.into(),
        language: "en".into(),
        tts_provider: None,
        tts_voice: None,
        llm_provider: None,
        llm_model: None,
        speakers: if with_speakers {
            vec![
                Speaker::new("Host", "default-host").map_err(bad)?,
                Speaker::new("Guest", "default-guest").map_err(bad)?,
            ]
        } else {
            vec![]
        },
    })
}

pub async fn build(config: Config) -> Result<App, BuildError> {
    config.validate().map_err(BuildError)?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let metrics = Arc::new(Metrics::default());

    tokio::fs::create_dir_all(&config.storage.data_dir)
        .await
        .map_err(|e| BuildError::from(("creating data_dir", e)))?;
    let work_dir = config.storage.work_dir();
    tokio::fs::create_dir_all(&work_dir)
        .await
        .map_err(|e| BuildError::from(("creating work_dir", e)))?;
    let store = SqliteStore::open(&config.storage.data_dir.join("voxloom.db"))
        .await
        .map_err(|e| BuildError::from(("opening database", e)))?;

    // Probes and info for the provider inspection endpoint.
    let mut probes: Vec<Box<dyn ProviderProbe>> = Vec::new();
    let mut info: Vec<ProviderInfo> = Vec::new();
    for (name, p) in &config.providers {
        let base = url(&p.base_url)?;
        let key: Option<Secret> = p
            .api_key
            .as_ref()
            .map(|k| k.resolve())
            .transpose()
            .map_err(BuildError)?;
        let probe = match p.kind {
            ProviderKind::Ollama => ollama::probe(name, &base, key),
            ProviderKind::OpenaiCompatible => openrouter::probe(name, &base, key),
            ProviderKind::Tts => tts::probe(name, &base, key),
            ProviderKind::OpenNotebook => open_notebook::probe(name, &base, key),
        }
        .map_err(|e| BuildError::from(("building provider probe", e)))?;
        probes.push(probe);
        info.push(ProviderInfo {
            name: name.clone(),
            kind: serde_json::to_value(p.kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            endpoint: base.to_string(),
        });
    }

    // Book source.
    let max_bytes = config.storage.max_ebook_bytes;
    let mut paste_source = None;
    let source: Arc<dyn BookSource> = match &config.source {
        SourceConfig::Folder { name, path } => {
            Arc::new(FolderSource::new(name.clone(), path.clone(), max_bytes))
        }
        SourceConfig::Bookorbit {
            name,
            base_url,
            api_key,
            library_ids,
            skip_if_audiobook,
            ..
        } => {
            let base = url(base_url)?;
            let key = api_key.resolve().map_err(BuildError)?;
            probes.push(
                BookOrbitSource::probe(&base, key.clone())
                    .map_err(|e| BuildError::from(("bookorbit probe", e)))?,
            );
            info.push(ProviderInfo {
                name: name.clone(),
                kind: "bookorbit".into(),
                endpoint: base.to_string(),
            });
            let source = BookOrbitSource::new(
                    name.clone(),
                    base,
                    key,
                    library_ids.clone(),
                    *skip_if_audiobook,
                    max_bytes,
                )
                .map_err(|e| BuildError::from(("bookorbit source", e)))?;
            paste_source = Some(source.clone());
            Arc::new(source)
        }
    };
    SourceName::new(source.name()).map_err(|e| BuildError::from(("source name", e)))?;

    if let Some(linkding) = &config.linkding {
        info.push(ProviderInfo {
            name: "linkding".into(),
            kind: "linkding".into(),
            endpoint: linkding.public_base_url.clone(),
        });
    }

    // Generators.
    let extractor = TextExtractor {
        ebook_convert: config.extraction.ebook_convert.clone(),
        chapter_extractor: config.extraction.chapter_extractor.clone(),
        max_chars: config.extraction.max_chars,
        max_chapters: config.extraction.max_chapters,
        timeout_secs: config.extraction.timeout_secs,
    };
    let notebook_library = if let Some(library) = &config.notebook_library {
        let provider = &config.providers[&library.provider];
        let key = provider
            .api_key
            .as_ref()
            .map(|k| k.resolve())
            .transpose()
            .map_err(BuildError)?;
        Some(Arc::new(
            NotebookLibrary::new(
                url(&provider.base_url)?,
                url(&library.public_base_url)?,
                key,
                source.clone(),
                extractor.clone(),
                work_dir.clone(),
                config.storage.data_dir.join("notebook-links"),
            )
            .map_err(|e| BuildError::from(("notebook library", e)))?
            .with_web_research(library.web_research_command.clone())
            .with_linkding_directory(config.linkding.as_ref().map(|linkding| linkding.directory.clone())),
        ))
    } else {
        None
    };
    let wrap = |inner: Arc<dyn voxloom_core::ports::MediaGenerator>| -> Arc<dyn voxloom_core::ports::MediaGenerator> {
        let inner: Arc<dyn voxloom_core::ports::MediaGenerator> = match &notebook_library {
            Some(library) => Arc::new(LinkedGenerator { inner, library: library.clone(), work_root: work_dir.clone() }),
            None => inner,
        };
        Arc::new(voxloom_adapters::pipeline::TracedGenerator { inner, work: work_dir.clone() })
    };
    let mk = |g: &GeneratorConfig,
              label: &str,
              series: bool|
     -> Result<Arc<dyn voxloom_core::ports::MediaGenerator>, BuildError> {
        if let Some(c) = &g.command {
            return Ok(Arc::new(CommandGenerator {
                label: label.into(),
                spec: CommandSpec { ..c.clone() },
                source: source.clone(),
                work_root: work_dir.clone(),
                max_input_bytes: max_bytes,
                ffprobe: g.ffprobe.clone(),
                extractor: Some(extractor.clone()),
            }));
        }
        let o = g.open_notebook.as_ref().ok_or_else(|| {
            BuildError(format!("{label}: no command or open_notebook configured"))
        })?;
        let p = config
            .providers
            .get(&o.provider)
            .ok_or_else(|| BuildError(format!("{label}: unknown provider `{}`", o.provider)))?;
        let key = p
            .api_key
            .as_ref()
            .map(|k| k.resolve())
            .transpose()
            .map_err(BuildError)?;
        Ok(Arc::new(
            OpenNotebookGenerator::new(
                OpenNotebookConfig {
                    base: url(&p.base_url)?,
                    key,
                    episode_profile: o.episode_profile.clone(),
                    speaker_profile: o.speaker_profile.clone(),
                    series,
                    poll_interval: Duration::from_secs(o.poll_interval_secs.max(1)),
                    max_wait: Duration::from_secs(o.max_wait_secs),
                    max_source_chars: o.max_source_chars,
                    mastering_ffmpeg: o.mastering_ffmpeg.clone(),
                },
                source.clone(),
                work_dir.clone(),
                max_bytes,
                extractor.clone(),
                g.ffprobe.clone(),
            )
            .map_err(|e| BuildError::from(("open notebook generator", e)))?,
        ))
    };
    let mut generators = GeneratorRegistry::new();
    if notebook_library.is_some() {
        generators = generators.with(JobKind::Research, wrap(Arc::new(open_notebook::ResearchOutput)));
    }
    if let Some(g) = &config.generators.audiobook {
        generators = generators.with(
            JobKind::Audiobook,
            wrap(mk(g, "audiobook generator", false)?),
        );
    }
    if let Some(g) = &config.generators.podcast {
        generators = generators.with(JobKind::Podcast, wrap(mk(g, "podcast generator", false)?));
    }
    if let Some(g) = &config.generators.podcast_series {
        generators = generators.with(
            JobKind::PodcastSeries,
            wrap(mk(g, "podcast series generator", true)?),
        );
    }

    // Publisher.
    let publisher: Arc<dyn MediaPublisher> = match &config.audiobookshelf {
        Some(a) => {
            let base = url(&a.base_url)?;
            let token = a.api_token.resolve().map_err(BuildError)?;
            probes.push(
                AudiobookshelfPublisher::probe(&base, None)
                    .map_err(|e| BuildError::from(("audiobookshelf probe", e)))?,
            );
            info.push(ProviderInfo {
                name: "audiobookshelf".into(),
                kind: "audiobookshelf".into(),
                endpoint: base.to_string(),
            });
            let public = a.public_base_url.as_deref().map(url).transpose()?;
            Arc::new(
                AudiobookshelfPublisher::new(
                    base,
                    token,
                    AbsTarget {
                        library_id: a.audiobook_library_id.clone(),
                        folder_id: a.audiobook_folder_id.clone(),
                    },
                    AbsTarget {
                        library_id: a.podcast_library_id.clone(),
                        folder_id: a.podcast_folder_id.clone(),
                    },
                    work_dir.clone(),
                    public,
                )
                .map_err(|e| BuildError::from(("audiobookshelf publisher", e)))?,
            )
        }
        None => Arc::new(NoPublisher),
    };
    let publisher: Arc<dyn MediaPublisher> = Arc::new(voxloom_adapters::pipeline::TracedPublisher { inner: publisher, work: work_dir.clone() });

    // Seed default profiles (never overwriting operator edits).
    for p in [
        default_profile(DEFAULT_RESEARCH_PROFILE, ProfileKind::Research, "Default research", false)?,
        default_profile(
            DEFAULT_AUDIOBOOK_PROFILE,
            ProfileKind::Audiobook,
            "Default audiobook",
            false,
        )?,
        default_profile(
            DEFAULT_PODCAST_PROFILE,
            ProfileKind::Podcast,
            "Default podcast",
            true,
        )?,
        default_profile(
            DEFAULT_SERIES_PROFILE,
            ProfileKind::Podcast,
            "Default podcast series",
            true,
        )?,
    ] {
        if ProfileRepository::get(&store, &p.id)
            .await
            .map_err(|e| BuildError::from(("profiles", e)))?
            .is_none()
        {
            ProfileRepository::put(&store, &p)
                .await
                .map_err(|e| BuildError::from(("profiles", e)))?;
        }
    }

    let w = &config.worker;
    let policy = RetryPolicy {
        max_attempts: w.max_attempts,
        base_delay: Duration::from_secs(w.retry_base_secs),
        max_delay: Duration::from_secs(w.retry_max_secs),
    };
    let s = Arc::new(store.clone());
    let service = JobService {
        jobs: s.clone(),
        books: s.clone(),
        profiles: s.clone(),
        events: metrics.clone(),
        clock: clock.clone(),
        policy,
    };
    let engine = Engine {
        jobs: s.clone(),
        books: s.clone(),
        profiles: s.clone(),
        media: s.clone(),
        generators,
        publisher,
        events: metrics.clone(),
        clock: clock.clone(),
        policy,
    };
    let wake = Arc::new(Notify::new());
    let auth_token = config
        .auth
        .token
        .as_ref()
        .map(|t| t.resolve())
        .transpose()
        .map_err(BuildError)?;
    let bookorbit_public = match &config.source {
        SourceConfig::Bookorbit {
            name,
            base_url,
            public_base_url,
            ..
        } => Some((
            name.clone(),
            url(public_base_url.as_deref().unwrap_or(base_url))?,
        )),
        _ => None,
    };
    let linkding_bookmarks = match config.linkding.as_ref() {
        Some(linkding) => match (&linkding.api_base_url, &linkding.api_token_file) {
            (Some(base), Some(path)) => Some(Arc::new(
                voxloom_adapters::linkding::BookmarkClient::new(url(base)?, path.clone())
                    .map_err(|e| BuildError::from(("Linkding client", e)))?,
            )),
            _ => None,
        },
        None => None,
    };
    let reset = crate::reset::ResetControl::new(&config)
        .await
        .map_err(BuildError)?;
    let state = AppState {
        reset: reset.clone(),
        linkding_bookmarks,
        bookorbit_public,
        linkding_public: config
            .linkding
            .as_ref()
            .map(|linkding| {
                url(&linkding.public_base_url)
                    .map(|base| (linkding.directory.join("bookorbit-imports.json"), base))
            })
            .transpose()?,
        notebook_library,
        pastes: match (paste_source, config.storage.paste_epub_command.clone(), config.notebook_library.as_ref()) {
            (Some(source), Some(command), Some(_)) => Some(Arc::new(crate::pastes::Pastes::new(config.storage.data_dir.join("pastes"), command, source, work_dir.clone()))),
            _ => None,
        },
        jobs: service.clone(),
        sync: SyncService {
            source,
            books: s.clone(),
            clock: clock.clone(),
        },
        books: s.clone(),
        profiles: s.clone(),
        media: s.clone(),
        store,
        metrics,
        probes: Arc::new(probes),
        provider_info: Arc::new(info),
        auth_token,
        wake: wake.clone(),
        work_dir,
        gpu_metrics: config.telemetry.gpu_metrics.then(|| {
            config
                .telemetry
                .nvidia_smi
                .clone()
                .unwrap_or_else(|| "/usr/bin/nvidia-smi".into())
        }),
        auto_generate: w
            .auto_generate
            .iter()
            .filter_map(|k| k.parse().ok())
            .collect(),
    };
    let window = ProcessingWindow::new(w.window_start_hour, w.window_end_hour)
        .map_err(|e| BuildError::from(("worker window", e)))?;
    let worker = Worker {
        work_dir: state.work_dir.clone(),
        reset,
        jobs: s,
        engine,
        service,
        clock,
        concurrency: w.concurrency,
        poll: Duration::from_secs(w.poll_interval_secs.max(1)),
        window,
        wake,
        grace: Duration::from_secs(w.shutdown_grace_secs),
    };
    Ok(App {
        state,
        worker,
        config,
    })
}
