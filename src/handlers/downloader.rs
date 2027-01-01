use crate::config::Config;
use crate::utils::video_id::CacheKey;
use crate::utils::{is_incomplete_media_file, is_media_file};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;
use tokio::sync::Mutex;
use uuid::Uuid;
use yt_dlp::Downloader;
use yt_dlp::client::deps::{Libraries, LibraryInstaller};
use yt_dlp::client::streams::selection::VideoSelection;
extern crate sanitize_filename;
use std::cell::RefCell;
use std::time::{Duration, Instant};
use tracing::{debug, error, info};

type DownloadError = Box<dyn std::error::Error + Send + Sync>;
const MIN_VALID_MEDIA_SIZE_BYTES: u64 = 1024;
// Browser-like UA so sites that challenge bare yt-dlp (e.g. TikTok) still work.
// Forwarded to extractors by our local yt-dlp fork.
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
     AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36";

/// Only directories created for this installation may be discarded on failure.
/// Existing binaries, configuration and other files under libs/ are never removed.
struct InstallDir(PathBuf);

impl Drop for InstallDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn publish_binary(
    staged: &Path,
    target: &Path,
    version_arg: &str,
) -> Result<(), DownloadError> {
    // The wrapper verifies release checksums when provided. Check that the
    // downloaded executable actually runs on this host before publishing it.
    let status = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new(staged)
            .arg(version_arg)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    )
    .await??;
    if !status.success() {
        return Err("Newly installed media tool failed its version check".into());
    }
    // Same filesystem as the destination, atomic and never overwrites a tool
    // supplied by an operator or a second process during the download.
    tokio::fs::hard_link(staged, target).await?;
    Ok(())
}

/// Install only missing tools. Interrupted downloads and bad archives stay
/// outside the live paths, so a later request can safely retry installation.
async fn ensure_binaries_in(dir: &Path) -> Result<Libraries, DownloadError> {
    static INSTALL_LOCK: Mutex<()> = Mutex::const_new(());
    let _guard = INSTALL_LOCK.lock().await;
    let libraries = Libraries::new(
        dir.join(yt_dlp::utils::find_executable("yt-dlp")),
        dir.join(yt_dlp::utils::find_executable("ffmpeg")),
    );
    let need_youtube = !tokio::fs::try_exists(&libraries.youtube).await?;
    let need_ffmpeg = !tokio::fs::try_exists(&libraries.ffmpeg).await?;
    if need_youtube || need_ffmpeg {
        tokio::fs::create_dir_all(dir).await?;
        let stage = dir.join(format!(".install-{}", Uuid::new_v4()));
        tokio::fs::create_dir(&stage).await?;
        let stage = InstallDir(stage);
        let installer = LibraryInstaller::new(stage.0.clone());
        if need_youtube {
            info!("Installing yt-dlp");
            let binary = installer.install_youtube(None).await?;
            publish_binary(&binary, &libraries.youtube, "--version").await?;
        }
        if need_ffmpeg {
            info!("Installing FFmpeg");
            let binary = installer.install_ffmpeg(None).await?;
            publish_binary(&binary, &libraries.ffmpeg, "-version").await?;
        }
    }
    Ok(libraries)
}

pub(crate) async fn ensure_binaries() -> Result<Libraries, DownloadError> {
    ensure_binaries_in(Path::new("libs")).await
}

/*
 * Initializes the multi-platform yt-dlp downloader.
 * Reuses existing yt-dlp and ffmpeg binaries, installing only missing binaries.
 * Returns a configured fetcher ready to download videos.
 */
pub fn init_yt_dlp() -> Result<Downloader, DownloadError> {
    let app_config = Config::from_env();
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        Ok(
            Downloader::builder(ensure_binaries().await?, &app_config.download_dir)
                .with_args(vec!["--no-playlist".to_string()])
                .with_timeout(Duration::from_secs(app_config.timeout_seconds))
                .with_max_concurrent_downloads(app_config.max_concurrent_downloads)
                .with_user_agent(BROWSER_USER_AGENT)
                .build()
                .await?,
        )
    })
}

/// True when a file is a finished cache entry (not an in-progress temp download).
fn is_final_cached_media(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    // In-progress downloads use hidden names like ".Title.abcd1234.tmp.mp4"
    is_media_file(path) && !name.starts_with('.')
}

