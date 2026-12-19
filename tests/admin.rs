//! The admin interface (CMS-08, CMS-09) over the real router and PostgreSQL: who may do what, and that no text is lost.
//! What a page looks like and what its scripts do is tested in `e2e/`.

#![allow(clippy::disallowed_methods)] // The tests import as the command line does.

mod common;

use std::time::{Duration, Instant};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Request, header},
};
use cms::{auth::Publisher, content::TEXTS, store};
use common::{
    SEED, TestDb,
    auth::{FakeAuth, ISSUER, claims, cookie, session, signed},
};
use form_urlencoded::byte_serialize;
use sqlx::PgPool;
use tonic::Code;
use tower::ServiceExt;

const ORIGIN: &str = "http://localhost:8082";
const HERO: &str = "/admin/documents/hero";

struct Answer {
    status: u16,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn header(&self, name: header::HeaderName) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }

    fn has(&self, text: &str) -> bool {
        self.body.contains(text)
    }

    /// The value of a hidden field.
    fn hidden(&self, name: &str) -> &str {
        let start = format!(r#"name="{name}" value=""#);
        let (_, rest) = self
            .body
            .split_once(&start)
            .expect("the page has the field");
        rest.split('"').next().unwrap()
    }
}

async fn send(app: &Router, request: Request<Body>) -> Answer {
    let response = app.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, usize::MAX).await.unwrap();
    Answer {
        status: parts.status.as_u16(),
        headers: parts.headers,
        body: String::from_utf8(body.to_vec()).unwrap(),
    }
}

async fn get(app: &Router, path: &str, who: &HeaderMap) -> Answer {
    let mut request = Request::get(path).body(Body::empty()).unwrap();
    request.headers_mut().extend(who.clone());
    send(app, request).await
}

async fn post(app: &Router, path: &str, who: &HeaderMap, fields: &[(String, String)]) -> Answer {
    let body: Vec<_> = fields
        .iter()
        .map(|(name, value)| format!("{}={}", encoded(name), encoded(value)))
        .collect();
    let mut request = Request::post(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.join("&")))
        .unwrap();
    request.headers_mut().extend(who.clone());
    send(app, request).await
}

fn encoded(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    pairs.iter().map(owned).collect()
}

/// The form of the hero, as an editor would send it: every text short, and this title.
fn hero(rev: i32, title: &str) -> Vec<(String, String)> {
    let mut form = vec![("rev".to_owned(), rev.to_string())];
    for field in TEXTS.iter().filter(|field| field.document == "hero") {
        let text = if field.key == "hero.title" {
            title
        } else {
            "ok"
        };
        for language in ["id", "en"] {
            form.push((format!("{}.{language}", field.key), text.to_owned()));
        }
    }
    form
}

struct Site {
    db: TestDb,
    pool: PgPool,
    auth: FakeAuth,
    app: Router,
    owner: HeaderMap,
    editor: HeaderMap,
}

/// The landing page as release 1, an owner `dida` and an editor `edi`, both signed in.
async fn site(test: &str) -> Option<Site> {
    let db = TestDb::create(test).await?;
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    store::import(&pool, SEED, &Publisher::of_the_command_line())
        .await
        .unwrap();
    let auth = FakeAuth::start().await;
    Some(Site {
        owner: session("dida", "owner"),
        editor: session("edi", "editor"),
        app: cms::router(pool.clone(), auth.config(&[])),
        auth,
        pool,
        db,
    })
}

