//! Who counts as signed in (CMS-07): access tokens, the way to `auth` and back, and its account events.

mod common;

use std::{env, path::Path, time::Duration};

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Method, Request, header},
    response::Response,
};
use cms::auth::{Auth, NoUser, Reason};
use common::{
    Log, PREVIEW_KEY, SEED, TestDb,
    auth::{FakeAuth, ISSUER, claims, cookie, session, signed},
    required,
};
use lapin::{
    Connection, ConnectionProperties, ExchangeKind,
    options::{BasicPublishOptions, ExchangeDeclareOptions},
    types::FieldTable,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::time::{sleep, timeout};
use tonic::Code;
use tower::ServiceExt;

const ORIGIN: &str = "http://localhost:8082";

/// Every request of these tests is answered before the database is asked.
fn no_database() -> PgPool {
    PgPool::connect_lazy("postgres://cms@127.0.0.1:1/cms").unwrap()
}

async fn send(app: &Router, method: Method, path: &str, headers: &HeaderMap) -> Response {
    let request = Request::builder().method(method).uri(path);
    let mut request = request.body(Body::empty()).unwrap();
    request.headers_mut().extend(headers.clone());
    app.clone().oneshot(request).await.unwrap()
}

fn location(response: &Response) -> &str {
    response.headers()[header::LOCATION].to_str().unwrap()
}

/// Tokens that the contract says every service accepts or refuses.
#[tokio::test]
async fn the_tokens_of_the_contract() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../platform/contracts/auth/fixtures");
    if !folder.exists() && !required("CMS_REQUIRE_PLATFORM") {
        eprintln!("skipped: {} not found", folder.display());
        return;
    }
    let read = |name| -> Value {
        serde_json::from_slice(&std::fs::read(folder.join(name)).unwrap()).unwrap()
    };
    let fixtures = read("tokens.json");
    assert_eq!(fixtures["issuer"], ISSUER);
    let fake = FakeAuth::start().await;
    fake.state().keys = read("jwks.json");
    let auth = Auth::new(&fake.config(&[]));

    let tokens = fixtures["tokens"].as_object().unwrap();
    assert!(tokens.len() >= 8);
    for (name, token) in tokens {
        let user = auth.user(&cookie(token["jwt"].as_str().unwrap())).await;
        match token["accept"].as_bool().unwrap() {
            true => assert!(user.is_ok(), "{name}"),
            false => assert_eq!(user.err(), Some(NoUser::SignedOut), "{name}"),
        }
    }
    let user = async |name: &str| {
        let jwt = tokens[name]["jwt"].as_str().unwrap();
        auth.user(&cookie(jwt)).await.unwrap()
    };
    let (good, other) = (user("good").await, user("no_permission").await);
    assert_eq!(good.login(), "operator.one");
    assert!(good.can("sim.control") && !good.can("content.view"));
    assert!(other.can_view("hero") && other.editor("hero").is_none());
    assert_eq!(fake.state().fetches, 1);
}

#[tokio::test]
async fn made_up_key_ids_do_not_make_calls() {
    let fake = FakeAuth::start().await;
    let auth = Auth::new(&fake.config(&[]));
    for kid in ["a", "b", "c"] {
        let user = auth.user(&cookie(&signed(kid, &claims("a", &[])))).await;
        assert_eq!(user.err(), Some(NoUser::SignedOut));
    }
    for broken in ["x", "x.y.z", "..", "e30.e30.e30"] {
        let user = auth.user(&cookie(broken)).await;
        assert_eq!(user.err(), Some(NoUser::SignedOut), "{broken}");
    }
    assert!(auth.user(&session("a", "viewer")).await.is_ok());
    assert_eq!(fake.state().fetches, 1);
}

/// A page on a sub-domain next to this one can set a cookie of the same name, and the browser sends both.
#[tokio::test]
async fn a_token_that_does_not_count_hides_no_other() {
    let fake = FakeAuth::start().await;
    let auth = Auth::new(&fake.config(&[]));
    let good = session("a", "viewer")[header::COOKIE]
        .to_str()
        .unwrap()
        .to_owned();
    let user = async |bad: usize| {
        let cookies = "mrt3d_access=x; ".repeat(bad) + &good;
        let headers = HeaderMap::from_iter([(header::COOKIE, cookies.parse().unwrap())]);
        auth.user(&headers)
            .await
            .map(|user| user.login().to_owned())
    };
    assert_eq!(user(1).await, Ok("a".into()));
    assert_eq!(user(7).await, Ok("a".into()));
    // Checking a signature costs time, so not without an end.
    assert_eq!(user(8).await, Err(NoUser::SignedOut));
}

