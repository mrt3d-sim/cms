//! What every page has: head, header, disclaimer, and the headers of the response.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{
        HeaderValue, StatusCode,
        header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS},
    },
    middleware::{self, Next},
    response::Response,
};
use leptos::{nonce::use_nonce, prelude::*};
use leptos_axum::ResponseOptions;
use time::OffsetDateTime;

use crate::{
    App,
    auth::User,
    config::Config,
    content::{DOCUMENTS, Localized},
    i18n::{same, t, tr},
    icons::{Icon, icon},
    islands::{Choice, Pref, PrefMenu, Session, both},
};

tokio::task_local! {
    /// Every page links to `auth`, also those for a failure deep in a handler.
    static CONFIG: Arc<Config>;
}

/// Middleware: needed by everything that answers with a page.
pub async fn with_config(State(app): State<App>, request: Request, next: Next) -> Response {
    CONFIG.scope(app.config, next.run(request)).await
}

static OPTIONS: LazyLock<LeptosOptions> = LazyLock::new(|| options("unused"));

fn options(site: &str) -> LeptosOptions {
    LeptosOptions::builder()
        .output_name("cms")
        .site_root(site.to_owned())
        .build()
}

/// The files in `<site>/pkg`: styles, fonts, pictures and the WASM. Their names have no hash, so a browser asks each
/// time whether it still has the right one.
pub fn assets(site: &str) -> Router<App> {
    let options = options(site);
    Router::new()
        .route_service(
            &leptos_axum::site_pkg_dir_service_route_path(&options),
            leptos_axum::site_pkg_dir_service(&options),
        )
        .route_layer(middleware::from_fn(async |request: Request, next: Next| {
            let mut response = next.run(request).await;
            let headers = response.headers_mut();
            headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            response
        }))
}

pub struct Page<'a> {
    pub status: StatusCode,
    pub title: Localized,
    /// The menu entry this page belongs to, by its address.
    pub section: &'static str,
    /// `None` for somebody who is not signed in.
    pub user: Option<&'a User>,
}

pub async fn page<V: IntoView + 'static>(
    page: Page<'_>,
    body: impl FnOnce() -> V + Send + 'static,
) -> Response {
    let config = CONFIG.with(Arc::clone);
    let policy = policy(&config.auth_url);
    let parts = Mutex::new(Some((page.title, page.user.cloned(), body)));
    let parts = Arc::new(parts);
    let app = move || {
        let mut parts = parts.lock().unwrap_or_else(PoisonError::into_inner);
        let (title, user, body) = parts.take().expect("a page is rendered once");
        shell(title, page.section, &config, user, body().into_any())
    };
    let set_headers = move || set_headers(&policy);
    let render = leptos_axum::render_app_async_with_context(set_headers, app);
    let mut response = render(Request::new(Body::empty())).await;
    *response.status_mut() = page.status;
    response
}

/// `auth` gets the sign-out form and the refresh of the island `Session`.
fn policy(auth: &str) -> String {
    format!(
        "default-src 'none'; script-src 'self' 'nonce-{{nonce}}' 'wasm-unsafe-eval'; connect-src 'self' {auth}; \
         style-src 'self'; font-src 'self'; img-src 'self'; form-action 'self' {auth}; frame-ancestors 'none'; \
         base-uri 'none'"
    )
}

