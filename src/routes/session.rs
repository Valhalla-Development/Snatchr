//! A shared bearer credential for API clients, with independent, revocable
//! browser sessions so native media requests never need a token in their URL.
use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::AppState;

const COOKIE_NAME: &str = "snatchr_session";
const LIFETIME: Duration = Duration::from_secs(12 * 3600);
const MAX_SESSIONS: usize = 256;

#[derive(Default)]
pub(crate) struct Sessions(Mutex<HashMap<Uuid, Instant>>);

impl Sessions {
    fn issue(&self, previous: Option<Uuid>) -> Uuid {
        let mut sessions = self.0.lock().expect("session store");
        let now = Instant::now();
        sessions.retain(|id, expires| *expires > now && Some(*id) != previous);
        if sessions.len() >= MAX_SESSIONS
            && let Some((&oldest, _)) = sessions.iter().min_by_key(|(_, expires)| *expires)
        {
            sessions.remove(&oldest);
        }
        let id = Uuid::new_v4();
        sessions.insert(id, now + LIFETIME);
        id
    }

    fn valid(&self, id: Uuid) -> bool {
        self.0
            .lock()
            .expect("session store")
            .get(&id)
            .is_some_and(|expires| *expires > Instant::now())
    }

    fn revoke(&self, id: Uuid) {
        self.0.lock().expect("session store").remove(&id);
    }
}

fn session_id(headers: &HeaderMap) -> Option<Uuid> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == COOKIE_NAME)
        .and_then(|(_, id)| Uuid::parse_str(id).ok())
}

fn valid_bearer(headers: &HeaderMap, expected: &[u8; 32]) -> bool {
    let mut auth = headers.get_all(header::AUTHORIZATION).iter();
    let Some((scheme, value)) = auth
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
    else {
        return false;
    };
    auth.next().is_none()
        && scheme.eq_ignore_ascii_case("Bearer")
        && bool::from(expected.ct_eq(&Sha256::digest(value.as_bytes())))
}

fn authenticated(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(expected) = &state.config.token_hash else {
        return true;
    };
    if headers.contains_key(header::AUTHORIZATION) {
        return valid_bearer(headers, expected);
    }
    session_id(headers).is_some_and(|id| state.sessions.valid(id))
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer")],
        Json(json!({"success":false, "code":"unauthorized", "error":"Authentication required"})),
    )
        .into_response()
}

pub async fn protect(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if !authenticated(&state, request.headers()) {
        return unauthorized();
    }
    next.run(request).await
}

pub async fn status(State(state): State<AppState>, headers: HeaderMap) -> Json<serde_json::Value> {
    Json(json!({
        "required": state.config.token_hash.is_some(),
        "authenticated": authenticated(&state, &headers)
    }))
}

// Omit Path so the browser scopes the cookie to the proxy mount that issued
// it. Trust the configured public scheme, never client-supplied proxy headers.
fn cookie_response(state: &AppState, id: Option<Uuid>) -> Response {
    let secure = if state.config.use_https
        || state
            .config
            .external_url
            .to_ascii_lowercase()
            .starts_with("https://")
    {
        "; Secure"
    } else {
        ""
    };
    let age = if id.is_some() { LIFETIME.as_secs() } else { 0 };
    let value = id.map(|id| id.to_string()).unwrap_or_default();
    let cookie = format!("{COOKIE_NAME}={value}; HttpOnly; SameSite=Strict; Max-Age={age}{secure}");
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

pub async fn sign_in(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(expected) = &state.config.token_hash else {
        return StatusCode::NO_CONTENT.into_response();
    };
    if !valid_bearer(&headers, expected) {
        return unauthorized();
    }
    let id = state.sessions.issue(session_id(&headers));
    cookie_response(&state, Some(id))
}

pub async fn sign_out(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(id) = session_id(&headers) {
        state.sessions.revoke(id);
    }
    cookie_response(&state, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, router};
    use axum::body::Body;
    use tower::ServiceExt;

    #[test]
    fn sessions_expire_and_rotate_independently() {
        let sessions = Sessions::default();
        let first = sessions.issue(None);
        let second = sessions.issue(None);
        let rotated = sessions.issue(Some(first));
        assert!(!sessions.valid(first));
        assert!(sessions.valid(second));
        sessions.0.lock().unwrap().insert(rotated, Instant::now());
        assert!(!sessions.valid(rotated));
        for _ in 0..MAX_SESSIONS {
            sessions.issue(None);
        }
        assert_eq!(sessions.0.lock().unwrap().len(), MAX_SESSIONS);
        assert!(!sessions.valid(second));
    }

    #[tokio::test]
    async fn protects_downloads_and_files_and_revokes_each_session() {
        let token = Uuid::new_v4().to_string();
        let app = router(AppState::new(Config {
            token_hash: Some(Sha256::digest(token.as_bytes()).into()),
            external_url: "https://media.example.org".into(),
            ..Default::default()
        }));
        let send = |builder: axum::http::request::Builder| {
            app.clone().oneshot(builder.body(Body::empty()).unwrap())
        };
        assert_eq!(
            send(Request::get("/health")).await.unwrap().status(),
            StatusCode::OK
        );
        assert_eq!(
            send(Request::get("/")).await.unwrap().status(),
            StatusCode::OK
        );
        let file = "/files/missing/clip.mp4";
        for request in [
            Request::post("/download"),
            Request::head(file),
            Request::get(file),
            Request::post("/session").header("Authorization", "Bearer invalid"),
        ] {
            let res = send(request).await.unwrap();
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
            assert_eq!(res.headers()["www-authenticate"], "Bearer");
            assert!(!res.headers().contains_key("set-cookie"));
        }
        let auth = format!("Bearer {token}");
        let res = send(Request::get(file).header("Authorization", &auth))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let res = send(Request::post("/session").header("Authorization", &auth))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let header = res.headers()["set-cookie"].to_str().unwrap();
        assert!(
            header.contains("HttpOnly")
                && header.contains("SameSite=Strict")
                && header.contains("Secure")
        );
        assert!(!header.contains(&token));
        let cookie = header.split(';').next().unwrap();
        let res = send(Request::get(file).header("Cookie", cookie))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let res = send(
            Request::get(file)
                .header("Cookie", cookie)
                .header("Authorization", "Bearer invalid"),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let res = send(Request::delete("/session").header("Cookie", cookie))
            .await
            .unwrap();
        assert!(
            res.headers()["set-cookie"]
                .to_str()
                .unwrap()
                .contains("Max-Age=0")
        );
        let res = send(Request::get(file).header("Cookie", cookie))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
