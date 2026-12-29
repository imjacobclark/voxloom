//! Local React/shadcn production console, served as bundled static assets.

use axum::extract::State;
use axum::http::{header, HeaderValue};
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use axum::Router;

use crate::state::AppState;

const INDEX: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Voxloom</title><link rel="stylesheet" href="/ui.css"></head><body><div id="root" data-auth-required="AUTH_REQUIRED" data-linkding-enabled="LINKDING_ENABLED"></div><script type="module" src="/ui.js"></script></body></html>"#;

const JS: &str = include_str!("../ui/dist/ui.js");
const CSS: &str = include_str!("../ui/dist/ui.css");

pub fn router() -> Router<AppState> {
    let csp = HeaderValue::from_static("default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
    Router::new()
        .route(
            "/",
            get(move |State(state): State<AppState>| async move {
                (
                    [(header::CONTENT_SECURITY_POLICY, csp)],
                    Html(
                        INDEX
                            .replace(
                                "AUTH_REQUIRED",
                                if state.auth_token.is_some() {
                                    "true"
                                } else {
                                    "false"
                                },
                            )
                            .replace(
                                "LINKDING_ENABLED",
                                if state.linkding_bookmarks.is_some() {
                                    "true"
                                } else {
                                    "false"
                                },
                            ),
                    ),
                )
            }),
        )
        .route(
            "/ui.js",
            get(|| async { ([(header::CONTENT_TYPE, "text/javascript")], JS).into_response() }),
        )
        .route(
            "/ui.css",
            get(|| async { ([(header::CONTENT_TYPE, "text/css")], CSS).into_response() }),
        )
}
