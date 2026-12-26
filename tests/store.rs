//! Drafts, revisions and releases on a real PostgreSQL.

#![allow(clippy::disallowed_methods)] // The tests import as the command line does.

mod common;

use std::{sync::Arc, time::Duration};

use cms::{
    auth::Publisher,
    content::{Body, DOCUMENTS, Texts},
    store::{self, Error, ReleaseSort, RevisionFilter, RevisionSort, Slice},
};
use common::{
    OLD_SEED, SEED, TestDb, auth::FakeAuth, fill_as_version_1, migrate_to, releases, revisions,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::time::{Instant, sleep, timeout};

/// Everything outside schema `cms`.
async fn foreign_objects(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT o.name FROM (
             SELECT relnamespace AS schema, relname AS name FROM pg_class
             UNION ALL SELECT pronamespace, proname FROM pg_proc
             UNION ALL SELECT typnamespace, typname FROM pg_type
         ) o JOIN pg_namespace n ON n.oid = o.schema
         WHERE n.nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast', 'cms') ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

/// On a shared server each service has a role that owns its schema and cannot make another one.
#[tokio::test]
async fn migrations_run_as_a_role_that_may_not_create_a_schema() {
    let Some(db) = TestDb::create("migrate_role").await else {
        return;
    };
    let admin = db.pool().await;
    for sql in [
        "DROP ROLE IF EXISTS cms_test_migrate",
        "CREATE ROLE cms_test_migrate",
        "CREATE SCHEMA cms AUTHORIZATION cms_test_migrate",
    ] {
        sqlx::raw_sql(sql).execute(&admin).await.unwrap();
    }
    let options = db.options.clone().options([("role", "cms_test_migrate")]);
    let pool = PgPool::connect_with(options).await.unwrap();
    let refused = sqlx::raw_sql("CREATE SCHEMA IF NOT EXISTS cms").execute(&pool);
    assert!(refused.await.is_err());

    // An empty schema, and a second start.
    for _ in 0..2 {
        cms::migrate(&pool).await.unwrap();
    }
    let owner =
        "SELECT pg_get_userbyid(relowner) FROM pg_class WHERE oid = 'cms.releases'::regclass";
    let owner: String = sqlx::query_scalar(owner).fetch_one(&admin).await.unwrap();
    assert_eq!(owner, "cms_test_migrate");
    // The same history as with a role that made the schema.
    let sum = "SELECT checksum FROM cms._sqlx_migrations WHERE version = 1";
    let sum: Vec<u8> = sqlx::query_scalar(sum).fetch_one(&pool).await.unwrap();
    assert_eq!(sum, *sqlx::migrate!().iter().next().unwrap().checksum);

    // Such a role may also set the trigger of the releases aside.
    let command_line = Publisher::of_the_command_line();
    store::import(&pool, SEED, &command_line).await.unwrap();
    store::publish(&pool, None, &command_line).await.unwrap();
    let seen = store::history(&pool).await.unwrap();
    let again = store::start_again(&pool, &seen, &command_line);
    again.await.unwrap();
    assert_eq!(store::latest_id(&pool).await.unwrap(), 1);

    pool.close().await;
    sqlx::raw_sql("DROP OWNED BY cms_test_migrate; DROP ROLE cms_test_migrate")
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    db.drop().await;
}

#[tokio::test]
async fn migrations_continue_from_m1_and_leave_other_schemas_alone() {
    let Some(db) = TestDb::create("migrations").await else {
        return;
    };
    let pool = db.pool().await;
    // The Go api keeps its tables, and its migration tool's table, in `public`.
    // A table there with a name of ours must stay out of reach too.
    for sql in [
        "CREATE TABLE stations (id text PRIMARY KEY)",
        "INSERT INTO stations VALUES ('BHI')",
        "CREATE TABLE _sqlx_migrations (id text PRIMARY KEY)",
        "CREATE TABLE drafts (id text PRIMARY KEY)",
        "CREATE TABLE releases (id text PRIMARY KEY)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let before = foreign_objects(&pool).await;

    migrate_to(&pool, 1).await;
    // The accounts from before `auth` go (decision 249).
    migrate_to(&pool, 5).await;
    let account = "INSERT INTO cms.users (login, role, hash) VALUES ('tester-a', 'owner', 'x')";
    sqlx::query(account).execute(&pool).await.unwrap();

    for _ in 0..2 {
        cms::migrate(&pool).await.unwrap();
        let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM cms._sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(applied, 9);
    }
    store::import(&pool, SEED, &Publisher::of_the_command_line())
        .await
        .unwrap();

    assert_eq!(foreign_objects(&pool).await, before);
    let left: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT to_regclass('cms.sessions')::text, to_regclass('cms.users')::text")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(left, (None, None));
    let rows: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM stations), (SELECT count(*) FROM drafts), (SELECT count(*) FROM releases)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, (1, 0, 0));
    db.drop().await;
}

/// A database with today's landing page as release 1.
async fn imported(test: &str) -> Option<(TestDb, PgPool)> {
    let db = TestDb::create(test).await?;
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    assert_eq!(
        store::import(&pool, SEED, &Publisher::of_the_command_line())
            .await
            .unwrap(),
        1
    );
    Some((db, pool))
}

/// The draft of `facts` with another title.
async fn facts_with_title(pool: &PgPool, title: &str) -> (i32, String) {
    let draft = store::load_drafts(pool)
        .await
        .unwrap()
        .into_iter()
        .find(|draft| draft.document == "facts")
        .unwrap();
    let Body::Texts(Texts(mut texts)) = draft.body else {
        panic!("facts has texts");
    };
    texts.get_mut("facts.title").unwrap().id = title.into();
    (draft.rev, serde_json::to_string(&Texts(texts)).unwrap())
}

#[tokio::test]
async fn a_save_needs_the_current_revision_and_is_kept() {
    let Some(db) = TestDb::create("save").await else {
        return;
    };
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();

    let drafts = store::load_drafts(&pool).await.unwrap();
    let names: Vec<_> = drafts.iter().map(|draft| draft.document).collect();
    assert_eq!(names, DOCUMENTS);
    assert!(drafts.iter().all(|draft| draft.rev == 0));

    let auth = FakeAuth::start().await;
    let (a, b) = (
        &auth.editor("a", "hero").await,
        &auth.editor("b", "hero").await,
    );
    let save = async |rev, json: &str, editor| store::save_draft(&pool, rev, json, editor).await;
    // Incomplete on purpose, and with a character that jsonb would refuse.
    let first = r#"{"hero.title":{"id":"Judul\u0000"}}"#;
    let second = r#"{"hero.title":{"id":"Judul baru"}}"#;
    assert!(matches!(
        save(1, first, a).await,
        Err(Error::Conflict { current: 0 })
    ));
    assert_eq!(save(0, first, a).await.unwrap(), 1);
    assert_eq!(save(1, second, b).await.unwrap(), 2);
    for old in [0, 1, 3] {
        assert!(matches!(
            save(old, first, a).await,
            Err(Error::Conflict { current: 2 })
        ));
    }
    assert!(matches!(
        save(2, r#"{"hero.nope":{}}"#, a).await,
        Err(Error::Invalid(_))
    ));

    let drafts = store::load_drafts(&pool).await.unwrap();
    let draft = drafts.iter().find(|d| d.document == "hero").unwrap();
    assert_eq!(draft.rev, 2);
    assert_eq!(draft.body, Body::parse("hero", second).unwrap());
    let history: Vec<_> = revisions(&pool, "hero")
        .await
        .into_iter()
        .map(|revision| (revision.rev, revision.author))
        .collect();
    assert_eq!(history, [(2, "b".to_owned()), (1, "a".to_owned())]);

    // Incomplete drafts are not published, and a failed publish leaves nothing.
    assert!(matches!(
        store::publish(&pool, None, &auth.publisher("c").await).await,
        Err(Error::Invalid(_))
    ));
    assert!(releases(&pool).await.is_empty());
    // A draft is enough to refuse an import.
    assert!(matches!(
        store::import(&pool, SEED, &Publisher::of_the_command_line()).await,
        Err(Error::NotEmpty)
    ));
    db.drop().await;
}

#[tokio::test]
async fn the_import_is_release_1_and_publishing_it_again_changes_nothing() {
    let Some((db, pool)) = imported("publish").await else {
        return;
    };
    assert!(matches!(
        store::import(&pool, SEED, &Publisher::of_the_command_line()).await,
        Err(Error::NotEmpty)
    ));
    let publisher = FakeAuth::start().await.publisher("tester-a").await;
    assert_eq!(store::publish(&pool, None, &publisher).await.unwrap(), 2);

    let all = releases(&pool).await;
    assert_eq!((all[0].id, all[1].id), (2, 1));
    assert_eq!(all[0].sha256, all[1].sha256);
    assert_eq!(all[1].author, "command line");
    assert_eq!(all[0].author, "tester-a");
    let latest = store::latest_release(&pool).await.unwrap().unwrap();
    assert_eq!((latest.id, latest.bundle.as_slice()), (2, SEED));
    db.drop().await;
}

#[tokio::test]
async fn a_restore_is_a_new_release_and_resets_the_drafts() {
    let Some((db, pool)) = imported("restore").await else {
        return;
    };
    let before = store::load_drafts(&pool).await.unwrap();
    let auth = FakeAuth::start().await;
    let (a, b) = (auth.publisher("a").await, auth.restorer("b").await);
    let (rev, json) = facts_with_title(&pool, "Judul lain").await;
    let editor = auth.editor("a", "facts").await;
    store::save_draft(&pool, rev, &json, &editor).await.unwrap();
    assert_eq!(store::publish(&pool, None, &a).await.unwrap(), 2);

    assert!(matches!(
        store::restore(&pool, 9, None, &b).await,
        Err(Error::NoRelease(9))
    ));
    assert_eq!(store::restore(&pool, 1, None, &b).await.unwrap(), 3);

    let all = releases(&pool).await;
    assert_eq!(all[0].sha256, all[2].sha256);
    assert_ne!(all[0].sha256, all[1].sha256);
    for (old, new) in before.iter().zip(store::load_drafts(&pool).await.unwrap()) {
        assert_eq!(old.body, new.body);
        let saves = revisions(&pool, new.document).await;
        assert_eq!(saves.len() as i32, new.rev);
        if new.document.starts_with("page.") {
            assert_eq!(new.rev, 0);
            continue;
        }
        // Also a document without a change gets a revision, so an open editor notices the reset.
        assert!(new.rev > old.rev);
        assert_eq!((saves[0].rev, saves[0].author.as_str()), (new.rev, "b"));
    }
    db.drop().await;
}

/// So it follows the texts of `web`, also when those change.
#[tokio::test]
async fn a_page_has_a_draft_and_a_place_in_the_bundle_only_after_a_change() {
    let Some((db, pool)) = imported("page").await else {
        return;
    };
    let auth = FakeAuth::start().await;
    let revs = async || {
        let drafts = store::load_drafts(&pool).await.unwrap();
        let pages = drafts.iter().filter(|d| d.document.starts_with("page."));
        pages.map(|draft| draft.rev).collect::<Vec<_>>()
    };
    assert_eq!(revs().await, [0, 0]);

    // Saved as it is, or changed and changed back, it goes on following the texts of `web`.
    let stored = async || -> String {
        let of_page = "SELECT body::text FROM cms.drafts WHERE document = 'page.about'";
        sqlx::query_scalar(of_page).fetch_one(&pool).await.unwrap()
    };
    let editor = auth.editor("a", "page.about").await;
    let same = serde_json::to_value(Body::empty("page.about")).unwrap();
    let mut page = same.clone();
    page["title"]["en"] = "Another title".into();
    for (rev, page) in [&same, &page, &same].into_iter().enumerate() {
        let saved = store::save_draft(&pool, rev as i32, &page.to_string(), &editor).await;
        assert_eq!(saved.unwrap(), rev as i32 + 1);
        assert_eq!(stored().await == "{}", page == &same);
        let drafts = store::load_drafts(&pool).await.unwrap();
        let draft = drafts.iter().find(|d| d.document == "page.about").unwrap();
        assert_eq!(serde_json::to_value(&draft.body).unwrap(), *page);
    }
    assert_eq!(store::draft_bundle(&pool).await.unwrap(), SEED);

    let saved = store::save_draft(&pool, 3, &page.to_string(), &editor).await;
    assert_eq!(saved.unwrap(), 4);
    let publisher = auth.publisher("a").await;
    assert_eq!(store::publish(&pool, None, &publisher).await.unwrap(), 2);
    let release = store::latest_release(&pool).await.unwrap().unwrap();
    let bundle: Value = serde_json::from_slice(&release.bundle).unwrap();
    assert_eq!(bundle["pages"].as_object().unwrap().len(), 1);
    assert_eq!(bundle["pages"]["about"]["title"]["en"], "Another title");

    // The first release has no page: its texts were those of `web`.
    let restorer = auth.restorer("b").await;
    assert_eq!(store::restore(&pool, 1, None, &restorer).await.unwrap(), 3);
    assert_eq!(revs().await, [5, 0]);
    assert_eq!(stored().await, "{}");
    assert_eq!(store::draft_bundle(&pool).await.unwrap(), SEED);
    db.drop().await;
}

#[tokio::test]
async fn a_release_cannot_be_changed_in_the_database() {
    let Some((db, pool)) = imported("immutable").await else {
        return;
    };
    for sql in [
        "UPDATE cms.releases SET author = 'x'",
        "UPDATE cms.releases SET bundle = ''",
        "DELETE FROM cms.releases",
        "TRUNCATE cms.releases CASCADE",
    ] {
        let error = sqlx::query(sql).execute(&pool).await.unwrap_err();
        assert!(
            error.to_string().contains("never changes"),
            "{sql}: {error}"
        );
    }
    let release = store::release(&pool, 1).await.unwrap().unwrap();
    assert_eq!(release.bundle, SEED);
    db.drop().await;
}

/// Every row of every table, and whether the trigger of the releases stands.
async fn everything(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT 'draft ' || d::text FROM cms.drafts d
         UNION ALL SELECT 'revision ' || r::text FROM cms.revisions r
         UNION ALL SELECT 'release ' || r::text FROM cms.releases r
         UNION ALL SELECT 'push ' || p::text FROM cms.pushes p
         UNION ALL SELECT 'feedback ' || f::text FROM cms.feedback f
         UNION ALL SELECT 'trigger ' || tgname || ' ' || tgenabled::text FROM pg_trigger
         WHERE tgrelid = 'cms.releases'::regclass AND NOT tgisinternal ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

/// A cms in use: release 2 with another title and a changed page, a push, and a message of a visitor.
async fn used(test: &str) -> Option<(TestDb, PgPool, FakeAuth)> {
    let (db, pool) = imported(test).await?;
    let auth = FakeAuth::start().await;
    let mut page = serde_json::to_value(Body::empty("page.about")).unwrap();
    page["title"]["en"] = "Another title".into();
    let editor = auth.editor("tester-b", "page.about").await;
    let page = store::save_draft(&pool, 0, &page.to_string(), &editor).await;
    assert_eq!(page.unwrap(), 1);
    change_title(&pool, &auth, "Judul lain").await.unwrap();
    let publisher = auth.publisher("tester-a").await;
    assert_eq!(store::publish(&pool, None, &publisher).await.unwrap(), 2);
    store::record_push(&pool, 2, Some("abc")).await.unwrap();
    sqlx::query(
        "INSERT INTO cms.feedback (reference, kind, app, message, public_ok, lang)
         VALUES ('K7QM-3XWD-9FHT', 'idea', 'web', 'Contoh pesan', true, 'id')",
    )
    .execute(&pool)
    .await
    .unwrap();
    Some((db, pool, auth))
}

/// Saves `facts` with another title.
async fn change_title(pool: &PgPool, auth: &FakeAuth, title: &str) -> Result<i32, Error> {
    let (rev, json) = facts_with_title(pool, title).await;
    let editor = auth.editor("tester-b", "facts").await;
    store::save_draft(pool, rev, &json, &editor).await
}

#[tokio::test]
async fn the_history_starts_again_with_the_same_bytes() {
    let Some((db, pool, auth)) = used("again").await else {
        return;
    };
    // The same texts as another version of this service would write them: only the bytes count.
    let sql = r"INSERT INTO cms.releases (id, bundle, author) SELECT 3, bundle || '\x0a', author FROM cms.releases WHERE id = 2";
    sqlx::query(sql).execute(&pool).await.unwrap();
    let before = store::load_drafts(&pool).await.unwrap();
    let old = store::latest_release(&pool).await.unwrap().unwrap();
    let kept = |all: Vec<String>| -> Vec<String> {
        let is_kept = |row: &String| row.starts_with("feedback ") || row.starts_with("trigger ");
        all.into_iter().filter(is_kept).collect()
    };
    let others = kept(everything(&pool).await);
    assert_eq!(others.len(), 2);

    let seen = store::history(&pool).await.unwrap();
    assert!(!seen.is_new);
    assert_eq!((seen.latest.id, &seen.latest.sha256), (3, &old.sha256));
    // The eleven saves of the import, and one of each of the two documents.
    let counts = (seen.releases, seen.pushes, seen.drafts, seen.revisions);
    assert_eq!(counts, (3, 1, 12, 13));
    let command_line = Publisher::of_the_command_line();
    let again = store::start_again(&pool, &seen, &command_line).await;
    again.unwrap();

    let first = store::latest_release(&pool).await.unwrap().unwrap();
    assert!(first.bundle == old.bundle);
    let all = releases(&pool).await;
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].id, &all[0].sha256), (1, &old.sha256));
    assert_eq!(all[0].author, "command line");
    assert!(all[0].pushed_at.is_none());
    for (old, new) in before.iter().zip(store::load_drafts(&pool).await.unwrap()) {
        assert!(old.body == new.body, "{}", old.document);
        assert_eq!(new.rev, 1, "{}", old.document);
        let saves = revisions(&pool, new.document).await;
        assert_eq!((saves.len(), saves[0].rev), (1, 1));
        assert_eq!(saves[0].author, "command line");
    }
    assert_eq!(kept(everything(&pool).await), others);
    let delete = sqlx::query("DELETE FROM cms.releases").execute(&pool).await;
    assert!(delete.unwrap_err().to_string().contains("never changes"));
    // A page that says the same as `web` goes on following it.
    let page = "SELECT body::text FROM cms.drafts WHERE document = 'page.accessibility'";
    let page: String = sqlx::query_scalar(page).fetch_one(&pool).await.unwrap();
    assert_eq!(page, "{}");

    // A second time there is nothing to do, and the numbers go on from here.
    assert!(store::history(&pool).await.unwrap().is_new);
    assert_eq!(change_title(&pool, &auth, "Baru").await.unwrap(), 2);
    let publisher = auth.publisher("tester-a").await;
    assert_eq!(store::publish(&pool, None, &publisher).await.unwrap(), 2);
    assert!(!store::history(&pool).await.unwrap().is_new);
    db.drop().await;
}

