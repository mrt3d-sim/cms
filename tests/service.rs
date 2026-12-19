mod common;

use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use axum::{
    body::{Body, to_bytes},
    http::{Request, header::CONTENT_TYPE},
};
use cms::content::TEXTS;
use common::{TestDb, required};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use tower::ServiceExt;

struct Response {
    status: u16,
    content_type: String,
    body: Value,
}

async fn get(pool: &PgPool, path: &str) -> Response {
    let request = Request::get(path).body(Body::empty()).unwrap();
    let response = cms::router(pool.clone()).oneshot(request).await.unwrap();
    Response {
        status: response.status().as_u16(),
        content_type: response.headers()[CONTENT_TYPE].to_str().unwrap().into(),
        body: serde_json::from_slice(&to_bytes(response.into_body(), 1 << 20).await.unwrap())
            .unwrap(),
    }
}

/// A pool whose server refuses every connection.
fn unreachable_pool() -> PgPool {
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    PgPool::connect_lazy(&format!("postgres://cms@{closed}/cms")).unwrap()
}

#[tokio::test]
async fn readyz_follows_the_database() {
    let Some(db) = TestDb::create("readyz").await else {
        return;
    };
    let pool = db.pool().await;
    let up = json!({ "status": "ready", "checks": { "postgres": "ok" } });
    let down = json!({ "status": "not_ready", "checks": { "postgres": "fail" } });

    let response = get(&pool, "/readyz").await;
    assert_eq!((response.status, response.body), (200, up.clone()));

    db.admin_sql("ALTER DATABASE {} ALLOW_CONNECTIONS false")
        .await;
    db.admin_sql("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{}'")
        .await;
    let response = get(&pool, "/readyz").await;
    assert_eq!((response.status, response.body), (503, down));
    assert_eq!(get(&pool, "/healthz").await.status, 200);

    db.admin_sql("ALTER DATABASE {} ALLOW_CONNECTIONS true")
        .await;
    let response = get(&pool, "/readyz").await;
    assert_eq!((response.status, response.body), (200, up));
    db.drop().await;
}

#[tokio::test]
async fn readyz_does_not_hang_with_the_database() {
    // Accepts connections but never answers.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let dsn = format!("postgres://cms@{}/cms", silent.local_addr().unwrap());
    let start = Instant::now();
    let response = get(&PgPool::connect_lazy(&dsn).unwrap(), "/readyz").await;
    assert_eq!(response.status, 503);
    assert!(start.elapsed() < Duration::from_secs(3));
}

/// The contract of `platform`; `None` (skip) without it, unless `CMS_REQUIRE_PLATFORM=1`.
fn contract() -> Option<Value> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../platform/contracts/cms/openapi.yaml");
    if !file.exists() && !required("CMS_REQUIRE_PLATFORM") {
        eprintln!("skipped: {} not found", file.display());
        return None;
    }
    Some(serde_saphyr::from_str(&std::fs::read_to_string(file).unwrap()).unwrap())
}

#[test]
fn texts_are_the_site_texts_of_the_contract() {
    let Some(contract) = contract() else { return };
    let schema = &contract["components"]["schemas"]["SiteTexts"];
    let keys: Vec<_> = TEXTS.iter().map(|field| field.key).collect();
    assert_eq!(schema["required"], json!(keys));

    let properties: BTreeSet<_> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(properties.len(), keys.len());
    assert!(keys.iter().all(|key| properties.contains(&key.to_string())));
}

#[tokio::test]
async fn responses_match_the_contract() {
    let Some(contract) = contract() else { return };
    let Some(db) = TestDb::create("contract").await else {
        return;
    };
    let (up, down) = (db.pool().await, unreachable_pool());

    for (pool, path, status) in [
        (&up, "/healthz", 200),
        (&up, "/readyz", 200),
        (&down, "/healthz", 200),
        (&down, "/readyz", 503),
    ] {
        let response = get(pool, path).await;
        assert_eq!(response.status, status, "{path}");
        let content = &contract["paths"][path]["get"]["responses"][status.to_string()]["content"];
        let schema = content[&response.content_type]["schema"].as_object();
        let mut schema = schema
            .expect("status and media type are in the contract")
            .clone();
        schema.insert("components".into(), contract["components"].clone());
        let validator = jsonschema::draft202012::new(&schema.into()).unwrap();
        assert!(
            !validator.is_valid(&json!({ "status": "unknown" })),
            "{path}"
        );
        validator
            .validate(&response.body)
            .unwrap_or_else(|e| panic!("{path} {status}: {e}"));
    }
    db.drop().await;
}

fn cms(dsn: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cms"));
    command
        .env("CMS_POSTGRES_DSN", dsn)
        .env("CMS_ADDR", "127.0.0.1:0")
        .stdout(Stdio::piped());
    command
}

#[test]
fn process_fails_without_a_valid_dsn_and_does_not_print_it() {
    for (dsn, message) in [
        ("", "CMS_POSTGRES_DSN is not set"),
        (
            "postgres://u:hunter2@db:port/x",
            "not a valid PostgreSQL URL",
        ),
    ] {
        let output = cms(dsn).output().unwrap();
        let log = String::from_utf8(output.stdout).unwrap();
        assert!(!output.status.success());
        assert!(log.contains(message), "{log}");
        assert!(!log.contains("hunter2"), "{log}");
    }
}

#[tokio::test]
async fn process_migrates_serves_and_stops_on_sigterm() {
    let Some(db) = TestDb::create("process").await else {
        return;
    };
    let dsn = format!("{}&hint=hunter2", db.options.to_url_lossy());
    let mut process = cms(&dsn).spawn().unwrap();
    let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
    let mut log = Vec::new();
    let addr = loop {
        let line = lines
            .next()
            .expect("cms stopped before it listened")
            .unwrap();
        let entry: Value = serde_json::from_str(&line).expect("a log line is JSON");
        assert_eq!(entry["service"], "cms", "{line}");
        assert_eq!(entry["level"], "INFO", "{line}");
        log.push(line);
        if entry["msg"] == "listening" {
            break entry["addr"].as_str().unwrap().to_owned();
        }
    };

    // Never finishes its request; it must not block the shutdown.
    let mut stuck = TcpStream::connect(&addr).unwrap();
    stuck.write_all(b"GET /healthz").unwrap();
    let mut stream = TcpStream::connect(&addr).unwrap();
    stream
        .write_all(b"GET /readyz HTTP/1.1\r\nHost: cms\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    let tables: i64 = sqlx::query_scalar("SELECT count(*) FROM cms._sqlx_migrations")
        .fetch_one(&db.pool().await)
        .await
        .unwrap();
    assert_eq!(tables, 2);

    let kill = format!("kill -TERM {}", process.id());
    assert!(
        Command::new("sh")
            .args(["-c", &kill])
            .status()
            .unwrap()
            .success()
    );
    let start = Instant::now();
    assert!(process.wait().unwrap().success());
    assert!(start.elapsed() < Duration::from_secs(8));
    log.extend(lines.map(Result::unwrap));
    assert!(log.last().unwrap().contains("stopped"), "{log:?}");
    assert!(!log.concat().contains("hunter2"), "{log:?}");
    db.drop().await;
}
