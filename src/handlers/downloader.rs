use crate::config::Config;
use crate::utils::video_id::CacheKey;
use crate::utils::{
    BINARY_LOCK, cache_lock, check_destination, is_media_file, is_public_media, is_safe_id,
    safe_component, touch_access,
};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Mutex;
use tracing::{debug, error, info};
use uuid::Uuid;
use yt_dlp::Downloader;
use yt_dlp::client::deps::{Libraries, LibraryInstaller};
use yt_dlp::client::streams::selection::VideoSelection;
use yt_dlp::model::{
    Video,
    format::{Extension, Format, Protocol},
};

type DownloadError = Box<dyn std::error::Error + Send + Sync>;
const MIN_VALID_MEDIA_SIZE_BYTES: u64 = 1024;
// Browser-like UA so sites that challenge bare yt-dlp (e.g. TikTok) still work.
// Use the same identity for extraction and the fork’s direct HTTP downloads.
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
     AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36";

/// A job owns only its own randomly named staging directory. Failed or
/// cancelled work must never remove existing tools or another job's files.
struct StageDir(PathBuf);

impl StageDir {
    async fn new(parent: &Path, prefix: &str) -> std::io::Result<Self> {
        let path = parent.join(format!(".{prefix}-{}", Uuid::new_v4()));
        let mut builder = tokio::fs::DirBuilder::new();
        // Unpacked tools and in-progress streams are private to this process
        // even when the containing volume is readable by other accounts.
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&path).await?;
        Ok(Self(path))
    }
}

impl Drop for StageDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A failed or cancelled first attempt can leave an empty cache directory.
/// The non-recursive removal succeeds only if no files were published.
struct NewCacheDir<'a>(&'a Path);

impl Drop for NewCacheDir<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(self.0);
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
        media_command(staged).arg(version_arg).status(),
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
        let stage = StageDir::new(dir, "install").await?;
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

