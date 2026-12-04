// Native playback via libmpv (tauri-plugin-libmpv). mpv demuxes and decodes
// MKV/HEVC/AC3 itself (hardware-accelerated through VideoToolbox on macOS), so
// the formats WKWebView can't open no longer need the ffmpeg -> HLS transcode.
// It renders into the Tauri window *behind* the webview, which must be
// transparent; the player overlay turns transparent while mpv is active so the
// video shows through, with the HTML controls floating on top.
//
// This module is UI-agnostic: it talks only to mpv and tracks playback state,
// and calls an onUpdate hook so the player chrome (seek bar, play button) can
// mirror it. It is EXPERIMENTAL and gated behind a setting; the ffmpeg pipeline
// stays the default and the fallback.
import { command, destroy, init, observeProperties, setProperty, type MpvConfig, type MpvObservableProperty } from "tauri-plugin-libmpv-api";

const OBSERVED = [
  ["pause", "flag"],
  ["time-pos", "double", "none"],
  ["duration", "double", "none"],
  ["eof-reached", "flag", "none"],
] as const satisfies MpvObservableProperty[];

const CONFIG: MpvConfig = {
  initialOptions: {
    vo: "gpu-next", // modern GPU output
    hwdec: "auto-safe", // VideoToolbox on macOS for HEVC/H264
    "keep-open": "yes", // don't tear down the window at end of file
    "force-window": "yes",
    "cache": "yes",
    "user-agent": "Tuner",
  },
  observedProperties: OBSERVED,
};

let started = false; // init() has run this session (mpv lives for the app's life)
let active = false; // mpv is the current player (video should show through)
let unobserve: (() => void) | null = null;

let curTime = 0;
let curDur = 0;
let paused = false;
let onUpdate: (() => void) | null = null;
let onEnded: (() => void) | null = null;

export const mpvActive = () => active;
export const mpvCurrentTime = () => curTime;
export const mpvDuration = () => curDur;
export const mpvPaused = () => paused;

/** Register hooks that fire as playback state changes (to refresh the UI) and
 *  when a title reaches its end (for autoplay-next). */
export function mpvOn(update: () => void, ended: () => void) {
  onUpdate = update;
  onEnded = ended;
}

async function ensureStarted(): Promise<void> {
  if (started) return;
  await init(CONFIG);
  started = true;
  unobserve = await observeProperties(OBSERVED, ({ name, data }) => {
    if (name === "time-pos") curTime = typeof data === "number" ? data : curTime;
    else if (name === "duration") curDur = typeof data === "number" ? data : curDur;
    else if (name === "pause") paused = !!data;
    else if (name === "eof-reached" && data) onEnded?.();
    onUpdate?.();
  });
}

/** Begin native playback of a stream URL (already proxied through the relay).
 *  Returns false if mpv couldn't be started (e.g. the wrapper isn't bundled),
 *  so the caller can fall back to the ffmpeg path. */
export async function mpvPlay(url: string, startAt = 0, volume = 1, speed = 1): Promise<boolean> {
  try {
    await ensureStarted();
    active = true;
    curTime = startAt;
    curDur = 0;
    paused = false;
    await setProperty("volume", Math.round(Math.min(1, Math.max(0, volume)) * 100));
    await setProperty("speed", speed);
    const opts = startAt > 0 ? `start=${Math.floor(startAt)}` : "";
    await command("loadfile", opts ? [url, "replace", "-1", opts] : [url, "replace"]);
    return true;
  } catch {
    active = false;
    return false;
  }
}

export async function mpvStop(): Promise<void> {
  if (!started) {
    active = false;
    return;
  }
  active = false;
  try {
    await command("stop");
  } catch {
    /* ignore */
  }
}

export async function mpvTogglePause(): Promise<void> {
  if (!active) return;
  try {
    await setProperty("pause", !paused);
  } catch {
    /* ignore */
  }
}

export async function mpvSetPaused(p: boolean): Promise<void> {
  if (!active) return;
  try {
    await setProperty("pause", p);
  } catch {
    /* ignore */
  }
}

export async function mpvSeekAbs(sec: number): Promise<void> {
  if (!active) return;
  try {
    await command("seek", [Math.max(0, Math.floor(sec)), "absolute"]);
  } catch {
    /* ignore */
  }
}

export async function mpvSeekRel(delta: number): Promise<void> {
  if (!active) return;
  try {
    await command("seek", [Math.floor(delta), "relative"]);
  } catch {
    /* ignore */
  }
}

export async function mpvSetVolume(v: number): Promise<void> {
  if (!active) return;
  try {
    await setProperty("volume", Math.round(Math.min(1, Math.max(0, v)) * 100));
  } catch {
    /* ignore */
  }
}

export async function mpvSetMuted(m: boolean): Promise<void> {
  if (!active) return;
  try {
    await setProperty("mute", m);
  } catch {
    /* ignore */
  }
}

export async function mpvSetSpeed(r: number): Promise<void> {
  if (!active) return;
  try {
    await setProperty("speed", r);
  } catch {
    /* ignore */
  }
}

/** Tear mpv down entirely (on app teardown). Not needed between titles. */
export async function mpvDestroy(): Promise<void> {
  try {
    unobserve?.();
    await destroy();
  } catch {
    /* ignore */
  }
  started = false;
  active = false;
}
