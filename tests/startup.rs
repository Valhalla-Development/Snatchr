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

/// Boot the binary with a failing updater and real stale files. Its HTTP API
/// must remain usable, and the update process must not inherit the bearer token.
#[cfg(unix)]
#[tokio::test]
async fn maintenance_is_isolated_and_preserves_an_available_cache() {
    use std::{os::unix::fs::PermissionsExt, time::UNIX_EPOCH};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    async fn get(port: u16, path: &str) -> String {
        let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        socket
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut data = String::new();
        socket.read_to_string(&mut data).await.unwrap();
        data
    }

    let root = env::temp_dir().join(format!("snatchr-boot-{}", Uuid::new_v4()));
    let stale = root.join("downloads/expired");
    let fresh = root.join("downloads/fresh");
    let tools = root.join("libs");
    for dir in [&stale, &fresh, &tools] {
        fs::create_dir_all(dir).unwrap();
    }
    for name in [".last_accessed", "media.mp4"] {
        fs::File::create(stale.join(name))
            .unwrap()
            .set_modified(UNIX_EPOCH)
            .unwrap();
        fs::write(fresh.join(name), []).unwrap();
    }

    let updater = tools.join("yt-dlp");
    fs::write(
        &updater,
        r#"#!/bin/sh
[ "$1" = "--update" ] || exit 2
[ -z "${SNATCHR_API_TOKEN+x}" ] || exit 3
echo called >> updates
echo private-updater-diagnostics >&2
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(&updater, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(tools.join("ffmpeg"), []).unwrap();

    let token = Uuid::new_v4().to_string();
    let mut server = Command::new(env!("CARGO_BIN_EXE_snatchr"))
        .env_clear()
        .env("HOST", "127.0.0.1")
        .env("PORT", "0")
        .env("ENABLE_WEB_UI", "false")
        .env("SNATCHR_API_TOKEN", &token)
        .env("YTDLP_AUTO_UPDATE", "true")
        .env("CLEANUP_AFTER_MINUTES", "1")
        .current_dir(&root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    tokio::time::timeout(Duration::from_secs(10), async {
        let mut logs = BufReader::new(server.stdout.take().unwrap()).lines();
        let mut port = None;
        let mut update_failed = false;
        let mut cleanup_finished = false;
        while !update_failed || !cleanup_finished {
            let line = logs
                .next_line()
                .await
                .unwrap()
                .expect("server exited early");
            assert!(!line.contains(&token));
            assert!(!line.contains("private-updater-diagnostics"));
            if let Some((_, value)) = line.split_once("http://127.0.0.1:") {
                port = value.parse().ok();
            }
            update_failed |= line.contains("yt-dlp update failed");
            cleanup_finished |= line.contains("Cleanup pass finished");
        }
        assert_eq!(
            fs::read_to_string(root.join("updates")).unwrap(),
            "called\n"
        );
        assert!(!stale.exists());
        assert!(fresh.join("media.mp4").exists());
        let port = port.expect("expected a resolved port in the banner");
        assert!(get(port, "/health").await.starts_with("HTTP/1.1 200"));
        assert!(get(port, "/").await.contains("API-only mode"));
        assert!(
            get(port, "/files/fresh/media.mp4")
                .await
                .starts_with("HTTP/1.1 401")
        );
        assert!(get(port, "/jobs/unknown").await.starts_with("HTTP/1.1 401"));
    })
    .await
    .expect("maintenance did not finish");

    server.kill().await.unwrap();
    fs::remove_dir_all(root).unwrap();
}