/// Read under the same per-ID lock as cleanup. Reject symlinks at both
/// levels and ignore tiny error payloads without modifying existing files.
async fn find_cached_media(root: &Path, id: &str) -> Result<Option<PathBuf>, DownloadError> {
    if !is_safe_id(id) {
        return Err("Invalid cache ID".into());
    }
    let dir = root.join(id);
    match tokio::fs::symlink_metadata(&dir).await {
        Ok(meta) if meta.is_dir() => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        _ => return Err("Invalid cache directory".into()),
    }
    let mut entries = tokio::fs::read_dir(&dir).await?;
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if is_public_media(&path)
            && let Ok(meta) = tokio::fs::symlink_metadata(&path).await
            && meta.is_file()
            && meta.len() >= MIN_VALID_MEDIA_SIZE_BYTES
        {
            touch_access(&dir).await;
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Reserve the cache directory before doing network work. Waiters reuse a
/// previous job's result. Never hold two stripes when changing IDs.
async fn reserve(
    root: &Path,
    key: &CacheKey,
) -> Result<(tokio::sync::MutexGuard<'static, ()>, Option<PathBuf>), DownloadError> {
    let guard = cache_lock(&key.id).lock().await;
    let path = find_cached_media(root, &key.id).await?;
    // Never let a legacy numeric ID shadow a provider-specific result.
    let Some(id) = key.legacy.as_deref().filter(|id| is_safe_id(id)) else {
        return Ok((guard, path));
    };
    if path.is_some()
        || !tokio::fs::symlink_metadata(root.join(id))
            .await
            .is_ok_and(|meta| meta.is_dir())
    {
        return Ok((guard, path));
    }

    drop(guard);
    {
        let legacy_guard = cache_lock(id).lock().await;
        if let Some(path) = find_cached_media(root, id).await? {
            return Ok((legacy_guard, Some(path)));
        }
    }
    // A concurrent job may have published while we checked the old location.
    let guard = cache_lock(&key.id).lock().await;
    let path = find_cached_media(root, &key.id).await?;
    Ok((guard, path))
}

/// Keep filenames portable and leave space for the extension and collision
/// suffix. Truncate at character boundaries even for long Unicode titles.
fn clean_title(title: &str) -> String {
    let mut stem = String::new();
    for c in title.chars() {
        if stem.len() + c.len_utf8() > 180 {
            break;
        }
        if c.is_alphanumeric() {
            stem.push(c);
        } else if matches!(c, ' ' | '-' | '_') && !stem.is_empty() && !stem.ends_with('_') {
            stem.push('_');
        }
    }
    let stem = stem.trim_end_matches('_');
    if safe_component(stem) {
        stem.into()
    } else {
        "video".into()
    }
}

/// Rename only complete regular files. Leave an existing file, including an
/// undersized one or a symlink, untouched when the title collides.
async fn publish_completed_download(
    temp: &Path,
    dir: &Path,
    stem: &str,
    extension: &str,
) -> Result<PathBuf, DownloadError> {
    let meta = tokio::fs::symlink_metadata(temp).await?;
    if !meta.is_file() || meta.len() < MIN_VALID_MEDIA_SIZE_BYTES {
        return Err("Downloaded file is missing or too small".into());
    }
    if !tokio::fs::symlink_metadata(dir).await?.is_dir() {
        return Err("Invalid cache directory".into());
    }
    let mut target = dir.join(format!("{stem}.{extension}"));
    match tokio::fs::symlink_metadata(&target).await {
        Ok(_) => target = dir.join(format!("{stem}_{}.{extension}", Uuid::new_v4())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    tokio::fs::rename(temp, &target).await?;
    touch_access(dir).await;
    Ok(target)
}

/// Own the child handle for the entire job. The wrapper's executor kills
/// on its internal timeout but not when the parent request is cancelled.
fn media_command(binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.env_remove("SNATCHR_API_TOKEN")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

fn yt_dlp_command(libraries: &Libraries) -> Command {
    let mut cmd = media_command(&libraries.youtube);
    // The fork's builder arguments only apply to downloads. Apply these
    // settings to extraction too, including watch URLs with playlist IDs.
    cmd.args([
        "--no-progress",
        "--no-playlist",
        "--playlist-end",
        "1",
        "--user-agent",
        BROWSER_USER_AGENT,
        "--ffmpeg-location",
    ])
    .arg(&libraries.ffmpeg);
    cmd
}

async fn metadata(libraries: &Libraries, url: &str) -> Result<Video, DownloadError> {
    use tokio::io::AsyncReadExt;
    const MAX_METADATA_BYTES: u64 = 32 * 1024 * 1024;
    let mut child = yt_dlp_command(libraries)
        .args(["--dump-single-json", "--", url])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .ok_or("Missing metadata stream")?
        .take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err("Source metadata is too large".into());
    }
    if !child.wait().await?.success() {
        return Err("Unable to read this media. Check the URL and source availability.".into());
    }
    let mut video: Video = tokio::task::spawn_blocking(move || serde_json::from_slice(&bytes))
        .await?
        .map_err(|_| "Unexpected metadata from yt-dlp")?;
    for format in &mut video.formats {
        format.video_id = Some(video.id.clone());
    }
    Ok(video)
}

fn needs_extractor(format: &Format) -> bool {
    format.download_info.cookies.is_some()
        || format.download_info.manifest_url.is_some()
        || format.storyboard_info.fragments.is_some()
        || format.protocol != Protocol::Https
}

/// Let yt-dlp retain extractor headers and handle HTTP/HLS audio, protected
/// CDNs and split DASH streams in their original extractor context.
async fn download_with_extractor(
    libraries: &Libraries,
    url: &str,
    format_id: &str,
    output: &Path,
) -> Result<(), DownloadError> {
    let mut cmd = yt_dlp_command(libraries);
    if format_id.contains('+') {
        cmd.args(["--merge-output-format", "mp4"]);
    }
    // -o uses percent-based templates. The configured directory is literal.
    let status = cmd
        .args(["--no-mtime", "-f", format_id, "-o"])
        .arg(output.to_string_lossy().replace('%', "%%"))
        .args(["--", url])
        .status()
        .await?;
    if !status.success() {
        return Err("yt-dlp could not download the selected format".into());
    }
    Ok(())
}

/// Download direct streams concurrently with the fork's HTTP fetcher. Merge
/// only separate tracks. FFmpeg may read local streams but cannot open remote
/// URLs embedded in an untrusted input file.
async fn download_direct(
    config: &Config,
    libraries: &Libraries,
    video: &Format,
    audio: Option<&Format>,
    stage: &Path,
    output: &Path,
) -> Result<(), DownloadError> {
    let fetcher = Downloader::builder(libraries.clone(), stage)
        .with_user_agent(BROWSER_USER_AGENT)
        .with_timeout(Duration::from_secs(config.timeout_seconds))
        .with_max_concurrent_downloads(config.max_concurrent_downloads)
        .build()
        .await?;
    let Some(audio) = audio else {
        fetcher.download_format_to_path(video, output).await?;
        return Ok(());
    };
    let video_path = stage.join(format!("video.{}", video.download_info.ext.as_str()));
    let audio_ext = audio.download_info.ext.as_str();
    let audio_path = stage.join(format!("audio.{audio_ext}"));
    tokio::try_join!(
        fetcher.download_format_to_path(video, &video_path),
        fetcher.download_format_to_path(audio, &audio_path)
    )?;
    // Preserve the fork's MP4 mux policy for separate audio streams.
    let codec = if matches!(audio_ext, "m4a" | "aac") {
        "copy"
    } else {
        "aac"
    };
    let status = media_command(&libraries.ffmpeg)
        .args(["-nostdin", "-protocol_whitelist", "file", "-i"])
        .arg(&audio_path)
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(&video_path)
        .args([
            "-map",
            "0:a",
            "-map",
            "1:v",
            "-c:v",
            "copy",
            "-c:a",
            codec,
            "-movflags",
            "+faststart",
        ])
        .arg(output)
        .status()
        .await?;
    if !status.success() {
        return Err("FFmpeg could not merge the selected streams".into());
    }
    Ok(())
}

async fn save_media(
    config: &Config,
    libraries: &Libraries,
    url: &str,
    video: &Video,
    dir: &Path,
) -> Result<PathBuf, DownloadError> {
    let picture = video.select_video_format(config.video_quality, config.video_codec.clone());
    let mut audio = if picture.is_some_and(|v| v.format_type().is_audio_and_video()) {
        None
    } else {
        video.select_audio_format(config.audio_quality, config.audio_codec.clone())
    };
    if picture.is_none() && audio.is_none() {
        // The generic extractor sometimes omits acodec on direct M4A links.
        // Only fall back to unambiguous audio containers with a source URL.
        audio = video.formats.iter().find(|track| {
            track.download_info.url.is_some()
                && matches!(
                    track.download_info.ext,
                    Extension::M4A
                        | Extension::Mp3
                        | Extension::Aac
                        | Extension::Wav
                        | Extension::Flac
                )
        });
    }
    let extension = match (picture, audio) {
        (None, None) => return Err("No compatible media format available".into()),
        (None, Some(track)) => track.download_info.ext.as_str(),
        (Some(_), _) => "mp4",
    };
    if !is_media_file(Path::new(&format!("media.{extension}"))) {
        return Err("Unsupported audio file extension".into());
    }
    for format in [picture, audio].into_iter().flatten() {
        if let Some(target) = &format.download_info.url {
            check_destination(target, config.allow_private_networks).await?;
        }
    }
    let _new_dir = match tokio::fs::create_dir(dir).await {
        Ok(()) => Some(NewCacheDir(dir)),
        Err(e)
            if e.kind() == std::io::ErrorKind::AlreadyExists
                && tokio::fs::symlink_metadata(dir).await?.is_dir() =>
        {
            None
        }
        Err(e) => return Err(e.into()),
    };
    // Isolate wrapper fragments, FFmpeg inputs and partial results. Dropping
    // the job only removes its own staging directory, even after a timeout.
    let stage = StageDir::new(dir, "partial").await?;
    let output = stage.0.join(format!("media.{extension}"));
    match (picture, audio) {
        (Some(v), a) if !needs_extractor(v) && !a.is_some_and(needs_extractor) => {
            download_direct(config, libraries, v, a, &stage.0, &output).await?;
        }
        (Some(v), Some(a)) => {
            let format_id = format!("{}+{}", v.format_id, a.format_id);
            download_with_extractor(libraries, url, &format_id, &output).await?;
        }
        (Some(track), None) | (None, Some(track)) => {
            download_with_extractor(libraries, url, &track.format_id, &output).await?;
        }
        (None, None) => return Err("No compatible media format available".into()),
    }
    publish_completed_download(&output, dir, &clean_title(&video.title), extension).await
}

async fn run_download(
    config: &Config,
    url: &str,
    job_id: &str,
) -> Result<(PathBuf, bool), DownloadError> {
    let root = Path::new(&config.download_dir);
    // A cache hit works offline and never initializes either external tool.
    let reservation = if let Some(key) = CacheKey::for_url(url) {
        let (guard, hit) = reserve(root, &key).await?;
        if let Some(path) = hit {
            info!(job = job_id, video = %key.id, "Cache hit, skipped metadata");
            return Ok((path, true));
        }
        Some((key.id, guard))
    } else {
        None
    };
    check_destination(url, config.allow_private_networks).await?;
    info!(job = job_id, "Fetching metadata");
    let (libraries, video) = {
        let _binary_guard = BINARY_LOCK.read().await;
        let libraries = ensure_binaries().await?;
        let video = metadata(&libraries, url).await?;
        (libraries, video)
    };
    let key = CacheKey::for_metadata(url, &video.id).ok_or("Invalid source ID")?;
    debug!(job = job_id, video = %key.id, "Metadata fetched");

    // Short links can resolve to a different canonical ID. Release the
    // original lock before acquiring another, including the binary lock.
    let _guard = match reservation {
        Some((id, guard)) if id == key.id => guard,
        other => {
            drop(other);
            let (guard, hit) = reserve(root, &key).await?;
            if let Some(path) = hit {
                info!(job = job_id, video = %key.id, "Cache hit after metadata");
                return Ok((path, true));
            }
            guard
        }
    };
    info!(
        job = job_id, video = %key.id, quality = ?config.video_quality,
        vcodec = ?config.video_codec, acodec = ?config.audio_codec, "Downloading"
    );
    let _binary_guard = BINARY_LOCK.read().await;
    let path = save_media(config, &libraries, url, &video, &root.join(&key.id)).await?;
    Ok((path, false))
}

/// The request deadline owns this future. Cancellation drops active child
/// handles, directory guards and the cache lock on the server runtime.
pub async fn download_video(
    config: &Config,
    url: String,
    job_id: String,
) -> Result<(PathBuf, bool), DownloadError> {
    let start = Instant::now();
    info!(job = %job_id, "Job started");
    let result = run_download(config, &url, &job_id).await;
    let elapsed = start.elapsed().as_millis();
    match &result {
        Ok((path, cached)) => info!(
            job = %job_id, cached, path = %path.display(), took_ms = elapsed, "Download complete"
        ),
        // Extractor and HTTP errors can contain signed URLs. Only log
        // operational context here; the public handler selects safe wording.
        Err(_) => error!(job = %job_id, took_ms = elapsed, "Download failed"),
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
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

    #[tokio::test]
    async fn find_cached_media_ignores_incomplete_temp_files() {
        let download_dir = TempDownloadDir::new();
        let video_id = "abc123";
        let video_dir = download_dir.0.join(video_id);
        fs::create_dir_all(&video_dir).unwrap();

        fs::write(
            video_dir.join(".Title.job12345.tmp.mp4"),
            vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize * 10],
        )
        .unwrap();

        assert!(
            find_cached_media(&download_dir.0, video_id)
                .await
                .unwrap()
                .is_none()
        );

        let final_path = video_dir.join("Title.mp4");
        fs::write(&final_path, vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize]).unwrap();
        assert_eq!(
            find_cached_media(&download_dir.0, video_id).await.unwrap(),
            Some(final_path)
        );
    }

    #[tokio::test]
    async fn audio_cache_ignores_other_jobs_partial_files() {
        let download_dir = TempDownloadDir::new();
        let media_dir = download_dir.0.join("soundcloud-id");
        fs::create_dir_all(&media_dir).unwrap();
        let partial = media_dir.join(".Track.job12345.tmp.m4a");
        fs::write(&partial, vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize]).unwrap();
        assert!(
            find_cached_media(&download_dir.0, "soundcloud-id")
                .await
                .unwrap()
                .is_none()
        );

        let final_path = media_dir.join("Track.m4a");
        fs::write(&final_path, vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize]).unwrap();
        assert!(partial.exists());
        assert_eq!(
            find_cached_media(&download_dir.0, "soundcloud-id")
                .await
                .unwrap(),
            Some(final_path)
        );
    }

    #[tokio::test]
    async fn publish_rejects_undersized_downloads() {
        let download_dir = TempDownloadDir::new();
        let stage = StageDir::new(&download_dir.0, "partial").await.unwrap();
        let temp = stage.0.join(".video.tmp.mp4");
        let final_path = download_dir.0.join("video.mp4");
        fs::write(&temp, b"tiny").unwrap();

        let err = publish_completed_download(&temp, &download_dir.0, "video", "mp4")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("too small"));
        drop(stage);
        assert!(!temp.exists());
        assert!(!final_path.exists());
    }

    #[tokio::test]
    async fn publish_renames_valid_download_into_place() {
        let download_dir = TempDownloadDir::new();
        let stage = StageDir::new(&download_dir.0, "partial").await.unwrap();
        let temp = stage.0.join(".video.tmp.mp4");
        let final_path = download_dir.0.join("video.mp4");
        fs::write(&temp, vec![0_u8; MIN_VALID_MEDIA_SIZE_BYTES as usize]).unwrap();

        let published = publish_completed_download(&temp, &download_dir.0, "video", "mp4")
            .await
            .unwrap();
        assert_eq!(published, final_path);
        assert!(final_path.exists());
        assert!(!temp.exists());
    }

    #[tokio::test]
    async fn cache_hit_from_url_skips_yt_dlp() {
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

        let config = Config {
            download_dir: download_dir.0.display().to_string(),
            ..Config::default()
        };
        let (path, cached) = download_video(
            &config,
            format!("https://www.youtube.com/watch?v={video_id}"),
            "cache-hit-test".to_string(),
        )
        .await
        .expect("cached video should be returned without downloading");
        assert!(cached);
        assert!(video_dir.join(".last_accessed").is_file());

        assert_eq!(path, cached_file);
    }

    #[tokio::test]
    async fn prefers_an_exact_source_when_legacy_and_scoped_entries_coexist() {
        let root = TempDownloadDir::new();
        let key = CacheKey::for_url("https://vimeo.com/123").unwrap();
        for name in ["123", &key.id] {
            let dir = root.0.join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("clip.mp4"), vec![1; 2048]).unwrap();
        }
        let (_guard, result) = reserve(&root.0, &key).await.unwrap();
        assert_eq!(result.unwrap(), root.0.join(&key.id).join("clip.mp4"));
        assert!(!root.0.join("123/.last_accessed").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stages_media_and_tools_in_private_directories() {
        use std::os::unix::fs::PermissionsExt;
        let root = TempDownloadDir::new();
        for kind in ["install", "partial"] {
            let stage = StageDir::new(&root.0, kind).await.unwrap();
            let permissions = fs::metadata(&stage.0).unwrap().permissions();
            assert_eq!(permissions.mode() & 0o077, 0);
        }
    }

    #[test]
    fn normalizes_long_titles_without_breaking_unicode_or_creating_device_names() {
        assert_eq!(clean_title(" .. "), "video");
        assert_eq!(clean_title("CON"), "video");
        assert_eq!(clean_title("../A:B?*<>/C\\D"), "ABCD");
        assert_eq!(clean_title("... | /🌀"), "video");
        assert_eq!(clean_title(" A - b___c "), "A_b_c");
        let title = clean_title(&"東京".repeat(70));
        assert!(title.len() <= 180);
        assert!(title.starts_with("東京"));
        assert!(safe_component(&title));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinked_directories_and_ignores_symlinked_files() {
        use std::os::unix::fs::symlink;
        let root = TempDownloadDir::new();
        let other = TempDownloadDir::new();
        fs::write(other.0.join("clip.mp4"), vec![1; 1024]).unwrap();
        symlink(&other.0, root.0.join("linked")).unwrap();
        assert!(find_cached_media(&root.0, "linked").await.is_err());
        assert!(find_cached_media(&root.0, "../invalid").await.is_err());
        let cache = root.0.join("normal");
        fs::create_dir(&cache).unwrap();
        let link = cache.join("clip.mp4");
        symlink(other.0.join("clip.mp4"), &link).unwrap();
        assert!(
            find_cached_media(&root.0, "normal")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            publish_completed_download(&link, &cache, "clip", "mp4")
                .await
                .is_err()
        );

        let stage = StageDir::new(&cache, "partial").await.unwrap();
        let temp = stage.0.join("media.mp4");
        fs::write(&temp, vec![2; 1024]).unwrap();
        let saved = publish_completed_download(&temp, &cache, "clip", "mp4")
            .await
            .unwrap();
        assert_ne!(saved, link);
        assert_eq!(fs::read(link).unwrap(), vec![1; 1024]);
        assert!(!other.0.join(".last_accessed").exists());
    }

    #[tokio::test]
    async fn concurrent_request_waits_for_existing_writer_then_reuses_publication() {
        let root = TempDownloadDir::new();
        let url = "https://youtu.be/dQw4w9WgXcQ";
        let key = CacheKey::for_url(url).unwrap();
        let (guard, hit) = reserve(&root.0, &key).await.unwrap();
        assert!(hit.is_none());
        let config = Config {
            download_dir: root.0.display().to_string(),
            ..Config::default()
        };
        let second = download_video(&config, url.into(), "waiter".into());
        tokio::pin!(second);
        assert!(
            tokio::time::timeout(Duration::from_millis(25), &mut second)
                .await
                .is_err()
        );
        let cache = root.0.join(&key.id);
        fs::create_dir(&cache).unwrap();
        let file = cache.join("video.mp4");
        fs::write(&file, vec![1; 1024]).unwrap();
        drop(guard);
        let result = tokio::time::timeout(Duration::from_secs(2), second)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result, (file, true));
    }

    #[cfg(unix)]
    fn mock_tools(dir: &Path, body: &str) -> Libraries {
        use std::os::unix::fs::PermissionsExt;
        let tool = dir.join("yt-dlp");
        fs::write(&tool, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
        Libraries::new(tool, dir.join("ffmpeg"))
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn audio_extraction_and_publication_use_one_item_and_preserve_format() {
        let root = TempDownloadDir::new();
        let libraries = mock_tools(
            &root.0,
            r#"
case " $* " in
    *" --no-playlist "*) ;;
    *) exit 1 ;;
esac
case " $* " in
    *" --dump-single-json "*)
        printf '%s' '{"id":"123","title":"A track","extractor":"test","extractor_key":"Test","_version":{"version":"1","repository":"test"},"formats":[{"format_id":"audio","format":"audio","acodec":"mp4a","ext":"m4a","http_headers":{}}]}'
        ;;
    *" -f audio "*)
        while [ "$1" != "-o" ]; do shift; done
        dd if=/dev/zero of="$2" bs=1024 count=2 2>/dev/null
        ;;
    *) exit 1 ;;
esac
"#,
        );
        let url = "https://media.example.org/song";
        let video = metadata(&libraries, url).await.unwrap();
        assert_eq!(video.formats[0].video_id.as_deref(), Some("123"));
        let dir = root.0.join("cache-entry");
        let file = save_media(&Config::default(), &libraries, url, &video, &dir)
            .await
            .unwrap();
        assert_eq!(file, dir.join("A_track.m4a"));
        assert_eq!(fs::metadata(file).unwrap().len(), 2048);
        assert!(dir.join(".last_accessed").is_file());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failed_media_jobs_only_discard_their_own_files() {
        let root = TempDownloadDir::new();
        let libraries = mock_tools(
            &root.0,
            r#"
while [ "$1" != "-o" ]; do shift; done
printf 'fragment' > "$2.part"
exit 1
"#,
        );
        let video: Video = serde_json::from_value(serde_json::json!({
            "id": "item", "title": "title", "extractor": "test", "extractor_key": "Test",
            "_version": {"version": "1", "repository": "test"},
            "formats": [{"format_id": "audio", "format": "audio", "acodec": "mp4a", "ext": "m4a", "http_headers": {}}]
        })).unwrap();
        let url = "https://media.example.org/item";
        let dir = root.0.join("entry");
        let config = Config::default();
        assert!(
            save_media(&config, &libraries, url, &video, &dir)
                .await
                .is_err()
        );
        assert!(!dir.exists());

        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("notes.txt"), "keep").unwrap();
        assert!(
            save_media(&config, &libraries, url, &video, &dir)
                .await
                .is_err()
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(dir.join("notes.txt")).unwrap(), "keep");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancellation_stops_an_active_extractor() {
        let root = TempDownloadDir::new();
        let libs = mock_tools(
            &root.0,
            r#"
printf 'started' > "$0.started"
sleep 0.4
printf 'finished' > "$0.finished"
"#,
        );
        let job = tokio::spawn(async move { metadata(&libs, "https://media.example.org/a").await });
        tokio::time::timeout(Duration::from_secs(3), async {
            while !root.0.join("yt-dlp.started").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        job.abort();
        assert!(job.await.unwrap_err().is_cancelled());
        tokio::time::sleep(Duration::from_millis(550)).await;
        assert!(!root.0.join("yt-dlp.finished").exists());
    }

    async fn assert_live_download(platform: &str, default_url: &str, expected_audio: bool) {
        // Exercise the default relative-directory layout as well as absolute paths.
        let download_dir = if platform == "FACEBOOK" {
            let path = PathBuf::from(format!("snatchr-download-test-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            TempDownloadDir(path)
        } else {
            TempDownloadDir::new()
        };
        let config = Config {
            download_dir: download_dir.0.display().to_string(),
            video_quality: yt_dlp::model::VideoQuality::Low,
            video_codec: yt_dlp::model::VideoCodecPreference::AVC1,
            audio_quality: yt_dlp::model::AudioQuality::Low,
            audio_codec: yt_dlp::model::AudioCodecPreference::Any,
            ..Config::default()
        };
        let url = std::env::var(format!("SNATCHR_TEST_{platform}_URL"))
            .unwrap_or_else(|_| default_url.to_string());

        let (path, cached) = download_video(&config, url.clone(), format!("{platform}-smoke-test"))
            .await
            .expect("Media should download successfully");
        assert!(path.starts_with(&download_dir.0));
        assert!(is_media_file(&path));
        assert!(fs::metadata(&path).unwrap().len() >= MIN_VALID_MEDIA_SIZE_BYTES);
        assert!(!cached);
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
        let (cached, hit) = download_video(&config, url, format!("{platform}-cache-test"))
            .await
            .expect("Completed media should be cached");
        assert!(hit);
        assert_eq!(cached, path);
        assert_eq!(fs::metadata(&cached).unwrap().modified().unwrap(), modified);
    }

    #[tokio::test]
    #[ignore = "downloads a real YouTube video"]
    async fn downloads_real_youtube_video() {
        assert_live_download(
            "YOUTUBE",
            "https://www.youtube.com/watch?v=tCDvOQI3pco",
            false,
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "downloads a real TikTok video"]
    async fn downloads_real_tiktok_video() {
        assert_live_download(
            "TIKTOK",
            "https://www.tiktok.com/@rickastleyofficial/video/7593022588272561430",
            false,
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "downloads a real Instagram reel"]
    async fn downloads_real_instagram_video() {
        assert_live_download(
            "INSTAGRAM",
            "https://www.instagram.com/reel/Chunk8-jurw/",
            false,
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "downloads a real SoundCloud track"]
    async fn downloads_real_soundcloud_track() {
        assert_live_download(
            "SOUNDCLOUD",
            "https://soundcloud.com/ethmusic/lostin-powers-she-so-heavy",
            true,
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "downloads a real Facebook video"]
    async fn downloads_real_facebook_video() {
        assert_live_download(
            "FACEBOOK",
            "https://www.facebook.com/cnn/videos/10155529876156509/",
            false,
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "downloads a real X video"]
    async fn downloads_real_x_video() {
        assert_live_download(
            "X",
            "https://x.com/captainamerica/status/719944021058060289",
            false,
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "downloads a real Reddit video"]
    async fn downloads_real_reddit_video() {
        assert_live_download(
            "REDDIT",
            "https://www.reddit.com/r/videos/comments/6rrwyj/that_small_heart_attack/",
            false,
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "downloads a silent Reddit video"]
    async fn downloads_real_reddit_silent_video() {
        assert_live_download(
            "REDDIT_SILENT",
            "https://www.reddit.com/r/aww/comments/90bu6w/heat_index_was_110_degrees_so_we_offered_him_a/",
            false,
        ).await;
    }
}
