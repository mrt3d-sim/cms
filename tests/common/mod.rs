#![allow(dead_code)] // Every test file uses another part of this one.

pub mod accounts;
pub mod auth;
pub mod contract;
pub mod http;
pub mod turnstile;

use std::{
    env,
    io::Write,
    net::TcpListener,
    process::{Command, Stdio},
    sync::{Arc, LazyLock, Mutex},
};

use cms::{
    config::Config,
    store::{self, Release, ReleaseSort, Revision, RevisionFilter, RevisionSort, Slice},
};
use serde_json::Value;
use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions};
use tracing::Dispatch;

/// Today's landing page as a bundle.
pub const SEED: &[u8] = include_bytes!("../../seed/bundle.json");

/// As short as a key may be.
pub const PREVIEW_KEY: &str = "0123456789-preview-key-of-a-test";

/// Port 1 refuses every connection. The defaults for `auth` are the ports of a stack that may run on this machine.
pub const NOWHERE: &str = "http://127.0.0.1:1";

/// The defaults without an `auth`, and `variables`. The DSN in it is not used.
pub fn config(variables: &[(&str, &str)]) -> Config {
    Config::new(|name| match name {
        "CMS_POSTGRES_DSN" => Some("postgres://cms@unused/cms".into()),
        "CMS_AUTH_JWKS_URL" | "CMS_AUTH_GRPC_URL" => Some(NOWHERE.into()),
        _ => {
            let mut all = variables.iter();
            let (_, value) = all.find(|(key, _)| *key == name)?;
            Some((*value).to_owned())
        }
    })
    .ok()
    .unwrap()
}

/// A pool whose server refuses every connection.
pub fn unreachable_pool() -> PgPool {
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    PgPool::connect_lazy(&format!("postgres://cms@{closed}/cms")).unwrap()
}

/// A fresh database on the server of `CMS_TEST_POSTGRES_DSN`, so a test never touches existing data.
pub struct TestDb {
    admin: PgPool,
    name: String,
    pub options: PgConnectOptions,
}

impl TestDb {
    /// `None` (skip) without a server, unless `CMS_REQUIRE_INFRA=1`.
    pub async fn create(test: &str) -> Option<Self> {
        let Ok(dsn) = env::var("CMS_TEST_POSTGRES_DSN") else {
            assert!(
                !required("CMS_REQUIRE_INFRA"),
                "CMS_TEST_POSTGRES_DSN unset"
            );
            eprintln!("skipped: CMS_TEST_POSTGRES_DSN is not set");
            return None;
        };
        let admin_options: PgConnectOptions = dsn.parse().unwrap();
        let name = format!("cms_test_{test}");
        let db = Self {
            admin: PgPool::connect_with(admin_options.clone()).await.unwrap(),
            options: admin_options.database(&name),
            name,
        };
        db.admin_sql("DROP DATABASE IF EXISTS {} WITH (FORCE)")
            .await;
        db.admin_sql("CREATE DATABASE {}").await;
        Some(db)
    }

    pub async fn admin_sql(&self, sql: &str) {
        sqlx::query(AssertSqlSafe(sql.replace("{}", &self.name)))
            .execute(&self.admin)
            .await
            .unwrap();
    }

    pub async fn pool(&self) -> PgPool {
        PgPool::connect_with(self.options.clone()).await.unwrap()
    }

    pub async fn drop(self) {
        self.admin_sql("DROP DATABASE {} WITH (FORCE)").await;
    }
}

/// The landing page in version 1 of the contract, as it was before the navbar, the footer and the cards were lists.
pub const OLD_SEED: &[u8] = include_bytes!("../fixtures/bundle-v1.json");

/// The migrations up to one of them.
pub async fn migrate_to(pool: &PgPool, version: i64) {
    let mut migrator = sqlx::migrate!();
    migrator.create_schema("cms");
    migrator.dangerous_set_table_name("cms._sqlx_migrations");
    migrator.run_to(version, pool).await.unwrap();
}

