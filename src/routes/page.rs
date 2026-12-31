use crate::config::Config;
use axum::response::Html;

/*
 * HTTP handler for serving the download page.
 *
 * Returns an HTML page with JavaScript functionality to make download requests.
 * Shows different content based on whether web UI is enabled or disabled.
 */

#[axum::debug_handler]
pub async fn download_page() -> Html<&'static str> {
    let config = Config::from_env();

    render_page(config.enable_web_ui)
}

// Embed both pages so local and Docker builds only need the server binary at runtime.
fn render_page(enabled: bool) -> Html<&'static str> {
    Html(if enabled {
        include_str!("download.html")
    } else {
        include_str!("api_only.html")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_only_page_does_not_load_the_download_form_or_script() {
        let Html(enabled) = render_page(true);
        let Html(disabled) = render_page(false);

        assert!(enabled.contains(r#"id="downloadForm""#));
        assert!(disabled.contains("POST /download"));
        assert!(!disabled.contains("downloadForm"));
        assert!(!disabled.contains("<script"));
    }
}
