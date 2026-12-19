//! Publishing, the list of releases, their differences, and restoring one.

use std::collections::HashMap;

use axum::{
    Form,
    extract::{
        Path, Query, State,
        rejection::{FormRejection, PathRejection},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use leptos::prelude::*;
use serde::Deserialize;
use time::Date;

use super::{
    Page,
    changes::{Changes, changes_view, compare, problem_links},
    documents::{Site, from_release, path_of, review_link},
    failed, notice, page,
    page::{chip, forbidden, no_access, send_again},
    table::{List, ListState, Sort, column, list as list_of, when, who},
};
use crate::{
    App, answer, attempt,
    auth::{NoUser, Reason, SignedIn, User},
    content::{Body, Localized, to_bundle},
    i18n::{kilobytes, moment, t, tr},
    icons::Icon,
    islands::both,
    push,
    store::{self, Error, Release, ReleaseSort, Seen},
    validate::{Problem, today},
};

type Documents = Vec<(&'static str, Body)>;

const PATH: &str = "/admin/releases";
const PERMISSION: &str = "releases.view";

impl Sort for ReleaseSort {
    const ALL: &'static [(&'static str, Self)] = &[
        ("number", Self::Number),
        ("published", Self::Published),
        ("author", Self::Author),
        ("size", Self::Size),
    ];
    const DEFAULT: (Self, bool) = (Self::Number, true);
}

fn release_path(id: i32) -> String {
    format!("{PATH}/{id}")
}

fn name(id: i32) -> Localized {
    t("releases.name").with("n", id)
}

/// The user of a form, or the page that answers instead: with the fields, to send them again when that can help.
async fn sender(
    app: &App,
    headers: &HeaderMap,
    action: &str,
    fields: &[(&'static str, String)],
) -> Result<User, Response> {
    match app.auth.user(headers).await {
        Ok(user) => Ok(user),
        Err(NoUser::SignedOut) => {
            Err(send_again("session", None, action.into(), fields.into()).await)
        }
        Err(NoUser::Unavailable) => {
            Err(send_again("auth", None, action.into(), fields.into()).await)
        }
    }
}

/// `auth` did not say yes.
async fn refused(
    reason: Reason,
    user: &User,
    action: &str,
    fields: Vec<(&'static str, String)>,
) -> Response {
    match reason {
        Reason::PermissionDenied => forbidden(user).await,
        Reason::Unauthenticated | Reason::SessionEnded => {
            send_again("session", None, action.into(), fields).await
        }
        _ => send_again("auth", Some(user), action.into(), fields).await,
    }
}

pub async fn review(State(app): State<App>, SignedIn(user): SignedIn) -> Response {
    if !user.can(PERMISSION) {
        return no_access(&user, PERMISSION).await;
    }
    review_page(&app, &user, StatusCode::OK).await
}

/// With `CONFLICT`, the page also says that nothing was published because something changed.
async fn review_page(app: &App, user: &User, status: StatusCode) -> Response {
    let site = match Site::load(app).await {
        Ok(site) => site,
        Err(failure) => return failure,
    };
    let of = Page {
        status,
        title: t("publish.title"),
        section: PATH,
        user: Some(user),
    };
    let may_publish = user.can("releases.publish");
    page(of, move || review_view(site, may_publish, status, today())).await
}

fn review_view(site: Site, may_publish: bool, status: StatusCode, today: Date) -> AnyView {
    let latest = site.latest.as_ref().map_or(0, |(release, _)| release.id);
    let next = latest + 1;
    let moved = (status == StatusCode::CONFLICT).then(|| notice("warn", t("publish.moved"), ()));
    let action = match (to_bundle(&site.drafts, today), may_publish) {
        _ if site.changes.is_empty() => {
            notice("info", t("publish.same").with("n", latest), ()).into_any()
        }
        (Err(problems), _) => blocked(&problems).into_any(),
        (Ok(_), false) => notice("info", t("publish.not_allowed"), ()).into_any(),
        (Ok(bundle), true) => {
            let seen = Seen::new(latest, &bundle);
            view! {
                <form class="panel confirm" method="post" action="/admin/publish">
                    <input type="hidden" name="latest" value=seen.latest />
                    <input type="hidden" name="sha256" value=seen.sha256 />
                    <label class="check">
                        <input type="checkbox" name="confirmed" value="yes" required />
                        <span>{tr("publish.confirm")}</span>
                    </label>
                    <button class="btn btn-primary">{both(t("publish.submit").with("n", next))}</button>
                </form>
            }
            .into_any()
        }
    };
    let (heading, old) = match latest {
        0 => (t("publish.first"), t("diff.none")),
        id => (t("publish.changes").with("n", id), name(id)),
    };
    let changes = (!site.changes.is_empty()).then(|| {
        view! {
            <h2>{both(heading)}</h2>
            {changes_view(site.changes, old, t("publish.draft"))}
        }
    });
    view! {
        <p class="back"><a href=PATH>{tr("back.releases")}</a></p>
        <h1>{tr("publish.title")}</h1>
        <p class="muted">{both(t("publish.intro").with("n", next))}</p>
        {moved}
        {action}
        {changes}
    }
    .into_any()
}

fn blocked(problems: &[Problem]) -> AnyView {
    let mut documents: Vec<&str> = problems.iter().map(|p| p.document.as_str()).collect();
    documents.dedup();
    let lists = documents.into_iter().map(|document| {
        let of_document = problems.iter().filter(|p| p.document == document);
        let of_document: Vec<_> = of_document.cloned().collect();
        view! {
            <h3>{tr(&format!("document.{document}"))}</h3>
            {problem_links(&of_document, &format!("{}/edit", path_of(document)))}
        }
    });
    let lists = lists.collect_view();
    let body = view! { <p>{tr("publish.blocked.body")}</p> {lists} };
    notice(
        "crit",
        t("publish.blocked.title").with("n", problems.len()),
        body,
    )
}

#[derive(Deserialize)]
pub struct PublishForm {
    latest: i32,
    sha256: String,
    #[serde(rename = "confirmed")]
    _confirmed: String,
}

pub async fn publish(
    State(app): State<App>,
    headers: HeaderMap,
    form: Result<Form<PublishForm>, FormRejection>,
) -> Response {
    let Ok(Form(form)) = form else {
        return failed("bad_form").await;
    };
    let action = "/admin/publish";
    let fields = vec![
        ("latest", form.latest.to_string()),
        ("sha256", form.sha256.clone()),
        ("confirmed", "yes".into()),
    ];
    let user = match sender(&app, &headers, action, &fields).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let publisher = match app.auth.publisher(&user).await {
        Ok(publisher) => publisher,
        Err(reason) => return refused(reason, &user, action, fields).await,
    };
    let seen = Seen {
        latest: form.latest,
        sha256: form.sha256,
    };
    match attempt(store::publish(&app.pool, Some(&seen), &publisher)).await {
        Some(Ok(id)) => {
            tracing::info!(release = id, login = publisher.login(), "published");
            push::start(&app, id);
            Redirect::to(&format!("/admin/releases?published={id}")).into_response()
        }
        // `Invalid` too: the drafts were valid when the button was there.
        Some(Err(_)) => review_page(&app, &user, StatusCode::CONFLICT).await,
        None => failed("unavailable").await,
    }
}

pub async fn list(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !user.can(PERMISSION) {
        return no_access(&user, PERMISSION).await;
    }
    let mut state = ListState::read(PATH, &query, &[]);
    let load = async {
        let latest = store::latest_id(&app.pool).await?;
        let rows = store::list_releases(&app.pool, state.slice(latest)).await?;
        Ok((latest, rows))
    };
    let Some((latest, rows)) = answer(load).await else {
        return failed("unavailable").await;
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("title.releases"),
        section: PATH,
        user: Some(&user),
    };
    // Only about the release that is the latest, so an old address says nothing wrong.
    let is_latest = |name: &str| query.get(name).is_some_and(|id| *id == latest.to_string());
    let done = if is_latest("published") {
        Some(t("releases.published").with("n", latest))
    } else if is_latest("restored") {
        Some(t("releases.restored").with("n", latest))
    } else {
        None
    };
    let pushes = app.pusher.is_some();
    page(of, move || list_view(&state, rows, latest, pushes, done)).await
}

/// Whether the release reached `web`. `pushes`: this cms has a key for that.
fn in_web(release: &Release, latest: i32, pushes: bool) -> AnyView {
    match release.pushed_at {
        Some(_) => chip("ok", Icon::Ok, t("web.yes")),
        // A later release went instead, or the push failed.
        None if release.id < latest => chip("neutral", Icon::Minus, t("web.no")),
        None if pushes => chip("warn", Icon::Alert, t("web.not_yet")),
        None => chip("neutral", Icon::Minus, t("web.stored")),
    }
}

fn list_view(
    state: &ListState<ReleaseSort>,
    rows: Vec<Release>,
    latest: i32,
    pushes: bool,
    done: Option<Localized>,
) -> AnyView {
    let on_the_way = pushes && rows.iter().any(|r| r.id == latest && r.pushed_at.is_none());
    let done = done.map(|done| {
        let wait = on_the_way.then(|| view! { <p>{tr("web.on_the_way")}</p> });
        notice("ok", done, wait)
    });
    let intro = match pushes {
        true => tr("releases.intro"),
        false => tr("releases.intro_stored"),
    };
    let number = |release: &Release| {
        let is_latest = release.id == latest;
        view! {
            <span class="chips">
                <a href=release_path(release.id)>{both(name(release.id))}</a>
                {is_latest.then(|| chip("info", Icon::Package, t("status.latest")))}
            </span>
        }
        .into_any()
    };
    let columns = vec![
        state.column(t("column.release"), ReleaseSort::Number, number),
        state.column(
            t("column.published"),
            ReleaseSort::Published,
            |release: &Release| when(release.published_at),
        ),
        state.column(
            t("column.author"),
            ReleaseSort::Author,
            |release: &Release| who(&release.author),
        ),
        column(t("column.web"), |release: &Release| {
            in_web(release, latest, pushes)
        }),
        state
            .column(t("column.size"), ReleaseSort::Size, |release: &Release| {
                both(kilobytes(release.size))
            })
            .numeric(),
        column(t("column.sha256"), |release: &Release| {
            view! { <code title=release.sha256.clone()>{short(&release.sha256)}</code> }.into_any()
        }),
    ];
    let all = List {
        caption: t("title.releases"),
        columns,
        rows,
        total: latest,
        filters: None,
        empty: t("releases.none"),
    };
    view! {
        <div class="title-row">
            <div>
                <h1>{tr("title.releases")}</h1>
                <p class="muted">{intro}</p>
            </div>
            {review_link()}
        </div>
        {done}
        {list_of(state, all)}
    }
    .into_any()
}

fn short(sha256: &str) -> String {
    sha256.chars().take(12).collect()
}

/// What the pages about one release need.
struct OneRelease {
    release: Release,
    documents: Documents,
    /// The number of the one before; 0 for the first.
    previous: i32,
    latest: i32,
}

impl OneRelease {
    async fn load(app: &App, id: Result<Path<i32>, PathRejection>) -> Result<Self, Response> {
        let Ok(Path(id)) = id else {
            return Err(failed("not_found").await);
        };
        let load = async {
            let release = store::release_info(&app.pool, id).await?;
            Ok((release, store::latest_id(&app.pool).await?))
        };
        let (release, latest) = match answer(load).await {
            Some((Some(release), latest)) => (release, latest),
            Some((None, _)) => return Err(failed("not_found").await),
            None => return Err(failed("unavailable").await),
        };
        Ok(Self {
            release,
            documents: documents_of(app, id).await?,
            previous: id - 1,
            latest,
        })
    }

    fn meta(&self) -> Localized {
        t("releases.meta")
            .with("time", moment(self.release.published_at))
            .with("author", self.release.author.as_str())
            .with("size", kilobytes(self.release.size))
            .with("hash", short(&self.release.sha256).as_str())
    }

    /// Whether it reached `web`, when, and with which commit.
    fn web(&self, pushes: bool) -> AnyView {
        let release = &self.release;
        let detail = release.pushed_at.map(|at| {
            let commit = match &release.commit_sha {
                Some(sha) => {
                    let href = format!("https://github.com/{}/commit/{sha}", push::REPO);
                    view! { <a href=href>{tr("web.commit")} " " {sha.chars().take(7).collect::<String>()}</a> }
                        .into_any()
                }
                None => tr("web.same"),
            };
            view! { <span class="muted num">{both(moment(at))}</span> {commit} }
        });
        view! { <p class="state">{in_web(release, self.latest, pushes)} {detail}</p> }.into_any()
    }
}

async fn documents_of(app: &App, id: i32) -> Result<Documents, Response> {
    match answer(store::release(&app.pool, id)).await {
        Some(Some(bundle)) => from_release(&bundle).await,
        Some(None) => Err(failed("not_found").await),
        None => Err(failed("unavailable").await),
    }
}

async fn drafts(app: &App) -> Result<Documents, Response> {
    match answer(store::load_drafts(&app.pool)).await {
        Some(drafts) => Ok(drafts.into_iter().map(|d| (d.document, d.body)).collect()),
        None => Err(failed("unavailable").await),
    }
}

pub async fn show(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    id: Result<Path<i32>, PathRejection>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !user.can(PERMISSION) {
        return no_access(&user, PERMISSION).await;
    }
    let one = match OneRelease::load(&app, id).await {
        Ok(one) => one,
        Err(failure) => return failure,
    };
    let with_drafts = query
        .get("against")
        .is_some_and(|against| against == "drafts");
    let changes = if with_drafts {
        drafts(&app)
            .await
            .map(|drafts| Some(compare(&one.documents, &drafts)))
    } else if one.previous > 0 {
        let previous = documents_of(&app, one.previous).await;
        previous.map(|previous| Some(compare(&previous, &one.documents)))
    } else {
        Ok(None)
    };
    let changes = match changes {
        Ok(changes) => changes,
        Err(failure) => return failure,
    };
    let of = Page {
        status: StatusCode::OK,
        title: name(one.release.id),
        section: PATH,
        user: Some(&user),
    };
    let may_restore = user.can("releases.restore");
    let pushes = app.pusher.is_some();
    page(of, move || {
        let web = one.web(pushes);
        show_view(one, web, changes, with_drafts, may_restore)
    })
    .await
}

fn show_view(
    one: OneRelease,
    web: AnyView,
    changes: Option<Changes>,
    with_drafts: bool,
    may_restore: bool,
) -> AnyView {
    let id = one.release.id;
    let path = release_path(id);
    let restore = if may_restore {
        view! { <a class="btn" href=format!("{path}/restore")>{tr("restore.open")}</a> }.into_any()
    } else {
        view! { <p class="muted">{tr("restore.not_allowed")}</p> }.into_any()
    };
    let (old, new) = match with_drafts {
        true => (name(id), t("publish.draft")),
        false => (name(one.previous), name(id)),
    };
    let against = |drafts: bool, href: String, text: Localized| {
        let current = (drafts == with_drafts).then_some("true");
        view! { <a href=href aria-current=current>{both(text)}</a> }
    };
    let previous = (one.previous > 0).then(|| {
        let text = t("releases.against_previous").with("n", name(one.previous));
        against(false, path.clone(), text)
    });
    let meta = one.meta();
    view! {
        <p class="back"><a href=PATH>{tr("back.releases")}</a></p>
        <div class="title-row">
            <div>
                <h1>{both(name(id))}</h1>
                <p class="muted num">{both(meta)}</p>
                {web}
            </div>
            {restore}
        </div>
        <nav class="against" aria-labelledby="against-name">
            <span id="against-name" class="muted">{tr("releases.against")}</span>
            {previous}
            {against(true, format!("{path}?against=drafts"), t("releases.against_drafts"))}
        </nav>
        {match changes {
            None => view! { <p class="panel">{tr("releases.first")}</p> }.into_any(),
            Some(changes) if changes.is_empty() => {
                view! { <p class="panel">{tr("releases.no_changes")}</p> }.into_any()
            }
            Some(changes) => changes_view(changes, old, new).into_any(),
        }}
    }
    .into_any()
}

pub async fn confirm_restore(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    id: Result<Path<i32>, PathRejection>,
) -> Response {
    if !user.can(PERMISSION) {
        return no_access(&user, PERMISSION).await;
    }
    restore_page(&app, &user, id, StatusCode::OK, None).await
}

async fn restore_page(
    app: &App,
    user: &User,
    id: Result<Path<i32>, PathRejection>,
    status: StatusCode,
    refused: Option<Error>,
) -> Response {
    let loaded = async {
        let one = OneRelease::load(app, id).await?;
        let drafts = drafts(app).await?;
        Ok::<_, Response>((one, drafts))
    };
    let (one, drafts) = match loaded.await {
        Ok(loaded) => loaded,
        Err(failure) => return failure,
    };
    let of = Page {
        status,
        title: t("restore.title").with("n", one.release.id),
        section: PATH,
        user: Some(user),
    };
    let may_restore = user.can("releases.restore");
    page(of, move || restore_view(one, &drafts, may_restore, refused)).await
}

fn restore_view(
    one: OneRelease,
    drafts: &Documents,
    may_restore: bool,
    refused: Option<Error>,
) -> AnyView {
    let (id, next) = (one.release.id, one.latest + 1);
    let changes = compare(drafts, &one.documents);
    let refused = refused.map(|refused| match refused {
        Error::Invalid(problems) => {
            let problems = problem_links(&problems, &release_path(id));
            notice("crit", t("restore.invalid"), problems).into_any()
        }
        _ => notice("warn", t("restore.moved"), ()).into_any(),
    });
    let warning = match changes.is_empty() {
        true => t("restore.same"),
        false => t("restore.warning"),
    };
    let warning = warning.with("n", id).with("next", next);
    let action = match may_restore {
        false => notice("info", t("restore.not_allowed"), ()).into_any(),
        true => {
            let form = view! {
                <form class="confirm" method="post" action=format!("{}/restore", release_path(id))>
                    <input type="hidden" name="latest" value=one.latest />
                    <button class="btn btn-primary">{both(t("restore.submit").with("next", next))}</button>
                    <a class="btn" href=release_path(id)>{tr("restore.cancel")}</a>
                </form>
            };
            notice("warn", warning, form).into_any()
        }
    };
    let meta = one.meta();
    view! {
        <p class="back"><a href=PATH>{tr("back.releases")}</a></p>
        <h1>{both(t("restore.title").with("n", id))}</h1>
        <p class="muted num">{both(meta)}</p>
        {refused}
        {action}
        {(!changes.is_empty()).then(|| changes_view(changes, t("publish.draft"), name(id)))}
    }
    .into_any()
}

#[derive(Deserialize)]
pub struct RestoreForm {
    latest: i32,
}

pub async fn restore(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<i32>, PathRejection>,
    form: Result<Form<RestoreForm>, FormRejection>,
) -> Response {
    let (Ok(Path(number)), Ok(Form(form))) = (&id, form) else {
        return failed("bad_form").await;
    };
    let action = format!("{}/restore", release_path(*number));
    let fields = vec![("latest", form.latest.to_string())];
    let user = match sender(&app, &headers, &action, &fields).await {
        Ok(user) => user,
        Err(answer) => return answer,
    };
    let restorer = match app.auth.restorer(&user).await {
        Ok(restorer) => restorer,
        Err(reason) => return refused(reason, &user, &action, fields).await,
    };
    match attempt(store::restore(
        &app.pool,
        *number,
        Some(form.latest),
        &restorer,
    ))
    .await
    {
        Some(Ok(new)) => {
            let login = restorer.login();
            tracing::info!(release = new, restored = number, login, "restored");
            push::start(&app, new);
            Redirect::to(&format!("/admin/releases?restored={new}")).into_response()
        }
        Some(Err(refused)) => {
            let status = StatusCode::CONFLICT;
            restore_page(&app, &user, id, status, Some(refused)).await
        }
        None => failed("unavailable").await,
    }
}
