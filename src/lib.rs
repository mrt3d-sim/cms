//! Content service of MRT3D Sim.
//! Concept/demo — not an official MRT Jakarta product; data simulated.

pub mod config;

use std::time::Duration;

use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use serde_json::{Value, json};
use sqlx::{PgPool, migrate::MigrateError};
use tokio::time::timeout;

const READY_TIMEOUT: Duration = Duration::from_secs(2);

/// Runs the embedded migrations. The database is shared, so SQLx's own table lives in `cms` too.
pub async fn migrate(pool: &PgPool) -> Result<(), MigrateError> {
    let mut migrator = sqlx::migrate!();
    migrator.create_schema("cms");
    migrator.dangerous_set_table_name("cms._sqlx_migrations");
    migrator.run(pool).await
}

pub fn router(pool: PgPool) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .with_state(pool)
}

async fn healthz() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

async fn readyz(State(pool): State<PgPool>) -> (StatusCode, Json<Value>) {
    let (code, status, postgres) =
        match timeout(READY_TIMEOUT, sqlx::query("SELECT 1").execute(&pool)).await {
            Ok(Ok(_)) => (StatusCode::OK, "ready", "ok"),
            _ => (StatusCode::SERVICE_UNAVAILABLE, "not_ready", "fail"),
        };
    (
        code,
        Json(json!({ "status": status, "checks": { "postgres": postgres } })),
    )
}
