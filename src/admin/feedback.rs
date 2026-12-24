//! What visitors sent: the list, one entry with its state and a note, and the questions before an entry is published,
//! taken back or deleted. All of it is text of strangers, so it shows as text and never as HTML.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State, rejection::PathRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use leptos::prelude::*;
use serde::Deserialize;
use time::OffsetDateTime;

use super::{
    Page,
    accounts::{Question, Sent, facts, question_view},
    failed, page,
    page::{forbidden, no_access, send_again, sender},
    releases::refused,
    table::{List, ListState, Sort, column, list, when},
    ui::{
        self, Header, Kind, asking_link, button, chip, described_by, header, hidden, in_textarea,
        notice, section_head, toast,
    },
};
use crate::{
    App, answer,
    auth::{Reader, SignedIn, User},
    content::Localized,
    feedback::{self, APPS, Entry, Filter, KINDS, STATES, TEXT_LIMIT},
    i18n::{same, t, tr, word},
    icons::Icon,
    islands::{Select, both},
    validate::length,
};

pub const PATH: &str = "/admin/feedback";
/// To read, and to answer with a state and a note (decision 632).
pub const PERMISSION: &str = "content.update";
/// To publish, take back and delete, and to see an e-mail address.
const MODERATE: &str = "releases.publish";

#[derive(Clone, Copy, PartialEq)]
enum By {
    Sent,
}

impl Sort for By {
    const ALL: &'static [(&'static str, Self)] = &[("sent", Self::Sent)];
    const DEFAULT: (Self, bool) = (Self::Sent, true);
}

/// What needs a question first. Its name is in the address.
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    Publish,
    TakeBack,
    Delete,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Publish => "publish",
            Self::TakeBack => "take-back",
            Self::Delete => "delete",
        }
    }

    fn address(self, id: i32) -> String {
        format!("{}/{}", path_of(id), self.name())
    }

    fn submit(self) -> Localized {
        t(&format!("feedback_question.{}.submit", self.name()))
    }
}

fn path_of(id: i32) -> String {
    format!("{PATH}/{id}")
}

fn title_of(id: i32) -> Localized {
    t("feedback.title").with("n", id)
}

pub async fn index(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let Some(reader) = user.reader() else {
        return no_access(&user, PERMISSION).await;
    };
    let code = query
        .get("code")
        .and_then(|typed| feedback::read_reference(typed));
    // A whole code names one entry, so the other filters could only hide it.
    let filters: &[_] = match code {
        Some(_) => &["code"],
        None => &["kind", "app", "status", "published", "code"],
    };
    let mut state = ListState::<By>::read(PATH, &query, filters);
    let known = |name, all: &[&str]| match state.filter(name) {
        chosen if all.contains(&chosen) => chosen.to_owned(),
        _ => String::new(),
    };
    let filter = Filter {
        kind: known("kind", &KINDS),
        app: known("app", &APPS),
        status: known("status", &STATES),
        published: match state.filter("published") {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        },
        // What cannot be a code stays as it was typed: no entry has that.
        reference: code.unwrap_or_else(|| state.filter("code").into()),
    };
    let load = async {
        let total = feedback::count(&app.pool, &filter, &reader).await?;
        let total = i32::try_from(total).unwrap_or(i32::MAX);
        let rows = feedback::list(&app.pool, &filter, state.slice(total), &reader).await?;
        Ok((total, rows))
    };
    let Some((total, rows)) = answer(load).await else {
        return failed("unavailable").await;
    };
    let deleted = query.get("done").is_some_and(|done| done == "delete");
    let of = Page {
        status: StatusCode::OK,
        title: t("title.feedback"),
        section: PATH,
        user: Some(&user),
    };
    page(of, move || index_view(&state, rows, total, deleted)).await
}

