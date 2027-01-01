/*
 * Configuration module for the Snatchr application.
 *
 * Parses environment variables (via dotenvy) to configure
 * server settings, download paths, quality preferences, and performance options.
 *
 * Uses `strum` macros to derive enums that map environment strings
 * to internal quality and codec preference enums used by yt-dlp.
 */

use dotenvy::dotenv;
use std::env;
use std::io;
use strum_macros::{EnumIter, EnumString};
use url::Url;

use yt_dlp::model::{AudioCodecPreference, AudioQuality, VideoCodecPreference, VideoQuality};

/*
 * Environment-parseable enums with FromStr implementations.
 * These enums represent user-friendly strings in environment variables,
 * which then get converted to yt_dlp enums.
 */
#[derive(Debug, EnumString, EnumIter)]
#[strum(serialize_all = "PascalCase")]
pub enum VideoQualityEnv {
    Best,
    High,
    Medium,
    Low,
    Worst,
}

#[derive(Debug, EnumString, EnumIter)]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum VideoCodecPreferenceEnv {
    VP9,
    AVC1,
    AV1,
    Any,
}

#[derive(Debug, EnumString, EnumIter)]
#[strum(serialize_all = "PascalCase")]
pub enum AudioQualityEnv {
    Best,
    High,
    Medium,
    Low,
    Worst,
}

#[derive(Debug, EnumString, EnumIter)]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum AudioCodecPreferenceEnv {
    Opus,
    Aac,
    MP3,
    Any,
}

/*
 * Implement conversion from environment enums to yt_dlp enums.
 * This allows seamless mapping after parsing environment variables.
 */
impl From<VideoQualityEnv> for VideoQuality {
    fn from(env: VideoQualityEnv) -> Self {
        match env {
            VideoQualityEnv::Best => VideoQuality::Best,
            VideoQualityEnv::High => VideoQuality::High,
            VideoQualityEnv::Medium => VideoQuality::Medium,
            VideoQualityEnv::Low => VideoQuality::Low,
            VideoQualityEnv::Worst => VideoQuality::Worst,
        }
    }
}

impl From<VideoCodecPreferenceEnv> for VideoCodecPreference {
    fn from(env: VideoCodecPreferenceEnv) -> Self {
        match env {
            VideoCodecPreferenceEnv::VP9 => VideoCodecPreference::VP9,
            VideoCodecPreferenceEnv::AVC1 => VideoCodecPreference::AVC1,
            VideoCodecPreferenceEnv::AV1 => VideoCodecPreference::AV1,
            VideoCodecPreferenceEnv::Any => VideoCodecPreference::Any,
        }
    }
}

impl From<AudioQualityEnv> for AudioQuality {
    fn from(env: AudioQualityEnv) -> Self {
        match env {
            AudioQualityEnv::Best => AudioQuality::Best,
            AudioQualityEnv::High => AudioQuality::High,
            AudioQualityEnv::Medium => AudioQuality::Medium,
            AudioQualityEnv::Low => AudioQuality::Low,
            AudioQualityEnv::Worst => AudioQuality::Worst,
        }
    }
}

impl From<AudioCodecPreferenceEnv> for AudioCodecPreference {
    fn from(env: AudioCodecPreferenceEnv) -> Self {
        match env {
            AudioCodecPreferenceEnv::Opus => AudioCodecPreference::Opus,
            AudioCodecPreferenceEnv::Aac => AudioCodecPreference::AAC,
            AudioCodecPreferenceEnv::MP3 => AudioCodecPreference::MP3,
            AudioCodecPreferenceEnv::Any => AudioCodecPreference::Any,
        }
    }
}

/*
 * Main configuration struct holding all configurable parameters.
 * This struct is used throughout the application to get settings.
 */
pub struct Config {
    // Server binding info
    pub port: u16,
    pub host: String,
    pub external_url: String,
    pub use_https: bool,

    // Download directory and cleanup timing (in minutes)
    pub download_dir: String,
    pub cleanup_after_minutes: u64,

    // Video and audio quality and codec preferences
    pub video_quality: VideoQuality,
    pub video_codec: VideoCodecPreference,
    pub audio_quality: AudioQuality,
    pub audio_codec: AudioCodecPreference,

    // Performance tuning parameters
    pub max_concurrent_downloads: usize,
    pub timeout_seconds: u64,

    // Web interface settings
    pub enable_web_ui: bool,
    pub allow_private_networks: bool,
    pub ytdlp_auto_update: bool,
    pub token_hash: Option<[u8; 32]>,
}

/*
 * Default values for the configuration.
 * These are used if no environment variable is set.
 */
