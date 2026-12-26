//! The matrix of roles and permissions, drawn only from what `auth` lists. Saving takes two steps: a page with the
//! differences, and then one call with exactly those.

use std::collections::{BTreeSet, HashMap};

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
};
use leptos::prelude::*;
use tokio::try_join;

use super::{
    Page,
    accounts::{
        Sent, acting, all_permissions, all_roles, not_held_note, permission_name, refusal, refused,
        status_of, unanswered,
    },
    failed, page,
    page::{no_access, send_again},
    roles::{self, UPDATE, VIEW, locked_chip},
    table::{column, table},
    ui::{Header, Kind, button, header, hidden, link_button, notice, toast},
};
use crate::{
    App,
    auth::{
        Reason, SignedIn, User,
        proto::{
            GetUserRequest, Permission, Role, RolePermissionChange, UpdateRolePermissionsRequest,
        },
    },
    i18n::{join, number, t, tr, word},
    icons::{Icon, icon},
    islands::both,
};

pub const PATH: &str = "/admin/roles/matrix";
const APPLY: &str = "/admin/roles/matrix/apply";

struct Matrix {
    /// In their order, module after module.
    permissions: Vec<Permission>,
    roles: Vec<Role>,
}

impl Matrix {
    async fn load(app: &App, user: &User) -> Result<Self, Reason> {
        let (permissions, roles) = try_join!(all_permissions(app, user), all_roles(app, user))?;
        Ok(Self { permissions, roles })
    }
}

/// What the page says above the matrix.
enum Note {
    None,
    Saved(i32),
    Same,
    Refused(Reason),
}

/// Whether this person may change a box. Nobody gives or takes away what they do not hold themselves.
fn may_change(role: &Role, permission: &str, user: &User) -> bool {
    user.can(UPDATE) && !role.locked && user.can(permission)
}

/// The boxes of a role that were ticked and could be changed when the page was made. Compared with these, and not with
/// what `auth` has when the form arrives, a save never takes back what somebody else did in between.
pub fn was(role: &Role, user: &User) -> AnyView {
    let ticked = role.permission_codes.iter();
    let ticked = ticked.filter(|permission| may_change(role, permission, user));
    let words: Vec<&str> = [&role.code]
        .into_iter()
        .chain(ticked)
        .map(|w| &**w)
        .collect();
    view! { <input type="hidden" name="was" value=words.join(" ") /> }.into_any()
}

pub async fn show(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    uri: Uri,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !user.can(VIEW) {
        return no_access(&user, VIEW).await;
    }
    let saved = query.get("saved").and_then(|count| count.parse().ok());
    let saved = saved.filter(|count: &i32| *count >= 0);
    match Matrix::load(&app, &user).await {
        Ok(matrix) => matrix_page(&user, matrix, saved.map_or(Note::None, Note::Saved)).await,
        Err(reason) => unanswered(reason, &user, roles::PATH, VIEW, &uri).await,
    }
}

async fn matrix_page(user: &User, matrix: Matrix, note: Note) -> Response {
    let status = match note {
        Note::Refused(reason) => status_of(Some(reason)),
        _ => StatusCode::OK,
    };
    let of = Page {
        status,
        title: t("matrix.title"),
        section: roles::PATH,
        user: Some(user),
    };
    let actor = user.clone();
    page(of, move || matrix_view(&matrix, &actor, note)).await
}

