//! Sign-in and sign-out as plain form posts. The page with the form (`GET /sign-in`) belongs to the admin interface.

use axum::{
    Form,
    extract::{Request, State},
    http::{
        HeaderMap, HeaderValue, Method, StatusCode,
        header::{CACHE_CONTROL, ORIGIN, SET_COOKIE},
    },
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use sqlx::PgPool;

use super::{SESSION, alive, cookie, hash, hex, normal_login, random_text, same, sha256};
use crate::{App, answer, delivery::unavailable};

const ADMIN_PAGE: &str = "/admin";
const SIGN_IN_PAGE: &str = "/sign-in";
const WRONG: &str = "/sign-in?problem=credentials";
const TOO_MANY: &str = "/sign-in?problem=limit";

/// Marks a browser that signed in before; see `limit`. It signs nobody in.
const DEVICE: &str = "cms_device";

/// Not `Debug`: people also type the passphrase into the login field.
#[derive(Deserialize)]
pub struct Credentials {
    login: String,
    passphrase: String,
}

#[derive(sqlx::FromRow)]
struct Account {
    id: i32,
    login: String,
    hash: String,
}

impl Account {
    async fn find(pool: &PgPool, login: &str) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as("SELECT id, login, hash FROM cms.users WHERE login = $1")
            .bind(login)
            .fetch_optional(pool)
            .await
    }

    /// Cannot be made without the stored hash, and changes with the passphrase.
    fn device(&self) -> String {
        hex(&sha256(&format!("{DEVICE}:{}", self.hash)))
    }

    /// Replaces the session of `old_token`, and removes all expired ones. False when the passphrase was reset since `find`.
    async fn start_session(
        &self,
        pool: &PgPool,
        token: &str,
        old_token: Option<&str>,
    ) -> Result<bool, sqlx::Error> {
        sqlx::query(concat!(
            "DELETE FROM cms.sessions s WHERE token_hash = $1 OR NOT ",
            alive!()
        ))
        .bind(old_token.map(sha256))
        .execute(pool)
        .await?;
        // The row lock waits for a reset that is under way, so no session of the old passphrase survives it.
        let started = sqlx::query(
            "INSERT INTO cms.sessions (token_hash, user_id)
             SELECT $1, id FROM cms.users WHERE id = $2 AND hash = $3 FOR SHARE",
        )
        .bind(sha256(token))
        .bind(self.id)
        .bind(&self.hash)
        .execute(pool)
        .await?;
        Ok(started.rows_affected() == 1)
    }
}

pub async fn sign_in(
    State(app): State<App>,
    headers: HeaderMap,
    Form(sent): Form<Credentials>,
) -> Response {
    let login = normal_login(&sent.login);
    let account = match &login {
        Some(login) => match answer(Account::find(&app.pool, login)).await {
            Some(account) => account,
            None => return unavailable(),
        },
        None => None,
    };
    // Only of an existing account, because the field can hold a mistyped passphrase.
    let known = account.as_ref().map(|account| account.login.as_str());

    let login = login.unwrap_or_default();
    let known_device = match (&account, cookie(&headers, DEVICE)) {
        (Some(account), Some(sent)) => same(sent, &account.device()),
        _ => false,
    };
    if !app.limiter.take(&login, known_device) {
        tracing::warn!(login = known, "sign-in limit reached");
        return Redirect::to(TOO_MANY).into_response();
    }

    let stored = account.as_ref().map(|account| account.hash.clone());
    let correct = hash::verify(sent.passphrase, stored).await;
    let Some(account) = account.as_ref().filter(|_| correct) else {
        tracing::warn!(login = known, "sign-in failed");
        return Redirect::to(WRONG).into_response();
    };

    let token = match random_text() {
        Ok(token) => token,
        Err(error) => {
            tracing::error!(%error, "no random numbers");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let old_token = cookie(&headers, SESSION);
    match answer(account.start_session(&app.pool, &token, old_token)).await {
        Some(true) => {}
        Some(false) => return Redirect::to(WRONG).into_response(),
        None => return unavailable(),
    }
    app.limiter.give_back(&login, known_device);
    tracing::info!(login = known, "signed in");
    redirect(
        ADMIN_PAGE,
        [
            set_cookie(SESSION, &token, ""),
            set_cookie(DEVICE, &account.device(), "; Max-Age=31536000"),
        ],
    )
}

pub async fn sign_out(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Some(token) = cookie(&headers, SESSION) {
        let deleted = sqlx::query("DELETE FROM cms.sessions WHERE token_hash = $1")
            .bind(sha256(token))
            .execute(&app.pool);
        if answer(deleted).await.is_none() {
            return unavailable();
        }
    }
    redirect(SIGN_IN_PAGE, [set_cookie(SESSION, "", "; Max-Age=0")])
}

/// Middleware: a request that can change something must come from a page of this service.
pub async fn own_origin(State(app): State<App>, request: Request, next: Next) -> Response {
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    let origin = request.headers().get(ORIGIN);
    if reads || origin.is_some_and(|origin| *origin == *app.config.public_origin) {
        return next.run(request).await;
    }
    (
        StatusCode::FORBIDDEN,
        "the Origin header must be the one of this service (CMS_PUBLIC_ORIGIN)",
    )
        .into_response()
}

/// Middleware for everything behind the sign-in: no copy in the browser or on the way.
pub async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let value = HeaderValue::from_static("no-store");
    response.headers_mut().insert(CACHE_CONTROL, value);
    response
}

fn set_cookie(name: &str, value: &str, lifetime: &str) -> String {
    format!("{name}={value}; Path=/; HttpOnly; Secure; SameSite=Strict{lifetime}")
}

fn redirect<const N: usize>(page: &str, cookies: [String; N]) -> Response {
    let mut response = Redirect::to(page).into_response();
    for cookie in cookies {
        let value = HeaderValue::from_str(&cookie).expect("names and hex digits are ASCII");
        response.headers_mut().append(SET_COOKIE, value);
    }
    response
}
