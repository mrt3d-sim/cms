//! The delivery API of `contracts/cms/openapi.yaml`.

use axum::{
    Json,
    extract::{Path, Request, State, rejection::PathRejection},
    http::{
        HeaderMap, HeaderValue, Method, StatusCode,
        header::{
            ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_EXPOSE_HEADERS, AUTHORIZATION,
            CONTENT_TYPE, ETAG, ORIGIN, VARY,
        },
    },
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::{
    App, answer, attempt,
    auth::{NoUser, same},
    content::DOCUMENTS,
    store::{self, Bundle, Error},
};

pub async fn latest(State(app): State<App>) -> Response {
    match answer(store::latest_release(&app.pool)).await {
        Some(Some(bundle)) => released(bundle),
        Some(None) => error(
            StatusCode::NOT_FOUND,
            "no_release",
            "nothing has been published yet",
        ),
        None => unavailable(),
    }
}

pub async fn by_id(State(app): State<App>, id: Result<Path<i32>, PathRejection>) -> Response {
    let Ok(Path(id)) = id else {
        return not_found("a release id is a whole number");
    };
    match answer(store::release(&app.pool, id)).await {
        Some(Some(bundle)) => released(bundle),
        Some(None) => not_found(&Error::NoRelease(id).to_string()),
        None => unavailable(),
    }
}

pub async fn preview(State(app): State<App>, headers: HeaderMap) -> Response {
    let allowed = match &app.config.preview_key {
        Some(key) if bearer(&headers).is_some_and(|sent| same(sent, key)) => true,
        _ => match app.auth.user(&headers).await {
            // It has every document, so it needs the right for each of them.
            Ok(user) => DOCUMENTS
                .into_iter()
                .all(|document| user.can_view(document)),
            Err(NoUser::SignedOut) => false,
            Err(NoUser::Unavailable) => {
                return error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "unavailable",
                    "auth does not answer, so nobody can be recognized",
                );
            }
        },
    };
    if !allowed {
        return error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "sign in or send a preview key",
        );
    }
    match attempt(store::draft_bundle(&app.pool)).await {
        Some(Ok(bundle)) => ([(CONTENT_TYPE, "application/json")], bundle).into_response(),
        Some(Err(problems)) => error(StatusCode::CONFLICT, "draft_invalid", &problems.to_string()),
        None => unavailable(),
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, key) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then_some(key)
}

/// Middleware: CORS for a plain GET without credentials, which needs no preflight request.
pub async fn allow_other_origins(State(app): State<App>, request: Request, next: Next) -> Response {
    let origin = (request.method() == Method::GET)
        .then(|| request.headers().get(ORIGIN).cloned())
        .flatten()
        .filter(|origin| app.config.cors_origins.iter().any(|o| *origin == **o));
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = origin {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(
            ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("ETag, Release-Id, X-Request-ID"),
        );
    }
    response
}

pub async fn unknown_path() -> Response {
    not_found("there is nothing at this path")
}

fn released(release: Bundle) -> Response {
    (
        [
            (CONTENT_TYPE.as_str(), "application/json".to_owned()),
            (ETAG.as_str(), format!("\"{}\"", release.sha256)),
            ("release-id", release.id.to_string()),
        ],
        release.bundle,
    )
        .into_response()
}

pub fn not_found(message: &str) -> Response {
    error(StatusCode::NOT_FOUND, "not_found", message)
}

pub fn unavailable() -> Response {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "the database does not answer",
    )
}

/// `ErrorBody` in the contract.
pub fn error(status: StatusCode, reason: &str, message: &str) -> Response {
    let body = json!({ "reason": reason, "message": message });
    (status, Json(body)).into_response()
}
