//! Content service of MRT3D Sim.
//! Concept/demo — not an official MRT Jakarta product. All operational data is simulated.

pub mod auth;
pub mod config;
pub mod content;
mod delivery;
pub mod log;
pub mod store;
pub mod validate;

use std::{sync::Arc, time::Duration};

use crate::config::Config;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    middleware,
    routing::{get, post},
};
use serde_json::{Value, json};
use sqlx::{PgPool, migrate::MigrateError};
use tokio::time::timeout;

/// A request never waits longer for the database.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// Runs the embedded migrations. The database is shared, so SQLx's own table lives in `cms` too.
pub async fn migrate(pool: &PgPool) -> Result<(), MigrateError> {
    let mut migrator = sqlx::migrate!();
    migrator.create_schema("cms");
    migrator.dangerous_set_table_name("cms._sqlx_migrations");
    migrator.run(pool).await
}

#[derive(Clone)]
struct App {
    pool: PgPool,
    config: Arc<Config>,
    limiter: Arc<auth::Limiter>,
}

pub fn router(pool: PgPool, config: Config) -> Router {
    let app = App {
        pool,
        config: Arc::new(config),
        limiter: Arc::new(auth::Limiter::new()),
    };
    // The only routes that pages of other origins may read. A route elsewhere gets no CORS header.
    let public = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/api/v1/releases/latest", get(delivery::latest))
        .route("/api/v1/releases/{release_id}", get(delivery::by_id))
        .route_layer(middleware::from_fn_with_state(
            app.clone(),
            delivery::allow_other_origins,
        ));
    // Everything that needs a session, and the sign-in itself. Never stored by a browser.
    let private = Router::new()
        .route("/api/v1/preview", get(delivery::preview))
        .route("/sign-in", post(auth::sign_in))
        .route("/sign-out", post(auth::sign_out))
        .route_layer(DefaultBodyLimit::max(8 * 1024))
        .route_layer(middleware::from_fn(auth::no_store));
    Router::new()
        .merge(public)
        .merge(private)
        .fallback(delivery::unknown_path)
        .layer(middleware::from_fn_with_state(
            app.clone(),
            auth::own_origin,
        ))
        .with_state(app)
        .layer(middleware::from_fn(log::request_id))
}

async fn healthz() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

async fn readyz(State(app): State<App>) -> (StatusCode, Json<Value>) {
    let (code, status, postgres) = match answer(sqlx::query("SELECT 1").execute(&app.pool)).await {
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
