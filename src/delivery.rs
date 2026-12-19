//! The delivery API of `contracts/cms/openapi.yaml`.

use std::hint::black_box;

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::{
        HeaderMap, StatusCode,
        header::{AUTHORIZATION, CONTENT_TYPE, ETAG},
    },
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::{
    App, answer,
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
    let sent = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, key)| key);
    let allowed = match (sent, &app.preview_key) {
        (Some(sent), Some(key)) => same(sent.as_bytes(), key.as_bytes()),
        _ => false,
    };
    if !allowed {
        return error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "sign in or send a preview key",
        );
    }
    // Only a database error is an error for `answer`; the problems of a draft are a result.
    let bundle = async {
        match store::draft_bundle(&app.pool).await {
            Err(Error::Database(error)) => Err(error),
            result => Ok(result),
        }
    };
    match answer(bundle).await {
        Some(Ok(bundle)) => ([(CONTENT_TYPE, "application/json")], bundle).into_response(),
        Some(Err(problems)) => error(StatusCode::CONFLICT, "draft_invalid", &problems.to_string()),
        None => unavailable(),
    }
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

fn not_found(message: &str) -> Response {
    error(StatusCode::NOT_FOUND, "not_found", message)
}

fn unavailable() -> Response {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "the database does not answer",
    )
}

/// `ErrorBody` in the contract.
fn error(status: StatusCode, reason: &str, message: &str) -> Response {
    let body = json!({ "reason": reason, "message": message });
    (status, Json(body)).into_response()
}

/// Takes the same time wherever the first difference is, so that a key cannot be guessed byte by byte.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (a, b)| black_box(d | (a ^ b))) == 0
}

#[cfg(test)]
mod tests {
    use super::same;

    #[test]
    fn same_compares_every_byte() {
        assert!(same(b"key", b"key"));
        for other in ["", "ke", "keys", "xey", "kex"] {
            assert!(!same(b"key", other.as_bytes()), "{other}");
        }
    }
}
