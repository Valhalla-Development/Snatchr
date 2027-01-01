<div align="center">
  <img id="top" src="https://share.valhalladev.org/u/Snatchr.png" width="100%" alt="Snatchr Banner">

# 🎬 Snatchr: Lightning-Fast Video Downloader! ⚡

  <p>
    <a href="https://discord.gg/Q3ZhdRJ"><img src="https://img.shields.io/discord/495602800802398212.svg?colorB=5865F2&logo=discord&logoColor=white&style=for-the-badge" alt="Discord"></a>
    <a href="https://github.com/Valhalla-Development/Snatchr/stargazers"><img src="https://img.shields.io/github/stars/Valhalla-Development/Snatchr.svg?style=for-the-badge&color=yellow" alt="Stars"></a>
    <a href="https://github.com/Valhalla-Development/Snatchr/network/members"><img src="https://img.shields.io/github/forks/Valhalla-Development/Snatchr.svg?style=for-the-badge&color=orange" alt="Forks"></a>
    <a href="https://github.com/Valhalla-Development/Snatchr/issues"><img src="https://img.shields.io/github/issues/Valhalla-Development/Snatchr.svg?style=for-the-badge&color=red" alt="Issues"></a>
    <a href="https://github.com/Valhalla-Development/Snatchr/blob/main/LICENSE"><img src="https://img.shields.io/github/license/Valhalla-Development/Snatchr.svg?style=for-the-badge&color=blue" alt="License"></a>
    <br>
    <a href="https://app.codacy.com/gh/Valhalla-Development/Snatchr/dashboard?utm_source=gh&utm_medium=referral&utm_content=&utm_campaign=Badge_grade"><img src="https://img.shields.io/codacy/grade/c9e654da36684620b3f6ef6d6afa8216?style=for-the-badge&color=brightgreen" alt="Codacy"></a>
    <a href="#"><img src="https://img.shields.io/badge/Powered%20by-Axum-5865F2?style=for-the-badge&logo=rust&logoColor=white" alt="Powered by Axum"></a>
    <a href="#"><img src="https://img.shields.io/badge/Made%20with-Rust-3178C6?style=for-the-badge&logo=rust&logoColor=white" alt="Made with Rust"></a>
  </p>

  <p><em>A blazing-fast HTTP API for downloading video and audio from multiple sites with automatic cleanup, file serving, and a modern web interface!</em></p>
</div>

---
## 🌟 Welcome to Snatchr, the Ultimate Video Download API!

