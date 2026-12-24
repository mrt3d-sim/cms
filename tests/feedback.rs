//! Feedback of visitors: what the landing page may send, what the public may read of it, and the inbox in the admin.

mod common;

use std::{
    collections::BTreeSet,
    net::SocketAddr,
    process::Stdio,
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{HeaderMap, Request, header},
};
use cms::feedback::{New, View, clean_up, delete_old, insert, new_reference};
use common::{
    TestDb,
    auth::{FakeAuth, session},
    cms, config,
    contract::{check, contract, declared, validator},
    http::{self, Answer, check_page, fields},
    turnstile::{FakeTurnstile, KEY, SITE_KEY},
    unreachable_pool,
};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, ConnectOptions, PgPool, Row};
use tokio::time::{sleep, timeout};
use tonic::Code;

const LANDING: &str = "http://localhost:4321";
const PAGE: &str = "/api/v1/feedback";
const ENTRY: &str = "/api/v1/feedback/{reference}";
const JSON: &str = "application/json";

/// With every field of the contract.
fn full() -> Value {
    json!({
        "kind": "looks_wrong",
        "app": "viewer",
        "message": "Contoh pesan.\nBaris kedua.",
        "rating": 4,
        "name": "Contoh Nama",
        "email": "nama@example.org",
        "public": true,
        "lang": "id",
        "view": {
            "floor": "concourse",
            "camera": "12.5,3,-40.25,0,1.7,-38",
            "sim_time": 1_798_000_000,
            "version": "v0.9.0",
        },
        "website": "",
        "turnstile": "good",
    })
}

/// `full` with another value at a JSON pointer, or without the field when it is `None`.
fn with(pointer: &str, value: Option<Value>) -> Value {
    let mut body = full();
    let (parent, field) = pointer.rsplit_once('/').unwrap();
    let parent = body.pointer_mut(parent).unwrap().as_object_mut().unwrap();
    match value {
        Some(value) => parent.insert(field.into(), value),
        None => parent.remove(field),
    };
    body
}

fn request(origin: &str, from: &str, content_type: &str, body: String) -> Request<Body> {
    Request::post(PAGE)
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, content_type)
        .header("X-Real-IP", from)
        .body(Body::from(body))
        .unwrap()
}

/// As the form sends it, from this address.
async fn send(app: &Router, from: &str, body: &Value) -> Answer {
    http::send(app, request(LANDING, from, JSON, body.to_string())).await
}

async fn read(app: &Router, path: &str) -> Answer {
    http::get(app, path, &HeaderMap::new()).await
}

fn reason(answer: &Answer) -> (u16, String) {
    let body = answer.json();
    assert_eq!(body.as_object().unwrap().len(), 2, "{body}");
    (answer.status, body["reason"].as_str().unwrap().to_owned())
}

/// Every query fails at once.
async fn no_database() -> PgPool {
    let pool = unreachable_pool();
    pool.close().await;
    pool
}

async fn migrated(db: &TestDb) -> PgPool {
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    pool
}

async fn count(pool: &PgPool) -> i64 {
    let count = sqlx::query_scalar("SELECT count(*) FROM cms.feedback");
    count.fetch_one(pool).await.unwrap()
}

fn new(message: &str) -> New {
    New {
        kind: "idea".into(),
        app: "web".into(),
        message: message.into(),
        rating: None,
        name: None,
        email: None,
        public_ok: true,
        lang: "en".into(),
        view: View::default(),
    }
}

#[tokio::test]
async fn every_answer_is_the_one_of_the_contract() {
    let Some(contract) = contract() else { return };
    let Some(db) = TestDb::create("feedback_contract").await else {
        return;
    };
    let pool = migrated(&db).await;
    let turnstile = FakeTurnstile::start().await;
    let variables = turnstile.variables();
    let open = cms::router(pool.clone(), config(&variables));
    let closed = cms::router(pool.clone(), config(&[]));
    let down = cms::router(no_database().await, config(&variables));
    let mut checked = BTreeSet::new();

    let sent = send(&open, "192.0.2.1", &full()).await;
    assert_eq!(sent.status, 201, "{}", sent.body);
    checked.insert(check(&contract, "post", PAGE, &sent));
    let code = sent.json()["reference"].as_str().unwrap().to_owned();
    for (app, answer, expected) in [
        (&open, with("/kind", None), (400, "feedback_invalid")),
        (
            &open,
            with("/turnstile", Some(json!("used"))),
            (403, "challenge_failed"),
        ),
        (
            &open,
            with("/message", Some(json!("a".repeat(17_000)))),
            (413, "too_large"),
        ),
        (&closed, full(), (503, "feedback_closed")),
        (&down, full(), (503, "unavailable")),
    ] {
        let refused = send(app, "192.0.2.2", &answer).await;
        assert_eq!(reason(&refused), (expected.0, expected.1.into()));
        checked.insert(check(&contract, "post", PAGE, &refused));
    }

    for _ in 0..4 {
        assert_eq!(send(&open, "192.0.2.1", &full()).await.status, 201);
    }
    let refused = send(&open, "192.0.2.1", &full()).await;
    assert_eq!(reason(&refused), (429, "too_many".into()));
    checked.insert(check(&contract, "post", PAGE, &refused));

    for (app, status) in [(&open, 200), (&closed, 200), (&down, 503)] {
        let page = read(app, PAGE).await;
        assert_eq!(page.status, status);
        checked.insert(check(&contract, "get", PAGE, &page));
    }
    let page = read(&open, PAGE).await.json();
    assert_eq!(
        (&page["open"], &page["site_key"]),
        (&json!(true), &json!(SITE_KEY))
    );
    let page = read(&closed, PAGE).await.json();
    assert_eq!(
        (&page["open"], &page["site_key"]),
        (&json!(false), &Value::Null)
    );

    for (app, code, status) in [
        (&open, code.as_str(), 200),
        (&closed, &code, 200),
        (&down, &code, 503),
        (&open, "2222-2222-2222", 404),
        (&open, &code.to_lowercase(), 404),
        (&open, &code.replace('-', ""), 404),
        (&open, "%ff", 404),
        // A text that is no code never reaches the database.
        (&down, "1", 404),
    ] {
        let answer = read(app, &format!("{PAGE}/{code}")).await;
        assert_eq!(answer.status, status, "{code}");
        checked.insert(check(&contract, "get", ENTRY, &answer));
    }
    for _ in 0..30 {
        read(&open, &format!("{PAGE}/{code}")).await;
    }
    let many = read(&open, &format!("{PAGE}/{code}")).await;
    assert_eq!(reason(&many), (429, "too_many".into()));
    checked.insert(check(&contract, "get", ENTRY, &many));

    assert_eq!(checked, declared(&contract, |path| path.starts_with(PAGE)));
    db.drop().await;
}

