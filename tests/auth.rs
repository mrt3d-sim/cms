//! Accounts, sessions and sign-in (CMS-07) over the real router and PostgreSQL.

#![allow(clippy::disallowed_methods)] // The tests import as the command line does.

mod common;

use std::{io::Write, process::Stdio, time::Duration};

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Method, Request, header},
    response::Response,
};
use cms::{
    auth::{Owner, Role, User, create_user, reset_passphrase},
    store,
};
use common::{PREVIEW_KEY, SEED, TestDb, cms, config, owner, session, user};
use sqlx::{ConnectOptions, PgPool};
use tokio::time::{advance, pause, resume};
use tower::ServiceExt;

const PASSPHRASE: &str = "correct horse battery";
const ORIGIN: &str = "http://localhost:8082";

/// A router with the accounts `dida` (owner) and `edi` (editor).
async fn accounts(test: &str) -> Option<(TestDb, PgPool, Router)> {
    let db = TestDb::create(test).await?;
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    for (login, role) in [("Dida", Role::Owner), ("edi", Role::Editor)] {
        create_user(&pool, login, role, PASSPHRASE.into())
            .await
            .unwrap();
    }
    let app = cms::router(pool.clone(), config(Some(PREVIEW_KEY)));
    Some((db, pool, app))
}

async fn send(
    app: &Router,
    method: Method,
    path: &str,
    headers: &HeaderMap,
    body: &str,
) -> Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_owned()))
        .unwrap();
    request.headers_mut().extend(headers.clone());
    app.clone().oneshot(request).await.unwrap()
}

/// `cookies` as a browser sends them back.
fn from_page(cookies: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::ORIGIN, ORIGIN.parse().unwrap());
    headers.insert(header::COOKIE, cookies.parse().unwrap());
    headers
}

async fn sign_in(app: &Router, login: &str, passphrase: &str, cookies: &str) -> Response {
    let body = format!("login={login}&passphrase={}", passphrase.replace(' ', "+"));
    send(app, Method::POST, "/sign-in", &from_page(cookies), &body).await
}

fn location(response: &Response) -> &str {
    assert_eq!(response.status(), 303);
    response.headers()[header::LOCATION].to_str().unwrap()
}

fn set_cookies(response: &Response) -> Vec<&str> {
    let values = response.headers().get_all(header::SET_COOKIE).iter();
    values.map(|value| value.to_str().unwrap()).collect()
}

/// The session and the device cookie of a successful sign-in, as `name=value`.
fn cookies(response: &Response) -> [String; 2] {
    assert_eq!(location(response), "/admin");
    let set = set_cookies(response);
    assert_eq!(set.len(), 2);
    [0, 1].map(|i| set[i].split(';').next().unwrap().to_owned())
}

async fn preview(app: &Router, cookies: &str) -> u16 {
    let mut headers = from_page(cookies);
    headers.remove(header::ORIGIN);
    let response = send(app, Method::GET, "/api/v1/preview", &headers, "").await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    response.status().as_u16()
}

