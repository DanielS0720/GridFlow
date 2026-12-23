use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use gridflow_api::cli::{self, Command};
use gridflow_api::clock::SystemClock;
use gridflow_api::fx::{BanxicoFix, FxSource};
use gridflow_api::setup_code::server_gate;
use gridflow_api::{
    AppState, BackupLimiter, Config, LoginLimiter, RenderLimiter, open_store, serve_with_grace,
};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;

/// Exit code of a command line that is not understood.
const EXIT_USAGE: u8 = 2;

// `docker stop` kills the server 10 s after it asks it to stop. The three waits below add up to 8.
/// How long the requests in progress have to end once the server is asked to stop.
const REQUESTS_GRACE: Duration = Duration::from_secs(6);
/// How long the database then has to close.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
/// How long what is still running then has to notice: a download deletes its temporary copy.
const RUNTIME_TIMEOUT: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => return finish(Err(format!("cannot start: {error}"))),
    };
    let code = runtime.block_on(run_command());
    // Dropping the runtime instead would wait for a PDF being rendered, however long it takes.
    runtime.shutdown_timeout(RUNTIME_TIMEOUT);
    code
}

async fn run_command() -> ExitCode {
    let args = std::env::args_os().map(|arg| arg.to_string_lossy().into_owned());
    match cli::parse_args(args.skip(1)) {
        Ok(Command::Serve) => {
            tracing_subscriber::fmt()
                .with_env_filter(
                    EnvFilter::builder()
                        .with_default_directive(LevelFilter::INFO.into())
                        .from_env_lossy(),
                )
                .init();
            finish(run().await.map(|()| None))
        }
        Ok(Command::ResetOwner { username }) => {
            finish(cli::run_reset_owner(&username).await.map(Some))
        }
        Ok(Command::MigrateToPostgres { sqlite, postgres }) => finish(
            cli::run_migrate_to_postgres(&sqlite, postgres.as_deref())
                .await
                .map(Some),
        ),
        Ok(Command::Healthcheck) => finish(cli::run_healthcheck().await.map(Some)),
        Ok(Command::Help) => {
            println!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("gridflow-api: {error}\n\n{}", cli::USAGE);
            ExitCode::from(EXIT_USAGE)
        }
    }
}

/// Prints the message of a command that succeeded, or the error of one that failed.
fn finish(outcome: Result<Option<String>, String>) -> ExitCode {
    match outcome {
        Ok(message) => {
            if let Some(message) = message {
                println!("{message}");
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("gridflow-api: {message}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let mut stop = Box::pin(stop_signal());
    let (listener, state) = tokio::select! {
        biased;
        () = &mut stop => return Ok(()),
        started = start() => started?,
    };
    let store = state.store.clone();
    let served = serve_with_grace(listener, state, stop, REQUESTS_GRACE).await;
    if tokio::time::timeout(CLOSE_TIMEOUT, store.close())
        .await
        .is_err()
    {
        tracing::warn!("the database did not close in time");
    }
    served.map_err(|error| format!("server error: {error}"))
}

/// Everything that comes before serving: the configuration, the database and the address.
async fn start() -> Result<(TcpListener, AppState), String> {
    let config = Config::from_env().map_err(|error| error.to_string())?;
    let store = open_store(&config.database_url)
        .await
        .map_err(|error| format!("cannot open the database: {error}"))?;
    let fx = match &config.banxico_token {
        Some(token) => {
            let source = BanxicoFix::new(&config.banxico_url, token).map_err(|error| {
                format!("cannot set up the Banxico exchange-rate source: {error}")
            })?;
            tracing::info!("Banxico exchange-rate suggestions are on");
            Some(Arc::new(source) as Arc<dyn FxSource>)
        }
        None => {
            tracing::info!("GRIDFLOW_BANXICO_TOKEN is not set: exchange-rate suggestions are off");
            None
        }
    };
    let (setup, code_to_log) = server_gate(store.as_ref(), config.setup_code)
        .await
        .map_err(|error| format!("cannot read the database: {error}"))?;
    let listener = TcpListener::bind(config.bind)
        .await
        .map_err(|error| format!("cannot listen on {}: {error}", config.bind))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("cannot read the bound address: {error}"))?;
    tracing::info!(%address, "GridFlow API listening");
    if let Some(code) = code_to_log {
        // The only place that shows the code. A warning, so that it is seen with `RUST_LOG=warn`.
        tracing::warn!(
            "this server has no business yet; whoever creates it must type this setup code: {}",
            code.reveal()
        );
    }
    let clock = Arc::new(SystemClock);
    let state = AppState {
        store,
        fx,
        clock,
        render: RenderLimiter::default(),
        backup: BackupLimiter::default(),
        login: LoginLimiter::default(),
        trusted_proxies: config.trusted_proxies,
        setup,
    };
    Ok((listener, state))
}

/// Ends when the process is asked to stop: with Ctrl-C, or with SIGTERM, as Docker and systemd do.
async fn stop_signal() {
    tokio::select! {
        () = interrupted() => {}
        () = terminated() => {}
    }
    tracing::info!("shutting down");
}

async fn interrupted() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        tracing::error!(%error, "cannot listen for Ctrl-C; the server will not shut down on it");
        std::future::pending::<()>().await;
    }
}

#[cfg(unix)]
async fn terminated() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut signals) => {
            signals.recv().await;
        }
        Err(error) => {
            tracing::error!(%error, "cannot listen for SIGTERM; it will kill the server");
            std::future::pending::<()>().await;
        }
    }
}

/// Windows has no SIGTERM.
#[cfg(not(unix))]
async fn terminated() {
    std::future::pending::<()>().await;
}
