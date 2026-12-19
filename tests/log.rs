//! In its own process, because the log goes to a subscriber that these tests set.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
};

use axum::{body::Body, http::Request};
use cms::auth::{Role, create_user};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// Receives the log of this thread until the guard is dropped.
    fn start() -> (Self, tracing::subscriber::DefaultGuard) {
        let log = Self::default();
        let writer = log.clone();
        let guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .event_format(cms::log::JsonLines)
                .with_writer(move || writer.clone())
                .finish(),
        );
        (log, guard)
    }

    /// The lines written since the last call.
    fn take(&self) -> Vec<Value> {
        let bytes = std::mem::take(&mut *self.0.lock().unwrap());
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("hunter2"), "{text}");
        text.lines()
            .map(|line| serde_json::from_str(line).expect("a log line is JSON"))
            .collect()
    }
}

#[tokio::test]
async fn lines_have_the_shared_fields_and_the_request_id() {
    let (log, _guard) = Log::start();

    tracing::info!(
        level = "mine",
        error = "cause",
        count = 3,
        quoted = "a\"b\nc",
        "started"
    );
    let lines = log.take();
    assert_eq!(lines.len(), 1);
    let line = lines[0].as_object().unwrap();
    let keys: Vec<_> = line.keys().collect();
    assert_eq!(
        keys,
        ["count", "err", "level", "msg", "quoted", "service", "ts"]
    );
    assert_eq!(line["level"], "INFO");
    assert_eq!(line["service"], "cms");
    assert_eq!(line["msg"], "started");
    assert_eq!(line["count"], 3);
    assert_eq!(line["err"], "cause");
    assert_eq!(line["quoted"], "a\"b\nc");
    let ts = line["ts"].as_str().unwrap();
    assert!(
        &ts[10..11] == "T" && ts.starts_with("20") && ts.ends_with('Z'),
        "{ts}"
    );

    // Port 1 refuses the connection, so `/readyz` answers 503 and logs the cause.
    let pool = PgPool::connect_lazy("postgres://cms:hunter2@127.0.0.1:1/cms").unwrap();
    for (sent, kept) in [
        (Some("web-42_a.B"), true),
        (Some("two words"), false),
        (None, false),
    ] {
        let mut request = Request::get("/readyz");
        if let Some(id) = sent {
            request = request.header("X-Request-ID", id);
        }
        let response = cms::router(pool.clone(), common::config(None))
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 503);
        let id = response.headers()["x-request-id"].to_str().unwrap();
        assert_eq!(sent == Some(id), kept, "{sent:?} became {id}");
        assert!((1..=64).contains(&id.len()));

        let lines = log.take();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["level"], "ERROR");
        assert_eq!(lines[0]["request_id"], id);
        assert!(lines[0]["err"].is_string());
    }
}

#[tokio::test]
async fn sign_in_lines_name_accounts_but_no_secrets() {
    let Some(db) = common::TestDb::create("log").await else {
        return;
    };
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    let passphrase = "correct hunter2 battery";
    create_user(&pool, "dida", Role::Owner, passphrase.into())
        .await
        .unwrap();
    let app = cms::router(pool, common::config(None));
    let (log, _guard) = Log::start();

    let mut events = Vec::new();
    for (login, passphrase) in [
        ("dida", passphrase),
        ("dida", "wrong"),
        // The passphrase in the login field.
        ("hunter2", "x"),
        ("dida", "wrong"),
        ("dida", "wrong"),
        ("dida", "wrong"),
        ("dida", "wrong"),
        ("dida", "wrong"),
    ] {
        let body = format!("login={login}&passphrase={}", passphrase.replace(' ', "+"));
        let request = Request::post("/sign-in")
            .header("Origin", "http://localhost:8082")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        // `take` looks for the passphrase.
        let lines = log.take();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        assert_eq!(
            line["request_id"],
            *response.headers()["x-request-id"].to_str().unwrap()
        );
        for cookie in response.headers().get_all("set-cookie") {
            let secret = cookie.to_str().unwrap().split(['=', ';']).nth(1).unwrap();
            assert!(!line.to_string().contains(secret));
        }
        events.push((
            line["msg"].clone(),
            line["login"].as_str().map(str::to_owned),
        ));
    }
    let expected = [
        ("signed in", Some("dida")),
        ("sign-in failed", Some("dida")),
        ("sign-in failed", None),
        ("sign-in failed", Some("dida")),
        ("sign-in failed", Some("dida")),
        ("sign-in failed", Some("dida")),
        ("sign-in failed", Some("dida")),
        ("sign-in limit reached", Some("dida")),
    ];
    for (event, (msg, login)) in events.iter().zip(expected) {
        assert_eq!((event.0.as_str(), event.1.as_deref()), (Some(msg), login));
    }
    db.drop().await;
}