fn index_view(state: &ListState<By>, rows: Vec<Entry>, total: i32, deleted: bool) -> AnyView {
    let kinds = KINDS.map(|kind| (kind.to_owned(), t(&format!("feedback_kind.{kind}"))));
    let apps = APPS.map(|app| (app.to_owned(), t(&format!("feedback_app.{app}"))));
    let states = STATES.map(|state| (state.to_owned(), t(&format!("feedback_state.{state}"))));
    let published = ["yes", "no"].map(|yes| (yes.to_owned(), published_word(yes == "yes")));
    let filters = view! {
        {state.select("kind", t("column.kind"), kinds)}
        {state.select("app", t("column.app"), apps)}
        {state.select("status", t("column.status"), states)}
        {state.select("published", t("column.published"), published)}
        {state.input("code", t("feedback.whole_code"))}
    };
    let all = List {
        caption: t("title.feedback"),
        columns: vec![
            column(t("column.message"), |entry: &Entry| {
                view! { <a href=path_of(entry.id) lang=entry.lang.clone()>{beginning(&entry.message)}</a> }
                    .into_any()
            }),
            column(t("column.kind"), |entry: &Entry| {
                both(word("feedback_kind.", &entry.kind))
            }),
            column(t("column.app"), |entry: &Entry| {
                both(word("feedback_app.", &entry.app))
            }),
            column(t("column.rating"), |entry: &Entry| {
                or_none(entry.rating.map(|rating| rating.to_string().into_any()))
            }),
            column(t("column.status"), |entry: &Entry| {
                status_chip(&entry.status)
            }),
            column(t("column.published"), published_chip),
            state.column(t("column.sent"), By::Sent, |entry: &Entry| {
                when(entry.sent_at)
            }),
        ],
        rows,
        total,
        filters: Some(filters.into_any()),
        empty: t("feedback.none"),
        first: None,
    };
    let head = Header {
        title: t("title.feedback"),
        lead: Some(tr("feedback.intro")),
        ..Default::default()
    };
    view! {
        {deleted.then(|| toast(t("feedback.done.deleted")))}
        {header(head)}
        {list(state, all)}
    }
    .into_any()
}

/// The first words of a message, for a link.
fn beginning(message: &str) -> String {
    let words: Vec<_> = message.split_whitespace().collect();
    let mut line = words.join(" ");
    if let Some((end, _)) = line.char_indices().nth(80) {
        line.truncate(end);
        line.push('…');
    }
    line
}

fn or_none(value: Option<AnyView>) -> AnyView {
    let none = || view! { <span class="muted">{tr("diff.none")}</span> }.into_any();
    value.unwrap_or_else(none)
}

fn status_chip(status: &str) -> AnyView {
    let (tone, shape) = match status {
        "new" => ("info", Icon::Info),
        "read" => ("neutral", Icon::Eye),
        "planned" => ("neutral", Icon::Calendar),
        "done" => ("ok", Icon::Ok),
        _ => ("neutral", Icon::Close),
    };
    chip(tone, shape, word("feedback_state.", status))
}

fn published_word(published: bool) -> Localized {
    match published {
        true => t("feedback.published"),
        false => t("feedback.not_published"),
    }
}

fn published_chip(entry: &Entry) -> AnyView {
    let (tone, shape) = match entry.published_at {
        Some(_) => ("ok", Icon::Eye),
        None => ("neutral", Icon::EyeOff),
    };
    chip(tone, shape, published_word(entry.published_at.is_some()))
}

/// The entry, or the page that answers instead.
async fn load(app: &App, id: i32, reader: &Reader) -> Result<Entry, Response> {
    match answer(feedback::entry(&app.pool, id, reader)).await {
        Some(Some(entry)) => Ok(entry),
        Some(None) => Err(failed("not_found").await),
        None => Err(failed("unavailable").await),
    }
}

pub async fn show(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    Query(query): Query<HashMap<String, String>>,
    path: Result<Path<i32>, PathRejection>,
) -> Response {
    let Ok(Path(id)) = path else {
        return failed("not_found").await;
    };
    let Some(reader) = user.reader() else {
        return no_access(&user, PERMISSION).await;
    };
    let entry = match load(&app, id, &reader).await {
        Ok(entry) => entry,
        Err(answer) => return answer,
    };
    let is_published = entry.published_at.is_some();
    // An address can be old, so it says nothing that is not so any more.
    let done = match query.get("done").map_or("", String::as_str) {
        "saved" => Some(t("feedback.done.saved")),
        "publish" if is_published => Some(t("feedback.done.published")),
        "take-back" if !is_published => Some(t("feedback.done.taken_back")),
        _ => None,
    };
    entry_page(&user, entry, StatusCode::OK, done, None).await
}

