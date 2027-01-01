use crate::AppState;
use axum::{
    extract::State,
    http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, REFERRER_POLICY},
    response::{Html, IntoResponse, Response},
};
use std::sync::LazyLock;
use uuid::Uuid;

/*
 * HTTP handler for serving the download page.
 *
 * Returns an HTML page with JavaScript functionality to make download requests.
 * Shows different content based on whether web UI is enabled or disabled.
 */
pub async fn download_page(State(state): State<AppState>) -> Response {
    render_page(state.config.enable_web_ui)
}

// Embed both pages so local and Docker builds only need the server binary at runtime.
// Assemble static assets once. Only the CSP nonce changes between requests.
fn page_template(html: &str) -> String {
    html.replace("/* SHARED_CSS */", include_str!("shared.css"))
        .replace("<!-- BRAND -->", include_str!("brand.svg"))
        .replace("<!-- MASCOT -->", include_str!("mascot.svg"))
}

static DOWNLOAD: LazyLock<String> = LazyLock::new(|| {
    page_template(include_str!("download.html"))
        .replace("/* DOWNLOAD_CSS */", include_str!("download.css"))
        .replace("/* SNATCHR_JS */", include_str!("download.js"))
});
static API_ONLY: LazyLock<String> = LazyLock::new(|| page_template(include_str!("api_only.html")));

fn render_page(enabled: bool) -> Response {
    let nonce = Uuid::new_v4().simple();
    let policy = format!(
        "default-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'; \
         script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; img-src data:; \
         media-src 'self'; connect-src 'self'"
    );
    let page = if enabled { &DOWNLOAD } else { &API_ONLY };

    (
        [
            (CONTENT_SECURITY_POLICY, policy.as_str()),
            (REFERRER_POLICY, "no-referrer"),
            (CACHE_CONTROL, "no-store"),
        ],
        Html(page.replace("__NONCE__", &nonce.to_string())),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    async fn body(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn api_only_page_does_not_load_the_download_form_or_script() {
        let enabled = body(render_page(true)).await;
        let disabled = body(render_page(false)).await;

        assert!(enabled.contains(r#"id="downloadForm""#));
        assert!(enabled.contains(r#"<h1 class="sr-only">Snatchr</h1>"#));
        assert!(enabled.contains(r#"id="queueTip" role="status">Up to 10 links</span>"#));
        assert!(!enabled.contains("Stupidly fast."));
        assert!(!enabled.contains("Up to 10 links, one per line"));
        assert!(enabled.contains(r#"class="mascot""#));
        assert!(enabled.contains(r#"class="wheel-and-hamster""#));
        assert!(enabled.contains("@keyframes hamster"));
        assert!(enabled.contains(r#"<dialog id="helpDialog""#));
        assert!(disabled.contains(r#"class="mascot""#));
        assert!(disabled.contains("prefers-reduced-motion"));
        assert!(disabled.contains("POST /download"));
        assert!(disabled.contains("GET /jobs/{job_id}"));
        assert!(disabled.contains("DELETE /jobs/{job_id}"));
        assert!(!disabled.contains("downloadForm"));
        assert!(!disabled.contains("<script"));
    }

    #[tokio::test]
    async fn only_the_embedded_script_and_style_are_allowed() {
        let response = render_page(true);
        let policy = response.headers()[CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        let nonce = policy
            .split("nonce-")
            .nth(1)
            .unwrap()
            .split('\'')
            .next()
            .unwrap()
            .to_owned();
        assert_ne!(policy, render_page(true).headers()[CONTENT_SECURITY_POLICY]);
        let html = body(response).await;
        assert_eq!(html.matches(&format!(r#"nonce="{nonce}""#)).count(), 2);
        assert!(html.contains("function init()"));
        assert!(!html.contains("innerHTML"));
        assert!(!html.contains("src=\"https://"));
    }
}