/// Fills the database as the service of version 1 did when it imported `bundle`.
pub async fn fill_as_version_1(pool: &PgPool, bundle: &[u8]) {
    migrate_to(pool, 5).await;
    let content: Value = serde_json::from_slice(bundle).unwrap();
    for (document, starts) in [
        ("hero", &["hero."][..]),
        ("story", &["story."]),
        ("about", &["what.", "why.", "how."]),
        ("facts", &["facts."]),
        ("links", &["links."]),
        ("page", &["meta.", "notFound.", "footer."]),
        ("station.BHI", &[]),
    ] {
        let mut body = content["facts"][0].clone();
        if !starts.is_empty() {
            let mut texts = content["texts"].as_object().unwrap().clone();
            texts.retain(|key, _| starts.iter().any(|start| key.starts_with(start)));
            body = texts.into();
        }
        for sql in [
            "INSERT INTO cms.drafts (document, rev, body) VALUES ($1, 1, $2::json)",
            "INSERT INTO cms.revisions (document, rev, body, author) VALUES ($1, 1, $2::json, 'command line')",
        ] {
            let insert = sqlx::query(sql).bind(document).bind(body.to_string());
            insert.execute(pool).await.unwrap();
        }
    }
    sqlx::query("INSERT INTO cms.releases (id, bundle, author) VALUES (1, $1, 'command line')")
        .bind(bundle)
        .execute(pool)
        .await
        .unwrap();
}

/// Newest first.
pub async fn releases(pool: &PgPool) -> Vec<Release> {
    let all = Slice {
        sort: ReleaseSort::Number,
        descending: true,
        limit: 100,
        offset: 0,
    };
    store::list_releases(pool, all).await.unwrap()
}

/// Newest first.
pub async fn revisions(pool: &PgPool, document: &'static str) -> Vec<Revision> {
    let filter = RevisionFilter {
        documents: vec![document],
        author: String::new(),
        from: None,
        before: None,
    };
    let all = Slice {
        sort: RevisionSort::Saved,
        descending: true,
        limit: 100,
        offset: 0,
    };
    store::list_revisions(pool, &filter, all).await.unwrap()
}

pub fn required(variable: &str) -> bool {
    env::var(variable).is_ok_and(|v| v == "1")
}

/// While there is only one subscriber, `tracing` asks just the thread that reaches a log line first, and keeps its "no"
/// for all threads. A second one makes it ask every subscriber, so that tests may run side by side.
static SECOND: LazyLock<Dispatch> = LazyLock::new(|| {
    Dispatch::new(
        tracing_subscriber::fmt()
            .with_writer(std::io::sink)
            .finish(),
    )
});

/// What was logged. No line may have the text "hunter2".
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// Receives the log of this thread until the guard is dropped.
    pub fn start() -> (Self, tracing::subscriber::DefaultGuard) {
        LazyLock::force(&SECOND);
        let log = Self::default();
        let writer = log.clone();
        let guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .event_format(cms::log::JsonLines)
                .with_writer(move || writer.clone())
                .finish(),
        );
        (log, guard)
    }

    /// The lines written since the last call.
    pub fn take(&self) -> Vec<Value> {
        let bytes = std::mem::take(&mut *self.0.lock().unwrap());
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("hunter2"), "{text}");
        text.lines()
            .map(|line| serde_json::from_str(line).expect("a log line is JSON"))
            .collect()
    }
}

/// The real program, listening on a free port.
pub fn cms(dsn: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cms"));
    command
        .env("CMS_POSTGRES_DSN", dsn)
        .env("CMS_ADDR", "127.0.0.1:0")
        .env("CMS_AUTH_JWKS_URL", NOWHERE)
        .env("CMS_AUTH_GRPC_URL", NOWHERE)
        .env_remove("CMS_AMQP_URL")
        // A test must never push with the key of the person who runs it.
        .env_remove("CMS_GITHUB_KEY")
        .stdout(Stdio::piped());
    command
}
