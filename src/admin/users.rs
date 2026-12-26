//! Accounts: the list, one account, and everything an administrator can do with it.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
};
use leptos::prelude::*;
use tokio::{join, try_join};

use super::{
    Page,
    accounts::{
        Field, Handover, Question, Sent, acting, all_roles, facts, field, handover_view, holds_all,
        listed, permissions_view, question_view, refusal, refused, role_boxes, status_of,
        unanswered, when_or,
    },
    failed, page,
    page::{forbidden, no_access, own_account, send_again},
    table::{Column, List, ListState, Sort, column, list, menu_column, table},
    ui::{Header, Item, Kind, button, chip, empty, header, link_button, more_menu, notice, toast},
};
use crate::{
    App,
    auth::{
        Reason, SignedIn, User,
        proto::{
            self, CreateSetupLinkRequest, CreateUserRequest, DeleteUserRequest, DisableUserRequest,
            EnableUserRequest, GetUserRequest, ListUserSessionsRequest, ListUsersRequest,
            RevokeUserSessionsRequest, Role, Session, SetUserRolesRequest, SetupLink, SignInMethod,
            UpdateUserRequest, UserSort, UserStatus,
        },
    },
    content::Localized,
    i18n::{same, t, tr},
    icons::Icon,
    islands::both,
};

pub const PATH: &str = "/admin/users";
const VIEW: &str = "users.view";
const UPDATE: &str = "users.update";
const ASSIGN: &str = "users.assign_roles";

impl Sort for UserSort {
    const ALL: &'static [(&'static str, Self)] = &[
        ("login", Self::Login),
        ("name", Self::DisplayName),
        ("status", Self::Status),
        ("signed_in", Self::LastSignInAt),
    ];
    const DEFAULT: (Self, bool) = (Self::Login, false);
}

const STATUSES: [(&str, UserStatus); 3] = [
    ("active", UserStatus::Active),
    ("disabled", UserStatus::Disabled),
    ("deleted", UserStatus::Deleted),
];

fn path_of(id: &str) -> String {
    format!("{PATH}/{id}")
}

/// The pages above the one about this account, and the account itself.
fn above(target: &proto::User) -> Vec<(String, Localized)> {
    let account = (path_of(&target.id), same(&target.login));
    vec![(PATH.into(), t("title.users")), account]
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
    let mut state = ListState::<UserSort>::read(PATH, &query, &["q", "status", "role"]);
    let status = STATUSES
        .iter()
        .find(|(name, _)| *name == state.filter("status"))
        .map_or(UserStatus::Unspecified, |(_, status)| *status);
    let (text, role) = (
        state.filter("q").to_owned(),
        state.filter("role").to_owned(),
    );
    let rows = listed(&mut state, |slice, page| {
        let request = ListUsersRequest {
            page: Some(page),
            sort: slice.sort.into(),
            descending: slice.descending,
            query: text.clone(),
            status: status.into(),
            role_code: role.clone(),
        };
        let asked = app.auth.list_users(&user, request);
        async {
            let answer = asked.await?;
            Ok((answer.users, answer.page))
        }
    });
    // Who may only see accounts gets no list of roles, so no filter by role either.
    let sees_roles = ["roles.view", ASSIGN, "invitations.invite"];
    let sees_roles = sees_roles.iter().any(|permission| user.can(permission));
    let roles = async {
        match sees_roles {
            true => all_roles(&app, &user).await,
            false => Ok(Vec::new()),
        }
    };
    let (rows, roles) = join!(rows, roles);
    let ((rows, total), roles) = match rows.and_then(|rows| Ok((rows, roles?))) {
        Ok(found) => found,
        Err(reason) => return unanswered(reason, &user, PATH, VIEW, &uri).await,
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("title.users"),
        section: PATH,
        user: Some(&user),
    };
    let actor = user.clone();
    page(of, move || index_view(&state, rows, total, &roles, &actor)).await
}

fn status_chip(status: UserStatus) -> AnyView {
    match status {
        UserStatus::Active => chip("ok", Icon::Ok, t("user_status.active")),
        UserStatus::Disabled => chip("warn", Icon::Minus, t("user_status.disabled")),
        _ => chip("neutral", Icon::Remove, t("user_status.deleted")),
    }
}