impl Default for Config {
    fn default() -> Self {
        Self {
            port: 3000,
            host: "0.0.0.0".to_string(),
            external_url: String::new(),
            use_https: false,
            download_dir: "./downloads".to_string(),
            cleanup_after_minutes: 10,
            video_quality: VideoQuality::Best,
            video_codec: VideoCodecPreference::VP9,
            audio_quality: AudioQuality::Best,
            audio_codec: AudioCodecPreference::Opus,
            max_concurrent_downloads: 5,
            timeout_seconds: 300, // 5 minutes
            enable_web_ui: true,
            allow_private_networks: false,
            ytdlp_auto_update: true,
            token_hash: None,
        }
    }
}

impl Config {
    /// Load once at startup. Invalid limits must not silently shorten a
    /// retention period or turn a disabled feature back on.
    pub fn from_env() -> io::Result<Self> {
        if let Err(error) = dotenv()
            && !error.not_found()
        {
            return Err(invalid(
                "Could not load .env. Check its permissions and syntax",
            ));
        }
        let default = Self::default();
        let config = Self {
            token_hash: token_hash(&setting("SNATCHR_API_TOKEN", String::new())?)?,
            port: setting("PORT", default.port)?,
            host: setting("HOST", default.host)?,
            external_url: setting("EXTERNAL_URL", default.external_url)?
                .trim()
                .trim_end_matches('/')
                .to_owned(),
            use_https: flag("USE_HTTPS", default.use_https)?,
            download_dir: setting("DOWNLOAD_DIR", default.download_dir)?,
            cleanup_after_minutes: setting("CLEANUP_AFTER_MINUTES", default.cleanup_after_minutes)?,
            video_quality: preference("VIDEO_QUALITY", VideoQualityEnv::Best).into(),
            video_codec: preference("VIDEO_CODEC", VideoCodecPreferenceEnv::VP9).into(),
            audio_quality: preference("AUDIO_QUALITY", AudioQualityEnv::Best).into(),
            audio_codec: preference("AUDIO_CODEC", AudioCodecPreferenceEnv::Opus).into(),
            max_concurrent_downloads: setting(
                "MAX_CONCURRENT_DOWNLOADS",
                default.max_concurrent_downloads,
            )?,
            timeout_seconds: setting("TIMEOUT_SECONDS", default.timeout_seconds)?,
            enable_web_ui: flag("ENABLE_WEB_UI", default.enable_web_ui)?,
            allow_private_networks: flag("ALLOW_PRIVATE_NETWORKS", default.allow_private_networks)?,
            ytdlp_auto_update: flag("YTDLP_AUTO_UPDATE", default.ytdlp_auto_update)?,
        };
        config.validate().map_err(invalid)?;
        Ok(config)
    }

