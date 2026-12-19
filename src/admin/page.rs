//! What every page has: head, header, disclaimer, and the headers of the response.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use axum::{
    Router,
    body::Body,
    extract::Request,
    http::{
        HeaderValue, StatusCode,
        header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS},
    },
    middleware::{self, Next},
    response::Response,
};
use leptos::{nonce::use_nonce, prelude::*};
use leptos_axum::ResponseOptions;

use crate::{
    App,
    auth::{Role, User},
    content::Localized,
    i18n::{same, t, tr},
    icons::{Icon, icon},
    islands::{Choice, Pref, PrefMenu, both},
};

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
    let user = page.user.map(|user| (user.login().to_owned(), user.role()));
    let parts = Mutex::new(Some((page.title, user, body)));
    let parts = Arc::new(parts);
    let app = move || {
        let mut parts = parts.lock().unwrap_or_else(PoisonError::into_inner);
        let (title, user, body) = parts.take().expect("a page is rendered once");
        shell(title, page.section, user, body().into_any())
    };
    let render = leptos_axum::render_app_async_with_context(set_headers, app);
    let mut response = render(Request::new(Body::empty())).await;
    *response.status_mut() = page.status;
    response
}

/// `same-origin`, because with `no-referrer` a browser sends `Origin: null` and the origin check refuses every form.
fn set_headers() {
    let nonce = use_nonce().expect("leptos_axum makes one");
    let policy = format!(
        "default-src 'none'; script-src 'self' 'nonce-{nonce}' 'wasm-unsafe-eval'; connect-src 'self'; \
         style-src 'self'; font-src 'self'; img-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"
    );
    let policy = HeaderValue::from_str(&policy).expect("a nonce is base64");
    let response = expect_context::<ResponseOptions>();
    response.insert_header(CONTENT_SECURITY_POLICY, policy);
    response.insert_header(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response.insert_header(REFERRER_POLICY, HeaderValue::from_static("same-origin"));
}

/// A page that only says what went wrong and what to do: `error.<name>` in the catalogs.
pub async fn failed(name: &'static str) -> Response {
    failed_with(name, |text| text).await
}

pub async fn failed_with(
    name: &'static str,
    body: impl FnOnce(Localized) -> Localized,
) -> Response {
    let status = match name {
        "bad_form" => StatusCode::BAD_REQUEST,
        "forbidden" | "origin" => StatusCode::FORBIDDEN,
        "not_found" => StatusCode::NOT_FOUND,
        "too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "unavailable" => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    let title = t(&format!("error.{name}.title"));
    let body = body(t(&format!("error.{name}.body")));
    let heading = title.clone();
    let of = Page {
        status,
        title,
        section: "",
        user: None,
    };
    page(of, move || {
        view! {
            <div class="narrow">
                <h1>{both(heading)}</h1>
                <p>{both(body)}</p>
                <p><a class="btn" href="/admin">{tr("error.back")}</a></p>
            </div>
        }
    })
    .await
}

fn shell(title: Localized, section: &str, user: Option<(String, Role)>, body: AnyView) -> AnyView {
    let title = same("{title} · MRT3D Sim").with("title", title);
    let nav = user.is_some().then(|| {
        let entry = |path: &'static str, name: AnyView| {
            let current = (section == path).then_some("page");
            view! { <a class="header-control" href=path aria-current=current>{name}</a> }
        };
        view! {
            <nav class="nav" aria-labelledby="nav-name">
                <span class="sr-only" id="nav-name">{tr("nav.name")}</span>
                {entry("/admin", tr("nav.documents"))}
                {entry("/admin/releases", tr("nav.releases"))}
            </nav>
        }
    });
    let account = user.map(|(login, role)| {
        let role = match role {
            Role::Owner => tr("role.owner").into_any(),
            Role::Editor => tr("role.editor").into_any(),
        };
        view! {
            <div class="account">
                <p>
                    <span class="sr-only">{tr("account.signed_in")} " "</span>
                    <b>{login}</b>
                    " · "
                    {role}
                </p>
                <form method="post" action="/sign-out">
                    <button class="header-control">{tr("account.sign_out")}</button>
                </form>
            </div>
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
