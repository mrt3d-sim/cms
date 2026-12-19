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

use axum::{Router, extract::DefaultBodyLimit, routing::get};

use crate::App;

pub use page::{Page, assets, failed, failed_with, notice, page, signed_out, with_config};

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
