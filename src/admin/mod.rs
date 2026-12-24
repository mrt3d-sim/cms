//! The admin interface (CMS-08, CMS-09): pages from the server, real forms and links, and a few islands.
//!
//! Every write is a form post to the address of its page. Leptos' server functions are not used on purpose: without
//! WASM they answer a form with a redirect, and the text that could not be saved would be gone.

mod accounts;
mod audit;
mod changes;
mod documents;
mod editor;
mod feedback;
mod form;
mod invitations;
mod matrix;
mod page;
mod rail;
mod releases;
mod revisions;
mod roles;
mod show;
mod table;
mod ui;
mod users;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{any, get},
};

use crate::App;

pub use page::{Page, assets, failed, failed_with, page, signed_out, with_config};
pub use rail::with_query;

/// Form encoding can make a text three to twelve times longer, and a draft may be over every maximum.
const DOCUMENT_LIMIT: usize = 1024 * 1024;
/// A matrix with many roles; `auth` takes a message of this size.
const MATRIX_LIMIT: usize = 64 * 1024;
/// The longest note has 24 KB in a form, and one that is longer still gets an answer that keeps it.
const NOTE_LIMIT: usize = 64 * 1024;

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
        .route("/admin/feedback", get(feedback::index))
        .route(
            "/admin/feedback/{id}",
            get(feedback::show)
                .post(feedback::save)
                .layer(DefaultBodyLimit::max(NOTE_LIMIT)),
        )
        .route(
            "/admin/feedback/{id}/{action}",
            get(feedback::confirm).post(feedback::act),
        )
        .route("/admin/users", get(users::index))
        .route("/admin/users/new", get(users::new).post(users::create))
        .route("/admin/users/{id}", get(users::show))
        .route("/admin/users/{id}/edit", get(users::edit).post(users::save))
        .route(
            "/admin/users/{id}/roles",
            get(users::edit).post(users::save_roles),
        )
        .route(
            "/admin/users/{id}/{action}",
            get(users::confirm).post(users::act),
        )
        .route("/admin/roles", get(roles::index))
        .route("/admin/roles/new", get(roles::new).post(roles::create))
        .route(
            "/admin/roles/matrix",
            get(matrix::show)
                .post(matrix::review)
                .layer(DefaultBodyLimit::max(MATRIX_LIMIT)),
        )
        .route(
            "/admin/roles/matrix/apply",
            get(matrix::show)
                .post(matrix::apply)
                .layer(DefaultBodyLimit::max(MATRIX_LIMIT)),
        )
        .route("/admin/roles/{code}", get(roles::show))
        .route(
            "/admin/roles/{code}/edit",
            get(roles::edit).post(roles::save),
        )
        .route(
            "/admin/roles/{code}/delete",
            get(roles::confirm).post(roles::delete),
        )
        .route("/admin/invitations", get(invitations::index))
        .route(
            "/admin/invitations/new",
            get(invitations::new).post(invitations::create),
        )
        .route("/admin/invitations/{id}", get(invitations::show))
        .route(
            "/admin/invitations/{id}/revoke",
            get(invitations::confirm).post(invitations::revoke),
        )
        .route("/admin/audit", get(audit::index))
        .route("/admin/audit/{id}", get(audit::show))
        .route("/admin/{*path}", get(async || failed("not_found").await))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    /// A role with such a code would be hidden behind a page of `/admin/roles/`. `auth` refuses them.
    #[test]
    fn words_in_addresses_of_roles_are_reserved_codes() {
        let (source, _) = include_str!("mod.rs").split_once("#[cfg(test)]").unwrap();
        let addresses = source.split("\"/admin/").skip(1);
        let addresses = addresses.map(|rest| rest.split('"').next().unwrap());
        let is_code = |word: &&str| {
            let letters = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
            (2..=32).contains(&word.len()) && word.bytes().all(letters)
        };
        let words: BTreeSet<_> = addresses
            .filter_map(|a| a.strip_prefix("roles/")?.split('/').next())
            .filter(is_code)
            .collect();
        assert!(words.contains("new") && words.contains("matrix"));

        let proto = include_str!("../../proto/mrt3d/auth/v1/auth.proto");
        let (before, _) = proto.split_once("rpc CreateRole(").unwrap();
        let (_, list) = before.rsplit_once("address of the admin:").unwrap();
        let reserved: BTreeSet<_> = list
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .collect();
        let missing: Vec<_> = words.difference(&reserved).collect();
        assert!(missing.is_empty(), "not reserved: {missing:?}");
    }
}
