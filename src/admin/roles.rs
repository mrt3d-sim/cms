//! Roles: the list, one role with who holds it, and changing it. Its permissions go the way of the matrix.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
};
use leptos::prelude::*;
use tokio::try_join;

use super::{
    Page,
    accounts::{
        Field, Question, Sent, acting, all_permissions, facts, field, holds_all, listed,
        permission_boxes, permissions_view, question_view, refusal, refused, status_of, unanswered,
    },
    matrix, page,
    page::{no_access, send_again},
    table::{List, ListState, Sort, column, list, menu_column, table},
    ui::{Header, Item, Kind, button, chip, empty, header, link_button, more_menu, toast},
    users,
};
use crate::{
    App,
    auth::{
        Reason, SignedIn, User,
        proto::{
            self, CreateRoleRequest, DeleteRoleRequest, GetRoleRequest, ListRolesRequest,
            ListUsersRequest, Permission, Role, RoleSort, UpdateRoleRequest,
        },
    },
    content::Localized,
    i18n::{number, same, t, tr},
    icons::Icon,
    islands::both,
};

pub const PATH: &str = "/admin/roles";
pub const VIEW: &str = "roles.view";
pub const UPDATE: &str = "roles.update";
const CREATE: &str = "/admin/roles/new";

impl Sort for RoleSort {
    const ALL: &'static [(&'static str, Self)] = &[
        ("code", Self::Code),
        ("name", Self::Name),
        ("accounts", Self::MemberCount),
    ];
    const DEFAULT: (Self, bool) = (Self::Unspecified, false);
}

fn path_of(code: &str) -> String {
    format!("{PATH}/{code}")
}

/// The pages above the one about this role, and the role itself.
fn above(role: &Role) -> Vec<(String, Localized)> {
    vec![index_crumb(), (path_of(&role.code), same(&role.code))]
}

pub fn index_crumb() -> (String, Localized) {
    (PATH.into(), t("title.roles"))
}

fn delete_item(role: &Role) -> Item {
    Item {
        href: format!("{}/delete", path_of(&role.code)),
        shape: Icon::Remove,
        label: t("action_name.delete"),
        asks: true,
        danger: true,
    }
}

/// The list and the matrix are two views of the same roles.
pub fn tabs(current: &str) -> AnyView {
    let tab = |href: &'static str, name: AnyView| {
        let current = (href == current).then_some("page");
        view! { <a href=href aria-current=current>{name}</a> }
    };
    view! {
        <nav class="against" aria-labelledby="tabs-name">
            <span class="sr-only" id="tabs-name">{tr("title.roles")}</span>
            {tab(PATH, tr("roles.tab.list"))}
            {tab(matrix::PATH, tr("roles.tab.matrix"))}
        </nav>
    }
    .into_any()
}

pub fn locked_chip() -> AnyView {
    chip("neutral", Icon::Lock, t("roles.locked"))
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
    let mut state = ListState::<RoleSort>::read(PATH, &query, &["q"]);
    let text = state.filter("q").to_owned();
    let rows = listed(&mut state, |slice, page| {
        let request = ListRolesRequest {
            page: Some(page),
            sort: slice.sort.into(),
            descending: slice.descending,
            query: text.clone(),
        };
        let asked = app.auth.list_roles(&user, request);
        async {
            let answer = asked.await?;
            Ok((answer.roles, answer.page))
        }
    });
    let (rows, total) = match rows.await {
        Ok(found) => found,
        Err(reason) => return unanswered(reason, &user, PATH, VIEW, &uri).await,
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("title.roles"),
        section: PATH,
        user: Some(&user),
    };
    let may = May {
        create: user.can("roles.create"),
        update: user.can(UPDATE),
        delete: user.can("roles.delete"),
    };
    let deleted = query.get("done").is_some_and(|done| done == "delete");
    page(of, move || index_view(&state, rows, total, &may, deleted)).await
}

struct May {
    create: bool,
    update: bool,
    delete: bool,
}

