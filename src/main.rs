use std::{
    env,
    error::Error,
    io::{self, Read},
    process::ExitCode,
    time::Duration,
};

use cms::{config::Config, log::JsonLines};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
    sync::oneshot,
    time::sleep,
};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

#[tokio::main]
async fn main() -> ExitCode {
    // Before logging starts: SQLx logs unknown DSN parameters together with their values.
    let config = Config::new(
        env::var("CMS_POSTGRES_DSN").ok(),
        env::var("CMS_ADDR").ok(),
        env::var("CMS_PREVIEW_KEY").ok(),
    );
    tracing_subscriber::fmt().event_format(JsonLines).init();

    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let result = match arguments.as_slice() {
        [] => serve(config).await,
        [command] if command == "import" => import(config).await,
        _ => Err("usage: cms, or cms import < bundle.json".into()),
    };
    match result {
        Ok(()) => {
            tracing::info!("stopped");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!(%error, "cms failed");
            ExitCode::FAILURE
        }
    }
}

async fn serve(config: Result<Config, &'static str>) -> Result<(), Box<dyn Error>> {
    let config = config?;
    let mut stop = Box::pin(stop_signal());

    let pool = tokio::select! {
        pool = open_database(&config) => pool?,
        () = &mut stop => return Ok(()),
    };
    let listener = TcpListener::bind(config.addr)
        .await
        .map_err(|e| format!("cannot listen on {}: {e}", config.addr))?;
    tracing::info!(addr = %listener.local_addr()?, "listening");

    let (stopping, stopped) = oneshot::channel();
    let server = axum::serve(listener, cms::router(pool, config.preview_key))
        .with_graceful_shutdown(async move {
            stop.await;
            let _ = stopping.send(());
        });
    // Axum alone would wait forever for a client that never finishes its request.
    tokio::select! {
        result = server.into_future() => result?,
        () = async { let _ = stopped.await; sleep(SHUTDOWN_TIMEOUT).await } => {
            tracing::warn!("closed the connections that were still open");
        }
    }
    Ok(())
}

/// Fills an empty cms with the bundle on stdin.
async fn import(config: Result<Config, &'static str>) -> Result<(), Box<dyn Error>> {
    let config = config?;
    let mut bundle = Vec::new();
    io::stdin().read_to_end(&mut bundle)?;
    let pool = open_database(&config).await?;
    let release = cms::store::import(&pool, &bundle, "import").await?;
    tracing::info!(release, "imported");
    Ok(())
}

/// SQLx retries a refused connection for 30 s (its default acquire timeout), then gives up.
async fn open_database(config: &Config) -> Result<PgPool, String> {
    let pool = PgPool::connect_with(config.postgres.clone())
        .await
        .map_err(|e| format!("cannot connect to PostgreSQL: {e}"))?;
    cms::migrate(&pool)
        .await
        .map_err(|e| format!("cannot run the migrations: {e}"))?;
    pool.close().await;
    // From here on a request waits, and 30 s is too long for that.
    Ok(PgPoolOptions::new()
        .acquire_timeout(cms::ANSWER_TIMEOUT)
        .connect_lazy_with(config.postgres.clone()))
}

async fn stop_signal() {
    let mut terminate = signal(SignalKind::terminate()).expect("install the SIGTERM handler");
    let mut interrupt = signal(SignalKind::interrupt()).expect("install the SIGINT handler");
    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
}
