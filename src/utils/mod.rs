/*
 * Module declaration for the utils.
 *
 * Contains cleanup, console logging, yt-dlp updates, and URL→cache-id helpers.
 */
pub mod cleanup;
pub mod destination;
pub(crate) use destination::check_destination;
pub mod logger;
pub mod video_id;
pub mod ytdlp_update;

/// File types published by the downloader and managed by cache cleanup.
pub(crate) fn is_media_file(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("mp4" | "m4a" | "mp3" | "opus" | "ogg" | "webm" | "wav" | "flac" | "aac")
    )
}

pub(crate) fn is_incomplete_media_file(path: &std::path::Path) -> bool {
    is_media_file(path)
        && path
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix('.')?.strip_suffix(".tmp"))
            .and_then(|name| name.rsplit_once('.'))
            .is_some_and(|(title, suffix)| {
                !title.is_empty()
                    && suffix.len() == 8
                    && suffix.bytes().all(|b| b.is_ascii_hexdigit())
            })
}

use std::path::Path;
use tokio::{fs, sync::Mutex};

/// Readers use installed binaries while only the updater may replace them.
pub(crate) static BINARY_LOCK: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

/// Bound lock memory independently of the number of distinct URLs. A collision
/// only serializes unrelated work. Cleanup skips any busy stripe for this pass.
pub(crate) fn cache_lock(id: &str) -> &'static Mutex<()> {
    use std::hash::{BuildHasher, RandomState};
    static HASHER: std::sync::LazyLock<RandomState> = std::sync::LazyLock::new(RandomState::new);
    static LOCKS: [Mutex<()>; 256] = [const { Mutex::const_new(()) }; 256];
    &LOCKS[HASHER.hash_one(id.to_ascii_lowercase()) as usize % LOCKS.len()]
}

pub(crate) fn safe_component(name: &str) -> bool {
    // Validate Windows device names and separators on all hosts so volumes
    // remain portable across native deployments and Docker.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
}

pub(crate) fn is_safe_id(id: &str) -> bool {
    safe_component(id) && !id.eq_ignore_ascii_case("cache")
}

pub(crate) fn is_public_media(path: &Path) -> bool {
    is_media_file(path)
        && path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(safe_component)
}

/// Touch without truncating. Never write through a symlink left in a volume.
pub(crate) async fn touch_access(dir: &Path) {
    let marker = dir.join(".last_accessed");
    let result: std::io::Result<()> = async {
        match fs::symlink_metadata(&marker).await {
            Ok(meta) if !meta.is_file() => Ok(()),
            Ok(meta) => {
                // Seeking can issue many range requests in a single second.
                if meta
                    .modified()?
                    .elapsed()
                    .is_ok_and(|age| age.as_secs() < 1)
                {
                    return Ok(());
                }
                let file = fs::OpenOptions::new().write(true).open(marker).await?;
                file.set_modified(std::time::SystemTime::now()).await
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(marker)
                    .await?;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(%error, "Failed to update access marker");
    }
}