#[tokio::test]
async fn without_keys_nobody_is_signed_out() {
    let fake = FakeAuth::start().await;
    fake.state().down = true;
    let auth = Auth::new(&fake.config(&[]));
    // Together, as the requests of one page.
    let who = session("a", "viewer");
    let (a, b) = tokio::join!(auth.user(&who), auth.user(&who));
    assert_eq!(a.err(), Some(NoUser::Unavailable));
    assert_eq!(b.err(), Some(NoUser::Unavailable));
    assert_eq!(fake.state().fetches, 1);
    assert_eq!(
        auth.user(&HeaderMap::new()).await.err(),
        Some(NoUser::SignedOut)
    );
}

#[tokio::test]
async fn a_browser_without_a_token_goes_to_auth_once() {
    let fake = FakeAuth::start().await;
    let app = cms::router(no_database(), fake.config(&[]));
    let nobody = HeaderMap::new();

    let old = send(&app, Method::GET, "/sign-in", &nobody).await;
    assert_eq!(old.status(), 303);
    let admin = "http%3A%2F%2Flocalhost%3A8082%2Fadmin";
    let sign_in = format!("{ISSUER}/sign-in?return_to={admin}");
    assert_eq!(location(&old), sign_in);
    for path in ["/sign-in", "/sign-out"] {
        let headers = HeaderMap::from_iter([(header::ORIGIN, ORIGIN.parse().unwrap())]);
        let posted = send(&app, Method::POST, path, &headers).await;
        assert!([404, 405].contains(&posted.status().as_u16()), "{path}");
    }

    // The pages of `auth` get the known ones of what another app hands over (decision 582).
    for (path, to) in [
        (
            "/sign-in?theme=dark&lang=en&a=1",
            format!("{sign_in}&theme=dark&lang=en"),
        ),
        (
            "/admin?lang=en&a=1&theme=neon",
            format!(
                "{ISSUER}/v1/session/resume?return_to={admin}%3Flang%3Den%26a%3D1%26theme%3Dneon%26resumed%3D1&lang=en"
            ),
        ),
    ] {
        let sent = send(&app, Method::GET, path, &nobody).await;
        assert_eq!((sent.status().as_u16(), location(&sent)), (303, &*to));
    }

    let mut over = claims("a", &["releases.view"]);
    over["exp"] = json!(1);
    for who in [nobody, cookie(&signed("test", &over))] {
        let first = send(&app, Method::GET, "/admin/releases?published=2", &who).await;
        assert_eq!(first.status(), 303);
        assert_eq!(
            location(&first),
            format!(
                "{ISSUER}/v1/session/resume?return_to={admin}%2Freleases%3Fpublished%3D2%26resumed%3D1"
            )
        );
        // Back, and still nothing: no second round.
        let path = "/admin/releases?published=2&resumed=1";
        assert_eq!(send(&app, Method::GET, path, &who).await.status(), 401);
    }
    // Back with a token: the mark goes, so a later visit to this address may go to `auth` again.
    let who = session("a", "viewer");
    for (path, clean) in [
        (
            "/admin/releases?published=2&resumed=1",
            "/admin/releases?published=2",
        ),
        ("/admin?resumed=1", "/admin"),
    ] {
        let back = send(&app, Method::GET, path, &who).await;
        assert_eq!((back.status().as_u16(), location(&back)), (303, clean));
    }
}

#[tokio::test]
async fn a_post_needs_the_origin_of_the_service() {
    let fake = FakeAuth::start().await;
    let app = cms::router(no_database(), fake.config(&[]));
    for origin in [
        None,
        Some("null"),
        Some("http://localhost:8083"),
        Some("http://localhost:8082.example.org"),
        Some(ORIGIN),
    ] {
        let mut headers = session("tester-a", "owner");
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        for path in ["/admin/publish", "/admin/content/hero/edit", "/nope"] {
            let status = send(&app, Method::POST, path, &headers).await.status();
            assert_eq!(status != 403, origin == Some(ORIGIN), "{origin:?} {path}");
        }
    }
}

#[tokio::test]
async fn the_preview_needs_a_right_or_the_key() {
    let Some(db) = TestDb::create("auth_preview").await else {
        return;
    };
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    #[allow(clippy::disallowed_methods)] // As the command line does.
    let importer = cms::auth::Publisher::of_the_command_line();
    cms::store::import(&pool, SEED, &importer).await.unwrap();
    let fake = FakeAuth::start().await;
    let app = cms::router(pool, fake.config(&[("CMS_PREVIEW_KEY", PREVIEW_KEY)]));
    let key = format!("Bearer {PREVIEW_KEY}");
    let key = HeaderMap::from_iter([(header::AUTHORIZATION, key.parse().unwrap())]);
    let only = |permission| cookie(&signed("test", &claims("a", &[permission])));
    for (who, status) in [
        (session("a", "viewer"), 200),
        (key, 200),
        (only("content.view"), 401),
        (only("station_facts.view"), 401),
        (session("a", "operator"), 401),
        (HeaderMap::new(), 401),
    ] {
        let answer = send(&app, Method::GET, "/api/v1/preview", &who).await;
        assert_eq!(answer.status(), status);
        assert_eq!(answer.headers()[header::CACHE_CONTROL], "no-store");
    }
    db.drop().await;
}

