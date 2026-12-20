//! The lists of the documents, the form of one, and saving it.

use std::collections::HashMap;

use axum::{
    Form,
    extract::{
        DefaultBodyLimit, FromRequest, FromRequestParts, Path, Query, RawQuery, Request, State,
    },
    http::{StatusCode, request::Parts},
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
    page::{no_access, signed_out},
    rail::with_query,
    revisions,
    table::{List, ListState, Sort, column, list, menu_column, when, who},
    ui::{Header, Item, Kind, chip, header, link_button},
};
use crate::{
    App, answer, attempt,
    auth::{NoUser, SignedIn, User, view_permission},
    content::{Body, DOCUMENTS, Localized, StationFacts},
    diff::diff,
    i18n::{author, moment, t, tr},
    icons::Icon,
    islands::both,
    store::{self, Error, Revision},
    upgrade::{Documents, is_earlier, read_bundle},
    validate::{Problem, problems, today},
};

pub const CONTENT: &str = "/admin/content";
pub const FACTS: &str = "/admin/station-facts";

/// The list that a document is in.
pub fn section_of(document: &str) -> &'static str {
    match document.strip_prefix("station.") {
        Some(_) => FACTS,
        None => CONTENT,
    }
}

/// The index that a document is in, as the first step above its page.
pub fn index_crumb(document: &str) -> (String, Localized) {
    let section = section_of(document);
    let title = if section == FACTS {
        t("title.facts")
    } else {
        t("title.content")
    };
    (section.into(), title)
}

/// The page of a document; its form is at `/edit` below it.
pub fn path_of(document: &str) -> String {
    let name = document.strip_prefix("station.").unwrap_or(document);
    format!("{}/{name}", section_of(document))
}

/// The document that an address is about.
pub struct Document(pub &'static str);

impl FromRequestParts<App> for Document {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _: &App) -> Result<Self, Response> {
        let path = parts.uri.path();
        let path = path.strip_suffix("/edit").unwrap_or(path);
        match DOCUMENTS.into_iter().find(|known| path_of(known) == path) {
            Some(document) => Ok(Self(document)),
            None => Err(failed("not_found").await),
        }
    }
}

/// The address of the form before there was a page to read. 307 keeps a form that is still open somewhere whole.
pub async fn moved(Path(document): Path<String>, RawQuery(query): RawQuery) -> Response {
    match DOCUMENTS.contains(&document.as_str()) {
        true => {
            let path = format!("{}/edit", path_of(&document));
            Redirect::temporary(&with_query(&path, query)).into_response()
        }
        false => failed("not_found").await,
    }
}

/// The drafts next to the latest release: what the lists, the pages of a document and the publish page are about.
pub struct Site {
    pub drafts: Documents,
    pub problems: Vec<Problem>,
    /// Nothing before the first release.
    pub latest: Option<(store::Release, Documents)>,
    /// `web` cannot read the latest release: it has an earlier version of the bundle.
    pub is_earlier: bool,
    /// Since the latest release, or everything.
    pub changes: Changes,
}

impl Site {
    /// `Err` is the page for a failure.
    pub async fn load(app: &App) -> Result<Self, Response> {
        let load = async {
            let drafts = store::draft_documents(&app.pool);
            let (drafts, latest) = try_join!(drafts, store::latest_release(&app.pool))?;
            let release = match &latest {
                Some(bundle) => store::release_info(&app.pool, bundle.id).await?,
                None => None,
            };
            Ok((drafts, latest.zip(release)))
        };
        let Some((drafts, latest)) = answer(load).await else {
            return Err(failed("unavailable").await);
        };
        let is_earlier = latest.as_ref().is_some_and(|(b, _)| is_earlier(&b.bundle));
        let latest = match latest {
            Some((bundle, release)) => Some((release, from_release(&bundle, &drafts).await?)),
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
            is_earlier,
        })
    }

    pub fn problems_of(&self, document: &str) -> Vec<Problem> {
        let problems = self.problems.iter();
        problems
            .filter(|problem| problem.document == document)
            .cloned()
            .collect()
    }

    /// Complete or not, and changed since the latest release or not.
    pub fn state_of(&self, document: &str) -> AnyView {
        let changed = self.changes.iter().any(|(d, _)| *d == document).then(|| {
            let text = match &self.latest {
                Some((release, _)) => t("status.changed").with("n", release.id),
                None => t("status.unreleased"),
            };
            chip("info", Icon::Edit, text)
        });
        let complete = complete(self.problems_of(document).len());
        view! { <span class="chips">{complete} {changed}</span> }.into_any()
    }

    /// The draft, when the document is the one of a station.
    fn station(&self, document: &str) -> Option<&StationFacts> {
        match self.drafts.iter().find(|(d, _)| *d == document) {
            Some((_, Body::Station(station))) => Some(station),
            _ => None,
        }
    }

    fn release_line(&self) -> Localized {
        match &self.latest {
            Some((release, _)) => t("documents.latest")
                .with("n", release.id)
                .with("time", moment(release.published_at))
                .with("author", author(&release.author)),
            None => t("documents.no_release"),
        }
    }
}