/// What the form starts with: what is stored, or what was typed and could not be saved.
struct Form {
    seen: String,
    status: String,
    note: String,
}

async fn entry_page(
    user: &User,
    entry: Entry,
    status: StatusCode,
    done: Option<Localized>,
    typed: Option<Form>,
) -> Response {
    let of = Page {
        status,
        title: title_of(entry.id),
        section: PATH,
        user: Some(user),
    };
    let may_moderate = user.can(MODERATE);
    page(of, move || entry_view(&entry, may_moderate, done, typed)).await
}

fn entry_view(
    entry: &Entry,
    may_moderate: bool,
    done: Option<Localized>,
    typed: Option<Form>,
) -> AnyView {
    let link = |kind, action: Action| asking_link(kind, action.address(entry.id), action.submit());
    let actions = may_moderate.then(|| {
        let public = match (entry.published_at, entry.public_ok) {
            (Some(_), _) => Some(link(Kind::Secondary, Action::TakeBack)),
            (None, true) => Some(link(Kind::Secondary, Action::Publish)),
            (None, false) => None,
        };
        view! { {public} {link(Kind::Danger, Action::Delete)} }.into_any()
    });
    let no_consent = (!entry.public_ok).then(|| {
        let why = view! { <p>{tr("feedback.no_consent.body")}</p> };
        notice("info", t("feedback.no_consent.title"), why)
    });
    // What was typed and is not too long was refused because somebody else saved in the meantime.
    let changed = typed
        .as_ref()
        .is_some_and(|form| length(&form.note) <= TEXT_LIMIT);
    let changed = changed.then(|| {
        let note = (!entry.note.is_empty()).then(|| entry.note.clone().into_any());
        let stored =
            view! { <p>{tr("feedback.changed.body")}</p> <p class="as-typed">{or_none(note)}</p> };
        notice("crit", t("feedback.changed.title"), stored)
    });
    let form = typed.unwrap_or_else(|| Form {
        seen: entry.seen.clone(),
        status: entry.status.clone(),
        note: entry.note.clone(),
    });
    let head = Header {
        above: vec![(PATH.into(), t("title.feedback"))],
        title: title_of(entry.id),
        badge: Some(view! { {status_chip(&entry.status)} {published_chip(entry)} }.into_any()),
        actions,
        ..Default::default()
    };
    view! {
        {done.map(toast)}
        {header(head)}
        {changed}
        {no_consent}
        {sent_view(entry)}
        {place_view(entry)}
        {answer_form(entry.id, form)}
    }
    .into_any()
}

fn sent_view(entry: &Entry) -> AnyView {
    let message = view! { <p class="as-typed" lang=entry.lang.clone()>{entry.message.clone()}</p> };
    let rating = entry
        .rating
        .map(|rating| both(t("feedback.rating").with("n", i32::from(rating))));
    let email = match entry.email.clone() {
        // No link: an address can bring a subject and a text of its own into the mail.
        Some(email) => Some(email.into_any()),
        None => entry.has_email.then(|| tr("feedback.has_email")),
    };
    facts(vec![
        (t("column.message"), message.into_any()),
        (t("column.kind"), both(word("feedback_kind.", &entry.kind))),
        (t("column.app"), both(word("feedback_app.", &entry.app))),
        (t("column.rating"), or_none(rating)),
        (
            t("column.name"),
            or_none(entry.name.clone().map(|name| name.into_any())),
        ),
        (t("column.email"), or_none(email)),
        (t("column.sent"), when(entry.sent_at)),
        (t("column.published"), or_none(entry.published_at.map(when))),
        (
            t("column.code"),
            view! { <code>{entry.reference.clone()}</code> }.into_any(),
        ),
    ])
}

