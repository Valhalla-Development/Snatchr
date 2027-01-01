use axum::{
    extract::{Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::{collections::HashMap, path::PathBuf};
use tokio::fs;
use tower::util::ServiceExt;
use tower_http::services::ServeFile;

use crate::{
    AppState,
    utils::{cache_lock, is_public_media, is_safe_id, safe_component, touch_access},
};

/// Serve published media only. Axum has already percent-decoded both path segments.
pub async fn serve_file(
    State(state): State<AppState>,
    Path((video_id, filename)): Path<(String, String)>,
    Query(params): Query<HashMap<String, String>>,
    request: Request,
) -> Result<Response, StatusCode> {
    if !is_safe_id(&video_id) || !safe_component(&filename) || !is_public_media(filename.as_ref()) {
        return Err(StatusCode::NOT_FOUND);
    }

    let dir = PathBuf::from(&state.config.download_dir).join(&video_id);
    let file_path = dir.join(&filename);
    let _guard = cache_lock(&video_id).lock().await;
    if !fs::symlink_metadata(&dir).await.is_ok_and(|m| m.is_dir())
        || !fs::symlink_metadata(&file_path)
            .await
            .is_ok_and(|m| m.is_file())
    {
        return Err(StatusCode::NOT_FOUND);
    }

    // Forward method and headers for HEAD, conditional GET and byte ranges.
    let mut response = ServeFile::new(&file_path)
        .oneshot(request)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .into_response();

    if response.status().is_success() {
        // Streams and downloads both keep a file warm.
        touch_access(&dir).await;
        if !params.get("stream").is_some_and(|v| v == "true") {
            let fallback: String = filename
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let disposition = format!(
                "attachment; filename=\"{fallback}\"; filename*=UTF-8''{}",
                urlencoding::encode(&filename)
            );
            response.headers_mut().insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_str(&disposition)
                    .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
            );
        }
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, router};
    use axum::body::{Body, to_bytes};
    use uuid::Uuid;

    #[tokio::test]
    async fn serves_ranges_head_unicode_and_conditional_requests() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let dir = root.join("clip");
        fs::create_dir_all(&dir).await.unwrap();
        fs::write(dir.join("café.mp4"), b"0123456789")
            .await
            .unwrap();
        let app = router(AppState::new(Config {
            download_dir: root.display().to_string(),
            ..Default::default()
        }));
        let url = "/files/clip/caf%C3%A9.mp4";
        let request = |builder: axum::http::request::Builder| {
            app.clone().oneshot(builder.body(Body::empty()).unwrap())
        };
        let res = request(Request::get(format!("{url}?stream=true")).header("Range", "bytes=2-5"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(res.headers()["content-range"], "bytes 2-5/10");
        assert!(!res.headers().contains_key("content-disposition"));
        assert_eq!(to_bytes(res.into_body(), 10).await.unwrap(), "2345");
        assert!(dir.join(".last_accessed").is_file());

        let head = request(Request::head(url)).await.unwrap();
        assert_eq!(head.headers()["content-length"], "10");
        assert!(
            head.headers()["content-disposition"]
                .to_str()
                .unwrap()
                .contains("filename*=UTF-8''caf%C3%A9.mp4")
        );
        let modified = head.headers()["last-modified"].clone();
        assert!(to_bytes(head.into_body(), 10).await.unwrap().is_empty());
        let res = request(Request::get(url).header("If-Modified-Since", modified))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_MODIFIED);
        let res = request(Request::get(url).header("Range", "bytes=20-"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        fs::remove_dir_all(root).await.unwrap();
    }

    #[tokio::test]
    async fn refuses_unpublished_files_and_nonlocal_components() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let dir = root.join("clip");
        fs::create_dir_all(&dir).await.unwrap();
        for name in [
            ".last_accessed",
            ".title.id.tmp.mp4",
            "notes.txt",
            "example.mp4",
        ] {
            fs::write(dir.join(name), b"fixture").await.unwrap();
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&dir, root.join("alias")).unwrap();
            std::os::unix::fs::symlink(dir.join("example.mp4"), dir.join("alias.mp4")).unwrap();
        }
        let app = router(AppState::new(Config {
            download_dir: root.display().to_string(),
            ..Default::default()
        }));
        for path in [
            "clip/missing.mp4",
            "clip/.last_accessed",
            "clip/.title.id.tmp.mp4",
            "clip/notes.txt",
            "alias/example.mp4",
            "clip/alias.mp4",
            "clip/..%2Fclip%2Fexample.mp4",
            "clip%2F.%2F/example.mp4",
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::get(format!("/files/{path}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
        }
        fs::remove_dir_all(root).await.unwrap();
    }
}