fn index_view(
    state: &ListState<RoleSort>,
    rows: Vec<Role>,
    total: i32,
    may: &May,
    deleted: bool,
) -> AnyView {
    let code = |role: &Role| {
        view! {
            <span class="chips">
                <a href=path_of(&role.code)>{role.code.clone()}</a>
                {role.locked.then(locked_chip)}
            </span>
        }
        .into_any()
    };
    let permissions = |role: &Role| role.permission_codes.len().into_any();
    let all = List {
        caption: t("title.roles"),
        columns: vec![
            state.column(t("column.code"), RoleSort::Code, code),
            state.column(t("column.name"), RoleSort::Name, |role: &Role| {
                view! { <span class="who">{role.name.clone()}</span> }.into_any()
            }),
            state
                .column(
                    t("column.accounts"),
                    RoleSort::MemberCount,
                    |role: &Role| both(number(role.member_count)),
                )
                .numeric(),
            column(t("column.permissions"), permissions).numeric(),
            menu_column(
                |role: &Role| same(&role.code),
                |role| {
                    let edit = (may.update && !role.locked).then(|| Item {
                        href: format!("{}/edit", path_of(&role.code)),
                        shape: Icon::Edit,
                        label: t("form.edit"),
                        asks: false,
                        danger: false,
                    });
                    let delete = (may.delete && !role.locked).then(|| delete_item(role));
                    edit.into_iter().chain(delete).collect()
                },
            ),
        ],
        rows,
        total,
        filters: Some(state.input("q", t("roles.search"), "search")),
        empty: t("roles.none"),
        first: None,
    };
    let create = || link_button(Kind::Primary, CREATE, Some(Icon::Add), t("roles.new"));
    let head = Header {
        title: t("title.roles"),
        lead: Some(tr("roles.intro")),
        actions: may.create.then(create),
        ..Default::default()
    };
    view! {
        {header(head)}
        {deleted.then(|| toast(t("roles.done.deleted")))}
        {tabs(PATH)}
        {list(state, all)}
    }
    .into_any()
}

async fn get(app: &App, user: &User, code: &str) -> Result<Role, Reason> {
    let request = GetRoleRequest {
        role_code: code.into(),
    };
    let found = app.auth.get_role(user, request).await?.role;
    found.ok_or(Reason::NotFound)
}

pub async fn show(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Path(code): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !user.can(VIEW) {
        return no_access(&user, VIEW).await;
    }
    let holders = async {
        if !user.can("users.view") {
            return Ok(None);
        }
        let request = ListUsersRequest {
            role_code: code.clone(),
            ..Default::default()
        };
        match app.auth.list_users(&user, request).await {
            Ok(answer) => Ok(Some((
                answer.users,
                answer.page.map_or(0, |page| page.total),
            ))),
            // Then there is no such role either.
            Err(Reason::UnknownRole) => Err(Reason::NotFound),
            Err(reason) => Err(reason),
        }
    };
    let found = try_join!(
        get(&app, &user, &code),
        all_permissions(&app, &user),
        holders
    );
    let (role, permissions, holders) = match found {
        Ok(found) => found,
        Err(reason) => return unanswered(reason, &user, PATH, VIEW, &uri).await,
    };
    let done = match query.get("done").map_or("", String::as_str) {
        "new" => Some(t("roles.done.new")),
        "name" => Some(t("roles.done.name")),
        _ => None,
    };
    let of = Page {
        status: StatusCode::OK,
        title: same(&role.code),
        section: PATH,
        user: Some(&user),
    };
    let (may_update, may_delete) = (user.can(UPDATE), user.can("roles.delete"));
    page(of, move || {
        show_view(&role, &permissions, holders, (may_update, may_delete), done)
    })
    .await
}

fn show_view(
    role: &Role,
    permissions: &[Permission],
    holders: Option<(Vec<proto::User>, i32)>,
    (may_update, may_delete): (bool, bool),
    done: Option<Localized>,
) -> AnyView {
    let path = path_of(&role.code);
    let edit = (may_update && !role.locked).then(|| {
        let href = format!("{path}/edit");
        link_button(Kind::Primary, href, Some(Icon::Edit), t("form.edit"))
    });
    let more = (may_delete && !role.locked).then(|| {
        let name = t("list.more").with("item", role.code.as_str());
        more_menu(name, vec![delete_item(role)])
    });
    // In the order of the matrix.
    let held = permissions.iter().map(|permission| &permission.code);
    let held = held.filter(|code| role.permission_codes.contains(code));
    let held: Vec<_> = held.cloned().collect();
    let of_role = vec![
        (t("column.name"), role.name.clone().into_any()),
        (t("column.accounts"), both(number(role.member_count))),
    ];
    let holders = holders.map(|(users, total)| {
        let more = total > users.len() as i32;
        let href = format!("{}?role={}", users::PATH, role.code);
        let content = match users.is_empty() {
            true => empty(t("roles.no_holders"), None),
            false => table("holders", t("roles.holders"), &users::columns(), &users),
        };
        view! {
            <h2>{tr("roles.holders")}</h2>
            {content}
            {more.then(|| view! { <p class="more"><a href=href>{both(t("roles.all_holders").with("n", total))}</a></p> })}
        }
    });
    let head = Header {
        above: vec![index_crumb()],
        title: same(&role.code),
        badge: role.locked.then(locked_chip),
        lead: role.locked.then(|| tr("roles.locked_note")),
        actions: Some(view! { {edit} {more} }.into_any()),
        ..Default::default()
    };
    view! {
        {header(head)}
        {done.map(toast)}
        {facts(of_role)}
        <h2>{tr("column.permissions")}</h2>
        {permissions_view(&held)}
        {holders}
    }
    .into_any()
}

