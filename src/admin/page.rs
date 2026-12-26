//! What every page has: head, header, disclaimer, and the headers of the response.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, REFERRER_POLICY},
    },
    middleware::{self, Next},
    response::Response,
};
use leptos::{nonce::use_nonce, prelude::*};
use leptos_axum::ResponseOptions;
use time::OffsetDateTime;

use super::{
    rail::rail,
    ui::{Kind, button, hidden, link_button},
};
use crate::{
    App,
    auth::{NoUser, User},
    config::Config,
    content::Localized,
    i18n::{join, same, t, tr, word},
    icons::{Icon, icon},
    islands::{Choice, Enhance, Pref, PrefMenu, Session, both},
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
            let no_cache = HeaderValue::from_static("no-cache");
            response.headers_mut().insert(CACHE_CONTROL, no_cache);
            response
        }))
}

pub struct Page<'a> {
    pub status: StatusCode,
    pub title: Localized,
    /// The item of the navigation that this page belongs to, by its address.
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

/// `auth` gets the sign-out form and the refresh of the island `Session`, and serves the pictures of people.
fn policy(auth: &str) -> String {
    format!(
        "default-src 'none'; script-src 'self' 'nonce-{{nonce}}' 'wasm-unsafe-eval'; connect-src 'self' {auth}; \
         style-src 'self'; font-src 'self'; img-src 'self' {auth}; form-action 'self' {auth}; frame-ancestors 'none'; \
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
        link_button(Kind::Secondary, "/admin", None, t("error.back"))
    })
    .await
}

/// For a page that this account may not see, because it has no `permission`.
pub async fn no_access(user: &User, permission: &str) -> Response {
    let config = CONFIG.with(Arc::clone);
    let body = t("error.no_access.body").with("permission", permission);
    message("no_access", Some(user), body, move || {
        sign_out(&config, "btn", None)
    })
    .await
}

/// For an action that this account may not do.
pub async fn forbidden(user: &User) -> Response {
    message("forbidden", Some(user), t("error.forbidden.body"), || {
        link_button(Kind::Secondary, "/admin", None, t("error.back"))
    })
    .await
}

/// For a browser that has no token even after `auth` sent it back.
pub async fn signed_out() -> Response {
    let sign_in = CONFIG.with(|config| config.at_auth("/sign-in", "/admin"));
    message("signed_out", None, t("error.signed_out.body"), move || {
        link_button(Kind::Primary, sign_in, None, t("error.signed_out.link"))
    })
    .await
}

/// The user of a form, or the page that answers instead: with the fields, to send them again when that can help.
pub async fn sender<N: Into<String> + Clone>(
    app: &App,
    headers: &HeaderMap,
    action: &str,
    fields: &[(N, String)],
) -> Result<User, Response> {
    let name = match app.auth.user(headers).await {
        Ok(user) => return Ok(user),
        Err(NoUser::SignedOut) => "session",
        Err(NoUser::Unavailable) => "auth",
    };
    Err(send_again(name, None, action.into(), fields.to_vec()).await)
}

/// A form that could not be handled now, with its fields, to send it once more. `name` is `session`, `auth`, or
/// `accounts` when `auth` may have done it without an answer.
pub async fn send_again<N: Into<String>>(
    name: &'static str,
    user: Option<&User>,
    action: String,
    fields: Vec<(N, String)>,
) -> Response {
    let fields = fields.into_iter().map(|(name, value)| (name.into(), value));
    let fields: Vec<(String, String)> = fields.collect();
    let sign_in = (name == "session").then(session_link);
    message(name, user, t(&format!("error.{name}.body")), move || {
        view! {
            {sign_in}
            <form method="post" action=action>
                {hidden(fields)}
                {button(Kind::Primary, None, t("error.send_again"))}
            </form>
        }
    })
    .await
}

