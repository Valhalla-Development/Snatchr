//! Expire managed downloads without racing publication or touching other
//! contents of a shared volume. Filesystem scans run on the blocking pool.
use crate::config::Config;
use crate::utils::{cache_lock, is_incomplete_media_file, is_public_media, is_safe_id};
use std::{
    fs, io,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tracing::{debug, error, info, warn};
use uuid::Uuid;

fn clean_entry(dir: &Path, cutoff: SystemTime) -> io::Result<usize> {
    let mut marker = None;
    let mut published = Vec::new();
    let mut stale = Vec::new();
    let mut mixed = false;
    let mut fresh = false;

    for child in fs::read_dir(dir)? {
        let path = child?.path();
        let meta = fs::symlink_metadata(&path)?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let expired = meta.modified()? < cutoff;

        // Only this job-specific naming pattern identifies a staging directory.
        // Never follow a symlink or recurse into an arbitrary user's directory.
        let stage = meta.is_dir()
            && name
                .strip_prefix(".partial-")
                .is_some_and(|suffix| Uuid::try_parse(suffix).is_ok());
        if stage || (meta.is_file() && is_incomplete_media_file(&path)) {
            if expired {
                stale.push((path, stage));
            } else {
                fresh = true;
            }
        } else if meta.is_file() && name == ".last_accessed" && meta.len() == 0 {
            marker = Some(path);
            fresh |= !expired;
        } else if meta.is_file() && is_public_media(&path) {
            published.push(path);
            fresh |= !expired;
        } else {
            mixed = true;
        }
    }

    let mut removed = 0;
    for (path, stage) in stale {
        if stage {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
        removed += 1;
    }

    // Legacy downloads acquire a marker on first reuse. A directory containing
    // media alone is indistinguishable from a user's personal media folder.
    if !mixed && !fresh {
        if let Some(marker) = marker {
            for path in published {
                fs::remove_file(path)?;
            }
            fs::remove_file(marker)?;
            removed += 1;
        }
        if removed > 0 {
            // A file added after the scan prevents removal instead of being lost.
            if let Err(error) = fs::remove_dir(dir)
                && error.kind() != io::ErrorKind::DirectoryNotEmpty
            {
                return Err(error);
            }
        }
    }
    Ok(removed)
}

fn cleanup_old_files(root: &Path, cutoff: SystemTime) -> io::Result<usize> {
    let mut removed = 0;
    for entry in fs::read_dir(root)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                warn!(%error, "Unreadable directory entry, skipping");
                continue;
            }
        };
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if !is_safe_id(&id) {
            continue;
        }
        let Ok(_guard) = cache_lock(&id).try_lock() else {
            continue;
        };
        let path = entry.path();
        if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        match clean_entry(&path, cutoff) {
            Ok(0) => {}
            Ok(count) => {
                info!(path = %path.display(), count, "Removed expired downloads");
                removed += count;
            }
            Err(error) => warn!(%error, "Could not clean a download directory"),
        }
    }
    Ok(removed)
}