/// What the JSON Schema says about a body and what the service does with it are the same.
#[tokio::test]
async fn the_service_accepts_exactly_what_the_schema_accepts() {
    let Some(contract) = contract() else { return };
    let schema = validator(&contract, &contract["components"]["schemas"]["Feedback"]);
    let turnstile = FakeTurnstile::start().await;
    let pool = no_database().await;
    let long = |letter: &str, length| Some(json!(letter.repeat(length)));
    let mut bodies = vec![full()];
    for field in full().as_object().unwrap().keys() {
        bodies.push(with(&format!("/{field}"), None));
        bodies.push(with(&format!("/{field}"), Some(Value::Null)));
        bodies.push(with(&format!("/{field}"), Some(json!([]))));
    }
    for field in ["floor", "camera", "sim_time", "version"] {
        bodies.push(with(&format!("/view/{field}"), None));
        bodies.push(with(&format!("/view/{field}"), Some(Value::Null)));
    }
    let cameras = [
        "1,2,3,4,5",
        "1,2,3,4,5,6,7",
        "1,2,3,4,5,",
        "1,2,3,4,5,6 ",
        "12345,2,3,4,5,6",
        "1234.56,-0,-1234.5,4,5,6",
        "1.234,2,3,4,5,6",
        "1.,2,3,4,5,6",
        ".5,2,3,4,5,6",
        "+1,2,3,4,5,6",
        "--1,2,3,4,5,6",
        "1e3,2,3,4,5,6",
        "NaN,2,3,4,5,6",
        "1,2,3,4,5,٦",
        "",
    ];
    for (pointer, values) in [
        (
            "/kind",
            ["idea", "bug", "Idea", "spam", ""]
                .map(|v| json!(v))
                .to_vec(),
        ),
        (
            "/app",
            ["api-docs", "api_docs", "cms"].map(|v| json!(v)).to_vec(),
        ),
        ("/lang", ["en", "EN", "de"].map(|v| json!(v)).to_vec()),
        (
            "/rating",
            vec![
                json!(0),
                json!(1),
                json!(5),
                json!(6),
                json!(4.5),
                json!("5"),
                json!(99999),
            ],
        ),
        ("/public", vec![json!(false), json!("true"), json!(1)]),
        (
            "/email",
            [
                "a@b",
                "a+c@b.d",
                "a@",
                "@b",
                "ab",
                "a@b@c",
                "a b@c",
                "a@b c",
                " a@b",
                "a@b ",
                "a@b\n",
                "a@b\u{7f}",
                "é@b",
            ]
            .map(|v| json!(v))
            .to_vec(),
        ),
        (
            "/view",
            vec![json!({}), json!({ "floor": "street", "ip": "1" })],
        ),
        (
            "/view/floor",
            ["all", "b1-2", "Street", "a_b", ""]
                .map(|v| json!(v))
                .to_vec(),
        ),
        ("/view/camera", cameras.map(|v| json!(v)).to_vec()),
        (
            "/view/sim_time",
            vec![
                json!(0),
                json!(-1),
                json!(4_102_444_800_i64),
                json!(4_102_444_801_i64),
                json!(1.5),
            ],
        ),
        (
            "/view/version",
            ["0.9.0-rc.1", "v1 ", "v1+2", ""].map(|v| json!(v)).to_vec(),
        ),
        ("/website", vec![json!("x"), json!(" ")]),
        ("/turnstile", vec![json!("")]),
        ("/other", vec![json!("")]),
    ] {
        bodies.extend(values.into_iter().map(|value| with(pointer, Some(value))));
    }
    for (pointer, letter, longest) in [
        ("/message", "😀", 2000),
        ("/name", "é", 80),
        ("/turnstile", "a", 2048),
        ("/view/floor", "a", 20),
        ("/view/version", "a", 40),
    ] {
        bodies.push(with(pointer, long(letter, longest)));
        bodies.push(with(pointer, long(letter, longest + 1)));
    }
    let email = |length: usize| Some(json!(format!("{}@b", "a".repeat(length - 2))));
    bodies.push(with("/email", email(254)));
    bodies.push(with("/email", email(255)));
    // The values without the names, in the order of the contract.
    let names = "kind app message rating name email public lang view website turnstile".split(' ');
    let values: Vec<_> = names.map(|name| full()[name].clone()).collect();
    bodies.extend([json!(values), json!([]), json!("a"), Value::Null]);

    let (mut accepted, mut refused) = (0, 0);
    for body in bodies {
        let app = cms::router(pool.clone(), config(&turnstile.variables()));
        let answer = send(&app, "192.0.2.1", &body).await;
        let is_valid = schema.is_valid(&body);
        assert_eq!(answer.status != 400, is_valid, "{body} {}", answer.body);
        if is_valid {
            accepted += 1;
        } else {
            refused += 1;
            assert_eq!(reason(&answer).1, "feedback_invalid", "{body}");
            assert_eq!(turnstile.asked(), Vec::<Value>::new(), "{body}");
        }
        turnstile.asked();
    }
    assert!(accepted > 25 && refused > 60, "{accepted} {refused}");

    // What a schema cannot say: a text is trimmed first, and it has no control characters.
    for (pointer, wrong) in [
        ("/message", "  \n "),
        ("/message", "a\u{0}b"),
        ("/message", "a\tb"),
        ("/name", " "),
        ("/name", "a\u{1b}[31m"),
    ] {
        let app = cms::router(pool.clone(), config(&turnstile.variables()));
        let answer = send(&app, "192.0.2.1", &with(pointer, Some(json!(wrong)))).await;
        assert_eq!(
            reason(&answer),
            (400, "feedback_invalid".into()),
            "{wrong:?}"
        );
    }
}

#[tokio::test]
async fn whatever_is_no_json_is_refused_as_json() {
    let turnstile = FakeTurnstile::start().await;
    let pool = no_database().await;
    for (content_type, body) in [
        (JSON, String::new()),
        (JSON, "{".into()),
        (JSON, format!("{} x", full())),
        ("text/plain", full().to_string()),
        ("application/x-www-form-urlencoded", "kind=idea".into()),
        ("", full().to_string()),
    ] {
        let app = cms::router(pool.clone(), config(&turnstile.variables()));
        let answer = request(LANDING, "192.0.2.1", content_type, body.clone());
        let answer = http::send(&app, answer).await;
        assert_eq!(reason(&answer), (400, "feedback_invalid".into()), "{body}");
        assert_eq!(answer.header(header::ACCESS_CONTROL_ALLOW_ORIGIN), LANDING);
    }
    assert!(turnstile.asked().is_empty());
}