fn matrix_view(matrix: &Matrix, user: &User, note: Note) -> AnyView {
    let note = match note {
        Note::None => None,
        Note::Saved(count) => {
            let people = t("matrix.reached").with("n", number(count));
            Some(toast(join(&[t("matrix.saved"), people], " ")))
        }
        Note::Same => Some(notice("info", t("matrix.same"), ())),
        Note::Refused(reason) => Some(refusal(reason)),
    };
    let Matrix { permissions, roles } = matrix;
    let heading = |role: &Role| {
        view! {
            <th scope="col">
                <a href=format!("{}/{}", roles::PATH, role.code)>{role.code.clone()}</a>
                {role.locked.then(locked_chip)}
            </th>
        }
    };
    let cell = |role: &Role, permission: &Permission| {
        let code = &permission.code;
        let reason = match () {
            () if may_change(role, code, user) => None,
            () if role.locked => Some("locked-note"),
            () if user.can(UPDATE) => Some("not-held"),
            () => Some("read-only"),
        };
        view! {
            // Whether the box is ticked is not read aloud, so its name would say nothing.
            <td data-silent="">
                <label>
                    <input
                        type="checkbox"
                        name="box"
                        value=format!("{} {code}", role.code)
                        checked=role.permission_codes.contains(code)
                        disabled=reason.is_some()
                        aria-describedby=reason
                    />
                    <span class="sr-only">{role.code.clone()} ": " {both(permission_name(code))}</span>
                    {(reason == Some("not-held")).then(|| icon(Icon::Lock, 12, ""))}
                </label>
            </td>
        }
    };
    let row = |permission: &Permission| {
        let cells = roles.iter().map(|role| cell(role, permission));
        view! {
            <tr>
                <th scope="row">{both(word("action.", &permission.action))} " " <code>{permission.code.clone()}</code></th>
                {cells.collect_view()}
            </tr>
        }
    };
    let module = |module: &[Permission]| {
        view! {
            <tbody>
                <tr class="module">
                    <th scope="rowgroup" colspan=roles.len() + 1>
                        <span>{both(word("module.", &module[0].module))}</span>
                    </th>
                </tr>
                {module.iter().map(row).collect_view()}
            </tbody>
        }
    };
    let may_update = user.can(UPDATE);
    let lacks_some = permissions
        .iter()
        .any(|permission| !user.can(&permission.code));
    let unlocked = roles.iter().filter(|role| !role.locked);
    let head = Header {
        above: vec![roles::index_crumb()],
        title: t("matrix.title"),
        lead: Some(tr("matrix.intro")),
        actions: may_update.then(|| button(Kind::Primary, None, t("matrix.review"))),
        ..Default::default()
    };
    view! {
        <form method="post" action=PATH autocomplete="off">
            {header(head)}
            {note}
            {roles::tabs(PATH)}
            <div class="matrix-notes">
                <p class="hint" id="locked-note">{icon(Icon::Shield, 14, "")} " " {tr("matrix.locked_note")}</p>
                {not_held_note(may_update && lacks_some)}
                {(!may_update).then(|| view! { <p class="hint" id="read-only">{icon(Icon::Info, 14, "")} " " {tr("matrix.read_only")}</p> })}
            </div>
            {unlocked.map(|role| was(role, user)).collect_view()}
            <div class="table-scroll matrix-scroll" role="region" aria-labelledby="matrix" tabindex="0">
                <table class="data-table matrix">
                    <caption class="sr-only" id="matrix">{tr("matrix.title")}</caption>
                    <thead>
                        <tr>
                            <th scope="col">{tr("column.permission")}</th>
                            {roles.iter().map(heading).collect_view()}
                        </tr>
                    </thead>
                    {permissions.chunk_by(|a, b| a.module == b.module).map(module).collect_view()}
                </table>
            </div>
        </form>
    }
    .into_any()
}

/// The differences that a form with boxes asks for, one for each role that has any.
fn differences(sent: &Sent) -> Vec<RolePermissionChange> {
    let boxes = sent.all("box");
    let of_role = |was: String| {
        let mut words = was.split(' ');
        let role = words.next().unwrap_or_default();
        let was: Vec<&str> = words.collect();
        let now = boxes.iter().filter_map(|ticked| ticked.split_once(' '));
        let now: Vec<&str> = now.filter(|(of, _)| *of == role).map(|(_, p)| p).collect();
        let without = |all: &[&str], others: &[&str]| -> Vec<String> {
            let rest = all.iter().filter(|permission| !others.contains(permission));
            rest.map(|permission| (*permission).to_owned()).collect()
        };
        RolePermissionChange {
            role_code: role.into(),
            add_permission_codes: without(&now, &was),
            remove_permission_codes: without(&was, &now),
        }
    };
    let all = sent.all("was").into_iter().map(of_role);
    all.filter(|change| !is_empty(change)).collect()
}

fn is_empty(change: &RolePermissionChange) -> bool {
    change.add_permission_codes.is_empty() && change.remove_permission_codes.is_empty()
}

/// Without what is so already.
fn still_open(changes: &mut Vec<RolePermissionChange>, roles: &[Role]) {
    for change in changes.iter_mut() {
        if let Some(role) = roles.iter().find(|role| role.code == change.role_code) {
            let holds = |permission: &String| role.permission_codes.contains(permission);
            change.add_permission_codes.retain(|p| !holds(p));
            change.remove_permission_codes.retain(holds);
        }
    }
    changes.retain(|change| !is_empty(change));
}

/// What somebody with the roles `own` can no longer do after the changes.
fn lost(own: &[String], roles: &[Role], changes: &[RolePermissionChange]) -> BTreeSet<String> {
    let (mut before, mut after) = (BTreeSet::new(), BTreeSet::new());
    for role in roles.iter().filter(|role| own.contains(&role.code)) {
        before.extend(role.permission_codes.iter().cloned());
        let change = changes.iter().find(|change| change.role_code == role.code);
        let (add, remove) = change.map_or((&[][..], &[][..]), |change| {
            (
                &change.add_permission_codes[..],
                &change.remove_permission_codes[..],
            )
        });
        let kept = role.permission_codes.iter().filter(|p| !remove.contains(p));
        after.extend(kept.chain(add).cloned());
    }
    &before - &after
}

