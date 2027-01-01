//! Read-only estimate of cloud generation costs from actual cleaned source text.
use crate::{pastes::Outputs, state::AppState};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::sync::Mutex;
use voxloom_core::domain::{catalogue::Book, workflow::JobKind};

#[derive(Clone, Default, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Estimate {
    pub state: String,
    pub books: usize,
    pub measured: usize,
    pub missing: usize,
    pub audiobook_bytes: u64,
    pub podcasts: usize,
    #[serde(default)]
    pub podcast_low_bytes: u64,
    #[serde(default)]
    pub podcast_high_bytes: u64,
    #[serde(default)]
    pub podcast_segments: u64,
    #[serde(default)]
    pub budget_version: u8,
    pub research_bytes: u64,
    pub low_usd: f64,
    pub high_usd: f64,
    #[serde(default)]
    pub language_low_usd: f64,
    #[serde(default)]
    pub language_high_usd: f64,
    #[serde(default)]
    pub audiobook_usd: f64,
    #[serde(default)]
    pub podcast_low_usd: f64,
    #[serde(default)]
    pub podcast_high_usd: f64,
    pub speech_per_million_bytes: f64,
    pub input_per_million_tokens: f64,
    pub output_per_million_tokens: f64,
    pub message: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub editorial_model: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub length: Option<String>,
    #[serde(default)]
    pub editorial_input_per_million_tokens: Option<f64>,
    #[serde(default)]
    pub editorial_output_per_million_tokens: Option<f64>,
    #[serde(default)]
    pub measured_at: Option<String>,
}

impl Estimate {
    fn add_podcast(&mut self, (minutes_low, minutes_high, segments): (u64, u64, u64)) {
        self.podcasts += 1;
        // Estimated UTF-8 bytes per spoken minute including performance cues.
        self.podcast_low_bytes += minutes_low * 750;
        self.podcast_high_bytes += minutes_high * 1050;
        self.podcast_segments += segments;
    }
    pub fn comparison(&self, input: f64, output: f64) -> Self {
        let mut estimate = self.clone();
        estimate.input_per_million_tokens = input;
        estimate.output_per_million_tokens = output;
        estimate.update_cost();
        estimate
    }
    pub(crate) fn update_cost(&mut self) {
        let input = self.input_per_million_tokens / 1e6;
        let output = self.output_per_million_tokens / 1e6;
        let editorial_input = self.editorial_input_per_million_tokens.unwrap_or(self.input_per_million_tokens) / 1e6;
        let editorial_output = self.editorial_output_per_million_tokens.unwrap_or(self.output_per_million_tokens) / 1e6;
        let speech = self.speech_per_million_bytes / 1e6;
        // Price measured audiobook bytes once. Podcast length and text-model
        // reasoning vary, so show a range; successful speech repeated for quality
        // or failed local publication can add charges beyond this estimate.
        let research_tokens = self.research_bytes as f64 / 3.5;
        let podcasts = if self.budget_version > 0 { self.podcast_segments as f64 / 8.0 } else { self.podcasts as f64 };
        let narration = self.audiobook_bytes as f64;
        self.audiobook_usd = narration * speech;
        self.podcast_low_usd = if self.budget_version > 0 { self.podcast_low_bytes as f64 } else { self.podcasts as f64 * 18000.0 } * speech;
        self.podcast_high_usd = if self.budget_version > 0 { self.podcast_high_bytes as f64 } else { self.podcasts as f64 * 45000.0 } * speech;
        self.language_low_usd = research_tokens * 1.3 * input + podcasts * 25000.0 * editorial_input
            + research_tokens * 0.12 * output + podcasts * 10000.0 * editorial_output;
        self.language_high_usd = research_tokens * 3.0 * input + podcasts * 100000.0 * editorial_input
            + research_tokens * 0.5 * output + podcasts * 35000.0 * editorial_output;
        self.low_usd = self.audiobook_usd + self.podcast_low_usd + self.language_low_usd;
        self.high_usd = self.audiobook_usd + self.podcast_high_usd + self.language_high_usd;
    }
}

async fn measure_book(app: &AppState, book: &Book, scratch: &Path, need_chapters: bool) -> Result<(u64, Option<usize>), String> {
    let cached = app.store.content_size(book).await.map_err(|e| e.to_string())?;
    if let Some((bytes, chapters)) = cached {
        if !need_chapters || chapters.is_some() { return Ok((bytes, chapters)); }
    }
    let library = app.notebook_library.as_ref().ok_or("Notebook library is unavailable")?;
    match library.estimate_book_bytes(book, &scratch.join(book.id.to_string())).await {
        Ok((bytes, chapters)) => {
            app.store.record_content_size(book, bytes, chapters).await.map_err(|e| e.to_string())?;
            Ok((bytes, Some(chapters)))
        }
        Err(error) => cached.ok_or(error.message),
    }
}