/// Each request is wrong in this way and in every way that comes after it.
#[tokio::test]
async fn the_checks_come_in_the_order_that_costs_least() {
    let turnstile = FakeTurnstile::start().await;
    let variables = turnstile.variables();
    let pool = no_database().await;
    let too_large = format!("{{{}", "a".repeat(16 * 1024));
    let trap = |token: &str| {
        let mut body = with("/website", Some(json!("x")));
        body["turnstile"] = json!(token);
        body.to_string()
    };
    let other = "http://localhost:4322";

    let closed = cms::router(pool.clone(), config(&[]));
    let answer = request(other, "192.0.2.1", JSON, too_large.clone());
    let answer = http::send(&closed, answer).await;
    assert_eq!(reason(&answer), (503, "feedback_closed".into()));

    let app = cms::router(pool, config(&variables));
    let ask = async |origin: &str, body: &str| {
        let answer = request(origin, "192.0.2.1", JSON, body.into());
        reason(&http::send(&app, answer).await)
    };
    // It does not use up the limit either.
    for _ in 0..9 {
        assert_eq!(
            ask(other, &too_large).await,
            (403, "forbidden_origin".into())
        );
    }
    assert_eq!(ask(LANDING, &too_large).await, (413, "too_large".into()));
    assert_eq!(ask(LANDING, "{").await, (400, "feedback_invalid".into()));
    assert_eq!(
        ask(LANDING, &trap("used")).await,
        (400, "feedback_invalid".into())
    );
    assert!(turnstile.asked().is_empty());
    let refused = with("/turnstile", Some(json!("used"))).to_string();
    assert_eq!(
        ask(LANDING, &refused).await,
        (403, "challenge_failed".into())
    );
    assert_eq!(
        ask(LANDING, &full().to_string()).await,
        (503, "unavailable".into())
    );
    assert_eq!(turnstile.asked().len(), 2);
    assert_eq!(ask(LANDING, &too_large).await, (429, "too_many".into()));
    assert_eq!(
        ask(other, &too_large).await,
        (403, "forbidden_origin".into())
    );
}

#[tokio::test]
async fn only_the_landing_page_sends_and_reads_from_another_origin() {
    let turnstile = FakeTurnstile::start().await;
    let mut variables = turnstile.variables().to_vec();
    variables.push(("CMS_LANDING_URL", "https://Sim.example.org/id/"));
    let app = cms::router(no_database().await, config(&variables));
    let ask = async |method: &str, path: &str, origin: Option<&str>| {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        let request = request.header("Cookie", "mrt3d_access=a");
        http::send(&app, request.body(Body::empty()).unwrap()).await
    };
    let entry = "/api/v1/feedback/2222-2222-2222";
    let own = "https://sim.example.org";
    for (method, path, status) in [
        ("GET", PAGE, 503),
        ("GET", entry, 503),
        ("GET", "/api/v1/feedback/1", 404),
        ("OPTIONS", PAGE, 204),
        ("OPTIONS", entry, 204),
        ("POST", PAGE, 400),
    ] {
        let answer = ask(method, path, Some(own)).await;
        assert_eq!(answer.status, status, "{method} {path}");
        assert_eq!(answer.header("access-control-allow-origin"), own);
        assert_eq!(answer.header("access-control-allow-credentials"), "");
        assert_eq!(
            answer.header("access-control-expose-headers"),
            "Retry-After, X-Request-ID"
        );
        assert_eq!(answer.header("vary"), "Origin");
        assert_eq!(answer.header("cache-control"), "no-store");
        assert!(!answer.headers.contains_key("set-cookie"));
        if method == "OPTIONS" {
            assert_eq!(answer.header("access-control-allow-methods"), "GET, POST");
            assert_eq!(
                answer.header("access-control-allow-headers"),
                "Content-Type"
            );
        }
        for origin in [
            None,
            Some("null"),
            Some("http://localhost:4321"),
            // The service itself: its admin has no form for this.
            Some(http::ORIGIN),
            Some("http://sim.example.org"),
            Some("https://sim.example.org:443"),
            Some("https://sim.example.org.example.net"),
        ] {
            let answer = ask(method, path, origin).await;
            let expected = if method == "POST" { 403 } else { status };
            assert_eq!(answer.status, expected, "{method} {path} {origin:?}");
            assert_eq!(
                answer.header("access-control-allow-origin"),
                "",
                "{origin:?}"
            );
            assert_eq!(answer.header("vary"), "Origin");
        }
    }

    // Every other route is as strict as it was, the ones beside these too.
    for path in [
        "/",
        "/healthz",
        "/sign-in",
        "/admin",
        "/admin/feedback",
        "/admin/content/hero",
        "/admin/releases/publish",
        "/api/v1/preview",
        "/api/v1/releases/latest",
        "/api/v1/feedback/",
        "/api/v1/feedback/a/b",
        "/nope",
    ] {
        for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
            let answer = ask(method, path, Some(own)).await;
            assert_eq!(answer.status, 403, "{method} {path}");
            assert_eq!(answer.header("access-control-allow-origin"), "", "{path}");
        }
        let answer = ask("GET", path, Some(own)).await;
        assert_eq!(answer.header("access-control-allow-origin"), "", "{path}");
    }
}

#[tokio::test]
async fn what_turnstile_says() {
    let (log, _guard) = common::Log::start();
    let turnstile = FakeTurnstile::start().await;
    let pool = no_database().await;
    let ask = async |token: &str| {
        let app = cms::router(pool.clone(), config(&turnstile.variables()));
        let answer = send(&app, "192.0.2.1", &with("/turnstile", Some(json!(token)))).await;
        let problem = answer.json()["message"].as_str().unwrap().to_owned();
        (reason(&answer), problem)
    };
    let robots = (503, "unavailable".to_owned());
    for token in [
        "wrong key",
        "no key",
        "own fault",
        "page",
        "other JSON",
        "fault",
        "moved",
    ] {
        let (reason, problem) = ask(token).await;
        assert_eq!(
            (reason, problem.contains("robots")),
            (robots.clone(), true),
            "{token}"
        );
        let lines = log.take();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["level"], "ERROR", "{token}");
        // Whoever runs the service sees that it is the key.
        let names_the_key = lines[0].to_string().contains("CMS_TURNSTILE_KEY");
        assert_eq!(names_the_key, token.ends_with("key"), "{lines:?}");
    }
    assert_eq!(ask("used").await.0, (403, "challenge_failed".into()));
    assert!(log.take().is_empty(), "a robot is no error");

    let start = Instant::now();
    let (reason, problem) = ask("silent").await;
    assert_eq!((reason, problem.contains("robots")), (robots, true));
    assert!(
        (4..7).contains(&start.elapsed().as_secs()),
        "{:?}",
        start.elapsed()
    );

    // This and nothing else goes to Cloudflare: not the address of the visitor.
    turnstile.asked();
    ask("good").await;
    assert_eq!(
        turnstile.asked(),
        [json!({ "secret": KEY, "response": "good" })]
    );
}

