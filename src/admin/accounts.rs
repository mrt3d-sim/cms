//! What the pages about accounts, roles, invitations and the audit log share. Every row and every rule is of `auth`;
//! these pages ask, and show the answer.

use axum::{
    Form,
    extract::{FromRequest, Request},
    http::{HeaderMap, StatusCode, Uri},
    response::Response,
};
use leptos::prelude::*;
use prost_types::Timestamp;
use time::OffsetDateTime;

use super::{
    failed,
    page::{away, ended, forbidden, no_access, send_again, sender},
    table::{ListState, Sort, when},
    ui::{self, Header, Kind, button, described_by, header, link_button, notice},
};
use crate::{
    App,
    auth::{
        Reason, User,
        proto::{
            ListPermissionsRequest, ListRolesRequest, PageInfo, PageRequest, Permission, Role,
        },
    },
    content::Localized,
    i18n::{join, t, tr, word},
    icons::{Icon, icon},
    islands::{Copy, both},
    store::Slice,
};

/// The most that `auth` gives at once.
const WHOLE_PAGE: i32 = 100;

/// What a form sent. A name comes more than once when several of its boxes were ticked.
pub struct Sent(pub Vec<(String, String)>);

impl Sent {
    pub fn one(&self, name: &str) -> String {
        let found = self.0.iter().find(|(sent, _)| sent == name);
        found.map(|(_, value)| value.clone()).unwrap_or_default()
    }

    pub fn all(&self, name: &str) -> Vec<String> {
        let found = self.0.iter().filter(|(sent, _)| sent == name);
        found.map(|(_, value)| value.clone()).collect()
    }
}

impl<S: Send + Sync> FromRequest<S> for Sent {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Response> {
        match Form::from_request(request, state).await {
            Ok(Form(pairs)) => Ok(Self(pairs)),
            Err(_) => Err(failed("bad_form").await),
        }
    }
}

/// The person who sent a form, with the right for it, or the page that answers instead.
pub async fn acting(
    app: &App,
    headers: &HeaderMap,
    action: &str,
    sent: &Sent,
    permission: &str,
) -> Result<User, Response> {
    let user = sender(app, headers, action, &sent.0).await?;
    match user.can(permission) {
        true => Ok(user),
        false => Err(forbidden(&user).await),
    }
}

/// `auth` did not do what a form asked for: the reason when the form can show it, or the page that answers instead.
pub async fn refused(
    reason: Reason,
    user: &User,
    action: &str,
    sent: &Sent,
) -> Result<Reason, Response> {
    Err(match reason {
        Reason::PermissionDenied => forbidden(user).await,
        Reason::NotFound => failed("not_found").await,
        Reason::Unauthenticated | Reason::SessionEnded => {
            send_again("session", None, action.into(), sent.0.clone()).await
        }
        Reason::Unavailable => {
            send_again("accounts", Some(user), action.into(), sent.0.clone()).await
        }
        reason => return Ok(reason),
    })
}

/// `auth` did not give what the page at `uri` shows.
pub async fn unanswered(
    reason: Reason,
    user: &User,
    section: &'static str,
    permission: &str,
    uri: &Uri,
) -> Response {
    let own = uri.path_and_query().map_or(section, |own| own.as_str());
    match reason {
        Reason::PermissionDenied => no_access(user, permission).await,
        Reason::NotFound => failed("not_found").await,
        Reason::Unauthenticated | Reason::SessionEnded => ended(own).await,
        _ => away(user, section, own.into()).await,
    }
}

pub fn status_of(reason: Option<Reason>) -> StatusCode {
    match reason {
        None => StatusCode::OK,
        Some(Reason::PermissionNotHeld | Reason::TargetHoldsMore) => StatusCode::FORBIDDEN,
        Some(
            Reason::LoginTaken
            | Reason::EmailTaken
            | Reason::CodeTaken
            | Reason::LastOwner
            | Reason::SelfForbidden
            | Reason::RoleLocked
            | Reason::RoleInUse
            | Reason::NotActive,
        ) => StatusCode::CONFLICT,
        Some(_) => StatusCode::BAD_REQUEST,
    }
}

