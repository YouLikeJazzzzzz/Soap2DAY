# Native player (libmpv) — experimental

Tuner can play movies and episodes through an embedded **mpv** engine instead of
the ffmpeg → HLS transcode. mpv demuxes and decodes MKV/HEVC/AC3 itself
(hardware-accelerated through VideoToolbox on macOS), so the formats WKWebView
can't open play directly, with no conversion step and a near-instant start.

This is **off by default** and **experimental** — the upstream plugin lists
macOS as "not tested". Turn it on in **Settings → Native player (experimental)**
and test before relying on it. The normal ffmpeg pipeline stays the default and
the automatic fallback if mpv can't start.

## What's already in the repo

- `src-tauri/lib/libmpv-wrapper.dylib` — the wrapper (Apple Silicon / arm64),
  bundled into the app via the `lib/**/*` resource rule.
- The plugin, the transparent-window config, and all the player wiring.

You only need to supply **libmpv itself** (the mpv core), which is not bundled.

## macOS setup (Apple Silicon)

1. Install the mpv library:

   ```bash
   brew install mpv
   ```

2. Run the app in dev mode from the repo root:

   ```bash
   npm run tauri dev
   ```

3. In the running app: **Settings → Native player (experimental)** → on. Open a
   movie or episode. It should start without the "Preparing stream…" transcode
   wait.

### If playback fails to start

mpv's wrapper loads `libmpv.dylib` by name and relies on the dynamic-loader
search path. Homebrew installs it under `/opt/homebrew/lib`. If the native
player silently falls back to transcoding, point the loader at it:

```bash
export DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib
npm run tauri dev
```

or create the expected symlink once:

```bash
ln -sf /opt/homebrew/lib/libmpv.2.dylib /opt/homebrew/lib/libmpv.dylib
```

### Intel Macs

The committed wrapper is arm64. On an Intel Mac, replace it with the x86_64
build:

```bash
npx tauri-plugin-libmpv-api setup-lib
```

(or download `libmpv-wrapper-macos-x86_64.zip` from
<https://github.com/nini22P/libmpv-wrapper/releases> and copy its
`bin/libmpv-wrapper.dylib` to `src-tauri/lib/libmpv-wrapper.dylib`).

## Bundled (.app) builds

For a packaged build, Tauri copies `lib/**/*` into the app's `Resources`. The
plugin searches next to the executable and in an adjacent `lib/` folder, so a
packaged build may need the wrapper beside the binary rather than under
`Resources`. This path is **untested** — verify with `npm run tauri dev` first.
The signed GitHub release keeps using the ffmpeg pipeline; mpv is a local
opt-in for now.

## Windows

`npm run tauri add libmpv` + `npx tauri-plugin-libmpv-api setup-lib` fetches both
`libmpv-wrapper.dll` and `libmpv-2.dll` into `src-tauri/lib/`. Windows already
direct-plays most containers through WebView2, so the native engine matters far
less there.