fn name_field(value: String, reason: Option<Reason>) -> AnyView {
    let of = Field {
        id: "name",
        label: t("column.name"),
        hint: t("roles.hint.name"),
        kind: "text",
        value,
    };
    field(of, reason)
}

pub async fn new(State(app): State<App>, SignedIn(user): SignedIn, uri: Uri) -> Response {
    for permission in ["roles.create", VIEW] {
        if !user.can(permission) {
            return no_access(&user, permission).await;
        }
    }
    match all_permissions(&app, &user).await {
        Ok(permissions) => new_page(&user, permissions, &Sent(Vec::new()), None).await,
        Err(reason) => unanswered(reason, &user, PATH, VIEW, &uri).await,
    }
}

async fn new_page(
    user: &User,
    permissions: Vec<Permission>,
    sent: &Sent,
    reason: Option<Reason>,
) -> Response {
    let of = Page {
        status: status_of(reason),
        title: t("roles.new"),
        section: PATH,
        user: Some(user),
    };
    let (actor, ticked) = (user.clone(), sent.all("permission"));
    let (code, name) = (sent.one("code"), sent.one("name"));
    page(of, move || {
        let code = Field {
            id: "code",
            label: t("column.code"),
            hint: t("roles.hint.code"),
            kind: "text",
            value: code,
        };
        view! {
            {header(Header { above: vec![index_crumb()], title: t("roles.new"), ..Default::default() })}
            {reason.map(refusal)}
            <form class="card form wide" method="post" action=CREATE novalidate>
                {field(code, reason)}
                {name_field(name, reason)}
                <h2>{tr("column.permissions")}</h2>
                {permission_boxes(&permissions, &ticked, &actor, "permission", str::to_owned)}
                <div class="actions">
                    {button(Kind::Primary, None, t("roles.new"))}
                    {link_button(Kind::Secondary, PATH, None, t("form.cancel"))}
                </div>
            </form>
        }
    })
    .await
}