pub async fn start_cleanup_scheduler(config: Arc<Config>) {
    if config.cleanup_after_minutes == 0 {
        info!("Automatic cleanup disabled");
        return;
    }
    let retention = Duration::from_secs(config.cleanup_after_minutes * 60);
    // Run an immediate pass, then space passes from completion so slow disks
    // never cause overlapping scans or catch-up bursts.
    let check_every_minutes = (config.cleanup_after_minutes / 4).clamp(1, 24 * 60);
    info!(
        expire_after_min = config.cleanup_after_minutes,
        check_every_min = check_every_minutes,
        "Cleanup scheduler started"
    );
    loop {
        let config = config.clone();
        if let Some(cutoff) = SystemTime::now().checked_sub(retention) {
            match tokio::task::spawn_blocking(move || {
                cleanup_old_files(Path::new(&config.download_dir), cutoff)
            })
            .await
            {
                Ok(Ok(0)) => debug!("Cleanup pass finished, nothing to remove"),
                Ok(Ok(removed)) => info!(removed, "Cleanup pass finished"),
                Ok(Err(error)) => error!(%error, "Scheduled cleanup failed"),
                Err(error) => error!(%error, "Cleanup worker failed"),
            }
        }
        tokio::time::sleep(Duration::from_secs(check_every_minutes * 60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::PathBuf, time::UNIX_EPOCH};

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("snatchr-test-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn media(&self, name: &str) -> PathBuf {
            let dir = self.0.join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("track.m4a"), b"audio").unwrap();
            fs::write(dir.join(".last_accessed"), b"").unwrap();
            dir
        }

        fn expire(&self) -> usize {
            cleanup_old_files(&self.0, SystemTime::now() + Duration::from_secs(60)).unwrap()
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn fresh_and_active_entries_survive_and_expired_media_is_removed() {
        let root = TestDirectory::new();
        let id = Uuid::new_v4().to_string();
        let dir = root.media(&id);
        assert_eq!(cleanup_old_files(&root.0, UNIX_EPOCH).unwrap(), 0);
        let guard = cache_lock(&id).blocking_lock();
        assert_eq!(root.expire(), 0);
        assert!(dir.join("track.m4a").is_file());
        drop(guard);
        assert_eq!(
            clean_entry(&dir, SystemTime::now() + Duration::from_secs(60)).unwrap(),
            1
        );
        assert!(!dir.exists());
    }

    #[test]
    fn protects_unmarked_mixed_and_reserved_directories_and_loose_files() {
        let root = TestDirectory::new();
        let reserved = root.media("cache");
        let mixed = root.media("my-media");
        fs::write(mixed.join("notes.txt"), b"notes").unwrap();
        let personal = root.media("personal");
        fs::remove_file(personal.join(".last_accessed")).unwrap();
        fs::write(root.0.join("unrelated.tmp"), b"work").unwrap();
        assert_eq!(root.expire(), 0);
        for dir in [mixed, reserved, personal] {
            assert!(dir.join("track.m4a").is_file());
        }
        assert!(root.0.join("unrelated.tmp").is_file());
    }

    #[test]
    fn recognizes_stale_partial_files_and_job_directories_only() {
        let root = TestDirectory::new();
        let dir = root.0.join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let stage = dir.join(format!(".partial-{}", Uuid::new_v4()));
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("media.mp4.part"), b"partial").unwrap();
        let temp = dir.join(".clip.12345678.tmp.mp4");
        fs::write(&temp, b"partial").unwrap();
        let personal = dir.join(".family.tmp.mp4");
        fs::write(&personal, b"preserve").unwrap();
        let other = dir.join(".partial-not-a-job");
        fs::create_dir(&other).unwrap();
        assert_eq!(cleanup_old_files(&root.0, UNIX_EPOCH).unwrap(), 0);
        assert_eq!(
            clean_entry(&dir, SystemTime::now() + Duration::from_secs(60)).unwrap(),
            2
        );
        assert!(!stage.exists() && !temp.exists());
        assert!(other.exists() && personal.exists());
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinks_at_both_levels() {
        use std::os::unix::fs::symlink;
        let root = TestDirectory::new();
        let outside = TestDirectory::new();
        let target = outside.media("video");
        fs::write(target.join(".clip.abcdef01.tmp.mp4"), b"preserve").unwrap();
        symlink(&target, root.0.join("link")).unwrap();
        let dir = root.media("local");
        symlink(&target, dir.join(format!(".partial-{}", Uuid::new_v4()))).unwrap();
        assert_eq!(root.expire(), 0);
        assert!(target.join(".clip.abcdef01.tmp.mp4").is_file());
        assert!(dir.join("track.m4a").is_file());
    }

    #[tokio::test]
    async fn zero_retention_stops_scheduler_without_a_scan() {
        let root = TestDirectory::new();
        let dir = root.media("local");
        let config = Config {
            download_dir: root.0.display().to_string(),
            cleanup_after_minutes: 0,
            ..Config::default()
        };
        start_cleanup_scheduler(Arc::new(config)).await;
        assert!(dir.exists());
    }
}
