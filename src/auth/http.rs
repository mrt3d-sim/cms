//! What sign-in means for a request: who sends it, where a browser goes without a token, and what may be posted.

use axum::{
    extract::{FromRequestParts, RawQuery, Request, State},
    http::{
        HeaderValue, Method,
        header::{CACHE_CONTROL, ORIGIN},
        request::Parts,
    },
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};

use super::{NoUser, User};
use crate::{
    App,
    admin::{failed, failed_with, signed_out},
};

const ADMIN_PAGE: &str = "/admin";
/// In the query of an address to which `auth` sent the browser back.
const RESUMED: &str = "resumed=1";
/// What another app hands over in an address (decision 144).
const CHOICES: [&str; 5] = [
    "theme=light",
    "theme=dark",
    "theme=system",
    "lang=id",
    "lang=en",
];

/// The person who opens a page. Without a token that counts, the browser goes to `auth`, which refreshes the session or
/// asks to sign in, and sends it back here. Only for GET: a form that is refused has to come back with its text.
pub struct SignedIn(pub User);

impl FromRequestParts<App> for SignedIn {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Response> {
        let path = parts.uri.path();
        let query = parts.uri.query().unwrap_or_default();
        let own: Vec<_> = query
            .split('&')
            .filter(|pair| !pair.is_empty() && *pair != RESUMED)
            .collect();
        let resumed = query.split('&').any(|pair| pair == RESUMED);
        let address = |pairs: &[&str]| match pairs {
            [] => path.to_owned(),
            pairs => format!("{path}?{}", pairs.join("&")),
        };
        match app.auth.user(&parts.headers).await {
            Ok(_) if resumed => Err(Redirect::to(&address(&own)).into_response()),
            Ok(user) => Ok(Self(user)),
            Err(NoUser::Unavailable) => Err(failed("auth").await),
            // It came back without a token that counts; another round would be the same.
            Err(NoUser::SignedOut) if resumed => Err(signed_out().await),
            Err(NoUser::SignedOut) => {
                let back = address(&[&own[..], &[RESUMED]].concat());
                let resume = app.config.at_auth("/v1/session/resume", &back);
                Err(to_auth(resume, query).into_response())
            }
        }
    }
}

/// To a page of `auth`, with the theme and the language that the `query` of this service names: it keeps what its own
/// address names (decision 582).
fn to_auth(address: String, query: &str) -> Redirect {
    let named = query.split('&').filter(|pair| CHOICES.contains(pair));
    Redirect::to(&named.fold(address, |address, pair| address + "&" + pair))
}

/// An address from when this service had a sign-in of its own.
pub async fn sign_in(State(app): State<App>, RawQuery(query): RawQuery) -> Redirect {
    let sign_in = app.config.at_auth("/sign-in", ADMIN_PAGE);
    to_auth(sign_in, &query.unwrap_or_default())
}

/// Middleware: a request that can change something must come from a page of this service.
pub async fn own_origin(State(app): State<App>, request: Request, next: Next) -> Response {
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    let origin = request.headers().get(ORIGIN);
    if reads || origin.is_some_and(|origin| *origin == *app.config.public_origin) {
        return next.run(request).await;
    }
    let origin = app.config.public_origin.as_str();
    failed_with("origin", |text| text.with("origin", origin)).await
}

/// Middleware for everything behind the sign-in: no copy in the browser or on the way.
pub async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let value = HeaderValue::from_static("no-store");
    response.headers_mut().insert(CACHE_CONTROL, value);
    response
}
