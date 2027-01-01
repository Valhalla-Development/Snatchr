//! POST /download keeps the synchronous JSON contract used by the iOS Shortcut.
//! Application errors still carry success=false, including on HTTP 200.
use axum::{
    Extension, Json,
    extract::{State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;
use std::path::Path;
use tokio::time::{Duration, timeout};
use tracing::error;
use urlencoding::encode;
use uuid::Uuid;

use crate::{
    AppState,
    config::Config,
    handlers::downloader::download_video,
    utils::{destination::media_url, is_public_media, is_safe_id},
};

#[derive(Deserialize)]
pub struct DownloadRequest {
    url: String,
}

fn failure(job: Uuid, status: StatusCode, code: &str, message: &str) -> super::jobs::Outcome {
    (
        status,
        Json(json!({
            "success": false, "job_id": job.to_string(), "code": code, "error": message
        })),
    )
}

/// Only build links for direct children of a cache entry. Avoid reflecting
/// Host/forwarded headers or returning filesystem paths to API clients.
fn file_url(config: &Config, file: &Path) -> Option<String> {
    let relative = file.strip_prefix(&config.download_dir).ok()?;
    let mut parts = relative.iter();
    let video_id = parts.next()?.to_str()?;
    let filename = parts.next()?.to_str()?;
    if parts.next().is_some() || !is_safe_id(video_id) || !is_public_media(file) {
        return None;
    }
    let base = if config.external_url.is_empty() {
        let scheme = if config.use_https { "https" } else { "http" };
        format!("{scheme}://{}", config.address())
    } else {
        config.external_url.trim_end_matches('/').to_owned()
    };
    Some(format!(
        "{base}/files/{}/{}",
        encode(video_id),
        encode(filename)
    ))
}

pub async fn download_handler(
    State(state): State<AppState>,
    Extension(job): Extension<Uuid>,
    headers: HeaderMap,
    body: Result<Json<DownloadRequest>, JsonRejection>,
) -> Response {
    let reject = |status, code, message| failure(job, status, code, message).into_response();
    let Json(payload) = match body {
        Ok(value) => value,
        Err(rejection) => {
            let status = rejection.status();
            let message = match status {
                StatusCode::PAYLOAD_TOO_LARGE => "Request body is too large",
                StatusCode::UNSUPPORTED_MEDIA_TYPE => "Use Content-Type application/json",
                _ => "Send a JSON object with a string url field",
            };
            return reject(status, "invalid_request", message);
        }
    };
    let config = state.config;
    let Some(url) = media_url(payload.url.trim(), config.allow_private_networks) else {
        return reject(
            StatusCode::OK,
            "invalid_url",
            "Unsupported or invalid video URL",
        );
    };

    // Keep a bounded number of active requests, with no unbounded waiting queue.
    let Ok(permit) = state.downloads.try_acquire_owned() else {
        let mut response = reject(
            StatusCode::TOO_MANY_REQUESTS,
            "busy",
            "Server busy. Please retry shortly.",
        );
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, header::HeaderValue::from_static("5"));
        return response;
    };
    let task = async move {
        let _permit = permit;
        run(&config, url.into(), job).await
    };
    if headers
        .get_all("prefer")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|h| h.split(','))
        .any(|p| p.trim().eq_ignore_ascii_case("respond-async"))
    {
        state.jobs.start(job, task)
    } else {
        task.await.into_response()
    }
}

async fn run(config: &Config, url: String, job: Uuid) -> super::jobs::Outcome {
    let job_id = job.to_string();
    let failure = |status, code, message| failure(job, status, code, message);
    let result = timeout(
        Duration::from_secs(config.timeout_seconds),
        download_video(config, url, job_id.clone()),
    )
    .await;

    let (file, cached) = match result {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => {
            // Extractor errors may contain signed media URLs or local paths.
            return failure(
                StatusCode::OK,
                "download_failed",
                "Download failed. Check that the link points to public, available media.",
            );
        }
        Err(_) => {
            error!(%job, timeout_s = config.timeout_seconds, "Download timed out");
            return failure(StatusCode::OK, "timeout", "Download timeout");
        }
    };
    let Some(file_url) = file_url(config, &file) else {
        error!(%job, "Downloader returned an invalid output path");
        return failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "invalid_output",
            "File unavailable",
        );
    };
    (
        StatusCode::OK,
        Json(json!({
            "success": true, "file_url": file_url, "job_id": job_id, "cached": cached
        })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;

    async fn post(state: AppState, body: &str) -> (StatusCode, serde_json::Value) {
        let response = crate::router(state)
            .oneshot(
                Request::post("/download")
                    .header("Content-Type", "application/json")
                    .body(Body::from(body.to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let id = response.headers()["x-request-id"]
            .to_str()
            .unwrap()
            .to_string();
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(value["job_id"], id);
        assert!(Uuid::parse_str(&id).is_ok());
        (status, value)
    }

    #[tokio::test]
    async fn invalid_requests_return_safe_json_and_a_job_id() {
        let state = AppState::new(Config::default());
        for (input, expected) in [
            ("{", StatusCode::BAD_REQUEST),
            ("{}", StatusCode::UNPROCESSABLE_ENTITY),
            (r#"{"url":"file:///tmp/invalid"}"#, StatusCode::OK),
            (r#"{"url":"http://localhost"}"#, StatusCode::OK),
        ] {
            let (status, json) = post(state.clone(), input).await;
            assert_eq!(status, expected);
            assert_eq!(json["success"], false);
            assert!(json.get("file_url").is_none());
            assert!(json["error"].is_string());
        }
        let (status, _) = post(state, &" ".repeat(70_000)).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn rejects_excess_work_before_starting_a_downloader() {
        let state = AppState::new(Config {
            max_concurrent_downloads: 1,
            ..Default::default()
        });
        let _in_use = state.downloads.clone().acquire_owned().await.unwrap();
        let (status, response) = post(state, r#"{"url":"https://example.org/clip"}"#).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response["code"], "busy");
    }

    #[test]
    fn links_respect_external_prefix_and_escape_both_components() {
        let config = Config {
            external_url: "https://host.example/prefix/".into(),
            ..Default::default()
        };
        assert_eq!(
            file_url(&config, Path::new("./downloads/item#1/café + clip.mp4")).unwrap(),
            "https://host.example/prefix/files/item%231/caf%C3%A9%20%2B%20clip.mp4"
        );
        for path in [
            "other/file.mp4",
            "./downloads/only.mp4",
            "./downloads/a/b/c.mp4",
            "./downloads/a/.hidden.mp4",
        ] {
            assert!(file_url(&config, Path::new(path)).is_none());
        }
    }
}
