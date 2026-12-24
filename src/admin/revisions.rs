//! Every save: the list with its filters, and what one save changed.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State, rejection::PathRejection},
    http::StatusCode,
    response::Response,
};
use leptos::prelude::*;
use time::{Date, OffsetDateTime, UtcOffset};
use tokio::try_join;

use super::{
    Page,
    changes::{Changes, changes_view, compare},
    documents::{path_of, saved_by},
    failed, page,
    page::no_access,
    table::{Column, List, ListState, Sort, column, list, when, who},
    ui::{Header, Kind, empty, header, link_button, notice},
};
use crate::{
    App, answer,
    auth::{COMMAND_LINE, SignedIn, view_permission},
    content::{DOCUMENTS, Localized},
    i18n::{author, t, tr},
    islands::both,
    store::{self, Revision, RevisionFilter, RevisionSort, StoredRevision},
    upgrade,
    validate::date,
};

pub const PATH: &str = "/admin/revisions";
pub const PERMISSION: &str = "revisions.view";

impl Sort for RevisionSort {
    const ALL: &'static [(&'static str, Self)] = &[
        ("document", Self::Document),
        ("saved", Self::Saved),
        ("author", Self::Author),
    ];
    const DEFAULT: (Self, bool) = (Self::Saved, true);
}

fn name_cell(save: &Revision) -> AnyView {
    tr(&format!("document.{}", save.document))
}

fn rev_cell(save: &Revision) -> AnyView {
    let name = t("revisions.name").with("n", save.rev);
    view! { <a href=format!("{PATH}/{}/{}", save.document, save.rev)>{both(name)}</a> }.into_any()
}

/// Of a short list without an order to choose.
pub fn columns() -> [Column<'static, Revision>; 3] {
    [
        column(t("column.rev"), rev_cell),
        column(t("column.saved"), |save: &Revision| when(save.saved_at)),
        column(t("column.author"), |save: &Revision| who(&save.author)),
    ]
}

/// What to look for in the stored authors: the page has a word of its own for the command line.
fn stored_author(typed: &str) -> String {
    let shown = author(COMMAND_LINE).id;
    match typed.to_lowercase() == shown.to_lowercase() {
        true => COMMAND_LINE.into(),
        false => typed.into(),
    }
}

/// The start of a day in Jakarta.
pub fn start(day: Date) -> OffsetDateTime {
    let jakarta = UtcOffset::from_hms(7, 0, 0).expect("a valid offset");
    day.midnight().assume_offset(jakarta)
}

pub async fn index(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !user.can(PERMISSION) {
        return no_access(&user, PERMISSION).await;
    }
    // A revision shows the text of its document, so it needs that right too.
    let documents = DOCUMENTS.into_iter().filter(|d| user.can_view(d));
    let documents: Vec<_> = documents.collect();
    if documents.is_empty() {
        return no_access(&user, &view_permission(DOCUMENTS[0])).await;
    }
    let mut state = ListState::read(PATH, &query, &["document", "author", "from", "to"]);
    let chosen = documents.iter().filter(|d| **d == state.filter("document"));
    let chosen: Vec<_> = chosen.copied().collect();
    let filter = RevisionFilter {
        documents: match chosen.is_empty() {
            true => documents.clone(),
            false => chosen,
        },
        author: stored_author(state.filter("author")),
        from: date(state.filter("from")).map(start),
        before: date(state.filter("to")).and_then(Date::next_day).map(start),
    };
    let load = async {
        let total = store::count_revisions(&app.pool, &filter).await?;
        let total = i32::try_from(total).unwrap_or(i32::MAX);
        let rows = store::list_revisions(&app.pool, &filter, state.slice(total)).await?;
        Ok((total, rows))
    };
    let Some((total, rows)) = answer(load).await else {
        return failed("unavailable").await;
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("title.revisions"),
        section: PATH,
        user: Some(&user),
    };
    page(of, move || index_view(&documents, &state, rows, total)).await
}

