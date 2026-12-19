//! Content service of MRT3D Sim.
//! Concept/demo — not an official MRT Jakarta product; data simulated.

pub mod config;
pub mod content;
pub mod log;
pub mod store;
pub mod validate;

use std::time::Duration;

use axum::{Json, Router, extract::State, http::StatusCode, middleware, routing::get};
use serde_json::{Value, json};
use sqlx::{PgPool, migrate::MigrateError};
use tokio::time::timeout;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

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
        .layer(middleware::from_fn(log::request_id))
}

async fn healthz() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

async fn readyz(State(pool): State<PgPool>) -> (StatusCode, Json<Value>) {
    let (code, status, postgres) = match answer(sqlx::query("SELECT 1").execute(&pool)).await {
        Some(_) => (StatusCode::OK, "ready", "ok"),
        None => (StatusCode::SERVICE_UNAVAILABLE, "not_ready", "fail"),
    };
    (
        code,
        Json(json!({ "status": status, "checks": { "postgres": postgres } })),
    )
}

/// The result of a query, or `None` (the cause is logged) when the database fails or is too slow.
async fn answer<T>(query: impl Future<Output = Result<T, sqlx::Error>>) -> Option<T> {
    let error = match timeout(ANSWER_TIMEOUT, query).await {
        Ok(Ok(value)) => return Some(value),
        Ok(Err(error)) => error.to_string(),
        Err(_) => format!("no answer within {ANSWER_TIMEOUT:?}"),
    };
    tracing::error!(error, "the database does not answer");
    None
}