/// The status, and whether the person can sign in at all yet.
fn state_of(user: &proto::User) -> AnyView {
    let waits = user.status() == UserStatus::Active && !user.credentials_set && !user.google_linked;
    let waits = waits.then(|| chip("info", Icon::Key, t("user_status.not_set_up")));
    view! { <span class="chips">{status_chip(user.status())} {waits}</span> }.into_any()
}

fn text_cell(text: &str) -> AnyView {
    view! { <span class="who">{text.to_owned()}</span> }.into_any()
}

fn login_cell(user: &proto::User) -> AnyView {
    view! { <a href=path_of(&user.id) class="who">{user.login.clone()}</a> }.into_any()
}

fn name_cell(user: &proto::User) -> AnyView {
    text_cell(&user.display_name)
}

/// Of a short list without an order to choose.
pub fn columns() -> [Column<'static, proto::User>; 3] {
    [
        column(t("column.login"), login_cell),
        column(t("column.name"), name_cell),
        column(t("column.status"), state_of),
    ]
}

fn index_view(
    state: &ListState<UserSort>,
    rows: Vec<proto::User>,
    total: i32,
    roles: &[Role],
    user: &User,
) -> AnyView {
    let status = STATUSES.map(|(name, _)| (name.into(), t(&format!("user_status.{name}"))));
    let role = |role: &Role| (role.code.clone(), same(&role.code));
    let by_role =
        (!roles.is_empty()).then(|| state.select("role", t("column.role"), roles.iter().map(role)));
    let filters = view! {
        {state.input("q", t("users.search"))}
        {state.select("status", t("column.status"), status)}
        {by_role}
    };
    let all = List {
        caption: t("title.users"),
        columns: vec![
            state.column(t("column.login"), UserSort::Login, login_cell),
            state.column(t("column.name"), UserSort::DisplayName, name_cell),
            column(t("column.email"), |user: &proto::User| {
                text_cell(&user.email)
            }),
            column(t("column.roles"), |user: &proto::User| {
                text_cell(&user.role_codes.join(", "))
            }),
            state.column(t("column.status"), UserSort::Status, state_of),
            state.column(
                t("column.signed_in"),
                UserSort::LastSignInAt,
                |user: &proto::User| when_or(user.last_sign_in_at, t("users.never")),
            ),
            menu_column(
                |target: &proto::User| same(&target.login),
                |target| {
                    let edit = may_edit(target, user).then(|| Item {
                        href: format!("{}/edit", path_of(&target.id)),
                        shape: Icon::Edit,
                        label: t("form.edit"),
                        asks: false,
                        danger: false,
                    });
                    edit.into_iter().chain(actions(target, user)).collect()
                },
            ),
        ],
        rows,
        total,
        filters: Some(filters.into_any()),
        empty: t("users.none"),
        first: None,
    };
    let may_create = user.can("users.create") && user.can(ASSIGN);
    let create = || link_button(Kind::Primary, CREATE, Some(Icon::Add), t("users.new"));
    let head = Header {
        title: t("title.users"),
        lead: Some(tr("users.intro")),
        actions: may_create.then(create),
        ..Default::default()
    };
    view! {
        {header(head)}
        {list(state, all)}
    }
    .into_any()
}

async fn get(app: &App, user: &User, id: &str) -> Result<proto::User, Reason> {
    let request = GetUserRequest { user_id: id.into() };
    let found = app.auth.get_user(user, request).await?.user;
    found.ok_or(Reason::NotFound)
}

/// What a person can do with an account besides changing its data. Each has a page that asks first.
struct Action {
    /// The end of its address, and of its texts.
    name: &'static str,
    permission: &'static str,
    shape: Icon,
}

const ACTIONS: [Action; 5] = [
    Action {
        name: "setup-link",
        permission: UPDATE,
        shape: Icon::Key,
    },
    Action {
        name: "end-sessions",
        permission: UPDATE,
        shape: Icon::SignOut,
    },
    Action {
        name: "disable",
        permission: UPDATE,
        shape: Icon::Minus,
    },
    Action {
        name: "enable",
        permission: UPDATE,
        shape: Icon::Ok,
    },
    Action {
        name: "delete",
        permission: "users.delete",
        shape: Icon::Remove,
    },
];