pub fn complete(problems: usize) -> AnyView {
    match problems {
        0 => chip("ok", Icon::Ok, t("status.complete")),
        n => chip("crit", Icon::Alert, t("status.problems").with("n", n)),
    }
}

/// The documents of a release. One that this version cannot read is a fault, not an answer. One of an earlier version
/// takes what it lacks from the drafts.
pub async fn from_release(
    bundle: &store::Bundle,
    drafts: &Documents,
) -> Result<Documents, Response> {
    match read_bundle(&bundle.bundle, drafts) {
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

#[derive(Clone, Copy, PartialEq)]
enum By {
    /// As in `DOCUMENTS`: from the top of the landing page to its end.
    Place,
    Saved,
    Author,
}

impl Sort for By {
    const ALL: &'static [(&'static str, Self)] = &[
        ("place", Self::Place),
        ("saved", Self::Saved),
        ("author", Self::Author),
    ];
    const DEFAULT: (Self, bool) = (Self::Place, false);
}

type Asked = Query<HashMap<String, String>>;

pub async fn content(State(app): State<App>, SignedIn(user): SignedIn, query: Asked) -> Response {
    index(&app, &user, query, CONTENT, t("title.content")).await
}

pub async fn facts(State(app): State<App>, SignedIn(user): SignedIn, query: Asked) -> Response {
    index(&app, &user, query, FACTS, t("title.facts")).await
}

async fn index(
    app: &App,
    user: &User,
    Query(query): Asked,
    section: &'static str,
    title: Localized,
) -> Response {
    let documents = DOCUMENTS.into_iter().filter(|d| section_of(d) == section);
    let documents: Vec<_> = documents.collect();
    let permission = view_permission(documents[0]);
    if !user.can(&permission) {
        return no_access(user, &permission).await;
    }
    let site = match Site::load(app).await {
        Ok(site) => site,
        Err(failure) => return failure,
    };
    let Some(saves) = answer(store::last_saves(&app.pool)).await else {
        return failed("unavailable").await;
    };
    let of = Page {
        status: StatusCode::OK,
        title: title.clone(),
        section,
        user: Some(user),
    };
    let state = ListState::read(section, &query, &[]);
    let actor = user.clone();
    page(of, move || {
        index_view(title, documents, &site, &saves, state, &actor)
    })
    .await
}

