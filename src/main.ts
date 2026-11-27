import { invoke } from "@tauri-apps/api/core";
import Hls from "hls.js";
import mpegts from "mpegts.js";

// ---------- Types ----------

type Kind = "live" | "movie" | "series";
type View = Kind | "favs" | "account";
type Json = Record<string, any>;

interface LoginResult {
  server: string;
  username: string;
  info: Json;
}

/** A playable or openable item, normalised across the three Xtream list types. */
interface Item {
  kind: Kind;
  id: string; // stream_id, or series_id for series
  name: string;
  icon: string;
  ext: string; // container extension for movies
  num?: string;
  sub?: string;
}

// ---------- Helpers ----------

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

const esc = (s: unknown) =>
  String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

let proxyBase = "";
const proxied = (url: string) => `${proxyBase}/p?u=${encodeURIComponent(url)}`;
const img = (url: unknown) => {
  const u = String(url ?? "").trim();
  return /^https?:\/\//i.test(u) ? proxied(u) : "";
};

function xtream<T = any>(action: string, params?: Record<string, string>): Promise<T> {
  return invoke<T>("xtream", { action, params: params ?? null });
}

function asArray(v: unknown): any[] {
  if (Array.isArray(v)) return v;
  if (v && typeof v === "object") return Object.values(v);
  return [];
}

function b64(s: unknown): string {
  try {
    const bin = atob(String(s ?? ""));
    return new TextDecoder().decode(Uint8Array.from(bin, (c) => c.charCodeAt(0)));
  } catch {
    return String(s ?? "");
  }
}

const hhmm = (unixSecs: number) =>
  new Date(unixSecs * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

function toItem(kind: Kind, r: Json): Item {
  if (kind === "series") {
    return {
      kind,
      id: String(r.series_id),
      name: r.name ?? "",
      icon: r.cover ?? "",
      ext: "",
      sub: [String(r.releaseDate ?? r.release_date ?? "").slice(0, 4), r.rating ? `★ ${r.rating}` : ""].filter(Boolean).join(" · "),
    };
  }
  return {
    kind,
    id: String(r.stream_id),
    name: r.name ?? "",
    icon: r.stream_icon ?? "",
    ext: r.container_extension ?? "mp4",
    num: r.num != null ? String(r.num) : undefined,
    sub: kind === "movie" && r.rating ? `★ ${r.rating}` : undefined,
  };
}

// ---------- Local state (favorites, resume points) ----------

const store = {
  get<T>(key: string, fallback: T): T {
    try {
      const raw = localStorage.getItem(key);
      return raw ? (JSON.parse(raw) as T) : fallback;
    } catch {
      return fallback;
    }
  },
  set(key: string, value: unknown) {
    try {
      localStorage.setItem(key, JSON.stringify(value));
    } catch {
      /* storage unavailable: ignore */
    }
  },
};

let accountKey = "";
const favKey = () => `favs:${accountKey}`;
const favId = (i: Item) => `${i.kind}:${i.id}`;
function favorites(): Item[] {
  return store.get<Item[]>(favKey(), []);
}
function isFav(i: Item) {
  return favorites().some((f) => favId(f) === favId(i));
}
function toggleFav(i: Item) {
  const list = favorites();
  const idx = list.findIndex((f) => favId(f) === favId(i));
  if (idx >= 0) list.splice(idx, 1);
  else list.unshift({ kind: i.kind, id: i.id, name: i.name, icon: i.icon, ext: i.ext, sub: i.sub });
  store.set(favKey(), list);
}

const posKey = (kind: Kind, id: string) => `pos:${accountKey}:${kind}:${id}`;

// ---------- App state ----------

let session: LoginResult | null = null;
let view: View = "live";
let categoryId = ""; // "" = all
let items: Item[] = [];
let shown = 0;
const PAGE = 240;
const cache = new Map<string, Item[]>();

// ---------- Login ----------

async function startup() {
  proxyBase = await invoke<string>("proxy_base");
  try {
    const restored = await invoke<LoginResult | null>("restore_session");
    if (restored) return enterApp(restored);
  } catch (e) {
    $("login-error").textContent = String(e);
  }
  const saved = await invoke<[string, string] | null>("saved_login").catch(() => null);
  if (saved) {
    $<HTMLInputElement>("f-server").value = saved[0];
    $<HTMLInputElement>("f-user").value = saved[1];
  }
  showLogin();
}

function showLogin() {
  $("app").classList.add("hidden");
  $("login").classList.remove("hidden");
}

$("login-form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const btn = $<HTMLButtonElement>("login-btn");
  btn.disabled = true;
  btn.textContent = "Signing in…";
  $("login-error").textContent = "";
  try {
    const res = await invoke<LoginResult>("login", {
      server: $<HTMLInputElement>("f-server").value,
      username: $<HTMLInputElement>("f-user").value,
      password: $<HTMLInputElement>("f-pass").value,
      remember: $<HTMLInputElement>("f-remember").checked,
    });
    $<HTMLInputElement>("f-pass").value = "";
    enterApp(res);
  } catch (e) {
    $("login-error").textContent = String(e);
  } finally {
    btn.disabled = false;
    btn.textContent = "Sign in";
  }
});

