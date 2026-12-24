//! The admin interface (CMS-08, CMS-09) over the real router and PostgreSQL: who may do what, and that no text is lost.
//! What a page looks like and what its scripts do is tested in `e2e/`.

#![allow(clippy::disallowed_methods)] // The tests import as the command line does.

mod common;

use std::time::{Duration, Instant};

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Request, header},
};
use cms::{
    auth::Publisher,
    content::{self, PageText, TEXTS},
    store,
};
use common::{
    OLD_SEED, SEED, TestDb,
    auth::{FakeAuth, ISSUER, claims, cookie, session, signed},
    fill_as_version_1,
    http::{check_page, fields, get, post, resume, send},
};
use sqlx::PgPool;
use tonic::Code;

const HERO: &str = "/admin/content/hero/edit";
const STATION: &str = "/admin/station-facts/BHI/edit";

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

/// The landing page as release 1, an owner `tester-a` and an editor `tester-b`, both signed in.
async fn site(test: &str) -> Option<Site> {
    let db = TestDb::create(test).await?;
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    store::import(&pool, SEED, &Publisher::of_the_command_line())
        .await
        .unwrap();
    let auth = FakeAuth::start().await;
    Some(Site {
        owner: session("tester-a", "owner"),
        editor: session("tester-b", "editor"),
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
        ("/admin/content", 200),
        ("/admin/content?sort=saved&dir=desc&page=7", 200),
        ("/admin/content/hero", 200),
        (HERO, 200),
        ("/admin/content/nope", 404),
        ("/admin/content/nope/edit", 404),
        ("/admin/content/station.BHI", 404),
        ("/admin/content/BHI", 404),
        ("/admin/station-facts", 200),
        ("/admin/station-facts/BHI", 200),
        (STATION, 200),
        ("/admin/content/navbar/edit", 200),
        ("/admin/content/story_order", 200),
        ("/admin/content/story_order/edit", 200),
        ("/admin/content/app_links", 200),
        ("/admin/content/app_links/edit", 200),
        ("/admin/content/footer", 200),
        ("/admin/content/footer/edit", 200),
        ("/admin/content/page.about", 200),
        ("/admin/content/page.about/edit", 200),
        ("/admin/content/page.accessibility", 200),
        ("/admin/content/page.accessibility/edit", 200),
        ("/admin/content/page.other", 404),
        ("/admin/revisions/page.about/1", 404),
        ("/admin/revisions/footer/1", 200),
        ("/admin/station-facts/hero", 404),
        ("/admin/publish", 200),
        ("/admin/releases", 200),
        ("/admin/releases/1", 200),
        ("/admin/releases/1?against=drafts", 200),
        ("/admin/releases/2", 404),
        ("/admin/releases/x", 404),
        ("/admin/releases/1/restore", 200),
        ("/admin/revisions", 200),
        (
            "/admin/revisions?document=nope&author=%00%25&from=x&to=9999-12-31&size=7",
            200,
        ),
        ("/admin/revisions/hero/1", 200),
        ("/admin/revisions/station.BHI/1", 200),
        ("/admin/revisions/hero/2", 404),
        ("/admin/revisions/hero/x", 404),
        ("/admin/revisions/nope/1", 404),
        ("/admin/access", 403),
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
    assert!(conflict.has("tester-b saved revision 2 on"));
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
    check_page(&over, HERO);
    assert!(conflict.has("by tester-b"));
    assert!(over.has(r#"value="Typed""#) && over.has("Your session ended"));
    assert!(!over.has("by tester-b") && !over.has("alert("));
    assert!(over.has(&resume("/admin")) && over.has(r#"target="_blank""#));
    // A text of more than one line cannot leave its field either.
    let mut form = hero(2, "Typed");
    let lede = form.iter_mut().find(|(name, _)| name == "hero.lede.id");
    lede.unwrap().1 = "</textarea><b>&amp;".into();
    let over = post(app, HERO, &HeaderMap::new(), &form).await;
    let shown = ">\n&lt;/textarea>&lt;b>&amp;amp;</textarea>";
    assert!(over.has(shown), "{}", over.body);
    // But a large form of nobody is not even read.
    let long = hero(2, &"x".repeat(50_000));
    let over = post(app, HERO, &HeaderMap::new(), &long).await;
    assert_eq!(over.status, 401);
    assert!(!over.has("xxx") && over.has("/sign-in?return_to="));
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
    let path = STATION;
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

/// Decision 282.
#[tokio::test]
async fn a_pinned_fact_says_what_a_change_of_it_needs() {
    let Some(site) = site("admin_pinned").await else {
        return;
    };
    let page = get(&site.app, STATION, &site.editor).await;
    let ids = page
        .body
        .split("id=\"")
        .filter_map(|at| at.split('"').next());
    let hints: Vec<_> = ids.filter(|id| id.ends_with("-pinned")).collect();
    assert_eq!(hints.len(), 5);
    for text in [
        "Decision 88 pins this fact",
        "Keputusan 89 menetapkan fakta ini",
    ] {
        assert!(page.has(text), "{text}");
    }
    // Both languages of the value and of the note, and the source.
    for id in hints {
        let joined = format!("aria-describedby=\"{id}\"");
        assert!(page.body.matches(&joined).count() >= 5, "{id}");
    }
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
    assert!(review.has("New title") && review.has("station at work"));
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
    assert!(hero.has("station at work") && !hero.has("Newer title"));
    site.db.drop().await;
}

/// A role of its own can have the releases and not the texts in them.
#[tokio::test]
async fn release_pages_leave_out_what_the_person_may_not_view() {
    let Some(site) = site("admin_left_out").await else {
        return;
    };
    let app = &site.app;
    let saved = post(app, HERO, &site.editor, &hero(1, "Secret official title")).await;
    assert_eq!(saved.status, 303);
    let holding = |more: &[&str]| {
        let permissions = [
            &["releases.view", "releases.publish", "releases.restore"],
            more,
        ]
        .concat();
        cookie(&signed("test", &claims("a", &permissions)))
    };
    let (left_out, same) = (
        "Some documents are not shown here",
        "There are no differences.",
    );
    let pages = [
        "/admin/publish",
        "/admin/releases/1?against=drafts",
        "/admin/releases/1/restore",
    ];
    for path in pages {
        for (who, sees) in [
            (holding(&["content.view"]), true),
            (holding(&["station_facts.view"]), false),
            (holding(&[]), false),
        ] {
            let page = get(app, path, &who).await;
            assert_eq!(page.status, 200, "{path}");
            assert_eq!(page.has("Secret official title"), sees, "{path}");
            assert_eq!(page.has(left_out), !sees, "{path}");
            assert!(!page.has(same), "{path}");
        }
    }
    // What blocks publishing quotes the text.
    let problem = "Remove the word “official”";
    let who = holding(&["station_facts.view"]);
    let blocked = get(app, "/admin/publish", &who).await;
    assert!(blocked.has("Cannot be published yet, problems: 2") && !blocked.has(problem));
    assert!(get(app, "/admin/publish", &site.owner).await.has(problem));
    let restore = get(app, "/admin/releases/1/restore", &who).await;
    assert!(restore.has("also those that your account may not change"));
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

/// The picture of the token comes from `auth`, over the initials; a name that is not one of `auth` is not used.
#[tokio::test]
async fn the_header_shows_the_picture_from_auth() {
    let Some(site) = site("admin_picture").await else {
        return;
    };
    let token = |pic: &str| {
        let mut claims = claims("tester-a", common::auth::permissions("owner"));
        claims["name"] = "Tester A".into();
        claims["pic"] = pic.into();
        cookie(&signed(common::auth::KID, &claims))
    };
    let file = "AAAAAAAAAAAAAAAAAAAAAA.jpg";
    let page = get(&site.app, "/admin/content", &token(file)).await;
    assert!(
        page.has(&format!(r#"<img src="{ISSUER}/avatars/{file}" alt=""#)),
        "{}",
        page.body
    );
    assert!(page.has(r#"<span aria-hidden="true" class="avatar">TA<img"#));
    let policy = page.header(axum::http::header::CONTENT_SECURITY_POLICY);
    assert!(
        policy.contains(&format!("img-src 'self' {ISSUER};")),
        "{policy}"
    );
    for wrong in ["../x.jpg", "AAAAAAAAAAAAAAAAAAAAAA.png\"/><script>", ""] {
        let page = get(&site.app, "/admin/content", &token(wrong)).await;
        assert!(
            page.has(r#"class="avatar">TA<!></span>"#) && !page.has("/avatars/"),
            "{wrong}"
        );
    }
    site.db.drop().await;
}

#[tokio::test]
async fn an_account_sees_only_what_it_may() {
    let Some(site) = site("admin_rights").await else {
        return;
    };
    let app = &site.app;
    let sign_out = format!(r#"action="{ISSUER}/v1/session/sign-out""#);
    let pages = [
        ("/admin/content", "content.view"),
        ("/admin/content/hero", "content.view"),
        (HERO, "content.view"),
        ("/admin/station-facts", "station_facts.view"),
        ("/admin/station-facts/BHI", "station_facts.view"),
        (STATION, "station_facts.view"),
        ("/admin/publish", "releases.view"),
        ("/admin/releases", "releases.view"),
        ("/admin/releases/1", "releases.view"),
        ("/admin/releases/1/restore", "releases.view"),
        ("/admin/revisions", "revisions.view"),
        ("/admin/revisions/hero/1", "revisions.view"),
    ];

    let operator = session("op", "operator");
    for (path, permission) in pages.into_iter().chain([("/admin", "content.view")]) {
        let page = get(app, path, &operator).await;
        assert_eq!(page.status, 403, "{path}");
        assert!(page.has("Your account may not open this page"), "{path}");
        assert!(page.has(&format!("the permission {permission}.")), "{path}");
        assert!(page.has(&sign_out) && page.has("op</b>"), "{path}");
        assert!(
            !page.has("station at work") && !page.has("rail-item"),
            "{path}"
        );
    }
    // Reads everything, and has no button to change it.
    let viewer = session("vi", "viewer");
    for (path, _) in pages {
        assert_eq!(get(app, path, &viewer).await.status, 200, "{path}");
    }
    let page = get(app, "/admin/content/hero", &viewer).await;
    assert!(page.has("may only read this document") && !page.has(HERO));
    let page = get(app, "/admin/content/hero", &site.editor).await;
    assert!(!page.has("may only read this document") && page.has(HERO));
    let page = get(app, HERO, &viewer).await;
    assert!(page.has("may only read this document") && !page.has("Save draft"));
    let page = get(app, HERO, &site.editor).await;
    assert!(!page.has("may only read this document") && page.has("Save draft"));
    let page = get(app, "/admin/releases/1/restore", &viewer).await;
    assert!(page.has("Your account may not restore a release.") && !page.has("name=\"latest\""));

    // One module of the two.
    let facts = claims("fa", &["station_facts.view"]);
    let facts = cookie(&signed("test", &facts));
    let list = get(app, "/admin/station-facts", &facts).await;
    assert!(list.has("/admin/station-facts/BHI") && !list.has("/admin/publish"));
    assert!(!list.has("/admin/releases") && !list.has("/admin/content"));
    assert_eq!(get(app, HERO, &facts).await.status, 403);
    let page = get(app, "/admin/station-facts/BHI", &facts).await;
    assert!(page.status == 200 && !page.has("/admin/revisions"));

    // A revision is a text of its document.
    let both = claims("fr", &["station_facts.view", "revisions.view"]);
    let both = cookie(&signed("test", &both));
    let list = get(app, "/admin/revisions?document=hero", &both).await;
    assert!(list.has("/admin/revisions/station.BHI/1") && !list.has("/admin/revisions/hero/1"));
    assert_eq!(
        get(app, "/admin/revisions/station.BHI/1", &both)
            .await
            .status,
        200
    );
    let refused = get(app, "/admin/revisions/hero/1", &both).await;
    assert!(refused.status == 403 && refused.has("the permission content.view."));
    let none = cookie(&signed("test", &claims("no", &["revisions.view"])));
    assert_eq!(get(app, "/admin/revisions", &none).await.status, 403);
    site.db.drop().await;
}

#[tokio::test]
async fn the_text_comes_back_when_postgres_or_auth_is_away() {
    let pool = || PgPool::connect_lazy("postgres://cms@127.0.0.1:1/cms").unwrap();
    let auth = FakeAuth::start().await;
    let app = cms::router(pool(), auth.config(&[]));
    let who = session("tester-b", "editor");
    let page = post(&app, HERO, &who, &hero(1, "Typed")).await;
    assert_eq!(page.status, 503);
    assert!(page.has(r#"value="Typed""#) && page.has("The database does not answer"));
    assert_eq!(get(&app, "/admin/content", &who).await.status, 503);

    let away = [("CMS_AUTH_JWKS_URL", "http://127.0.0.1:1/keys")];
    let app = cms::router(pool(), auth.config(&away));
    let page = post(&app, HERO, &who, &hero(1, "Typed")).await;
    assert_eq!(page.status, 503);
    assert!(page.has(r#"value="Typed""#) && page.has("The sign-in service does not answer"));
    let page = get(&app, "/admin/content", &who).await;
    assert_eq!(page.status, 503);
    assert!(page.has("The sign-in service does not answer"));
}

#[tokio::test]
async fn the_start_is_the_first_page_that_the_account_may_see() {
    let Some(site) = site("admin_start").await else {
        return;
    };
    let first = async |path: &str, permissions: &[&str]| {
        let who = cookie(&signed("test", &claims("a", permissions)));
        let answer = get(&site.app, path, &who).await;
        (answer.status, answer.header(header::LOCATION).to_owned())
    };
    let revisions = &["revisions.view", "releases.view"][..];
    for (path, permissions, to) in [
        (
            "/admin",
            &["content.view", "releases.view"][..],
            "/admin/content",
        ),
        ("/admin", &["station_facts.view"], "/admin/station-facts"),
        ("/admin", revisions, "/admin/releases"),
        // What the other apps hand over goes along.
        (
            "/admin?theme=dark&lang=en",
            revisions,
            "/admin/releases?theme=dark&lang=en",
        ),
        ("/?theme=dark", &[], "/admin?theme=dark"),
    ] {
        let answer = first(path, permissions).await;
        assert_eq!(answer, (303, to.to_owned()), "{path}");
    }
    assert_eq!(first("/admin", &["sim.control"]).await.0, 403);

    // The addresses from before.
    for (path, to) in [
        (
            "/admin/documents/hero?lang=en",
            "/admin/content/hero/edit?lang=en",
        ),
        ("/admin/documents/station.BHI", STATION),
    ] {
        assert_eq!(first(path, &[]).await, (307, to.to_owned()), "{path}");
    }
    assert_eq!(first("/admin/documents/nope", &[]).await.0, 404);
    site.db.drop().await;
}

#[tokio::test]
async fn revisions_and_releases_say_what_happened() {
    let Some(site) = site("admin_lists_show").await else {
        return;
    };
    let app = &site.app;
    for rev in 1..=26 {
        let saved = post(app, HERO, &site.editor, &hero(rev, &format!("Title {rev}"))).await;
        assert_eq!(saved.status, 303);
    }
    let list = async |query: &str| {
        let path = format!("/admin/revisions{query}");
        get(app, &path, &site.owner).await
    };
    let first = list("").await;
    assert!(first.has("Page 1 of 2 \u{b7} 37 rows"));
    assert!(first.has("/admin/revisions/hero/27") && !first.has("/admin/revisions/hero/2\""));
    assert!(first.has(r#"aria-sort="descending""#));
    let last = list("?page=9").await;
    assert!(last.has("Page 2 of 2") && last.has("/admin/revisions/hero/2\""));
    let own = list("?author=tester-b&document=hero&size=50").await;
    assert!(own.has("Page 1 of 1 \u{b7} 26 rows") && !own.has("command line"));
    assert!(
        list("?document=story")
            .await
            .has("/admin/revisions/story/1")
    );
    let none = list("?author=nobody").await;
    assert!(none.has("No row matches this filter.") && none.has("Reset"));
    assert!(
        list("?to=2020-01-01")
            .await
            .has("No row matches this filter.")
    );

    let third = list("/hero/3").await;
    assert!(third.has("Title 1") && third.has("Title 2") && !third.has("Title 3"));
    assert!(list("/hero/1").await.has("This is the first revision"));
    // A key that was renamed since.
    let old = "UPDATE cms.revisions SET body = '{\"hero.gone\":{\"id\":\"a\",\"en\":\"b\"}}' WHERE rev = 5";
    sqlx::query(old).execute(&site.pool).await.unwrap();
    for rev in [5, 6] {
        let page = list(&format!("/hero/{rev}")).await;
        assert!(page.status == 200 && page.has("has an older structure"));
    }
    let shown = get(app, "/admin/content/hero", &site.owner).await;
    assert!(shown.has("Title 26") && shown.has("Changed since release 1"));
    assert_eq!(shown.body.matches("/admin/revisions/hero/").count(), 5);

    // Without a key a release is only stored; what was pushed says so.
    let releases = get(app, "/admin/releases", &site.owner).await;
    assert!(releases.has("Stored only") && releases.has("has no GitHub key"));
    store::record_push(&site.pool, 1, Some("0123456789abcdef"))
        .await
        .unwrap();
    assert!(
        get(app, "/admin/releases", &site.owner)
            .await
            .has("Arrived")
    );
    let release = get(app, "/admin/releases/1", &site.owner).await;
    assert!(release.has("https://github.com/mrt3d-sim/web/commit/0123456789abcdef"));
    let key = [("CMS_GITHUB_KEY", "unused")];
    let with_key = cms::router(site.pool.clone(), site.auth.config(&key));
    let list = get(&with_key, "/admin/releases", &site.owner).await;
    assert!(list.has("Arrived") && !list.has("Not there yet"));
    sqlx::query("DELETE FROM cms.pushes")
        .execute(&site.pool)
        .await
        .unwrap();
    let list = get(&with_key, "/admin/releases?published=1", &site.owner).await;
    assert!(list.has("Not there yet") && list.has("in the background"));
    site.db.drop().await;
}

#[tokio::test]
async fn a_draft_cannot_put_a_dangerous_link_in_a_page() {
    let Some(site) = site("admin_link").await else {
        return;
    };
    let form = fields(&[
        ("rev", "1"),
        ("sources[0].key", "a"),
        ("sources[0].label.id", "A"),
        ("sources[0].label.en", "A"),
        ("sources[0].url", "javascript:alert(1)"),
        ("sources[0].accessed", "soon"),
    ]);
    let saved = post(&site.app, STATION, &site.editor, &form).await;
    assert_eq!(saved.status, 303);
    let page = get(&site.app, "/admin/station-facts/BHI", &site.editor).await;
    assert!(page.has("javascript:alert(1)") && !page.has("href=\"javascript:"));
    site.db.drop().await;
}

/// The fields of one link, with its box ticked or not.
fn link(at: &str, key: &str, app: &str, href: &str, visible: bool) -> Vec<(String, String)> {
    let parts = [
        ("key", key),
        ("label.id", key),
        ("label.en", key),
        ("app", app),
        ("href", href),
        ("visible", "no"),
        ("visible", "yes"),
    ];
    let count = if visible { 7 } else { 6 };
    let parts = parts[..count].iter();
    parts
        .map(|(part, value)| (format!("{at}.{part}"), (*value).to_owned()))
        .collect()
}

#[tokio::test]
async fn the_navbar_the_story_and_the_footer_are_edited_in_their_forms() {
    let Some(site) = site("admin_links").await else {
        return;
    };
    let app = &site.app;
    let navbar = "/admin/content/navbar/edit";
    let mut form = fields(&[("rev", "1")]);
    form.extend(link("links[0]", "cms", "cms", "", true));
    form.extend(link("links[1]", "evil", "", "//example.org", false));

    // A button changes the form alone; the save writes it.
    let mut add = form.clone();
    add.push(("change".into(), "up links[1]".into()));
    let page = post(app, navbar, &site.editor, &add).await;
    assert_eq!(page.status, 200);
    assert!(page.has(r#"name="links[0].key" value="evil""#));
    add.pop();
    add.push(("change".into(), "add links".into()));
    let page = post(app, navbar, &site.editor, &add).await;
    assert!(page.has(r#"name="links[2].key""#) && !page.has(r#"name="links[3].key""#));

    let saved = post(app, navbar, &site.editor, &form).await;
    assert_eq!(saved.status, 303);
    let page = get(app, navbar, &site.editor).await;
    assert!(page.has("Use an https address, or an address on this site"));
    assert!(page.has(r#"id="links[0].visible" name="links[0].visible" value="yes" checked"#));
    assert!(page.has(r#"id="links[1].visible" name="links[1].visible" value="yes">"#));
    let page = get(app, "/admin/content/navbar", &site.editor).await;
    assert!(page.has("//example.org") && !page.has(r#"href="//example.org""#));
    let page = get(app, "/admin/revisions/navbar/2", &site.editor).await;
    assert!(page.has("Link evil — Shown on the page") && page.has("Order of links"));

    // Half a list is not a form.
    let broken: Vec<_> = form
        .iter()
        .filter(|(name, _)| name != "links[1].href")
        .cloned()
        .collect();
    assert_eq!(post(app, navbar, &site.editor, &broken).await.status, 400);

    let story = "/admin/content/story_order/edit";
    let mut order = fields(&[
        ("rev", "1"),
        ("chapters[0].key", "view"),
        ("chapters[1].key", "clock"),
        ("chapters[2].key", "incident"),
        ("chapters[3].key", "dashboard"),
        ("change", "down chapters[0]"),
    ]);
    let page = post(app, story, &site.editor, &order).await;
    let place = |name: &str| page.body.find(&format!(r#"value="{name}""#)).unwrap();
    assert!(place("clock") < place("view") && place("view") < place("incident"));
    assert!(!page.has("remove chapters"));
    order.pop();
    order[1].1 = "clock".into();
    let saved = post(app, story, &site.editor, &order).await;
    assert_eq!(saved.status, 303);
    let page = get(app, "/admin/publish", &site.owner).await;
    assert!(page.has("Every story card must be there exactly once."));

    let footer = "/admin/content/footer/edit";
    let mut form = fields(&[
        ("rev", "1"),
        ("footer.note.id", "Catatan"),
        ("footer.note.en", "Note"),
        ("groups[0].key", "a"),
        ("groups[0].title.id", "Judul"),
        ("groups[0].title.en", "Title"),
        ("groups[0].visible", "no"),
        ("footer.github_org", "https://github.com/mrt3d-sim"),
        ("footer.github", ""),
        ("footer.linkedin", "https://example.org/in/someone"),
        ("footer.threads", ""),
        ("footer.instagram", ""),
    ]);
    form.extend(link("groups[0].links[0]", "site", "", "/#facts", true));
    let saved = post(app, footer, &site.editor, &form).await;
    assert_eq!(saved.status, 303);
    let page = get(app, "/admin/content/footer", &site.editor).await;
    assert!(page.has("Catatan") && page.has("/#facts") && page.has("Title"));
    assert!(
        page.has(r#"href="https://github.com/mrt3d-sim""#) && page.has("GitHub of the project")
    );
    let page = get(app, footer, &site.editor).await;
    assert!(page.has("Use the https address of a page on linkedin.com"));
    assert!(page.has(r#"name="footer.linkedin" value="https://example.org/in/someone""#));
    // A form without the profiles did not arrive whole.
    let broken: Vec<_> = form
        .iter()
        .filter(|(name, _)| name != "footer.instagram")
        .cloned()
        .collect();
    assert_eq!(post(app, footer, &site.editor, &broken).await.status, 400);
    site.db.drop().await;
}

/// The form of a page of its own with the texts of `web`, and these in the place of some.
fn page_form(document: &str, rev: i32, changes: &[(&str, &str)]) -> Vec<(String, String)> {
    let content::Body::Page(page) = content::Body::empty(document) else {
        panic!("{document} is no page")
    };
    let mut form = vec![("rev".to_owned(), rev.to_string())];
    for (path, text) in page.texts(document) {
        let text = match text {
            PageText::Plain(text, _) => text.clone(),
            PageText::Rich(text) => text.markdown(),
        };
        form.push((format!("{path}.id"), text.id));
        form.push((format!("{path}.en"), text.en));
    }
    for (name, value) in changes {
        let field = form.iter_mut().find(|(field, _)| field == name).unwrap();
        field.1 = (*value).to_owned();
    }
    form
}

/// CMS-17, without scripts: the form carries Markdown, and every other page shows the text itself.
#[tokio::test]
async fn a_page_is_written_as_markdown_and_shown_as_text() {
    let Some(site) = site("admin_page").await else {
        return;
    };
    let (app, editor) = (&site.app, &site.editor);
    let (path, edit) = (
        "/admin/content/page.about",
        "/admin/content/page.about/edit",
    );
    let page = get(app, path, editor).await;
    assert!(page.has("Never saved") && page.has("Complete") && !page.has("Changed since"));
    let page = get(app, edit, editor).await;
    assert!(page.has(r#"name="sections.changes.body.en""#) && page.has("- **24 Dec 2026**"));

    // What a browser sends for the form as it is changes nothing.
    let same = page_form("page.about", 0, &[]);
    assert_eq!(post(app, edit, editor, &same).await.status, 303);
    let page = get(app, "/admin/publish", &site.owner).await;
    assert!(page.has("There is nothing to publish"));

    let id = "# Judul\r\n\r\n1. **satu**\r\n2. [dua](https://example.org/dua)\r\n\r\n> [tiga](/masukan/)";
    let form = page_form("page.about", 1, &[("intro.id", id)]);
    let saved = post(app, edit, editor, &form).await;
    assert_eq!(saved.header(header::LOCATION), format!("{edit}?saved=2"));
    for path in [path, "/admin/revisions/page.about/2", "/admin/publish"] {
        let page = get(app, path, &site.owner).await;
        for part in [
            "<strong>satu</strong>",
            r#"<a href="https://example.org/dua">dua<"#,
            "https://example.org/dua<",
            "/masukan/",
        ] {
            assert!(page.has(part), "{path} {part}: {}", page.body);
        }
        // This service has no such page.
        assert!(!page.has(r#"href="/masukan/""#), "{path}");
    }
    let page = get(app, "/admin/revisions/page.about/2", &site.owner).await;
    assert!(page.has("Introduction") && page.has("Changed<"));

    // The first change of a page is one of the texts of `web`.
    let other = "/admin/content/page.accessibility/edit";
    let form = page_form("page.accessibility", 0, &[("title.en", "Another title")]);
    assert_eq!(post(app, other, editor, &form).await.status, 303);
    let first = get(app, "/admin/revisions/page.accessibility/1", editor).await;
    assert!(first.has("Texts of the site today") && first.has("Another title"));
    assert!(!first.has("everything in it is new"), "{}", first.body);

    // A draft can have anything; it becomes neither HTML nor a link.
    let id = "<img src=x onerror=alert(1)> [a](javascript:alert(2)) Tidak **resmi**";
    let form = page_form("page.about", 2, &[("intro.id", id)]);
    assert_eq!(post(app, edit, editor, &form).await.status, 303);
    for path in [path, edit, "/admin/revisions/page.about/3"] {
        let page = get(app, path, editor).await;
        for part in ["<img src=x", r#"href="javascript"#] {
            assert!(!page.has(part), "{path} {part}: {}", page.body);
        }
    }
    let page = get(app, edit, editor).await;
    for advice in [
        "Mend the address of the link \u{201c}javascript:alert(2)\u{201d}",
        "Remove HTML tags",
        "Remove the word \u{201c}resmi\u{201d}",
    ] {
        assert!(page.has(advice), "{advice}");
    }
    assert!(page.has("&lt;img src=x onerror=alert(1)> [a](javascript:alert\\(2\\))"));
    let page = get(app, "/admin/publish", &site.owner).await;
    assert!(page.has(r##"href="/admin/content/page.about/edit#intro.id""##));
    site.db.drop().await;
}

#[tokio::test]
async fn content_of_version_1_is_shown_compared_and_restored() {
    let Some(db) = TestDb::create("admin_old").await else {
        return;
    };
    let pool = db.pool().await;
    fill_as_version_1(&pool, OLD_SEED).await;
    cms::migrate(&pool).await.unwrap();
    let auth = FakeAuth::start().await;
    let app = &cms::router(pool.clone(), auth.config(&[]));
    let owner = &session("tester-a", "owner");

    // Nothing differs, but `web` needs a release that it can read.
    let page = get(app, "/admin/publish", owner).await;
    assert!(page.has("which the landing page no longer reads"));
    assert!(page.has("Publish release 2") && !page.has("There is nothing to publish"));
    assert!(page.has("There are no differences."));
    let sha256 = page.hidden("sha256").to_owned();
    assert!(!get(app, "/admin/content", owner).await.has("Changed since"));

    // The old revisions say what they saved, also what is in another document now.
    let page = get(app, "/admin/revisions/links/1", owner).await;
    assert!(page.status == 200 && !page.has("has an older structure"));
    assert!(page.has("Card viewer — Description") && page.has("The station, trains"));
    let page = get(app, "/admin/revisions/links/2", owner).await;
    assert!(page.has("hint on the card of a local app") && !page.has("Card viewer"));
    let page = get(app, "/admin/revisions/station.BHI/1", owner).await;
    assert!(page.status == 200 && page.has("This is the first revision"));
    for path in [
        "/admin/releases/1",
        "/admin/releases/1?against=drafts",
        "/admin/releases/1/restore",
    ] {
        assert_eq!(get(app, path, owner).await.status, 200, "{path}");
    }

    let form = fields(&[("latest", "1"), ("sha256", &sha256), ("confirmed", "yes")]);
    let published = post(app, "/admin/publish", owner, &form).await;
    assert_eq!(
        published.header(header::LOCATION),
        "/admin/releases?published=2"
    );
    let page = get(app, "/admin/publish", owner).await;
    assert!(page.has("There is nothing to publish"));
    let page = get(app, "/admin/releases/2", owner).await;
    assert!(page.has("There are no differences."));
    let restore = fields(&[("latest", "2")]);
    let restored = post(app, "/admin/releases/1/restore", owner, &restore).await;
    assert_eq!(
        restored.header(header::LOCATION),
        "/admin/releases?restored=3"
    );
    let releases = common::releases(&pool).await;
    assert_eq!(releases[0].sha256, releases[1].sha256);
    db.drop().await;
}
