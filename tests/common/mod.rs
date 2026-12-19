#![allow(dead_code)] // Every test file uses another part of this one.

use std::env;

use cms::config::Config;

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