$("logout").addEventListener("click", async () => {
  await invoke("logout");
  session = null;
  cache.clear();
  showLogin();
});

function enterApp(res: LoginResult) {
  session = res;
  accountKey = `${res.username}@${res.server}`;
  $("login").classList.add("hidden");
  $("app").classList.remove("hidden");
  setView("live");
}

// ---------- Navigation ----------

document.querySelectorAll<HTMLButtonElement>(".nav[data-view]").forEach((b) =>
  b.addEventListener("click", () => setView(b.dataset.view as View)),
);

const TITLES: Record<View, string> = {
  live: "Live TV",
  movie: "Movies",
  series: "Series",
  favs: "Favorites",
  account: "Account",
};

async function setView(v: View) {
  view = v;
  categoryId = "";
  $<HTMLInputElement>("search").value = "";
  document.querySelectorAll(".nav[data-view]").forEach((b) => b.classList.toggle("active", (b as HTMLElement).dataset.view === v));
  $("view-title").textContent = TITLES[v];
  const hasCats = v === "live" || v === "movie" || v === "series";
  $("app").classList.toggle("no-cats", !hasCats);
  $("search").classList.toggle("hidden", v === "account");

  if (v === "account") return renderAccount();
  if (v === "favs") {
    items = favorites();
    return renderList();
  }
  await loadCategories(v);
  await loadItems();
}

async function loadCategories(kind: Kind) {
  const action = { live: "get_live_categories", movie: "get_vod_categories", series: "get_series_categories" }[kind];
  const cats = $("cats");
  cats.innerHTML = `<div class="status">Loading…</div>`;
  try {
    const list = asArray(await xtream(action));
    if (view !== kind) return;
    cats.innerHTML =
      `<button class="cat active" data-id="">All</button>` +
      list.map((c) => `<button class="cat" data-id="${esc(c.category_id)}" title="${esc(c.category_name)}">${esc(c.category_name)}</button>`).join("");
  } catch (e) {
    cats.innerHTML = `<div class="error">${esc(e)}</div>`;
  }
}

$("cats").addEventListener("click", (ev) => {
  const b = (ev.target as HTMLElement).closest<HTMLButtonElement>(".cat");
  if (!b) return;
  document.querySelectorAll(".cat").forEach((c) => c.classList.toggle("active", c === b));
  categoryId = b.dataset.id ?? "";
  loadItems();
});

async function loadItems() {
  const kind = view as Kind;
  const key = `${kind}:${categoryId}`;
  const action = { live: "get_live_streams", movie: "get_vod_streams", series: "get_series" }[kind];
  setStatus("Loading…");
  $("list").innerHTML = "";
  try {
    let list = cache.get(key);
    if (!list) {
      const raw = asArray(await xtream(action, categoryId ? { category_id: categoryId } : undefined));
      list = raw.map((r) => toItem(kind, r));
      cache.set(key, list);
    }
    if (view !== kind || `${kind}:${categoryId}` !== key) return;
    items = list;
    renderList();
  } catch (e) {
    setStatus(String(e), true);
  }
}

function setStatus(msg: string, isError = false) {
  const s = $("status");
  s.textContent = msg;
  s.classList.toggle("error", isError);
}

// ---------- Rendering ----------

function filtered(): Item[] {
  const q = $<HTMLInputElement>("search").value.trim().toLowerCase();
  return q ? items.filter((i) => i.name.toLowerCase().includes(q)) : items;
}

let searchTimer = 0;
$("search").addEventListener("input", () => {
  clearTimeout(searchTimer);
  searchTimer = window.setTimeout(renderList, 150);
});