/// The first step: changes nothing yet.
pub async fn review(State(app): State<App>, headers: HeaderMap, sent: Sent) -> Response {
    let user = match acting(&app, &headers, PATH, &sent, UPDATE).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    if sent.all("was").is_empty() {
        return failed("bad_form").await;
    }
    review_page(&app, &user, differences(&sent), None, (PATH, sent)).await
}

/// `reason`: why `auth` refused these changes. `form`: to send once more when `auth` does not answer.
async fn review_page(
    app: &App,
    user: &User,
    mut changes: Vec<RolePermissionChange>,
    reason: Option<Reason>,
    (action, sent): (&str, Sent),
) -> Response {
    let own = async {
        let request = GetUserRequest {
            user_id: user.id().into(),
        };
        let own = app.auth.get_user(user, request).await?.user;
        Ok(own.unwrap_or_default().role_codes)
    };
    let (matrix, own) = match try_join!(Matrix::load(app, user), own) {
        Ok(found) => found,
        Err(reason) => {
            return match refused(reason, user, action, &sent).await {
                Ok(_) => send_again("accounts", Some(user), action.into(), sent.0).await,
                Err(answer) => answer,
            };
        }
    };
    still_open(&mut changes, &matrix.roles);
    if changes.is_empty() {
        let note = reason.map_or(Note::Same, Note::Refused);
        return matrix_page(user, matrix, note).await;
    }
    let of = Page {
        status: status_of(reason),
        title: t("matrix.confirm.title"),
        section: roles::PATH,
        user: Some(user),
    };
    page(of, move || review_view(&matrix, &own, &changes, reason)).await
}

fn review_view(
    matrix: &Matrix,
    own: &[String],
    changes: &[RolePermissionChange],
    reason: Option<Reason>,
) -> AnyView {
    // Chips with a sign and a word, so nothing depends on a colour.
    let named = |codes: &[String], shape: Icon| {
        if codes.is_empty() {
            return view! { <span class="muted">{tr("diff.none")}</span> }.into_any();
        }
        let row = |code: &String| {
            view! { <li>{icon(shape, 14, "")} <span>{both(permission_name(code))}</span></li> }
        };
        view! { <ul class="signs">{codes.iter().map(row).collect_view()}</ul> }.into_any()
    };
    let members = |change: &RolePermissionChange| {
        let role = matrix.roles.iter().find(|r| r.code == change.role_code);
        role.map(|role| both(number(role.member_count))).into_any()
    };
    let columns = [
        column(t("column.role"), |change: &RolePermissionChange| {
            change.role_code.clone().into_any()
        }),
        column(t("matrix.added"), |change: &RolePermissionChange| {
            named(&change.add_permission_codes, Icon::Add)
        }),
        column(t("matrix.removed"), |change: &RolePermissionChange| {
            named(&change.remove_permission_codes, Icon::Minus)
        }),
        column(t("column.accounts"), members).numeric(),
    ];
    let lost = lost(own, &matrix.roles, changes);
    let warning = (!lost.is_empty()).then(|| {
        let names: Vec<_> = lost.iter().map(|code| permission_name(code)).collect();
        let names = view! {
            <p><b>{both(join(&names, "; "))}</b></p>
            <p>{tr("matrix.own.body")}</p>
        };
        notice("warn", t("matrix.own.title"), names)
    });
    let field = |name: &'static str, role: &str, codes: &[String]| {
        let one = |code: &String| (name, format!("{role} {code}"));
        codes.iter().map(one).collect::<Vec<_>>()
    };
    let fields = changes.iter().flat_map(|change| {
        let role = &change.role_code;
        let mut fields = field("add", role, &change.add_permission_codes);
        fields.extend(field("remove", role, &change.remove_permission_codes));
        fields
    });
    let head = Header {
        above: vec![roles::index_crumb(), (PATH.into(), t("matrix.title"))],
        title: t("matrix.confirm.title"),
        lead: Some(tr("matrix.confirm.intro")),
        ..Default::default()
    };
    view! {
        {header(head)}
        {reason.map(refusal)}
        {warning}
        {table("differences", t("matrix.confirm.title"), &columns, changes)}
        <form class="actions below" method="post" action=APPLY>
            {hidden(fields)}
            {button(Kind::Primary, None, t("matrix.confirm.submit"))}
            {link_button(Kind::Secondary, PATH, None, t("form.cancel"))}
        </form>
    }
    .into_any()
}

