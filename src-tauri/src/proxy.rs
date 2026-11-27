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

#[derive(Clone)]
struct ProxyState {
    token: String,
    base: String,
    client: reqwest::Client,
}

/// Starts the relay and returns its base URL, e.g. `http://127.0.0.1:51234/<token>`.
pub async fn start(client: reqwest::Client) -> std::io::Result<String> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let base = format!("http://127.0.0.1:{port}/{token}");

    let state = ProxyState { token, base: base.clone(), client };
    let app = Router::new()
        .route("/{token}/p", get(relay).options(preflight))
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
        let base = start(client.clone()).await.unwrap();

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
}
