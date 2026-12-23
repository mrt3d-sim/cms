//! The router and what its handlers share.

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, RawQuery, State},
    http::{HeaderValue, StatusCode, header::X_CONTENT_TYPE_OPTIONS},
    middleware,
    response::{Redirect, Response},
    routing::get,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::timeout;

use crate::{
    admin, auth, config::Config, delivery, feedback, limit::Limits, log, push::Pusher, store,
    turnstile::Turnstile,
};

/// A request never waits longer for the database.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// Runs the embedded migrations. The database is shared, so SQLx's own table lives in `cms` too.
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::Error> {
    let mut migrator = sqlx::migrate!();
    // On a shared server the role owns the schema and may not create one. PostgreSQL then refuses CREATE SCHEMA even
    // when IF NOT EXISTS has nothing to do, so version 1, which is only that, does nothing. Its checksum stays.
    let has_schema = "SELECT to_regnamespace('cms') IS NOT NULL";
    if sqlx::query_scalar(has_schema).fetch_one(pool).await? {
        migrator.migrations.to_mut()[0].sql = sqlx::SqlStr::from_static("SELECT 1");
    } else {
        migrator.create_schema("cms");
    }
    migrator.dangerous_set_table_name("cms._sqlx_migrations");
    migrator.run(pool).await?;
    store::upgrade_drafts(pool).await
}

#[derive(Clone)]
pub struct App {
    pub pool: PgPool,
    pub config: Arc<Config>,
    pub auth: Arc<auth::Auth>,
    /// `None` without a key: releases are only stored.
    pub pusher: Option<Arc<Pusher>>,
    /// `None` without its keys: the feedback form is closed.
    pub turnstile: Option<Arc<Turnstile>>,
    pub limits: Arc<Limits>,
}

pub fn router(pool: PgPool, config: Config) -> Router {
    // Leptos renders on it. An error means that it is there already.
    let _ = any_spawner::Executor::init_tokio();
    let assets = admin::assets(&config.site_dir);
    let app = App {
        pool,
        pusher: Pusher::new(&config),
        auth: auth::Auth::new(&config),
        turnstile: Turnstile::new(&config),
        limits: Arc::new(Limits::new(OffsetDateTime::now_utc().date())),
        config: Arc::new(config),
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
    // Everything that needs a signed-in person. Never stored by a browser.
    let private = Router::new()
        .route("/api/v1/preview", get(delivery::preview))
        .route("/sign-in", get(auth::sign_in))
        .merge(admin::routes())
        .route_layer(DefaultBodyLimit::max(8 * 1024))
        .route_layer(middleware::from_fn(auth::no_store));
    // The form of the landing page has rules of its own for who may send and who may read an answer.
    let feedback = Router::new()
        .route("/api/v1/feedback", get(feedback::page).post(feedback::send))
        .route("/api/v1/feedback/{reference}", get(feedback::state))
        .layer(DefaultBodyLimit::max(feedback::BODY_LIMIT))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            feedback::for_landing_page,
        ))
        .layer(middleware::from_fn(auth::no_store));
    Router::new()
        .route("/", get(start))
        .merge(assets)
        .merge(public)
        .merge(private)
        .fallback(delivery::unknown_path)
        .layer(middleware::from_fn_with_state(
            app.clone(),
            auth::own_origin,
        ))
        // After that layer, so it is the only router without it.
        .merge(feedback)
        .layer(middleware::from_fn_with_state(
            app.clone(),
            admin::with_config,
        ))
        .with_state(app)
        .layer(middleware::map_response(no_sniff))
        .layer(middleware::from_fn(log::request_id))
}

/// No browser may take an answer for another type than it says.
async fn no_sniff(mut response: Response) -> Response {
    let value = HeaderValue::from_static("nosniff");
    response.headers_mut().insert(X_CONTENT_TYPE_OPTIONS, value);
    response
}

/// Decision 225. The query is for the admin: other apps hand over the language and the theme in it.
async fn start(RawQuery(query): RawQuery) -> Redirect {
    Redirect::to(&admin::with_query("/admin", query))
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
pub async fn answer<T>(query: impl Future<Output = Result<T, sqlx::Error>>) -> Option<T> {
    let error = match timeout(ANSWER_TIMEOUT, query).await {
        Ok(Ok(value)) => return Some(value),
        Ok(Err(error)) => error.to_string(),
        Err(_) => format!("no answer within {ANSWER_TIMEOUT:?}"),
    };
    tracing::error!(error, "the database does not answer");
    None
}

/// As `answer`, for the functions of `store`: what they refuse is a result, and only a database error is none.
pub async fn attempt<T>(
    action: impl Future<Output = Result<T, store::Error>>,
) -> Option<Result<T, store::Error>> {
    answer(async {
        match action.await {
            Err(store::Error::Database(error)) => Err(error),
            result => Ok(result),
        }
    })
    .await
}