/// Looks for reusable video or audio under downloads/{video_id}/.
/// Removes tiny/poisoned final files so the next download can replace them.
fn find_cached_media(download_dir: &Path, video_id: &str) -> Option<PathBuf> {
    let cache_dir = download_dir.join(video_id);
    if !cache_dir.is_dir() {
        return None;
    }

    let entries = std::fs::read_dir(&cache_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_final_cached_media(&path) {
            continue;
        }

        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.len() >= MIN_VALID_MEDIA_SIZE_BYTES => {
                return Some(path);
            }
            Ok(_) => {
                // Tiny files are usually error/anti-bot payloads — drop them.
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    None
}

/// Existing platform IDs remain readable while all new writes are scoped.
fn lookup(download_dir: &Path, key: &CacheKey) -> Option<PathBuf> {
    find_cached_media(download_dir, &key.id)
        .or_else(|| find_cached_media(download_dir, key.legacy.as_deref()?))
}

/// Drops leftover in-progress downloads in a video cache directory.
fn scrub_incomplete_downloads(cache_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_incomplete_media_file(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Publishes a completed download by renaming the temp file into place.
/// Rejects undersized outputs so they never become cache hits.
fn publish_completed_download(
    temp_path: &Path,
    final_path: &Path,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let size = std::fs::metadata(temp_path)?.len();
    if size < MIN_VALID_MEDIA_SIZE_BYTES {
        let _ = std::fs::remove_file(temp_path);
        return Err(format!("Downloaded file too small ({size} bytes), refusing to cache").into());
    }

    if final_path.exists() {
        std::fs::remove_file(final_path)?;
    }
    std::fs::rename(temp_path, final_path)?;
    Ok(final_path.to_path_buf())
}

/*
 * Downloads a video from the given URL and associates it with a job ID.
 * Measures download duration, logs progress and errors.
 * Creates job-specific directory, sanitizes filenames, and uses quality and codec config.
 * Returns the final path of the downloaded file and the duration taken.
 */
pub fn download_video(
    url: String,
    job_id: String,
) -> Result<(PathBuf, Duration), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let config = Config::from_env();

    info!(job = %job_id, url = %url, "Job started");

    // Check if download directory exists
    let download_dir = PathBuf::from(&config.download_dir);
    if !download_dir.exists() {
        error!(job = %job_id, dir = %download_dir.display(), "Download directory missing");
        return Err(format!(
            "Download directory does not exist: {}. Please create the directory or configure the DOWNLOAD_DIR environment variable.",
            download_dir.display()
        )
        .into());
    }

    // Fast path: parse the platform id from the URL and reuse a cached file
    // without initializing yt-dlp or fetching metadata.
    if let Some(key) = CacheKey::for_url(&url)
        && let Some(path) = lookup(&download_dir, &key)
    {
        let duration = start.elapsed();
        info!(
            job = %job_id,
            video = %key.id,
            path = %path.display(),
            took = format_args!("{:.2}s", duration.as_secs_f64()),
            "Cache hit, skipped metadata"
        );
        return Ok((path, duration));
    }

    let fetcher = init_yt_dlp().map_err(|e| {
        error!(job = %job_id, "yt-dlp initialization failed");
        e as Box<dyn std::error::Error>
    })?;

    // Create a runtime to run async video info fetching and downloading
    let rt = tokio::runtime::Runtime::new()?;

    // Store video_id
    let cached_video_id = RefCell::new(Option::<String>::None);

    let result = rt.block_on(async {
        info!(job = %job_id, "Fetching metadata");
        let video = fetcher.fetch_video_infos(url.clone()).await?;

        info!(job = %job_id, title = %video.title, "Metadata fetched");

        // Fallback cache check using yt-dlp's canonical id (covers short links
        // and URL shapes we couldn't parse up front).
        let key = CacheKey::for_metadata(&url, &video.id).ok_or("Invalid source ID")?;
        let video_id = &key.id;
        *cached_video_id.borrow_mut() = Some(video_id.clone());
        if let Some(path) = lookup(&download_dir, &key) {
            info!(
                job = %job_id,
                video = %video_id,
                path = %path.display(),
                "Cache hit after metadata"
            );
            return Ok(path);
        }

        // Cache miss — download into downloads/{video_id}/
        let cache_dir = download_dir.join(video_id);
        std::fs::create_dir_all(&cache_dir)?;
        scrub_incomplete_downloads(&cache_dir);
        debug!(job = %job_id, dir = %cache_dir.display(), "Cache directory created");

        // Helper function to clean the filename
        fn clean(filename: &str) -> String {
            filename
                .trim()
                .chars()
                .filter_map(|c| match c {
                    c if c.is_alphanumeric() => Some(c),
                    ' ' | '-' | '_' => Some('_'), // Normalize separators to underscores
                    _ => None,                    // Remove invalid characters
                })
                .collect::<String>()
                .chars()
                .fold(String::new(), |mut acc, c| {
                    // Prevent consecutive underscores
                    if c == '_' && acc.ends_with('_') {
                        acc
                    } else {
                        acc.push(c);
                        acc
                    }
                })
                .trim_matches('_') // Remove leading/trailing underscores
                .to_string()
        }

        // Sanitize filename to avoid illegal characters
        let clean_title = clean(&sanitize_filename::sanitize(&video.title));
        let clean_title = if clean_title.is_empty() {
            "video".to_string()
        } else {
            clean_title
        };
        // Audio-only sources need an audio format rather than the video pipeline.
        let audio_format = if video.formats.iter().any(|format| {
            let kind = format.format_type();
            kind.is_video() || kind.is_audio_and_video()
        }) {
            None
        } else {
            Some(
                video
                    .select_audio_format(config.audio_quality, config.audio_codec.clone())
                    .ok_or("No audio format available")?,
            )
        };
        let extension = match audio_format {
            Some(format) => format.download_info.ext.as_str(),
            None => "mp4",
        };
        if !is_media_file(&PathBuf::from(format!("media.{extension}"))) {
            return Err(format!("Unsupported audio file extension: {extension}").into());
        }

        // Preserve the selected container extension and hide partial files until publication.
        let job_suffix = job_id.get(..8).unwrap_or("download");
        let temp_relative = format!("{video_id}/.{clean_title}.{job_suffix}.tmp.{extension}");
        let final_relative = format!("{video_id}/{clean_title}.{extension}");
        let final_path = download_dir.join(&final_relative);

        info!(
            job = %job_id,
            video = %video_id,
            quality = ?config.video_quality,
            vcodec = ?config.video_codec,
            acodec = ?config.audio_codec,
            "Downloading"
        );

        // Download to a temp name, then rename into place only if it looks valid.
        let download_result = if let Some(format) = audio_format {
            // Let yt-dlp handle SoundCloud's HTTP/HLS streams and extractor headers.
            fetcher
                .download_format_with_ytdlp(
                    &url,
                    &format.format_id,
                    download_dir.join(&temp_relative),
                )
                .await
        } else {
            fetcher
                .download(&video, &temp_relative)
                .video_quality(config.video_quality)
                .video_codec(config.video_codec.clone())
                .audio_quality(config.audio_quality)
                .audio_codec(config.audio_codec.clone())
                .execute()
                .await
        };
        let temp_path = match download_result {
            Ok(path) => path,
            Err(e) => {
                let leftover = download_dir.join(&temp_relative);
                let _ = std::fs::remove_file(&leftover);
                return Err(e.into());
            }
        };

        let published = match publish_completed_download(&temp_path, &final_path) {
            Ok(path) => path,
            Err(e) => {
                let _ = std::fs::remove_file(&temp_path);
                return Err(e);
            }
        };

        Ok::<_, Box<dyn std::error::Error>>(published)
    });

    let duration = start.elapsed();

    // Log and return results based on success or failure
    match result {
        Ok(video_path) => {
            let video_id_borrowed = cached_video_id.borrow();
            let video_id_log = video_id_borrowed.as_deref().unwrap_or("unknown");
            info!(
                job = %job_id,
                video = %video_id_log,
                path = %video_path.display(),
                took = format_args!("{:.2}s", duration.as_secs_f64()),
                "Download complete"
            );
            Ok((video_path, duration))
        }
        Err(e) => {
            error!(
                job = %job_id,
                error = %e,
                took = format_args!("{:.2}s", duration.as_secs_f64()),
                "Download failed"
            );
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use uuid::Uuid;

    struct TempDownloadDir(PathBuf);

    impl TempDownloadDir {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("snatchr-youtube-test-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).expect("temporary download directory should be created");
            Self(path)
        }
    }

    impl Drop for TempDownloadDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn preserves_installed_binaries_and_configuration() {
        let dir = TempDownloadDir::new();
        let youtube = dir.0.join(yt_dlp::utils::find_executable("yt-dlp"));
        let ffmpeg = dir.0.join(yt_dlp::utils::find_executable("ffmpeg"));
        fs::write(&youtube, "local").unwrap();
        fs::write(&ffmpeg, "local").unwrap();
        fs::write(dir.0.join("yt-dlp.conf"), "local").unwrap();
        let libs = ensure_binaries_in(&dir.0).await.unwrap();
        assert_eq!(libs.youtube, youtube);
        assert_eq!(libs.ffmpeg, ffmpeg);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 3);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_broken_tools_and_never_replaces_an_existing_target() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDownloadDir::new();
        let staged = dir.0.join("tool");
        let target = dir.0.join("installed");
        fs::write(&staged, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(publish_binary(&staged, &target, "--version").await.is_err());
        assert!(!target.exists());

        fs::write(&staged, "#!/bin/sh\nexit 0\n").unwrap();
        fs::write(&target, "local").unwrap();
        assert!(publish_binary(&staged, &target, "--version").await.is_err());
        assert_eq!(fs::read_to_string(target).unwrap(), "local");
        publish_binary(&staged, &dir.0.join("new"), "--version")
            .await
            .unwrap();
        assert!(dir.0.join("new").is_file());
    }

    struct EnvVarGuard {
        key: &'static str,
        previous: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, value: impl AsRef<OsStr>) -> Self {
            let previous = std::env::var_os(key);

            // This ignored test must be run by itself with one test thread.
            unsafe {
                std::env::set_var(key, value);
            }

            Self { key, previous }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            unsafe {
                if let Some(previous) = &self.previous {
                    std::env::set_var(self.key, previous);
                } else {
                    std::env::remove_var(self.key);
                }
            }
        }
    }

    #[test]
    fn find_cached_media_ignores_incomplete_temp_files() {
        let download_dir = TempDownloadDir::new();
        let video_id = "abc123";
        let video_dir = download_dir.0.join(video_id);
        fs::create_dir_all(&video_dir).unwrap();

        fs::write(
            video_dir.join(".Title.job12345.tmp.mp4"),
            vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize * 10],
        )
        .unwrap();

        assert!(find_cached_media(&download_dir.0, video_id).is_none());

        let final_path = video_dir.join("Title.mp4");
        fs::write(&final_path, vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize]).unwrap();
        assert_eq!(
            find_cached_media(&download_dir.0, video_id),
            Some(final_path)
        );
    }

    #[test]
    fn audio_cache_ignores_and_scrubs_partial_files() {
        let download_dir = TempDownloadDir::new();
        let media_dir = download_dir.0.join("soundcloud-id");
        fs::create_dir_all(&media_dir).unwrap();
        let partial = media_dir.join(".Track.job12345.tmp.m4a");
        fs::write(&partial, vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize]).unwrap();
        assert!(find_cached_media(&download_dir.0, "soundcloud-id").is_none());

        let final_path = media_dir.join("Track.m4a");
        fs::write(&final_path, vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize]).unwrap();
        scrub_incomplete_downloads(&media_dir);
        assert!(!partial.exists());
        assert_eq!(
            find_cached_media(&download_dir.0, "soundcloud-id"),
            Some(final_path)
        );
    }

    #[test]
    fn publish_rejects_undersized_downloads() {
        let download_dir = TempDownloadDir::new();
        let temp = download_dir.0.join(".video.tmp.mp4");
        let final_path = download_dir.0.join("video.mp4");
        fs::write(&temp, b"tiny").unwrap();

        let err = publish_completed_download(&temp, &final_path).unwrap_err();
        assert!(err.to_string().contains("too small"));
        assert!(!temp.exists());
        assert!(!final_path.exists());
    }

    #[test]
    fn publish_renames_valid_download_into_place() {
        let download_dir = TempDownloadDir::new();
        let temp = download_dir.0.join(".video.tmp.mp4");
        let final_path = download_dir.0.join("video.mp4");
        fs::write(&temp, vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize]).unwrap();

        let published = publish_completed_download(&temp, &final_path).unwrap();
        assert_eq!(published, final_path);
        assert!(final_path.exists());
        assert!(!temp.exists());
    }

    #[test]
    fn cache_hit_from_url_skips_yt_dlp() {
        let download_dir = TempDownloadDir::new();
        let video_id = "dQw4w9WgXcQ";
        let video_dir = download_dir.0.join(video_id);
        fs::create_dir_all(&video_dir).expect("cache directory should be created");

        let cached_file = video_dir.join("cached.mp4");
        fs::write(
            &cached_file,
            vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize],
        )
        .expect("cached file should be written");

        let _download_dir = EnvVarGuard::set("DOWNLOAD_DIR", &download_dir.0);
        let (path, _duration) = download_video(
            format!("https://www.youtube.com/watch?v={video_id}"),
            "cache-hit-test".to_string(),
        )
        .expect("cached video should be returned without downloading");

        assert_eq!(path, cached_file);
    }

    // These tests mutate process-wide configuration, so run them serially.
    fn assert_live_download(platform: &str, default_url: &str, expected_audio: bool) {
        // Exercise the default relative-directory layout as well as absolute paths.
        let download_dir = if platform == "FACEBOOK" {
            let path = PathBuf::from(format!("snatchr-download-test-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            TempDownloadDir(path)
        } else {
            TempDownloadDir::new()
        };
        let _download_dir = EnvVarGuard::set("DOWNLOAD_DIR", &download_dir.0);
        let _video_quality = EnvVarGuard::set("VIDEO_QUALITY", "Low");
        let _video_codec = EnvVarGuard::set("VIDEO_CODEC", "avc1");
        let _audio_quality = EnvVarGuard::set("AUDIO_QUALITY", "Low");
        let _audio_codec = EnvVarGuard::set("AUDIO_CODEC", "any");
        let url = std::env::var(format!("SNATCHR_TEST_{platform}_URL"))
            .unwrap_or_else(|_| default_url.to_string());

        let (path, duration) = download_video(url.clone(), format!("{platform}-smoke-test"))
            .expect("Media should download successfully");
        assert!(path.starts_with(&download_dir.0));
        assert!(is_media_file(&path));
        assert!(fs::metadata(&path).unwrap().len() >= MIN_VALID_MEDIA_SIZE_BYTES);
        assert!(!duration.is_zero());
        if expected_audio {
            assert_ne!(path.extension().unwrap(), "mp4");
        } else {
            assert_eq!(path.extension().unwrap(), "mp4");
        }

        // Decode the media rather than accepting an error page with a media suffix.
        let decoded = std::process::Command::new("libs/ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&path)
            .args(["-t", "1", "-f", "null", "-"])
            .output()
            .expect("FFmpeg should validate downloaded media");
        assert!(decoded.status.success(), "Downloaded media should decode");
        if platform == "REDDIT" {
            let audio = std::process::Command::new("libs/ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(&path)
                .args(["-map", "0:a:0", "-t", "1", "-f", "null", "-"])
                .output()
                .expect("FFmpeg should validate Reddit audio");
            assert!(audio.status.success(), "Reddit audio should be preserved");
        }
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let (cached, _) = download_video(url, format!("{platform}-cache-test"))
            .expect("Completed media should be cached");
        assert_eq!(cached, path);
        assert_eq!(fs::metadata(&cached).unwrap().modified().unwrap(), modified);
    }

    #[test]
    #[ignore = "downloads a real YouTube video; run manually with one test thread"]
    fn downloads_real_youtube_video() {
        assert_live_download(
            "YOUTUBE",
            "https://www.youtube.com/watch?v=tCDvOQI3pco",
            false,
        );
    }

    #[test]
    #[ignore = "downloads a real TikTok video; run manually with one test thread"]
    fn downloads_real_tiktok_video() {
        assert_live_download(
            "TIKTOK",
            "https://www.tiktok.com/@rickastleyofficial/video/7593022588272561430",
            false,
        );
    }

    #[test]
    #[ignore = "downloads a real Instagram reel; run manually with one test thread"]
    fn downloads_real_instagram_video() {
        assert_live_download(
            "INSTAGRAM",
            "https://www.instagram.com/reel/Chunk8-jurw/",
            false,
        );
    }

    #[test]
    #[ignore = "downloads a real SoundCloud track; run manually with one test thread"]
    fn downloads_real_soundcloud_track() {
        assert_live_download(
            "SOUNDCLOUD",
            "https://soundcloud.com/ethmusic/lostin-powers-she-so-heavy",
            true,
        );
    }

    #[test]
    #[ignore = "downloads a real Facebook video; run manually with one test thread"]
    fn downloads_real_facebook_video() {
        assert_live_download(
            "FACEBOOK",
            "https://www.facebook.com/cnn/videos/10155529876156509/",
            false,
        );
    }

    #[test]
    #[ignore = "downloads a real X video; run manually with one test thread"]
    fn downloads_real_x_video() {
        assert_live_download(
            "X",
            "https://x.com/captainamerica/status/719944021058060289",
            false,
        );
    }

    #[test]
    #[ignore = "downloads a real Reddit video; run manually with one test thread"]
    fn downloads_real_reddit_video() {
        assert_live_download(
            "REDDIT",
            "https://www.reddit.com/r/videos/comments/6rrwyj/that_small_heart_attack/",
            false,
        );
    }

    #[test]
    #[ignore = "downloads a silent Reddit video; run manually with one test thread"]
    fn downloads_real_reddit_silent_video() {
        assert_live_download(
            "REDDIT_SILENT",
            "https://www.reddit.com/r/aww/comments/90bu6w/heat_index_was_110_degrees_so_we_offered_him_a/",
            false,
        );
    }
}
