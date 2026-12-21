#![allow(clippy::disallowed_methods)] // The tests import as the command line does.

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
    http::{HeaderMap, Request, header::AUTHORIZATION},
};
use cms::{
    auth::Publisher,
    content::{DOCUMENTS, TEXTS},
    store,
};
use common::{OLD_SEED, PREVIEW_KEY, SEED, TestDb, cms, config, fill_as_version_1, required};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use tower::ServiceExt;

struct Response {
    status: u16,
    headers: HeaderMap,
    bytes: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> &str {
        self.headers[name].to_str().unwrap()
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap()
    }
}

async fn get(pool: &PgPool, path: &str) -> Response {
    get_as(pool, path, "").await
}

async fn get_as(pool: &PgPool, path: &str, authorization: &str) -> Response {
    let request = Request::get(path)
        .header(AUTHORIZATION, authorization)
        .body(Body::empty())
        .unwrap();
    let app = cms::router(pool.clone(), config(Some(PREVIEW_KEY)));
    let response = app.oneshot(request).await.unwrap();
    Response {
        status: response.status().as_u16(),
        headers: response.headers().clone(),
        bytes: to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap()
            .to_vec(),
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
    assert_eq!((response.status, response.json()), (200, up.clone()));

    db.admin_sql("ALTER DATABASE {} ALLOW_CONNECTIONS false")
        .await;
    db.admin_sql("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{}'")
        .await;
    let response = get(&pool, "/readyz").await;
    assert_eq!((response.status, response.json()), (503, down));
    assert_eq!(get(&pool, "/healthz").await.status, 200);

    db.admin_sql("ALTER DATABASE {} ALLOW_CONNECTIONS true")
        .await;
    let response = get(&pool, "/readyz").await;
    assert_eq!((response.status, response.json()), (200, up));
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

/// Validates status, media type, body and required headers; returns the key of what it checked.
fn check(contract: &Value, path: &str, response: &Response) -> (String, String) {
    let status = response.status.to_string();
    let mut declared = &contract["paths"][path]["get"]["responses"][&status];
    if let Some(reference) = declared["$ref"].as_str() {
        declared = contract.pointer(&reference[1..]).unwrap();
    }
    let validator = |schema: &Value| {
        let mut schema = schema
            .as_object()
            .unwrap_or_else(|| panic!("{path} {status} is not in the contract"))
            .clone();
        schema.insert("components".into(), contract["components"].clone());
        jsonschema::draft202012::new(&schema.into()).unwrap()
    };

    let body = validator(&declared["content"][response.header("content-type")]["schema"]);
    assert!(!body.is_valid(&json!({ "status": "unknown" })), "{path}");
    body.validate(&response.json())
        .unwrap_or_else(|e| panic!("{path} {status}: {e}"));
    for (name, header) in declared["headers"].as_object().into_iter().flatten() {
        assert_eq!(header["required"], true, "{name}");
        let text = response.header(name);
        let value = match header["schema"]["type"].as_str() {
            Some("string") => json!(text),
            _ => serde_json::from_str(text).unwrap(),
        };
        validator(&header["schema"])
            .validate(&value)
            .unwrap_or_else(|e| panic!("{path} {name}: {e}"));
    }
    assert!((1..=64).contains(&response.header("x-request-id").len()));
    assert_eq!(response.header("x-content-type-options"), "nosniff");
    (path.into(), status)
}

#[tokio::test]
async fn responses_match_the_contract() {
    let Some(contract) = contract() else { return };
    let Some(db) = TestDb::create("contract").await else {
        return;
    };
    let (up, down) = (db.pool().await, unreachable_pool());
    cms::migrate(&up).await.unwrap();

    const LATEST: &str = "/api/v1/releases/latest";
    const BY_ID: &str = "/api/v1/releases/{release_id}";
    const PREVIEW: &str = "/api/v1/preview";
    let key = format!("Bearer {PREVIEW_KEY}");
    let mut checked = BTreeSet::new();

    for (pool, path, status) in [
        (&up, "/healthz", 200),
        (&up, "/readyz", 200),
        (&down, "/healthz", 200),
        (&down, "/readyz", 503),
        (&up, LATEST, 404),
        (&down, LATEST, 503),
        (&down, PREVIEW, 503),
        (&up, PREVIEW, 409),
    ] {
        let response = get_as(pool, path, &key).await;
        assert_eq!(response.status, status, "{path}");
        checked.insert(check(&contract, path, &response));
    }
    assert_eq!(get(&up, LATEST).await.json()["reason"], "no_release");

    store::import(&up, SEED, &Publisher::of_the_command_line())
        .await
        .unwrap();
    for (pool, id, status) in [
        (&up, "1", 200),
        (&up, "2", 404),
        (&up, "0", 404),
        (&up, "one", 404),
        (&up, "99999999999", 404),
        (&up, "%ff", 404),
        (&down, "1", 503),
    ] {
        let response = get(pool, &format!("/api/v1/releases/{id}")).await;
        assert_eq!(response.status, status, "{id}");
        checked.insert(check(&contract, BY_ID, &response));
    }

    let latest = get(&up, LATEST).await;
    checked.insert(check(&contract, LATEST, &latest));
    assert_eq!(latest.bytes, SEED);
    assert_eq!(latest.header("release-id"), "1");
    let sha256: String = sqlx::query_scalar("SELECT encode(sha256($1), 'hex')")
        .bind(&latest.bytes)
        .fetch_one(&up)
        .await
        .unwrap();
    assert_eq!(latest.header("etag"), format!("\"{sha256}\""));

    for (authorization, status) in [
        (key.as_str(), 200),
        (&format!("bearer {PREVIEW_KEY}"), 200),
        ("", 401),
        ("Bearer", 401),
        ("Bearer ", 401),
        (&key.replace("test", "tesu"), 401),
        (&format!("{key} "), 401),
        (&key.replace("Bearer", "Basic"), 401),
        (PREVIEW_KEY, 401),
    ] {
        let response = get_as(&up, PREVIEW, authorization).await;
        assert_eq!(response.status, status, "{authorization:?}");
        checked.insert(check(&contract, PREVIEW, &response));
        assert_eq!(response.bytes == SEED, status == 200);
    }
    // The key is checked before the database is asked.
    assert_eq!(get(&down, PREVIEW).await.status, 401);

    let declared: BTreeSet<_> = contract["paths"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(path, item)| {
            let responses = item["get"]["responses"].as_object().unwrap();
            responses
                .keys()
                .map(|status| (path.clone(), status.clone()))
        })
        .collect();
    assert_eq!(checked, declared);
    db.drop().await;
}

#[tokio::test]
async fn a_release_of_version_1_keeps_its_bytes() {
    let Some(contract) = contract() else { return };
    let Some(db) = TestDb::create("contract_old").await else {
        return;
    };
    let pool = db.pool().await;
    fill_as_version_1(&pool, OLD_SEED).await;
    cms::migrate(&pool).await.unwrap();
    for (path, of) in [
        ("/api/v1/releases/latest", "/api/v1/releases/latest"),
        ("/api/v1/releases/1", "/api/v1/releases/{release_id}"),
    ] {
        let response = get(&pool, path).await;
        check(&contract, of, &response);
        assert!(response.bytes == OLD_SEED, "{path}");
    }
    let key = format!("Bearer {PREVIEW_KEY}");
    let preview = get_as(&pool, "/api/v1/preview", &key).await;
    assert_eq!(preview.json()["schema_version"], 2);
    db.drop().await;
}

#[tokio::test]
async fn other_origins_may_only_read_health_and_releases() {
    const DOCS: &str = "http://localhost:4322";
    let pool = unreachable_pool();
    pool.close().await; // Fails at once; the headers do not depend on the status.
    let allowed = async |method: &str, path: &str, origin: &str| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("Origin", origin)
            .body(Body::empty())
            .unwrap();
        let app = cms::router(pool.clone(), config(Some(PREVIEW_KEY)));
        let response = app.oneshot(request).await.unwrap();
        let header = |name| {
            let value = response.headers().get(name)?;
            Some(value.to_str().unwrap().to_owned())
        };
        assert_eq!(header("access-control-allow-credentials"), None);
        let origin = header("access-control-allow-origin");
        let exposed = header("access-control-expose-headers");
        assert_eq!(origin.is_some(), exposed.is_some());
        assert!(exposed.is_none_or(|names| names == "ETag, Release-Id, X-Request-ID"));
        origin
    };
    for path in [
        "/healthz",
        "/readyz",
        "/api/v1/releases/latest",
        "/api/v1/releases/1",
    ] {
        assert_eq!(allowed("GET", path, DOCS).await.as_deref(), Some(DOCS));
        for origin in [
            "http://localhost:4321",
            "null",
            "http://localhost:4322.example.org",
        ] {
            assert_eq!(allowed("GET", path, origin).await, None, "{path} {origin}");
        }
        assert_eq!(allowed("POST", path, DOCS).await, None, "{path}");
    }
    for path in ["/api/v1/preview", "/sign-in", "/admin", "/", "/nope"] {
        assert_eq!(allowed("GET", path, DOCS).await, None, "{path}");
        assert_eq!(allowed("POST", path, DOCS).await, None, "{path}");
    }
}

#[tokio::test]
async fn unknown_paths_and_a_missing_preview_key() {
    let down = unreachable_pool();
    for path in ["/nope", "/api/v1/nope", "/api/v1/releases/"] {
        let response = get(&down, path).await;
        assert_eq!(response.status, 404);
        assert_eq!(response.json()["reason"], "not_found");
        assert!(!response.header("x-request-id").is_empty());
    }
    for authorization in ["", "Bearer", "Bearer ", "Bearer x"] {
        let request = Request::get("/api/v1/preview")
            .header(AUTHORIZATION, authorization)
            .body(Body::empty())
            .unwrap();
        let response = cms::router(down.clone(), config(None))
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{authorization:?}");
    }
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
    assert_eq!(tables, 8);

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

/// Runs `cms <command>` with a bundle on stdin. Whether it went well, and what it logged.
fn run(dsn: &str, command: &str, bundle: &[u8]) -> (bool, String) {
    let mut process = cms(dsn).arg(command).stdin(Stdio::piped()).spawn().unwrap();
    process.stdin.take().unwrap().write_all(bundle).unwrap();
    let output = process.wait_with_output().unwrap();
    let log = String::from_utf8(output.stdout).unwrap();
    (output.status.success(), log)
}

#[tokio::test]
async fn process_seeds_an_empty_cms_once() {
    let Some(db) = TestDb::create("seed").await else {
        return;
    };
    let dsn = db.options.to_url_lossy().to_string();
    let (ok, log) = run(&dsn, "seed", b"{}");
    assert!(!ok, "an empty cms needs a bundle: {log}");

    // As two people who run `make up` at once, with the bundle of either version.
    let logs = std::thread::scope(|scope| {
        let runs = [OLD_SEED, SEED].map(|bundle| scope.spawn(|| run(&dsn, "seed", bundle)));
        runs.map(|run| run.join().unwrap())
    });
    assert!(logs.iter().all(|(ok, _)| *ok), "{logs:?}");
    let imported = logs.iter().filter(|(_, log)| log.contains("\"imported\""));
    assert_eq!(imported.count(), 1, "{logs:?}");
    let nothing = logs
        .iter()
        .filter(|(_, log)| log.contains("nothing changed"));
    assert_eq!(nothing.count(), 1, "{logs:?}");

    let pool = db.pool().await;
    let first = store::latest_release(&pool).await.unwrap().unwrap();
    assert_eq!(first.id, 1);
    let version = serde_json::from_slice::<Value>(&first.bundle).unwrap();
    assert_eq!(version["schema_version"], 2);
    // Whatever comes later: the service has content.
    for bundle in [SEED, OLD_SEED, b"not a bundle"] {
        let (ok, log) = run(&dsn, "seed", bundle);
        assert!(ok && log.contains("nothing changed"), "{log}");
    }
    let (ok, log) = run(&dsn, "import", SEED);
    assert!(!ok && log.contains("already"), "{log}");
    let saves: i64 = sqlx::query_scalar("SELECT count(*) FROM cms.revisions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(saves as usize, DOCUMENTS.len());
    assert_eq!(store::latest_id(&pool).await.unwrap(), 1);
    db.drop().await;
}

#[tokio::test]
async fn process_imports_stdin_into_an_empty_cms_only() {
    let Some(db) = TestDb::create("import").await else {
        return;
    };
    let dsn = db.options.to_url_lossy().to_string();
    let import = |bundle: &[u8]| run(&dsn, "import", bundle);

    let invalid = String::from_utf8(SEED.into())
        .unwrap()
        .replace("\"Pause video\"", "\"\"")
        .replace("Putar video", "Video resmi");
    let (ok, log) = import(invalid.as_bytes());
    assert!(!ok);
    assert!(log.contains("hero.pause: en is empty"), "{log}");
    assert!(log.contains("hero.play: id speaks"), "{log}");

    let (ok, log) = import(SEED);
    assert!(ok, "{log}");
    assert!(log.contains(r#""release":1"#), "{log}");

    let (ok, log) = import(SEED);
    assert!(!ok);
    assert!(log.contains("already"), "{log}");
    assert_eq!(store::latest_id(&db.pool().await).await.unwrap(), 1);
    db.drop().await;

    let output = cms(&dsn).arg("imprt").output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stdout).unwrap().contains("usage"));
}