/// The part of a form that a reason is about, by its id.
fn field_of(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::InvalidLogin | Reason::LoginTaken => "login",
        Reason::InvalidEmail | Reason::EmailTaken => "email",
        Reason::InvalidDisplayName | Reason::InvalidName => "name",
        Reason::InvalidCode | Reason::ReservedCode | Reason::CodeTaken => "code",
        Reason::NoRole | Reason::UnknownRole | Reason::TooManyRoles => "roles",
        _ => return None,
    })
}

/// Above a form or a question that was refused. Nothing has changed then.
pub fn refusal(reason: Reason) -> AnyView {
    let link = field_of(reason).map(|field| {
        view! { <p><a href=format!("#{field}")>{tr("form.to_field")}</a></p> }
    });
    notice("crit", t(&format!("reason.{}", reason.name())), link)
}

/// One page of a list of `auth`. The page that an address asks for can be after the last one; then this asks again.
pub async fn listed<S: Sort, R, F>(
    state: &mut ListState<S>,
    ask: impl Fn(Slice<S>, PageRequest) -> F,
) -> Result<(Vec<R>, i32), Reason>
where
    F: Future<Output = Result<(Vec<R>, Option<PageInfo>), Reason>>,
{
    let mut total = i32::MAX;
    loop {
        let slice = state.slice(total);
        let page = PageRequest {
            page: i32::try_from(slice.offset).unwrap_or(0) / slice.limit + 1,
            page_size: slice.limit,
        };
        let (rows, info) = match ask(slice, page).await {
            // A filter that nobody could choose on the page matches nothing.
            Err(Reason::InvalidQuery | Reason::UnknownRole) => return Ok((Vec::new(), 0)),
            answer => answer?,
        };
        let there = info.map_or(0, |info| info.total);
        if !rows.is_empty() || there == 0 || there >= total {
            state.slice(there);
            return Ok((rows, there));
        }
        total = there;
    }
}

pub async fn all_roles(app: &App, user: &User) -> Result<Vec<Role>, Reason> {
    let mut roles = Vec::new();
    for page in 1.. {
        let request = ListRolesRequest {
            page: Some(PageRequest {
                page,
                page_size: WHOLE_PAGE,
            }),
            ..Default::default()
        };
        let answer = app.auth.list_roles(user, request).await?;
        let last = answer.roles.len() < WHOLE_PAGE as usize;
        roles.extend(answer.roles);
        if last {
            break;
        }
    }
    Ok(roles)
}

pub async fn all_permissions(app: &App, user: &User) -> Result<Vec<Permission>, Reason> {
    let request = ListPermissionsRequest {};
    Ok(app.auth.list_permissions(user, request).await?.permissions)
}

/// Whether this person holds everything, so may give it and may manage who has it.
pub fn holds_all(user: &User, permissions: &[String]) -> bool {
    permissions.iter().all(|permission| user.can(permission))
}

pub fn time_of(at: Option<Timestamp>) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(at?.seconds).ok()
}

/// A moment in a cell; `never` says what it means that there is none.
pub fn when_or(at: Option<Timestamp>, never: Localized) -> AnyView {
    match time_of(at) {
        Some(at) => when(at),
        None => view! { <span class="muted">{both(never)}</span> }.into_any(),
    }
}

/// "Rilis, Terbitkan"
pub fn permission_name(code: &str) -> Localized {
    match code.split_once('.') {
        Some((module, action)) => join(&[word("module.", module), word("action.", action)], ", "),
        None => code.into(),
    }
}

/// Names and values of one thing.
pub fn facts(rows: Vec<(Localized, AnyView)>) -> AnyView {
    let row = |(name, value)| view! { <div><dt>{both(name)}</dt><dd>{value}</dd></div> };
    view! { <dl class="facts card">{rows.into_iter().map(row).collect_view()}</dl> }.into_any()
}