/// What the 3D view showed, when the entry comes from there.
fn place_view(entry: &Entry) -> Option<AnyView> {
    let view = &entry.view;
    let mut rows = Vec::new();
    if let Some(floor) = &view.floor {
        let floor = both(word("feedback_floor.", floor));
        rows.push((t("feedback.floor"), floor));
    }
    let time = view.sim_time.map(OffsetDateTime::from_unix_timestamp);
    if let Some(Ok(time)) = time {
        rows.push((t("feedback.sim_time"), when(time)));
    }
    if let Some(camera) = &view.camera {
        rows.push((t("feedback.camera"), both(camera_words(camera))));
    }
    if let Some(version) = &view.version {
        let version = view! { <code>{version.clone()}</code> };
        rows.push((t("feedback.version"), version.into_any()));
    }
    let head = || section_head(t("feedback.view"), None, None);
    (!rows.is_empty()).then(|| view! { {head()} {facts(rows)} }.into_any())
}

/// "Di 12.5, 3, -40, menghadap 0, 1.7, -38"
fn camera_words(camera: &str) -> Localized {
    let numbers: Vec<_> = camera.split(',').collect();
    let (at, towards) = numbers.split_at(numbers.len().min(3));
    t("feedback.camera_at")
        .with("at", same(at.join(", ")))
        .with("towards", same(towards.join(", ")))
}

fn answer_form(id: i32, form: Form) -> AnyView {
    let states = STATES.map(|state| (state.to_owned(), t(&format!("feedback_state.{state}"))));
    let status = view! {
        <Select
            id="status".into()
            name="status".into()
            value=form.status
            options=states.to_vec()
            wrong=false
            described_by=described_by("status", true, &[])
        />
    };
    let too_long = length(&form.note) > TEXT_LIMIT;
    let errors = too_long.then(|| t("rule.too_long").with("max", TEXT_LIMIT));
    let errors: Vec<_> = errors.into_iter().collect();
    let note = view! {
        <textarea
            class="input"
            id="note"
            name="note"
            rows="4"
            aria-invalid=too_long.then_some("true")
            aria-describedby=described_by("note", true, &errors)
        >
            {in_textarea(&form.note)}
        </textarea>
    };
    let status_hint = Some(t("feedback.status_hint"));
    let note_hint = Some(t("feedback.note_hint"));
    view! {
        {section_head(t("feedback.answer"), None, None)}
        <form class="card form" method="post" action=path_of(id) novalidate>
            {hidden([("seen", form.seen)])}
            {ui::field("status".into(), t("column.status"), status_hint, &[], status.into_any())}
            {ui::field("note".into(), t("column.note"), note_hint, &errors, note.into_any())}
            <div class="actions">{button(Kind::Primary, None, t("feedback.save"))}</div>
        </form>
    }
    .into_any()
}

pub async fn save(
    State(app): State<App>,
    headers: HeaderMap,
    path: Result<Path<i32>, PathRejection>,
    sent: Sent,
) -> Response {
    let Ok(Path(id)) = path else {
        return failed("not_found").await;
    };
    let address = path_of(id);
    let user = match sender(&app, &headers, &address, &sent.0).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let Some(reader) = user.reader() else {
        return forbidden(&user).await;
    };
    let status = sent.one("status");
    if !STATES.contains(&status.as_str()) {
        return failed("bad_form").await;
    }
    // PostgreSQL refuses a text with a NUL.
    let note = sent.one("note").replace("\r\n", "\n");
    let note = note.replace(|c: char| c.is_control() && c != '\n', " ");
    let note = note.trim().to_owned();
    let seen = sent.one("seen");
    if length(&note) > TEXT_LIMIT {
        return match load(&app, id, &reader).await {
            Ok(entry) => {
                let typed = Some(Form { seen, status, note });
                entry_page(&user, entry, StatusCode::BAD_REQUEST, None, typed).await
            }
            Err(answer) => answer,
        };
    }
    match answer(feedback::save(
        &app.pool, id, &seen, &status, &note, &reader,
    ))
    .await
    {
        Some(true) => {
            tracing::info!(id, status, login = reader.login(), "feedback answered");
            Redirect::to(&format!("{address}?done=saved")).into_response()
        }
        Some(false) => match load(&app, id, &reader).await {
            Ok(entry) => {
                // The page shows what is stored now, so the next try may replace it.
                let seen = entry.seen.clone();
                let typed = Some(Form { seen, status, note });
                entry_page(&user, entry, StatusCode::CONFLICT, None, typed).await
            }
            Err(answer) => answer,
        },
        None => send_again("unavailable", Some(&user), address, sent.0).await,
    }
}

