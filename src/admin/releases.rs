//! Publishing, the list of releases, their differences, and restoring one.

use std::{collections::HashMap, time::Duration};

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
use tokio::task::spawn_blocking;
use ureq::Agent;

use super::{
    Page,
    accounts::question,
    changes::{Changes, changes_view, compare, problem_links},
    documents::{Site, from_release, path_of, review_link},
    failed, page,
    page::{forbidden, no_access, send_again, sender},
    table::{List, ListState, Sort, column, list as list_of, menu_column, when, who},
    ui::{Header, Item, Kind, asking_link, button, chip, empty, header, hidden, notice, toast},
};
use crate::{
    App, answer, attempt,
    auth::{Reason, SignedIn, User},
    content::{Localized, to_bundle},
    i18n::{author, kilobytes, moment, t, tr},
    icons::Icon,
    islands::both,
    push,
    store::{self, Error, Release, ReleaseSort, Seen},
    upgrade::Documents,
    validate::{Problem, today},
};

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

fn index_crumb() -> (String, Localized) {
    (PATH.into(), t("title.releases"))
}

fn name(id: i32) -> Localized {
    t("releases.name").with("n", id)
}

/// `auth` did not say yes.
pub async fn refused(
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
    let actor = user.clone();
    page(of, move || review_view(site, &actor, status, today())).await
}

fn review_view(site: Site, user: &User, status: StatusCode, today: Date) -> AnyView {
    let latest = site.latest.as_ref().map_or(0, |(release, _)| release.id);
    let next = latest + 1;
    let moved = (status == StatusCode::CONFLICT).then(|| notice("warn", t("publish.moved"), ()));
    let action = match (to_bundle(&site.drafts, today), user.can("releases.publish")) {
        _ if site.changes.is_empty() && !site.is_earlier => {
            notice("info", t("publish.same").with("n", latest), ()).into_any()
        }
        (Err(problems), _) => blocked(user, &problems),
        (Ok(_), false) => notice("info", t("publish.not_allowed"), ()).into_any(),
        (Ok(bundle), true) => {
            let seen = Seen::new(latest, &bundle);
            let submit = t("publish.submit").with("n", next);
            view! {
                <form class="card confirm" id="publish" method="post" action="/admin/publish">
                    {hidden([("latest", seen.latest.to_string()), ("sha256", seen.sha256)])}
                    <label class="check not-live">
                        <input type="checkbox" name="confirmed" value="yes" required />
                        <span>{tr("publish.confirm")}</span>
                    </label>
                    <p class="only-live">{tr("publish.check")}</p>
                    <button class="btn btn-primary" data-dialog="publish-ask">{both(submit.clone())}</button>
                </form>
                // With scripts the button above only opens this one, and its button sends the form.
                <dialog class="dialog" id="publish-ask" aria-labelledby="publish-title">
                    <h2 id="publish-title">{both(t("publish.ask").with("n", next))}</h2>
                    <p>{both(t("publish.intro").with("n", next))}</p>
                    <div class="actions">
                        <button type="button" class="btn" data-close="">{tr("form.cancel")}</button>
                        <button class="btn btn-primary" form="publish" name="confirmed" value="yes" formnovalidate>
                            {both(submit)}
                        </button>
                    </div>
                </dialog>
            }
            .into_any()
        }
    };
    let earlier = site
        .is_earlier
        .then(|| notice("warn", t("publish.earlier").with("n", latest), ()));
    let (heading, old) = match latest {
        0 => (t("publish.first"), t("diff.none")),
        id => (t("publish.changes").with("n", id), name(id)),
    };
    let changes = (!site.changes.is_empty() || site.is_earlier)
        .then(|| changes_for(user, site.changes, old, t("publish.draft")));
    let head = Header {
        above: vec![index_crumb()],
        title: t("publish.title"),
        lead: Some(both(t("publish.intro").with("n", next))),
        ..Default::default()
    };
    view! {
        {header(head)}
        {moved}
        {earlier}
        {action}
        {changes.map(|changes| view! { <h2>{both(heading)}</h2> {changes} })}
    }
    .into_any()
}

/// The changes of the documents that this person may view, and a word about the others.
fn changes_for(user: &User, changes: Changes, old: Localized, new: Localized) -> AnyView {
    let all = changes.len();
    let seen: Changes = changes
        .into_iter()
        .filter(|(document, _)| user.can_view(document))
        .collect();
    let left_out = (seen.len() < all).then(left_out);
    let seen = match (seen.is_empty(), &left_out) {
        (false, _) => Some(changes_view(seen, old, new)),
        (true, None) => Some(empty(t("releases.no_changes"), None)),
        (true, Some(_)) => None,
    };
    view! { {left_out} {seen} }.into_any()
}

/// As `changes_for`. A problem can quote the text that has it.
fn problems_for(user: &User, problems: &[Problem]) -> (Vec<Problem>, Option<AnyView>) {
    let seen = problems.iter().filter(|p| user.can_view(&p.document));
    let seen: Vec<_> = seen.cloned().collect();
    let left_out = (seen.len() < problems.len()).then(left_out);
    (seen, left_out)
}