#[tokio::test]
async fn a_draft_that_is_not_the_latest_release_stops_a_new_start() {
    let Some((db, pool, auth)) = used("again_draft").await else {
        return;
    };
    let seen = store::history(&pool).await.unwrap();
    let command_line = Publisher::of_the_command_line();
    let stops_at = async |expected: &[&str]| {
        let before = everything(&pool).await;
        for error in [
            store::history(&pool).await.err(),
            store::start_again(&pool, &seen, &command_line).await.err(),
        ] {
            let Some(Error::Unpublished { release, documents }) = error else {
                panic!("not stopped at {expected:?}");
            };
            assert_eq!(
                (release, documents),
                (2, expected.iter().map(|d| d.to_string()).collect())
            );
        }
        assert_eq!(everything(&pool).await, before);
    };
    change_title(&pool, &auth, "Belum terbit").await.unwrap();
    stops_at(&["facts"]).await;
    change_title(&pool, &auth, "Judul lain").await.unwrap();
    assert!(store::history(&pool).await.is_ok(), "changed back");

    // A page that is only in the drafts, one that is only in the release, and a document without its draft.
    let page = |title: &str| {
        let mut page = serde_json::to_value(Body::empty("page.accessibility")).unwrap();
        page["title"]["en"] = title.into();
        page.to_string()
    };
    let editor = auth.editor("tester-b", "page.accessibility").await;
    let saved = store::save_draft(&pool, 0, &page("Only here"), &editor).await;
    saved.unwrap();
    stops_at(&["page.accessibility"]).await;
    for sql in [
        "DELETE FROM cms.revisions WHERE document IN ('hero', 'page.about', 'page.accessibility')",
        "DELETE FROM cms.drafts WHERE document IN ('hero', 'page.about', 'page.accessibility')",
        // Of another version of this service.
        "INSERT INTO cms.drafts VALUES ('page.gone', 1, '{}', 2)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    stops_at(&["hero", "page.about", "page.gone"]).await;
    db.drop().await;
}

/// Until so many wait for a lock on a table.
async fn wait_at(pool: &PgPool, table: &str, waiting: i64) {
    let sql = "SELECT count(*) FROM pg_locks WHERE NOT granted AND relation = $1::text::regclass";
    let start = Instant::now();
    loop {
        let found = sqlx::query_scalar::<_, i64>(sql).bind(table);
        if found.fetch_one(pool).await.unwrap() >= waiting {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "nobody waits");
        sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_new_start_that_comes_too_late_or_stops_half_way_changes_nothing() {
    let Some((db, pool, auth)) = used("again_late").await else {
        return;
    };
    let command_line = Publisher::of_the_command_line();

    // Something is published while the person reads the question.
    let seen = store::history(&pool).await.unwrap();
    let publisher = auth.publisher("tester-a").await;
    store::publish(&pool, None, &publisher).await.unwrap();
    let before = everything(&pool).await;
    let again = store::start_again(&pool, &seen, &command_line).await;
    assert!(matches!(again, Err(Error::Moved)));
    assert_eq!(everything(&pool).await, before);

    // A push is noted at that very moment.
    let seen = store::history(&pool).await.unwrap();
    let mut push = pool.begin().await.unwrap();
    let sql = "INSERT INTO cms.pushes (release_id) VALUES (3)";
    sqlx::query(sql).execute(&mut *push).await.unwrap();
    let note = async {
        wait_at(&pool, "cms.pushes", 1).await;
        push.commit().await.unwrap();
    };
    let (again, ()) = tokio::join!(store::start_again(&pool, &seen, &command_line), note);
    assert!(matches!(again, Err(Error::Moved)));

    // The connection dies when the releases are gone already.
    let before = everything(&pool).await;
    let seen = store::history(&pool).await.unwrap();
    let mut lock = pool.begin().await.unwrap();
    let sql = "LOCK TABLE cms.revisions IN SHARE MODE";
    sqlx::query(sql).execute(&mut *lock).await.unwrap();
    let stop = async {
        wait_at(&pool, "cms.revisions", 1).await;
        // `web` asks at that moment: it neither waits nor gets anything else.
        let latest = timeout(Duration::from_secs(1), store::latest_release(&pool));
        assert!(latest.await.expect("a reader waits").unwrap().unwrap() == seen.latest);
        let sql = "SELECT pg_terminate_backend(pid) FROM pg_locks
                   WHERE NOT granted AND relation = 'cms.revisions'::regclass";
        sqlx::query(sql).execute(&pool).await.unwrap();
    };
    let (again, ()) = tokio::join!(store::start_again(&pool, &seen, &command_line), stop);
    assert!(matches!(again, Err(Error::Database(_))));
    lock.rollback().await.unwrap();
    assert_eq!(everything(&pool).await, before);
    db.drop().await;
}

/// Whoever comes first at the lock of the drafts: the other one hears of it.
#[tokio::test]
async fn a_save_at_the_moment_of_a_new_start_is_not_lost() {
    for (test, save_is_first) in [("again_save", true), ("again_first", false)] {
        let Some((db, pool, auth)) = used(test).await else {
            return;
        };
        let seen = store::history(&pool).await.unwrap();
        let mut lock = pool.begin().await.unwrap();
        let sql = "LOCK TABLE cms.drafts IN EXCLUSIVE MODE";
        sqlx::query(sql).execute(&mut *lock).await.unwrap();
        // PostgreSQL serves them in the order in which they came.
        let save = async {
            wait_at(&pool, "cms.drafts", i64::from(!save_is_first)).await;
            change_title(&pool, &auth, "Pada saat itu").await
        };
        let again = async {
            wait_at(&pool, "cms.drafts", i64::from(save_is_first)).await;
            store::start_again(&pool, &seen, &Publisher::of_the_command_line()).await
        };
        let unlock = async {
            wait_at(&pool, "cms.drafts", 2).await;
            lock.rollback().await.unwrap();
        };
        let (saved, again, ()) = tokio::join!(save, again, unlock);
        let title = "SELECT body->'facts.title'->>'id' FROM cms.drafts WHERE document = 'facts'";
        let title: String = sqlx::query_scalar(title).fetch_one(&pool).await.unwrap();
        if save_is_first {
            assert_eq!(saved.unwrap(), 3);
            assert!(matches!(again, Err(Error::Unpublished { .. })));
            assert_eq!(title, "Pada saat itu");
        } else {
            again.unwrap();
            // The form comes back with the text that was typed.
            assert!(matches!(saved, Err(Error::Conflict { current: 1 })));
            assert_eq!(title, "Judul lain");
        }
        db.drop().await;
    }
}

#[tokio::test]
async fn parallel_saves_publishes_and_restores_do_not_mix() {
    const N: usize = 8;
    let Some((db, pool)) = imported("parallel").await else {
        return;
    };

    let auth = FakeAuth::start().await;
    let who = Arc::new((
        auth.publisher("p").await,
        auth.restorer("r").await,
        auth.editor("s", "facts").await,
    ));

    // All saves start from the same revision: one wins.
    let (rev, _) = facts_with_title(&pool, "").await;
    let mut saves = Vec::new();
    for i in 0..N {
        let (_, json) = facts_with_title(&pool, &format!("Judul {i}")).await;
        let (pool, who) = (pool.clone(), who.clone());
        saves.push(tokio::spawn(async move {
            store::save_draft(&pool, rev, &json, &who.2).await
        }));
    }
    let mut won = 0;
    for save in saves {
        match save.await.unwrap() {
            Ok(rev) => {
                assert_eq!(rev, 2);
                won += 1;
            }
            Err(Error::Conflict { current }) => assert_eq!(current, 2),
            Err(error) => panic!("{error}"),
        }
    }
    assert_eq!(won, 1);

    let mut tasks = Vec::new();
    for i in 0..N {
        let (publisher, restorer, editor) = (pool.clone(), pool.clone(), pool.clone());
        let (p, r, s) = (who.clone(), who.clone(), who.clone());
        tasks.push(tokio::spawn(async move {
            store::publish(&publisher, None, &p.0).await.map(Some)
        }));
        tasks.push(tokio::spawn(async move {
            store::restore(&restorer, 1, None, &r.1).await.map(Some)
        }));
        tasks.push(tokio::spawn(async move {
            let (rev, json) = facts_with_title(&editor, &format!("Judul {i}")).await;
            match store::save_draft(&editor, rev, &json, &s.2).await {
                Ok(_) | Err(Error::Conflict { .. }) => Ok(None),
                Err(error) => Err(error),
            }
        }));
    }
    let mut ids = Vec::new();
    for task in tasks {
        ids.extend(task.await.unwrap().unwrap());
    }
    ids.sort_unstable();
    let expected: Vec<i32> = (2..2 + 2 * N as i32).collect();
    assert_eq!(ids, expected);

    let all = releases(&pool).await;
    for release in all.iter().filter(|release| release.author == "r") {
        assert_eq!(release.sha256, all.last().unwrap().sha256);
    }
    for draft in store::load_drafts(&pool).await.unwrap() {
        let saves = revisions(&pool, draft.document).await;
        assert_eq!(saves.len() as i32, draft.rev, "{}", draft.document);
    }
    db.drop().await;
}

#[tokio::test]
async fn lists_are_filtered_sorted_and_paged_in_the_database() {
    let Some((db, pool)) = imported("lists").await else {
        return;
    };
    let auth = FakeAuth::start().await;
    for author in ["tester-b", "tester-a"] {
        let (rev, json) = facts_with_title(&pool, author).await;
        let editor = auth.editor(author, "facts").await;
        store::save_draft(&pool, rev, &json, &editor).await.unwrap();
    }
    // The last second of 18 December in Jakarta, and the first of the 19th.
    for (rev, at) in [(2, "2026-12-18T16:59:59Z"), (3, "2026-12-18T17:00:00Z")] {
        sqlx::query("UPDATE cms.revisions SET saved_at = $1::timestamptz WHERE document = 'facts' AND rev = $2")
            .bind(OffsetDateTime::parse(at, &Rfc3339).unwrap())
            .bind(rev)
            .execute(&pool)
            .await
            .unwrap();
    }
    let midnight = OffsetDateTime::parse("2026-12-19T00:00:00+07:00", &Rfc3339).unwrap();
    let filter = |documents: &[&'static str], author: &str| RevisionFilter {
        documents: documents.into(),
        author: author.into(),
        from: None,
        before: None,
    };
    let slice = |sort, descending, limit, offset| Slice {
        sort,
        descending,
        limit,
        offset,
    };
    let by_document = slice(RevisionSort::Document, false, 3, 0);
    // The rows of the page, and how many there are.
    let ids = async |filter: RevisionFilter, slice| {
        let rows = store::list_revisions(&pool, &filter, slice).await.unwrap();
        let rows: Vec<_> = rows
            .iter()
            .map(|r| format!("{} {}", r.document, r.rev))
            .collect();
        let count = store::count_revisions(&pool, &filter).await.unwrap();
        format!("{} / {count}", rows.join(", "))
    };
    // In the order of the site, the newest first, and only a page of them.
    let all = || filter(&DOCUMENTS, "");
    assert_eq!(
        ids(all(), by_document).await,
        "navbar 1, hero 1, story_order 1 / 13"
    );
    let next = slice(RevisionSort::Document, false, 3, 3);
    let page = ids(all(), next).await;
    assert!(
        page.starts_with("story 1, about 1, facts ") && page.ends_with(" / 13"),
        "{page}"
    );
    assert_eq!(ids(filter(&["hero"], ""), by_document).await, "hero 1 / 1");
    // Part of a name, not a pattern.
    assert_eq!(
        ids(filter(&DOCUMENTS, "TER-A"), by_document).await,
        "facts 3 / 1"
    );
    for pattern in ["%", "_", "t.s", "'"] {
        assert_eq!(ids(filter(&DOCUMENTS, pattern), by_document).await, " / 0");
    }
    let mut until = filter(&["facts"], "TER");
    until.before = Some(midnight);
    assert_eq!(ids(until, by_document).await, "facts 2 / 1");
    let mut from = filter(&["facts"], "tester-b");
    from.from = Some(midnight);
    assert_eq!(ids(from, by_document).await, " / 0");
    let by_author = slice(RevisionSort::Author, true, 1, 0);
    assert_eq!(ids(filter(&["facts"], ""), by_author).await, "facts 2 / 3");

    // A save with the text before it, and the first one without.
    let third = store::revision(&pool, "facts", 3).await.unwrap().unwrap();
    assert_eq!(third.revision.author, "tester-a");
    assert!(third.body.contains("tester-a") && third.previous.unwrap().contains("tester-b"));
    let first = store::revision(&pool, "facts", 1).await.unwrap().unwrap();
    assert!(first.previous.is_none());
    assert!(store::revision(&pool, "facts", 4).await.unwrap().is_none());

    // Only what `record_push` noted reached `web`.
    let publisher = auth.publisher("tester-a").await;
    assert_eq!(store::publish(&pool, None, &publisher).await.unwrap(), 2);
    store::record_push(&pool, 2, Some("abc")).await.unwrap();
    let first = Slice {
        sort: ReleaseSort::Published,
        descending: false,
        limit: 1,
        offset: 0,
    };
    let rows = store::list_releases(&pool, first).await.unwrap();
    assert_eq!((rows.len(), rows[0].id), (1, 1));
    assert_eq!(rows[0].size as usize, SEED.len());
    assert!(rows[0].pushed_at.is_none());
    let second = store::release_info(&pool, 2).await.unwrap().unwrap();
    assert!(second.pushed_at.is_some());
    assert_eq!(second.commit_sha.as_deref(), Some("abc"));
    assert_eq!(store::latest_id(&pool).await.unwrap(), 2);
    db.drop().await;
}

/// Version 1 of the landing page with some texts changed, and the bundle of today that should come of it.
fn edited(changes: &[(&str, &str)]) -> Vec<u8> {
    let mut content: Value = serde_json::from_slice(OLD_SEED).unwrap();
    for (key, text) in changes {
        content["texts"][key] = json!({ "id": text, "en": text });
    }
    content.to_string().into_bytes()
}

/// Every revision of version 1 and the first release, byte by byte.
async fn stored(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT document || rev || author || saved_at::text || body::text FROM cms.revisions
         WHERE rev = 1 AND document NOT IN ('navbar', 'story_order', 'app_links', 'footer')
         UNION ALL SELECT sha256 || published_at::text FROM cms.releases WHERE id = 1 ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn content_of_version_1_can_be_published_without_an_edit() {
    let texts = [
        ("links.viewer.desc", "Deskripsi yang disunting"),
        ("links.apiDocs.name", "Dokumen API"),
        ("footer.note", "Catatan kaki"),
        ("hero.title", "Judul yang disunting"),
    ];
    for (test, changes) in [("upgrade", &[][..]), ("upgrade_edited", &texts)] {
        let Some(db) = TestDb::create(test).await else {
            return;
        };
        let pool = db.pool().await;
        let old = edited(changes);
        fill_as_version_1(&pool, &old).await;
        let before = stored(&pool).await;

        // The service and `cms seed` start at the same moment.
        let (one, two) = tokio::join!(cms::migrate(&pool), cms::migrate(&pool));
        one.and(two).unwrap();
        cms::migrate(&pool).await.unwrap();
        // One more save where something changed, and none where nothing did.
        for draft in store::load_drafts(&pool).await.unwrap() {
            let rev = match draft.document {
                "about" | "links" | "page" => 2,
                "page.about" | "page.accessibility" => 0,
                _ => 1,
            };
            assert_eq!(draft.rev, rev, "{}", draft.document);
            let saves = revisions(&pool, draft.document).await;
            assert_eq!(saves.len() as i32, rev);
            assert!(saves.iter().all(|save| save.author == "command line"));
        }

        let publisher = FakeAuth::start().await.publisher("tester-a").await;
        assert_eq!(store::publish(&pool, None, &publisher).await.unwrap(), 2);
        let release = store::latest_release(&pool).await.unwrap().unwrap();
        let old: Value = serde_json::from_slice(&old).unwrap();
        let mut expected: Value = serde_json::from_slice(SEED).unwrap();
        // What version 1 has stays as it was, also where the new seed words it in another way.
        expected["facts"] = old["facts"].clone();
        expected["app_links"][1]["description"] = old["texts"]["links.dashboard.desc"].clone();
        expected["footer"]["note"] = old["texts"]["footer.note"].clone();
        for (key, text) in expected["texts"].as_object_mut().unwrap() {
            if let Some(old) = old["texts"].get(key) {
                *text = old.clone();
            }
        }
        if !changes.is_empty() {
            let both = |text: &str| json!({ "id": text, "en": text });
            expected["app_links"][0]["description"] = both("Deskripsi yang disunting");
            expected["footer"]["note"] = both("Catatan kaki");
            for link in [
                "/navbar/2/label",
                "/app_links/2/label",
                "/footer/groups/1/links/2/label",
            ] {
                *expected.pointer_mut(link).unwrap() = both("Dokumen API");
            }
        }
        let published: Value = serde_json::from_slice(&release.bundle).unwrap();
        assert_eq!(published, expected);
        assert_eq!(expected["texts"]["how.body"], old["texts"]["how.body"]);
        assert_eq!(stored(&pool).await, before);
        db.drop().await;
    }
}

#[tokio::test]
async fn a_release_of_version_1_comes_back_in_the_version_of_today() {
    let Some(db) = TestDb::create("restore_old").await else {
        return;
    };
    let pool = db.pool().await;
    fill_as_version_1(&pool, &edited(&[("links.viewer.desc", "Dulu")])).await;
    cms::migrate(&pool).await.unwrap();
    let auth = FakeAuth::start().await;
    let draft = |document: &'static str| {
        let pool = pool.clone();
        async move {
            let drafts = store::load_drafts(&pool).await.unwrap();
            let draft = drafts.into_iter().find(|d| d.document == document).unwrap();
            (draft.rev, serde_json::to_value(&draft.body).unwrap())
        }
    };
    let (rev, mut navbar) = draft("navbar").await;
    navbar.as_array_mut().unwrap().truncate(2);
    let editor = auth.editor("tester-b", "navbar").await;
    store::save_draft(&pool, rev, &navbar.to_string(), &editor)
        .await
        .unwrap();
    let (rev, mut cards) = draft("app_links").await;
    cards[0]["description"]["id"] = "Sekarang".into();
    let editor = auth.editor("tester-b", "app_links").await;
    store::save_draft(&pool, rev, &cards.to_string(), &editor)
        .await
        .unwrap();

    let restorer = auth.restorer("tester-a").await;
    assert_eq!(store::restore(&pool, 1, None, &restorer).await.unwrap(), 2);
    let release = store::release(&pool, 2).await.unwrap().unwrap();
    let bundle: Value = serde_json::from_slice(&release.bundle).unwrap();
    assert_eq!(bundle["schema_version"], 2);
    // What version 1 had is back, and what it did not have is as it is now.
    assert_eq!(bundle["app_links"][0]["description"]["id"], "Dulu");
    assert_eq!(bundle["navbar"], navbar);
    assert_eq!(draft("navbar").await.1, navbar);
    assert_eq!(
        store::draft_bundle(&pool).await.unwrap(),
        release.bundle,
        "the drafts are the release"
    );
    db.drop().await;
}

#[tokio::test]
async fn two_imports_at_once_make_one_release() {
    let Some(db) = TestDb::create("import_twice").await else {
        return;
    };
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let pool = pool.clone();
        tasks.push(tokio::spawn(async move {
            store::import(&pool, OLD_SEED, &Publisher::of_the_command_line()).await
        }));
    }
    let mut imported = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(id) => imported += id,
            Err(error) => assert!(matches!(error, Error::NotEmpty), "{error}"),
        }
    }
    assert_eq!(imported, 1);
    for document in DOCUMENTS {
        let saves = usize::from(!document.starts_with("page."));
        let found = revisions(&pool, document).await.len();
        assert_eq!(found, saves, "{document}");
    }
    db.drop().await;
}