function renderList() {
  shown = 0;
  $("list").innerHTML = "";
  const list = filtered();
  setStatus(list.length ? `${list.length.toLocaleString()} ${list.length === 1 ? "item" : "items"}` : view === "favs" ? "Nothing saved yet. Use ☆ to add favorites." : "Nothing here.");
  appendPage();
}

function appendPage() {
  const list = filtered();
  const next = list.slice(shown, shown + PAGE);
  const host = $("list");
  const live = next.filter((i) => i.kind === "live");
  const posters = next.filter((i) => i.kind !== "live");

  if (live.length) {
    let rows = host.querySelector(".rows");
    if (!rows) host.insertAdjacentHTML("afterbegin", `<div class="rows"></div>`), (rows = host.querySelector(".rows")!);
    rows.insertAdjacentHTML(
      "beforeend",
      live
        .map((i) => {
          const src = img(i.icon);
          return `<div class="row" data-key="${esc(favId(i))}" role="button" tabindex="0">
            <span class="num">${esc(i.num ?? "")}</span>
            ${src ? `<img loading="lazy" src="${src}" alt="">` : `<span class="ph"></span>`}
            <span class="name">${esc(i.name)}</span>
            <button class="fav ${isFav(i) ? "on" : ""}" title="Favorite">${isFav(i) ? "★" : "☆"}</button>
          </div>`;
        })
        .join(""),
    );
  }
  if (posters.length) {
    let grid = host.querySelector(".grid");
    if (!grid) host.insertAdjacentHTML("beforeend", `<div class="grid"></div>`), (grid = host.querySelector(".grid")!);
    grid.insertAdjacentHTML(
      "beforeend",
      posters
        .map((i) => {
          const src = img(i.icon);
          return `<div class="card" data-key="${esc(favId(i))}" role="button" tabindex="0">
            ${src ? `<img class="poster" loading="lazy" src="${src}" alt="">` : `<div class="poster"></div>`}
            <button class="fav ${isFav(i) ? "on" : ""}" title="Favorite">${isFav(i) ? "★" : "☆"}</button>
            <div class="title">${esc(i.name)}</div>
            ${i.sub ? `<div class="sub">${esc(i.sub)}</div>` : ""}
          </div>`;
        })
        .join(""),
    );
  }
  shown += next.length;
  $("more").classList.toggle("hidden", shown >= list.length);
}

$("more").addEventListener("click", appendPage);

// Broken images: hide them rather than show the broken-image icon.
document.addEventListener("error", (ev) => {
  const t = ev.target as HTMLElement;
  if (t instanceof HTMLImageElement) t.style.visibility = "hidden";
}, true);

$("list").addEventListener("click", (ev) => {
  const target = ev.target as HTMLElement;
  const el = target.closest<HTMLElement>("[data-key]");
  if (!el) return;
  const item = filtered().find((i) => favId(i) === el.dataset.key);
  if (!item) return;
  if (target.closest(".fav")) {
    toggleFav(item);
    const btn = target.closest(".fav")!;
    btn.classList.toggle("on", isFav(item));
    btn.textContent = isFav(item) ? "★" : "☆";
    if (view === "favs") {
      items = favorites();
      renderList();
    }
    return;
  }
  open(item);
});

$("list").addEventListener("keydown", (ev) => {
  if (ev.key === "Enter") (ev.target as HTMLElement).click();
});

function open(item: Item) {
  if (item.kind === "live") return playLive(item);
  if (item.kind === "movie") return showMovie(item);
  return showSeries(item);
}

// ---------- Account ----------

function renderAccount() {
  $("cats").innerHTML = "";
  $("more").classList.add("hidden");
  setStatus("");
  const u = session?.info.user_info ?? {};
  const s = session?.info.server_info ?? {};
  const exp = Number(u.exp_date);
  const rows: [string, string][] = [
    ["Server", session?.server ?? ""],
    ["Username", u.username ?? session?.username ?? ""],
    ["Status", u.status ?? ""],
    ["Expires", exp ? new Date(exp * 1000).toLocaleDateString() : "Never"],
    ["Connections", `${u.active_cons ?? "?"} of ${u.max_connections ?? "?"}`],
    ["Trial", String(u.is_trial) === "1" ? "Yes" : "No"],
    ["Stream formats", asArray(u.allowed_output_formats).join(", ")],
    ["Server time zone", s.timezone ?? ""],
  ];
  $("list").innerHTML = `<div class="kv">${rows.map(([k, v]) => `<div>${esc(k)}</div><div>${esc(v)}</div>`).join("")}</div>`;
}

