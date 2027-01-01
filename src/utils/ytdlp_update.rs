//! Reuse libs/ when present. Check for updates on boot and daily. Failure
//! should never prevent the server from serving cached media.
use std::process::Stdio;
use std::time::Duration;
use tokio::{process::Command, time};
use tracing::{info, warn};

use crate::{handlers::downloader::ensure_binaries, utils::BINARY_LOCK};

const UPDATE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(180);

async fn update_ytdlp() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let libs = ensure_binaries().await?;
    // Never echo subprocess output, which can contain proxy credentials.
    let status = Command::new(libs.youtube)
        .arg("--update")
        .env_remove("SNATCHR_API_TOKEN")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await?;
    if !status.success() {
        return Err("yt-dlp update failed".into());
    }
    info!("yt-dlp update check finished");
    Ok(())
}

pub async fn start_ytdlp_update_scheduler() {
    info!("yt-dlp update scheduler started");
    loop {
        // Skip a busy pass instead of starving new jobs behind an update.
        if let Ok(_guard) = BINARY_LOCK.try_write() {
            match time::timeout(UPDATE_TIMEOUT, update_ytdlp()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => warn!("yt-dlp update failed, check network and libs permissions"),
                Err(_) => warn!("yt-dlp update check timed out"),
            }
        } else {
            info!("Downloads in progress, skipping yt-dlp update");
        }
        time::sleep(UPDATE_EVERY).await;
    }
}
