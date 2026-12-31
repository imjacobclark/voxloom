//! Read-only estimate of cloud generation costs from actual cleaned source text.
use crate::{pastes::Outputs, state::AppState};
use serde::Serialize;
use std::path::Path;
use tokio::sync::Mutex;
use voxloom_core::domain::workflow::JobKind;

#[derive(Clone, Default, Serialize, utoipa::ToSchema)]
pub struct Estimate {
    pub state: String,
    pub books: usize,
    pub measured: usize,
    pub missing: usize,
    pub audiobook_bytes: u64,
    pub podcasts: usize,
    pub research_bytes: u64,
    pub low_usd: f64,
    pub high_usd: f64,
    pub speech_per_million_bytes: f64,
    pub input_per_million_tokens: f64,
    pub output_per_million_tokens: f64,
    pub message: Option<String>,
}

impl Estimate {
    fn update_cost(&mut self) {
        let input = self.input_per_million_tokens / 1e6;
        let output = self.output_per_million_tokens / 1e6;
        let speech = self.speech_per_million_bytes / 1e6;
        // A transcript includes a draft and review; reasoning and synthesis are
        // variable. Narration normalization and quality retries can add bytes.
        let research_tokens = self.research_bytes as f64 / 3.5;
        let podcasts = self.podcasts as f64;
        let narration = self.audiobook_bytes as f64;
        self.low_usd = (narration + podcasts * 18000.0) * speech
            + (research_tokens * 1.3 + podcasts * 25000.0) * input
            + (research_tokens * 0.12 + podcasts * 10000.0) * output;
        self.high_usd = (narration * 1.35 + podcasts * 45000.0) * speech
            + (research_tokens * 3.0 + podcasts * 100000.0) * input
            + (research_tokens * 0.5 + podcasts * 35000.0) * output;
    }
}

pub async fn calculate(
    app: &AppState,
    scratch: &Path,
    status: &Mutex<Estimate>,
) -> Result<(), String> {
    let library = app
        .notebook_library
        .as_ref()
        .ok_or("Notebook library is unavailable")?;
    let (input, output, speech) = library.turbo_rates().await.map_err(|e| e.message)?;
    let mut estimate = Estimate {
        state: "running".into(),
        speech_per_million_bytes: speech * 1e6,
        input_per_million_tokens: input * 1e6,
        output_per_million_tokens: output * 1e6,
        ..Default::default()
    };
    let mut books = Vec::new();
    for offset in (0..).step_by(500) {
        let page = app
            .books
            .list(500, offset)
            .await
            .map_err(|e| e.to_string())?;
        let done = page.len() < 500;
        books.extend(page);
        if done {
            break;
        }
    }
    estimate.books = books.len();
    let pastes = match &app.pastes {
        Some(pastes) => pastes.list().await.map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    for paste in pastes
        .iter()
        .filter(|paste| !books.iter().any(|book| Some(book.id) == paste.book_id))
    {
        estimate.books += 1;
        estimate.measured += 1;
        estimate.research_bytes += paste.text.len() as u64;
        if matches!(paste.outputs, Outputs::Audiobook | Outputs::Both) {
            estimate.audiobook_bytes += paste.text.len() as u64;
        }
        if matches!(paste.outputs, Outputs::Podcast | Outputs::Both) {
            estimate.podcasts += 1;
        }
    }
    *status.lock().await = estimate.clone();
    for book in books {
        let paste = pastes.iter().find(|paste| paste.book_id == Some(book.id));
        let (audio, podcast, research) = match paste.map(|p| &p.outputs) {
            Some(Outputs::Both) => (true, true, true),
            Some(Outputs::Podcast) => (false, true, true),
            Some(Outputs::Audiobook) => (true, false, true),
            Some(Outputs::Research) => (false, false, true),
            None => (
                app.auto_generate.contains(&JobKind::Audiobook),
                app.auto_generate.contains(&JobKind::Podcast),
                app.auto_generate.contains(&JobKind::Podcast)
                    || app.auto_generate.contains(&JobKind::Research),
            ),
        };
        if podcast {
            estimate.podcasts += 1;
        }
        match library
            .estimate_book_bytes(&book, &scratch.join(book.id.to_string()))
            .await
        {
            Ok(bytes) => {
                estimate.measured += 1;
                if audio {
                    estimate.audiobook_bytes += bytes;
                }
                if research {
                    estimate.research_bytes += bytes;
                }
            }
            Err(_) => estimate.missing += 1,
        }
        estimate.update_cost();
        *status.lock().await = estimate.clone();
    }
    estimate.state = "completed".into();
    estimate.update_cost();
    *status.lock().await = estimate;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speech_is_priced_by_utf8_bytes() {
        let mut estimate = Estimate {
            audiobook_bytes: 1_000_000,
            speech_per_million_bytes: 15.0,
            ..Default::default()
        };
        estimate.update_cost();
        assert!((estimate.low_usd - 15.0).abs() < 0.001);
        assert!((estimate.high_usd - 20.25).abs() < 0.001);
        estimate.podcasts = 10;
        estimate.update_cost();
        assert!(estimate.high_usd > estimate.low_usd && estimate.low_usd > 15.0);
    }
}
