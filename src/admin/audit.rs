//! The audit log of `auth`: who did what to accounts, roles, invitations and sessions. Only reading.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State, rejection::PathRejection},
    http::{StatusCode, Uri},
    response::Response,
};
use leptos::prelude::*;
use prost_types::Timestamp;
use serde_json::{Map, Value};
use time::Date;

use super::{
    Page,
    accounts::{facts, listed, permission_name, unanswered, when_or},
    failed, invitations, page,
    page::no_access,
    revisions::start,
    roles,
    table::{List, ListState, Sort, column, list, table},
    ui::{Header, empty, header},
    users,
};
use crate::{
    App,
    auth::{
        COMMAND_LINE, Reason, SignedIn, User,
        proto::{AuditEvent, GetAuditEventRequest, ListAuditEventsRequest},
    },
    content::Localized,
    i18n::{author, join, same, t, tr, word},
    islands::both,
    validate::date,
};

pub const PATH: &str = "/admin/audit";
const VIEW: &str = "audit.view";

/// The first words of the actions.
const KINDS: [&str; 6] = [
    "user",
    "role",
    "invitation",
    "session",
    "setup_link",
    "token",
];

#[derive(Clone, Copy, PartialEq)]
enum AuditSort {
    At,
}

impl Sort for AuditSort {
    const ALL: &'static [(&'static str, Self)] = &[("at", Self::At)];
    const DEFAULT: (Self, bool) = (Self::At, true);
}

pub async fn index(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !user.can(VIEW) {
        return no_access(&user, VIEW).await;
    }
    let mut state = ListState::<AuditSort>::read(PATH, &query, &["kind", "actor", "from", "to"]);
    let day = |day: Date| Timestamp {
        seconds: start(day).unix_timestamp(),
        nanos: 0,
    };
    let filter = ListAuditEventsRequest {
        action_prefix: match state.filter("kind") {
            kind if KINDS.contains(&kind) => format!("{kind}."),
            _ => String::new(),
        },
        actor_login: state.filter("actor").to_lowercase(),
        since: date(state.filter("from")).map(day),
        until: date(state.filter("to")).and_then(Date::next_day).map(day),
        ..Default::default()
    };
    let rows = listed(&mut state, |slice, page| {
        let request = ListAuditEventsRequest {
            page: Some(page),
            ascending: !slice.descending,
            ..filter.clone()
        };
        let asked = app.auth.list_audit_events(&user, request);
        async {
            let answer = asked.await?;
            Ok((answer.events, answer.page))
        }
    });
    let (rows, total) = match rows.await {
        Ok(found) => found,
        Err(reason) => return unanswered(reason, &user, PATH, VIEW, &uri).await,
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("title.audit"),
        section: PATH,
        user: Some(&user),
    };
    page(of, move || index_view(&state, rows, total)).await
}

/// Who did it. `auth` names nobody when nobody was signed in, and neither for the command line.
fn actor(event: &AuditEvent) -> Localized {
    match (event.actor_login.as_str(), event.action.as_str()) {
        ("", "session.throttled" | "session.reused" | "setup_link.created") => t("audit.nobody"),
        ("", _) => author(COMMAND_LINE),
        (login, _) => same(login),
    }
}

/// "Akun didi"
fn target(event: &AuditEvent) -> AnyView {
    if event.target_type.is_empty() {
        return view! { <span class="muted">{tr("diff.none")}</span> }.into_any();
    }
    let name = match event.target_label.as_str() {
        "" => view! { <code>{event.target_id.clone()}</code> }.into_any(),
        label => label.to_owned().into_any(),
    };
    view! { <span class="who">{both(word("target.", &event.target_type))} " " {name}</span> }
        .into_any()
}