fn left_out() -> AnyView {
    notice("info", t("releases.left_out"), ()).into_any()
}

fn blocked(user: &User, problems: &[Problem]) -> AnyView {
    let count = problems.len();
    let (problems, left_out) = problems_for(user, problems);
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
    let body = view! { <p>{tr("publish.blocked.body")}</p> {lists} {left_out} };
    notice("crit", t("publish.blocked.title").with("n", count), body)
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
    let (loaded, served) = tokio::join!(answer(load), shown(&app));
    let Some((latest, rows)) = loaded else {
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
    let may = (app.pusher.is_some(), user.can("releases.restore"));
    page(of, move || {
        list_view(&state, rows, latest, may, done, served)
    })
    .await
}

/// The sha256 of the release that the landing page shows (ADR 0016): `None` without `CMS_WEB_URL`, `Some(None)` when
/// it does not answer.
async fn shown(app: &App) -> Option<Option<String>> {
    let url = format!("{}/bundle.sha256", app.config.web_url.as_ref()?);
    let ask = spawn_blocking(move || {
        let agent = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(1)))
            .max_redirects(0)
            .user_agent("mrt3d-sim-cms")
            .build();
        let mut response = Agent::from(agent).get(&url).call().ok()?;
        let body = response.body_mut().with_config().limit(128);
        let text = body.read_to_string().ok()?;
        let sha = text.trim();
        let is_sha = sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit());
        is_sha.then(|| sha.to_ascii_lowercase())
    });
    Some(ask.await.ok().flatten())
}

/// Whether the release reached `web`, and whether the site shows it. `pushes`: this cms has a key for that.
fn in_web(release: &Release, latest: i32, pushes: bool, served: Option<&str>) -> AnyView {
    // A release restored with the same bytes as an older one shows both: the site has the content of each.
    match served {
        Some(sha) if sha == release.sha256 => return chip("ok", Icon::Monitor, t("web.live")),
        Some(_) if release.id == latest => return chip("warn", Icon::Alert, t("web.not_live")),
        // An older one that did not go to GitHub: "did not arrive" would be wrong, it may have been live before.
        Some(_) if release.pushed_at.is_none() => {
            return chip("neutral", Icon::Minus, t("web.off"));
        }
        _ => {}
    }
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
    (pushes, may_restore): (bool, bool),
    done: Option<Localized>,
    served: Option<Option<String>>,
) -> AnyView {
    let is_latest = |r: &&Release| r.id == latest;
    let wait = match &served {
        Some(None) => Some(notice("warn", t("web.silent"), ())),
        Some(Some(sha)) => {
            let coming = rows
                .iter()
                .find(is_latest)
                .is_some_and(|r| r.sha256 != *sha);
            (done.is_some() && coming).then(|| notice("info", t("web.going_live"), ()))
        }
        None => {
            let coming = pushes
                && rows
                    .iter()
                    .find(is_latest)
                    .is_some_and(|r| r.pushed_at.is_none());
            (done.is_some() && coming).then(|| notice("info", t("web.on_the_way"), ()))
        }
    };
    let intro = match pushes || served.is_some() {
        true => tr("releases.intro"),
        false => tr("releases.intro_stored"),
    };
    let served = served.flatten();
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
        column(t("column.web"), move |release: &Release| {
            in_web(release, latest, pushes, served.as_deref())
        }),
        state
            .column(t("column.size"), ReleaseSort::Size, |release: &Release| {
                both(kilobytes(release.size))
            })
            .numeric(),
        column(t("column.sha256"), |release: &Release| {
            view! { <code title=release.sha256.clone()>{short(&release.sha256)}</code> }.into_any()
        }),
        menu_column(
            |release: &Release| name(release.id),
            |release| {
                let path = release_path(release.id);
                let compare = Item {
                    href: format!("{path}?against=drafts"),
                    shape: Icon::Sort,
                    label: t("releases.compare_drafts"),
                    asks: false,
                    danger: false,
                };
                let restore = may_restore.then(|| Item {
                    href: format!("{path}/restore"),
                    shape: Icon::History,
                    label: t("restore.open"),
                    asks: true,
                    danger: false,
                });
                [compare].into_iter().chain(restore).collect()
            },
        ),
    ];
    let all = List {
        caption: t("title.releases"),
        columns,
        rows,
        total: latest,
        filters: None,
        empty: t("releases.none"),
        first: None,
    };
    let head = Header {
        title: t("title.releases"),
        lead: Some(intro),
        actions: Some(review_link()),
        ..Default::default()
    };
    view! {
        {header(head)}
        {done.map(toast)}
        {wait}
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
    drafts: Documents,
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
            let drafts = store::draft_documents(&app.pool).await?;
            Ok((release, store::latest_id(&app.pool).await?, drafts))
        };
        let (release, latest, drafts) = match answer(load).await {
            Some((Some(release), latest, drafts)) => (release, latest, drafts),
            Some((None, ..)) => return Err(failed("not_found").await),
            None => return Err(failed("unavailable").await),
        };
        Ok(Self {
            release,
            documents: documents_of(app, id, &drafts).await?,
            drafts,
            previous: id - 1,
            latest,
        })
    }

    fn meta(&self) -> Localized {
        t("releases.meta")
            .with("time", moment(self.release.published_at))
            .with("author", author(&self.release.author))
            .with("size", kilobytes(self.release.size))
            .with("hash", short(&self.release.sha256).as_str())
    }

    /// Whether it reached `web`, when, and with which commit.
    fn web(&self, pushes: bool, served: Option<&str>) -> AnyView {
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
        let state = in_web(release, self.latest, pushes, served);
        view! { <p class="state">{state} {detail}</p> }.into_any()
    }
}