This project provides a robust HTTP API for downloading video and audio from multiple sites using [yt-dlp](https://github.com/yt-dlp/yt-dlp), built with [Rust](https://www.rust-lang.org/) and [Axum](https://github.com/tokio-rs/axum) for maximum performance and reliability.

## Confirmed working sources

Public examples from these sources have been downloaded and decoded by FFmpeg in the live test suite:

| Source | Verified media |
| --- | --- |
| YouTube | Video with audio |
| TikTok | Video |
| Instagram | Public reel |
| SoundCloud | Audio track |
| Facebook | Public video |
| X / Twitter | Public video |
| Reddit | Video with separate audio and silent video |

These checks confirm the tested examples. Individual posts can require login, expire, or become unavailable. Other yt-dlp sources may work, but are not part of this confirmed list.

If a source is broken, [open an issue](https://github.com/Valhalla-Development/Snatchr/issues/new) with a public URL, the Snatchr revision, your yt-dlp binary version, and the error. We will investigate and fix it. Remove cookies, tokens, and signed CDN URLs from any logs you share.

## Why Snatchr uses a Rust yt-dlp fork

Snatchr uses [our Rust wrapper fork](https://github.com/Valhalla-Development/yt-dlp), based on [boul2gom/yt-dlp](https://github.com/boul2gom/yt-dlp), together with the [Python yt-dlp binary](https://github.com/yt-dlp/yt-dlp). Python yt-dlp supplies the site extractors. The Rust fork fixes how Snatchr reads metadata, selects formats, and downloads media: optional metadata, decimal durations and timestamps, unlabeled MP4 formats, protected CDN requests, DASH/HLS merging, silent video, audio-only sources, and output-directory handling.

Snatchr uses the fork for its media models, format selection, direct HTTP transfers and tool installation. Snatchr manages the yt-dlp and FFmpeg processes for metadata, extractor downloads and merging so that a deadline can stop the active process. The crates.io wrapper lacks the fork fixes. The Git dependency and `Cargo.lock` select the wrapper revision independently of the installed executables.

## 🎮 Features That Power Your Downloads

<table>
  <tr>
    <td width="50%">
      <h3>🚀 Lightning-Fast Downloads</h3>
      <p>Powered by yt-dlp with concurrent downloads and optimized performance settings.</p>
    </td>
    <td width="50%">
      <h3>📁 Automatic File Serving</h3>
      <p>Direct HTTP access to downloaded files with streaming support.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <h3>🌐 Modern Web Interface</h3>
      <p>Queue up to ten links, preview audio and video, and retry unfinished downloads.</p>
    </td>
    <td width="50%">
      <h3>🔧 Configurable Quality</h3>
      <p>Choose video/audio quality, codecs, and format preferences through environment configuration.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <h3>🧹 Smart Cleanup System</h3>
      <p>Automated cleanup of old downloads with configurable retention periods and scheduling.</p>
    </td>
    <td width="50%">
      <h3>⚡ Intelligent Caching</h3>
      <p>Reuse completed media by source ID while it remains cached.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <h3>📊 Comprehensive Logging</h3>
      <p>Detailed request tracking, error handling, and performance monitoring with structured logging.</p>
    </td>
    <td width="50%">
      <h3>🎯 Request Tracking</h3>
      <p>Match API responses to logs and poll or cancel long downloads using their job IDs.</p>
    </td>
  </tr>
</table>

## 🚀 Requirements

- [Rust](https://rustup.rs/) with the current stable toolchain (edition 2024 and locked dependencies)

## 🌐 Web Interface

Open [localhost:3000](http://localhost:3000) after starting the server. Use a reachable host name in your browser even if the server listens on `0.0.0.0`. The interface, scripts and styles ship inside the server binary.

![Snatchr’s link box with the headphone hamster, server status and Quick guide](docs/web-interface.jpg)

1. Paste or drop up to ten video or audio links, one per line. Use the clipboard button to append more links. The counter ignores duplicates. Press **Shift+Enter** for another line and **Enter** to submit.
2. Follow each file in the queue while the hamster runs. **Stop after this file** finishes the current download. **Cancel now** asks the server to cancel the active background job and stops the queue. Both leave unfinished links in the field for retry.
3. Preview a result, download the file or copy its link. The preview shows duration and video dimensions when available. Choose a recent item to play it again. If playback fails, use **Restore source link** to retry the download.

Open **Quick guide** for keyboard shortcuts. Outside a text field, press **/** to focus the input or **?** to open the guide. The hamster respects your device’s reduced motion setting.

The last ten results and their source links stay in memory in the current tab. Reloading or signing out clears the list. Clearing history leaves files on the server. **Copy link** never includes credentials, so recipients still need access to protected servers.

Set `ENABLE_WEB_UI=false` to replace the form with a short API reference. The HTTP endpoints continue to work.

[Earlier web interface walkthrough](https://github.com/user-attachments/assets/77745296-b7db-4814-93c2-5002b0eabd56)

## 📱 iOS Shortcut (Beta)

Download videos directly from your Apple device with our iOS Shortcut integration!

**🔗 Download:** [Snatchr iOS Shortcut](https://www.icloud.com/shortcuts/f6947179d5534406ad3c57b59ce2815c)

### ⚙️ Setup Instructions

1. **Configure Server URL:** After downloading, open the shortcut and set `EXTERNAL_URL` in the dictionary at the top to your own Snatchr server URL
   - Include the `/download` endpoint (e.g., `https://your-server.com/download`)

2. **Codec Compatibility:** For automatic saving to your photo gallery, ensure your Snatchr instance uses compatible codecs:
   - **Video:** `AVC1` (recommended)
   - **Audio:** `AAC` (recommended)

3. **Alternative Save Method:** If you experience issues with gallery saving, edit the shortcut and change `Save URL to Recents` to `Save File` instead

> **Note:** This shortcut is currently in beta. Please report any issues on our [GitHub Issues](https://github.com/Valhalla-Development/Snatchr/issues) page. 


## 🛠️ Setup Guide

<details>
<summary>🐳 Deploy with Docker</summary>
<br>

1. Download the <a href="https://github.com/Valhalla-Development/Snatchr/blob/main/docker-compose.yml">docker-compose.yml</a> file or clone the repository:

   ```bash
   git clone https://github.com/Valhalla-Development/Snatchr.git
   cd Snatchr
   ```

2. Review [server configuration](#server-configuration) and restrict host exposure before starting the service.

3. Run with Docker Compose:
   ```bash
   docker compose up -d
   ```

4. With the default port, open <a href="http://localhost:3000">http://localhost:3000</a>.
</details>

<details>
<summary>🚀 Build Locally (Rust)</summary>
<br>

1. <a href="https://github.com/Valhalla-Development/Snatchr/releases">Download</a> the latest release or clone the repository:

   ```bash
   git clone https://github.com/Valhalla-Development/Snatchr.git
   ```

2. Navigate to the project directory:
   ```bash
   cd Snatchr
   ```

3. Install <a href="https://www.rust-lang.org/">Rust</a> (if not already installed):
   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

4. Review the configuration defaults below. A local `.env` file is optional.

5. Build the project:
   ```bash
   cargo build --release --locked
   ```

6. Run the server:
   ```bash
   cargo run --release --locked
   ```
</details>

## Server configuration

Environment variables take precedence over a local `.env` file. Restart after changes. Malformed limits, flags, tokens and external URLs stop startup and identify the setting. Unknown quality or codec preferences retain their existing fallback.

| Setting | Native default | Purpose |
| --- | --- | --- |
| `HOST`, `PORT` | `0.0.0.0`, `3000` | Listen address and port. Use `HOST=127.0.0.1` for a local-only native server. |
| `EXTERNAL_URL` | empty | Public base for returned file links, including any proxy prefix. Omit `/download` here. |
| `USE_HTTPS` | `false` | Use HTTPS for generated links when no external URL is set. Configure TLS at your proxy. |
| `SNATCHR_API_TOKEN` | empty | Optional shared bearer credential. Empty leaves anonymous access enabled. |
| `ENABLE_WEB_UI` | `true` | Serve the download form. |
| `DOWNLOAD_DIR` | `./downloads` | Dedicated writable media directory, created at startup even if cleanup is off. |
| `CLEANUP_AFTER_MINUTES` | `10` | Retention since last use. Set to `0` to disable automatic cleanup. Compose defaults to `120`. |
| `MAX_CONCURRENT_DOWNLOADS` | `5` | Server-wide limit across synchronous and background jobs, minimum 1. |
| `TIMEOUT_SECONDS` | `300` | Deadline for each job, including extraction, minimum 1. Compose and the example environment use `600`. |
| `ALLOW_PRIVATE_NETWORKS` | `false` | Opt in to local or private media hosts on a trusted network. |
| `YTDLP_AUTO_UPDATE` | `true` | Check for yt-dlp updates at startup and daily. Missing tools still install on demand when disabled. |
| `VIDEO_QUALITY`, `AUDIO_QUALITY` | `Best` | Choose `Best`, `High`, `Medium`, `Low` or `Worst` independently. |
| `VIDEO_CODEC` | `VP9` | Choose `VP9`, `AVC1`, `AV1` or `Any`. |
| `AUDIO_CODEC` | `Opus` | Choose `Opus`, `AAC`, `MP3` or `Any`. |

### Access and network boundaries

The default listener accepts anonymous requests from any network that can reach it. Access is shared across users, including cached files and jobs. Restrict the listener or firewall before exposing an instance. For shared access, set `SNATCHR_API_TOKEN` to a long, randomly generated value through your secret manager or server environment. Snatchr accepts 16 to 1024 visible ASCII characters without spaces. Use HTTPS and keep tokens out of URLs, logs and source control.

- **API clients** send `Authorization: Bearer <token>` on download, job and file requests. This includes fetching the returned file. The stock iOS Shortcut requires anonymous access unless you adapt both requests to send this header.
- **Browser clients** exchange the token at `POST /session` for a revocable, 12-hour HttpOnly cookie. `GET /session` reports whether authentication is required and the caller is signed in. `DELETE /session` signs out. HTTPS public URLs or `USE_HTTPS=true` enable the Secure cookie flag. Sessions are process-local and limited to 256. Restarting clears them.
- **Reverse proxies** should route the UI, `/download`, `/jobs/`, `/files/`, `/session` and `/health` to the same instance. For a mount such as `https://example.org/snatchr`, set that exact server `EXTERNAL_URL` and strip `/snatchr` before forwarding. Preserve authorization, cookie, range and preference headers. The public health probe reports process liveness independently of authentication and upstream availability.

HTTP(S) media links with embedded credentials are rejected. By default, Snatchr checks submitted hosts and selected stream URLs for non-public addresses before fetching. If you previously downloaded from a LAN server, review `ALLOW_PRIVATE_NETWORKS`. Extractors can follow redirects, resolve a host again or fetch additional resources. Enforce outbound network restrictions independently, especially on shared instances. See [OWASP guidance on outbound request filtering](https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html).

### Docker and tools

Compose publishes `PORT` on the same host and container port. Set `SNATCHR_BIND_ADDRESS=127.0.0.1` to limit host exposure. The existing `./downloads:/app/downloads` bind mount stays in place. Use a dedicated directory and one writer per volume. The image supports UID/GID `10001:10001` if the host directory is writable by that user. Existing bind mounts keep their ownership.

The supplied Compose file points at the published image. To test a local checkout, build with `docker build -t snatchr:local .` and use that image in a local Compose override. Check interpolation with `docker compose config --quiet`. Avoid printing expanded configuration when a credential is present. Allow at least 35 seconds for active requests to drain on shutdown.

Snatchr reuses `libs/yt-dlp` and `libs/ffmpeg` in the working directory. Preinstall trusted executable versions of both tools and disable auto-update to control versions or avoid installation requests. In Docker, mount them under `/app/libs`. The Rust wrapper revision is locked separately from these executables. The first tool installation requires outbound access to the release hosts. An update failure leaves the server available for cached requests.

The pinned wrapper still depends on `zip` v8.6.0. Its FFmpeg installer reads entries individually from a release archive. It does not accept ZIP uploads. [RustSec lists archive extraction advisories](https://rustsec.org/advisories/RUSTSEC-2026-0546.html) with fixes outside the wrapper's current dependency range. Preinstalling FFmpeg avoids this installation path. The wrapper also pulls in [chrono](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) and [paste](https://rustsec.org/advisories/RUSTSEC-2024-0436.html), which have maintenance notices. Recheck these dependencies when updating the fork.

## 📡 API Usage

### Download one video or audio item

```bash
curl -X POST "http://localhost:3000/download" \
  -H "Content-Type: application/json" \
  -d '{"url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ"}'
```

The default request waits for completion. With `EXTERNAL_URL=http://localhost:3000`, a successful response looks like this.

```json
{
  "success": true,
  "file_url": "http://localhost:3000/files/youtube~dQw4w9WgXcQ/file_name.mp4",
  "job_id": "0cba7926-bc39-4b0b-b755-8bb45e2a4e3f",
  "cached": false
}
```

Send a single public media URL, up to 16 KiB, in a JSON body up to 64 KiB. Snatchr requests one item per link. Use the returned `file_url` directly. Audio-only sources can return containers such as M4A. Fetch the file with GET, append `?stream=true` for inline playback or use HEAD to inspect it. Single byte ranges support seeking and resuming.

Always check `success`. For compatibility, an invalid link, an extractor failure or a timeout can return HTTP 200 with `success: false`, `code` and `error`. Request errors use HTTP 400, 413, 415 or 422. Missing or invalid authentication returns 401. When capacity is full, HTTP 429 includes a `Retry-After` delay in seconds. Every routed response includes `X-Request-Id`. The initial download request ID matches its job ID in the logs.

### Background downloads

Add `Prefer: respond-async` to the same POST to avoid a long-running HTTP connection. The web interface uses this mode. The usual validation, access and concurrency checks run before acceptance.

| Request | Result |
| --- | --- |
| `POST /download` with the preference | HTTP 202 with `job_id`, `status: "running"` and a relative `Location` resolved against the request URL. |
| `GET /jobs/{job_id}` | HTTP 202 while running. Wait for `Retry-After` before polling again. A finished job returns the same result as a synchronous download. |
| `DELETE /jobs/{job_id}` | HTTP 204 cancels a running job or forgets its result. Published files stay cached. |
| Unknown, removed or expired job | HTTP 404. |

Retry interrupted status requests with GET. A second POST starts a separate request. Results are held in memory for up to ten minutes, capped at 256 completed jobs. Restarting clears job state. A result records the outcome at completion. File retention is independent.

## 🧹 Cache and cleanup

- New platform entries use directories such as `youtube~dQw4w9WgXcQ`. Existing platform ID directories and direct file links remain usable without a migration. Generic media links use a digest of the full URL to distinguish identical filenames from different locations.
- Completed files of at least 1 KiB are eligible for reuse. Snatchr publishes from a private staging directory after the download finishes. A second request for the same ID can reuse the first result.
- Cache hits, downloads and previews refresh `.last_accessed`. Cleanup checks at startup and periodically, skips active jobs, and leaves unrelated files, mixed folders, symlinks and the reserved `cache/` directory alone. Unmarked legacy media becomes eligible after its first use. Keep personal media outside `DOWNLOAD_DIR`.
- Disabling cleanup leaves storage management to the operator. Keep an eye on free disk space, especially for large queues.

## Tests

Run the local checks from the repository root.

```bash
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
bun test src/routes/download.test.js
cargo build --release --locked
docker compose config --quiet
```

On Unix, the following opt-in test uses `yt-dlp`, `ffmpeg` and `curl` on PATH. It starts the real binary in an isolated directory, downloads synthetic video and audio from a loopback source, checks offline cache reuse and byte ranges, and decodes both files.

```bash
cargo test --locked --test local_media -- --ignored
```

The separate live tests download public examples from all seven confirmed sources. They require `libs/yt-dlp` and `libs/ffmpeg` and depend on upstream availability. Run them serially to limit concurrent network requests.

```bash
cargo test --locked downloads_real_ -- --ignored --test-threads=1
```

To replace an expired public example, set `SNATCHR_TEST_YOUTUBE_URL`, `SNATCHR_TEST_TIKTOK_URL`, `SNATCHR_TEST_INSTAGRAM_URL`, `SNATCHR_TEST_SOUNDCLOUD_URL`, `SNATCHR_TEST_FACEBOOK_URL`, `SNATCHR_TEST_X_URL`, `SNATCHR_TEST_REDDIT_URL`, or `SNATCHR_TEST_REDDIT_SILENT_URL`. Live checks are ignored by default because site availability can change independently of Snatchr.

## 🤝 Contributing

We welcome contributions to improve Snatchr! If you'd like to contribute:

1. Fork the repository
2. Create a new branch for your feature or bug fix:
   ```bash
   git checkout -b feature/your-feature-name
   ```
3. Make your changes and commit them with a clear, descriptive message:
   ```bash
   git commit -m '✨ (downloads): Add support for a source'
   ```
4. Push your changes to your fork:
   ```bash
   git push origin feature/your-feature-name
   ```
5. Open a Pull Request against the main repository's `main` branch

Please ensure your code adheres to the project's coding standards and include tests for new features or bug fixes where applicable. We appreciate detailed descriptions in your Pull Request to help with the review process.

## 📜 License

This project is licensed under the GPL-3.0 License - see the LICENSE file for details. (It's mostly "Share the love, and keep it open!")

## 🙏 Acknowledgements

- [yt-dlp](https://github.com/yt-dlp/yt-dlp) for the powerful video download engine
- [Axum](https://github.com/tokio-rs/axum) for the high-performance web framework
- [Tokio](https://tokio.rs/) for the async runtime
- [Rust](https://www.rust-lang.org/) for the blazing-fast and memory-safe foundation
- All contributors who help improve this project

## 🚀 What's Next?

We're constantly working to make Snatchr even better! Here's what we're cooking up:

### 🎯 Upcoming Features
- **🌐 More Confirmed Sources** - Expand live coverage and fix reported source failures

### 🤝 Community Ideas
Have a feature request or idea? We'd love to hear it! Open an issue or join our [Discord](https://discord.gg/Q3ZhdRJ) to discuss.

---

## 📬 Support & Community

Got questions or need help? Join our [Discord server](https://discord.gg/Q3ZhdRJ) for support and to connect with other bot developers!

---

<div align="center">

💻 Crafted with ❤️ by [Valhalla-Development](https://github.com/Valhalla-Development)

[🐛 Spotted an issue?](https://github.com/Valhalla-Development/Snatchr/issues/new?assignees=&labels=bug&projects=&template=bug_report.yml&title=%5BBUG%5D+Short+Description) | [💡 Got an idea?](https://github.com/Valhalla-Development/Snatchr/issues/new?assignees=&labels=enhancement&projects=&template=feature_request.yml&title=%5BFeature%5D+Short+Description) | [🤔 Need help?](https://discord.gg/Q3ZhdRJ)

<a href="#top">🔝 Back to Top</a>
</div>