/// Refreshes the session, or asks to sign in, while the form stays on this page.
pub fn session_link() -> AnyView {
    let resume = CONFIG.with(|config| config.at_auth("/v1/session/resume", "/admin"));
    view! { <p><a class="btn" href=resume target="_blank" data-app="">{tr("editor.session.link")}</a></p> }
        .into_any()
}

/// The page of `auth` where somebody changes their own account, and then comes `back`.
pub fn own_account(back: &str) -> String {
    CONFIG.with(|config| config.at_auth("/account", back))
}

/// For a page that `auth` would fill, when it does not answer. `again` is the address of the page.
pub async fn away(user: &User, section: &'static str, again: String) -> Response {
    let of = Page {
        status: StatusCode::SERVICE_UNAVAILABLE,
        title: t("error.away.title"),
        section,
        user: Some(user),
    };
    page(of, move || {
        view! {
            <div class="narrow">
                <h1>{tr("error.away.title")}</h1>
                <p>{tr("error.away.body")}</p>
                {link_button(Kind::Primary, again, None, t("error.again"))}
            </div>
        }
    })
    .await
}

/// For a page whose token still counts here, while `auth` has ended its session. Not a redirect, so it can never be a
/// loop.
pub async fn ended(back: &str) -> Response {
    let resume = CONFIG.with(|config| config.at_auth("/v1/session/resume", back));
    message("ended", None, t("error.ended.body"), move || {
        link_button(Kind::Primary, resume, None, t("error.signed_out.link"))
    })
    .await
}