async fn documents_of(app: &App, id: i32, drafts: &Documents) -> Result<Documents, Response> {
    match answer(store::release(&app.pool, id)).await {
        Some(Some(bundle)) => from_release(&bundle, drafts).await,
        Some(None) => Err(failed("not_found").await),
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
        Some(compare(&one.documents, &one.drafts))
    } else if one.previous > 0 {
        match documents_of(&app, one.previous, &one.drafts).await {
            Ok(previous) => Some(compare(&previous, &one.documents)),
            Err(failure) => return failure,
        }
    } else {
        None
    };
    let of = Page {
        status: StatusCode::OK,
        title: name(one.release.id),
        section: PATH,
        user: Some(&user),
    };
    let actor = user.clone();
    let pushes = app.pusher.is_some();
    let served = shown(&app).await.flatten();
    page(of, move || {
        let web = one.web(pushes, served.as_deref());
        show_view(one, web, changes, with_drafts, &actor)
    })
    .await
}

fn show_view(
    one: OneRelease,
    web: AnyView,
    changes: Option<Changes>,
    with_drafts: bool,
    user: &User,
) -> AnyView {
    let may_restore = user.can("releases.restore");
    let id = one.release.id;
    let path = release_path(id);
    let restore = may_restore.then(|| {
        let href = format!("{path}/restore");
        asking_link(Kind::Secondary, href, t("restore.open"))
    });
    let refused = (!may_restore).then(|| view! { <p>{tr("restore.not_allowed")}</p> });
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
    let lead = view! { <p class="num">{both(one.meta())}</p> {web} {refused} };
    let head = Header {
        above: vec![index_crumb()],
        title: name(id),
        lead: Some(lead.into_any()),
        actions: restore,
        ..Default::default()
    };
    view! {
        {header(head)}
        <nav class="against" aria-labelledby="against-name">
            <span id="against-name" class="muted">{tr("releases.against")}</span>
            {previous}
            {against(true, format!("{path}?against=drafts"), t("releases.against_drafts"))}
        </nav>
        {match changes {
            None => empty(t("releases.first"), None),
            Some(changes) => changes_for(user, changes, old, new),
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
    let one = match OneRelease::load(app, id).await {
        Ok(one) => one,
        Err(failure) => return failure,
    };
    let of = Page {
        status,
        title: t("restore.title").with("n", one.release.id),
        section: PATH,
        user: Some(user),
    };
    let actor = user.clone();
    page(of, move || restore_view(one, &actor, refused)).await
}

fn restore_view(one: OneRelease, user: &User, refused: Option<Error>) -> AnyView {
    let (id, next) = (one.release.id, one.latest + 1);
    let changes = compare(&one.drafts, &one.documents);
    let refused = refused.map(|refused| match refused {
        Error::Invalid(problems) => {
            let (problems, left_out) = problems_for(user, &problems);
            let problems = problem_links(&problems, &release_path(id));
            notice(
                "crit",
                t("restore.invalid"),
                view! { {problems} {left_out} },
            )
            .into_any()
        }
        _ => notice("warn", t("restore.moved"), ()).into_any(),
    });
    let warning = match changes.is_empty() {
        true => t("restore.same"),
        false => t("restore.warning"),
    };
    let warning = warning.with("n", id).with("next", next);
    let action = match user.can("releases.restore") {
        false => notice("info", t("restore.not_allowed"), ()).into_any(),
        true => {
            let action = format!("{}/restore", release_path(id));
            let text = view! {
                <p>{both(warning)}</p>
                {(!changes.is_empty()).then(|| view! {
                    <p class="on-page">{tr("restore.below")}</p>
                    <p class="in-dialog"><a href=action.clone()>{tr("restore.look")}</a></p>
                })}
            };
            let form = view! {
                <form method="post" action=action.clone()>
                    {hidden([("latest", one.latest.to_string())])}
                    {button(Kind::Primary, None, t("restore.submit").with("next", next))}
                </form>
            };
            question(text.into_any(), release_path(id), form.into_any())
        }
    };
    let head = Header {
        above: vec![index_crumb(), (release_path(id), name(id))],
        title: t("restore.title").with("n", id),
        lead: Some(view! { <p class="num">{both(one.meta())}</p> }.into_any()),
        ..Default::default()
    };
    view! {
        {header(head)}
        {refused}
        {action}
        {(!changes.is_empty()).then(|| changes_for(user, changes, t("publish.draft"), name(id)))}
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