#[tokio::test]
async fn signs_in_with_safe_cookies_and_out_again() {
    let Some((db, pool, app)) = accounts("auth_flow").await else {
        return;
    };
    store::import(&pool, SEED, &Owner::of_the_command_line())
        .await
        .unwrap();

    let response = sign_in(&app, "DIDA", PASSPHRASE, "").await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let attributes = "; Path=/; HttpOnly; Secure; SameSite=Strict";
    let set = set_cookies(&response);
    assert!(set[0].starts_with("cms_session=") && set[0].ends_with(attributes));
    assert!(set[1].ends_with(&format!("{attributes}; Max-Age=31536000")));
    let [first, device] = cookies(&response);
    let token = first.strip_prefix("cms_session=").unwrap();
    assert_eq!(token.len(), 64);
    let stored: String = sqlx::query_scalar(
        "SELECT s::text || u::text FROM cms.sessions s, cms.users u WHERE u.id = s.user_id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!stored.contains(token) && !stored.contains(PASSPHRASE));

    assert_eq!(preview(&app, &first).await, 200);
    assert_eq!(preview(&app, &format!("a=b; {first}; {device}")).await, 200);

    // A new session at every sign-in; the old one of this browser ends.
    let [second, _] = cookies(&sign_in(&app, "dida", PASSPHRASE, &first).await);
    assert_ne!(first, second);
    assert_eq!(preview(&app, &first).await, 401);
    assert_eq!(preview(&app, &second).await, 200);

    let response = send(&app, Method::POST, "/sign-out", &from_page(&second), "").await;
    assert_eq!(location(&response), "/sign-in");
    assert_eq!(
        set_cookies(&response),
        [format!("cms_session={attributes}; Max-Age=0")]
    );
    assert_eq!(preview(&app, &second).await, 401);
    // Again, without a session: nothing to do.
    let response = send(&app, Method::POST, "/sign-out", &from_page(&second), "").await;
    assert_eq!(location(&response), "/sign-in");
    db.drop().await;
}

#[tokio::test]
async fn only_a_live_session_counts() {
    let Some((db, pool, app)) = accounts("auth_sessions").await else {
        return;
    };
    store::import(&pool, SEED, &Owner::of_the_command_line())
        .await
        .unwrap();
    let [live, device] = cookies(&sign_in(&app, "edi", PASSPHRASE, "").await);

    let mut tampered = live.clone();
    let last = if tampered.pop() == Some('0') {
        '1'
    } else {
        '0'
    };
    tampered.push(last);
    for cookies in [
        "",
        "cms_session",
        "cms_session=",
        "cms_session=x",
        &tampered,
        &device,
    ] {
        assert_eq!(preview(&app, cookies).await, 401, "{cookies}");
    }

    let age = async |column: &str, interval: &str| {
        let sql = format!("UPDATE cms.sessions SET {column} = now() - interval '{interval}'");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&pool)
            .await
            .unwrap();
        preview(&app, &live).await
    };
    // Every request extends the idle time, but not the lifetime.
    assert_eq!(age("last_seen_at", "11 hours 59 minutes").await, 200);
    let idle: bool = sqlx::query_scalar(
        "SELECT bool_or(last_seen_at < now() - interval '1 hour') FROM cms.sessions",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!idle);
    assert_eq!(age("last_seen_at", "12 hours").await, 401);
    assert_eq!(age("last_seen_at", "0 hours").await, 200);
    assert_eq!(age("created_at", "6 days 23 hours").await, 200);
    assert_eq!(age("created_at", "7 days").await, 401);

    // The next sign-in, also of somebody else, removes the expired row.
    cookies(&sign_in(&app, "dida", PASSPHRASE, "").await);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM cms.sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    db.drop().await;
}

#[tokio::test]
async fn unknown_login_and_wrong_passphrase_get_the_same_answer() {
    let Some((db, _, app)) = accounts("auth_wrong").await else {
        return;
    };
    let mut answers = Vec::new();
    for (login, passphrase) in [
        ("dida", "wrong horse battery"),
        ("nobody", PASSPHRASE),
        ("not+a+login", PASSPHRASE),
        ("", ""),
    ] {
        let mut response = sign_in(&app, login, passphrase, "").await;
        assert_eq!(location(&response), "/sign-in?problem=credentials");
        response.headers_mut().remove("x-request-id").unwrap();
        answers.push(response.headers().clone());
    }
    assert!(answers.iter().all(|headers| *headers == answers[0]));
    db.drop().await;
}

#[tokio::test]
async fn a_post_needs_the_origin_of_the_service() {
    let Some((db, pool, app)) = accounts("auth_origin").await else {
        return;
    };
    let headers = session(&pool, "eva", "editor").await;
    for origin in [
        None,
        Some("null"),
        Some("http://localhost:4322"),
        Some("http://localhost:8082.example.org"),
        Some("https://localhost:8082"),
    ] {
        let mut headers = headers.clone();
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        // Also where there is no route yet.
        for path in ["/sign-in", "/sign-out", "/healthz", "/api/admin/publish"] {
            for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
                let response = send(&app, method, path, &headers, "").await;
                assert_eq!(response.status(), 403, "{path} {origin:?}");
                assert!(response.headers().contains_key("x-request-id"));
            }
        }
    }
    // The session is still there.
    assert!(User::from_session(&pool, &headers).await.unwrap().is_some());
    let mut headers = headers.clone();
    headers.insert(header::ORIGIN, ORIGIN.parse().unwrap());
    let response = send(&app, Method::POST, "/api/admin/publish", &headers, "").await;
    assert_eq!(response.status(), 404);
    db.drop().await;
}

#[tokio::test]
async fn the_limit_stops_a_burst_and_lets_go_again() {
    let Some((db, _, app)) = accounts("auth_limit").await else {
        return;
    };
    let [_, device] = cookies(&sign_in(&app, "dida", PASSPHRASE, "").await);

    for login in ["dida", "nobody"] {
        let mut burst = tokio::task::JoinSet::new();
        for _ in 0..12 {
            let app = app.clone();
            burst.spawn(async move {
                let response = sign_in(&app, login, "wrong horse battery", "").await;
                location(&response).to_owned()
            });
        }
        let answers = burst.join_all().await;
        let count = |problem| answers.iter().filter(|a| a.ends_with(problem)).count();
        assert_eq!((count("=credentials"), count("=limit")), (5, 7), "{login}");
    }

    // Even the right passphrase has to wait, except in a browser that signed in before.
    let response = sign_in(&app, "dida", PASSPHRASE, "").await;
    assert_eq!(location(&response), "/sign-in?problem=limit");
    let response = sign_in(&app, "dida", PASSPHRASE, "cms_device=0").await;
    assert_eq!(location(&response), "/sign-in?problem=limit");
    cookies(&sign_in(&app, "dida", PASSPHRASE, &device).await);

    pause();
    advance(Duration::from_secs(60)).await;
    resume();
    cookies(&sign_in(&app, "dida", PASSPHRASE, "").await);
    db.drop().await;
}

