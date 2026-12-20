//! Invitations: somebody gets a link and makes the account with it.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
};
use leptos::prelude::*;

use super::{
    Page,
    accounts::{
        Field, Handover, Question, Sent, acting, all_roles, facts, field, handover_view, listed,
        question_view, refusal, refused, role_boxes, status_of, time_of, unanswered, when_or,
    },
    page,
    page::{no_access, send_again},
    table::{List, ListState, Sort, column, list, menu_column, who},
    ui::{Header, Item, Kind, asking_link, button, chip, header, link_button, toast},
    users::role_links,
};
use crate::{
    App,
    auth::{
        COMMAND_LINE, Reason, SignedIn, User,
        proto::{
            CreateInvitationRequest, CreateInvitationResponse, GetInvitationRequest, Invitation,
            InvitationSort, InvitationStatus, ListInvitationsRequest, RevokeInvitationRequest,
            Role,
        },
    },
    content::Localized,
    i18n::{same, t, tr},
    icons::Icon,
};

pub const PATH: &str = "/admin/invitations";
const CREATE: &str = "/admin/invitations/new";
const VIEW: &str = "invitations.view";
const INVITE: &str = "invitations.invite";
const REVOKE: &str = "invitations.revoke";

impl Sort for InvitationSort {
    const ALL: &'static [(&'static str, Self)] = &[
        ("created", Self::CreatedAt),
        ("ends", Self::ExpiresAt),
        ("email", Self::Email),
        ("status", Self::Status),
    ];
    const DEFAULT: (Self, bool) = (Self::CreatedAt, true);
}

const STATUSES: [(&str, InvitationStatus); 4] = [
    ("pending", InvitationStatus::Pending),
    ("accepted", InvitationStatus::Accepted),
    ("expired", InvitationStatus::Expired),
    ("revoked", InvitationStatus::Revoked),
];

fn path_of(id: &str) -> String {
    format!("{PATH}/{id}")
}

fn above() -> Vec<(String, Localized)> {
    vec![(PATH.into(), t("title.invitations"))]
}

fn is_open(invitation: &Invitation) -> bool {
    invitation.status() == InvitationStatus::Pending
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
    let mut state = ListState::<InvitationSort>::read(PATH, &query, &["q", "status"]);
    let status = STATUSES
        .iter()
        .find(|(name, _)| *name == state.filter("status"))
        .map_or(InvitationStatus::Unspecified, |(_, status)| *status);
    let text = state.filter("q").to_owned();
    let rows = listed(&mut state, |slice, page| {
        let request = ListInvitationsRequest {
            page: Some(page),
            sort: slice.sort.into(),
            descending: slice.descending,
            query: text.clone(),
            status: status.into(),
        };
        let asked = app.auth.list_invitations(&user, request);
        async {
            let answer = asked.await?;
            Ok((answer.invitations, answer.page))
        }
    });
    let (rows, total) = match rows.await {
        Ok(found) => found,
        Err(reason) => return unanswered(reason, &user, PATH, VIEW, &uri).await,
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("title.invitations"),
        section: PATH,
        user: Some(&user),
    };
    let may = (user.can(INVITE), user.can(REVOKE));
    page(of, move || index_view(&state, rows, total, may)).await
}

fn status_chip(status: InvitationStatus) -> AnyView {
    match status {
        InvitationStatus::Pending => chip("info", Icon::Mail, t("invitation_status.pending")),
        InvitationStatus::Accepted => chip("ok", Icon::Ok, t("invitation_status.accepted")),
        InvitationStatus::Expired => chip("neutral", Icon::History, t("invitation_status.expired")),
        _ => chip("warn", Icon::Remove, t("invitation_status.revoked")),
    }
}

/// Empty when somebody invited from the command line.
fn invited_by(invitation: &Invitation) -> AnyView {
    match invitation.invited_by_login.as_str() {
        "" => who(COMMAND_LINE),
        login => who(login),
    }
}