/// What this person can do with the account, as lines of a menu.
fn actions(target: &proto::User, user: &User) -> impl Iterator<Item = Item> {
    let fitting = ACTIONS.iter().filter(|action| action.fits(target, user));
    let path = path_of(&target.id);
    let item = move |action: &Action| Item {
        href: format!("{path}/{}", action.name),
        shape: action.shape,
        label: t(&format!("action_name.{}", action.name)),
        asks: true,
        danger: action.takes_away(),
    };
    fitting.map(item).collect::<Vec<_>>().into_iter()
}

impl Action {
    fn takes_away(&self) -> bool {
        matches!(self.name, "delete" | "disable")
    }

    /// Why `auth` would refuse it, as far as that can be seen here. It saves a useless button; `auth` decides.
    fn obstacle(&self, target: &proto::User, user: &User) -> Option<Reason> {
        if target.status() == UserStatus::Deleted {
            return Some(Reason::NotActive);
        }
        if !holds_all(user, &target.permission_codes) {
            return Some(Reason::TargetHoldsMore);
        }
        match self.name {
            "setup-link" | "disable" | "delete" if target.id == user.id() => {
                Some(Reason::SelfForbidden)
            }
            "setup-link" if target.status() != UserStatus::Active => Some(Reason::NotActive),
            _ => None,
        }
    }

    /// Whether the page of the account offers it.
    fn fits(&self, target: &proto::User, user: &User) -> bool {
        let status = match self.name {
            "enable" => UserStatus::Disabled,
            "disable" | "end-sessions" => UserStatus::Active,
            _ => target.status(),
        };
        status == target.status()
            && user.can(self.permission)
            && self.obstacle(target, user).is_none()
    }
}

pub async fn show(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !user.can(VIEW) {
        return no_access(&user, VIEW).await;
    }
    let sessions = async {
        let request = ListUserSessionsRequest {
            user_id: id.clone(),
        };
        let answer = app.auth.list_user_sessions(&user, request).await?;
        Ok(answer.sessions)
    };
    let (target, sessions) = match try_join!(get(&app, &user, &id), sessions) {
        Ok(found) => found,
        Err(reason) => return unanswered(reason, &user, PATH, VIEW, &uri).await,
    };
    let status = target.status();
    // An address can be old, so it says nothing that is not so any more.
    let done = match query.get("done").map_or("", String::as_str) {
        "saved" => Some(t("users.done.saved")),
        "roles" => Some(t("users.done.roles")),
        "end-sessions" => Some(t("users.done.ended")),
        "disable" if status == UserStatus::Disabled => Some(t("users.done.disabled")),
        "enable" if status == UserStatus::Active => Some(t("users.done.enabled")),
        "delete" if status == UserStatus::Deleted => Some(t("users.done.deleted")),
        _ => None,
    };
    let of = Page {
        status: StatusCode::OK,
        title: same(&target.login),
        section: PATH,
        user: Some(&user),
    };
    let actor = user.clone();
    let account = own_account(&path_of(&target.id));
    page(of, move || {
        show_view(&target, &sessions, &actor, account, done)
    })
    .await
}

/// Nobody changes their own address or way of signing in here: `auth` asks for the present credentials first.
fn own_note(account: String) -> AnyView {
    view! { <p class="hint">{tr("users.own")} " " <a href=account data-app="">{tr("users.own.link")}</a></p> }
        .into_any()
}

fn method(session: &Session) -> Localized {
    match session.method() {
        SignInMethod::Google => t("method.google"),
        SignInMethod::Link => t("method.link"),
        SignInMethod::CommandLine => t("method.command_line"),
        _ => t("method.credentials"),
    }
}

fn sessions_view(sessions: &[Session]) -> AnyView {
    if sessions.is_empty() {
        return empty(t("sessions.none"), None);
    }
    let columns = [
        column(t("column.method"), |session: &Session| {
            let current = session
                .current
                .then(|| chip("info", Icon::Info, t("sessions.current")));
            view! { <span class="chips">{both(method(session))} {current}</span> }.into_any()
        }),
        column(t("column.started"), |session: &Session| {
            when_or(session.created_at, t("users.never"))
        }),
        column(t("column.used"), |session: &Session| {
            when_or(session.last_used_at, t("users.never"))
        }),
        column(t("column.ends"), |session: &Session| {
            when_or(session.expires_at, t("users.never"))
        }),
        column(t("column.browser"), |session: &Session| {
            // Nobody wants to hear "Mozilla/5.0 (Macintosh; …" in every row.
            view! { <code data-silent="">{session.user_agent.clone()}</code> }.into_any()
        }),
    ];
    table("sessions", t("column.sessions"), &columns, sessions)
}

