//! Local HTTP relay for streams and images.
//!
//! The webview can't fetch provider streams directly: providers send no CORS
//! headers and usually serve plain http. Everything goes through this relay on
//! 127.0.0.1, which adds CORS headers, forwards Range requests (for seeking in
//! movies) and rewrites HLS playlists so their segments also go through it.
//! Requests must carry a random per-launch token, so other local software
//! can't use the relay.

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use reqwest::Url;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct ProxyState {
    token: String,
    base: String,
    client: reqwest::Client,
    /// Path to an ffmpeg binary, if one is available for in-app transcoding.
    ffmpeg: Option<String>,
    /// The one live transcode session (the app plays one thing at a time).
    hls: Arc<Mutex<Option<HlsSession>>>,
}

/// A running ffmpeg producing an HLS playlist + segments in its own temp dir.
struct HlsSession {
    id: String,
    dir: PathBuf,
    child: tokio::process::Child,
}

impl Drop for HlsSession {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Starts the relay and returns its base URL, e.g. `http://127.0.0.1:51234/<token>`.
pub async fn start(client: reqwest::Client, ffmpeg: Option<String>) -> std::io::Result<String> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let base = format!("http://127.0.0.1:{port}/{token}");

    let state = ProxyState {
        token,
        base: base.clone(),
        client,
        ffmpeg,
        hls: Arc::new(Mutex::new(None)),
    };
    let app = Router::new()
        .route("/{token}/p", get(relay).options(preflight))
        .route("/{token}/hlsstart", get(hls_start).options(preflight))
        .route("/{token}/hlsstop", get(hls_stop).options(preflight))
        .route("/{token}/hls/{id}/{file}", get(hls_file).options(preflight))
        .with_state(state);

    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            eprintln!("stream relay stopped: {e}");
        }
    });
    Ok(base)
}

pub fn proxied(base: &str, upstream: &str) -> String {
    let encoded: String = url::form_urlencoded::byte_serialize(upstream.as_bytes()).collect();
    format!("{base}/p?u={encoded}")
}

fn cors(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Content-Length, Content-Range, Accept-Ranges"),
    );
    res
}

async fn preflight() -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    let h = res.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, OPTIONS"));
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("*"));
    res
}

fn fail(status: StatusCode, msg: impl Into<String>) -> Response {
    cors((status, msg.into()).into_response())
}

async fn relay(
    State(st): State<ProxyState>,
    Path(token): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if token != st.token {
        return fail(StatusCode::FORBIDDEN, "bad token");
    }
    let Some(raw) = q.get("u") else {
        return fail(StatusCode::BAD_REQUEST, "missing u");
    };
    let url = match Url::parse(raw) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => u,
        _ => return fail(StatusCode::BAD_REQUEST, "bad url"),
    };

    let mut req = st.client.get(url.clone());
    if let Some(range) = headers.get(header::RANGE) {
        req = req.header(header::RANGE, range.clone());
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => return fail(StatusCode::BAD_GATEWAY, e.to_string()),
    };

    let status = resp.status();
    let final_url = resp.url().clone();
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_playlist = content_type.contains("mpegurl")
        || final_url.path().ends_with(".m3u8")
        || url.path().ends_with(".m3u8");

    if is_playlist && status.is_success() {
        let text = match resp.text().await {
            Ok(t) => t,
            Err(e) => return fail(StatusCode::BAD_GATEWAY, e.to_string()),
        };
        let body = rewrite_playlist(&text, &final_url, &st.base);
        let mut res = (status, body).into_response();
        res.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/vnd.apple.mpegurl"),
        );
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        return cors(res);
    }

    let mut out = Response::builder().status(status);
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(v) = resp.headers().get(&name) {
            out = out.header(name, v.clone());
        }
    }
    match out.body(Body::from_stream(resp.bytes_stream())) {
        Ok(res) => cors(res),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Points every URI in an HLS playlist back at the relay, resolved against the
/// playlist's final URL (after redirects), so relative segment paths still work.
fn rewrite_playlist(text: &str, playlist_url: &Url, base: &str) -> String {
    let resolve = |u: &str| -> String {
        match playlist_url.join(u.trim()) {
            Ok(abs) => proxied(base, abs.as_str()),
            Err(_) => u.to_string(),
        }
    };

    let mut out = String::with_capacity(text.len() * 2);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        if trimmed.starts_with('#') {
            out.push_str(&rewrite_uri_attrs(trimmed, &resolve));
        } else {
            out.push_str(&resolve(trimmed));
        }
        out.push('\n');
    }
    out
}

