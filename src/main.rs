use std::{
    env,
    error::Error,
    io::{self, Read},
    net::SocketAddr,
    process::ExitCode,
    time::Duration,
};

use cms::{auth::Publisher, config::Config, feedback, log::JsonLines, push::Pusher, store};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
    sync::oneshot,
    time::sleep,
};

const USAGE: &str = "usage: cms | cms seed | cms import | cms push | cms fresh; seed and import read the bundle from stdin";
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

#[tokio::main]
async fn main() -> ExitCode {
    // Before logging starts: SQLx logs unknown DSN parameters together with their values.
    let config = Config::new(|name| env::var(name).ok());
    tracing_subscriber::fmt().event_format(JsonLines).init();

    let arguments: Vec<String> = env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        [] => serve(config).await,
        ["seed"] => match import(config).await {
            Err(error) if is_not_empty(&*error) => {
                tracing::info!("there is a release or a draft already, nothing changed");
                Ok(())
            }
            result => result,
        },
        ["import"] => import(config).await,
        ["push"] => push(config).await,
        ["fresh"] => fresh(config).await,
        _ => Err(USAGE.into()),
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
    let addr = config.addr;
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    tracing::info!(addr = %listener.local_addr()?, "listening");

    tokio::spawn(feedback::clean_up(pool.clone()));

    let (stopping, stopped) = oneshot::channel();
    let app = cms::router(pool, config).into_make_service_with_connect_info::<SocketAddr>();
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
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

/// The refusal that is the normal case of `cms seed`, which runs at every `make up`.
fn is_not_empty(error: &(dyn Error + 'static)) -> bool {
    matches!(error.downcast_ref(), Some(store::Error::NotEmpty))
}

/// Fills an empty cms with the bundle on stdin.
#[allow(clippy::disallowed_methods)]
async fn import(config: Result<Config, &'static str>) -> Result<(), Box<dyn Error>> {
    let config = config?;
    let mut bundle = Vec::new();
    io::stdin().read_to_end(&mut bundle)?;
    let pool = open_database(&config).await?;
    let release = store::import(&pool, &bundle, &Publisher::of_the_command_line()).await?;
    tracing::info!(release, "imported");
    Ok(())
}

/// Commits the latest release to the `web` repo now.
async fn push(config: Result<Config, &'static str>) -> Result<(), Box<dyn Error>> {
    let config = config?;
    let pusher = Pusher::new(&config).ok_or("CMS_GITHUB_KEY is not set, so nothing was pushed")?;
    pusher.push(&open_database(&config).await?).await?;
    Ok(())
}

/// Lets the history start again with the latest release, after a yes on stdin. It makes no backup.
#[allow(clippy::disallowed_methods)]
async fn fresh(config: Result<Config, &'static str>) -> Result<(), Box<dyn Error>> {
    let pool = open_database(&config?).await?;
    let seen = store::history(&pool).await?;
    if seen.is_new {
        tracing::info!("release 1 and revision 1 are all there is, nothing to empty");
        return Ok(());
    }
    let latest = &seen.latest;
    println!(
        "This will be emptied: {} releases, {} revisions, {} drafts; records of a push to web: {}.",
        seen.releases, seen.revisions, seen.drafts, seen.pushes
    );
    println!(
        "Release {} stays, {} bytes with sha256 {}, as release 1 and revision 1 of every document.",
        latest.id,
        latest.bundle.len(),
        latest.sha256
    );
    println!("Feedback, accounts, roles and the audit log stay too.");
    println!("Only a backup brings the old history back. Type yes to go on:");
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if answer.trim() != "yes" {
        return Err("the answer was not yes, nothing was changed".into());
    }
    store::start_again(&pool, &seen, &Publisher::of_the_command_line()).await?;
    tracing::info!(
        release = 1,
        sha256 = latest.sha256,
        "the history starts again"
    );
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