#[tokio::test]
async fn auth_is_asked_with_the_token_of_the_person() {
    let fake = FakeAuth::start().await;
    let auth = Auth::new(&fake.config(&[]));
    let who = session("tester-a", "owner");
    let user = auth.user(&who).await.unwrap();
    assert_eq!(
        auth.publisher(&user).await.ok().unwrap().login(),
        "tester-a"
    );
    assert_eq!(auth.restorer(&user).await.ok().unwrap().login(), "tester-a");
    {
        let state = fake.state();
        let asked: Vec<_> = state.questions.iter().map(|(_, p)| p.as_str()).collect();
        assert_eq!(asked, ["releases.publish", "releases.restore"]);
        let sent = state.questions[0].0.get("authorization").unwrap();
        let jwt = who[header::COOKIE]
            .to_str()
            .unwrap()
            .split_once('=')
            .unwrap()
            .1;
        assert_eq!(sent.to_str().unwrap(), format!("Bearer {jwt}"));
    }
    let editor = auth.user(&session("tester-b", "editor")).await.unwrap();
    let refused = auth.publisher(&editor).await.err();
    assert_eq!(refused, Some(Reason::PermissionDenied));

    fake.state().error = Some((Code::Unauthenticated, "session_ended"));
    assert_eq!(
        auth.publisher(&user).await.err(),
        Some(Reason::SessionEnded)
    );
    fake.state().error = None;
    // Nobody listens.
    let away = Auth::new(&fake.config(&[("CMS_AUTH_GRPC_URL", "http://127.0.0.1:1")]));
    assert_eq!(away.publisher(&user).await.err(), Some(Reason::Unavailable));

    // The answer says that the account changed after this token: from now on it does not count.
    fake.state().security_version = 2;
    assert!(auth.publisher(&user).await.is_ok());
    assert_eq!(auth.user(&who).await.err(), Some(NoUser::SignedOut));
    let mut newer = claims("tester-a", &[]);
    newer["ver"] = json!(2);
    assert!(auth.user(&cookie(&signed("test", &newer))).await.is_ok());
    assert!(auth.user(&session("tester-b", "editor")).await.is_ok());
}

#[tokio::test]
async fn the_request_id_goes_to_auth_and_no_token_to_the_log() {
    let fake = FakeAuth::start().await;
    let app = cms::router(no_database(), fake.config(&[]));
    let (log, _guard) = Log::start();
    // `Log::take` fails when a line has the text "hunter2", here the login and so a part of the token.
    let mut headers = session("hunter2", "owner");
    let jwt = headers[header::COOKIE].to_str().unwrap().to_owned();
    headers.insert(header::ORIGIN, ORIGIN.parse().unwrap());
    headers.insert("x-request-id", "web-42".parse().unwrap());
    let form = "application/x-www-form-urlencoded";
    headers.insert(header::CONTENT_TYPE, form.parse().unwrap());
    fake.state().error = Some((Code::Internal, "broken"));
    let mut request = Request::post("/admin/publish")
        .body(Body::from("latest=1&sha256=a&confirmed=on"))
        .unwrap();
    request.headers_mut().extend(headers);
    let answer = app.oneshot(request).await.unwrap();
    assert_eq!(answer.status(), 503);
    let id = answer.headers()["x-request-id"].to_str().unwrap();
    assert_ne!(id, "web-42");
    let asked = &fake.state().questions[0].0;
    assert_eq!(asked.get("x-request-id").unwrap(), id);
    let lines = log.take();
    let errors: Vec<_> = lines.iter().filter(|l| l["level"] == "ERROR").collect();
    assert_eq!(errors.len(), 1, "{lines:?}");
    assert_eq!(errors[0]["request_id"], id);
    for part in jwt.split(['=', '.']).skip(1) {
        assert!(!json!(lines).to_string().contains(part));
    }
}

