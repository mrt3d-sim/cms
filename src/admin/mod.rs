//! The admin interface (CMS-08, CMS-09): pages from the server, real forms and links, and a few islands.
//!
//! Every write is a form post to the address of its page. Leptos' server functions are not used on purpose: without
//! WASM they answer a form with a redirect, and the text that could not be saved would be gone.

mod changes;
mod documents;
mod editor;
mod form;
mod page;
mod releases;

use axum::{
    Router,
    extract::{DefaultBodyLimit, FromRequestParts},
    http::request::Parts,
    response::{IntoResponse, Redirect, Response},
    routing::get,
};

use crate::{App, answer, auth::User};

pub use page::{Page, assets, failed, failed_with, notice, page};

/// Form encoding can make a text three to twelve times longer, and a draft may be over every maximum.
const DOCUMENT_LIMIT: usize = 1024 * 1024;

pub fn routes() -> Router<App> {
    let document = get(documents::show)
        .post(documents::save)
        .layer(DefaultBodyLimit::max(DOCUMENT_LIMIT));
    Router::new()
        .route("/admin", get(documents::list))
        .route("/admin/documents/{document}", document)
        .route(
            "/admin/publish",
            get(releases::review).post(releases::publish),
        )
        .route("/admin/releases", get(releases::list))
        .route("/admin/releases/{id}", get(releases::show))
        .route(
            "/admin/releases/{id}/restore",
            get(releases::confirm_restore).post(releases::restore),
        )
        .route("/admin/{*path}", get(async || failed("not_found").await))
}

/// The user of the session; without one, the answer is the sign-in page.
pub struct SignedIn(pub User);

impl FromRequestParts<App> for SignedIn {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Response> {
        match answer(User::from_session(&app.pool, &parts.headers)).await {
            Some(Some(user)) => Ok(Self(user)),
            Some(None) => Err(Redirect::to("/sign-in").into_response()),
            None => Err(failed("unavailable").await),
        }
    }
}