/// `strict-origin`, because with a stricter one a browser sends `Origin: null` with the sign-out form, and `auth` refuses
/// it.
fn set_headers(policy: &str) {
    let nonce = use_nonce().expect("leptos_axum makes one");
    let policy = policy.replace("{nonce}", &nonce);
    let policy = HeaderValue::from_str(&policy).expect("an origin and a nonce are ASCII");
    let response = expect_context::<ResponseOptions>();
    response.insert_header(CONTENT_SECURITY_POLICY, policy);
    response.insert_header(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response.insert_header(REFERRER_POLICY, HeaderValue::from_static("strict-origin"));
}

/// A page that only says what went wrong and what to do: `error.<name>` in the catalogs.
pub async fn failed(name: &'static str) -> Response {
    failed_with(name, |text| text).await
}

pub async fn failed_with(
    name: &'static str,
    body: impl FnOnce(Localized) -> Localized,
) -> Response {
    let body = body(t(&format!("error.{name}.body")));
    message(name, None, body, || {
        view! { <p><a class="btn" href="/admin">{tr("error.back")}</a></p> }
    })
    .await
}

/// For a page that this account may not see.
pub async fn no_access(user: &User) -> Response {
    let config = CONFIG.with(Arc::clone);
    message(
        "no_access",
        Some(user),
        t("error.no_access.body"),
        move || sign_out(&config, "btn"),
    )
    .await
}

/// For an action that this account may not do.
pub async fn forbidden(user: &User) -> Response {
    message("forbidden", Some(user), t("error.forbidden.body"), || {
        view! { <p><a class="btn" href="/admin">{tr("error.back")}</a></p> }
    })
    .await
}

/// For a browser that has no token even after `auth` sent it back.
pub async fn signed_out() -> Response {
    let sign_in = CONFIG.with(|config| config.at_auth("/sign-in", "/admin"));
    message("signed_out", None, t("error.signed_out.body"), move || {
        view! { <p><a class="btn btn-primary" href=sign_in>{tr("error.signed_out.link")}</a></p> }
    })
    .await
}

/// A form without text that could not be handled now, with its fields, to send it once more. `name` is `session` or
/// `auth`.
pub async fn send_again(
    name: &'static str,
    user: Option<&User>,
    action: String,
    fields: Vec<(&'static str, String)>,
) -> Response {
    let sign_in = (name == "session").then(session_link);
    message(name, user, t(&format!("error.{name}.body")), move || {
        let fields = fields
            .into_iter()
            .map(|(name, value)| view! { <input type="hidden" name=name value=value /> });
        view! {
            {sign_in}
            <form method="post" action=action>
                {fields.collect_view()}
                <button class="btn btn-primary">{tr("error.send_again")}</button>
            </form>
        }
    })
    .await
}

/// Refreshes the session, or asks to sign in, while the form stays on this page.
pub fn session_link() -> AnyView {
    let resume = CONFIG.with(|config| config.at_auth("/v1/session/resume", "/admin"));
    view! { <p><a class="btn" href=resume target="_blank">{tr("editor.session.link")}</a></p> }
        .into_any()
}

async fn message<V: IntoView + 'static>(
    name: &'static str,
    user: Option<&User>,
    body: Localized,
    action: impl FnOnce() -> V + Send + 'static,
) -> Response {
    let status = match name {
        "bad_form" => StatusCode::BAD_REQUEST,
        "session" | "signed_out" => StatusCode::UNAUTHORIZED,
        "forbidden" | "no_access" | "origin" => StatusCode::FORBIDDEN,
        "not_found" => StatusCode::NOT_FOUND,
        "too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "auth" | "unavailable" => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    let title = t(&format!("error.{name}.title"));
    let heading = title.clone();
    let of = Page {
        status,
        title,
        section: "",
        user,
    };
    page(of, move || {
        view! {
            <div class="narrow">
                <h1>{both(heading)}</h1>
                <p>{both(body)}</p>
                {action()}
            </div>
        }
    })
    .await
}

fn sign_out(config: &Config, class: &'static str) -> AnyView {
    view! {
        <form method="post" action=format!("{}/v1/session/sign-out", config.auth_url)>
            <input type="hidden" name="return_to" value=format!("{}/admin", config.public_origin) />
            <button class=class>{tr("account.sign_out")}</button>
        </form>
    }
    .into_any()
}

fn shell(
    title: Localized,
    section: &str,
    config: &Config,
    user: Option<User>,
    body: AnyView,
) -> AnyView {
    let title = same("{title} · MRT3D Sim").with("title", title);
    let nav = user.as_ref().map(|user| {
        let entry = |path: &'static str, name: AnyView| {
            let current = (section == path).then_some("page");
            view! { <a class="header-control" href=path aria-current=current>{name}</a> }
        };
        view! {
            <nav class="nav" aria-labelledby="nav-name">
                <span class="sr-only" id="nav-name">{tr("nav.name")}</span>
                {DOCUMENTS
                    .iter()
                    .any(|document| user.can_view(document))
                    .then(|| entry("/admin", tr("nav.documents")))}
                {user.can("releases.view").then(|| entry("/admin/releases", tr("nav.releases")))}
            </nav>
        }
    });
    let account = user.map(|user| {
        let age = OffsetDateTime::now_utc().unix_timestamp() - user.issued_at();
        view! {
            <div class="account">
                <p>
                    <span class="sr-only">{tr("account.signed_in")} " "</span>
                    <b>{user.login().to_owned()}</b>
                </p>
                <a class="header-control" href=config.at_auth("/account", "/admin")>{tr("account.own")}</a>
                {sign_out(config, "header-control")}
            </div>
            <Session refresh=format!("{}/v1/session/refresh", config.auth_url) age=age.max(0) as f64 />
        }
    });
    view! {
        <!DOCTYPE html>
        <html lang="id" data-title-id=title.id.clone() data-title-en=title.en>
            <head>
                <meta charset="utf-8" />
                <meta name="viewport" content="width=device-width, initial-scale=1" />
                <title>{title.id.clone()}</title>
                <script nonce=use_nonce()>{include_str!("head.js")}</script>
                <link rel="icon" href="/pkg/favicon.svg" type="image/svg+xml" />
                <link rel="stylesheet" href="/pkg/tokens.css" />
                <link rel="stylesheet" href="/pkg/app.css" />
                <HydrationScripts options=OPTIONS.clone() islands=true />
            </head>
            <body>
                <a class="skip-link" href="#main">{tr("skip.main")}</a>
                <header class="head">
                    <div class="header">
                        <a class="brand" href="/admin">
                            <img class="logo-light" src="/pkg/logo-light.png" alt=t("brand.alt").id />
                            <img class="logo-dark" src="/pkg/logo-dark.png" alt=t("brand.alt").id />
                            <span class="brand-name">{tr("brand.name")}</span>
                        </a>
                        // The popover opens and closes without any script; on a wide screen it is part of the header.
                        <button type="button" class="header-control header-toggle" popovertarget="header-tools">
                            <span class="sr-only">{tr("header.menu")}</span>
                            {icon(Icon::Menu, 20, "icon-open")}
                            {icon(Icon::Close, 20, "icon-close")}
                        </button>
                        <div class="header-tools" id="header-tools" popover="auto">
                            {nav}
                            {menus()}
                            {account}
                        </div>
                    </div>
                </header>
                <main id="main" tabindex="-1">{body}</main>
                // NFR-10: at the bottom of every view, over everything else.
                <footer class="disclaimer" data-testid="disclaimer">
                    {icon(Icon::Info, 16, "")}
                    <p>{tr("disclaimer")}</p>
                </footer>
            </body>
        </html>
    }.into_any()
}

/// Decision 156: language, then theme. Without JavaScript the style sheet hides them, because the choice is kept in
/// the browser.
fn menus() -> AnyView {
    let choice = |value: &str, label: Localized, icon: Option<Icon>| Choice {
        value: value.into(),
        label,
        icon,
    };
    let languages = vec![
        choice("id", t("lang.id"), None),
        choice("en", t("lang.en"), None),
    ];
    let themes = vec![
        choice("light", t("theme.light"), Some(Icon::Sun)),
        choice("dark", t("theme.dark"), Some(Icon::Moon)),
        choice("system", t("theme.system"), Some(Icon::Monitor)),
    ];
    view! {
        <PrefMenu pref=Pref::Lang label=t("lang.menu") hint=t("pref.saved") choices=languages />
        <PrefMenu pref=Pref::Theme label=t("theme.menu") hint=t("pref.saved") choices=themes />
    }
    .into_any()
}

/// Status as icon, word and colour (NFR-22). `tone` is `ok`, `warn`, `crit` or `info`.
pub fn chip(tone: &'static str, shape: Icon, text: Localized) -> AnyView {
    view! { <span class="chip" data-tone=tone>{icon(shape, 14, "")} <span>{both(text)}</span></span> }.into_any()
}

/// A message above the content. `role="alert"` is read out at once, also right after the page has loaded.
pub fn notice(tone: &'static str, title: Localized, body: impl IntoView) -> AnyView {
    let shape = match tone {
        "ok" => Icon::Ok,
        "info" => Icon::Info,
        _ => Icon::Alert,
    };
    let role = if tone == "crit" { "alert" } else { "status" };
    view! {
        <div class="notice" data-tone=tone role=role>
            {icon(shape, 18, "")}
            <div>
                <p class="notice-title">{both(title)}</p>
                {body.into_any()}
            </div>
        </div>
    }
    .into_any()
}