fn may_edit(target: &proto::User, user: &User) -> bool {
    (user.can(UPDATE) || user.can(ASSIGN))
        && target.status() != UserStatus::Deleted
        && holds_all(user, &target.permission_codes)
}

fn show_view(
    target: &proto::User,
    sessions: &[Session],
    user: &User,
    account: String,
    done: Option<Localized>,
) -> AnyView {
    let path = path_of(&target.id);
    let own = (target.id == user.id()).then(|| own_note(account));
    let edit = may_edit(target, user).then(|| {
        let href = format!("{path}/edit");
        link_button(Kind::Primary, href, Some(Icon::Edit), t("form.edit"))
    });
    let name = t("list.more").with("item", target.login.as_str());
    let more = more_menu(name, actions(target, user).collect());
    let manages = user.can(UPDATE) || user.can(ASSIGN) || user.can("users.delete");
    let out_of_reach = manages && !holds_all(user, &target.permission_codes);
    let out_of_reach = out_of_reach.then(|| notice("info", t("reason.target_holds_more"), ()));
    let email = match target.email.as_str() {
        "" => view! { <span class="muted">{tr("users.no_email")}</span> }.into_any(),
        email => email.to_owned().into_any(),
    };
    let google = match target.google_linked {
        true => tr("users.google.yes"),
        false => tr("users.google.no"),
    };
    let roles = match target.role_codes.is_empty() {
        true => view! { <span class="muted">{tr("diff.none")}</span> }.into_any(),
        false => role_links(&target.role_codes, user),
    };
    let of_account = vec![
        (t("column.name"), target.display_name.clone().into_any()),
        (t("column.email"), email),
        (t("column.roles"), roles),
        (t("column.google"), google),
        (
            t("column.created"),
            when_or(target.created_at, t("users.never")),
        ),
        (
            t("column.signed_in"),
            when_or(target.last_sign_in_at, t("users.never")),
        ),
    ];
    let mut above = above(target);
    above.pop();
    let head = Header {
        above,
        title: same(&target.login),
        badge: Some(state_of(target)),
        actions: Some(view! { {edit} {more} }.into_any()),
        ..Default::default()
    };
    view! {
        {header(head)}
        {done.map(toast)}
        {out_of_reach}
        {own}
        {facts(of_account)}
        <h2>{tr("column.permissions")}</h2>
        {permissions_view(&target.permission_codes)}
        <h2>{tr("column.sessions")}</h2>
        {sessions_view(sessions)}
    }
    .into_any()
}

/// The codes of roles, each a link for who may see them.
pub fn role_links(codes: &[String], user: &User) -> AnyView {
    let linked = user.can("roles.view");
    let role = |code: &String| match linked {
        true => {
            view! { <a href=format!("{}/{code}", super::roles::PATH)>{code.clone()}</a> }.into_any()
        }
        false => view! { <span>{code.clone()}</span> }.into_any(),
    };
    view! { <span class="chips">{codes.iter().map(role).collect_view()}</span> }.into_any()
}

/// The page to edit an account has two forms, each with a right of its own. They are sent one at a time.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Account,
    Roles,
}

impl Part {
    fn address(self, id: &str) -> String {
        let end = match self {
            Self::Account => "edit",
            Self::Roles => "roles",
        };
        format!("{}/{end}", path_of(id))
    }
}

/// What a person typed into a form about an account.
struct Typed {
    login: String,
    name: String,
    email: String,
    roles: Vec<String>,
}

impl Typed {
    fn of(sent: &Sent) -> Self {
        Self {
            login: sent.one("login"),
            name: sent.one("name"),
            email: sent.one("email"),
            roles: sent.all("role"),
        }
    }

    fn name_field(&self, reason: Option<Reason>) -> AnyView {
        let of = Field {
            id: "name",
            label: t("column.name"),
            hint: t("users.hint.name"),
            kind: "text",
            value: self.name.clone(),
        };
        field(of, reason)
    }

    fn email_field(&self, reason: Option<Reason>) -> AnyView {
        let of = Field {
            id: "email",
            label: t("column.email"),
            hint: t("users.hint.email"),
            kind: "email",
            value: self.email.clone(),
        };
        field(of, reason)
    }
}

