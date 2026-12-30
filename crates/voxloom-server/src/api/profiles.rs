use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use voxloom_core::domain::configuration::{Profile, ProfileId, ProfileKind};
use voxloom_core::domain::podcast::Speaker;

use crate::error::ApiError;
use crate::state::AppState;

#[derive(Serialize, Deserialize, ToSchema, Clone)]
pub struct SpeakerDto {
    pub name: String,
    pub voice: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileDto {
    /// Ignored on PUT: the path id wins.
    #[serde(default)]
    pub id: String,
    /// `audiobook` or `podcast`.
    pub kind: String,
    pub name: String,
    pub language: String,
    /// Name of a configured TTS provider (see `/providers`).
    pub tts_provider: Option<String>,
    pub tts_voice: Option<String>,
    /// Name of a configured LLM provider (see `/providers`).
    pub llm_provider: Option<String>,
    pub llm_model: Option<String>,
    #[serde(default)]
    pub speakers: Vec<SpeakerDto>,
}

impl From<Profile> for ProfileDto {
    fn from(p: Profile) -> Self {
        Self {
            id: p.id.to_string(),
            kind: match p.kind {
                ProfileKind::Audiobook => "audiobook",
                ProfileKind::Podcast => "podcast",
                ProfileKind::Research => "research",
            }
            .into(),
            name: p.name,
            language: p.language,
            tts_provider: p.tts_provider,
            tts_voice: p.tts_voice,
            llm_provider: p.llm_provider,
            llm_model: p.llm_model,
            speakers: p
                .speakers
                .into_iter()
                .map(|s| SpeakerDto {
                    name: s.name,
                    voice: s.voice,
                })
                .collect(),
        }
    }
}

/// List generation profiles.
#[utoipa::path(get, path = "/api/v1/profiles", security(("bearer" = [])), responses((status = 200, body = Vec<ProfileDto>)))]
pub async fn list_profiles(State(s): State<AppState>) -> Result<Json<Vec<ProfileDto>>, ApiError> {
    Ok(Json(
        s.profiles
            .list()
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    ))
}

/// Get a profile.
#[utoipa::path(get, path = "/api/v1/profiles/{id}", params(("id" = String, Path)), security(("bearer" = [])),
    responses((status = 200, body = ProfileDto), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_profile(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProfileDto>, ApiError> {
    let id = ProfileId::new(&id)?;
    let p = s.profiles.get(&id).await?.ok_or_else(|| {
        ApiError::new(
            axum::http::StatusCode::NOT_FOUND,
            "not_found",
            "profile not found",
        )
    })?;
    Ok(Json(p.into()))
}

/// Create or replace a profile. Providers are referenced by configured name only.
#[utoipa::path(put, path = "/api/v1/profiles/{id}", params(("id" = String, Path)), request_body = ProfileDto, security(("bearer" = [])),
    responses((status = 200, body = ProfileDto), (status = 400, body = crate::error::ErrorBody)))]
pub async fn put_profile(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(dto): Json<ProfileDto>,
) -> Result<Json<ProfileDto>, ApiError> {
    let kind = match dto.kind.as_str() {
        "audiobook" => ProfileKind::Audiobook,
        "podcast" => ProfileKind::Podcast,
        "research" => ProfileKind::Research,
        other => {
            return Err(ApiError::bad_request(format!(
                "unknown profile kind `{other}`"
            )))
        }
    };
    let speakers = dto
        .speakers
        .iter()
        .map(|x| Speaker::new(&x.name, &x.voice))
        .collect::<Result<Vec<_>, _>>()?;
    let profile = Profile {
        id: ProfileId::new(&id)?,
        kind,
        name: dto.name,
        language: dto.language,
        tts_provider: dto.tts_provider,
        tts_voice: dto.tts_voice,
        llm_provider: dto.llm_provider,
        llm_model: dto.llm_model,
        speakers,
    };
    profile.validate()?;
    let known = s.provider_names();
    for (field, v) in [
        ("tts_provider", &profile.tts_provider),
        ("llm_provider", &profile.llm_provider),
    ] {
        if let Some(v) = v {
            if !known.contains(&v.as_str()) {
                return Err(ApiError::bad_request(format!(
                    "{field} `{v}` is not a configured provider"
                )));
            }
        }
    }
    s.profiles.put(&profile).await?;
    Ok(Json(profile.into()))
}