fn index_view(
    state: &ListState<InvitationSort>,
    rows: Vec<Invitation>,
    total: i32,
    (may_invite, may_revoke): (bool, bool),
) -> AnyView {
    let status = STATUSES.map(|(name, _)| (name.into(), t(&format!("invitation_status.{name}"))));
    let filters = view! {
        {state.input("q", t("invitations.search"), "search")}
        {state.select("status", t("column.status"), status)}
    };
    let email = |invitation: &Invitation| {
        view! { <a class="who" href=path_of(&invitation.id)>{invitation.email.clone()}</a> }
            .into_any()
    };
    let all = List {
        caption: t("title.invitations"),
        columns: vec![
            state.column(t("column.email"), InvitationSort::Email, email),
            column(t("column.login"), |invitation: &Invitation| {
                view! { <span class="who">{invitation.login.clone()}</span> }.into_any()
            }),
            column(t("column.roles"), |invitation: &Invitation| {
                view! { <span class="who">{invitation.role_codes.join(", ")}</span> }.into_any()
            }),
            state.column(
                t("column.status"),
                InvitationSort::Status,
                |invitation: &Invitation| status_chip(invitation.status()),
            ),
            column(t("column.invited_by"), invited_by),
            state.column(
                t("column.created"),
                InvitationSort::CreatedAt,
                |invitation: &Invitation| when_or(invitation.created_at, t("diff.none")),
            ),
            state.column(
                t("column.ends"),
                InvitationSort::ExpiresAt,
                |invitation: &Invitation| when_or(invitation.expires_at, t("diff.none")),
            ),
            menu_column(
                |invitation: &Invitation| same(&invitation.login),
                |invitation| {
                    let revoke = (may_revoke && is_open(invitation)).then(|| Item {
                        href: format!("{}/revoke", path_of(&invitation.id)),
                        shape: Icon::Remove,
                        label: t("invitations.revoke"),
                        asks: true,
                        danger: true,
                    });
                    revoke.into_iter().collect()
                },
            ),
        ],
        rows,
        total,
        filters: Some(filters.into_any()),
        empty: t("invitations.none"),
        first: may_invite.then(|| link_button(Kind::Secondary, CREATE, None, t("invitations.new"))),
    };
    let invite = || link_button(Kind::Primary, CREATE, Some(Icon::Add), t("invitations.new"));
    let head = Header {
        title: t("title.invitations"),
        lead: Some(tr("invitations.intro")),
        actions: may_invite.then(invite),
        ..Default::default()
    };
    view! {
        {header(head)}
        {list(state, all)}
    }
    .into_any()
}

async fn get(app: &App, user: &User, id: &str) -> Result<Invitation, Reason> {
    let request = GetInvitationRequest {
        invitation_id: id.into(),
    };
    let found = app.auth.get_invitation(user, request).await?.invitation;
    found.ok_or(Reason::NotFound)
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
    let invitation = match get(&app, &user, &id).await {
        Ok(invitation) => invitation,
        Err(reason) => return unanswered(reason, &user, PATH, VIEW, &uri).await,
    };
    let revoked = invitation.status() == InvitationStatus::Revoked
        && query.get("done").is_some_and(|done| done == "revoke");
    let of = Page {
        status: StatusCode::OK,
        title: title_of(&invitation),
        section: PATH,
        user: Some(&user),
    };
    let actor = user.clone();
    page(of, move || show_view(&invitation, &actor, revoked)).await
}

fn title_of(invitation: &Invitation) -> Localized {
    t("invitations.title").with("login", invitation.login.as_str())
}

fn show_view(invitation: &Invitation, user: &User, revoked: bool) -> AnyView {
    let revoke = (is_open(invitation) && user.can(REVOKE)).then(|| {
        let href = format!("{}/revoke", path_of(&invitation.id));
        asking_link(Kind::Danger, href, t("invitations.revoke"))
    });
    let mut rows = vec![
        (t("column.email"), invitation.email.clone().into_any()),
        (t("column.login"), invitation.login.clone().into_any()),
        (t("column.roles"), role_links(&invitation.role_codes, user)),
        (t("column.invited_by"), invited_by(invitation)),
        (
            t("column.created"),
            when_or(invitation.created_at, t("diff.none")),
        ),
        (
            t("column.ends"),
            when_or(invitation.expires_at, t("diff.none")),
        ),
    ];
    if time_of(invitation.accepted_at).is_some() {
        rows.push((
            t("column.accepted"),
            when_or(invitation.accepted_at, t("diff.none")),
        ));
    }
    let head = Header {
        above: above(),
        title: title_of(invitation),
        badge: Some(status_chip(invitation.status())),
        actions: revoke,
        ..Default::default()
    };
    view! {
        {header(head)}
        {revoked.then(|| toast(t("invitations.done.revoked")))}
        {facts(rows)}
    }
    .into_any()
}

pub async fn new(State(app): State<App>, SignedIn(user): SignedIn, uri: Uri) -> Response {
    if !user.can(INVITE) {
        return no_access(&user, INVITE).await;
    }
    match all_roles(&app, &user).await {
        Ok(roles) => new_page(&user, roles, &Sent(Vec::new()), None).await,
        Err(reason) => unanswered(reason, &user, PATH, INVITE, &uri).await,
    }
}

