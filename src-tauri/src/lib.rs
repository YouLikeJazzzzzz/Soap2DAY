mod proxy;
mod store;

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{Manager, State};

#[derive(Clone)]
struct Account {
    server: String,
    username: String,
    password: String,
}

struct AppState {
    http: reqwest::Client,
    proxy_base: String,
    account: Mutex<Option<Account>>,
    has_ffmpeg: bool,
    /// Human-readable report of the ffmpeg search, for diagnostics.
    ffmpeg_report: String,
}

/// Finds an ffmpeg binary: an explicit override, then one bundled as a resource
/// next to the app, then whatever is on PATH. Returns the path it will use (if
/// any) plus a report of every candidate tried, for diagnostics.
fn resolve_ffmpeg(app: &tauri::App) -> (Option<String>, String) {
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("TUNER_FFMPEG") {
        candidates.push(p.into());
    }
    if let Ok(dir) = app.path().resource_dir() {
        candidates.push(dir.join("resources").join("ffmpeg").join(exe));
        candidates.push(dir.join("ffmpeg").join(exe));
        candidates.push(dir.join(exe));
    }
    candidates.push(exe.into()); // PATH

    let mut report = String::new();
    let mut found = None;
    for c in &candidates {
        let exists = c.is_absolute() && c.exists();
        let runs = std::process::Command::new(c)
            .arg("-version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        report.push_str(&format!(
            "{} exists={} runs={}\n",
            c.display(),
            if c.is_absolute() { exists.to_string() } else { "(PATH)".into() },
            runs
        ));
        if runs && found.is_none() {
            found = Some(c.to_string_lossy().into_owned());
        }
    }
    (found, report)
}

#[derive(Serialize)]
struct LoginResult {
    server: String,
    username: String,
    /// Raw `user_info` + `server_info` from the provider.
    info: Value,
}

/// Accepts "host:port", "http://host:port/" or a full player_api.php URL.
fn normalize_server(input: &str) -> Result<String, String> {
    let mut s = input.trim().to_string();
    if s.is_empty() {
        return Err("Enter the server URL".into());
    }
    if !s.starts_with("http://") && !s.starts_with("https://") {
        s = format!("http://{s}");
    }
    let mut url = reqwest::Url::parse(&s).map_err(|_| "That server URL isn't valid".to_string())?;
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').trim_end_matches("player_api.php").trim_end_matches('/').to_string();
    url.set_path(&path);
    Ok(url.as_str().trim_end_matches('/').to_string())
}

async fn api_call(
    http: &reqwest::Client,
    acc: &Account,
    action: Option<&str>,
    params: &HashMap<String, String>,
) -> Result<Value, String> {
    let mut query: Vec<(&str, &str)> = vec![("username", &acc.username), ("password", &acc.password)];
    if let Some(a) = action {
        query.push(("action", a));
    }
    for (k, v) in params {
        query.push((k, v));
    }
    let resp = http
        .get(format!("{}/player_api.php", acc.server))
        .query(&query)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| format!("Couldn't reach the server: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("Server returned {status}"));
    }
    // Some servers send JSON with a text/html content type, so parse by hand.
    serde_json::from_str(&text).map_err(|_| "The server sent a response that isn't valid JSON".to_string())
}

fn current(state: &State<'_, AppState>) -> Result<Account, String> {
    state
        .account
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| "Not signed in".to_string())
}

async fn do_login(state: &State<'_, AppState>, acc: Account) -> Result<LoginResult, String> {
    let info = api_call(&state.http, &acc, None, &HashMap::new()).await?;
    let auth = &info["user_info"]["auth"];
    let ok = auth == 1 || auth == "1" || auth == true;
    if !ok {
        return Err("Wrong username or password".into());
    }
    let status = info["user_info"]["status"].as_str().unwrap_or("Active");
    if !status.eq_ignore_ascii_case("active") {
        return Err(format!("Account status: {status}"));
    }
    *state.account.lock().unwrap() = Some(acc.clone());
    Ok(LoginResult { server: acc.server, username: acc.username, info })
}

#[tauri::command]
fn proxy_base(state: State<'_, AppState>) -> String {
    state.proxy_base.clone()
}

/// Whether in-app transcoding is available (ffmpeg was found at startup).
#[tauri::command]
fn transcode_ready(state: State<'_, AppState>) -> bool {
    state.has_ffmpeg
}

/// Last few lines of ffmpeg's stderr, for diagnosing a failed transcode.
#[tauri::command]
fn ffmpeg_log() -> String {
    std::fs::read_to_string(std::env::temp_dir().join("tuner-ffmpeg.log"))
        .map(|s| {
            let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
            lines.iter().rev().take(4).rev().cloned().collect::<Vec<_>>().join("\n")
        })
        .unwrap_or_default()
}

/// Full diagnostic: whether ffmpeg was found, the paths tried, and its last log.
#[tauri::command]
fn diagnostics(state: State<'_, AppState>) -> String {
    let mut out = format!(
        "ffmpeg found: {}\n--- paths tried ---\n{}",
        state.has_ffmpeg, state.ffmpeg_report
    );
    let log = ffmpeg_log();
    if !log.is_empty() {
        out.push_str(&format!("--- ffmpeg log ---\n{log}"));
    }
    out
}

