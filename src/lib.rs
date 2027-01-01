use axum::{
    Router,
    routing::{get, post},
};
use std::sync::Arc;
use tokio::{net::TcpListener, sync::Semaphore};
use tokio_util::sync::CancellationToken;

mod config;
use config::Config;

mod routes;
use routes::download::download_handler;
use routes::files::serve_file;
use routes::health::health_check;
use routes::page::download_page;
use routes::{jobs, session};

mod handlers;
mod utils;
use utils::cleanup::start_cleanup_scheduler;
use utils::logger;
use utils::ytdlp_update::start_ytdlp_update_scheduler;

pub use utils::logger::init as init_logging;

/// All requests share a single admission limit, including requests from different clients.
#[derive(Clone)]
struct AppState {
    config: Arc<Config>,
    downloads: Arc<Semaphore>,
    sessions: Arc<session::Sessions>,
    jobs: Arc<jobs::Jobs>,
}

impl AppState {
    fn new(config: Config) -> Self {
        Self {
            sessions: Arc::default(),
            jobs: Arc::default(),
            downloads: Arc::new(Semaphore::new(config.max_concurrent_downloads)),
            config: Arc::new(config),
        }
    }
}

fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/download",
            post(download_handler).layer(axum::extract::DefaultBodyLimit::max(64 * 1024)),
        )
        .route("/jobs/{job_id}", get(jobs::status).delete(jobs::cancel))
        .route("/files/{video_id}/{filename}", get(serve_file))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            session::protect,
        ))
        .route("/", get(download_page))
        .route("/health", get(health_check))
        .route(
            "/session",
            get(session::status)
                .post(session::sign_in)
                .delete(session::sign_out),
        )
        .layer(axum::middleware::from_fn(logger::log_requests))
        .with_state(state)
}

/// Compatibility entry point for existing callers using an async runtime.
pub async fn run_server() {
    prepare_server()
        .expect("Invalid configuration")
        .await
        .expect("HTTP server failed");
}

/// Parse the environment before creating worker threads or launching tools.
pub fn prepare_server() -> std::io::Result<impl Future<Output = std::io::Result<()>>> {
    Ok(serve(Config::from_env()?))
}

async fn serve(mut config: Config) -> std::io::Result<()> {
    let listener = TcpListener::bind(config.address()).await.map_err(|error| {
        std::io::Error::new(
            error.kind(),
            format!("Could not bind HOST and PORT: {error}"),
        )
    })?;
    // Resolve an ephemeral port before creating public links or the banner.
    config.port = listener.local_addr()?.port();
    tokio::fs::create_dir_all(&config.download_dir)
        .await
        .map_err(|error| {
            std::io::Error::new(
                error.kind(),
                format!("Could not create DOWNLOAD_DIR: {error}"),
            )
        })?;

    // Print the styled startup banner only after the server is ready.
    logger::print_banner(&config);
    let state = AppState::new(config);
    let cleanup = tokio::spawn(start_cleanup_scheduler(state.config.clone()));
    let updater = state
        .config
        .ytdlp_auto_update
        .then(|| tokio::spawn(start_ytdlp_update_scheduler()));

    // SIGTERM is Docker's default stop signal. Stop accepting work immediately,
    // then let in-flight downloads and file responses drain for a bounded time.
    let shutdown = CancellationToken::new();
    let jobs = state.jobs.clone();
    let server = axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown.clone().cancelled_owned())
        .into_future();
    tokio::pin!(server);
    let result = tokio::select! {
        result = &mut server => Some(result),
        () = shutdown_signal() => {
            tracing::info!("Shutdown requested, draining active requests");
            shutdown.cancel();
            cleanup.abort();
            if let Some(task) = &updater { task.abort(); }
            tokio::time::timeout(std::time::Duration::from_secs(35), async {
                let result = server.await;
                jobs.drain().await;
                result
            }).await.ok()
        }
    };
    cleanup.abort();
    if let Some(task) = updater {
        task.abort();
    }
    jobs.abort_all();
    match result {
        Some(Ok(())) => tracing::info!("Server stopped"),
        Some(Err(error)) => return Err(error),
        None => tracing::warn!("Shutdown grace period elapsed"),
    }
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("Could not listen for SIGTERM");
        tokio::select! {
            _ = term.recv() => {},
            _ = tokio::signal::ctrl_c() => {},
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c()
        .await
        .expect("Could not listen for Ctrl+C");
}