async fn new_page(user: &User, roles: Vec<Role>, sent: &Sent, reason: Option<Reason>) -> Response {
    let of = Page {
        status: status_of(reason),
        title: t("invitations.new"),
        section: PATH,
        user: Some(user),
    };
    let email = Field {
        id: "email",
        label: t("column.email"),
        hint: t("invitations.hint.email"),
        kind: "email",
        value: sent.one("email"),
    };
    let login = Field {
        id: "login",
        label: t("column.login"),
        hint: t("users.hint.login"),
        kind: "text",
        value: sent.one("login"),
    };
    let (actor, chosen) = (user.clone(), sent.all("role"));
    page(of, move || {
        let head = Header {
            above: above(),
            title: t("invitations.new"),
            lead: Some(tr("invitations.new.intro")),
            ..Default::default()
        };
        view! {
            {header(head)}
            {reason.map(refusal)}
            <form class="card form" method="post" action=CREATE novalidate>
                {field(email, reason)}
                {field(login, reason)}
                {role_boxes(&roles, &chosen, &actor, reason)}
                <div class="actions">
                    {button(Kind::Primary, None, t("invitations.submit"))}
                    {link_button(Kind::Secondary, PATH, None, t("form.cancel"))}
                </div>
            </form>
        }
    })
    .await
}

pub async fn create(State(app): State<App>, headers: HeaderMap, sent: Sent) -> Response {
    let user = match acting(&app, &headers, CREATE, &sent, INVITE).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let request = CreateInvitationRequest {
        email: sent.one("email"),
        login: sent.one("login"),
        role_codes: sent.all("role"),
    };
    let reason = match app.auth.create_invitation(&user, request).await {
        Ok(answer) => return link_page(&user, answer).await,
        Err(reason) => reason,
    };
    let reason = match refused(reason, &user, CREATE, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    match all_roles(&app, &user).await {
        Ok(roles) => new_page(&user, roles, &sent, Some(reason)).await,
        Err(_) => send_again("accounts", Some(&user), CREATE.into(), sent.0).await,
    }
}

/// The only answer that has the link; a redirect would have to carry it.
async fn link_page(user: &User, answer: CreateInvitationResponse) -> Response {
    let invitation = answer.invitation.unwrap_or_default();
    let next = match user.can(VIEW) {
        true => vec![
            (path_of(&invitation.id), t("invitations.open")),
            (PATH.into(), t("back.invitations")),
        ],
        false => Vec::new(),
    };
    let title = t("invitations.created").with("login", invitation.login.as_str());
    let handover = Handover {
        above: above(),
        title: title.clone(),
        url: answer.accept_url,
        expires_at: invitation.expires_at,
        mailed_to: answer.email_sent.then_some(invitation.email),
        hint: t("link.hint.invitation"),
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

pub async fn confirm(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Path(id): Path<String>,
) -> Response {
    for permission in [VIEW, REVOKE] {
        if !user.can(permission) {
            return no_access(&user, permission).await;
        }
    }
    match confirm_page(&app, &user, &id, None).await {
        Ok(page) => page,
        Err(reason) => unanswered(reason, &user, PATH, VIEW, &uri).await,
    }
}

async fn confirm_page(
    app: &App,
    user: &User,
    id: &str,
    reason: Option<Reason>,
) -> Result<Response, Reason> {
    let invitation = get(app, user, id).await?;
    let obstacle = (!is_open(&invitation)).then_some(Reason::NotActive);
    let path = path_of(&invitation.id);
    let mut above = above();
    above.push((path.clone(), title_of(&invitation)));
    let question = Question {
        title: t("question.invitation.title").with("login", invitation.login.as_str()),
        body: t("question.invitation.body").with("email", same(&invitation.email)),
        submit: t("question.invitation.submit"),
        action: format!("{path}/revoke"),
        above,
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

pub async fn revoke(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    sent: Sent,
) -> Response {
    let action = format!("{}/revoke", path_of(&id));
    let user = match acting(&app, &headers, &action, &sent, REVOKE).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let request = RevokeInvitationRequest {
        invitation_id: id.clone(),
    };
    let reason = match app.auth.revoke_invitation(&user, request).await {
        Ok(answer) => {
            let path = path_of(&answer.invitation.unwrap_or_default().id);
            return Redirect::to(&format!("{path}?done=revoke")).into_response();
        }
        Err(reason) => reason,
    };
    let reason = match refused(reason, &user, &action, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    match confirm_page(&app, &user, &id, Some(reason)).await {
        Ok(page) => page,
        Err(_) => send_again("accounts", Some(&user), action, sent.0).await,
    }
}