pub async fn create(State(app): State<App>, headers: HeaderMap, sent: Sent) -> Response {
    let user = match acting(&app, &headers, CREATE, &sent, "roles.create").await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let request = CreateRoleRequest {
        code: sent.one("code"),
        name: sent.one("name"),
        permission_codes: sent.all("permission"),
    };
    let reason = match app.auth.create_role(&user, request).await {
        Ok(answer) => return done(answer.role, "new"),
        Err(reason) => reason,
    };
    let reason = match refused(reason, &user, CREATE, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    match all_permissions(&app, &user).await {
        Ok(permissions) => new_page(&user, permissions, &sent, Some(reason)).await,
        Err(_) => send_again("accounts", Some(&user), CREATE.into(), sent.0).await,
    }
}

/// To the page of the role. Its code is the one that `auth` gave, so it is safe in an address.
fn done(role: Option<Role>, what: &str) -> Response {
    let path = path_of(&role.unwrap_or_default().code);
    Redirect::to(&format!("{path}?done={what}")).into_response()
}

pub async fn edit(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Path(code): Path<String>,
) -> Response {
    for permission in [VIEW, UPDATE] {
        if !user.can(permission) {
            return no_access(&user, permission).await;
        }
    }
    match edit_page(&app, &user, &code, None).await {
        Ok(page) => page,
        Err(reason) => unanswered(reason, &user, PATH, VIEW, &uri).await,
    }
}

/// `sent`: the name that was refused, and why.
async fn edit_page(
    app: &App,
    user: &User,
    code: &str,
    sent: Option<(String, Reason)>,
) -> Result<Response, Reason> {
    let (role, permissions) = try_join!(get(app, user, code), all_permissions(app, user))?;
    let reason = sent.as_ref().map(|(_, reason)| *reason);
    let name = sent.map_or_else(|| role.name.clone(), |(name, _)| name);
    let title = t("roles.edit").with("code", role.code.as_str());
    let of = Page {
        status: status_of(reason),
        title: title.clone(),
        section: PATH,
        user: Some(user),
    };
    let actor = user.clone();
    let answer = page(of, move || {
        let obstacle = role.locked.then_some(Reason::RoleLocked);
        let forms = (!role.locked).then(|| edit_forms(&role, &permissions, &actor, name, reason));
        view! {
            {header(Header { above: above(&role), title, ..Default::default() })}
            {reason.or(obstacle).map(refusal)}
            {forms}
        }
    });
    Ok(answer.await)
}

fn edit_forms(
    role: &Role,
    permissions: &[Permission],
    user: &User,
    name: String,
    reason: Option<Reason>,
) -> AnyView {
    let boxes = permission_boxes(permissions, &role.permission_codes, user, "box", |code| {
        format!("{} {code}", role.code)
    });
    view! {
        <form class="card form" method="post" action=format!("{}/edit", path_of(&role.code)) novalidate>
            {name_field(name, reason)}
            <div class="actions">{button(Kind::Secondary, None, t("roles.edit.save_name"))}</div>
        </form>
        <form class="card form wide" method="post" action=matrix::PATH>
            <h2>{tr("column.permissions")}</h2>
            {matrix::was(role, user)}
            {boxes}
            <div class="actions">
                {button(Kind::Primary, None, t("matrix.review"))}
                <span class="hint">{tr("matrix.review_note")}</span>
            </div>
        </form>
    }
    .into_any()
}

pub async fn save(
    State(app): State<App>,
    headers: HeaderMap,
    Path(code): Path<String>,
    sent: Sent,
) -> Response {
    let action = format!("{}/edit", path_of(&code));
    let user = match acting(&app, &headers, &action, &sent, UPDATE).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let name = sent.one("name");
    let request = UpdateRoleRequest {
        role_code: code.clone(),
        name: name.clone(),
    };
    let reason = match app.auth.update_role(&user, request).await {
        Ok(answer) => return done(answer.role, "name"),
        Err(reason) => reason,
    };
    let reason = match refused(reason, &user, &action, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    match edit_page(&app, &user, &code, Some((name, reason))).await {
        Ok(page) => page,
        Err(_) => send_again("accounts", Some(&user), action, sent.0).await,
    }
}

pub async fn confirm(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Path(code): Path<String>,
) -> Response {
    for permission in [VIEW, "roles.delete"] {
        if !user.can(permission) {
            return no_access(&user, permission).await;
        }
    }
    match confirm_page(&app, &user, &code, None).await {
        Ok(page) => page,
        Err(reason) => unanswered(reason, &user, PATH, VIEW, &uri).await,
    }
}

async fn confirm_page(
    app: &App,
    user: &User,
    code: &str,
    reason: Option<Reason>,
) -> Result<Response, Reason> {
    let role = get(app, user, code).await?;
    let obstacle = match role.member_count {
        _ if role.locked => Some(Reason::RoleLocked),
        _ if !holds_all(user, &role.permission_codes) => Some(Reason::PermissionNotHeld),
        0 => None,
        _ => Some(Reason::RoleInUse),
    };
    let path = path_of(&role.code);
    let question = Question {
        title: t("question.role.title").with("code", role.code.as_str()),
        body: t("question.role.body"),
        submit: t("question.role.submit"),
        action: format!("{path}/delete"),
        above: above(&role),
        reason: reason.or(obstacle),
        may_try: obstacle.is_none(),
        danger: true,
    };
    let of = Page {
        status: status_of(reason),
        title: question.title.clone(),
        section: PATH,
        user: Some(user),
    };
    Ok(page(of, move || question_view(question)).await)
}

pub async fn delete(
    State(app): State<App>,
    headers: HeaderMap,
    Path(code): Path<String>,
    sent: Sent,
) -> Response {
    let action = format!("{}/delete", path_of(&code));
    let user = match acting(&app, &headers, &action, &sent, "roles.delete").await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let request = DeleteRoleRequest {
        role_code: code.clone(),
    };
    let reason = match app.auth.delete_role(&user, request).await {
        Ok(_) => return Redirect::to(&format!("{PATH}?done=delete")).into_response(),
        Err(reason) => reason,
    };
    let reason = match refused(reason, &user, &action, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    match confirm_page(&app, &user, &code, Some(reason)).await {
        Ok(page) => page,
        Err(_) => send_again("accounts", Some(&user), action, sent.0).await,
    }
}
