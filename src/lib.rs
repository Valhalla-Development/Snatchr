use axum::{
    Router,
    routing::{get, post},
};
use std::sync::Arc;
use tokio::{net::TcpListener, sync::Semaphore};

mod config;
use config::Config;

mod routes;
use routes::download::download_handler;
use routes::files::serve_file;
use routes::health::health_check;
use routes::page::download_page;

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
}

impl AppState {
    fn new(config: Config) -> Self {
        Self {
            downloads: Arc::new(Semaphore::new(config.max_concurrent_downloads)),
            config: Arc::new(config),
        }
    }
}

fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(download_page))
        .route("/health", get(health_check))
        .route("/download", post(download_handler))
        .route("/files/{video_id}/{filename}", get(serve_file))
        .layer(axum::middleware::from_fn(logger::log_requests))
        .with_state(state)
}

/// Start the Axum server and its maintenance tasks.
pub async fn run_server() {
    let config = Config::from_env();
    if let Err(message) = config.validate() {
        panic!("Invalid configuration: {message}");
    }

    let listener = TcpListener::bind(config.address())
        .await
        .expect("Could not bind the configured HOST and PORT");
    tokio::fs::create_dir_all(&config.download_dir)
        .await
        .expect("Could not create DOWNLOAD_DIR");

    // Print the styled startup banner only after the server is ready.
    logger::print_banner(&config);
    let app = router(AppState::new(config));
    tokio::spawn(start_cleanup_scheduler());
    tokio::spawn(start_ytdlp_update_scheduler());

    axum::serve(listener, app)
        .await
        .expect("HTTP server failed");
}