/// Measure without inference so the worker can claim the smallest source first.
pub async fn measure_queue(app: &AppState, progress: Option<&Path>) -> Result<(), String> {
    if app.notebook_library.is_none() { return Ok(()); }
    let scratch = app.work_dir.join("queue-size");
    for offset in (0..).step_by(500) {
        let books = app.books.list(500, offset).await.map_err(|e| e.to_string())?;
        for (index, book) in books.iter().enumerate() {
            if let Some(path) = progress {
                let _ = tokio::fs::write(path, format!("Measuring source {}: {}", offset as usize + index + 1, book.title.as_str())).await;
            }
            if let Err(error) = measure_book(app, book, &scratch, false).await {
                tracing::warn!(title=%book.title.as_str(), %error, "Source size unavailable; queue after measured sources");
            }
        }
        if books.len() < 500 { break; }
    }
    Ok(())
}

pub async fn calculate(
    app: &AppState,
    scratch: &Path,
    status: &Mutex<Estimate>,
    model: &str,
    editorial: &str,
    production: &crate::reset::ProductionPreferences,
) -> Result<(), String> {
    let library = app
        .notebook_library
        .as_ref()
        .ok_or("Notebook library is unavailable")?;
    let (input, output, speech) = library.turbo_rates(model).await.map_err(|e| e.message)?;
    let (editorial_input, editorial_output, _) = library.turbo_rates(editorial).await.map_err(|e| e.message)?;
    let mut estimate = Estimate {
        state: "running".into(),
        model: model.into(),
        speech_per_million_bytes: speech * 1e6,
        input_per_million_tokens: input * 1e6,
        output_per_million_tokens: output * 1e6,
        budget_version: 2,
        editorial_model: editorial.into(),
        profile: production.profile.clone(),
        length: production.length.clone(),
        editorial_input_per_million_tokens: Some(editorial_input * 1e6),
        editorial_output_per_million_tokens: Some(editorial_output * 1e6),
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
            estimate.add_podcast((3, 5, 3));
        }
    }
    *status.lock().await = estimate.clone();
    for book in books {
        estimate.message = Some(format!("Measuring {}",book.title.as_str()));
        *status.lock().await = estimate.clone();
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
        match measure_book(app, &book, scratch, podcast).await
        {
            Ok((bytes, chapters)) => {
                estimate.measured += 1;
                if podcast {
                    let budget = chapters.map(|n| voxloom_adapters::open_notebook::NotebookLibrary::podcast_budget(&book,n,bytes)).unwrap_or((25,40,8));
                    let budget = match production.profile.as_deref() {
                        Some("brief") => (3,5,3),
                        Some("technical") => (20,40,9),
                        Some("documentary") => (25,45,9),
                        Some("fiction") => (20,30,7),
                        Some("debate") => (15,30,7),
                        Some("critique") => (12,23,6),
                        Some("chapter_companion") => (10,20,5),
                        Some("deep_dive") => (25,40,8),
                        _ => budget,
                    };
                    let length = if budget.2 == 3 { 1.0 } else { match production.length.as_deref() { Some("short") => 0.6, Some("long") => 1.25, _ => 1.0 } };
                    estimate.add_podcast(((budget.0 as f64*length).ceil() as u64, (budget.1 as f64*length).ceil() as u64, budget.2));
                }
                if audio {
                    estimate.audiobook_bytes += bytes;
                }
                if research {
                    estimate.research_bytes += bytes;
                }
            }
            Err(_) => { estimate.missing += 1; if podcast { estimate.add_podcast((25,40,8)); } }
        }
        estimate.update_cost();
        *status.lock().await = estimate.clone();
    }
    estimate.state = "completed".into();
    estimate.message = None;
    estimate.measured_at = Some(chrono::Utc::now().to_rfc3339());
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
        assert!((estimate.high_usd - 15.0).abs() < 0.001);
        estimate.podcasts = 10;
        estimate.update_cost();
        assert!(estimate.high_usd > estimate.low_usd && estimate.low_usd > 15.0);
        assert_eq!(estimate.language_high_usd, 0.0);
        assert_eq!(estimate.language_low_usd, 0.0);
    }
    #[test]
    fn brief_podcast_has_smaller_speech_budget_and_free_language() {
        let mut estimate = Estimate { budget_version: 1, speech_per_million_bytes: 15.0, ..Default::default() };
        estimate.add_podcast((3, 5, 3));
        estimate.update_cost();
        assert!((estimate.podcast_low_usd - 0.03375).abs() < 0.000001);
        assert!((estimate.podcast_high_usd - 0.07875).abs() < 0.000001);
        assert_eq!(estimate.language_high_usd, 0.0);
    }
}