fn index_view(
    title: Localized,
    mut documents: Vec<&'static str>,
    site: &Site,
    saves: &HashMap<String, Revision>,
    mut state: ListState<By>,
    user: &User,
) -> AnyView {
    let total = documents.len() as i32;
    let order = state.slice(total);
    match order.sort {
        By::Place => {}
        By::Saved => documents.sort_by_key(|d| saves.get(*d).map(|last| last.saved_at)),
        By::Author => documents.sort_by_key(|d| saves.get(*d).map(|last| &last.author)),
    }
    if order.descending {
        documents.reverse();
    }
    let place = |name| {
        state.column(name, By::Place, |document: &&str| {
            let name = tr(&format!("document.{document}"));
            view! { <a href=path_of(document)>{name}</a> }.into_any()
        })
    };
    let mut columns = if site.station(documents[0]).is_some() {
        let count = |of: fn(&StationFacts) -> usize| {
            move |document: &&str| site.station(document).map(of).into_any()
        };
        let facts = count(|station| station.groups.iter().map(|group| group.facts.len()).sum());
        let sources = count(|station| station.sources.len());
        vec![
            place(t("column.station")),
            column(t("column.facts"), facts).numeric(),
            column(t("column.sources"), sources).numeric(),
        ]
    } else {
        let place_on_page = |document: &&str| {
            let place = tr(&format!("where.{document}"));
            view! { <span class="muted">{place}</span> }.into_any()
        };
        vec![
            place(t("column.document")),
            column(t("column.where"), place_on_page),
        ]
    };
    let last = |show: fn(&Revision) -> AnyView| {
        move |document: &&str| saves.get(*document).map(show).into_any()
    };
    columns.extend([
        column(t("column.state"), |document: &&str| site.state_of(document)),
        column(t("column.rev"), last(|last| last.rev.into_any())).numeric(),
        state.column(
            t("column.saved"),
            By::Saved,
            last(|last| when(last.saved_at)),
        ),
        state.column(
            t("column.author"),
            By::Author,
            last(|last| who(&last.author)),
        ),
        menu_column(
            |document: &&str| t(&format!("document.{document}")),
            |document| {
                let edit = user.editor(document).map(|_| Item {
                    href: format!("{}/edit", path_of(document)),
                    shape: Icon::Edit,
                    label: t("show.edit"),
                    asks: false,
                    danger: false,
                });
                let history = user.can(revisions::PERMISSION).then(|| Item {
                    href: format!("{}?document={document}", revisions::PATH),
                    shape: Icon::History,
                    label: t("title.revisions"),
                    asks: false,
                    danger: false,
                });
                edit.into_iter().chain(history).collect()
            },
        ),
    ]);
    let all = List {
        caption: title.clone(),
        columns,
        rows: documents,
        total,
        filters: None,
        empty: t("documents.no_release"),
        first: None,
    };
    let head = Header {
        title,
        lead: Some(both(site.release_line())),
        actions: user.can("releases.view").then(review_link),
        ..Default::default()
    };
    view! {
        {header(head)}
        {list(&state, all)}
    }
    .into_any()
}

pub fn review_link() -> AnyView {
    link_button(Kind::Primary, "/admin/publish", None, t("documents.review"))
}

/// "Revisi 3, 19 Desember 2026 14.05 WIB, oleh tester-a"
pub fn saved_by(save: Option<&Revision>) -> AnyView {
    both(match save {
        Some(save) => t("editor.revision")
            .with("n", save.rev)
            .with("time", moment(save.saved_at))
            .with("author", author(&save.author)),
        None => t("editor.never"),
    })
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

pub async fn edit(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    Document(document): Document,
    Query(query): Asked,
) -> Response {
    if !user.can_view(document) {
        return no_access(&user, &view_permission(document)).await;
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

/// For somebody who is not signed in. Enough for every document of today with room to spare, and no work for a script.
const UNKNOWN_SENDER_LIMIT: usize = 128 * 1024;

/// Saves the form. Whatever goes wrong, the answer is the same form with the text that was sent.
pub async fn save(
    State(app): State<App>,
    Document(document): Document,
    mut request: Request,
) -> Response {
    let user = app.auth.user(request.headers()).await;
    if user.is_err() {
        DefaultBodyLimit::max(UNKNOWN_SENDER_LIMIT).apply(&mut request);
    }
    let sent = match Form::<Vec<(String, String)>>::from_request(request, &app).await {
        Ok(Form(pairs)) => form::read(document, pairs),
        Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return match user {
                Ok(_) => failed("too_large").await,
                Err(NoUser::SignedOut) => signed_out().await,
                Err(NoUser::Unavailable) => failed("auth").await,
            };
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
    let user = match user {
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
    Redirect::to(&format!("{}/edit?saved={rev}", path_of(document))).into_response()
}