#[tokio::test]
async fn what_is_sent_is_stored_and_only_its_state_can_be_read_back() {
    let Some(db) = TestDb::create("feedback_stored").await else {
        return;
    };
    let pool = migrated(&db).await;
    let turnstile = FakeTurnstile::start().await;
    let app = cms::router(pool.clone(), config(&turnstile.variables()));
    let mut body = full();
    body["message"] = json!("  <b>Contoh</b>\r\nBaris kedua 😀 \n");
    // A mark that turns the direction of text would show what stands after the name backwards.
    body["name"] = json!(" Contoh\u{202e} Nama ");
    let sent = send(&app, "192.0.2.1", &body).await;
    let code = sent.json()["reference"].as_str().unwrap().to_owned();
    let row = sqlx::query(
        "SELECT to_jsonb(f) - 'id' - 'sent_at' AS entry, now() - sent_at < interval '1 minute' AS now FROM cms.feedback f",
    );
    let row = row.fetch_one(&pool).await.unwrap();
    assert_eq!(
        row.get::<Value, _>("entry"),
        json!({
            "reference": code,
            "kind": "looks_wrong",
            "app": "viewer",
            "message": "<b>Contoh</b>\nBaris kedua 😀",
            "rating": 4,
            "name": "Contoh Nama",
            "email": "nama@example.org",
            "public_ok": true,
            "lang": "id",
            "floor": "concourse",
            "camera": "12.5,3,-40.25,0,1.7,-38",
            "sim_time": 1_798_000_000,
            "version": "v0.9.0",
            "status": "new",
            "note": "",
            "published_at": null,
        })
    );
    assert!(row.get::<bool, _>("now"));

    // Half past one at night in Jakarta, and still the day before in UTC.
    let update = "UPDATE cms.feedback SET sent_at = '2026-12-23T18:30:00Z', status = 'planned'";
    sqlx::query(update).execute(&pool).await.unwrap();
    let state = async || read(&app, &format!("{PAGE}/{code}")).await.json();
    let mut expected = json!({
        "reference": code,
        "status": "planned",
        "sent_on": "2026-12-24",
        "published": false,
    });
    assert_eq!(state().await, expected);
    assert_eq!(read(&app, PAGE).await.json()["entries"], json!([]));

    let publish = "UPDATE cms.feedback SET published_at = now()";
    sqlx::query(publish).execute(&pool).await.unwrap();
    expected["published"] = json!(true);
    assert_eq!(state().await, expected);
    assert_eq!(
        read(&app, PAGE).await.json()["entries"],
        json!([{
            "kind": "looks_wrong",
            "app": "viewer",
            "message": "<b>Contoh</b>\nBaris kedua 😀",
            "rating": 4,
            "name": "Contoh Nama",
            "lang": "id",
            "status": "planned",
            "sent_on": "2026-12-24",
        }])
    );

    // Without the fields that may be left out.
    let least = json!({
        "kind": "bug", "app": "web", "message": "a", "public": false, "lang": "en", "turnstile": "good",
    });
    assert_eq!(send(&app, "192.0.2.1", &least).await.status, 201);
    let empty: bool = sqlx::query_scalar(
        "SELECT num_nonnulls(rating, name, email, floor, camera, sim_time, version, published_at) = 0
         FROM cms.feedback WHERE kind = 'bug' AND NOT public_ok",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(empty);
    db.drop().await;
}

#[tokio::test]
async fn the_page_has_fifty_entries_and_an_average_from_ten_ratings_on() {
    let Some(db) = TestDb::create("feedback_page").await else {
        return;
    };
    let pool = migrated(&db).await;
    let app = cms::router(pool.clone(), config(&[]));
    let page = async || read(&app, PAGE).await.json();
    let rate = async |rating| {
        let new = New {
            rating: Some(rating),
            ..new("a")
        };
        insert(&pool, &new, new_reference).await.unwrap();
    };
    insert(&pool, &new("without a rating"), new_reference)
        .await
        .unwrap();
    for _ in 0..9 {
        rate(5).await;
    }
    assert_eq!(page().await["rating"], Value::Null);
    rate(2).await;
    // 47 of 10, also of those that are not published.
    assert_eq!(
        page().await["rating"],
        json!({ "average": 4.7, "count": 10 })
    );
    rate(2).await;
    assert_eq!(
        page().await["rating"],
        json!({ "average": 4.5, "count": 11 })
    );
    assert_eq!(page().await["entries"], json!([]));

    for i in 0..52 {
        let message = i.to_string();
        let (id, _) = insert(&pool, &new(&message), new_reference).await.unwrap();
        let update = "UPDATE cms.feedback SET sent_at = now() - make_interval(hours => $2),
                      published_at = CASE WHEN $2 <> 1 THEN now() END WHERE id = $1";
        let update = sqlx::query(update).bind(id).bind(i);
        update.execute(&pool).await.unwrap();
    }
    let entries = page().await["entries"].as_array().unwrap().clone();
    let messages: Vec<_> = entries
        .iter()
        .map(|e| e["message"].as_str().unwrap())
        .collect();
    let newest: Vec<_> = (0..51)
        .filter(|i| *i != 1)
        .map(|i: i32| i.to_string())
        .collect();
    assert_eq!(messages, newest);
    db.drop().await;
}

#[tokio::test]
async fn one_place_has_a_limit_and_its_address_comes_from_the_proxy() {
    let turnstile = FakeTurnstile::start().await;
    let pool = no_database().await;
    let accepted = async |app: &Router, headers: &[&str], peer: Option<&str>| {
        for count in 0..9 {
            let mut request = request(LANDING, "", JSON, full().to_string());
            request.headers_mut().remove("X-Real-IP");
            for value in headers {
                request
                    .headers_mut()
                    .append("X-Real-IP", value.parse().unwrap());
            }
            if let Some(peer) = peer {
                let peer: SocketAddr = peer.parse().unwrap();
                request.extensions_mut().insert(ConnectInfo(peer));
            }
            let answer = http::send(app, request).await;
            if answer.status == 429 {
                let wait: u64 = answer.header(header::RETRY_AFTER).parse().unwrap();
                assert!((590..=600).contains(&wait), "{wait}");
                return count;
            }
        }
        panic!("there is no limit")
    };
    let app = cms::router(pool.clone(), config(&turnstile.variables()));
    assert_eq!(accepted(&app, &["192.0.2.1"], None).await, 5);
    assert_eq!(accepted(&app, &["192.0.2.1"], Some("192.0.2.9:1")).await, 0);
    // Only the last one is from the proxy: the others are what the client made up.
    assert_eq!(accepted(&app, &["192.0.2.7", "192.0.2.1"], None).await, 0);
    assert_eq!(accepted(&app, &["192.0.2.7, 192.0.2.1"], None).await, 0);
    assert_eq!(accepted(&app, &["192.0.2.2"], None).await, 5);
    // Without a header that says it, the address of the connection counts.
    assert_eq!(accepted(&app, &["nobody"], Some("192.0.2.2:1")).await, 0);
    assert_eq!(accepted(&app, &[], Some("192.0.2.3:1")).await, 5);
    assert_eq!(accepted(&app, &[], Some("192.0.2.3:2")).await, 0);

    // Without the setting nobody can choose the address.
    let without: Vec<_> = turnstile.variables()[..3].to_vec();
    let app = cms::router(pool, config(&without));
    assert_eq!(accepted(&app, &["192.0.2.1"], Some("192.0.2.4:1")).await, 5);
    assert_eq!(accepted(&app, &["192.0.2.5"], Some("192.0.2.4:1")).await, 0);
}

/// Some places that send nothing useful must not close the form for everybody.
#[tokio::test]
async fn only_entries_that_passed_every_check_use_up_what_all_share() {
    let turnstile = FakeTurnstile::start().await;
    let app = cms::router(no_database().await, config(&turnstile.variables()));
    let used = with("/turnstile", Some(json!("used")));
    // Two places can meet in one slot, so this counts what was let in and not the places.
    let mut refused = 0;
    for i in 0..100 {
        let body = if i % 2 == 0 { &json!({}) } else { &used };
        let answer = send(&app, &format!("192.0.2.{}", i / 5), body).await;
        refused += i32::from(matches!(answer.status, 400 | 403));
    }
    assert!(refused > 60, "{refused}");

    let mut passed = 0;
    for i in 0..200 {
        let answer = send(&app, &format!("198.51.100.{i}"), &full()).await;
        if answer.status == 503 {
            passed += 1;
        } else {
            assert_eq!(reason(&answer), (429, "too_many".into()));
            // Longer than this is the limit of one place.
            let wait: u64 = answer.header(header::RETRY_AFTER).parse().unwrap();
            if wait <= 30 {
                break;
            }
        }
    }
    assert_eq!(passed, 60);
}

#[tokio::test(start_paused = true)]
async fn a_sender_who_falls_silent_is_given_up() {
    let turnstile = FakeTurnstile::start().await;
    let app = cms::router(no_database().await, config(&turnstile.variables()));
    let silent = |i: usize| {
        let mut request = request(LANDING, &format!("192.0.2.{i}"), JSON, String::new());
        let nothing = tokio_stream::pending::<Result<Vec<u8>, std::io::Error>>();
        *request.body_mut() = Body::from_stream(nothing);
        let app = app.clone();
        async move { http::send(&app, request).await }
    };
    let start = tokio::time::Instant::now();
    let waiting: Vec<_> = (0..32).map(|i| tokio::spawn(silent(i))).collect();
    tokio::task::yield_now().await;
    // So many at once and no more: the next one is not kept waiting.
    let next = send(&app, "198.51.100.1", &json!({})).await;
    assert_eq!(reason(&next), (429, "too_many".into()));
    assert_eq!(next.header(header::RETRY_AFTER), "10");
    assert_eq!(start.elapsed(), Duration::ZERO);

    for answer in waiting {
        assert_eq!(
            reason(&answer.await.unwrap()),
            (400, "feedback_invalid".into())
        );
    }
    assert_eq!(start.elapsed().as_secs(), 10);
    assert_eq!(send(&app, "198.51.100.1", &json!({})).await.status, 400);
}

/// The question to Turnstile goes on without its sender, so it keeps its turn.
#[tokio::test]
async fn hanging_up_makes_no_room_for_more_questions() {
    let turnstile = FakeTurnstile::start().await;
    let app = cms::router(no_database().await, config(&turnstile.variables()));
    let sender = |i: usize| {
        let app = app.clone();
        let body = with("/turnstile", Some(json!("silent")));
        async move { send(&app, &format!("192.0.2.{i}"), &body).await }
    };
    let senders: Vec<_> = (0..32).map(|i| tokio::spawn(sender(i))).collect();
    let mut asked = 0;
    for _ in 0..300 {
        asked += turnstile.asked().len();
        if asked == 32 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(asked, 32);
    for sender in senders {
        sender.abort();
        assert!(sender.await.is_err());
    }
    let next = send(&app, "198.51.100.1", &json!({})).await;
    assert_eq!(reason(&next), (429, "too_many".into()));
}

/// The key of the check against robots has the text that no log line may have, and here everything else has it too.
#[tokio::test]
async fn no_log_line_says_who_sent_what() {
    let Some(db) = TestDb::create("feedback_log").await else {
        return;
    };
    let (log, _guard) = common::Log::start();
    let pool = migrated(&db).await;
    log.take();
    let turnstile = FakeTurnstile::start().await;
    let app = cms::router(pool.clone(), config(&turnstile.variables()));
    let mut body = full();
    for (field, text) in [
        ("message", "hunter2 pesan"),
        ("name", "hunter2 nama"),
        ("email", "hunter2@example.org"),
    ] {
        body[field] = json!(text);
    }
    let sent = send(&app, "192.0.2.77", &body).await;
    let code = sent.json()["reference"].as_str().unwrap().to_owned();
    let mut lines = log.take();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        (&lines[0]["msg"], &lines[0]["id"]),
        (&json!("feedback came in"), &json!(1))
    );

    body["turnstile"] = json!("hunter2 token");
    assert_eq!(send(&app, "192.0.2.77", &body).await.status, 403);
    body["turnstile"] = json!("page");
    assert_eq!(send(&app, "192.0.2.77", &body).await.status, 503);
    body["kind"] = json!("hunter2");
    assert_eq!(send(&app, "192.0.2.77", &body).await.status, 400);
    // The database refuses it, and says why with the whole row.
    sqlx::query("ALTER TABLE cms.feedback ADD CHECK (message = '') NOT VALID")
        .execute(&pool)
        .await
        .unwrap();
    body = full();
    body["message"] = json!("hunter2 pesan");
    assert_eq!(send(&app, "192.0.2.77", &body).await.status, 503);
    assert_eq!(send(&app, "192.0.2.77", &body).await.status, 429);
    read(&app, &format!("{PAGE}/{code}")).await;
    lines.extend(log.take());
    let lines = json!(lines).to_string();
    assert!(lines.contains("the database does not answer"), "{lines}");
    for secret in [&*code, "192.0.2.77", "nama@example.org", "Contoh"] {
        assert!(!lines.contains(secret), "{secret}: {lines}");
    }
    db.drop().await;
}

#[tokio::test]
async fn an_entry_is_gone_after_twelve_months() {
    let Some(db) = TestDb::create("feedback_old").await else {
        return;
    };
    let pool = migrated(&db).await;
    let sent = async |ago: &str| {
        let (id, _) = insert(&pool, &new(ago), new_reference).await.unwrap();
        let update = "UPDATE cms.feedback SET sent_at = now() - $2::text::interval WHERE id = $1";
        let update = sqlx::query(update).bind(id).bind(ago);
        update.execute(&pool).await.unwrap();
    };
    for ago in ["0", "11 months 27 days", "12 months 1 hour", "5 years"] {
        sent(ago).await;
    }
    assert_eq!(delete_old(&pool).await.unwrap(), 2);
    assert_eq!(delete_old(&pool).await.unwrap(), 0);
    assert_eq!(count(&pool).await, 2);

    // Of its own accord as soon as the service runs; it logs how many, and nothing else.
    sent("13 months").await;
    let (log, guard) = common::Log::start();
    let ended = timeout(Duration::from_secs(1), clean_up(pool.clone())).await;
    drop(guard);
    assert!(ended.is_err(), "it goes on every day");
    let lines = log.take();
    assert_eq!(
        (lines.len(), &lines[0]["deleted"]),
        (1, &json!(1)),
        "{lines:?}"
    );

    sent("13 months").await;
    let dsn = db.options.to_url_lossy().to_string();
    let mut process = cms(&dsn).stdout(Stdio::null()).spawn().unwrap();
    for _ in 0..50 {
        if count(&pool).await == 2 {
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    process.kill().unwrap();
    process.wait().unwrap();
    assert_eq!(count(&pool).await, 2);
    db.drop().await;
}

#[tokio::test]
async fn a_code_that_is_taken_is_drawn_again() {
    let Some(db) = TestDb::create("feedback_codes").await else {
        return;
    };
    let pool = migrated(&db).await;
    let mut codes = ["2222-2222-2222", "2222-2222-2222", "3333-3333-3333"].into_iter();
    let mut draw = || codes.next().unwrap().to_owned();
    let first = insert(&pool, &new("a"), &mut draw).await.unwrap();
    assert_eq!(first.1, "2222-2222-2222");
    let second = insert(&pool, &new("b"), &mut draw).await.unwrap();
    assert_eq!(second.1, "3333-3333-3333");
    assert_eq!(count(&pool).await, 2);
    db.drop().await;
}

/// The last line of defence, whatever the code does.
#[tokio::test]
async fn the_table_keeps_to_the_contract_too() {
    let Some(db) = TestDb::create("feedback_checks").await else {
        return;
    };
    let pool = migrated(&db).await;
    let not_public = New {
        public_ok: false,
        ..new("a")
    };
    insert(&pool, &not_public, new_reference).await.unwrap();
    let update = async |set: &str| {
        let update = format!("UPDATE cms.feedback SET {set}");
        sqlx::query(AssertSqlSafe(update)).execute(&pool).await
    };
    for set in [
        "published_at = now()",
        "reference = '2222-2222-222I'",
        "reference = '222222222222'",
        "kind = 'spam'",
        "app = 'cms'",
        "lang = 'de'",
        "status = 'open'",
        "message = ''",
        "message = repeat('a', 2001)",
        "note = repeat('a', 2001)",
        "name = repeat('a', 81)",
        "email = repeat('a', 255)",
        "rating = 0",
        "rating = 6",
        "sim_time = -1",
    ] {
        let error = update(set).await.unwrap_err().to_string();
        assert!(
            error.contains("violates check constraint"),
            "{set}: {error}"
        );
    }
    update("public_ok = true, published_at = now()")
        .await
        .unwrap();
    // The agreement cannot go while the entry is public.
    assert!(update("public_ok = false").await.is_err());
    db.drop().await;
}

struct Inbox {
    db: TestDb,
    pool: PgPool,
    auth: FakeAuth,
    app: Router,
    owner: HeaderMap,
    editor: HeaderMap,
}

/// An owner `tester-a` and an editor `tester-b`, both signed in.
async fn inbox(test: &str) -> Option<Inbox> {
    let db = TestDb::create(test).await?;
    let auth = FakeAuth::start().await;
    let pool = migrated(&db).await;
    Some(Inbox {
        app: cms::router(pool.clone(), auth.config(&[])),
        owner: session("tester-a", "owner"),
        editor: session("tester-b", "editor"),
        pool,
        auth,
        db,
    })
}

impl Inbox {
    async fn insert(&self, new: &New) -> i32 {
        insert(&self.pool, new, new_reference).await.unwrap().0
    }

    async fn get(&self, path: &str, who: &HeaderMap) -> Answer {
        http::get(&self.app, path, who).await
    }

    async fn post(&self, path: &str, who: &HeaderMap, sent: &[(&str, &str)]) -> Answer {
        http::post(&self.app, path, who, &fields(sent)).await
    }

    /// The numbers in the messages "pesan-<number>" of a list, from the top.
    async fn found(&self, query: &str) -> Vec<u32> {
        let path = format!("/admin/feedback{query}");
        let page = self.get(&path, &self.editor).await;
        assert_eq!(page.status, 200, "{query}");
        let parts = page.body.split(">pesan-").skip(1);
        parts.map(|part| part[..2].parse().unwrap()).collect()
    }

    /// State, note, and whether it is published; `None` when the entry is gone.
    async fn stored(&self, id: i32) -> Option<(String, String, bool)> {
        let query = "SELECT status, note, published_at IS NOT NULL FROM cms.feedback WHERE id = $1";
        let query = sqlx::query_as(query).bind(id);
        query.fetch_optional(&self.pool).await.unwrap()
    }
}

fn from_the_viewer() -> New {
    New {
        kind: "looks_wrong".into(),
        app: "viewer".into(),
        message: "<script>alert(1)</script> & \"satu\"\n  dua <img src=x onerror=alert(2)>".into(),
        rating: Some(4),
        name: Some("<b>Contoh</b>".into()),
        email: Some("nama@example.org".into()),
        public_ok: true,
        lang: "id".into(),
        view: View {
            floor: Some("concourse".into()),
            camera: Some("12.5,3,-40.25,0,1.7,-38".into()),
            sim_time: Some(1_798_000_000),
            version: Some("a5b3975".into()),
        },
    }
}

#[tokio::test]
async fn the_inbox_shows_the_text_of_strangers_as_text() {
    let Some(inbox) = inbox("feedback_inbox").await else {
        return;
    };
    let empty = inbox.get("/admin/feedback", &inbox.owner).await;
    check_page(&empty, "/admin/feedback");
    assert!(empty.has("Belum ada masukan."));

    let id = inbox.insert(&from_the_viewer()).await;
    let list = inbox.get("/admin/feedback", &inbox.owner).await;
    check_page(&list, "/admin/feedback");
    let path = format!("/admin/feedback/{id}");
    let page = inbox.get(&path, &inbox.owner).await;
    check_page(&page, &path);
    for page in [&list, &page] {
        assert_eq!(page.status, 200);
        assert!(
            page.has("&lt;script&gt;alert(1)&lt;/script&gt; &amp;"),
            "{}",
            page.body
        );
        for tag in ["<script>alert", "<img src=x", "<b>Contoh"] {
            assert!(!page.has(tag), "{tag}");
        }
    }
    // The line break and the spaces are there, and the style sheet keeps them.
    assert!(page.has("\n  dua &lt;img src=x onerror=alert(2)&gt;</p>"));
    for text in [
        "&lt;b&gt;Contoh&lt;/b&gt;",
        "nama@example.org",
        "4 dari 5",
        "Concourse",
        "23 Desember 2026 11.26 WIB",
        "Di 12.5, 3, -40.25, menghadap 0, 1.7, -38 (meter)",
        "a5b3975",
    ] {
        assert!(page.has(text), "{text}: {}", page.body);
    }
    // An entry without all that may be left out, and a floor that this version does not know.
    let least = inbox.insert(&new("a")).await;
    let page = inbox
        .get(&format!("/admin/feedback/{least}"), &inbox.owner)
        .await;
    assert!(!page.has("Dari tampilan 3D") && page.has("(tidak ada)"));
    let mut other = new("a");
    other.view.floor = Some("roof".into());
    let other = inbox.insert(&other).await;
    let page = inbox
        .get(&format!("/admin/feedback/{other}"), &inbox.owner)
        .await;
    assert!(page.has("Dari tampilan 3D") && page.has("roof"));
    for nowhere in [
        "/admin/feedback/99",
        "/admin/feedback/x",
        "/admin/feedback/1/archive",
    ] {
        let page = inbox.get(nowhere, &inbox.owner).await;
        assert_eq!(page.status, 404, "{nowhere}");
    }
    inbox.db.drop().await;
}

/// Decision 632, with the rights that exist.
#[tokio::test]
async fn who_may_do_what_in_the_inbox() {
    let Some(inbox) = inbox("feedback_rights").await else {
        return;
    };
    let id = inbox.insert(&from_the_viewer()).await;
    let path = format!("/admin/feedback/{id}");
    let ask = |action: &str| format!("{path}/{action}");
    let save = [("status", "read"), ("note", "")];
    let nobody = HeaderMap::new();
    for page in ["/admin/feedback", &path, &ask("publish")] {
        let answer = inbox.get(page, &nobody).await;
        assert_eq!(
            answer.header(header::LOCATION),
            http::resume(&format!("{page}?resumed=1"))
        );
    }
    for who in [&nobody, &session("a", "viewer"), &session("a", "operator")] {
        let expected = if who.is_empty() { 401 } else { 403 };
        assert_eq!(inbox.post(&path, who, &save).await.status, expected);
        assert_eq!(inbox.post(&ask("delete"), who, &[]).await.status, expected);
        if !who.is_empty() {
            assert_eq!(inbox.get("/admin/feedback", who).await.status, 403);
            assert_eq!(inbox.get(&path, who).await.status, 403);
            assert!(!inbox.get("/admin/access", who).await.has("/admin/feedback"));
        }
    }

    // An editor reads and answers. That there is an address is all the editor learns about it, also from the queries.
    let page = inbox.get(&path, &inbox.editor).await;
    assert!(page.status == 200 && page.has("Ada alamat e-mail") && page.has("Masukan"));
    assert!(
        !page.has("nama@example.org") && !page.has(&ask("publish")) && !page.has(&ask("delete"))
    );
    let user = inbox.auth.user("tester-b", "editor").await;
    let entry = cms::feedback::entry(&inbox.pool, id, &user.reader().unwrap()).await;
    let entry = entry.unwrap().unwrap();
    assert_eq!((entry.email, entry.has_email), (None, true));
    assert!(inbox.auth.user("a", "viewer").await.reader().is_none());
    for action in ["publish", "take-back", "delete"] {
        assert_eq!(inbox.get(&ask(action), &inbox.editor).await.status, 403);
        assert_eq!(
            inbox.post(&ask(action), &inbox.editor, &[]).await.status,
            403
        );
    }
    let save = [("seen", page.hidden("seen")), save[0], save[1]];
    assert_eq!(inbox.post(&path, &inbox.editor, &save).await.status, 303);
    let read = Some(("read".to_owned(), String::new(), false));
    assert_eq!(inbox.stored(id).await, read);

    // What the token says is not enough for the rest: `auth` is asked at that moment.
    for action in ["publish", "take-back", "delete"] {
        inbox.auth.state().rights_gone = true;
        assert_eq!(
            inbox.post(&ask(action), &inbox.owner, &[]).await.status,
            403
        );
        inbox.auth.state().rights_gone = false;
        inbox.auth.state().error = Some((Code::Unavailable, "unavailable"));
        assert_eq!(
            inbox.post(&ask(action), &inbox.owner, &[]).await.status,
            503
        );
        inbox.auth.state().error = None;
    }
    let asked = inbox.auth.state().questions.clone();
    assert!(
        asked.len() >= 6
            && asked
                .iter()
                .all(|(_, permission)| permission == "releases.publish")
    );
    assert_eq!(inbox.stored(id).await, read);
    let page = inbox.get(&path, &inbox.owner).await;
    assert!(page.has("nama@example.org") && page.has(&ask("publish")) && page.has(&ask("delete")));
    inbox.db.drop().await;
}

#[tokio::test]
async fn an_entry_is_published_only_with_consent_and_can_go_again() {
    let Some(inbox) = inbox("feedback_publish").await else {
        return;
    };
    let (log, _guard) = common::Log::start();
    let mut agreed = from_the_viewer();
    agreed.message = "hunter2 pesan".into();
    let id = inbox.insert(&agreed).await;
    let refused = New {
        public_ok: false,
        ..agreed
    };
    let refused = inbox.insert(&refused).await;
    let public = async || {
        let page = read(&inbox.app, PAGE).await.json();
        page["entries"].as_array().unwrap().len()
    };

    let path = format!("/admin/feedback/{refused}");
    let page = inbox.get(&path, &inbox.owner).await;
    assert!(page.has("Pengirimnya tidak setuju") && !page.has(&format!("{path}/publish")));
    let publish = format!("{path}/publish");
    for page in [
        inbox.get(&publish, &inbox.owner).await,
        inbox.post(&publish, &inbox.owner, &[]).await,
    ] {
        assert_eq!(page.status, 409);
        assert!(page.has("Pengirimnya tidak setuju"));
    }
    assert_eq!(public().await, 0);

    let path = format!("/admin/feedback/{id}");
    for (action, done, published) in [
        ("publish", "sekarang tampil di halaman depan", 1),
        ("take-back", "tidak lagi tampil di halaman depan", 0),
    ] {
        let address = format!("{path}/{action}");
        let question = inbox.get(&address, &inbox.owner).await;
        check_page(&question, &address);
        assert!(question.has(&format!(r#"action="{address}""#)));
        assert_eq!(public().await, 1 - published);
        let answer = inbox.post(&address, &inbox.owner, &[]).await;
        let back = format!("{path}?done={action}");
        assert_eq!(
            (answer.status, answer.header(header::LOCATION)),
            (303, &*back)
        );
        assert_eq!(public().await, published);
        assert!(inbox.get(&back, &inbox.owner).await.has(done));
    }
    // The address of a moment ago says nothing that is not so any more.
    let old = inbox
        .get(&format!("{path}?done=publish"), &inbox.owner)
        .await;
    assert!(!old.has("sekarang tampil di halaman depan"));

    let delete = format!("{path}/delete");
    let question = inbox.get(&delete, &inbox.owner).await;
    assert!(question.has("Ini tidak dapat dibatalkan.") && question.has("btn-filled"));
    assert!(inbox.stored(id).await.is_some());
    let answer = inbox.post(&delete, &inbox.owner, &[]).await;
    assert_eq!(
        answer.header(header::LOCATION),
        "/admin/feedback?done=delete"
    );
    assert_eq!(inbox.stored(id).await, None);
    assert!(inbox.stored(refused).await.is_some());
    let list = inbox.get("/admin/feedback?done=delete", &inbox.owner).await;
    assert!(list.has("Masukan itu dihapus."));
    assert_eq!(inbox.get(&path, &inbox.owner).await.status, 404);
    assert_eq!(inbox.post(&delete, &inbox.owner, &[]).await.status, 404);

    // Who did what with which entry, and not a word of it.
    let lines = log.take();
    let done = lines
        .iter()
        .filter(|line| line["msg"] == "feedback moderated");
    let done: Vec<_> = done
        .map(|line| [&line["action"], &line["login"], &line["id"]])
        .collect();
    let login = json!("tester-a");
    let expected = [json!("publish"), json!("take-back"), json!("delete")];
    let expected: Vec<_> = expected
        .iter()
        .map(|action| [action, &login, &json!(1)].map(Clone::clone))
        .collect();
    assert_eq!(json!(done), json!(expected));
    inbox.db.drop().await;
}

#[tokio::test]
async fn a_state_and_a_note_are_saved_and_no_typed_text_is_lost() {
    let Some(inbox) = inbox("feedback_note").await else {
        return;
    };
    let id = inbox.insert(&new("a")).await;
    let path = format!("/admin/feedback/{id}");
    let post = async |seen: &str, status: &str, note: &str| {
        let sent = [("seen", seen), ("status", status), ("note", note)];
        inbox.post(&path, &inbox.editor, &sent).await
    };
    let save = async |status: &str, note: &str| {
        let page = inbox.get(&path, &inbox.editor).await;
        post(page.hidden("seen"), status, note).await
    };
    let answer = save("planned", " satu\r\n\tdua\0 </textarea><b>\r\n").await;
    let back = format!("{path}?done=saved");
    assert_eq!(
        (answer.status, answer.header(header::LOCATION)),
        (303, &*back)
    );
    let note = "satu\n dua  </textarea><b>".to_owned();
    let planned = Some(("planned".to_owned(), note, false));
    assert_eq!(inbox.stored(id).await, planned);
    let page = inbox.get(&back, &inbox.editor).await;
    assert!(page.has("Status dan catatan disimpan."));
    let shown = ">\nsatu\n dua  &lt;/textarea>&lt;b></textarea>";
    assert!(page.has(shown), "{}", page.body);

    // As long as it may be, and one more: then the page comes back with it.
    let longest = "😀".repeat(2000);
    assert_eq!(save("done", &longest).await.status, 303);
    assert_eq!(inbox.stored(id).await.unwrap().1, longest);
    let refused = post("old", "read", &format!("{longest}!")).await;
    assert_eq!((refused.status, refused.hidden("seen")), (400, "old"));
    assert!(refused.has(&format!("{longest}!</textarea>")) && refused.has("Terlalu panjang."));
    assert!(
        refused.has(r#"<option value="read" selected"#),
        "{}",
        refused.body
    );
    assert_eq!(inbox.stored(id).await.unwrap().0, "done");

    // Somebody else was faster: nothing is lost, and the page has both notes.
    let old = inbox.get(&path, &inbox.editor).await;
    assert_eq!(save("done", "catatan satu").await.status, 303);
    let conflict = post(old.hidden("seen"), "read", "catatan dua").await;
    assert_eq!(conflict.status, 409);
    assert!(conflict.has("Orang lain baru saja mengubah") && conflict.has(">catatan satu</p>"));
    assert!(conflict.has("catatan dua</textarea>"), "{}", conflict.body);
    assert_eq!(inbox.stored(id).await.unwrap().1, "catatan satu");
    let again = post(conflict.hidden("seen"), "read", "catatan dua").await;
    assert_eq!(again.status, 303);
    assert_eq!(inbox.stored(id).await.unwrap().1, "catatan dua");

    assert_eq!(save("spam", "").await.status, 400);
    let nowhere = inbox
        .post("/admin/feedback/99", &inbox.editor, &[("status", "read")])
        .await;
    assert_eq!(nowhere.status, 404);

    let away = cms::router(no_database().await, inbox.auth.config(&[]));
    let sent = fields(&[("status", "read"), ("note", "contoh")]);
    let answer = http::post(&away, &path, &inbox.editor, &sent).await;
    assert_eq!((answer.status, answer.hidden("note")), (503, "contoh"));
    inbox.db.drop().await;
}

#[tokio::test]
async fn filters_and_pages_of_the_inbox() {
    let Some(inbox) = inbox("feedback_filters").await else {
        return;
    };
    for i in 0..30 {
        let id = inbox.insert(&new(&format!("pesan-{i:02}"))).await;
        let update =
            "UPDATE cms.feedback SET sent_at = now() - make_interval(hours => $2) WHERE id = $1";
        let update = sqlx::query(update).bind(id).bind(i);
        update.execute(&inbox.pool).await.unwrap();
    }
    let sql = [
        "UPDATE cms.feedback SET kind = 'bug', app = 'viewer' WHERE message IN ('pesan-03', 'pesan-28')",
        "UPDATE cms.feedback SET status = 'done', published_at = now() WHERE message = 'pesan-28'",
    ];
    for sql in sql {
        sqlx::query(sql).execute(&inbox.pool).await.unwrap();
    }
    let found = |query: &'static str| inbox.found(query);
    assert_eq!(found("").await, (0..25).collect::<Vec<_>>());
    assert_eq!(found("?page=2").await, (25..30).collect::<Vec<_>>());
    assert_eq!(found("?sort=sent&dir=asc&page=2").await, [4, 3, 2, 1, 0]);
    for (query, expected) in [
        ("?kind=bug", &[3, 28][..]),
        ("?app=viewer&status=new", &[3]),
        ("?status=done", &[28]),
        ("?published=yes", &[28]),
        ("?kind=bug&published=no", &[3]),
        ("?kind=praise", &[]),
    ] {
        assert_eq!(found(query).await, expected, "{query}");
    }
    // A value that the page does not offer is no filter.
    assert_eq!(found("?kind=spam&status='&published=1").await.len(), 25);
    inbox.db.drop().await;
}

/// For who asks to delete an entry and names its code (the privacy note of the landing page).
#[tokio::test]
async fn an_entry_is_found_by_its_code_and_no_log_line_has_it() {
    let Some(inbox) = inbox("feedback_code").await else {
        return;
    };
    for (message, code) in [
        ("pesan-01", "K7QM-3XWD-9FHT"),
        ("pesan-02", "K7QM-3XWD-9FHU"),
    ] {
        let stored = insert(&inbox.pool, &new(message), || code.into()).await;
        stored.unwrap();
    }
    let (log, _guard) = common::Log::start();
    for (query, expected) in [
        ("?code=K7QM-3XWD-9FHT", &[1][..]),
        // As the landing page reads what somebody types.
        ("?code=k7qm3xwd9fht", &[1]),
        ("?code=+K7QM+3XWD+9FHT+", &[1]),
        ("?code=k7qm%E2%80%933xwd%E2%80%939fht", &[1]),
        ("?code=K7QM-3XWD-9FHT&kind=idea&page=2&sort=sent", &[1]),
        ("?code=K7QM-3XWD-9FHT&kind=bug", &[1]),
        ("?code=2222-2222-2222", &[]),
        // No codes: a part of one, one letter more, a letter that no code has, and nothing that a code can have.
        ("?code=K7QM-3XWD-9FH", &[]),
        ("?code=K7QM-3XWD-9FHTT", &[]),
        ("?code=K7QM-3XWD-9FHI", &[]),
        ("?code=%25", &[]),
        ("?code=---", &[]),
        ("?code=+", &[2, 1]),
    ] {
        assert_eq!(inbox.found(query).await, expected, "{query}");
    }

    let part = inbox.get("/admin/feedback?code=K7QM", &inbox.editor).await;
    assert!(part.has("Tidak ada baris yang cocok dengan filter ini."));
    let path = "/admin/feedback?code=k7qm3xwd9fht";
    let page = inbox.get(path, &inbox.editor).await;
    check_page(&page, path);
    assert!(page.has(r#"name="code" type="search" value="k7qm3xwd9fht""#));
    let away = cms::router(no_database().await, inbox.auth.config(&[]));
    assert_eq!(http::get(&away, path, &inbox.editor).await.status, 503);
    let lines = json!(log.take()).to_string();
    assert!(lines.contains("the database does not answer"), "{lines}");
    assert!(!lines.to_uppercase().contains("K7QM"), "{lines}");
    inbox.db.drop().await;
}
