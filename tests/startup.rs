//! Exercise configuration at the actual binary boundary with an isolated
//! environment. A rejected configuration must fail before any tool installation.
use std::{env, fs, process::Stdio, time::Duration};
use tokio::process::Command;
use uuid::Uuid;

#[tokio::test]
async fn invalid_settings_fail_before_startup_without_echoing_values() {
    let root = env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    for (key, bad) in [
        ("SNATCHR_API_TOKEN", "short value"),
        ("CLEANUP_AFTER_MINUTES", "-10"),
        ("PORT", "unknown"),
        ("ENABLE_WEB_UI", "invalid"),
        ("TIMEOUT_SECONDS", "0"),
        ("MAX_CONCURRENT_DOWNLOADS", "0"),
        ("EXTERNAL_URL", "https://user@example.test/"),
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_snatchr"));
        cmd.env_clear()
            .env("HOST", "127.0.0.1")
            .env("PORT", "0")
            .env("YTDLP_AUTO_UPDATE", "false")
            .env(key, bad)
            .current_dir(&root)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(5), cmd.output())
            .await
            .unwrap()
            .unwrap();
        assert!(!output.status.success(), "{key}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(key), "{key}");
        if bad.len() > 2 {
            assert!(!error.contains(bad), "{key}");
        }
        assert!(output.stdout.is_empty());
        assert!(!root.join("downloads").exists());
        assert!(!root.join("libs").exists());
    }
    fs::remove_dir(root).unwrap();
}