fn index_view(state: &ListState<AuditSort>, rows: Vec<AuditEvent>, total: i32) -> AnyView {
    let kinds = KINDS.map(|kind| (kind.to_owned(), t(&format!("audit_kind.{kind}"))));
    let filters = view! {
        {state.select("kind", t("audit.kind"), kinds)}
        {state.input("actor", t("audit.actor"), "search")}
        {state.input("from", t("revisions.from"), "date")}
        {state.input("to", t("revisions.to"), "date")}
    };
    let at = |event: &AuditEvent| {
        let at = when_or(event.at, t("diff.none"));
        view! { <a href=format!("{PATH}/{}", event.id)>{at}</a> }.into_any()
    };
    let all = List {
        caption: t("title.audit"),
        columns: vec![
            state.column(t("column.at"), AuditSort::At, at),
            column(t("column.actor"), |event: &AuditEvent| {
                view! { <span class="who">{both(actor(event))}</span> }.into_any()
            }),
            column(t("column.action"), |event: &AuditEvent| {
                both(word("audit.", &event.action))
            }),
            column(t("column.target"), target),
            column(t("column.request"), |event: &AuditEvent| {
                view! { <code>{event.request_id.clone()}</code> }.into_any()
            }),
        ],
        rows,
        total,
        filters: Some(filters.into_any()),
        empty: t("audit.none"),
        first: None,
    };
    let head = Header {
        title: t("title.audit"),
        lead: Some(tr("audit.intro")),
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
    uri: Uri,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Ok(Path(id)) = path else {
        return failed("not_found").await;
    };
    if !user.can(VIEW) {
        return no_access(&user, VIEW).await;
    }
    let found = app.auth.get_audit_event(&user, GetAuditEventRequest { id });
    let event = match found.await.and_then(|a| a.event.ok_or(Reason::NotFound)) {
        Ok(event) => event,
        Err(reason) => return unanswered(reason, &user, PATH, VIEW, &uri).await,
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("audit.title").with("n", same(event.id)),
        section: PATH,
        user: Some(&user),
    };
    let reader = user.clone();
    page(of, move || show_view(&event, &reader)).await
}

/// The page of what the event is about, for who may see it.
fn page_of(event: &AuditEvent, user: &User) -> Option<String> {
    let (path, permission) = match event.target_type.as_str() {
        "user" => (users::PATH, "users.view"),
        "role" if event.action != "role.deleted" => (roles::PATH, roles::VIEW),
        "invitation" => (invitations::PATH, "invitations.view"),
        _ => return None,
    };
    user.can(permission)
        .then(|| format!("{path}/{}", event.target_id))
}

fn show_view(event: &AuditEvent, user: &User) -> AnyView {
    let about = match page_of(event, user) {
        Some(href) => view! { <a href=href>{target(event)}</a> }.into_any(),
        None => target(event),
    };
    let rows = vec![
        (t("column.at"), when_or(event.at, t("diff.none"))),
        (t("column.actor"), both(actor(event))),
        (t("column.action"), {
            let name = both(word("audit.", &event.action));
            view! { {name} " " <code>{event.action.clone()}</code> }.into_any()
        }),
        (t("column.target"), about),
        (
            t("column.request"),
            view! { <code>{event.request_id.clone()}</code> }.into_any(),
        ),
    ];
    let head = Header {
        above: vec![(PATH.into(), t("title.audit"))],
        title: t("audit.title").with("n", same(event.id)),
        ..Default::default()
    };
    view! {
        {header(head)}
        {facts(rows)}
        <h2>{tr("audit.detail")}</h2>
        {detail_view(&event.detail_json)}
    }
    .into_any()
}

/// Every version of `auth` can add something, so a name without a word shows as it is.
fn detail_view(json: &str) -> AnyView {
    let detail: Map<String, Value> = match serde_json::from_str(json) {
        Ok(detail) => detail,
        Err(_) => return view! { <p class="card"><code>{json.to_owned()}</code></p> }.into_any(),
    };
    if detail.is_empty() {
        return empty(t("audit.no_detail"), None);
    }
    let rows: Vec<_> = detail.into_iter().collect();
    let columns = [
        column(t("column.detail"), |(name, _): &(String, Value)| {
            both(word("detail.", name))
        }),
        column(t("column.value"), |(name, value): &(String, Value)| {
            both(value_of(name, value))
        }),
    ];
    table("detail", t("audit.detail"), &columns, &rows)
}

fn value_of(name: &str, value: &Value) -> Localized {
    match (name, value) {
        (_, Value::Array(all)) if all.is_empty() => t("diff.none"),
        (_, Value::Array(all)) => {
            let all: Vec<_> = all.iter().map(|value| value_of(name, value)).collect();
            join(&all, "; ")
        }
        ("method", Value::String(method)) => word("method.", method),
        ("changed", Value::String(field)) => word("changed.", field),
        ("permissions" | "added" | "removed", Value::String(code)) => permission_name(code),
        (_, Value::String(text)) => same(text),
        (_, Value::Bool(true)) => t("audit.yes"),
        (_, value) => same(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_have_words_and_unknown_ones_show_as_they_are() {
        let html = |json| detail_view(json).to_html();
        let shown =
            html(r#"{"added":["releases.publish","editor"],"odd":{"a":1},"changed":["email"]}"#);
        assert!(shown.contains("Releases, Publish; editor"), "{shown}");
        assert!(
            shown.contains("odd") && shown.contains(r#"{"a":1}"#),
            "{shown}"
        );
        assert!(shown.contains("Email"), "{shown}");
        assert!(html("{}").contains("empty"));
        assert!(html("<b>").contains("&lt;b>") || html("<b>").contains("&lt;b&gt;"));
    }

    #[test]
    fn nobody_and_the_command_line_have_a_word() {
        let of = |login: &str, action: &str| {
            let event = AuditEvent {
                actor_login: login.into(),
                action: action.into(),
                ..Default::default()
            };
            actor(&event).en
        };
        assert_eq!(of("didi", "user.disabled"), "didi");
        assert_eq!(of("", "token.minted"), "command line");
        assert_eq!(of("", "session.throttled"), "not signed in");
    }
}