// ---------- Details: movies ----------

function openDetails(html: string) {
  $("details-body").innerHTML = html;
  $("details").classList.remove("hidden");
}
const closeDetails = () => $("details").classList.add("hidden");

async function showMovie(item: Item) {
  openDetails(`<div class="status">Loading…</div>`);
  let info: Json = {};
  let data: Json = {};
  try {
    const res = await xtream<Json>("get_vod_info", { vod_id: item.id });
    info = res?.info && !Array.isArray(res.info) ? res.info : {};
    data = res?.movie_data ?? {};
  } catch {
    /* fall back to list data */
  }
  const ext = data.container_extension || item.ext;
  const poster = img(info.movie_image || info.cover_big || item.icon);
  const year = String(info.releasedate ?? info.release_date ?? "").slice(0, 4);
  const meta = [year, info.duration, info.genre, info.rating ? `★ ${info.rating}` : ""].filter(Boolean).join(" · ");
  const saved = store.get<number>(posKey("movie", item.id), 0);
  openDetails(`
    <div class="d-head">
      ${poster ? `<img src="${poster}" alt="">` : ""}
      <div>
        <h3>${esc(info.name || item.name)}</h3>
        <div class="d-meta">${esc(meta)}</div>
        <div class="d-plot">${esc(info.plot || info.description || "")}</div>
        ${info.director ? `<p class="muted">Director: ${esc(info.director)}</p>` : ""}
        ${info.cast ? `<p class="muted">Cast: ${esc(info.cast)}</p>` : ""}
        <button class="primary" id="d-play">${saved ? `Resume from ${fmtDur(saved)}` : "Play"}</button>
        ${saved ? `<button class="primary" id="d-restart" style="background:var(--panel-2);color:var(--text)">Start over</button>` : ""}
      </div>
    </div>`);
  const movie: Item = { ...item, ext };
  $("d-play").addEventListener("click", () => playVod(movie, item.name, saved));
  $("d-restart")?.addEventListener("click", () => playVod(movie, item.name, 0));
}