const CREATE: &str = "/admin/users/new";

pub async fn new(State(app): State<App>, SignedIn(user): SignedIn, uri: Uri) -> Response {
    for permission in ["users.create", ASSIGN] {
        if !user.can(permission) {
            return no_access(&user, permission).await;
        }
    }
    let typed = Typed::of(&Sent(Vec::new()));
    match all_roles(&app, &user).await {
        Ok(roles) => new_page(&user, roles, typed, None).await,
        Err(reason) => unanswered(reason, &user, PATH, ASSIGN, &uri).await,
    }
}

async fn new_page(user: &User, roles: Vec<Role>, typed: Typed, reason: Option<Reason>) -> Response {
    let of = Page {
        status: status_of(reason),
        title: t("users.new"),
        section: PATH,
        user: Some(user),
    };
    let actor = user.clone();
    page(of, move || {
        let login = Field {
            id: "login",
            label: t("column.login"),
            hint: t("users.hint.login"),
            kind: "text",
            value: typed.login.clone(),
        };
        let head = Header {
            above: vec![(PATH.into(), t("title.users"))],
            title: t("users.new"),
            lead: Some(tr("users.new.intro")),
            ..Default::default()
        };
        view! {
            {header(head)}
            {reason.map(refusal)}
            <form class="card form" method="post" action=CREATE novalidate>
                {field(login, reason)}
                {typed.name_field(reason)}
                {typed.email_field(reason)}
                {role_boxes(&roles, &typed.roles, &actor, reason)}
                <div class="actions">
                    {button(Kind::Primary, None, t("users.new"))}
                    {link_button(Kind::Secondary, PATH, None, t("form.cancel"))}
                </div>
            </form>
        }
    })
    .await
}

