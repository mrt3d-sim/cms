use std::{
    env,
    error::Error,
    io::{self, IsTerminal, Read},
    process::ExitCode,
    time::Duration,
};

use cms::{
    auth::{self, Owner, Role},
    config::Config,
    log::JsonLines,
    push::Pusher,
};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
    sync::oneshot,
    time::sleep,
};

const USAGE: &str = "usage: cms | cms import | cms push | cms user create --login <name> --role owner|editor | \
    cms user passphrase --login <name>; the bundle or the passphrase comes from stdin";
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
        ["import"] => import(config).await,
        ["push"] => push(config).await,
        ["user", "create", "--login", login, "--role", role] => {
            create_user(config, login, role).await
        }
        ["user", "passphrase", "--login", login] => reset_passphrase(config, login).await,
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

    let (stopping, stopped) = oneshot::channel();
    let server =
        axum::serve(listener, cms::router(pool, config)).with_graceful_shutdown(async move {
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
#[allow(clippy::disallowed_methods)]
async fn import(config: Result<Config, &'static str>) -> Result<(), Box<dyn Error>> {
    let config = config?;
    let mut bundle = Vec::new();
    io::stdin().read_to_end(&mut bundle)?;
    let pool = open_database(&config).await?;
    let release = cms::store::import(&pool, &bundle, &Owner::of_the_command_line()).await?;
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

async fn create_user(
    config: Result<Config, &'static str>,
    login: &str,
    role: &str,
) -> Result<(), Box<dyn Error>> {
    let role = Role::parse(role).ok_or(USAGE)?;
    let passphrase = read_passphrase()?;
    let pool = open_database(&config?).await?;
    auth::create_user(&pool, login, role, passphrase).await?;
    tracing::info!(login, "user created");
    Ok(())
}

async fn reset_passphrase(
    config: Result<Config, &'static str>,
    login: &str,
) -> Result<(), Box<dyn Error>> {
    let passphrase = read_passphrase()?;
    let pool = open_database(&config?).await?;
    auth::reset_passphrase(&pool, login, passphrase).await?;
    tracing::info!(
        login,
        "passphrase replaced, all sessions of this user ended"
    );
    Ok(())
}

/// All of stdin without the line end.
fn read_passphrase() -> Result<String, Box<dyn Error>> {
    if io::stdin().is_terminal() {
        return Err("the terminal would show the passphrase; pipe it into stdin".into());
    }
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    let text = text.strip_suffix('\n').unwrap_or(&text);
    Ok(text.strip_suffix('\r').unwrap_or(text).to_owned())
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
