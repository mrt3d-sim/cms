//! Drafts, revisions and releases on a real PostgreSQL.

#![allow(clippy::disallowed_methods)] // The tests import as the command line does.

mod common;

use std::sync::Arc;

use cms::{
    auth::Publisher,
    content::{Body, DOCUMENTS, Texts},
    store::{self, Error, ReleaseSort, RevisionFilter, RevisionSort, Slice},
};
use common::{SEED, TestDb, auth::FakeAuth, releases, revisions};
use sqlx::PgPool;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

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

    let mut m1 = sqlx::migrate!();
    m1.create_schema("cms");
    m1.dangerous_set_table_name("cms._sqlx_migrations");
    m1.run_to(1, &pool).await.unwrap();

    // `auth user import-cms` reads the accounts from before `auth`.
    m1.run_to(4, &pool).await.unwrap();
    let account = "INSERT INTO cms.users (login, role, hash) VALUES ('dida', 'owner', 'x')";
    sqlx::query(account).execute(&pool).await.unwrap();

    for _ in 0..2 {
        cms::migrate(&pool).await.unwrap();
        let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM cms._sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(applied, 5);
    }
    store::import(&pool, SEED, &Publisher::of_the_command_line())
        .await
        .unwrap();

    assert_eq!(foreign_objects(&pool).await, before);
    let left: (Option<String>, i64) = sqlx::query_as(
        "SELECT to_regclass('cms.sessions')::text, (SELECT count(*) FROM cms.users)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, (None, 1));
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

    let draft = &store::load_drafts(&pool).await.unwrap()[0];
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
    let publisher = FakeAuth::start().await.publisher("dida").await;
    assert_eq!(store::publish(&pool, None, &publisher).await.unwrap(), 2);

    let all = releases(&pool).await;
    assert_eq!((all[0].id, all[1].id), (2, 1));
    assert_eq!(all[0].sha256, all[1].sha256);
    assert_eq!(all[1].author, "command line");
    assert_eq!(all[0].author, "dida");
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
        // Also a document without a change gets a revision, so an open editor notices the reset.
        assert!(new.rev > old.rev);
        let saves = revisions(&pool, new.document).await;
        assert_eq!(saves.len() as i32, new.rev);
        assert_eq!((saves[0].rev, saves[0].author.as_str()), (new.rev, "b"));
    }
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
    for author in ["edi", "dida"] {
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
        "hero 1, story 1, about 1 / 9"
    );
    let next = slice(RevisionSort::Document, false, 3, 3);
    let page = ids(all(), next).await;
    assert!(
        page.starts_with("facts ") && page.ends_with(" / 9"),
        "{page}"
    );
    assert_eq!(ids(filter(&["hero"], ""), by_document).await, "hero 1 / 1");
    // Part of a name, not a pattern.
    assert_eq!(
        ids(filter(&DOCUMENTS, "DID"), by_document).await,
        "facts 3 / 1"
    );
    for pattern in ["%", "_", "e.i", "'"] {
        assert_eq!(ids(filter(&DOCUMENTS, pattern), by_document).await, " / 0");
    }
    let mut until = filter(&["facts"], "i");
    until.before = Some(midnight);
    assert_eq!(ids(until, by_document).await, "facts 2 / 1");
    let mut from = filter(&["facts"], "edi");
    from.from = Some(midnight);
    assert_eq!(ids(from, by_document).await, " / 0");
    let by_author = slice(RevisionSort::Author, true, 1, 0);
    assert_eq!(ids(filter(&["facts"], ""), by_author).await, "facts 2 / 3");

    // A save with the text before it, and the first one without.
    let third = store::revision(&pool, "facts", 3).await.unwrap().unwrap();
    assert_eq!(third.revision.author, "dida");
    assert!(third.body.contains("dida") && third.previous.unwrap().contains("edi"));
    let first = store::revision(&pool, "facts", 1).await.unwrap().unwrap();
    assert!(first.previous.is_none());
    assert!(store::revision(&pool, "facts", 4).await.unwrap().is_none());

    // Only what `record_push` noted reached `web`.
    let publisher = auth.publisher("dida").await;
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