fn index_view(
    documents: &[&'static str],
    state: &ListState<RevisionSort>,
    rows: Vec<Revision>,
    total: i32,
) -> AnyView {
    let option = |document: &&str| ((*document).to_owned(), t(&format!("document.{document}")));
    let filters = view! {
        {state.select("document", t("column.document"), documents.iter().map(option))}
        {state.input("author", t("column.author"))}
        {state.date("from", t("revisions.from"))}
        {state.date("to", t("revisions.to"))}
    };
    let [rev, ..] = columns();
    let all = List {
        caption: t("title.revisions"),
        columns: vec![
            state.column(t("column.document"), RevisionSort::Document, name_cell),
            rev,
            state.column(t("column.saved"), RevisionSort::Saved, |save: &Revision| {
                when(save.saved_at)
            }),
            state.column(
                t("column.author"),
                RevisionSort::Author,
                |save: &Revision| who(&save.author),
            ),
        ],
        rows,
        total,
        filters: Some(filters.into_any()),
        empty: t("revisions.none"),
        first: None,
    };
    let head = Header {
        title: t("title.revisions"),
        lead: Some(tr("revisions.intro")),
        ..Default::default()
    };
    view! {
        {header(head)}
        {list(state, all)}
    }
    .into_any()
}

pub async fn show(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    path: Result<Path<(String, i32)>, PathRejection>,
) -> Response {
    let known = path.ok().and_then(|Path((document, rev))| {
        let mut known = DOCUMENTS.into_iter();
        known.find(|known| *known == document).zip(Some(rev))
    });
    let Some((document, rev)) = known else {
        return failed("not_found").await;
    };
    for permission in [PERMISSION, &view_permission(document)] {
        if !user.can(permission) {
            return no_access(&user, permission).await;
        }
    }
    let load = async {
        let drafts = store::draft_documents(&app.pool);
        try_join!(store::revision(&app.pool, document, rev), drafts)
    };
    let (stored, drafts) = match answer(load).await {
        Some((Some(stored), drafts)) => (stored, drafts),
        Some((None, _)) => return failed("not_found").await,
        None => return failed("unavailable").await,
    };
    let new = (stored.schema_version, stored.body.as_str());
    let old = stored.previous_version.zip(stored.previous.as_deref());
    let changes = upgrade::revision(document, new, old, &drafts);
    let changes = changes.map(|(old, new)| compare(&old, &new));
    let of = Page {
        status: StatusCode::OK,
        title: title_of(document, rev),
        section: PATH,
        user: Some(&user),
    };
    page(of, move || show_view(document, &stored, changes)).await
}

fn title_of(document: &str, rev: i32) -> Localized {
    t("revisions.title")
        .with("document", t(&format!("document.{document}")))
        .with("n", rev)
}

fn show_view(
    document: &'static str,
    stored: &StoredRevision,
    changes: Result<Changes, String>,
) -> AnyView {
    let StoredRevision {
        revision, previous, ..
    } = stored;
    let name = |rev: i32| t("revisions.name").with("n", rev);
    let is_page = document.starts_with("page.");
    let before = match previous {
        Some(_) => name(revision.rev - 1),
        // It had the texts of `web` before.
        None if is_page => t("revisions.site"),
        None => t("diff.none"),
    };
    let first = (previous.is_none() && !is_page).then(|| view! { <p>{tr("revisions.first")}</p> });
    let changes = match changes {
        Ok(changes) if changes.is_empty() => empty(t("releases.no_changes"), None),
        Ok(changes) => changes_view(changes, before, name(revision.rev)),
        Err(_) => notice("warn", t("revisions.other_shape"), ()),
    };
    let older = previous.is_some().then(|| {
        let href = format!("{PATH}/{document}/{}", revision.rev - 1);
        let text = t("revisions.older").with("n", revision.rev - 1);
        link_button(Kind::Secondary, href, None, text)
    });
    let open = link_button(
        Kind::Secondary,
        path_of(document),
        None,
        t("revisions.document"),
    );
    let lead = view! { <p class="num">{saved_by(Some(revision))}</p> {first} };
    let head = Header {
        above: vec![(PATH.into(), t("title.revisions"))],
        title: title_of(document, revision.rev),
        lead: Some(lead.into_any()),
        actions: Some(view! { {older} {open} }.into_any()),
        ..Default::default()
    };
    view! {
        {header(head)}
        {changes}
    }
    .into_any()
}