async fn message<V: IntoView + 'static>(
    name: &'static str,
    user: Option<&User>,
    body: Localized,
    action: impl FnOnce() -> V + Send + 'static,
) -> Response {
    let status = match name {
        "bad_form" => StatusCode::BAD_REQUEST,
        "ended" | "session" | "signed_out" => StatusCode::UNAUTHORIZED,
        "forbidden" | "no_access" | "origin" => StatusCode::FORBIDDEN,
        "not_found" => StatusCode::NOT_FOUND,
        "too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "accounts" | "auth" | "unavailable" => StatusCode::SERVICE_UNAVAILABLE,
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

fn sign_out(config: &Config, class: &'static str, shape: Option<Icon>) -> AnyView {
    let shape = shape.map(|shape| icon(shape, 16, ""));
    view! {
        <form method="post" action=format!("{}/v1/session/sign-out", config.auth_url) data-app="">
            <input type="hidden" name="return_to" value=format!("{}/admin", config.public_origin) />
            <button class=class>{shape} {tr("account.sign_out")}</button>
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
    let rail = user.as_ref().and_then(|user| rail(user, section));
    let account = user.map(|user| {
        let age = OffsetDateTime::now_utc().unix_timestamp() - user.issued_at();
        view! {
            {account_menu(&user, config)}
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
                <link rel="stylesheet" href="/pkg/a11y.css" />
                <link rel="stylesheet" href="/pkg/app.css" />
                <script nonce=use_nonce() type="module" src="/pkg/panel.js"></script>
                <HydrationScripts options=OPTIONS.clone() islands=true />
            </head>
            <body>
                <a class="skip-link" href="#main">{tr("skip.main")}</a>
                <header class="head">
                    <div class="header">
                        <div class="brand">
                            // Decision 254: the mark leads to the landing page.
                            <a href=config.landing_url.clone() data-app="">
                                <img class="logo-light" src="/pkg/logo-light.png" alt="" />
                                <img class="logo-dark" src="/pkg/logo-dark.png" alt="" />
                                <span class="sr-only">{tr("brand.home")}</span>
                            </a>
                            <a class="brand-name" href="/admin">{tr("brand.name")}</a>
                        </div>
                        <div class="header-tools" id="header-tools" popover="auto">
                            {menus()}
                        </div>
                        // Not in the popover: on a phone it must be found without another menu. a11y.js fills the panel.
                        <div class="a11y-root">
                            <button type="button" class="header-control a11y-button" aria-expanded="false" aria-controls="menu-a11y">
                                {icon(Icon::Person, 18, "")}
                                <span class="tip">{tr("a11y.menu")}</span>
                            </button>
                            <div class="a11y-menu a11y-panel" id="menu-a11y" role="dialog" tabindex="-1" hidden=true></div>
                        </div>
                        // The popover opens and closes without any script; on a wide screen it is part of the header.
                        <button type="button" class="header-control header-toggle" popovertarget="header-tools">
                            <span class="sr-only">{tr("header.menu")}</span>
                            {icon(Icon::Menu, 20, "icon-open")}
                            {icon(Icon::Close, 20, "icon-close")}
                        </button>
                        {account}
                    </div>
                </header>
                <Enhance moved=t("entry.moved") />
                <div class="shell">
                    {rail}
                    <main id="main" tabindex="-1">{body}</main>
                </div>
                // NFR-10: at the bottom of every view, over everything else.
                <footer class="disclaimer" data-testid="disclaimer">
                    {icon(Icon::Info, 16, "")}
                    <p>{tr("disclaimer")}</p>
                </footer>
            </body>
        </html>
    }.into_any()
}

/// The first letters of the first and the last word.
fn initials(name: &str) -> String {
    let mut words = name.split_whitespace();
    let first = words.next().and_then(|word| word.chars().next());
    let last = words.next_back().and_then(|word| word.chars().next());
    first
        .into_iter()
        .chain(last)
        .flat_map(char::to_uppercase)
        .collect()
}

/// The same as at `auth` and in the dashboard (decision 252).
fn account_menu(user: &User, config: &Config) -> AnyView {
    let name = user.name().to_owned();
    let roles: Vec<_> = user
        .roles()
        .iter()
        .map(|code| word("role.", code))
        .collect();
    // Over the initials, which show when it does not load.
    let picture = user.picture().map(|file| {
        view! { <img src=format!("{}/avatars/{file}", config.auth_url) alt=""/> }
    });
    let admin = user.can_admin().then(|| {
        view! { <a class="menu-item" href="/admin">{icon(Icon::Shield, 16, "")} {tr("account.admin")}</a> }
    });
    view! {
        <details class="account" data-menu="account">
            <summary class="header-control account-button">
                <span class="avatar" aria-hidden="true">{initials(&name)}{picture}</span>
                <span class="tip">{tr("account.menu")} " " {name.clone()}</span>
            </summary>
            <div class="menu account-menu">
                <p class="account-who">
                    <b>{name}</b>
                    <span>{both(join(&roles, ", "))}</span>
                </p>
                <div data-items="">
                    <a class="menu-item" href=config.at_auth("/account", "/admin") data-app="">
                        {icon(Icon::User, 16, "")}
                        {tr("account.own")}
                    </a>
                    {admin}
                    {sign_out(config, "menu-item", Some(Icon::SignOut))}
                </div>
            </div>
        </details>
    }
    .into_any()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_of_a_name() {
        for (name, letters) in [
            ("Satu Dua Tiga", "ST"),
            ("satu", "S"),
            ("  élan  vital ", "ÉV"),
            ("", ""),
        ] {
            assert_eq!(initials(name), letters, "{name}");
        }
    }

    #[test]
    fn the_head_script_knows_every_choice_of_the_panel() {
        let table = |script: &'static str, start: &str| -> Vec<&str> {
            let lines = script.lines().map(str::trim);
            let lines = lines.skip_while(|line| !line.starts_with(start)).skip(1);
            lines.take_while(|line| !line.starts_with('}')).collect()
        };
        let panel = table(
            include_str!("../../public/a11y.js"),
            "export const CHOICES = {",
        );
        assert!(panel.len() > 5, "{panel:?}");
        assert_eq!(table(include_str!("head.js"), "const choices = {"), panel);
    }
}