impl Site {
    async fn hero_rev(&self) -> i32 {
        sqlx::query_scalar("SELECT rev FROM cms.drafts WHERE document = 'hero'")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn releases(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM cms.releases")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn every_page_needs_a_session_and_has_the_safe_headers() {
    let Some(site) = site("admin_pages").await else {
        return;
    };
    let nobody = HeaderMap::new();
    for (path, status) in [
        ("/admin", 200),
        (HERO, 200),
        ("/admin/documents/station.BHI", 200),
        ("/admin/documents/nope", 404),
        ("/admin/publish", 200),
        ("/admin/releases", 200),
        ("/admin/releases/1", 200),
        ("/admin/releases/1?against=drafts", 200),
        ("/admin/releases/2", 404),
        ("/admin/releases/x", 404),
        ("/admin/releases/1/restore", 200),
    ] {
        let refused = get(&site.app, path, &nobody).await;
        assert_eq!(refused.status, 303, "{path}");
        let back = format!(
            "{path}{}resumed=1",
            if path.contains('?') { '&' } else { '?' }
        );
        assert_eq!(refused.header(header::LOCATION), resume(&back), "{path}");
        assert!(refused.body.is_empty(), "{path}");

        let mut who = site.editor.clone();
        who.insert(header::ORIGIN, "http://localhost:4322".parse().unwrap());
        let page = get(&site.app, path, &who).await;
        assert_eq!(page.status, status, "{path}");
        check_page(&page, path);
    }
    for (path, status) in [("/admin?resumed=1", 401), ("/admin/nope", 404)] {
        let page = get(&site.app, path, &nobody).await;
        assert_eq!(page.status, status, "{path}");
        check_page(&page, path);
    }
    site.db.drop().await;
}

/// The page of `auth` that refreshes the session and sends the browser back to `back`.
fn resume(back: &str) -> String {
    let back: String = byte_serialize(format!("{ORIGIN}{back}").as_bytes()).collect();
    format!("{ISSUER}/v1/session/resume?return_to={back}")
}

fn check_page(page: &Answer, path: &str) {
    assert_eq!(page.header(header::CACHE_CONTROL), "no-store", "{path}");
    assert_eq!(page.header(header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    assert_eq!(page.header(header::REFERRER_POLICY), "strict-origin");
    assert_eq!(
        page.header(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        "",
        "{path}"
    );
    let policy = page.header(header::CONTENT_SECURITY_POLICY);
    assert!(policy.contains("frame-ancestors 'none'") && !policy.contains("unsafe-inline"));
    assert!(policy.contains(&format!("form-action 'self' {ISSUER};")));
    assert!(policy.contains(&format!("connect-src 'self' {ISSUER};")));
    let (_, nonce) = policy.split_once("'nonce-").unwrap();
    let nonce = format!(r#"nonce="{}""#, nonce.split('\'').next().unwrap());
    for script in page.body.split("<script").skip(1) {
        assert!(script.split('>').next().unwrap().contains(&nonce), "{path}");
    }
    assert!(page.has("bukan produk resmi MRT Jakarta; data disimulasikan."));
    assert!(page.has("not an official MRT Jakarta product; data simulated."));
}

#[tokio::test]
async fn a_text_is_saved_or_comes_back() {
    let Some(site) = site("admin_save").await else {
        return;
    };
    let (app, nasty) = (&site.app, r#""><script>alert('x')</script>&amp;"#);
    let escaped = "&lt;script&gt;alert(";

    // Not complete, but saved; the page then says what blocks publishing.
    let saved = post(app, HERO, &site.editor, &hero(1, nasty)).await;
    assert_eq!(saved.status, 303);
    assert_eq!(saved.header(header::LOCATION), format!("{HERO}?saved=2"));
    let page = get(app, saved.header(header::LOCATION), &site.editor).await;
    assert!(page.has("Saved as revision 2.") && page.has("Remove HTML tags"));
    assert!(page.has(escaped) && !page.has("<script>alert"));
    assert!(page.has(r##"href="#hero.title.id""##) && page.has(r#"id="hero.title.id""#));

    // Somebody else was faster: both texts are in the page, and nothing is written.
    let conflict = post(app, HERO, &site.owner, &hero(1, "Mine")).await;
    assert_eq!(conflict.status, 409);
    assert!(conflict.has("edi saved revision 2 on"));
    assert!(conflict.has(r#"value="Mine""#) && conflict.has(escaped));
    assert!(!conflict.has("<script>alert"));
    assert_eq!(conflict.hidden("rev"), "2");
    assert_eq!(site.hero_rev().await, 2);
    // The same text as the other one: nothing to compare.
    let same = post(app, HERO, &site.owner, &hero(1, nasty)).await;
    assert_eq!(same.header(header::LOCATION), format!("{HERO}?saved=2"));

    // The session is over: the text comes back, without anything from the database.
    let over = post(app, HERO, &HeaderMap::new(), &hero(2, "Typed")).await;
    assert_eq!(over.status, 401);
    assert!(conflict.has("by edi"));
    assert!(over.has(r#"value="Typed""#) && over.has("Your session ended"));
    assert!(!over.has("by edi") && !over.has("alert("));
    assert!(over.has(&resume("/admin")) && over.has(r#"target="_blank""#));
    // The same for an account without the right.
    let viewer = session("vi", "viewer");
    let refused = post(app, HERO, &viewer, &hero(2, "Typed")).await;
    assert_eq!(refused.status, 403);
    assert!(refused.has(r#"value="Typed""#) && refused.has("may not change this document"));
    let operator = session("op", "operator");
    let refused = post(app, HERO, &operator, &hero(2, "Typed")).await;
    assert_eq!(refused.status, 403);
    assert!(refused.has(r#"value="Typed""#) && !refused.has("alert("));
    assert_eq!(site.hero_rev().await, 2);

    // A form that did not arrive whole changes nothing.
    let mut half = hero(2, "Half");
    half.pop();
    assert_eq!(post(app, HERO, &site.owner, &half).await.status, 400);
    // A whole document may be large, every other form may not.
    let long = "x".repeat(20_000);
    assert_eq!(
        post(app, HERO, &site.owner, &hero(2, &long)).await.status,
        303
    );
    let huge = "x".repeat(400_000);
    assert_eq!(
        post(app, HERO, &site.owner, &hero(3, &huge)).await.status,
        413
    );
    let publish = fields(&[("latest", "1"), ("sha256", &long), ("confirmed", "on")]);
    let refused = post(app, "/admin/publish", &site.owner, &publish).await;
    assert_eq!(refused.status, 400);

    // Another site cannot send the form.
    let mut request = Request::post(HERO).body(Body::empty()).unwrap();
    request.headers_mut().extend(site.owner.clone());
    assert_eq!(send(app, request).await.status, 403);
    assert_eq!(site.hero_rev().await, 3);
    site.db.drop().await;
}

#[tokio::test]
async fn lists_change_in_the_form_and_are_saved_later() {
    let Some(site) = site("admin_lists").await else {
        return;
    };
    let path = "/admin/documents/station.BHI";
    let mut form = fields(&[
        ("rev", "1"),
        ("sources[0].key", "a"),
        ("sources[0].label.id", "A"),
        ("sources[0].label.en", "A"),
        ("sources[0].url", "https://www.jakartamrt.co.id/"),
        ("sources[0].accessed", "2026-12-01"),
        ("change", "add sources"),
    ]);
    let page = post(&site.app, path, &site.editor, &form).await;
    assert_eq!(page.status, 200);
    assert!(page.has(r#"name="sources[0].key""#) && page.has(r#"name="sources[1].key""#));
    let rev = "SELECT rev FROM cms.drafts WHERE document = 'station.BHI'";
    let rev: i32 = sqlx::query_scalar(rev).fetch_one(&site.pool).await.unwrap();
    assert_eq!(rev, 1);
    form.pop();
    form.push(("change".into(), "remove sources[7]".into()));
    assert_eq!(post(&site.app, path, &site.editor, &form).await.status, 400);
    site.db.drop().await;
}

#[tokio::test]
async fn only_who_may_publishes_and_restores_what_was_on_the_page() {
    let Some(site) = site("admin_release").await else {
        return;
    };
    let (app, publish, restore) = (&site.app, "/admin/publish", "/admin/releases/1/restore");
    let saved = post(app, HERO, &site.editor, &hero(1, "New title")).await;
    assert_eq!(saved.status, 303);

    let for_editor = get(app, publish, &site.editor).await;
    assert!(for_editor.has("Your account may not publish.") && !for_editor.has("sha256"));
    let review = get(app, publish, &site.owner).await;
    assert!(review.has("New title") && review.has("station, simulated"));
    let sha256 = review.hidden("sha256").to_owned();
    let form = fields(&[("latest", "1"), ("sha256", &sha256), ("confirmed", "on")]);
    let latest = |n: &str| fields(&[("latest", n)]);

    assert_eq!(post(app, publish, &site.editor, &form).await.status, 403);
    assert_eq!(
        post(app, restore, &site.editor, &latest("1")).await.status,
        403
    );
    let nobody = post(app, publish, &HeaderMap::new(), &form).await;
    assert_eq!(nobody.status, 401);
    assert_eq!(nobody.hidden("sha256"), sha256);
    // Without the tick.
    assert_eq!(
        post(app, publish, &site.owner, &form[..2]).await.status,
        400
    );
    // The draft changed after the page was opened.
    let saved = post(app, HERO, &site.editor, &hero(2, "Newer title")).await;
    assert_eq!(saved.status, 303);
    let stale = post(app, publish, &site.owner, &form).await;
    assert_eq!(stale.status, 409);
    assert!(stale.has("nothing was published") && stale.has("Newer title"));
    assert_eq!(site.releases().await, 1);

    let form = fields(&[
        ("latest", stale.hidden("latest")),
        ("sha256", stale.hidden("sha256")),
        ("confirmed", "on"),
    ]);
    let published = post(app, publish, &site.owner, &form).await;
    assert_eq!(
        published.header(header::LOCATION),
        "/admin/releases?published=2"
    );
    // A second click.
    assert_eq!(post(app, publish, &site.owner, &form).await.status, 409);

    assert_eq!(
        post(app, restore, &site.owner, &latest("1")).await.status,
        409
    );
    assert_eq!(site.releases().await, 2);
    let restored = post(app, restore, &site.owner, &latest("2")).await;
    assert_eq!(
        restored.header(header::LOCATION),
        "/admin/releases?restored=3"
    );
    let hero = get(app, HERO, &site.owner).await;
    assert!(hero.has("station, simulated") && !hero.has("Newer title"));
    site.db.drop().await;
}

#[tokio::test]
async fn publishing_asks_auth_at_that_moment() {
    let Some(site) = site("admin_ask").await else {
        return;
    };
    let (app, auth) = (&site.app, &site.auth);
    let saved = post(app, HERO, &site.editor, &hero(1, "New title")).await;
    assert_eq!(saved.status, 303);
    let review = get(app, "/admin/publish", &site.owner).await;
    let sha256 = review.hidden("sha256").to_owned();
    let publish = fields(&[("latest", "1"), ("sha256", &sha256), ("confirmed", "on")]);
    let restore = fields(&[("latest", "1")]);
    let forms = [
        ("/admin/publish", &publish),
        ("/admin/releases/1/restore", &restore),
    ];

    for (error, status, text) in [
        (
            (Code::Unauthenticated, "session_ended"),
            401,
            "Your session ended",
        ),
        (
            (Code::Internal, "what"),
            503,
            "The sign-in service does not answer",
        ),
    ] {
        auth.state().error = Some(error);
        for (path, form) in forms {
            let refused = post(app, path, &site.owner, form).await;
            assert_eq!(refused.status, status, "{path}");
            assert!(refused.has(text), "{path}");
            assert_eq!(refused.hidden("latest"), "1", "{path}");
        }
    }
    auth.state().error = None;
    auth.state().delay = Duration::from_secs(5);
    let start = Instant::now();
    let refused = post(app, "/admin/publish", &site.owner, &publish).await;
    assert_eq!(refused.status, 503);
    assert!(start.elapsed() < Duration::from_secs(4));
    auth.state().delay = Duration::ZERO;

    // The right was taken away, and the token does not know it yet.
    auth.state().rights_gone = true;
    for (path, form) in forms {
        let refused = post(app, path, &site.owner, form).await;
        assert_eq!(refused.status, 403, "{path}");
        assert!(refused.has("Your account may not do this"));
    }
    assert_eq!(site.releases().await, 1);
    site.db.drop().await;
}

#[tokio::test]
async fn an_account_sees_only_what_it_may() {
    let Some(site) = site("admin_rights").await else {
        return;
    };
    let app = &site.app;
    let sign_out = format!(r#"action="{ISSUER}/v1/session/sign-out""#);
    let station = "/admin/documents/station.BHI";
    let pages = ["/admin", HERO, station, "/admin/publish", "/admin/releases"];
    let more = ["/admin/releases/1", "/admin/releases/1/restore"];

    let operator = session("op", "operator");
    for path in pages.into_iter().chain(more) {
        let page = get(app, path, &operator).await;
        assert_eq!(page.status, 403, "{path}");
        assert!(page.has("Your account may not open this page"), "{path}");
        assert!(page.has(&sign_out) && page.has("<b>op</b>"), "{path}");
        assert!(!page.has("station, simulated"), "{path}");
    }
    // Reads everything, and has no button to change it.
    let viewer = session("vi", "viewer");
    for path in pages.into_iter().chain(more) {
        assert_eq!(get(app, path, &viewer).await.status, 200, "{path}");
    }
    let page = get(app, HERO, &viewer).await;
    assert!(page.has("may only read this document") && !page.has("Save draft"));
    let page = get(app, HERO, &site.editor).await;
    assert!(!page.has("may only read this document") && page.has("Save draft"));
    let page = get(app, more[1], &viewer).await;
    assert!(page.has("Your account may not restore a release.") && !page.has("name=\"latest\""));

    // One module of the two.
    let facts = claims("fa", &["station_facts.view"]);
    let facts = cookie(&signed("test", &facts));
    let list = get(app, "/admin", &facts).await;
    assert!(list.has("/admin/documents/station.BHI") && !list.has(HERO));
    assert!(!list.has(r#"href="/admin/releases""#));
    assert_eq!(get(app, HERO, &facts).await.status, 403);
    assert_eq!(get(app, station, &facts).await.status, 200);
    site.db.drop().await;
}

#[tokio::test]
async fn the_text_comes_back_when_postgres_or_auth_is_away() {
    let pool = || PgPool::connect_lazy("postgres://cms@127.0.0.1:1/cms").unwrap();
    let auth = FakeAuth::start().await;
    let app = cms::router(pool(), auth.config(&[]));
    let who = session("edi", "editor");
    let page = post(&app, HERO, &who, &hero(1, "Typed")).await;
    assert_eq!(page.status, 503);
    assert!(page.has(r#"value="Typed""#) && page.has("The database does not answer"));
    assert_eq!(get(&app, "/admin", &who).await.status, 503);

    let away = [("CMS_AUTH_JWKS_URL", "http://127.0.0.1:1/keys")];
    let app = cms::router(pool(), auth.config(&away));
    let page = post(&app, HERO, &who, &hero(1, "Typed")).await;
    assert_eq!(page.status, 503);
    assert!(page.has(r#"value="Typed""#) && page.has("The sign-in service does not answer"));
    let page = get(&app, "/admin", &who).await;
    assert_eq!(page.status, 503);
    assert!(page.has("The sign-in service does not answer"));
}