/// What a role or an account may do, one line for each module.
pub fn permissions_view(codes: &[String]) -> AnyView {
    if codes.is_empty() {
        return ui::empty(t("permissions.none"), None);
    }
    let mut modules: Vec<(&str, Vec<Localized>)> = Vec::new();
    for code in codes {
        let (module, action) = code.split_once('.').unwrap_or((code, ""));
        let action = word("action.", action);
        match modules.iter_mut().find(|(known, _)| *known == module) {
            Some((_, actions)) => actions.push(action),
            None => modules.push((module, vec![action])),
        }
    }
    let row = |(module, actions): (&str, Vec<Localized>)| {
        (word("module.", module), both(join(&actions, ", ")))
    };
    facts(modules.into_iter().map(row).collect())
}

pub struct Field {
    /// Its name too.
    pub id: &'static str,
    pub label: Localized,
    pub hint: Localized,
    pub kind: &'static str,
    pub value: String,
}

/// `reason`: why the form was refused, which shows here when it is about this field.
pub fn field(of: Field, reason: Option<Reason>) -> AnyView {
    let id = of.id;
    let errors = errors(id, reason);
    let control = view! {
        <input
            class="input"
            id=id
            name=id
            type=of.kind
            value=of.value
            aria-invalid=(!errors.is_empty()).then_some("true")
            aria-describedby=described_by(id, true, &errors)
            autocomplete="off"
            autocapitalize="off"
            spellcheck="false"
        />
    };
    ui::field(
        id.into(),
        of.label,
        Some(of.hint),
        &errors,
        control.into_any(),
    )
}

/// The reason, when it is about the field `id`.
fn errors(id: &str, reason: Option<Reason>) -> Vec<Localized> {
    let reason = reason.filter(|reason| field_of(*reason) == Some(id));
    let text = reason.map(|reason| t(&format!("reason.{}", reason.name())));
    text.into_iter().collect()
}

/// A box with its words. One that this person may not tick says why.
fn tick(
    name: &'static str,
    value: String,
    ticked: bool,
    may_give: bool,
    words: AnyView,
) -> AnyView {
    view! {
        <label class="check">
            <input
                type="checkbox"
                name=name
                value=value
                checked=ticked
                disabled=!may_give
                aria-describedby=(!may_give).then_some("not-held")
            />
            <span>{words}</span>
            {(!may_give).then(|| icon(Icon::Lock, 14, ""))}
        </label>
    }
    .into_any()
}

/// Every permission as a box, under a heading for each module. `value` makes the one to send from a code.
pub fn permission_boxes(
    permissions: &[Permission],
    ticked: &[String],
    user: &User,
    name: &'static str,
    value: impl Fn(&str) -> String,
) -> AnyView {
    let row = |permission: &Permission| {
        let code = &permission.code;
        let words = both(word("action.", &permission.action));
        tick(
            name,
            value(code),
            ticked.contains(code),
            user.can(code),
            words,
        )
    };
    let module = |module: &[Permission]| {
        view! {
            <fieldset class="boxes">
                <legend>{both(word("module.", &module[0].module))}</legend>
                {module.iter().map(row).collect_view()}
            </fieldset>
        }
    };
    let modules = permissions.chunk_by(|a, b| a.module == b.module);
    let all_held = permissions
        .iter()
        .all(|permission| user.can(&permission.code));
    view! {
        <div class="modules">{modules.map(module).collect_view()}</div>
        {not_held_note(!all_held)}
    }
    .into_any()
}

/// What a disabled box means; the boxes refer to it.
pub fn not_held_note(needed: bool) -> Option<AnyView> {
    needed.then(|| {
        view! { <p class="hint" id="not-held">{icon(Icon::Lock, 14, "")} " " {tr("form.not_held")}</p> }
            .into_any()
    })
}

