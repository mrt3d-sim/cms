//! Cloudflare's check against robots, made here. The token says what it answers.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    http::{StatusCode, header::LOCATION},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use tokio::{net::TcpListener, time::sleep};

pub const SITE_KEY: &str = "site-key-of-a-test";
/// In no log line, see `Log`.
pub const KEY: &str = "hunter2-of-turnstile";

pub struct FakeTurnstile {
    url: String,
    /// The body of each question.
    asked: Arc<Mutex<Vec<Value>>>,
}

impl FakeTurnstile {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::<Mutex<Vec<Value>>>::default();
        let questions = asked.clone();
        let verify = async move |Json(question): Json<Value>| {
            let token = question["response"].as_str().unwrap().to_owned();
            questions.lock().unwrap().push(question);
            answer(&token).await
        };
        let elsewhere = async || Json(json!({ "success": true }));
        let app = Router::new()
            .route("/turnstile/v0/siteverify", post(verify))
            .route("/elsewhere", post(elsewhere));
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { url, asked }
    }

    /// The form is open with these. A request says in `X-Real-IP` where it comes from.
    pub fn variables(&self) -> [(&str, &str); 4] {
        [
            ("CMS_TURNSTILE_SITE_KEY", SITE_KEY),
            ("CMS_TURNSTILE_KEY", KEY),
            ("CMS_TURNSTILE_URL", &self.url),
            ("CMS_CLIENT_ADDRESS_HEADER", "X-Real-IP"),
        ]
    }

    /// The questions since the last call.
    pub fn asked(&self) -> Vec<Value> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

async fn answer(token: &str) -> Response {
    let refused = |code| Json(json!({ "success": false, "error-codes": [code] })).into_response();
    match token {
        "good" => Json(json!({ "success": true, "error-codes": [] })).into_response(),
        "wrong key" => refused("invalid-input-secret"),
        "no key" => refused("missing-input-secret"),
        "own fault" => refused("internal-error"),
        "page" => "<html>hunter2</html>".into_response(),
        "other JSON" => Json(json!({ "success": "hunter2" })).into_response(),
        "fault" => StatusCode::BAD_GATEWAY.into_response(),
        "moved" => (StatusCode::TEMPORARY_REDIRECT, [(LOCATION, "/elsewhere")]).into_response(),
        "silent" => {
            sleep(Duration::from_secs(20)).await;
            refused("internal-error")
        }
        _ => refused("timeout-or-duplicate"),
    }
}
