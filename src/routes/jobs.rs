//! Optional asynchronous downloads for clients behind short proxy timeouts.
//! Keep only bounded, short-lived results in this process. There is no public
//! job listing, persistent source history, or waiting queue.
use crate::AppState;
use axum::{
    Json,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{sync::Notify, task::AbortHandle};
use uuid::Uuid;

pub(super) type Outcome = (StatusCode, Json<Value>);
const MAX_RESULTS: usize = 256;
const RESULT_LIFETIME: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
struct Records {
    running: HashMap<Uuid, AbortHandle>,
    finished: VecDeque<(Uuid, Instant, Outcome)>,
}

impl Records {
    fn prune(&mut self) {
        while self
            .finished
            .front()
            .is_some_and(|(_, expiry, _)| *expiry <= Instant::now())
        {
            self.finished.pop_front();
        }
    }
}

#[derive(Default)]
pub(crate) struct Jobs {
    records: Mutex<Records>,
    idle: Notify,
}

impl Jobs {
    pub(super) fn start(
        self: &Arc<Self>,
        id: Uuid,
        task: impl Future<Output = Outcome> + Send + 'static,
    ) -> Response {
        // The caller already owns the download permit. A disconnected POST
        // must not drop it while the accepted job is still running.
        let handle = tokio::spawn(task);
        self.records
            .lock()
            .expect("job store")
            .running
            .insert(id, handle.abort_handle());
        let jobs = self.clone();
        tokio::spawn(async move {
            let outcome = handle.await.unwrap_or_else(|_| {
                (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({
                    "job_id": id.to_string(), "success": false, "code": "worker_failed", "error": "Download worker stopped"
                })))
            });
            let mut records = jobs.records.lock().expect("job store");
            if records.running.remove(&id).is_some() {
                records.prune();
                if records.finished.len() >= MAX_RESULTS {
                    records.finished.pop_front();
                }
                records
                    .finished
                    .push_back((id, Instant::now() + RESULT_LIFETIME, outcome));
            }
            if records.running.is_empty() {
                jobs.idle.notify_one();
            }
        });
        let mut response = pending(id);
        response
            .headers_mut()
            .insert(header::LOCATION, format!("jobs/{id}").parse().unwrap());
        response.headers_mut().insert(
            "preference-applied",
            header::HeaderValue::from_static("respond-async"),
        );
        response
    }

    /// Called after the HTTP listener and all synchronous requests have drained.
    pub(crate) async fn drain(&self) {
        while !self.records.lock().expect("job store").running.is_empty() {
            self.idle.notified().await;
        }
    }

    pub(crate) fn abort_all(&self) {
        for (_, task) in self.records.lock().expect("job store").running.drain() {
            task.abort();
        }
    }
}

fn pending(id: Uuid) -> Response {
    (
        StatusCode::ACCEPTED,
        [(header::RETRY_AFTER, "1")],
        Json(json!({
            "job_id": id.to_string(), "status": "running"
        })),
    )
        .into_response()
}

fn missing() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({
            "success": false, "code": "job_not_found", "error": "Unknown or expired job"
        })),
    )
        .into_response()
}

pub async fn status(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Ok(id) = Uuid::parse_str(&id) else {
        return missing();
    };
    let mut records = state.jobs.records.lock().expect("job store");
    records.prune();
    if records.running.contains_key(&id) {
        return pending(id);
    }
    match records.finished.iter().find(|(key, _, _)| *key == id) {
        Some((_, _, outcome)) => outcome.clone().into_response(),
        None => missing(),
    }
}

/// Forget a finished result or cancel pending work. Published media continues
/// to follow the normal cache retention policy, including shared cache hits.
pub async fn cancel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Ok(id) = Uuid::parse_str(&id) else {
        return missing();
    };
    let mut records = state.jobs.records.lock().expect("job store");
    records.prune();
    if let Some(task) = records.running.remove(&id) {
        task.abort();
    } else if let Some(index) = records.finished.iter().position(|(key, _, _)| *key == id) {
        records.finished.remove(index);
    } else {
        return missing();
    }
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, router, utils::cache_lock};
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn accepted_jobs_share_capacity_and_are_pollable_and_cancellable() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let dir = root.join("youtube~ABCDEFGHIJK");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("clip.mp4"), vec![0; 2048]).unwrap();
        let state = AppState::new(Config {
            download_dir: root.display().to_string(),
            max_concurrent_downloads: 1,
            ..Default::default()
        });
        let app = router(state.clone());
        let post = || {
            app.clone().oneshot(
                Request::post("/download")
                    .header("prefer", "respond-async")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"url":"https://youtu.be/ABCDEFGHIJK"}"#))
                    .unwrap(),
            )
        };
        let send = |req: axum::http::request::Builder| {
            app.clone().oneshot(req.body(Body::empty()).unwrap())
        };
        // Hold the publication lock so the worker cannot finish before polling.
        let guard = cache_lock("youtube~ABCDEFGHIJK").lock().await;
        let accepted = post().await.unwrap();
        assert_eq!(accepted.status(), StatusCode::ACCEPTED);
        let location = format!("/{}", accepted.headers()["location"].to_str().unwrap());
        assert_eq!(
            send(Request::get(&location)).await.unwrap().status(),
            StatusCode::ACCEPTED
        );
        assert_eq!(
            post().await.unwrap().status(),
            StatusCode::TOO_MANY_REQUESTS
        );
        assert_eq!(
            send(Request::delete(&location)).await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            send(Request::get(&location)).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        drop(guard);
        drop(
            tokio::time::timeout(Duration::from_secs(2), state.downloads.acquire())
                .await
                .unwrap()
                .unwrap(),
        );
        let accepted = post().await.unwrap();
        let location = format!("/{}", accepted.headers()["location"].to_str().unwrap());
        let job = accepted.headers()["x-request-id"].to_str().unwrap();
        tokio::time::timeout(Duration::from_secs(2), state.jobs.drain())
            .await
            .unwrap();
        let res = send(Request::get(&location)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let result: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(result["job_id"], job);
        assert_eq!(result["cached"], true);
        assert_eq!(result["success"], true);
        assert_eq!(
            send(Request::delete(&location)).await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
        assert!(dir.join("clip.mp4").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_job_results_expire() {
        let mut records = Records::default();
        records.finished.push_back((
            Uuid::new_v4(),
            Instant::now(),
            (StatusCode::OK, Json(Value::Null)),
        ));
        records.prune();
        assert!(records.finished.is_empty());
    }
}