/// The changes on the page that was confirmed.
fn confirmed(sent: &Sent) -> Vec<RolePermissionChange> {
    let mut changes: Vec<RolePermissionChange> = Vec::new();
    for (name, value) in &sent.0 {
        let Some((role, permission)) = value.split_once(' ') else {
            continue;
        };
        let at = changes.iter().position(|change| change.role_code == role);
        let at = at.unwrap_or_else(|| {
            changes.push(RolePermissionChange {
                role_code: role.into(),
                ..Default::default()
            });
            changes.len() - 1
        });
        match name.as_str() {
            "add" => changes[at].add_permission_codes.push(permission.into()),
            "remove" => changes[at].remove_permission_codes.push(permission.into()),
            _ => {}
        }
    }
    changes.retain(|change| !is_empty(change));
    changes
}

/// The second step: everything in one call, or nothing.
pub async fn apply(State(app): State<App>, headers: HeaderMap, sent: Sent) -> Response {
    let user = match acting(&app, &headers, APPLY, &sent, UPDATE).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let changes = confirmed(&sent);
    if changes.is_empty() {
        return failed("bad_form").await;
    }
    let request = UpdateRolePermissionsRequest {
        changes: changes.clone(),
    };
    let reason = match app.auth.update_role_permissions(&user, request).await {
        Ok(answer) => {
            let saved = format!("{PATH}?saved={}", answer.users_affected);
            return Redirect::to(&saved).into_response();
        }
        Err(reason) => reason,
    };
    let reason = match refused(reason, &user, APPLY, &sent).await {
        Ok(reason) => reason,
        Err(answer) => return answer,
    };
    review_page(&app, &user, changes, Some(reason), (APPLY, sent)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(pairs: &[(&str, &str)]) -> Sent {
        let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
        Sent(pairs.iter().map(owned).collect())
    }

    fn change(role: &str, add: &[&str], remove: &[&str]) -> RolePermissionChange {
        let owned = |codes: &[&str]| codes.iter().map(|code| (*code).to_owned()).collect();
        RolePermissionChange {
            role_code: role.into(),
            add_permission_codes: owned(add),
            remove_permission_codes: owned(remove),
        }
    }

    fn role(code: &str, permissions: &[&str]) -> Role {
        Role {
            code: code.into(),
            permission_codes: permissions.iter().map(|p| (*p).to_owned()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn only_what_somebody_changed_is_a_difference() {
        let form = sent(&[
            ("was", "editor a.view a.update"),
            ("was", "viewer a.view"),
            ("was", "empty"),
            ("box", "editor a.view"),
            ("box", "editor b.view"),
            ("box", "viewer a.view"),
            // No `was`: its boxes could not be changed on the page.
            ("box", "owner a.view"),
        ]);
        let found = differences(&form);
        assert_eq!(found, [change("editor", &["b.view"], &["a.update"])]);
        assert!(differences(&sent(&[("was", "empty")])).is_empty());
        let form = sent(&[("was", "empty"), ("box", "empty a.view")]);
        assert_eq!(differences(&form), [change("empty", &["a.view"], &[])]);
    }

    #[test]
    fn what_is_so_already_is_left_out() {
        let roles = [role("editor", &["a.view"])];
        let mut changes = vec![
            change("editor", &["a.view", "b.view"], &["a.update"]),
            change("gone", &["a.view"], &[]),
        ];
        still_open(&mut changes, &roles);
        let gone = change("gone", &["a.view"], &[]);
        assert_eq!(changes, [change("editor", &["b.view"], &[]), gone]);
    }

    #[test]
    fn a_right_is_lost_only_when_no_other_role_gives_it() {
        let roles = [
            role("a", &["x.view", "y.view"]),
            role("b", &["y.view"]),
            role("c", &[]),
        ];
        let changes = [change("a", &[], &["x.view", "y.view"])];
        let own = |codes: &[&str]| -> Vec<String> {
            let own: Vec<_> = codes.iter().map(|code| (*code).to_owned()).collect();
            lost(&own, &roles, &changes).into_iter().collect()
        };
        assert_eq!(own(&["a"]), ["x.view", "y.view"]);
        assert_eq!(own(&["a", "b"]), ["x.view"]);
        assert!(own(&["b"]).is_empty());
        let moved = [change("a", &[], &["x.view"]), change("c", &["x.view"], &[])];
        assert!(lost(&["a".into(), "c".into()], &roles, &moved).is_empty());
    }

    #[test]
    fn the_confirmed_changes_are_read_back() {
        let form = sent(&[
            ("add", "editor a.view"),
            ("remove", "editor b.view"),
            ("remove", "viewer b.view"),
            ("add", "broken"),
            ("other", "x y"),
        ]);
        let expected = [
            change("editor", &["a.view"], &["b.view"]),
            change("viewer", &[], &["b.view"]),
        ];
        assert_eq!(confirmed(&form), expected);
    }
}
