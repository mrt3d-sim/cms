#![allow(dead_code)] // Every test file uses another part of this one.

use std::{
    env,
    process::{Command, Stdio},
};

use axum::http::{HeaderMap, header::COOKIE};
use cms::{
    auth::{Owner, User},
    config::Config,
};

use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions};

/// Today's landing page as a bundle.
pub const SEED: &[u8] = include_bytes!("../../seed/bundle.json");

pub const PREVIEW_KEY: &str = "preview-key";

/// The defaults, with or without a preview key. The DSN in it is not used.
pub fn config(preview_key: Option<&str>) -> Config {
    Config::new(|name| match name {
        "CMS_POSTGRES_DSN" => Some("postgres://cms@unused/cms".into()),
        "CMS_PREVIEW_KEY" => preview_key.map(Into::into),
        _ => None,
    })
    .ok()
    .unwrap()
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

pub fn required(variable: &str) -> bool {
    env::var(variable).is_ok_and(|v| v == "1")
}

/// Signs a new user in without a passphrase, by the rows that a sign-in writes.
pub async fn session(pool: &PgPool, login: &str, role: &str) -> HeaderMap {
    let token = format!("token-of-{login}");
    sqlx::query(
        "WITH u AS (INSERT INTO cms.users (login, role, hash) VALUES ($1, $2, '') RETURNING id)
         INSERT INTO cms.sessions (token_hash, user_id)
         SELECT sha256(convert_to($3, 'UTF8')), id FROM u",
    )
    .bind(login)
    .bind(role)
    .bind(&token)
    .execute(pool)
    .await
    .unwrap();
    HeaderMap::from_iter([(COOKIE, format!("cms_session={token}").parse().unwrap())])
}

pub async fn user(pool: &PgPool, login: &str, role: &str) -> User {
    let headers = session(pool, login, role).await;
    let user = User::from_session(pool, &headers).await.unwrap();
    user.expect("a new session is valid")
}

pub async fn owner(pool: &PgPool, login: &str) -> Owner {
    user(pool, login, "owner").await.into_owner().unwrap()
}

/// The real program, listening on a free port.
pub fn cms(dsn: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cms"));
    command
        .env("CMS_POSTGRES_DSN", dsn)
        .env("CMS_ADDR", "127.0.0.1:0")
        .stdout(Stdio::piped());
    command
}
