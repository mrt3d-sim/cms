//! The list of the documents, and saving one.

use std::collections::HashMap;

use axum::{
    Form,
    extract::{Path, Query, State, rejection::FormRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use leptos::prelude::*;
use tokio::try_join;

use super::{
    Page,
    changes::{Changes, compare},
    editor::{self, Draft, Notice},
    failed,
    form::{self, Submitted},
    page,
    page::{chip, no_access},
};
use crate::{
    App, answer, attempt,
    auth::{NoUser, SignedIn, User},
    content::{Body, DOCUMENTS, from_bundle},
    diff::diff,
    i18n::{moment, t, tr},
    icons::Icon,
    islands::both,
    store::{self, Error, Revision},
    validate::{Problem, problems, today},
};

/// The drafts next to the latest release: what the list and the publish page are about.
pub struct Site {
    pub drafts: Vec<(&'static str, Body)>,
    pub problems: Vec<Problem>,
    /// Nothing before the first release.
    pub latest: Option<(store::Release, Vec<(&'static str, Body)>)>,
    /// Since the latest release, or everything.
    pub changes: Changes,
}

impl Site {
    /// `Err` is the page for a failure.
    pub async fn load(app: &App) -> Result<Self, Response> {
        let load = async {
            let drafts = store::load_drafts(&app.pool);
            let latest = store::latest_release(&app.pool);
            try_join!(drafts, latest, store::list_releases(&app.pool))
        };
        let Some((drafts, latest, releases)) = answer(load).await else {
            return Err(failed("unavailable").await);
        };
        let drafts: Vec<_> = drafts.into_iter().map(|d| (d.document, d.body)).collect();
        let latest = match latest {
            Some(bundle) => {
                let released = from_release(&bundle).await?;
                let release = releases.into_iter().find(|release| release.id == bundle.id);
                release.map(|release| (release, released))
            }
            None => None,
        };
        let empty: Vec<_> = DOCUMENTS.map(|d| (d, Body::empty(d))).into();
        let released = latest.as_ref().map_or(&empty, |(_, released)| released);
        let today = today();
        Ok(Self {
            problems: drafts
                .iter()
                .flat_map(|(document, body)| problems(document, body, today))
                .collect(),
            changes: compare(released, &drafts),
            drafts,
            latest,
        })
    }
}

/// The documents of a release. One that this version cannot read is a fault, not an answer.
pub async fn from_release(bundle: &store::Bundle) -> Result<Vec<(&'static str, Body)>, Response> {
    match from_bundle(&bundle.bundle) {
        Ok(documents) => Ok(documents),
        Err(error) => {
            tracing::error!(
                error,
                release = bundle.id,
                "a stored release cannot be read"
            );
            Err(failed("internal").await)
        }
    }
}

pub async fn list(State(app): State<App>, SignedIn(user): SignedIn) -> Response {
    let documents = DOCUMENTS.into_iter().filter(|d| user.can_view(d));
    let documents: Vec<_> = documents.collect();
    if documents.is_empty() {
        return no_access(&user).await;
    }
    let site = match Site::load(&app).await {
        Ok(site) => site,
        Err(failure) => return failure,
    };
    let Some(saves) = answer(store::last_saves(&app.pool)).await else {
        return failed("unavailable").await;
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("documents.title"),
        section: "/admin",
        user: Some(&user),
    };
    page(of, move || list_view(&documents, &site, &saves)).await
}

fn list_view(
    documents: &[&'static str],
    site: &Site,
    saves: &HashMap<String, Revision>,
) -> AnyView {
    let release = site.latest.as_ref().map(|(release, _)| release.id);
    let row = |document: &'static str| {
        let count = site
            .problems
            .iter()
            .filter(|p| p.document == document)
            .count();
        let state = match count {
            0 => chip("ok", Icon::Ok, t("status.complete")),
            n => chip("crit", Icon::Alert, t("status.problems").with("n", n)),
        };
        let changed = site.changes.iter().any(|(d, _)| *d == document).then(|| {
            let text = match release {
                Some(id) => t("status.changed").with("n", id),
                None => t("status.unreleased"),
            };
            chip("info", Icon::Edit, text)
        });
        view! {
            <li class="row">
                <div>
                    <a class="row-name" href=format!("/admin/documents/{document}")>
                        {tr(&format!("document.{document}"))}
                    </a>
                    <p class="muted">{tr(&format!("where.{document}"))}</p>
                </div>
                <p class="chips">{state} {changed}</p>
                <p class="row-meta num">{saved_by(saves.get(document))}</p>
            </li>
        }
    };
    let latest = match &site.latest {
        Some((release, _)) => t("documents.latest")
            .with("n", release.id)
            .with("time", moment(release.published_at))
            .with("author", release.author.as_str()),
        None => t("documents.no_release"),
    };
    view! {
        <div class="title-row">
            <div>
                <h1>{tr("documents.title")}</h1>
                <p class="muted">{both(latest)}</p>
            </div>
            <a class="btn btn-primary" href="/admin/publish">{tr("documents.review")}</a>
        </div>
        <ul class="rows documents">{documents.iter().copied().map(row).collect_view()}</ul>
    }
    .into_any()
}

/// "Revisi 3, 19 Desember 2026 14.05 WIB, oleh dida"
pub fn saved_by(save: Option<&Revision>) -> AnyView {
    both(match save {
        Some(save) => t("editor.revision")
            .with("n", save.rev)
            .with("time", moment(save.saved_at))
            .with("author", save.author.as_str()),
        None => t("editor.never"),
    })
}

fn known(document: &str) -> Option<&'static str> {
    DOCUMENTS.into_iter().find(|known| *known == document)
}

/// The draft with its last save.
async fn load(app: &App, document: &str) -> Option<(store::Draft, Option<Revision>)> {
    let load = async { try_join!(store::load_drafts(&app.pool), store::last_saves(&app.pool)) };
    let (drafts, mut saves) = answer(load).await?;
    let draft = drafts
        .into_iter()
        .find(|draft| draft.document == document)?;
    Some((draft, saves.remove(document)))
}

pub async fn show(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    Path(document): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let Some(document) = known(&document) else {
        return failed("not_found").await;
    };
    if !user.can_view(document) {
        return no_access(&user).await;
    }
    let Some((draft, last)) = load(&app, document).await else {
        return failed("unavailable").await;
    };
    let saved = query
        .get("saved")
        .is_some_and(|rev| *rev == draft.rev.to_string());
    let draft = Draft {
        document,
        rev: draft.rev,
        body: draft.body,
        last,
    };
    let notice = if saved { Notice::Saved } else { Notice::None };
    editor::show(StatusCode::OK, Some(&user), draft, notice).await
}

/// Saves the form. Whatever goes wrong, the answer is the same form with the text that was sent.
pub async fn save(
    State(app): State<App>,
    Path(document): Path<String>,
    headers: HeaderMap,
    sent: Result<Form<Vec<(String, String)>>, FormRejection>,
) -> Response {
    let Some(document) = known(&document) else {
        return failed("not_found").await;
    };
    let sent = match sent {
        Ok(Form(pairs)) => form::read(document, pairs),
        Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return failed("too_large").await;
        }
        Err(_) => None,
    };
    let Some(Submitted {
        rev,
        mut body,
        change,
    }) = sent
    else {
        return failed("bad_form").await;
    };
    let change = match change.map(|change| (form::change(&mut body, &change), change)) {
        Some((None, _)) => return failed("bad_form").await,
        Some((Some(place), change)) => Some((change, place)),
        None => None,
    };
    let draft = |body, last| Draft {
        document,
        rev,
        body,
        last,
    };

    // Nothing from the database goes into these three pages, only what the form held.
    let user = match app.auth.user(&headers).await {
        Ok(user) => user,
        Err(NoUser::SignedOut) => {
            let status = StatusCode::UNAUTHORIZED;
            return editor::show(status, None, draft(body, None), Notice::SessionEnded).await;
        }
        Err(NoUser::Unavailable) => {
            let status = StatusCode::SERVICE_UNAVAILABLE;
            return editor::show(status, None, draft(body, None), Notice::AuthUnavailable).await;
        }
    };
    let Some(editor) = user.editor(document) else {
        let status = StatusCode::FORBIDDEN;
        return editor::show(status, Some(&user), draft(body, None), Notice::NotAllowed).await;
    };
    if let Some((change, place)) = change {
        let notice = Notice::Changed { change, place };
        return editor::show(StatusCode::OK, Some(&user), draft(body, None), notice).await;
    }

    let json = serde_json::to_string(&body).expect("a document has only string keys");
    match attempt(store::save_draft(&app.pool, rev, &json, &editor)).await {
        Some(Ok(rev)) => saved(document, rev),
        Some(Err(Error::Conflict { .. })) => match load(&app, document).await {
            Some((theirs, last)) => {
                let changes = diff(document, &theirs.body, &body);
                if changes.is_empty() {
                    return saved(document, theirs.rev);
                }
                let rev = theirs.rev;
                let mine = Draft {
                    rev,
                    ..draft(body, last)
                };
                let status = StatusCode::CONFLICT;
                editor::show(status, Some(&user), mine, Notice::Conflict(changes)).await
            }
            None => unavailable(&user, draft(body, None)).await,
        },
        // Only for a shape that the form cannot have.
        Some(Err(_)) => failed("bad_form").await,
        None => unavailable(&user, draft(body, None)).await,
    }
}

async fn unavailable(user: &User, draft: Draft) -> Response {
    let status = StatusCode::SERVICE_UNAVAILABLE;
    editor::show(status, Some(user), draft, Notice::Unavailable).await
}

/// A redirect, so that a reload does not send the form again.
fn saved(document: &str, rev: i32) -> Response {
    Redirect::to(&format!("/admin/documents/{document}?saved={rev}")).into_response()
}