    /*
     * Helper method to get the full address string (host:port)
     * for server binding or connection.
     */
    pub fn address(&self) -> String {
        if self.host.parse::<std::net::Ipv6Addr>().is_ok() {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.host.trim().is_empty()
            || self.host.chars().any(char::is_whitespace)
            || self
                .address()
                .parse::<axum::http::uri::Authority>()
                .is_err()
            || self.host.contains('@')
        {
            return Err("HOST must be a host name or IP address");
        }
        if self.download_dir.trim().is_empty() {
            return Err("DOWNLOAD_DIR must not be blank");
        }
        if !(1..=tokio::sync::Semaphore::MAX_PERMITS).contains(&self.max_concurrent_downloads) {
            return Err("MAX_CONCURRENT_DOWNLOADS must be a positive supported limit");
        }
        if self.timeout_seconds == 0 || self.timeout_seconds.checked_mul(1000).is_none() {
            return Err("TIMEOUT_SECONDS must be a positive supported duration");
        }
        if self.cleanup_after_minutes.checked_mul(60).is_none() {
            return Err("CLEANUP_AFTER_MINUTES is too large");
        }
        if !self.external_url.is_empty()
            && !Url::parse(&self.external_url).is_ok_and(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.has_host()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && self
                        .external_url
                        .split_once("://")
                        .is_some_and(|(_, host)| !host.starts_with('/'))
                    && !self.external_url.contains('\\')
                    && !self
                        .external_url
                        .chars()
                        .any(|c| c.is_control() || c.is_whitespace())
            })
        {
            return Err(
                "EXTERNAL_URL must be an HTTP(S) base URL without credentials, query or fragment",
            );
        }
        Ok(())
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

fn setting<T: std::str::FromStr>(key: &str, default: T) -> io::Result<T> {
    let bad_value = || invalid(&format!("Invalid value for {key}"));
    match env::var(key) {
        Ok(value) => value.parse().map_err(|_| bad_value()),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(env::VarError::NotUnicode(_)) => Err(bad_value()),
    }
}

fn flag(key: &str, default: bool) -> io::Result<bool> {
    match setting(key, String::new())?
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" => Ok(default),
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(invalid(&format!("{key} must be true or false"))),
    }
}

// Keep the previous fallback for unknown codec and quality preferences.
fn preference<T: std::str::FromStr>(key: &str, default: T) -> T {
    env::var(key)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(default)
}

fn token_hash(value: &str) -> io::Result<Option<[u8; 32]>> {
    use sha2::{Digest, Sha256};
    if value.is_empty() {
        return Ok(None);
    }
    if !(16..=1024).contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(invalid(
            "SNATCHR_API_TOKEN must contain 16 to 1024 visible ASCII characters without spaces",
        ));
    }
    Ok(Some(Sha256::digest(value.as_bytes()).into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn default_config_has_expected_server_and_runtime_values() {
        let config = Config::default();

        assert_eq!(config.port, 3000);
        assert_eq!(config.host, "0.0.0.0");
        assert_eq!(config.address(), "0.0.0.0:3000");
        assert_eq!(config.download_dir, "./downloads");
        assert_eq!(config.cleanup_after_minutes, 10);
        assert_eq!(config.max_concurrent_downloads, 5);
        assert_eq!(config.timeout_seconds, 300);
        assert!(config.enable_web_ui);
        assert!(!config.use_https);
    }

    #[test]
    fn validates_limits_and_external_url_without_echoing_values() {
        let mut config = Config {
            host: "::1".into(),
            external_url: "https://example.org/snatchr/".into(),
            cleanup_after_minutes: 0,
            ..Config::default()
        };
        assert_eq!(config.address(), "[::1]:3000");
        assert!(config.validate().is_ok());
        for url in [
            "file:///tmp",
            "http://user@example.org",
            "https://example.org/?key=value",
            "/relative",
        ] {
            config.external_url = url.into();
            assert!(config.validate().is_err());
        }
        config.external_url.clear();
        config.cleanup_after_minutes = u64::MAX;
        assert!(config.validate().is_err());
        config.cleanup_after_minutes = 1;
        config.timeout_seconds = 0;
        assert!(config.validate().is_err());
        config.timeout_seconds = 30;
        config.max_concurrent_downloads = 0;
        assert!(config.validate().is_err());
    }

    #[test]
    fn quality_enums_use_pascal_case() {
        assert!(matches!(
            VideoQualityEnv::from_str("Best"),
            Ok(VideoQualityEnv::Best)
        ));
        assert!(matches!(
            AudioQualityEnv::from_str("Medium"),
            Ok(AudioQualityEnv::Medium)
        ));
        assert!(VideoQualityEnv::from_str("best").is_err());
        assert!(AudioQualityEnv::from_str("medium").is_err());
    }

    #[test]
    fn codec_enums_support_the_documented_mixed_case_examples() {
        assert!(matches!(
            VideoCodecPreferenceEnv::from_str("AVC1"),
            Ok(VideoCodecPreferenceEnv::AVC1)
        ));
        assert!(matches!(
            AudioCodecPreferenceEnv::from_str("Opus"),
            Ok(AudioCodecPreferenceEnv::Opus)
        ));
        let video_codec = preference(
            "SNATCHR_TEST_MISSING_VIDEO_CODEC",
            VideoCodecPreferenceEnv::AV1,
        );
        let audio_codec = preference(
            "SNATCHR_TEST_MISSING_AUDIO_CODEC",
            AudioCodecPreferenceEnv::Aac,
        );

        assert!(matches!(video_codec, VideoCodecPreferenceEnv::AV1));
        assert!(matches!(audio_codec, AudioCodecPreferenceEnv::Aac));
        assert!(matches!(
            VideoCodecPreferenceEnv::from_str("vp9"),
            Ok(VideoCodecPreferenceEnv::VP9)
        ));
        assert!(matches!(
            AudioCodecPreferenceEnv::from_str("opus"),
            Ok(AudioCodecPreferenceEnv::Opus)
        ));
    }

    #[test]
    fn only_an_absent_or_empty_token_disables_authentication() {
        assert!(token_hash("").unwrap().is_none());
        for value in [" ", "short", "not a valid credential", &"x".repeat(1025)] {
            assert!(token_hash(value).is_err());
        }
        assert!(
            token_hash(&uuid::Uuid::new_v4().to_string())
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn missing_values_fall_back_to_defaults() {
        let port = setting("SNATCHR_TEST_MISSING_PORT", 4242_u16).unwrap();
        let quality = preference("SNATCHR_TEST_MISSING_QUALITY", VideoQualityEnv::Worst);

        assert_eq!(port, 4242);
        assert!(matches!(quality, VideoQualityEnv::Worst));
    }
}