/// The roles to choose from.
pub fn role_boxes(
    roles: &[Role],
    chosen: &[String],
    user: &User,
    reason: Option<Reason>,
) -> AnyView {
    let errors = errors("roles", reason);
    let may_give = |role: &Role| holds_all(user, &role.permission_codes);
    let row = |role: &Role| {
        let words = view! { {role.name.clone()} " " <code>{role.code.clone()}</code> };
        let ticked = chosen.contains(&role.code);
        tick(
            "role",
            role.code.clone(),
            ticked,
            may_give(role),
            words.into_any(),
        )
    };
    view! {
        <fieldset class="boxes" id="roles" tabindex="-1" aria-describedby=described_by("roles", true, &errors)>
            <legend>{tr("column.roles")}</legend>
            {roles.iter().map(row).collect_view()}
            <p class="hint" id="roles-hint">{tr("form.roles_limit")}</p>
            {not_held_note(!roles.iter().all(may_give))}
            {ui::advice("roles", &errors)}
        </fieldset>
    }
    .into_any()
}

/// A question before something that cannot be taken back, or that other people notice.
pub struct Question {
    pub title: Localized,
    /// What will happen.
    pub body: Localized,
    pub submit: Localized,
    /// The pages above this one; cancelling goes to the last of them.
    pub above: Vec<(String, Localized)>,
    /// The address that does it.
    pub action: String,
    /// Already known now, or the answer of `auth`.
    pub reason: Option<Reason>,
    /// Asking `auth` once more can have another answer.
    pub may_try: bool,
    /// It takes something away from somebody.
    pub danger: bool,
}

pub fn question_view(of: Question) -> AnyView {
    let about = of.above.last().map(|(href, _)| href.clone());
    let kind = if of.danger {
        Kind::DangerFilled
    } else {
        Kind::Primary
    };
    let question = of.may_try.then(|| {
        let text = view! { <p>{both(of.body)}</p> };
        let cancel = about.unwrap_or_default();
        let form =
            view! { <form method="post" action=of.action>{button(kind, None, of.submit)}</form> };
        question(text.into_any(), cancel, form.into_any())
    });
    view! {
        {header(Header { above: of.above, title: of.title, ..Default::default() })}
        {of.reason.map(refusal)}
        {question}
    }
    .into_any()
}

/// What will happen, and the way back before the way on. A script shows it as a dialog, with the title of the page.
pub fn question(text: AnyView, cancel: String, form: AnyView) -> AnyView {
    view! {
        <section class="card question">
            {text}
            <div class="actions">
                <a class="btn" href=cancel data-close="">{tr("form.cancel")}</a>
                {form}
            </div>
        </section>
    }
    .into_any()
}

/// A link that `auth` gives only once. It stands in this one answer and nowhere else: not in an address, a log or a
/// later page.
pub struct Handover {
    pub above: Vec<(String, Localized)>,
    pub title: Localized,
    pub url: String,
    pub expires_at: Option<Timestamp>,
    /// The address, when a mail server took the message.
    pub mailed_to: Option<String>,
    pub hint: Localized,
    /// Where to go from here.
    pub next: Vec<(String, Localized)>,
}

pub fn handover_view(of: Handover) -> AnyView {
    let sent = match of.mailed_to {
        Some(email) => notice("ok", t("link.mailed").with("email", email.as_str()), ()),
        None => notice("warn", t("link.not_mailed"), ()),
    };
    let expires = time_of(of.expires_at).map(|at| {
        view! { <p>{tr("link.expires")} " " {when(at)}</p> }
    });
    let next = of
        .next
        .into_iter()
        .map(|(href, name)| link_button(Kind::Secondary, href, None, name));
    view! {
        {header(Header { above: of.above, title: of.title, ..Default::default() })}
        {sent}
        <section class="card link-once">
            <label for="link">{tr("link.label")}</label>
            <Copy copy=t("link.copy") copied=t("link.copied")>
                <input class="input" id="link" type="text" readonly value=of.url aria-describedby="link-hint" />
            </Copy>
            <div id="link-hint">
                <p><b>{tr("link.once")}</b> " " {both(of.hint)}</p>
                {expires}
            </div>
        </section>
        <div class="actions below">{next.collect_view()}</div>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_have_words_and_unknown_ones_show_as_they_are() {
        let text = |code| permission_name(code).en;
        assert_eq!(text("releases.publish"), "Releases, Publish");
        assert_eq!(text("trains.view"), "trains, View");
        assert_eq!(text("users.teleport"), "Users, teleport");
        assert_eq!(text("odd"), "odd");
    }
}