pub async fn create(State(app): State<App>, headers: HeaderMap, sent: Sent) -> Response {
    let user = match acting(&app, &headers, CREATE, &sent, "users.create").await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    if !user.can(ASSIGN) {
        return forbidden(&user).await;
    }
    let typed = Typed::of(&sent);
    let request = CreateUserRequest {
        login: typed.login.clone(),
        display_name: typed.name.clone(),
        email: typed.email.clone(),
        role_codes: typed.roles.clone(),
    };
    let reason = match app.auth.create_user(&user, request).await {
        Ok(answer) => {
            let target = answer.user.unwrap_or_default();
            let title = t("users.created").with("login", target.login.as_str());
            return link_page(&user, &target, answer.setup_link, title).await;
        }
        Err(reason) => reason,
    };
    let reason = match refused(reason, &user, CREATE, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    let roles = match all_roles(&app, &user).await {
        Ok(roles) => roles,
        Err(_) => return send_again("accounts", Some(&user), CREATE.into(), sent.0).await,
    };
    new_page(&user, roles, typed, Some(reason)).await
}

/// The only answer that has the link; a redirect would have to carry it.
async fn link_page(
    user: &User,
    target: &proto::User,
    link: Option<SetupLink>,
    title: Localized,
) -> Response {
    let link = link.unwrap_or_default();
    let account = (path_of(&target.id), t("users.open"));
    let next = match user.can(VIEW) {
        true => vec![account, (PATH.into(), t("back.users"))],
        false => Vec::new(),
    };
    let handover = Handover {
        above: vec![(PATH.into(), t("title.users"))],
        title: title.clone(),
        url: link.url,
        expires_at: link.expires_at,
        mailed_to: link.email_sent.then(|| target.email.clone()),
        hint: t("link.hint.setup"),
        next,
    };
    let of = Page {
        status: StatusCode::OK,
        title,
        section: PATH,
        user: Some(user),
    };
    page(of, move || handover_view(handover)).await
}

pub async fn edit(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Path(id): Path<String>,
) -> Response {
    // The page shows what is stored, so it also needs the right to read it.
    if !user.can(VIEW) {
        return no_access(&user, VIEW).await;
    }
    if !user.can(UPDATE) && !user.can(ASSIGN) {
        return no_access(&user, UPDATE).await;
    }
    match edit_page(&app, &user, &id, None).await {
        Ok(page) => page,
        Err(reason) => unanswered(reason, &user, PATH, VIEW, &uri).await,
    }
}

/// `sent`: the form that was refused, and why.
async fn edit_page(
    app: &App,
    user: &User,
    id: &str,
    sent: Option<(Part, Typed, Reason)>,
) -> Result<Response, Reason> {
    let roles = async {
        match user.can(ASSIGN) {
            true => all_roles(app, user).await,
            false => Ok(Vec::new()),
        }
    };
    let (target, roles) = try_join!(get(app, user, id), roles)?;
    let reason = sent.as_ref().map(|(_, _, reason)| *reason);
    let mut typed = Typed {
        login: target.login.clone(),
        name: target.display_name.clone(),
        email: target.email.clone(),
        roles: target.role_codes.clone(),
    };
    match sent {
        Some((Part::Roles, refused, _)) => typed.roles = refused.roles,
        Some((Part::Account, refused, _)) => {
            typed.name = refused.name;
            typed.email = refused.email;
        }
        None => {}
    }
    if target.id == user.id() {
        typed.email = target.email.clone();
    }
    let title = t("users.edit").with("login", target.login.as_str());
    let of = Page {
        status: status_of(reason),
        title: title.clone(),
        section: PATH,
        user: Some(user),
    };
    let actor = user.clone();
    let account = own_account(&Part::Account.address(&target.id));
    let answer = page(of, move || {
        edit_view(&target, &roles, &typed, &actor, (reason, title, account))
    });
    Ok(answer.await)
}

fn edit_view(
    target: &proto::User,
    roles: &[Role],
    typed: &Typed,
    user: &User,
    (reason, title, account): (Option<Reason>, Localized, String),
) -> AnyView {
    let path = path_of(&target.id);
    let is_own = target.id == user.id();
    let email = match is_own {
        // The call always has the address, so the form sends the one that is stored.
        true => view! {
            <input type="hidden" name="email" value=typed.email.clone() />
            {own_note(account)}
        }
        .into_any(),
        false => typed.email_field(reason),
    };
    let obstacle = match may_edit(target, user) {
        true => None,
        false if target.status() == UserStatus::Deleted => Some(Reason::NotActive),
        false => Some(Reason::TargetHoldsMore),
    };
    let save = match is_own {
        true => t("users.edit.save_name"),
        false => t("users.edit.save"),
    };
    let of_account = (user.can(UPDATE) && obstacle.is_none()).then(|| {
        view! {
            <form class="card form" method="post" action=format!("{path}/edit") novalidate>
                {(!is_own).then(|| view! { <h2>{tr("users.edit.account")}</h2> })}
                {typed.name_field(reason)}
                {email}
                <div class="actions">{button(Kind::Primary, None, save)}</div>
            </form>
        }
    });
    let own =
        (target.id == user.id()).then(|| view! { <p class="hint">{tr("users.edit.own")}</p> });
    let second = if of_account.is_some() {
        Kind::Secondary
    } else {
        Kind::Primary
    };
    let of_roles = (user.can(ASSIGN) && obstacle.is_none()).then(|| {
        view! {
            <form class="card form" method="post" action=format!("{path}/roles") novalidate>
                {role_boxes(roles, &typed.roles, user, reason)}
                {own}
                <div class="actions">{button(second, None, t("users.edit.save_roles"))}</div>
            </form>
        }
    });
    view! {
        {header(Header { above: above(target), title, ..Default::default() })}
        {reason.or(obstacle).map(refusal)}
        <div class="forms">{of_account} {of_roles}</div>
    }
    .into_any()
}

/// After a refused change: the same page with what was typed.
async fn edit_again(
    app: &App,
    user: &User,
    id: &str,
    (part, typed): (Part, Typed),
    sent: Sent,
    reason: Reason,
) -> Response {
    let action = part.address(id);
    let reason = match refused(reason, user, &action, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    match edit_page(app, user, id, Some((part, typed, reason))).await {
        Ok(page) => page,
        Err(_) => send_again("accounts", Some(user), action, sent.0).await,
    }
}

/// To a page that says what was done. `id` is the one that `auth` gave, so it is safe in an address.
fn done(target: Option<proto::User>, name: &str) -> Response {
    let target = target.unwrap_or_default();
    Redirect::to(&format!("{}?done={name}", path_of(&target.id))).into_response()
}

pub async fn save(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    sent: Sent,
) -> Response {
    let action = Part::Account.address(&id);
    let user = match acting(&app, &headers, &action, &sent, UPDATE).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let typed = Typed::of(&sent);
    let request = UpdateUserRequest {
        user_id: id.clone(),
        display_name: typed.name.clone(),
        email: typed.email.clone(),
    };
    match app.auth.update_user(&user, request).await {
        Ok(answer) => done(answer.user, "saved"),
        Err(reason) => edit_again(&app, &user, &id, (Part::Account, typed), sent, reason).await,
    }
}

pub async fn save_roles(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    sent: Sent,
) -> Response {
    let action = Part::Roles.address(&id);
    let user = match acting(&app, &headers, &action, &sent, ASSIGN).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let typed = Typed::of(&sent);
    let request = SetUserRolesRequest {
        user_id: id.clone(),
        role_codes: typed.roles.clone(),
    };
    match app.auth.set_user_roles(&user, request).await {
        Ok(answer) => done(answer.user, "roles"),
        Err(reason) => edit_again(&app, &user, &id, (Part::Roles, typed), sent, reason).await,
    }
}

fn action_of(name: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|action| action.name == name)
}

pub async fn confirm(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Path((id, name)): Path<(String, String)>,
) -> Response {
    let Some(action) = action_of(&name) else {
        return failed("not_found").await;
    };
    for permission in [VIEW, action.permission] {
        if !user.can(permission) {
            return no_access(&user, permission).await;
        }
    }
    match confirm_page(&app, &user, &id, action, None).await {
        Ok(page) => page,
        Err(reason) => unanswered(reason, &user, PATH, VIEW, &uri).await,
    }
}

async fn confirm_page(
    app: &App,
    user: &User,
    id: &str,
    action: &'static Action,
    reason: Option<Reason>,
) -> Result<Response, Reason> {
    let target = get(app, user, id).await?;
    let obstacle = action.obstacle(&target, user);
    let (path, name) = (path_of(&target.id), action.name);
    let question = Question {
        title: t(&format!("question.{name}.title")).with("login", target.login.as_str()),
        body: t(&format!("question.{name}.body")),
        submit: t(&format!("question.{name}.submit")),
        action: format!("{path}/{name}"),
        above: above(&target),
        reason: reason.or(obstacle),
        may_try: obstacle.is_none(),
        danger: action.takes_away(),
    };
    let of = Page {
        status: status_of(reason),
        title: question.title.clone(),
        section: PATH,
        user: Some(user),
    };
    Ok(page(of, move || question_view(question)).await)
}

pub async fn act(
    State(app): State<App>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
    sent: Sent,
) -> Response {
    let Some(action) = action_of(&name) else {
        return failed("not_found").await;
    };
    let address = format!("{}/{name}", path_of(&id));
    let user = match acting(&app, &headers, &address, &sent, action.permission).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let reason = match perform(&app, &user, &id, action).await {
        Ok(answer) => return answer,
        Err(reason) => reason,
    };
    let reason = match refused(reason, &user, &address, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    match confirm_page(&app, &user, &id, action, Some(reason)).await {
        Ok(page) => page,
        Err(_) => send_again("accounts", Some(&user), address, sent.0).await,
    }
}

async fn perform(app: &App, user: &User, id: &str, action: &Action) -> Result<Response, Reason> {
    let (auth, user_id) = (&app.auth, id.to_owned());
    let target = match action.name {
        "setup-link" => {
            // For the name and the address on the page of the link.
            let target = get(app, user, id).await?;
            let request = CreateSetupLinkRequest { user_id };
            let link = auth.create_setup_link(user, request).await?.setup_link;
            let title = t("users.linked").with("login", target.login.as_str());
            return Ok(link_page(user, &target, link, title).await);
        }
        "end-sessions" => {
            let target = get(app, user, id).await?;
            let request = RevokeUserSessionsRequest {
                user_id,
                session_id: String::new(),
            };
            auth.revoke_user_sessions(user, request).await?;
            Some(target)
        }
        "disable" => {
            let request = DisableUserRequest { user_id };
            auth.disable_user(user, request).await?.user
        }
        "enable" => {
            let request = EnableUserRequest { user_id };
            auth.enable_user(user, request).await?.user
        }
        _ => {
            let request = DeleteUserRequest { user_id };
            auth.delete_user(user, request).await?.user
        }
    };
    Ok(done(target, action.name))
}
