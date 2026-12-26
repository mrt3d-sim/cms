#![allow(clippy::disallowed_methods)] // The tests import as the command line does.

mod common;

use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    http::{HeaderMap, Request, header::AUTHORIZATION},
};
use cms::{
    auth::Publisher,
    content::{DOCUMENTS, TEXTS, sections},
    store,
};
use common::{
    OLD_SEED, PREVIEW_KEY, SEED, TestDb, cms, config,
    contract::{check, contract, declared},
    fill_as_version_1,
    http::{self, Answer},
    unreachable_pool,
};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use tower::ServiceExt;

const PREVIEW: [(&str, &str); 1] = [("CMS_PREVIEW_KEY", PREVIEW_KEY)];

async fn get(pool: &PgPool, path: &str) -> Answer {
    get_as(pool, path, "").await
}

async fn get_as(pool: &PgPool, path: &str, authorization: &str) -> Answer {
    let app = cms::router(pool.clone(), config(&PREVIEW));
    let who = HeaderMap::from_iter([(AUTHORIZATION, authorization.parse().unwrap())]);
    http::get(&app, path, &who).await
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

#[test]
fn texts_are_the_site_texts_of_the_contract() {
    let Some(contract) = contract() else { return };
    let schema = &contract["components"]["schemas"]["SiteTexts"];
    let keys: Vec<_> = TEXTS.iter().map(|field| field.key).collect();
    assert_eq!(schema["required"], json!(keys));

    let properties: BTreeSet<_> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(properties.len(), keys.len());
    assert!(keys.iter().all(|key| properties.contains(&key.to_string())));

    for (document, page) in [
        ("page.about", "AboutPage"),
        ("page.accessibility", "AccessibilityPage"),
    ] {
        let schema = &contract["components"]["schemas"][page]["properties"]["sections"];
        assert_eq!(schema["required"], json!(sections(document)), "{page}");
    }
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
    const DRAFTS: &str = "/api/v1/preview";
    let key = format!("Bearer {PREVIEW_KEY}");
    let mut checked = BTreeSet::new();

    for (pool, path, status) in [
        (&up, "/healthz", 200),
        (&up, "/readyz", 200),
        (&down, "/healthz", 200),
        (&down, "/readyz", 503),
        (&up, LATEST, 404),
        (&down, LATEST, 503),
        (&down, DRAFTS, 503),
        (&up, DRAFTS, 409),
    ] {
        let response = get_as(pool, path, &key).await;
        assert_eq!(response.status, status, "{path}");
        checked.insert(check(&contract, "get", path, &response));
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
        checked.insert(check(&contract, "get", BY_ID, &response));
    }

    let latest = get(&up, LATEST).await;
    checked.insert(check(&contract, "get", LATEST, &latest));
    assert_eq!(latest.body.as_bytes(), SEED);
    assert_eq!(latest.header("release-id"), "1");
    let sha256: String = sqlx::query_scalar("SELECT encode(sha256($1), 'hex')")
        .bind(latest.body.as_bytes())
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
        let response = get_as(&up, DRAFTS, authorization).await;
        assert_eq!(response.status, status, "{authorization:?}");
        checked.insert(check(&contract, "get", DRAFTS, &response));
        assert_eq!(response.body.as_bytes() == SEED, status == 200);
    }
    // The key is checked before the database is asked.
    assert_eq!(get(&down, DRAFTS).await.status, 401);

    // The others are in the tests for feedback.
    let declared = declared(&contract, |path| !path.starts_with("/api/v1/feedback"));
    assert_eq!(checked, declared);
    db.drop().await;
}

