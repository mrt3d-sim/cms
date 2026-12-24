//! The navigation: a rail at the left, and a bar at the bottom of a phone.

use axum::{
    extract::RawQuery,
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
};
use leptos::prelude::*;

use super::{
    Page, audit, feedback, invitations, page,
    page::no_access,
    roles,
    ui::{Header, header},
    users,
};
use crate::{
    auth::{SignedIn, User},
    i18n::{t, tr},
    icons::{Icon, icon},
};

struct Entry {
    path: &'static str,
    /// `nav.<key>` is the short name and `title.<key>` the one of its page.
    key: &'static str,
    icon: Icon,
    permission: &'static str,
}

const CONTENT: &[Entry] = &[
    Entry {
        path: "/admin/content",
        key: "content",
        icon: Icon::Text,
        permission: "content.view",
    },
    Entry {
        path: "/admin/station-facts",
        key: "facts",
        icon: Icon::Pin,
        permission: "station_facts.view",
    },
    Entry {
        path: "/admin/releases",
        key: "releases",
        icon: Icon::Package,
        permission: "releases.view",
    },
    Entry {
        path: "/admin/revisions",
        key: "revisions",
        icon: Icon::History,
        permission: "revisions.view",
    },
    Entry {
        path: feedback::PATH,
        key: "feedback",
        icon: Icon::Message,
        permission: feedback::PERMISSION,
    },
];

/// Accounts and rights. A phone has no room for them, so there one item opens a page that lists these.
const ACCESS: &[Entry] = &[
    Entry {
        path: users::PATH,
        key: "users",
        icon: Icon::Users,
        permission: "users.view",
    },
    Entry {
        path: roles::PATH,
        key: "roles",
        icon: Icon::Shield,
        permission: "roles.view",
    },
    Entry {
        path: invitations::PATH,
        key: "invitations",
        icon: Icon::Mail,
        permission: "invitations.view",
    },
    Entry {
        path: audit::PATH,
        key: "audit",
        icon: Icon::Log,
        permission: "audit.view",
    },
];

const ACCESS_PAGE: Entry = Entry {
    path: "/admin/access",
    key: "access",
    icon: Icon::Key,
    permission: "",
};

fn visible(entries: &'static [Entry], user: &User) -> Vec<&'static Entry> {
    let visible = entries.iter().filter(|entry| user.can(entry.permission));
    visible.collect()
}

pub fn rail(user: &User, section: &str) -> Option<AnyView> {
    let (content, access) = (visible(CONTENT, user), visible(ACCESS, user));
    (content.len() + access.len() > 0).then(|| view(&content, &access, section))
}

fn view(content: &[&Entry], access: &[&Entry], section: &str) -> AnyView {
    let item = |entry: &Entry, current: bool, shown: Option<&'static str>| {
        view! {
            <a class="rail-item" href=entry.path aria-current=current.then_some("page") data-shown=shown>
                {icon(entry.icon, 20, "")}
                <span class="rail-label" aria-hidden="true">{tr(&format!("nav.{}", entry.key))}</span>
                <span class="sr-only">{tr(&format!("title.{}", entry.key))}</span>
            </a>
        }
    };
    let items = |entries: &[&Entry], shown| {
        let item = |entry: &&Entry| item(entry, entry.path == section, shown);
        entries.iter().map(item).collect_view()
    };
    let in_access = access.iter().any(|entry| entry.path == section);
    let more = (!access.is_empty()).then(|| {
        view! {
            {(!content.is_empty()).then(|| view! { <hr class="rail-rule" /> })}
            {items(access, Some("wide"))}
            {item(&ACCESS_PAGE, in_access || section == ACCESS_PAGE.path, Some("phone"))}
        }
    });
    view! {
        <nav class="rail" aria-labelledby="nav-name">
            <span class="sr-only" id="nav-name">{tr("nav.name")}</span>
            {items(content, None)}
            {more}
        </nav>
    }
    .into_any()
}

/// `/admin` is the first page that this person may see. The query goes along: other apps hand over the language and the
/// theme in it.
pub async fn home(SignedIn(user): SignedIn, RawQuery(query): RawQuery) -> Response {
    let mut entries = CONTENT.iter().chain(ACCESS);
    match entries.find(|entry| user.can(entry.permission)) {
        Some(entry) => Redirect::to(&with_query(entry.path, query)).into_response(),
        None => no_access(&user, CONTENT[0].permission).await,
    }
}

pub fn with_query(path: &str, query: Option<String>) -> String {
    match query {
        Some(query) => format!("{path}?{query}"),
        None => path.into(),
    }
}

/// What the item "Akses" of a phone opens.
pub async fn access(SignedIn(user): SignedIn) -> Response {
    let entries = visible(ACCESS, &user);
    if entries.is_empty() {
        return no_access(&user, "users.view").await;
    }
    let of = Page {
        status: StatusCode::OK,
        title: t("title.access"),
        section: ACCESS_PAGE.path,
        user: Some(&user),
    };
    page(of, move || access_view(&entries)).await
}

fn access_view(entries: &[&Entry]) -> AnyView {
    let row = |entry: &&Entry| {
        view! {
            <li>
                <a href=entry.path>
                    {icon(entry.icon, 20, "")}
                    <span>{tr(&format!("title.{}", entry.key))}</span>
                    {icon(Icon::Chevron, 16, "")}
                </a>
            </li>
        }
    };
    view! {
        {header(Header { title: t("title.access"), ..Default::default() })}
        <ul class="links card">{entries.iter().map(row).collect_view()}</ul>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_reaches_the_second_group_over_one_item() {
        let content: Vec<_> = CONTENT.iter().collect();
        let users = &ACCESS[0];
        let html = view(&content, &[users], users.path).to_html();
        assert_eq!(html.matches("rail-item").count(), 7);
        assert_eq!(html.matches(r#"data-shown="wide""#).count(), 1);
        assert_eq!(html.matches(r#"data-shown="phone""#).count(), 1);
        assert!(html.contains("rail-rule"));
        // Itself on a wide screen, the item for the group on a phone.
        assert_eq!(html.matches(r#"aria-current="page""#).count(), 2);
        assert!(access_view(&[users]).to_html().contains("/admin/users"));

        let html = view(&content[..2], &[], "/admin/station-facts").to_html();
        assert_eq!(html.matches("rail-item").count(), 2);
        assert_eq!(html.matches(r#"aria-current="page""#).count(), 1);
        assert!(!html.contains("/admin/access") && !html.contains("rail-rule"));
    }
}
