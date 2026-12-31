use url::Url;

/*
 * Cheap URL to platform ID extraction for cache lookups.
 *
 * Lets us serve a cached file without calling yt-dlp for metadata.
 * Match the actual host and complete path components. A URL embedded in
 * someone else's query string must never select a different cached file.
 * Ambiguous links fall back to the normal metadata path.
 */

fn query_video_id(url: &Url) -> Option<String> {
    let mut ids = url.query_pairs().filter(|(key, _)| key == "v");
    let (_, id) = ids.next()?;
    ids.next().is_none().then(|| id.into_owned())
}

fn slug(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn numeric(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

/// Extracts a cache key (platform video ID) from a URL, when the format is known.
pub fn extract_cache_id(input: &str) -> Option<String> {
    let url = Url::parse(input).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let host = url.domain()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    let path = url.path().strip_prefix('/')?;
    let parts: Vec<_> = path.strip_suffix('/').unwrap_or(path).split('/').collect();
    let youtube_id = |id: &str| (id.len() == 11 && slug(id)).then(|| id.to_owned());

    match (host, parts.as_slice()) {
        ("youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com", path) => {
            match path {
                ["watch"] => youtube_id(&query_video_id(&url)?),
                ["shorts" | "embed" | "live", id] => youtube_id(id),
                _ => None,
            }
        }
        ("youtu.be", [id]) => youtube_id(id),
        ("tiktok.com" | "m.tiktok.com", [name, "video", id])
            if name.starts_with('@') && numeric(id) =>
        {
            Some((*id).to_owned())
        }
        ("tiktok.com" | "m.tiktok.com", ["video", id])
        | ("vimeo.com" | "player.vimeo.com", [id] | ["video", id])
        | (
            "x.com" | "twitter.com" | "mobile.twitter.com",
            [_, "status", id] | ["i", "web", "status", id],
        )
        | ("facebook.com" | "m.facebook.com", [.., "videos", id] | ["reel", id])
        | ("fb.watch", [id])
            if numeric(id) =>
        {
            Some((*id).to_owned())
        }
        ("instagram.com", ["reel" | "p" | "tv", id])
        | ("clips.twitch.tv", [id])
        | ("twitch.tv", [_, "clip", id])
            if slug(id) =>
        {
            Some((*id).to_owned())
        }
        ("facebook.com" | "m.facebook.com", ["watch" | "video.php"]) => {
            let id = query_video_id(&url)?;
            numeric(&id).then_some(id)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_youtube_variants() {
        assert_eq!(
            extract_cache_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            extract_cache_id("https://youtube.com/watch?v=dQw4w9WgXcQ&t=30").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            extract_cache_id("https://youtu.be/dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            extract_cache_id("https://www.youtube.com/shorts/dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            extract_cache_id("https://www.youtube.com/embed/dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            extract_cache_id("https://m.youtube.com/watch?v=dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
    }

    #[test]
    fn extracts_other_supported_platforms() {
        assert_eq!(
            extract_cache_id("https://www.tiktok.com/@user/video/7123456789012345678").as_deref(),
            Some("7123456789012345678")
        );
        assert_eq!(
            extract_cache_id("https://vimeo.com/123456789").as_deref(),
            Some("123456789")
        );
        assert_eq!(
            extract_cache_id("https://www.instagram.com/reel/AbCdEfGhIjK/").as_deref(),
            Some("AbCdEfGhIjK")
        );
        assert_eq!(
            extract_cache_id("https://x.com/someone/status/1234567890123456789").as_deref(),
            Some("1234567890123456789")
        );
        assert_eq!(
            extract_cache_id("https://clips.twitch.tv/SomeClipSlug-abc").as_deref(),
            Some("SomeClipSlug-abc")
        );
        assert_eq!(
            extract_cache_id("https://www.facebook.com/watch/?v=1234567890").as_deref(),
            Some("1234567890")
        );
    }

    #[test]
    fn returns_none_for_unknown_or_short_links() {
        assert!(extract_cache_id("https://vm.tiktok.com/ZMabcdef/").is_none());
        assert!(extract_cache_id("https://example.com/video/123").is_none());
        assert!(extract_cache_id("not a url").is_none());
    }

    #[test]
    fn avoids_false_hits_from_lookalikes_and_partial_ids() {
        for url in [
            "https://notyoutube.com/watch?v=dQw4w9WgXcQ",
            "https://example.org/?next=https://youtu.be/dQw4w9WgXcQ",
            "https://example.org/youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ2",
            "https://youtube.com/watch?v=dQw4w9WgXcQ&v=tCDvOQI3pco",
            "https://x.com/someone/status/123abc",
            "https://x.com/someone/status/123/video/2",
            "https://vimeo.com/123/private",
            "https://facebook.com/watch/?v=123%2Ffoo",
            "ftp://youtu.be/dQw4w9WgXcQ",
        ] {
            assert_eq!(extract_cache_id(url), None, "{url}");
        }
    }

    #[test]
    fn accepts_mobile_hosts_and_ignores_tracking_parameters() {
        for url in [
            "https://M.YouTube.com/watch?feature=share&v=dQw4w9WgXcQ#t=2",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?si=anything",
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
        ] {
            assert_eq!(extract_cache_id(url).as_deref(), Some("dQw4w9WgXcQ"));
        }
    }

    #[test]
    fn extracts_facebook_and_x_link_variants() {
        for url in [
            "https://www.facebook.com/cnn/videos/10155529876156509/",
            "https://www.facebook.com/reel/10155529876156509/",
            "https://www.facebook.com/video.php?foo=bar&v=10155529876156509",
        ] {
            assert_eq!(extract_cache_id(url).as_deref(), Some("10155529876156509"));
        }
        for url in [
            "https://x.com/captainamerica/status/719944021058060289",
            "https://twitter.com/captainamerica/status/719944021058060289",
            "https://x.com/i/web/status/719944021058060289",
        ] {
            assert_eq!(extract_cache_id(url).as_deref(), Some("719944021058060289"));
        }
    }

    #[test]
    fn reddit_and_soundcloud_use_canonical_metadata_ids() {
        // Reddit post IDs and SoundCloud slugs differ from the downloaded media IDs.
        assert!(
            extract_cache_id(
                "https://www.reddit.com/r/videos/comments/6rrwyj/that_small_heart_attack/"
            )
            .is_none()
        );
        assert!(
            extract_cache_id("https://soundcloud.com/ethmusic/lostin-powers-she-so-heavy")
                .is_none()
        );
    }
}