#[tokio::test]
async fn a_release_with_pages_follows_the_contract() {
    let Some(contract) = contract() else { return };
    let Some(db) = TestDb::create("contract_pages").await else {
        return;
    };
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    let mut pages: Value = serde_json::from_str(include_str!("../seed/pages.json")).unwrap();
    // Everything that the form can make, and not in its one form yet.
    let everything = json!([
        { "type": "heading", "level": 1, "text": [{ "text": " Kata " }] },
        { "type": "heading", "level": 2, "text": [{ "text": "Kata" }] },
        { "type": "paragraph", "text": [{ "text": "Kata", "bold": true }, { "text": " lain", "italic": true, "href": "/#facts" }] },
        { "type": "list", "ordered": true, "items": [[{ "text": "Kata" }], [{ "text": "" }]] },
        { "type": "list", "ordered": false, "items": [[{ "text": "Kata", "href": "https://example.org/a" }]] },
        { "type": "quote", "text": [{ "text": "Kata" }] },
    ]);
    pages["about"]["intro"]["id"] = everything;
    pages["accessibility"]["title"]["en"] = "Another title".into();
    let mut bundle: Value = serde_json::from_slice(SEED).unwrap();
    bundle["pages"] = pages;
    let bundle = bundle.to_string();
    store::import(&pool, bundle.as_bytes(), &Publisher::of_the_command_line())
        .await
        .unwrap();
    let latest = get(&pool, "/api/v1/releases/latest").await;
    check(&contract, "get", "/api/v1/releases/latest", &latest);
    let intro = &latest.json()["pages"]["about"]["intro"]["id"];
    assert_eq!(intro[0]["text"], json!([{ "text": "Kata" }]));
    assert_eq!(intro[3]["items"].as_array().unwrap().len(), 1);
    assert_eq!(latest.json()["pages"].as_object().unwrap().len(), 2);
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
        check(&contract, "get", of, &response);
        assert!(response.body.as_bytes() == OLD_SEED, "{path}");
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
        let app = cms::router(pool.clone(), config(&PREVIEW));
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
        let response = cms::router(down.clone(), config(&[]))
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
    assert_eq!(tables, 9);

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
    let is_filled = |document: &&&str| !document.starts_with("page.");
    assert_eq!(saves as usize, DOCUMENTS.iter().filter(is_filled).count());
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
    // `deploy.sh cms-fresh` in platform looks for these two words, to see that the image is new enough.
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("cms fresh")
    );
}

#[tokio::test]
async fn process_starts_the_history_again_only_after_a_yes() {
    let Some(db) = TestDb::create("fresh").await else {
        return;
    };
    let dsn = db.options.to_url_lossy().to_string();
    let fresh = |answer: &str| run(&dsn, "fresh", answer.as_bytes());
    let (ok, log) = fresh("yes\n");
    assert!(!ok && log.contains("release 1 does not exist"), "{log}");

    let (ok, log) = run(&dsn, "import", SEED);
    assert!(ok, "{log}");
    let (ok, log) = fresh("");
    assert!(ok && log.contains("nothing to empty"), "{log}");
    let pool = db.pool().await;
    let publisher = Publisher::of_the_command_line();
    store::publish(&pool, None, &publisher).await.unwrap();
    let old = store::latest_release(&pool).await.unwrap().unwrap();

    // The end of the input is also what a lost connection leaves.
    for answer in ["", "\n", "no\n", "y\n", "YES\n", "yes, do it\n"] {
        let (ok, log) = fresh(answer);
        assert!(!ok && log.contains("nothing was changed"), "{log}");
        assert!(log.contains("2 releases, 11 revisions, 11 drafts"), "{log}");
        assert!(log.contains(&old.sha256), "{log}");
        assert_eq!(store::latest_id(&pool).await.unwrap(), 2);
    }
    let (ok, log) = fresh("yes\n");
    assert!(ok, "{log}");
    let first = store::latest_release(&pool).await.unwrap().unwrap();
    assert_eq!((first.id, first.sha256), (1, old.sha256));
    assert!(first.bundle == SEED);
    let (ok, log) = fresh("yes\n");
    assert!(ok && log.contains("nothing to empty"), "{log}");
    db.drop().await;
}