pub async fn confirm(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    path: Result<Path<(i32, Action)>, PathRejection>,
) -> Response {
    let Ok(Path((id, action))) = path else {
        return failed("not_found").await;
    };
    let Some(reader) = user.reader() else {
        return no_access(&user, PERMISSION).await;
    };
    if !user.can(MODERATE) {
        return no_access(&user, MODERATE).await;
    }
    let entry = match load(&app, id, &reader).await {
        Ok(entry) => entry,
        Err(answer) => return answer,
    };
    if action == Action::Publish && !entry.public_ok {
        // The entry says why it cannot be published.
        return entry_page(&user, entry, StatusCode::CONFLICT, None, None).await;
    }
    let name = action.name();
    let question = Question {
        title: t(&format!("feedback_question.{name}.title")).with("n", id),
        body: t(&format!("feedback_question.{name}.body")),
        submit: action.submit(),
        above: vec![
            (PATH.into(), t("title.feedback")),
            (path_of(id), title_of(id)),
        ],
        action: action.address(id),
        reason: None,
        may_try: true,
        danger: action == Action::Delete,
    };
    let of = Page {
        status: StatusCode::OK,
        title: question.title.clone(),
        section: PATH,
        user: Some(&user),
    };
    page(of, move || question_view(question)).await
}

pub async fn act(
    State(app): State<App>,
    headers: HeaderMap,
    path: Result<Path<(i32, Action)>, PathRejection>,
    sent: Sent,
) -> Response {
    let Ok(Path((id, action))) = path else {
        return failed("not_found").await;
    };
    let address = action.address(id);
    let user = match sender(&app, &headers, &address, &sent.0).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let Some(reader) = user.reader() else {
        return forbidden(&user).await;
    };
    let moderator = match app.auth.moderator(&user).await {
        Ok(moderator) => moderator,
        Err(reason) => return refused(reason, &user, &address, Vec::new()).await,
    };
    let act = async {
        match action {
            Action::Publish => feedback::publish(&app.pool, id, &moderator).await,
            Action::TakeBack => feedback::take_back(&app.pool, id, &moderator).await,
            Action::Delete => feedback::delete(&app.pool, id, &moderator).await,
        }
    };
    let name = action.name();
    match answer(act).await {
        Some(true) => {
            let login = moderator.login();
            tracing::info!(id, action = name, login, "feedback moderated");
            let back = match action {
                Action::Delete => PATH.to_owned(),
                Action::Publish | Action::TakeBack => path_of(id),
            };
            Redirect::to(&format!("{back}?done={name}")).into_response()
        }
        // It is gone, or its sender did not agree, and then the entry says so.
        Some(false) => match load(&app, id, &reader).await {
            Ok(entry) => entry_page(&user, entry, StatusCode::CONFLICT, None, None).await,
            Err(answer) => answer,
        },
        None => failed("unavailable").await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_has_the_first_words_of_a_message() {
        assert_eq!(beginning(" a\n\nb\tc "), "a b c");
        let long = "😀".repeat(81);
        assert_eq!(beginning(&long), "😀".repeat(80) + "…");
        assert_eq!(beginning(&long[4..]), "😀".repeat(80));
    }

    #[test]
    fn a_camera_has_a_place_and_a_direction() {
        let words = camera_words("12.5,3,-40,0,1.7,-38").en;
        assert!(words.contains("12.5, 3, -40") && words.contains("0, 1.7, -38"));
        // Whatever the table has, the page shows.
        camera_words("1");
    }
}