const fmtDur = (secs: number) => {
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = Math.floor(secs % 60);
  return h ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}` : `${m}:${String(s).padStart(2, "0")}`;
};

// ---------- Details: series ----------

async function showSeries(item: Item) {
  openDetails(`<div class="status">Loading…</div>`);
  let res: Json;
  try {
    res = await xtream<Json>("get_series_info", { series_id: item.id });
  } catch (e) {
    return openDetails(`<p class="error">${esc(e)}</p>`);
  }
  const info: Json = res?.info ?? {};
  // `episodes` is either { "1": [...], "2": [...] } or an array of arrays.
  const bySeason = new Map<string, Json[]>();
  const rawEps = res?.episodes ?? {};
  if (Array.isArray(rawEps)) {
    rawEps.flat().forEach((e: Json) => {
      const s = String(e.season ?? 1);
      bySeason.set(s, [...(bySeason.get(s) ?? []), e]);
    });
  } else {
    Object.entries(rawEps).forEach(([s, eps]) => bySeason.set(String(s), asArray(eps)));
  }
  const seasons = [...bySeason.keys()].sort((a, b) => Number(a) - Number(b));
  const poster = img(info.cover || item.icon);
  const meta = [String(info.releaseDate ?? "").slice(0, 4), info.genre, info.rating ? `★ ${info.rating}` : ""].filter(Boolean).join(" · ");

  openDetails(`
    <div class="d-head">
      ${poster ? `<img src="${poster}" alt="">` : ""}
      <div>
        <h3>${esc(info.name || item.name)}</h3>
        <div class="d-meta">${esc(meta)}</div>
        <div class="d-plot">${esc(info.plot || "")}</div>
        ${info.cast ? `<p class="muted">Cast: ${esc(info.cast)}</p>` : ""}
      </div>
    </div>
    <div class="seasons">${seasons.map((s, i) => `<button data-season="${esc(s)}" class="${i === 0 ? "active" : ""}">Season ${esc(s)}</button>`).join("")}</div>
    <div id="eps"></div>`);

  const renderSeason = (s: string) => {
    const eps = (bySeason.get(s) ?? []).slice().sort((a, b) => Number(a.episode_num) - Number(b.episode_num));
    $("eps").innerHTML = eps.length
      ? eps
          .map((e) => {
            const saved = store.get<number>(posKey("series", String(e.id)), 0);
            const dur = e.info?.duration ?? "";
            return `<button class="ep" data-ep="${esc(e.id)}">
              <span class="ep-n">${esc(e.episode_num)}</span>
              <span class="ep-t">${esc(e.title)}<div class="ep-d">${esc(dur)}${saved ? ` <span class="progress">· resume ${fmtDur(saved)}</span>` : ""}</div></span>
            </button>`;
          })
          .join("")
      : `<p class="muted">No episodes.</p>`;
    $("eps").querySelectorAll<HTMLButtonElement>(".ep").forEach((b) =>
      b.addEventListener("click", () => {
        const e = eps.find((x) => String(x.id) === b.dataset.ep)!;
        const ep: Item = { kind: "series", id: String(e.id), name: e.title, icon: "", ext: e.container_extension || "mp4" };
        playVod(ep, `${info.name || item.name} · S${s}E${e.episode_num}`, store.get<number>(posKey("series", ep.id), 0));
      }),
    );
  };
  $("details-body").querySelectorAll<HTMLButtonElement>(".seasons button").forEach((b) =>
    b.addEventListener("click", () => {
      $("details-body").querySelectorAll(".seasons button").forEach((x) => x.classList.toggle("active", x === b));
      renderSeason(b.dataset.season!);
    }),
  );
  if (seasons.length) renderSeason(seasons[0]);
  else $("eps").innerHTML = `<p class="muted">No episodes listed.</p>`;
}

// ---------- Player ----------

const video = $<HTMLVideoElement>("video");
let hls: Hls | null = null;
let ts: mpegts.Player | null = null;
let currentUpstream = "";
let liveIndex = -1; // position in the channel list, for PageUp/PageDown zapping
let liveList: Item[] = [];
let resumeKey = "";
let epgTimer = 0;

function stopPlayback() {
  hls?.destroy();
  hls = null;
  if (ts) {
    try {
      ts.pause();
      ts.unload();
      ts.detachMediaElement();
      ts.destroy();
    } catch {
      /* already torn down */
    }
    ts = null;
  }
  video.removeAttribute("src");
  video.load();
  clearInterval(epgTimer);
  resumeKey = "";
  currentUpstream = "";
}

function openPlayer(title: string) {
  closeDetails();
  $("p-title").textContent = title;
  $("p-epg").textContent = "";
  hideError();
  $("player").classList.remove("hidden");
}

function closePlayer() {
  saveResume();
  stopPlayback();
  $("player").classList.add("hidden");
}

function showError(msg: string) {
  const el = $("p-error");
  el.innerHTML = `${esc(msg)}<br><br><span class="muted">Try “Open in VLC” at the top right.</span>`;
  el.classList.remove("hidden");
}
const hideError = () => $("p-error").classList.add("hidden");

video.addEventListener("error", () => {
  if (hls || ts) return; // those report their own errors
  if (!currentUpstream) return;
  showError("This video's format isn't supported by the built-in player.");
});
video.addEventListener("playing", hideError);

$("p-external").addEventListener("click", async () => {
  if (!currentUpstream) return;
  try {
    await invoke("open_external", { url: currentUpstream });
    closePlayer();
  } catch (e) {
    showError(String(e));
  }
});

function liveFormats(): string[] {
  return asArray(session?.info.user_info?.allowed_output_formats).map(String);
}

async function playLive(item: Item) {
  liveList = filtered().filter((i) => i.kind === "live");
  liveIndex = liveList.findIndex((i) => i.id === item.id);
  openPlayer(item.name);
  stopPlayback();

  const formats = liveFormats();
  const canHls = formats.length === 0 || formats.includes("m3u8");
  const canTs = formats.length === 0 || formats.includes("ts");
  const hlsUrl = await invoke<string>("stream_url", { kind: "live", id: item.id, ext: "m3u8" });
  const tsUrl = await invoke<string>("stream_url", { kind: "live", id: item.id, ext: "ts" });

  const startTs = () => {
    currentUpstream = tsUrl;
    if (!mpegts.getFeatureList().mseLivePlayback) return showError("Live MPEG-TS playback isn't supported here.");
    ts = mpegts.createPlayer({ type: "mpegts", isLive: true, url: proxied(tsUrl) }, { enableStashBuffer: true, liveBufferLatencyChasing: false });
    ts.on(mpegts.Events.ERROR, (_t: string, detail: string) => showError(`Stream error: ${detail}`));
    ts.attachMediaElement(video);
    ts.load();
    Promise.resolve(ts.play()).catch(() => {});
  };

  if (canHls && Hls.isSupported()) {
    currentUpstream = hlsUrl;
    hls = new Hls({ enableWorker: true, lowLatencyMode: false, maxBufferLength: 30 });
    let fellBack = false;
    hls.on(Hls.Events.ERROR, (_e, data) => {
      if (!data.fatal) return;
      if (!fellBack && canTs) {
        fellBack = true;
        hls?.destroy();
        hls = null;
        startTs();
      } else {
        showError(`Couldn't play this channel (${data.details}).`);
      }
    });
    hls.loadSource(proxied(hlsUrl));
    hls.attachMedia(video);
    video.play().catch(() => {});
  } else if (canHls && video.canPlayType("application/vnd.apple.mpegurl")) {
    currentUpstream = hlsUrl;
    video.src = proxied(hlsUrl);
    video.play().catch(() => {});
  } else {
    startTs();
  }

  loadEpg(item.id);
  epgTimer = window.setInterval(() => loadEpg(item.id), 120_000);
}