/// Rewrites `URI="..."` attributes in tags like #EXT-X-KEY and #EXT-X-MEDIA.
fn rewrite_uri_attrs(line: &str, resolve: &dyn Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find("URI=\"") {
        let start = i + 5;
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        match after.find('"') {
            Some(end) => {
                out.push_str(&resolve(&after[..end]));
                rest = &after[end..];
            }
            None => {
                rest = after;
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

// ---------- In-app transcoding (HLS) ----------
//
// The webview (WKWebView on macOS especially) won't play a streamed fragmented
// MP4 from a pipe, but it plays HLS reliably via hls.js — the same path live TV
// uses. So ffmpeg writes an HLS playlist + segments into a temp dir, and the
// relay serves them. The app plays one thing at a time, so there's a single
// session slot; starting a new one tears down the old ffmpeg and its files.

/// Starts an ffmpeg HLS transcode and returns the session id (plain text).
///
/// `mode=audio` copies the video and only re-encodes audio to AAC (cheap; fixes
/// MKV / AC3 / DTS). `mode=full` also re-encodes video to H.264 (for HEVC etc.).
/// `start` seeks by starting ffmpeg at that offset in seconds.
async fn hls_start(
    State(st): State<ProxyState>,
    Path(token): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if token != st.token {
        return fail(StatusCode::FORBIDDEN, "bad token");
    }
    let Some(ffmpeg) = st.ffmpeg.as_ref() else {
        return fail(StatusCode::NOT_IMPLEMENTED, "no ffmpeg");
    };
    let Some(raw) = q.get("u") else {
        return fail(StatusCode::BAD_REQUEST, "missing u");
    };
    let url = match Url::parse(raw) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => u,
        _ => return fail(StatusCode::BAD_REQUEST, "bad url"),
    };
    let full = q.get("mode").map(|m| m == "full").unwrap_or(false);
    let start = q
        .get("start")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0 && *s < 86_400.0);

    let id = uuid::Uuid::new_v4().simple().to_string();
    let dir = std::env::temp_dir().join(format!("tuner-hls-{id}"));
    if std::fs::create_dir_all(&dir).is_err() {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, "mkdir failed");
    }

    // Feed ffmpeg from our relay, not the provider directly (right user-agent,
    // follows redirects, handles TLS).
    let input = proxied(&st.base, url.as_str());
    let stderr = std::fs::File::create(std::env::temp_dir().join("tuner-ffmpeg.log"))
        .map(std::process::Stdio::from)
        .unwrap_or_else(|_| std::process::Stdio::null());

    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stderr(stderr)
        .stdout(std::process::Stdio::null())
        .args(["-hide_banner", "-loglevel", "error"]);
    // Limit probing so playback starts quickly on a slow remote source.
    cmd.args(["-analyzeduration", "3000000", "-probesize", "5000000"]);
    if let Some(s) = start {
        cmd.arg("-ss").arg(format!("{s:.3}"));
    }
    cmd.arg("-i").arg(&input);
    if full {
        cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-g", "48", "-sc_threshold", "0"]);
    } else {
        cmd.args(["-c:v", "copy"]);
    }
    cmd.args(["-c:a", "aac", "-ac", "2", "-b:a", "192k"]);
    cmd.args([
        "-f", "hls",
        "-hls_time", "2",
        "-hls_list_size", "0",
        "-hls_flags", "independent_segments+temp_file",
        "-hls_segment_type", "mpegts",
    ]);
    cmd.arg("-hls_segment_filename").arg(dir.join("s%05d.ts"));
    cmd.arg(dir.join("index.m3u8"));

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, format!("ffmpeg: {e}")),
    };

    // Install as the single active session; dropping the old one kills it and
    // removes its files.
    let playlist = dir.join("index.m3u8");
    *st.hls.lock().unwrap() = Some(HlsSession { id: id.clone(), dir, child });

    // Wait until the playlist exists and lists a segment, so the player never
    // sees a 404 and gives up. A remote movie can take a while to start.
    for _ in 0..80 {
        if let Ok(txt) = std::fs::read_to_string(&playlist) {
            if txt.contains(".ts") {
                return cors((StatusCode::OK, id).into_response());
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    }

    // Timed out: ffmpeg never produced a segment. Report its error and clean up.
    let log = std::fs::read_to_string(std::env::temp_dir().join("tuner-ffmpeg.log")).unwrap_or_default();
    *st.hls.lock().unwrap() = None;
    fail(StatusCode::GATEWAY_TIMEOUT, format!("transcode produced nothing. {log}"))
}

/// Serves a file (playlist or segment) from the active HLS session's temp dir.
async fn hls_file(State(st): State<ProxyState>, Path((token, id, file)): Path<(String, String, String)>) -> Response {
    if token != st.token {
        return fail(StatusCode::FORBIDDEN, "bad token");
    }
    // Only hex ids and simple segment/playlist names — no path traversal.
    if !id.chars().all(|c| c.is_ascii_hexdigit())
        || !file.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        || file.contains("..")
    {
        return fail(StatusCode::BAD_REQUEST, "bad path");
    }
    // Resolve the dir from the active session (so stale ids can't be read).
    let dir = {
        let guard = st.hls.lock().unwrap();
        match guard.as_ref() {
            Some(s) if s.id == id => s.dir.clone(),
            _ => return fail(StatusCode::NOT_FOUND, "no session"),
        }
    };
    let path = dir.join(&file);
    let bytes = match tokio::fs::read(&path).await {
        Ok(b) => b,
        Err(_) => return fail(StatusCode::NOT_FOUND, "not ready"), // hls.js retries
    };
    let ct = if file.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if file.ends_with(".ts") {
        "video/mp2t"
    } else {
        "application/octet-stream"
    };
    let mut res = ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "no-store")], bytes).into_response();
    res = cors(res);
    res
}

