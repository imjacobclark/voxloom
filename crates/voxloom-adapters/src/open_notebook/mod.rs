//! Open Notebook (<https://github.com/lfnovo/open-notebook>, MIT): conversational podcast generation.
//!
//! Contract used, read from Open Notebook's source (`api/routers/podcasts.py`, `api/podcast_service.py`,
//! `commands/podcast_commands.py`, `api/auth.py`):
//! * Auth: `Authorization: Bearer <OPEN_NOTEBOOK_PASSWORD>` when the server has a password set.
//! * `POST /api/podcasts/generate` `{episode_profile, speaker_profile, episode_name, content, briefing_suffix?}`
//!   → `{job_id, status}`.
//! * `GET  /api/podcasts/jobs/{job_id}` → `{status, result:{success, episode_id, error_message}, error_message}`.
//! * `GET  /api/podcasts/episodes` → `[{id, name, audio_file, job_status, error_message}]`.
//! * `GET  /api/podcasts/episodes/{id}/audio` → audio bytes. `DELETE /api/podcasts/episodes/{id}`.
//!
//! **Idempotency:** the episode name is derived from the Voxloom job id (`voxloom-<job>[-NNN]`), so after a
//! crash the generator finds and reuses the episode instead of creating a duplicate.
//! Episode and speaker *profiles* (models, voices, languages) are managed in Open Notebook itself and referenced here by name.

mod generator;
mod library;

pub use generator::{OpenNotebookConfig, OpenNotebookGenerator};
pub use library::{LinkedGenerator, NotebookLibrary, NotebookLink, ResearchOutput};

use url::Url;
use voxloom_core::ports::ProviderProbe;

use crate::{http::HttpProbe, secret::Secret, url_guard};

/// Probes Open Notebook's unauthenticated `/health` endpoint.
pub fn probe(
    name: &str,
    endpoint: &Url,
    bearer: Option<Secret>,
) -> reqwest::Result<Box<dyn ProviderProbe>> {
    Ok(Box::new(HttpProbe::new(
        name,
        url_guard::join(endpoint, "/health"),
        bearer,
    )?))
}
