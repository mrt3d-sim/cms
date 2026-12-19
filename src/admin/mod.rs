//! The admin interface (CMS-08, CMS-09): pages from the server, real forms and links, and a few islands.
//!
//! Every write is a form post to the address of its page. Leptos' server functions are not used on purpose: without
//! WASM they answer a form with a redirect, and the text that could not be saved would be gone.

mod changes;
mod documents;
mod editor;
mod form;
mod page;
mod rail;
mod releases;
mod revisions;
mod show;
mod table;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{any, get},
};

use crate::App;

pub use page::{Page, assets, failed, failed_with, notice, page, signed_out, with_config};
pub use rail::with_query;

/// Form encoding can make a text three to twelve times longer, and a draft may be over every maximum.
const DOCUMENT_LIMIT: usize = 1024 * 1024;

pub fn routes() -> Router<App> {
    let form = || {
        get(documents::edit)
            .post(documents::save)
            .layer(DefaultBodyLimit::max(DOCUMENT_LIMIT))
    };
    Router::new()
        .route("/admin", get(rail::home))
        .route("/admin/access", get(rail::access))
        .route("/admin/content", get(documents::content))
        .route("/admin/content/{document}", get(show::show))
        .route("/admin/content/{document}/edit", form())
        .route("/admin/station-facts", get(documents::facts))
        .route("/admin/station-facts/{station}", get(show::show))
        .route("/admin/station-facts/{station}/edit", form())
        .route("/admin/documents/{document}", any(documents::moved))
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
        .route("/admin/revisions", get(revisions::index))
        .route("/admin/revisions/{document}/{rev}", get(revisions::show))
        .route("/admin/{*path}", get(async || failed("not_found").await))
}