#[tokio::test]
async fn only_an_owner_can_become_an_owner_value() {
    let Some((db, pool, _)) = accounts("auth_roles").await else {
        return;
    };
    // `publish` and `restore` take `&Owner`, and this is the only way from a session to one.
    let editor = user(&pool, "eva", "editor").await;
    assert_eq!((editor.login(), editor.role()), ("eva", Role::Editor));
    assert!(editor.into_owner().is_none());

    let headers = session(&pool, "olga", "owner").await;
    sqlx::query("UPDATE cms.users SET role = 'editor' WHERE login = 'olga'")
        .execute(&pool)
        .await
        .unwrap();
    let demoted = User::from_session(&pool, &headers).await.unwrap().unwrap();
    assert!(demoted.into_owner().is_none());
    assert_eq!(owner(&pool, "otto").await.user().login(), "otto");
    db.drop().await;
}

#[tokio::test]
async fn accounts_are_unique_and_a_reset_ends_the_sessions() {
    let Some((db, pool, app)) = accounts("auth_accounts").await else {
        return;
    };
    let create = async |login: &str, passphrase: &str| {
        create_user(&pool, login, Role::Editor, passphrase.into()).await
    };
    assert!(
        create("DIDA", PASSPHRASE)
            .await
            .unwrap_err()
            .contains("exists")
    );
    for (login, passphrase) in [
        ("a b", PASSPHRASE),
        ("new", "fourteen chars"),
        ("new", "two lines of\na passphrase"),
        ("new", &"x".repeat(257)),
    ] {
        assert!(create(login, passphrase).await.is_err(), "{login}");
    }

    let [live, _] = cookies(&sign_in(&app, "dida", PASSPHRASE, "").await);
    let [other, _] = cookies(&sign_in(&app, "edi", PASSPHRASE, "").await);
    let new = "another horse battery";
    assert!(reset_passphrase(&pool, "nobody", new.into()).await.is_err());
    reset_passphrase(&pool, "Dida", new.into()).await.unwrap();
    // 401 without a session; 409 because there is nothing to preview.
    assert_eq!(preview(&app, &live).await, 401);
    assert_eq!(preview(&app, &other).await, 409);
    let response = sign_in(&app, "dida", PASSPHRASE, "").await;
    assert_eq!(location(&response), "/sign-in?problem=credentials");
    cookies(&sign_in(&app, "dida", new, "").await);
    db.drop().await;
}

#[tokio::test]
async fn the_command_line_reads_the_passphrase_from_stdin() {
    let Some((db, pool, app)) = accounts("auth_cli").await else {
        return;
    };
    let dsn = db.options.to_url_lossy().to_string();
    let run = |arguments: &str, stdin: &str| {
        let mut process = cms(&dsn)
            .args(arguments.split(' '))
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Fails when the program ends without reading, as it does for wrong arguments.
        let _ = process.stdin.take().unwrap().write_all(stdin.as_bytes());
        let output = process.wait_with_output().unwrap();
        let printed = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
        assert!(!printed.contains("horse"), "{printed}");
        (output.status.success(), printed)
    };

    let create = "user create --login Nina --role editor";
    let (ok, log) = run(create, "new horse battery\n");
    assert!(ok, "{log}");
    cookies(&sign_in(&app, "nina", "new horse battery", "").await);
    let (ok, log) = run(create, "other horse battery\n");
    assert!(!ok && log.contains("exists"), "{log}");
    let (ok, log) = run("user create --login short --role editor", "horse\n");
    assert!(!ok && log.contains("15 to 256"), "{log}");
    for wrong in [
        "user create --login x --role admin",
        "user create --login x",
        "user passphrase",
        "user",
    ] {
        let (ok, log) = run(wrong, "new horse battery\n");
        assert!(!ok && log.contains("usage"), "{wrong}: {log}");
    }

    let (ok, log) = run("user passphrase --login nina", "third horse battery\r\n");
    assert!(ok, "{log}");
    cookies(&sign_in(&app, "nina", "third horse battery", "").await);
    let role: String = sqlx::query_scalar("SELECT role FROM cms.users WHERE login = 'nina'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "editor");
    db.drop().await;
}
