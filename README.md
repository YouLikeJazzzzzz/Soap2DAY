# Tuner

A native desktop IPTV player for Windows and macOS. Sign in with any provider's
Xtream Codes details (server URL, username, password) to browse and watch live
TV, movies and series.

Built with [Tauri 2](https://tauri.app): a Rust backend with an HTML/TypeScript UI.

## Features

- Live TV by category, with now/next programme info and channel zapping (PageUp / PageDown)
- Movies and series with posters, details, seasons and episodes
- In-app playback of formats the system can't decode (MKV, AC3/DTS audio, HEVC) via bundled ffmpeg
- Resume where you left off in movies and episodes
- Favorites and search
- Appearance: 30 built-in themes, import/export custom themes (JSON), and set any image as a frosted-glass background
- Password stored in the OS keychain (macOS Keychain / Windows Credential Manager)
- "Open in VLC" as a last-resort fallback

## Getting the installers

Every push to `main` builds both apps on GitHub:

1. Open the **Actions** tab and click the latest **Build desktop apps** run.
2. Download **Tuner-Windows** (`.exe` installer) or **Tuner-macOS** (`.dmg`) from *Artifacts* at the bottom.

**macOS first launch:** the app isn't code-signed, so macOS will block it the first
time. Right-click Tuner in Applications → **Open** → **Open**. If macOS says the app
is "damaged", run this once in Terminal and try again:

```bash
xattr -cr /Applications/Tuner.app
```

**Windows first launch:** SmartScreen may show "Windows protected your PC". Click
**More info** → **Run anyway**.

## Building it yourself

Requires [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 20+.

```bash
npm install
npm run tauri dev     # run with hot reload
npm run tauri build   # produce an installer in src-tauri/target/release/bundle
```

## How it works

| Part | File |
| --- | --- |
| Xtream API calls, login, stream URLs, ffmpeg resolution, open in VLC | `src-tauri/src/lib.rs` |
| Local relay: CORS, Range, HLS rewriting, ffmpeg transcode endpoint | `src-tauri/src/proxy.rs` |
| Saved login (keychain) | `src-tauri/src/store.rs` |
| UI, player (hls.js / mpegts.js) | `src/main.ts`, `src/styles.css` |

Providers don't send CORS headers and usually serve plain http, so the webview
can't load streams directly. The Rust side runs a small relay on `127.0.0.1`
(locked with a random per-launch token) that fetches streams and images on the
app's behalf.

Live channels play as HLS (`.m3u8`) and fall back to MPEG-TS (`.ts`) if HLS
fails. Movies play directly in the webview when the format allows.

**Transcoding.** When a movie or episode is in a format the system webview can't
decode (MKV container, AC3/DTS audio, HEVC video), the app routes it through a
bundled `ffmpeg` and repackages it on the fly into fragmented MP4. It first tries
copying the video and only converting audio to AAC (cheap, no quality loss), and
falls back to a full H.264 transcode only when the video codec itself is
unsupported (heavier on CPU). While transcoding, seeking restarts ffmpeg at the
new position, so scrubbing has a brief resync and uses the app's own seek bar
rather than the native one. If ffmpeg is missing or can't play it, "Open in VLC"
remains as a fallback.

`ffmpeg` is fetched per-platform by the GitHub Actions build (`ffmpeg-static`)
and bundled as an app resource. For a local `npm run tauri build`, the app uses
`ffmpeg` from your `PATH` (or `$TUNER_FFMPEG`) if present. The prebuilt macOS
`.dmg` is Apple Silicon (arm64); on an Intel Mac, build locally.