async function loadEpg(streamId: string) {
  try {
    const res = await xtream<Json>("get_short_epg", { stream_id: streamId, limit: "2" });
    const list = asArray(res?.epg_listings);
    const parts = list.slice(0, 2).map((p, i) => {
      const start = Number(p.start_timestamp);
      const end = Number(p.stop_timestamp);
      const time = start ? ` ${hhmm(start)}${end ? `–${hhmm(end)}` : ""}` : "";
      return `${i === 0 ? "Now" : "Next"}: ${b64(p.title)}${time}`;
    });
    $("p-epg").textContent = parts.join("   ·   ");
  } catch {
    $("p-epg").textContent = "";
  }
}

function playVod(item: Item, title: string, startAt: number) {
  openPlayer(title);
  stopPlayback();
  invoke<string>("stream_url", { kind: item.kind, id: item.id, ext: item.ext }).then((url) => {
    currentUpstream = url;
    resumeKey = posKey(item.kind, item.id);
    video.src = proxied(url);
    if (startAt > 0) video.addEventListener("loadedmetadata", () => (video.currentTime = startAt), { once: true });
    video.play().catch(() => {});
  });
}

function saveResume() {
  if (!resumeKey || !video.duration || !isFinite(video.duration)) return;
  const t = video.currentTime;
  if (t < 30 || t > video.duration * 0.95) store.set(resumeKey, 0);
  else store.set(resumeKey, Math.floor(t));
}

let lastSave = 0;
video.addEventListener("timeupdate", () => {
  if (Date.now() - lastSave > 5000) {
    lastSave = Date.now();
    saveResume();
  }
});
video.addEventListener("ended", () => resumeKey && store.set(resumeKey, 0));

// ---------- Overlay controls & keyboard ----------

document.querySelectorAll<HTMLButtonElement>("[data-close]").forEach((b) =>
  b.addEventListener("click", () => (b.dataset.close === "player" ? closePlayer() : closeDetails())),
);

document.addEventListener("keydown", (ev) => {
  const playerOpen = !$("player").classList.contains("hidden");
  if (ev.key === "Escape") {
    if (document.fullscreenElement) return;
    if (playerOpen) closePlayer();
    else closeDetails();
    return;
  }
  if (!playerOpen) return;
  if (ev.key === "f") {
    if (document.fullscreenElement) document.exitFullscreen();
    else video.requestFullscreen().catch(() => {});
  }
  // Channel zapping for live TV
  if (liveIndex >= 0 && (ev.key === "PageUp" || ev.key === "PageDown")) {
    ev.preventDefault();
    const step = ev.key === "PageUp" ? -1 : 1;
    const next = liveList[(liveIndex + step + liveList.length) % liveList.length];
    if (next) playLive(next);
  }
});

$("player").addEventListener("click", (ev) => {
  if (ev.target === $("player")) closePlayer();
});
$("details").addEventListener("click", (ev) => {
  if (ev.target === $("details")) closeDetails();
});

// Movies and episodes don't zap.
video.addEventListener("loadstart", () => {
  if (resumeKey) liveIndex = -1;
});

startup();