#[tauri::command]
async fn login(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    server: String,
    username: String,
    password: String,
    remember: bool,
) -> Result<LoginResult, String> {
    let acc = Account {
        server: normalize_server(&server)?,
        username: username.trim().to_string(),
        password,
    };
    let res = do_login(&state, acc.clone()).await?;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    if remember {
        let saved = store::Saved { server: acc.server, username: acc.username };
        if let Err(e) = store::save(&dir, &saved, &acc.password) {
            eprintln!("{e}");
        }
    } else {
        store::clear(&dir);
    }
    Ok(res)
}

/// Signs back in with the saved account, if there is one.
#[tauri::command]
async fn restore_session(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Option<LoginResult>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let Some((saved, password)) = store::load(&dir) else {
        return Ok(None);
    };
    let acc = Account { server: saved.server, username: saved.username, password };
    do_login(&state, acc).await.map(Some)
}

#[tauri::command]
fn saved_login(app: tauri::AppHandle) -> Option<(String, String)> {
    let dir = app.path().app_config_dir().ok()?;
    store::load(&dir).map(|(s, _)| (s.server, s.username))
}

#[tauri::command]
fn logout(app: tauri::AppHandle, state: State<'_, AppState>) {
    *state.account.lock().unwrap() = None;
    if let Ok(dir) = app.path().app_config_dir() {
        store::clear(&dir);
    }
}

/// Generic Xtream Codes API call, e.g. action = "get_live_streams", params = {category_id: "5"}.
#[tauri::command]
async fn xtream(state: State<'_, AppState>, action: String, params: Option<HashMap<String, String>>) -> Result<Value, String> {
    let acc = current(&state)?;
    api_call(&state.http, &acc, Some(&action), &params.unwrap_or_default()).await
}

/// Builds the provider's stream URL. kind = "live" | "movie" | "series".
#[tauri::command]
fn stream_url(state: State<'_, AppState>, kind: String, id: String, ext: String) -> Result<String, String> {
    let acc = current(&state)?;
    let path = match kind.as_str() {
        "live" => "live",
        "movie" => "movie",
        "series" => "series",
        _ => return Err("unknown stream kind".into()),
    };
    let enc = |s: &str| -> String { url::form_urlencoded::byte_serialize(s.as_bytes()).collect() };
    let ext = ext.trim_start_matches('.');
    Ok(format!(
        "{}/{path}/{}/{}/{}.{ext}",
        acc.server,
        enc(&acc.username),
        enc(&acc.password),
        enc(&id)
    ))
}

/// Opens a stream in VLC (or IINA / mpv) for formats the built-in player can't handle.
#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    use std::process::Command;

    #[cfg(target_os = "macos")]
    {
        for app in ["VLC", "IINA"] {
            if Command::new("open").args(["-a", app, &url]).status().map(|s| s.success()).unwrap_or(false) {
                return Ok(());
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let mut candidates = vec![];
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Ok(pf) = std::env::var(var) {
                candidates.push(format!("{pf}\\VideoLAN\\VLC\\vlc.exe"));
            }
        }
        for exe in candidates {
            if std::path::Path::new(&exe).exists() && Command::new(&exe).arg(&url).spawn().is_ok() {
                return Ok(());
            }
        }
    }

    for exe in ["vlc", "mpv"] {
        if Command::new(exe).arg(&url).spawn().is_ok() {
            return Ok(());
        }
    }
    Err("Couldn't find VLC. Install it from videolan.org and try again.".into())
}

/// Opens a URL in the user's default web browser.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("bad url".into());
    }
    use std::process::Command;
    #[cfg(target_os = "macos")]
    let ok = Command::new("open").arg(&url).spawn().is_ok();
    #[cfg(target_os = "windows")]
    let ok = Command::new("cmd").args(["/C", "start", "", &url]).spawn().is_ok();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let ok = Command::new("xdg-open").arg(&url).spawn().is_ok();
    if ok { Ok(()) } else { Err("couldn't open browser".into()) }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let http = reqwest::Client::builder()
                // Many IPTV servers reject unknown clients; present as a common player.
                .user_agent("VLC/3.0.21 LibVLC/3.0.21")
                .connect_timeout(Duration::from_secs(15))
                .build()?;
            let (ffmpeg, ffmpeg_report) = resolve_ffmpeg(app);
            let has_ffmpeg = ffmpeg.is_some();
            let proxy_base = tauri::async_runtime::block_on(proxy::start(http.clone(), ffmpeg))?;
            app.manage(AppState { http, proxy_base, account: Mutex::new(None), has_ffmpeg, ffmpeg_report });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            proxy_base,
            transcode_ready,
            ffmpeg_log,
            diagnostics,
            login,
            restore_session,
            saved_login,
            logout,
            xtream,
            stream_url,
            open_external,
            open_url
        ])
        .run(tauri::generate_context!())
        .expect("error while running app");
}

#[cfg(test)]
mod tests {
    use super::normalize_server;

    #[test]
    fn normalizes_server_urls() {
        assert_eq!(normalize_server("host.tv:8080").unwrap(), "http://host.tv:8080");
        assert_eq!(normalize_server(" http://host.tv:8080/ ").unwrap(), "http://host.tv:8080");
        assert_eq!(
            normalize_server("https://host.tv/player_api.php?username=a&password=b").unwrap(),
            "https://host.tv"
        );
        assert_eq!(normalize_server("http://host.tv/sub/").unwrap(), "http://host.tv/sub");
        assert!(normalize_server("").is_err());
    }
}