/// Every event of the contract, over a real broker.
#[tokio::test]
async fn every_account_event_ends_older_tokens() {
    let Ok(url) = env::var("CMS_TEST_AMQP_URL") else {
        assert!(!required("CMS_REQUIRE_INFRA"), "CMS_TEST_AMQP_URL unset");
        eprintln!("skipped: CMS_TEST_AMQP_URL is not set");
        return;
    };
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../platform/contracts/auth/asyncapi.yaml"
    );
    let Ok(contract) = std::fs::read_to_string(file) else {
        assert!(!required("CMS_REQUIRE_PLATFORM"), "{file} not found");
        eprintln!("skipped: {file} not found");
        return;
    };
    let contract: Value = serde_saphyr::from_str(&contract).unwrap();
    let messages = contract["components"]["messages"].as_object().unwrap();
    let examples = messages.values().flat_map(|message| {
        let examples = message["examples"].as_array();
        assert!(examples.is_some_and(|e| !e.is_empty()), "{message}");
        examples.unwrap()
    });
    let events: Vec<_> = examples.map(|example| example["payload"].clone()).collect();
    let kinds: Vec<_> = events.iter().filter_map(|e| e["type"].as_str()).collect();
    for kind in ["user.credentials_changed", "user.sessions_ended"] {
        assert!(kinds.contains(&kind), "{kinds:?}");
    }
    assert_eq!(kinds.len(), events.len());

    let fake = FakeAuth::start().await;
    let config = fake.config(&[("CMS_AMQP_URL", &url)]);
    let broker = config.amqp_url.clone().unwrap();
    let auth = Auth::new(&config);
    let properties = ConnectionProperties::default();
    let connection = Connection::connect_uri(broker, properties).await.unwrap();
    let channel = connection.create_channel().await.unwrap();
    let durable = ExchangeDeclareOptions {
        durable: true,
        ..Default::default()
    };
    let (exchange, none) = ("mrt3d.auth", FieldTable::default());
    channel
        .exchange_declare(exchange.into(), ExchangeKind::Topic, durable, none)
        .await
        .unwrap();

    let other = session("event-other", "viewer");
    for (i, mut event) in events.into_iter().enumerate() {
        let login = format!("event-{i}");
        let version = event["security_version"].as_i64().unwrap();
        let of_version = |version: i64| {
            let mut claims = claims(&login, &["content.view"]);
            claims["ver"] = version.into();
            cookie(&signed("test", &claims))
        };
        let (old, new) = (of_version(version - 1), of_version(version));
        assert!(auth.user(&old).await.is_ok());
        event["user_id"] = login.clone().into();
        let (key, event) = (event["type"].as_str().unwrap(), event.to_string());
        // Sent until it has an effect, because the service may not listen yet. One that cannot be read is no problem.
        let sent = async {
            while auth.user(&old).await.is_ok() {
                for body in ["nothing", &event] {
                    let options = BasicPublishOptions::default();
                    let properties = Default::default();
                    channel
                        .basic_publish(
                            exchange.into(),
                            key.into(),
                            options,
                            body.as_bytes(),
                            properties,
                        )
                        .await
                        .unwrap();
                }
                sleep(Duration::from_millis(50)).await;
            }
        };
        let sent = timeout(Duration::from_secs(20), sent).await;
        assert!(sent.is_ok(), "{key} has no effect");
        assert_eq!(auth.user(&old).await.err(), Some(NoUser::SignedOut));
        assert!(auth.user(&new).await.is_ok(), "{key}");
        assert!(auth.user(&other).await.is_ok(), "{key}");
    }
}

#[tokio::test]
async fn a_token_can_name_the_person_and_the_roles() {
    let auth = Auth::new(&FakeAuth::start().await.config(&[]));
    let mut with = claims("tester-a", &["content.view"]);
    // An `auth` from before has neither claim.
    let user = auth.user(&cookie(&signed("test", &with))).await.unwrap();
    assert_eq!((user.name(), user.roles().len()), ("tester-a", 0));
    with["name"] = "Tester A".into();
    with["roles"] = json!(["owner", "editor"]);
    let user = auth.user(&cookie(&signed("test", &with))).await.unwrap();
    assert_eq!((user.login(), user.name()), ("tester-a", "Tester A"));
    assert_eq!(user.roles(), ["owner", "editor"]);
}

#[tokio::test]
async fn a_broker_that_is_away_is_one_warning() {
    let (log, _guard) = Log::start();
    let fake = FakeAuth::start().await;
    let url = "amqp://cms:hunter2@127.0.0.1:1/";
    let auth = Auth::new(&fake.config(&[("CMS_AMQP_URL", url)]));
    // More than one try.
    sleep(Duration::from_secs(6)).await;
    assert!(auth.user(&session("a", "viewer")).await.is_ok());
    let lines = log.take();
    let warnings: Vec<_> = lines.iter().filter(|l| l["level"] == "WARN").collect();
    assert_eq!(warnings.len(), 1, "{lines:?}");
    assert!(
        lines.iter().all(|line| line["level"] != "ERROR"),
        "{lines:?}"
    );
}