/// Stops and cleans up the active HLS session (called when the player closes),
/// so a lingering ffmpeg doesn't keep transcoding after playback stops.
async fn hls_stop(State(st): State<ProxyState>, Path(token): Path<String>) -> Response {
    if token != st.token {
        return fail(StatusCode::FORBIDDEN, "bad token");
    }
    *st.hls.lock().unwrap() = None;
    cors(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_segments_and_keys() {
        let base = "http://127.0.0.1:1/t";
        let pl = Url::parse("http://host:8080/live/u/p/1.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\nseg1.ts\nhttp://cdn/x/seg2.ts\n";
        let out = rewrite_playlist(text, &pl, base);
        assert!(out.contains(&proxied(base, "http://host:8080/live/u/p/key.bin")));
        assert!(out.contains(&proxied(base, "http://host:8080/live/u/p/seg1.ts")));
        assert!(out.contains(&proxied(base, "http://cdn/x/seg2.ts")));
        assert!(out.starts_with("#EXTM3U\n"));
    }

    /// Runs a fake provider and checks the relay end to end: token check,
    /// playlist rewriting, and Range passthrough (needed for seeking in movies).
    #[tokio::test]
    async fn relays_playlists_and_ranges() {
        async fn playlist() -> impl IntoResponse {
            ([(header::CONTENT_TYPE, "application/x-mpegURL")], "#EXTM3U\n#EXTINF:6,\nseg1.ts\n")
        }
        async fn movie(headers: HeaderMap) -> Response {
            let body = b"0123456789";
            match headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
                Some("bytes=2-5") => Response::builder()
                    .status(StatusCode::PARTIAL_CONTENT)
                    .header(header::CONTENT_RANGE, "bytes 2-5/10")
                    .header(header::ACCEPT_RANGES, "bytes")
                    .body(Body::from(&body[2..6]))
                    .unwrap(),
                _ => Response::new(Body::from(&body[..])),
            }
        }
        let upstream = Router::new()
            .route("/live/u/p/1.m3u8", get(playlist))
            .route("/movie/u/p/2.mp4", get(movie));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, upstream).await.unwrap() });

        let client = reqwest::Client::new();
        let base = start(client.clone(), None).await.unwrap();

        // Playlist: segment URL is rewritten to go back through the relay.
        let res = client.get(proxied(&base, &format!("{up}/live/u/p/1.m3u8"))).send().await.unwrap();
        assert_eq!(res.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let text = res.text().await.unwrap();
        assert!(text.contains(&proxied(&base, &format!("{up}/live/u/p/seg1.ts"))), "{text}");

        // Range request passes through with 206 and Content-Range.
        let res = client
            .get(proxied(&base, &format!("{up}/movie/u/p/2.mp4")))
            .header(header::RANGE, "bytes=2-5")
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(res.headers()[header::CONTENT_RANGE], "bytes 2-5/10");
        assert_eq!(res.text().await.unwrap(), "2345");

        // Wrong token is rejected.
        let bad = base.rsplit_once('/').unwrap().0.to_string() + "/nope";
        let res = client.get(proxied(&bad, &format!("{up}/movie/u/p/2.mp4"))).send().await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    /// Serves a real MKV (H.264 + AC3) and checks the HLS transcode produces a
    /// valid playlist and a playable segment. Skips if ffmpeg isn't installed.
    #[tokio::test]
    async fn transcodes_mkv_to_hls() {
        if which("ffmpeg").is_none() {
            eprintln!("skipping: ffmpeg not found");
            return;
        }
        let dir = std::env::temp_dir().join(format!("tuner-xc-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let mkv = dir.join("s.mkv");
        let ok = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i",
                   "testsrc=duration=6:size=320x180:rate=25", "-f", "lavfi", "-i",
                   "sine=frequency=440:duration=6", "-c:v", "libx264", "-c:a", "ac3",
                   "-t", "6", "-y"])
            .arg(&mkv)
            .status()
            .unwrap()
            .success();
        assert!(ok, "failed to make test mkv");

        async fn serve_mkv(State(p): State<std::path::PathBuf>) -> Response {
            let bytes = tokio::fs::read(&p).await.unwrap();
            ([(header::CONTENT_TYPE, "video/x-matroska")], bytes).into_response()
        }
        let app = Router::new().route("/s.mkv", get(serve_mkv)).with_state(mkv.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

        let client = reqwest::Client::new();
        let base = start(client.clone(), Some("ffmpeg".into())).await.unwrap();

        // Start the HLS session.
        let enc: String = url::form_urlencoded::byte_serialize(format!("{up}/s.mkv").as_bytes()).collect();
        let res = client.get(format!("{base}/hlsstart?u={enc}&mode=audio&start=0")).send().await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let id = res.text().await.unwrap();
        assert!(!id.is_empty());

        // Poll the playlist until ffmpeg has written it and a segment.
        let playlist_url = format!("{base}/hls/{id}/index.m3u8");
        let mut playlist = String::new();
        for _ in 0..60 {
            if let Ok(r) = client.get(&playlist_url).send().await {
                if r.status() == StatusCode::OK {
                    let t = r.text().await.unwrap();
                    if t.contains(".ts") {
                        playlist = t;
                        break;
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        assert!(playlist.contains("#EXTM3U"), "no playlist: {playlist:?}");
        assert!(playlist.contains(".ts"), "no segments listed: {playlist}");

        // The first segment must be fetchable and non-trivial.
        let seg_name = playlist.lines().find(|l| l.ends_with(".ts")).unwrap();
        let seg = client.get(format!("{base}/hls/{id}/{seg_name}")).send().await.unwrap();
        assert_eq!(seg.status(), StatusCode::OK);
        assert!(seg.bytes().await.unwrap().len() > 1000, "segment too small");

        // Path traversal is rejected.
        let bad = client.get(format!("{base}/hls/{id}/..%2f..%2fetc")).send().await.unwrap();
        assert_ne!(bad.status(), StatusCode::OK);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn which(bin: &str) -> Option<()> {
        std::process::Command::new(bin)
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .ok()
            .filter(|s| s.success())
            .map(|_| ())
    }
}
