//! Opt-in entry-point test with real tools and a loopback-only source.
//! Run with cargo test --locked --test local_media -- --ignored
#![cfg(unix)]

use axum::Router;
use serde_json::{Value, json};
use std::{env, fs, os::unix::fs::symlink, path::PathBuf, time::Duration};
use tokio::{net::TcpListener, process::Command};
use tower_http::services::ServeFile;
use uuid::Uuid;

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tool(name: &str) -> PathBuf {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|file| file.is_file())
        .unwrap_or_else(|| panic!("Install {name} on PATH to run this test"))
}

async fn post(base: &str, url: &str) -> Value {
    let output = Command::new("curl")
        .args(["--disable", "--noproxy", "*", "-fsS", "--max-time", "35"])
        .args(["-H", "Content-Type: application/json", "--data"])
        .arg(json!({"url": url}).to_string())
        .arg(format!("{base}/download"))
        .output()
        .await
        .unwrap();
    assert!(output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["success"], true, "{response}");
    response
}

#[tokio::test]
#[ignore = "requires FFmpeg, yt-dlp and curl on PATH"]
async fn local_video_download_stream_and_offline_cache() {
    let path = env::temp_dir().join(format!("snatchr-test-{}", Uuid::new_v4()));
    fs::create_dir(&path).unwrap();
    let workspace = Workspace(path);
    let dir = &workspace.0;
    fs::create_dir(dir.join("libs")).unwrap();
    for name in ["yt-dlp", "ffmpeg"] {
        symlink(tool(name), dir.join("libs").join(name)).unwrap();
    }

    let clip = dir.join("sample.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x120:rate=5",
            "-frames:v",
            "5",
            "-c:v",
            "mpeg4",
        ])
        .arg(&clip)
        .status()
        .await
        .unwrap();
    assert!(status.success());

    let source = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/sample.mp4", source.local_addr().unwrap());
    let source_server = tokio::spawn(async move {
        let router = Router::new().route_service("/sample.mp4", ServeFile::new(clip));
        axum::serve(source, router).await.unwrap();
    });

    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let base = format!("http://127.0.0.1:{port}");
    // Keep tool configuration, cache and downloads independent from the host.
    let mut app = Command::new(env!("CARGO_BIN_EXE_snatchr"))
        .current_dir(dir)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap())
        .env("HOME", dir)
        .env("HOST", "127.0.0.1")
        .env("PORT", port.to_string())
        .env("DOWNLOAD_DIR", "./downloads")
        .env("ALLOW_PRIVATE_NETWORKS", "true")
        .env("YTDLP_AUTO_UPDATE", "false")
        .env("CLEANUP_AFTER_MINUTES", "0")
        .env("TIMEOUT_SECONDS", "30")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
        {
            assert!(app.try_wait().unwrap().is_none());
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("Snatchr did not start");

    let first = post(&base, &url).await;
    assert_eq!(first["cached"], false);
    source_server.abort();
    let cached = post(&base, &url).await;
    assert_eq!(cached["cached"], true);
    assert_eq!(cached["file_url"], first["file_url"]);
    assert_ne!(cached["job_id"], first["job_id"]);

    let file_url = first["file_url"].as_str().unwrap();
    assert!(file_url.starts_with(&format!("{base}/files/")));
    let bytes = Command::new("curl")
        .args([
            "--disable",
            "--noproxy",
            "*",
            "-fsS",
            "--max-time",
            "5",
            "--range",
            "0-31",
        ])
        .arg(format!("{file_url}?stream=true"))
        .output()
        .await
        .unwrap();
    assert!(bytes.status.success());
    assert_eq!(
        bytes.stdout,
        &fs::read(dir.join("sample.mp4")).unwrap()[..32]
    );
    let decoded = Command::new("ffmpeg")
        .env_remove("http_proxy")
        .env_remove("HTTP_PROXY")
        .args([
            "-rw_timeout",
            "5000000",
            "-nostdin",
            "-v",
            "error",
            "-i",
            file_url,
            "-frames:v",
            "5",
            "-f",
            "null",
            "-",
        ])
        .status()
        .await
        .unwrap();
    assert!(decoded.success());
    app.kill().await.unwrap();
}
