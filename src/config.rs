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
#[strum(serialize_all = "lowercase")]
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
#[strum(serialize_all = "lowercase")]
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
    /*
     * Load configuration from environment variables.
     * Falls back to default values when environment variables are missing or invalid.
     */
    pub fn from_env() -> Self {
        if let Err(error) = dotenv()
            && !error.not_found()
        {
            panic!("Could not load .env. Check its permissions and syntax");
        }
        let default = Self::default();

        Self {
            token_hash: match env::var("SNATCHR_API_TOKEN") {
                Ok(value) if !value.is_empty() => {
                    use sha2::{Digest, Sha256};
                    assert!(
                        (16..=1024).contains(&value.len())
                            && value.bytes().all(|b| b.is_ascii_graphic()),
                        "SNATCHR_API_TOKEN must contain 16 to 1024 visible ASCII characters without spaces"
                    );
                    Some(Sha256::digest(value.as_bytes()).into())
                }
                Err(env::VarError::NotUnicode(_)) => panic!("Invalid SNATCHR_API_TOKEN"),
                _ => None,
            },
            port: parse_env("PORT", default.port),
            host: parse_env("HOST", default.host),
            external_url: parse_env("EXTERNAL_URL", default.external_url),
            use_https: parse_env("USE_HTTPS", default.use_https),
            download_dir: parse_env("DOWNLOAD_DIR", default.download_dir),
            cleanup_after_minutes: parse_env(
                "CLEANUP_AFTER_MINUTES",
                default.cleanup_after_minutes,
            ),
            video_quality: parse_env_enum("VIDEO_QUALITY", VideoQualityEnv::Best).into(),
            video_codec: parse_env_codec_enum("VIDEO_CODEC", VideoCodecPreferenceEnv::VP9).into(),
            audio_quality: parse_env_enum("AUDIO_QUALITY", AudioQualityEnv::Best).into(),
            audio_codec: parse_env_codec_enum("AUDIO_CODEC", AudioCodecPreferenceEnv::Opus).into(),
            max_concurrent_downloads: parse_env(
                "MAX_CONCURRENT_DOWNLOADS",
                default.max_concurrent_downloads,
            ),
            timeout_seconds: parse_env("TIMEOUT_SECONDS", default.timeout_seconds),
            enable_web_ui: parse_env("ENABLE_WEB_UI", default.enable_web_ui),
            allow_private_networks: parse_env(
                "ALLOW_PRIVATE_NETWORKS",
                default.allow_private_networks,
            ),
            ytdlp_auto_update: parse_env("YTDLP_AUTO_UPDATE", default.ytdlp_auto_update),
        }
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
        if self.host.trim().is_empty() || self.host.chars().any(char::is_whitespace) {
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
                    && !self.external_url.chars().any(char::is_control)
            })
        {
            return Err(
                "EXTERNAL_URL must be an HTTP(S) base URL without credentials, query or fragment",
            );
        }
        Ok(())
    }
}

/*
 * Generic helper to parse an environment variable of type T.
 * Returns default value if the variable is missing or parsing fails.
 */
fn parse_env<T>(key: &str, default: T) -> T
where
    T: std::str::FromStr + Clone,
{
    env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/*
 * Helper to parse environment variables into enums (which implement FromStr).
 * Returns default enum value if parsing fails.
 */
fn parse_env_enum<T>(key: &str, default: T) -> T
where
    T: std::str::FromStr,
{
    env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/*
 * Helper to parse environment variables into codec enums (lowercase).
 * Returns default enum value if parsing fails.
 */
fn parse_env_codec_enum<T>(key: &str, default: T) -> T
where
    T: std::str::FromStr,
{
    env::var(key)
        .ok()
        .and_then(|v| v.to_lowercase().parse().ok())
        .unwrap_or(default)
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
    fn codec_enums_use_lowercase_names() {
        let video_codec = parse_env_codec_enum(
            "SNATCHR_TEST_MISSING_VIDEO_CODEC",
            VideoCodecPreferenceEnv::AV1,
        );
        let audio_codec = parse_env_codec_enum(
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
    fn invalid_or_missing_values_fall_back_to_defaults() {
        let port = parse_env("SNATCHR_TEST_MISSING_PORT", 4242_u16);
        let quality = parse_env_enum("SNATCHR_TEST_MISSING_QUALITY", VideoQualityEnv::Worst);

        assert_eq!(port, 4242);
        assert!(matches!(quality, VideoQualityEnv::Worst));
    }
}
