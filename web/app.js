/* MusicDock 前端：原生 JS，无构建步骤。所有用户数据都走 textContent，避免 XSS。 */

const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
const ACTIVE_STATES = new Set(["queued", "resolving", "downloading", "tagging"]);
const SUGGESTIONS = ["晴天 周杰伦", "五月天 温柔", "久石让 summer", "lofi"];
// 华语主流官方录音的版权多在腾讯（酷狗/QQ）与酷我；音源权重只做同分决胜，匹配质量优先
const SOURCE_WEIGHT = {
  netease: 8,
  kuwo: 7,
  qq: 8,
  kugou: 9,
  audius: 5,
  ccmixter: 5,
  wikimedia: 5,
  jamendo: 4,
  fma: 4,
  internetarchive: 3,
  "5sing": 2,
};
const LOW_PRIORITY_WORDS = [
  "伴奏", "翻唱", "原唱", "cover", "karaoke", "ktv", "纯音乐",
  "live", "现场", "演唱会", "dj", "remix", "片段", "demo", "抖音",
];

const state = {
  view: "now",
  // Windows 上「在文件夹中显示」打开的是资源管理器，文案跟着平台走
  isWindows: /windows/i.test(navigator.userAgent || ""),
  sources: [],
  enabled: new Set(),
  results: new Map(),
  order: [],
  selected: new Set(),
  quality: "lossless",
  search: {
    active: false,
    done: false,
    keyword: "",
    total: 0,
    expected: 0,
    status: {},
  },
  queue: { active: [], recent: [] },
  library: [],
  settings: null,
  playing: null,
  searchSource: null,
  libraryFilter: "",
  animatedRows: new Set(),
  lyrics: { lines: [], active: -1, token: 0 },
};

let blankTemplate = null;

/* ---------- 小工具 ---------- */

function icon(name, cls = "") {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  if (cls) svg.setAttribute("class", cls);
  svg.setAttribute("aria-hidden", "true");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `#i-${name}`);
  svg.append(use);
  return svg;
}

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue;
    if (key === "class") node.className = value;
    else if (key === "text") node.textContent = value;
    else if (key === "html") node.innerHTML = value;
    else if (key === "style") node.setAttribute("style", value);
    else if (key === "dataset") Object.assign(node.dataset, value);
    else if (key.startsWith("on") && typeof value === "function") {
      node.addEventListener(key.slice(2).toLowerCase(), value);
    } else if (key === "checked") node.checked = value;
    else if (value === true) node.setAttribute(key, "");
    else node.setAttribute(key, value);
  }
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

function normalizeMatch(text) {
  return String(text || "")
    .toLowerCase()
    .replace(/[\s\-_·.,，。!！?？()（）\[\]【】'"]+/g, "");
}

function sortResults() {
  const target = normalizeMatch(state.search.keyword);
  const tokens = state.search.keyword
    .split(/\s+/)
    .map(normalizeMatch)
    .filter(Boolean);
  const score = (track) => {
    const title = normalizeMatch(track.title);
    const artist = normalizeMatch(track.artist_text);
    const haystack = title + artist;
    const matched = tokens.filter((token) => haystack.includes(token)).length;
    const titleHits = tokens.filter((token) => title.includes(token)).length;
    const artistHits = tokens.filter((token) => artist.includes(token)).length;
    const exact = title === target ? 1 : 0;
    const penalty = LOW_PRIORITY_WORDS.some((word) => title.includes(word)) ? 1 : 0;
    // 关键词命中歌手名且为独唱时加成，让官方独唱版排在合唱/Live 之前；音源权重只做同分决胜
    const solo = Array.isArray(track.artists) && track.artists.length === 1 ? 1 : 0;
    return (
      exact * 200 +
      artistHits * 25 +
      (artistHits && solo ? 50 : 0) -
      penalty * 120 +
      (tokens.length && matched === tokens.length ? 60 : 0) +
      titleHits * 30 +
      matched * 15 +
      (track.lossless ? 5 : 0) +
      (SOURCE_WEIGHT[track.source] || 3)
    );
  };
  const scores = state.search.scores ??= new Map();
  for (const uid of state.order) {
    if (!scores.has(uid)) scores.set(uid, score(state.results.get(uid)));
  }
  state.order.sort((a, b) => scores.get(b) - scores.get(a));
}

function fmtDuration(seconds) {
  const total = Math.max(0, Math.floor(Number(seconds) || 0));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}` : `${m}:${String(s).padStart(2, "0")}`;
}

function fmtBytes(bytes) {
  const value = Number(bytes) || 0;
  if (value >= 1024 ** 3) return `${(value / 1024 ** 3).toFixed(2)} GB`;
  if (value >= 1024 ** 2) return `${(value / 1024 ** 2).toFixed(1)} MB`;
  if (value >= 1024) return `${(value / 1024).toFixed(0)} KB`;
  return `${value} B`;
}

function fmtSpeed(bytesPerSecond) {
  const value = Number(bytesPerSecond) || 0;
  if (value <= 0) return "";
  return `${(value / 1024 / 1024).toFixed(1)} MB/s`;
}

function sourceMeta(key) {
  return state.sources.find((item) => item.key === key) || {
    key,
    name: key,
    short: key,
    accent: "#8d9187",
  };
}

function safeColor(value) {
  return /^#[0-9a-f]{3,8}$/i.test(value || "") ? value : "#8d9187";
}

function toast(title, message = "", kind = "info", timeout = 4200) {
  const container = $("#toasts");
  const node = el(
    "div",
    { class: `toast ${kind === "error" ? "is-error" : kind === "success" ? "is-success" : ""}` },
    el("div", {}, el("strong", { text: title }), message ? el("p", { text: message }) : null)
  );
  node.onclick = () => node.remove();
  container.prepend(node);
  while (container.children.length > 2) container.lastElementChild.remove();
  setTimeout(() => {
    node.style.opacity = "0";
    node.style.transform = "translateX(12px)";
    node.style.transition = "opacity 180ms ease, transform 180ms ease";
    setTimeout(() => node.remove(), 220);
  }, timeout);
}

async function api(path, options = {}) {
  const response = await fetch(path, {
    headers: { "Content-Type": "application/json", ...(options.headers || {}) },
    ...options,
  });
  let payload = {};
  try {
    payload = await response.json();
  } catch {
    payload = {};
  }
  if (!response.ok) {
    const detail = typeof payload.detail === "string" ? payload.detail : `请求失败（${response.status}）`;
    throw new Error(detail);
  }
  return payload;
}

/* ---------- 启动 ---------- */

async function init() {
  blankTemplate = $("#blankState").cloneNode(true);
  bindGlobalEvents();
  document.addEventListener("click", event => {
    if (!event.target.closest(".source-board")) $(".source-board").open = false;
  });
  buildSuggestions();
  initAmbient();
  initPlayer();
  initAccounts();
  await Promise.all([loadSources(), loadSettings()]);
  connectEvents();
  routeFromHash();
  refreshLibraryStats();
  const initialQuery = new URLSearchParams(location.search).get("q");
  if (initialQuery) {
    switchView("search");
    $("#searchInput").value = initialQuery;
    runSearch(initialQuery);
  }
}

function bindGlobalEvents() {
  $$("[data-view]").forEach((node) => {
    node.addEventListener("click", (event) => {
      event.preventDefault();
      switchView(node.dataset.view);
    });
  });

  $("#searchForm").addEventListener("submit", (event) => {
    event.preventDefault();
    const keyword = $("#searchInput").value.trim();
    if (!keyword) {
      $("#searchInput").focus();
      return;
    }
    runSearch(keyword);
  });

  $("#qualitySelect").addEventListener("change", (event) => {
    state.quality = event.target.value;
    localStorage.setItem("musicdock.quality", state.quality);
  });

  $("#sourceFilter").addEventListener("click", (event) => {
    const chip = event.target.closest("[data-source]");
    if (!chip) return;
    toggleSource(chip.dataset.source);
  });

  $("#results").addEventListener("click", (event) => {
    const suggestion = event.target.closest("[data-q]");
    if (suggestion) {
      $("#searchInput").value = suggestion.dataset.q;
      runSearch(suggestion.dataset.q);
      return;
    }
    const action = event.target.closest("[data-act]");
    if (action) {
      const row = action.closest("[data-uid]");
      const track = state.results.get(row?.dataset.uid);
      if (!track) return;
      if (action.dataset.act === "preview") playTrack(track);
      if (action.dataset.act === "download") enqueueTracks([track]);
    }
  });

  $("#results").addEventListener("change", (event) => {
    if (event.target.id === "selectAll") {
      const checked = event.target.checked;
      for (const track of visibleResults()) {
        if (checked) state.selected.add(track.uid);
        else state.selected.delete(track.uid);
      }
      renderResults();
      updateSelectionBar();
      return;
    }
    if (event.target.classList.contains("row-check")) {
      const row = event.target.closest("[data-uid]");
      if (!row) return;
      if (event.target.checked) state.selected.add(row.dataset.uid);
      else state.selected.delete(row.dataset.uid);
      row.classList.toggle("is-selected", event.target.checked);
      updateSelectionBar();
    }
  });

  $("#clearSelection").addEventListener("click", () => {
    state.selected.clear();
    renderResults();
    updateSelectionBar();
  });

  $("#downloadSelected").addEventListener("click", () => {
    const tracks = [...state.selected].map((uid) => state.results.get(uid)).filter(Boolean);
    if (!tracks.length) return;
    enqueueTracks(tracks);
    state.selected.clear();
    renderResults();
    updateSelectionBar();
  });

  $("#queueBtn").addEventListener("click", openQueue);
  $("#closeQueue").addEventListener("click", closeQueue);
  $("#overlay").addEventListener("click", closeQueue);
  $("#queueFolderBtn").addEventListener("click", openMusicFolder);
  $("#folderBtn").addEventListener("click", openMusicFolder);
  $("#libraryFolderBtn").addEventListener("click", openMusicFolder);
  $("#openFolderBtn").addEventListener("click", openMusicFolder);

  $("#libraryFilter").addEventListener("input", (event) => {
    state.libraryFilter = event.target.value.trim();
    renderLibrary();
  });

  $("#settingsForm").addEventListener("submit", saveSettings);
  $("#libraryList").addEventListener("click", handleLibraryAction);

  $("#playlistBtn").addEventListener("click", openPlaylistModal);
  $("#modalClose").addEventListener("click", closeModal);
  $("#modalLayer").addEventListener("click", (event) => {
    if (event.target.id === "modalLayer") closeModal();
  });

  $("#playerToggle").addEventListener("click", togglePlayback);
  $("#playerClose").addEventListener("click", closePlayer);
  $("#playerLyrics").addEventListener("click", toggleLyrics);
  initLyricsDrag();
  const audio = $("#audio");
  audio.addEventListener("play", () => {
    $("#playerToggle").replaceChildren(icon("pause"));
    $("#playerToggle").setAttribute("aria-label", "暂停");
    document.body.classList.add("is-playing");
  });
  audio.addEventListener("pause", () => {
    $("#playerToggle").replaceChildren(icon("play"));
    $("#playerToggle").setAttribute("aria-label", "播放");
    document.body.classList.remove("is-playing");
  });
  document.addEventListener("keydown", (event) => {
    const tag = document.activeElement?.tagName;
    const typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
    if (event.key === "/" && !typing) {
      event.preventDefault();
      switchView("search");
      $("#searchInput").focus();
    }
    if (event.key === "Escape") {
      if (!$("#modalLayer").hidden) closeModal();
      else if ($("#queueDrawer").classList.contains("is-open")) closeQueue();
      else if (state.view === "now") switchView("search");
    }
    if (event.code === "Space" && !typing && tag !== "BUTTON" && state.playing && $("#modalLayer").hidden) {
      event.preventDefault();
      togglePlayback();
    }
  });

  window.addEventListener("hashchange", routeFromHash);
}

function buildSuggestions() {
  const container = $("#suggestions");
  container.replaceChildren();
  for (const keyword of SUGGESTIONS) {
    container.append(el("button", { type: "button", dataset: { q: keyword }, text: keyword }));
  }
}

/* ---------- 数据加载 ---------- */

async function loadSources() {
  try {
    const payload = await api("api/sources");
    state.sources = payload.sources;
    let saved = null;
    try {
      saved = JSON.parse(localStorage.getItem("musicdock.sources.v2") || "null");
    } catch {
      saved = null;
    }
    const valid = new Set(state.sources.map((source) => source.key));
    const initial = Array.isArray(saved) ? saved.filter((key) => valid.has(key)) : null;
    // 新版本新增的音源（浏览器里从没见过）自动并入默认选择，用户自己关掉的保持关闭
    let known = null;
    try {
      known = JSON.parse(localStorage.getItem("musicdock.sources.known.v2") || "null");
    } catch {
      known = null;
    }
    let merged = initial;
    if (initial && initial.length) {
      const seen = new Set(Array.isArray(known) ? known : initial);
      for (const source of state.sources) {
        if (!seen.has(source.key) && source.default_enabled && !merged.includes(source.key)) {
          merged = [...merged, source.key];
        }
      }
    }
    state.enabled = new Set(
      merged && merged.length ? merged : state.sources.filter((source) => source.default_enabled).map((source) => source.key)
    );
    localStorage.setItem("musicdock.sources.known.v2", JSON.stringify(state.sources.map((source) => source.key)));
    if (merged && merged.length) localStorage.setItem("musicdock.sources.v2", JSON.stringify(merged));
    if (!state.enabled.size) state.enabled.add(state.sources[0].key);
    renderSourceFilter();
    renderSourceBoard();
    renderSourceNotes();
  } catch (error) {
    toast("音源列表加载失败", error.message, "error");
  }
}

async function loadSettings() {
  try {
    const settings = await api("api/settings");
    state.settings = settings;
    $("#saveDir").value = settings.save_dir;
    $("#concurrency").value = String(settings.concurrency);
    $("#mirrorToggle").checked = settings.mirror_enabled;
    const quality = localStorage.getItem("musicdock.quality");
    state.quality = quality || settings.quality_pref || "lossless";
    $("#qualitySelect").value = state.quality;
    $("#defaultQuality").value = settings.quality_pref || "lossless";
    $("#versionText").textContent = `v${settings.version}`;
  } catch (error) {
    toast("设置加载失败", error.message, "error");
  }
}

async function refreshLibraryStats() {
  try {
    const payload = await api("api/library?limit=1");
    const stats = payload.stats || { count: 0, size: 0 };
    $("#libraryStats").textContent = stats.count
      ? `${stats.count} 首 · ${fmtBytes(stats.size)}${state.settings ? ` · ${state.settings.save_dir}` : ""}`
      : "还没有下载记录。";
  } catch {
    /* 统计失败不打扰 */
  }
}

/* ---------- 音源状态 ---------- */

function renderSourceFilter() {
  const container = $("#sourceFilter");
  container.replaceChildren();
  for (const source of state.sources) {
    const on = state.enabled.has(source.key);
    const chip = el(
      "button",
      {
        type: "button",
        class: `chip ${on ? "is-on" : "is-off"}`,
        dataset: { source: source.key },
        title: source.note,
        "aria-pressed": on ? "true" : "false",
      },
      el("span", { class: "dot", style: `--c:${safeColor(source.accent)}` }),
      source.short
    );
    container.append(chip);
  }
}

function renderSourceBoard() {
  const board = $("#sourceBoard");
  board.replaceChildren();
  for (const source of state.sources) {
    const status = state.search.status[source.key] || {};
    let uiState = "idle";
    let label = "待命";
    if (!state.enabled.has(source.key)) {
      uiState = "off";
      label = "关闭";
    } else if (state.search.active && !status.done) {
      uiState = status.error ? "error" : "busy";
      label = status.error ? "失败" : "搜索中";
    } else if (status.done) {
      uiState = status.error ? "error" : "ok";
      label = status.error ? "失败" : `${status.count ?? 0} 首`;
    }
    board.append(
      el(
        "li",
        { dataset: { state: uiState }, title: status.error || source.note || "" },
        el("span", { class: "dot" }),
        el("span", { class: "b-name", text: source.name }),
        el("span", { class: "b-state", text: label })
      )
    );
  }
  const enabled = state.sources.filter((source) => state.enabled.has(source.key));
  if (state.search.active) {
    const done = enabled.filter((source) => state.search.status[source.key]?.done).length;
    $("#sourceSummary").textContent = `${done}/${enabled.length} 已返回`;
  } else if (state.search.done) {
    $("#sourceSummary").textContent = `${state.search.total} 首`;
  } else {
    $("#sourceSummary").textContent = `${enabled.length} / ${state.sources.length} 启用`;
  }
}

function renderSourceNotes() {
  const list = $("#sourceNotes");
  list.replaceChildren();
  for (const source of state.sources) {
    list.append(
      el(
        "li",
        {},
        el("span", { class: "dot", style: `--c:${safeColor(source.accent)}` }),
        el("span", { class: "name", text: source.name }),
        el("span", { text: source.note || (source.supports_lossless ? "支持无损" : "公开音源") })
      )
    );
  }
}

function toggleSource(key) {
  if (state.enabled.has(key)) {
    if (state.enabled.size === 1) {
      toast("至少保留一个音源", "全部关掉就搜不了歌了。", "error");
      return;
    }
    state.enabled.delete(key);
  } else {
    state.enabled.add(key);
  }
  localStorage.setItem("musicdock.sources.v2", JSON.stringify([...state.enabled]));
  renderSourceFilter();
  renderSourceBoard();
}

/* ---------- 搜索 ---------- */

function visibleResults() {
  return state.order.map((uid) => state.results.get(uid)).filter(Boolean);
}

function runSearch(keyword) {
  state.searchSource?.close();
  document.body.classList.add("has-search");
  const url = new URL(location.href);
  url.searchParams.set("q", keyword);
  history.replaceState(null, "", url);
  state.search = {
    active: true,
    done: false,
    keyword,
    total: 0,
    expected: state.enabled.size,
    status: {},
  };
  resultsWindow.clear();
  state.results.clear();
  state.order = [];
  state.selected.clear();
  state.animatedRows.clear();
  updateSelectionBar();
  document.body.classList.add("is-searching");
  $(".source-board").open = false;
  $("#searchBtn").disabled = true;
  $("#searchBtn").textContent = "搜索中";
  renderSourceBoard();
  renderResults();
  updateSearchMeta();

  const keys = [...state.enabled].join(",");
  const source = new EventSource(
    `api/search/stream?q=${encodeURIComponent(keyword)}&sources=${encodeURIComponent(keys)}&limit=12`
  );
  state.searchSource = source;
  let received = false;

  source.onmessage = (event) => {
    if (source !== state.searchSource) return;
    let payload;
    try {
      payload = JSON.parse(event.data);
    } catch {
      return;
    }
    if (payload.type === "start") {
      for (const item of payload.sources) {
        state.search.status[item.key] = { done: false, count: 0, error: null };
      }
      renderSourceBoard();
      return;
    }
    if (payload.type === "result") {
      received = true;
      state.search.status[payload.source] = {
        done: true,
        count: payload.count,
        error: payload.error,
        ms: payload.ms,
      };
      if (payload.tracks?.length) {
        for (const track of payload.tracks) {
          if (!state.results.has(track.uid)) {
            state.results.set(track.uid, track);
            state.order.push(track.uid);
          }
        }
      }
      state.search.total = state.order.length;
      sortResults();
      renderSourceBoard();
      renderResults();
      updateSearchMeta();
      return;
    }
    if (payload.type === "done") {
      finishSearch();
      return;
    }
    if (payload.type === "error") {
      finishSearch(payload.message);
    }
  };

  source.onerror = () => {
    if (!state.search.active || source !== state.searchSource) return;
    source.close();
    if (!received) fallbackSearch(keyword);
    else finishSearch("连接中断，已收到部分结果");
  };
}

async function fallbackSearch(keyword) {
  const owner = state.search;
  try {
    const keys = [...state.enabled].join(",");
    const payload = await api(
      `api/search?q=${encodeURIComponent(keyword)}&sources=${encodeURIComponent(keys)}&limit=12`
    );
    if (owner !== state.search) return;
    for (const [key, result] of Object.entries(payload.results)) {
      state.search.status[key] = { done: true, count: result.count, error: result.error, ms: result.ms };
      for (const track of result.tracks) {
        if (!state.results.has(track.uid)) {
          state.results.set(track.uid, track);
          state.order.push(track.uid);
        }
      }
    }
    state.search.total = state.order.length;
    sortResults();
    finishSearch();
  } catch (error) {
    if (owner === state.search) finishSearch(error.message);
  }
}

function finishSearch(message = "") {
  state.search.active = false;
  state.search.done = true;
  state.searchSource?.close();
  state.searchSource = null;
  document.body.classList.remove("is-searching");
  $("#searchBtn").disabled = false;
  $("#searchBtn").textContent = "搜索";
  renderSourceBoard();
  renderResults();
  updateSearchMeta(message);
  if (!state.order.length) {
    toast("没有找到结果", "换个关键词，或者少开几个音源再试。", "error");
  }
}

function updateSearchMeta(message = "") {
  const meta = $("#searchMeta");
  meta.replaceChildren();
  const enabledCount = state.enabled.size;
  if (state.search.active) {
    meta.append(el("span", { class: "spinner" }));
    const done = Object.values(state.search.status).filter((item) => item.done).length;
    meta.append(
      el("span", { class: "meta-strong", text: `正在搜索「${state.search.keyword}」` }),
      el("span", { text: `已收到 ${state.search.total} 首 · ${done}/${enabledCount} 个音源返回` })
    );
    return;
  }
  if (state.search.done) {
    const failed = Object.entries(state.search.status).filter(([, value]) => value.error);
    meta.append(
      el("span", { class: "meta-strong", text: `「${state.search.keyword}」` }),
      el("span", { text: `${state.search.total} 首` })
    );
    if (failed.length) {
      meta.append(
        el("span", {
          text: `${failed.length} 个音源失败`,
          title: failed.map(([key, value]) => `${sourceMeta(key).name}: ${value.error}`).join("\n"),
        })
      );
    }
    if (message) meta.append(el("span", { text: message }));
  }
}

/* ---------- 结果渲染 ---------- */

const resultsWindow = new SongRows("#results", 69, trackRow, (row, track) => {
  const checked = state.selected.has(track.uid);
  row.classList.toggle("is-selected", checked);
  row.classList.toggle("is-playing", state.playing?.uid === track.uid);
  const box = row.querySelector(".row-check");
  if (box.checked !== checked) box.checked = checked;
});

function syncSelectAll() {
  const box = $("#selectAll");
  if (box) {
    box.checked = state.order.length > 0 && state.selected.size === state.order.length;
    box.indeterminate = state.selected.size > 0 && !box.checked;
  }
}

function renderResults() {
  const container = $("#results");
  if (state.view !== "search") {
    if (container.childElementCount) resultsWindow.clear();
    return;
  }
  if (!state.order.length) resultsWindow.clear();
  container.classList.toggle(
    "is-empty",
    !state.order.length && !state.search.active && !state.search.done
  );

  if (state.search.active && !state.order.length) {
    for (let i = 0; i < 5; i += 1) container.append(skeletonRow(i));
    return;
  }

  if (!state.order.length) {
    if (state.search.done) {
      container.append(emptyResults());
    } else {
      container.append(blankTemplate.cloneNode(true));
    }
    return;
  }

  resultsWindow.show(visibleResults(), resultHead);
  syncSelectAll();
}

function resultHead() {
  const allSelected = visibleResults().every((track) => state.selected.has(track.uid));
  return el(
    "div",
    { class: "result-head" },
    el(
      "label",
      { class: "check" },
      el("input", {
        type: "checkbox",
        id: "selectAll",
        checked: allSelected,
        "aria-label": "全选当前结果",
      })
    ),
    el("span", { text: "歌曲" }),
    el("span", { text: "专辑" }),
    el("span", { text: "时长" }),
    el("span", { text: "音质" }),
    el("span", { text: "音源" }),
    el("span", { text: "操作", style: "text-align:right" })
  );
}

function trackRow(track, index = 0) {
  const meta = sourceMeta(track.source);
  const selected = state.selected.has(track.uid);
  const playing = state.playing?.uid === track.uid;
  const isNew = !state.animatedRows.has(track.uid);
  if (isNew) state.animatedRows.add(track.uid);
  const row = el("div", {
    class: `track-row${selected ? " is-selected" : ""}${playing ? " is-playing" : ""}${isNew ? " row-enter" : ""}`,
    dataset: { uid: track.uid },
    style: `--i:${Math.min(index, 12)}`,
  });

  row.append(
    el(
      "label",
      { class: "check" },
      el("input", {
        type: "checkbox",
        class: "row-check",
        checked: selected,
        "aria-label": `选择 ${track.title}`,
      })
    ),
    el(
      "div",
      { class: "track-main" },
      coverNode(track, "cover"),
      el(
        "div",
        { class: "track-text" },
        el("span", { class: "t-title", text: track.title, title: track.title }),
        el("span", { class: "t-artist", text: track.artist_text, title: track.artist_text })
      )
    ),
    el("div", { class: "t-album", text: track.album || "—", title: track.album || "" }),
    el("div", { class: "t-duration", text: track.duration ? fmtDuration(track.duration) : "—" }),
    el(
      "div",
      { class: "col-quality" },
      el("span", {
        class: `badge q-${track.max_quality}`,
        text: track.max_quality === "flac" ? "无损" : track.max_quality_label,
      })
    ),
    el(
      "div",
      { class: "col-source" },
      el(
        "span",
        { class: "source-pill" },
        el("span", { class: "dot", style: `--c:${safeColor(meta.accent)}` }),
        meta.short
      )
    ),
    el(
      "div",
      { class: "row-actions" },
      el(
        "button",
        {
          type: "button",
          class: "row-btn",
          dataset: { act: "preview" },
          title: "试听",
          "aria-label": `试听 ${track.title}`,
        },
        icon("play")
      ),
      el(
        "button",
        {
          type: "button",
          class: "row-btn is-accent",
          dataset: { act: "download" },
          title: "下载",
          "aria-label": `下载 ${track.title}`,
        },
        icon("download")
      )
    )
  );
  return row;
}

function skeletonRow(index) {
  return el(
    "div",
    { class: "skeleton-row" },
    el("span"),
    el(
      "div",
      { class: "track-main" },
      el("span", { class: "sk sk-cover" }),
      el("div", { style: "flex:1" }, el("div", { class: "sk sk-title" }), el("div", { class: "sk sk-sub" }))
    ),
    el("span", { class: "sk sk-album" }),
    el("span", { class: "sk sk-duration" }),
    el("span", { class: "sk sk-quality" }),
    el("span", { class: "sk sk-source" }),
    el("span")
  );
}

function emptyResults() {
  return el(
    "div",
    { class: "blank-state" },
    el(
      "div",
      { class: "blank-art", "aria-hidden": "true" },
      ...[28, 54, 42, 72, 46, 62, 34, 58, 40, 68, 44, 60].map((height) =>
        el("span", { style: `--h:${height}%` })
      )
    ),
    el("h2", { text: "没有找到" }),
    el("p", { text: "换个关键词试试，或者打开更多音源。" }),
    el(
      "div",
      { class: "suggestions" },
      ...SUGGESTIONS.slice(0, 3).map((keyword) =>
        el("button", { type: "button", dataset: { q: keyword }, text: keyword })
      )
    )
  );
}

function coverNode(track, className) {
  if (track.cover_url && /^https?:\/\//i.test(track.cover_url)) {
    const image = el("img", {
      class: className,
      src: track.cover_url,
      alt: "",
      loading: "lazy",
      referrerpolicy: "no-referrer",
    });
    image.addEventListener("error", () => {
      image.replaceWith(fallbackCover(className));
    }, { once: true });
    return image;
  }
  return fallbackCover(className);
}

function fallbackCover(className) {
  return el("div", { class: `${className} cover-fallback` }, icon("music"));
}

function updateSelectionBar() {
  syncSelectAll();
  const bar = $("#selectionBar");
  const count = state.selected.size;
  bar.hidden = count === 0;
  $("#selectionCount").textContent = String(count);
}

/* ---------- 下载 ---------- */

async function enqueueTracks(tracks) {
  if (!tracks.length) return;
  try {
    const payload = await api("api/downloads", {
      method: "POST",
      body: JSON.stringify({
        items: tracks.map((track) => ({ uid: track.uid })),
        quality: state.quality,
      }),
    });
    toast(
      `已加入队列`,
      `${payload.count} 首 · ${state.quality === "lossless" ? "无损优先" : state.quality === "standard" ? "标准音质" : "最高音质"}`,
      "success"
    );
    openQueue();
  } catch (error) {
    toast("加入队列失败", error.message, "error");
  }
}

function connectEvents() {
  const events = new EventSource("api/events");
  events.onmessage = (event) => {
    let payload;
    try {
      payload = JSON.parse(event.data);
    } catch {
      return;
    }
    if (payload.type === "snapshot") {
      state.queue = payload.data;
      renderQueue();
      return;
    }
    if (payload.type === "job") {
      applyJob(payload.job);
      return;
    }
    // 文件入库后再更新曲库，每首只请求一次。
    if (payload.type === "library") {
      if (state.view === "library") loadLibrary();
      else refreshLibraryStats();
    }
  };
}

function applyJob(job) {
  // 进度推送只触碰该任务的文字和进度条，避免一批下载时反复生成整张列表。
  const index = state.queue.active.findIndex(item => item.id === job.id);
  if (index >= 0 && ACTIVE_STATES.has(job.status)) {
    state.queue.active[index] = job;
    const row = $("#queueActive").children[index];
    if (row && row.dataset.job === job.id) updateJobRow(row, job, true);
    return;
  }
  const wasDone = state.queue.recent.some((item) => item.id === job.id && item.status === job.status);
  state.queue.active = state.queue.active.filter((item) => item.id !== job.id);
  state.queue.recent = state.queue.recent.filter((item) => item.id !== job.id);
  if (ACTIVE_STATES.has(job.status)) {
    state.queue.active.unshift(job);
    if (state.queue.active.length > 1 && $("#queueDrawer").classList.contains("is-open")) {
      $("#queueActive").prepend(queueItem(job, true));
      updateQueueCount();
      return;
    }
  } else {
    state.queue.recent.unshift(job);
    state.queue.recent = state.queue.recent.slice(0, 30);
    if (!wasDone && job.status === "done") {
      toast("下载完成", `${job.track.title} · ${job.quality_label}`, "success", 2600);
    }
    if (!wasDone && job.status === "failed") {
      toast("下载失败", `${job.track.title}：${job.error}`, "error", 6200);
    }
  }
  renderQueue();
}

function updateQueueCount() {
  const activeCount = state.queue.active.length;
  $("#queueCount").hidden = activeCount === 0;
  $("#queueCount").textContent = String(activeCount);
  $("#queueSummary").textContent = activeCount
    ? `${activeCount} 个任务进行中`
    : state.queue.recent.length
      ? "队列空闲"
      : "还没有任务";

}

function renderQueue() {
  updateQueueCount();
  const activeContainer = $("#queueActive");
  const recentContainer = $("#queueRecent");
  activeContainer.replaceChildren();
  recentContainer.replaceChildren();
  if (!$("#queueDrawer").classList.contains("is-open")) return;
  if (!state.queue.active.length) {
    activeContainer.append(el("p", { class: "queue-empty", text: "队列空闲。搜索后点下载即可。" }));
  } else {
    const fragment = document.createDocumentFragment();
    for (const job of state.queue.active) fragment.append(queueItem(job, true));
    activeContainer.append(fragment);
  }

  if (!state.queue.recent.length) {
    recentContainer.append(el("p", { class: "queue-empty", text: "还没有完成的任务。" }));
  } else {
    for (const job of state.queue.recent.slice(0, 8)) recentContainer.append(queueItem(job, false));
  }
}

function updateJobRow(row, job, active) {
  const percent = Math.max(0, Math.min(100, Number(job.percent) || 0));
  const subtitle = active
    ? job.status === "downloading"
      ? `${fmtBytes(job.bytes_done)} / ${fmtBytes(job.bytes_total)} · ${fmtSpeed(job.speed) || "连接中"}`
      : job.status_text
    : job.status === "done"
      ? `${job.quality_label || ""} · ${fmtBytes(job.bytes_done)}`
      : job.error || job.status_text;

  row.querySelector(".q-sub").textContent = `${job.track.artist_text} · ${subtitle}`;
  if (active) {
    row.querySelector(".q-progress span").style.width = percent + "%";
    row.querySelector(".q-meta span:first-child").textContent = job.status === "downloading" ? percent.toFixed(1) + "%" : job.status_text;
    row.querySelector(".q-meta span:last-child").textContent = job.note || job.quality_label || "";
  }
}

function queueItem(job, active) {
  const item = el(
    "div",
    { class: "queue-item", dataset:{job:job.id} },
    coverNode(job.track, "cover"),
    el(
      "div",
      { style: "min-width:0" },
      el("div", { class: "q-title", text: job.track.title, title: job.track.title }),
      el("div", { class: "q-sub" }),
      active
        ? el("div", {},
            el("div", { class: "q-progress" }, el("span")),
            el("div", { class: "q-meta" }, el("span"), el("span"))
          )
        : null
    ),
    active
      ? el(
          "button",
          {
            type: "button",
            class: "icon-btn q-cancel",
            title: "取消",
            "aria-label": "取消下载",
            onclick: () => cancelJob(job.id),
          },
          icon("close")
        )
      : el("span", { title: job.path || "", style: "align-self:center;color:var(--faint);font-size:10px;text-align:right" }, job.status === "done" ? "完成" : "失败")
  );
  updateJobRow(item, job, active);
  return item;
}

async function cancelJob(jobId) {
  try {
    await api(`api/downloads/${jobId}`, { method: "DELETE" });
  } catch (error) {
    toast("取消失败", error.message, "error");
  }
}

function openQueue() {
  $("#queueDrawer").classList.add("is-open");
  $("#queueDrawer").setAttribute("aria-hidden", "false");
  $("#overlay").hidden = false;
  document.body.classList.add("drawer-open");
  renderQueue();
}

function closeQueue() {
  $("#queueDrawer").classList.remove("is-open");
  $("#queueDrawer").setAttribute("aria-hidden", "true");
  $("#overlay").hidden = true;
  document.body.classList.remove("drawer-open");
  renderQueue();
}

async function openMusicFolder() {
  try {
    await api("api/open-folder", { method: "POST", body: "{}" });
  } catch (error) {
    toast("无法打开目录", error.message, "error");
  }
}

/* ---------- 曲库 ---------- */

const libraryWindow = new SongRows("#libraryList", 69, libraryRow);
let indexedSongs = null, searchTexts = [];
let libraryRequest = 0;

function filteredLibrary() {
  const keyword = state.libraryFilter.toLowerCase();
  if (!keyword) return state.library;
  if (indexedSongs !== state.library) {
    indexedSongs = state.library;
    searchTexts = indexedSongs.map(item => [item.title,item.artist_text,item.album || ""].join(" ").toLowerCase());
  }
  return indexedSongs.filter((_,i) => searchTexts[i].includes(keyword));
}

async function loadLibrary() {
  const request = ++libraryRequest;
  const container = $("#libraryList");
  if (!state.library.length) {
    container.replaceChildren(
      ...Array.from({ length: 4 }, () => skeletonRow(0))
    );
  }
  try {
    const payload = await api("api/library?limit=500");
    if (state.view !== "library" || request !== libraryRequest) return;
    state.library = payload.items;
    const stats = payload.stats || { count: 0, size: 0 };
    $("#libraryStats").textContent = stats.count
      ? `${stats.count} 首 · ${fmtBytes(stats.size)}${state.settings ? ` · ${state.settings.save_dir}` : ""}`
      : "还没有下载记录。";
    renderLibrary();
  } catch (error) {
    if (state.view !== "library" || request !== libraryRequest) return;
    libraryWindow.clear();
    container.replaceChildren(el("p", { class: "queue-empty", text: `曲库加载失败：${error.message}` }));
  }
}

function renderLibrary() {
  const container = $("#libraryList");
  const items = filteredLibrary();
  if (!items.length) {
    libraryWindow.clear();
    container.append(
      el(
        "div",
        { class: "library-empty" },
        el("h2", { text: state.library.length ? "没有匹配的曲目" : "曲库还是空的" }),
        el("p", {
          text: state.library.length ? "换个筛选词试试。" : "去搜索页找一首歌，下载后会出现在这里。",
        }),
        state.library.length
          ? null
          : el(
              "button",
              { class: "btn btn-primary", type: "button", onclick: () => switchView("search") },
              "去搜索"
            )
      )
    );
    return;
  }

  libraryWindow.show(items, () =>
    el(
      "div",
      { class: "lib-head" },
      el("span", { text: "歌曲" }),
      el("span", { text: "音质" }),
      el("span", { text: "音源" }),
      el("span", { text: "大小" }),
      el("span", { text: "下载时间" }),
      el("span", { text: "操作", style: "text-align:right" })
    )
  );

}

function libraryRow(item) {
  const meta = sourceMeta(item.source);
  const row = el("div", { class: "lib-row", dataset: { id: String(item.id) } });
  row.append(
    el(
      "div",
      { class: "track-main" },
      coverNode({ cover_url: item.cover_url }, "cover"),
      el(
        "div",
        { class: "track-text" },
        el("span", { class: "t-title", text: item.title, title: item.title }),
        el(
          "span",
          { class: "t-artist" },
          item.artist_text,
          item.exists === false ? el("span", { class: "lib-missing", text: " · 文件已丢失" }) : null
        )
      )
    ),
    el(
      "div",
      {},
      el("span", {
        class: `badge q-${item.quality || "unknown"}`,
        text: item.quality === "flac" ? "无损" : item.quality === "320k" ? "320K" : item.quality === "128k" ? "128K" : "未知",
      })
    ),
    el(
      "div",
      { class: "lib-source" },
      el(
        "span",
        { class: "source-pill" },
        el("span", { class: "dot", style: `--c:${safeColor(meta.accent)}` }),
        meta.short
      )
    ),
    el("div", { class: "lib-size", text: fmtBytes(item.size) }),
    el("div", { class: "lib-date", text: (item.created_at || "").replace("T", " ").slice(0, 16) }),
    el(
      "div",
      { class: "row-actions" },
      el(
        "button",
        { type: "button", class: "row-btn", dataset: { lib: "play", id: String(item.id) }, title: "播放", "aria-label": "播放" },
        icon("play")
      ),
      el(
        "button",
        { type: "button", class: "row-btn", dataset: { lib: "cover", id: String(item.id) }, title: "下载专辑封面", "aria-label": "下载专辑封面" },
        icon("download")
      ),
      el(
        "button",
        { type: "button", class: "row-btn", dataset: { lib: "reveal", id: String(item.id) }, title: state.isWindows ? "在资源管理器中显示" : "在 Finder 中显示", "aria-label": "在文件夹中显示" },
        icon("folder")
      ),
      el(
        "button",
        { type: "button", class: "row-btn", dataset: { lib: "delete", id: String(item.id) }, title: "删除", "aria-label": "删除" },
        icon("trash")
      )
    )
  );
  return row;
}

function coverFilename(header, fallback) {
  if (!header) return fallback;
  const utf8 = header.match(/filename\*=UTF-8''([^;]+)/i);
  if (utf8) {
    try {
      return decodeURIComponent(utf8[1]);
    } catch {
      return fallback;
    }
  }
  const plain = header.match(/filename="?([^";]+)"?/i);
  return plain ? plain[1] : fallback;
}

async function handleLibraryAction(event) {
  const button = event.target.closest("[data-lib]");
  if (!button) return;
  const id = Number(button.dataset.id);
  const item = state.library.find((entry) => entry.id === id);
  if (!item) return;
  if (button.dataset.lib === "play") {
    playLibraryItem(item);
    return;
  }
  if (button.dataset.lib === "cover") {
    try {
      const response = await fetch(`api/library/${id}/cover`);
      if (!response.ok) {
        let detail = "这首没有可用封面";
        try {
          detail = (await response.json()).detail || detail;
        } catch {}
        throw new Error(detail);
      }
      const blob = await response.blob();
      const objectUrl = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = objectUrl;
      link.download = coverFilename(
        response.headers.get("Content-Disposition"),
        `${item.artist_text} - ${item.title}.jpg`
      );
      document.body.append(link);
      link.click();
      link.remove();
      URL.revokeObjectURL(objectUrl);
      toast("封面已保存", item.title, "success");
    } catch (error) {
      toast("没有取到封面", error.message, "error");
    }
    return;
  }
  if (button.dataset.lib === "reveal") {
    try {
      await api(`api/library/${id}/reveal`, { method: "POST", body: "{}" });
    } catch (error) {
      toast("无法定位文件", error.message, "error");
    }
    return;
  }
  if (button.dataset.lib === "delete") {
    const ok = await confirmDialog(
      "删除这首？",
      `会同时删除本地文件「${item.title}」。这个操作不能撤销。`
    );
    if (!ok) return;
    // Windows 上正在播放的文件被播放器占着，直接删会失败；
    // 先关掉播放器把文件句柄放掉，等一小会儿再发删除请求。
    if (state.playing && state.playing.kind === "library" && state.playing.id === id) {
      closePlayer();
      await new Promise((resolve) => setTimeout(resolve, 150));
    }
    try {
      await api(`api/library/${id}?delete_file=true`, { method: "DELETE" });
      state.library = state.library.filter((entry) => entry.id !== id);
      deck.list = deck.list.filter(track => track.kind !== "library" || track.id !== id);
      if (state.playing) deck.index = deck.list.indexOf(state.playing);
      renderLibrary();
      refreshLibraryStats();
      toast("已删除", item.title, "success");
    } catch (error) {
      toast("删除失败", error.message, "error");
    }
  }
}

/* ---------- 歌词（顶部单行，可拖动） ---------- */

function clampLyricsPosition() {
  const node = $("#lyricsFloat");
  if (node.hidden || !node.style.left) return;
  const left = Math.min(
    Math.max(0, parseFloat(node.style.left) || 0),
    Math.max(0, window.innerWidth - node.offsetWidth)
  );
  const top = Math.min(
    Math.max(0, parseFloat(node.style.top) || 0),
    Math.max(0, window.innerHeight - node.offsetHeight)
  );
  node.style.left = `${left}px`;
  node.style.top = `${top}px`;
}

function initLyricsDrag() {
  const node = $("#lyricsFloat");
  try {
    const saved = JSON.parse(localStorage.getItem(LYRICS_POS_KEY) || "null");
    if (saved && Number.isFinite(saved.left) && Number.isFinite(saved.top)) {
      node.style.transform = "none";
      node.style.left = `${saved.left}px`;
      node.style.top = `${saved.top}px`;
      clampLyricsPosition();
    }
  } catch {
    /* 位置记录坏了就用默认的顶部居中 */
  }

  let dragging = false;
  let startX = 0;
  let startY = 0;
  let originLeft = 0;
  let originTop = 0;

  node.addEventListener("pointerdown", (event) => {
    if (event.button !== undefined && event.button !== 0) return;
    const rect = node.getBoundingClientRect();
    dragging = true;
    node.classList.add("is-dragging");
    node.style.transform = "none";
    node.style.left = `${rect.left}px`;
    node.style.top = `${rect.top}px`;
    originLeft = rect.left;
    originTop = rect.top;
    startX = event.clientX;
    startY = event.clientY;
    try {
      node.setPointerCapture(event.pointerId);
    } catch {
      /* 某些浏览器拿不到指针捕获，不影响拖动 */
    }
    event.preventDefault();
  });

  node.addEventListener("pointermove", (event) => {
    if (!dragging) return;
    const left = Math.min(
      Math.max(0, originLeft + event.clientX - startX),
      Math.max(0, window.innerWidth - node.offsetWidth)
    );
    const top = Math.min(
      Math.max(0, originTop + event.clientY - startY),
      Math.max(0, window.innerHeight - node.offsetHeight)
    );
    node.style.left = `${left}px`;
    node.style.top = `${top}px`;
  });

  const finish = (event) => {
    if (!dragging) return;
    dragging = false;
    node.classList.remove("is-dragging");
    try {
      node.releasePointerCapture(event.pointerId);
    } catch {
      /* 指针已经释放 */
    }
    localStorage.setItem(
      LYRICS_POS_KEY,
      JSON.stringify({
        left: Math.round(parseFloat(node.style.left) || 0),
        top: Math.round(parseFloat(node.style.top) || 0),
      })
    );
  };
  node.addEventListener("pointerup", finish);
  node.addEventListener("pointercancel", finish);
  window.addEventListener("resize", clampLyricsPosition);
}

/* ---------- 设置 ---------- */

async function saveSettings(event) {
  event.preventDefault();
  try {
    const payload = await api("api/settings", {
      method: "PUT",
      body: JSON.stringify({
        save_dir: $("#saveDir").value.trim(),
        concurrency: Number($("#concurrency").value),
        mirror_enabled: $("#mirrorToggle").checked,
        quality_pref: $("#defaultQuality").value,
      }),
    });
    state.settings = { ...(state.settings || {}), ...payload };
    $("#qualitySelect").value = $("#defaultQuality").value;
    state.quality = $("#defaultQuality").value;
    localStorage.setItem("musicdock.quality", state.quality);
    toast("设置已保存", payload.restart_required ? "并发数会在重启服务后生效。" : "已立即生效。", "success");
    refreshLibraryStats();
  } catch (error) {
    toast("保存失败", error.message, "error");
  }
}

/* ---------- 歌单 ---------- */

function openPlaylistModal() {
  const form = el(
    "form",
    { class: "playlist-form" },
    el("input", {
      type: "url",
      id: "playlistUrl",
      placeholder: "粘贴网易云 / 酷我 / QQ 音乐歌单链接",
      autocomplete: "off",
      spellcheck: "false",
    }),
    el("button", { class: "btn btn-primary", type: "submit" }, "解析")
  );
  const status = el("p", { class: "fine", text: "支持 music.163.com、kuwo.cn、y.qq.com 的公开歌单。" });
  const result = el("div");
  let requestId = 0;

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const url = $("#playlistUrl").value.trim();
    if (!url) return;
    $("#modalFoot").replaceChildren();
    const current = ++requestId;
    status.textContent = "正在解析歌单…";
    result.replaceChildren();
    try {
      const payload = await api("api/playlist", {
        method: "POST",
        body: JSON.stringify({ url }),
      });
      if (current !== requestId || !form.isConnected || $("#modalLayer").hidden) return;
      status.textContent = `${payload.title} · ${payload.count} 首`;
      renderPlaylistResult(result, payload, status);
    } catch (error) {
      if (current !== requestId) return;
      status.textContent = `解析失败：${error.message}`;
    }
  });

  openModal({ title: "导入歌单", body: el("div", {}, form, status, result) });
  setTimeout(() => $("#playlistUrl")?.focus(), 50);
}

function renderPlaylistResult(container, payload, status) {
  if (!payload.tracks.length) {
    container.append(el("p", { class: "fine", text: "这个歌单没有可下载的曲目。" }));
    return;
  }
  const selected = new Set(payload.tracks.map((track) => track.uid));
  const head = el(
    "div",
    { class: "playlist-result-head" },
    el("span", { text: `${payload.count} 首` }),
    el(
      "label",
      { class: "check", style: "gap:8px;color:var(--muted)" },
      el("input", {
        type: "checkbox",
        checked: true,
        "aria-label": "全选歌单曲目",
        onchange: (event) => {
          selected.clear();
          if (event.target.checked) payload.tracks.forEach((track) => selected.add(track.uid));
          $$(".pl-check", container).forEach((input) => {
            input.checked = event.target.checked;
          });
          $("#modalDownload").textContent = `下载 ${selected.size} 首`;
        },
      }),
      "全选"
    )
  );
  const list = el("div", { class: "playlist-list" });
  for (const track of payload.tracks) {
    const checkbox = el("input", {
      type: "checkbox",
      class: "pl-check",
      checked: true,
      "aria-label": `选择 ${track.title}`,
      onchange: (event) => {
        if (event.target.checked) selected.add(track.uid);
        else selected.delete(track.uid);
        $("#modalDownload").textContent = `下载 ${selected.size} 首`;
      },
    });
    list.append(
      el(
        "div",
        { class: "playlist-item" },
        el("label", { class: "check" }, checkbox),
        el("span", { class: "pl-title", text: track.title, title: track.title }),
        el("span", { class: "pl-artist", text: track.artist_text })
      )
    );
  }

  container.replaceChildren(head, list);
  const foot = $("#modalFoot");
  foot.replaceChildren(
    el("button", { class: "btn btn-ghost", type: "button", onclick: () => {
      const tracks = payload.tracks.filter(track => selected.has(track.uid));
      if (!tracks.length) { status.textContent = "至少选一首。"; return; }
      closeModal();
      startList(tracks.map(track => ({...track, kind: "preview"})));
    } }, icon("play"), "播放所选"),
    el(
      "button",
      { class: "btn btn-primary", id: "modalDownload", type: "button" },
      `下载 ${selected.size} 首`,
      el("span", { style: "display:none" })
    )
  );
  $("#modalDownload").addEventListener("click", async () => {
    const tracks = payload.tracks.filter((track) => selected.has(track.uid));
    if (!tracks.length) {
      status.textContent = "至少选一首。";
      return;
    }
    await enqueueTracks(tracks);
    closeModal();
  });
}

/* ---------- 通用弹窗 ---------- */

function openModal({ title, body, footer = null, onClose = null }) {
  $("#modalTitle").textContent = title;
  $("#modalBody").replaceChildren(body);
  const foot = $("#modalFoot");
  foot.replaceChildren();
  if (footer) foot.append(...(Array.isArray(footer) ? footer : [footer]));
  $("#modalLayer").hidden = false;
  document.body.classList.add("modal-open");
  $("#modalLayer").dataset.onClose = "";
  state.modalOnClose = onClose;
}

function closeModal() {
  $("#modalLayer").hidden = true;
  document.body.classList.remove("modal-open");
  const callback = state.modalOnClose;
  state.modalOnClose = null;
  $("#modalBody").replaceChildren();
  $("#modalFoot").replaceChildren();
  if (typeof callback === "function") callback();
}

function confirmDialog(title, message, confirmLabel = "确认删除") {
  return new Promise((resolve) => {
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      closeModal();
      resolve(value);
    };
    openModal({
      title,
      body: el("p", { style: "margin:0;color:var(--text-2);font-size:13px;line-height:1.8", text: message }),
      footer: [
        el("button", { class: "btn btn-ghost", type: "button", onclick: () => finish(false) }, "取消"),
        el("button", { class: "btn btn-danger", type: "button", onclick: () => finish(true) }, confirmLabel),
      ],
      onClose: () => finish(false),
    });
  });
}

/* ---------- 视图切换 ---------- */

function switchView(view) {
  if (!["now", "search", "library", "settings"].includes(view)) view = "search";
  if (view === "now" && !state.playing) startList([sampleTrack], 0, false);
  document.body.dataset.view = view;
  const previous = state.view;
  state.view = view;
  // 不让隐藏页面的数百行 DOM、缩略图和事件监听器长期驻留。
  if (previous === "library" && view !== previous) {
    libraryRequest++;
    libraryWindow.clear();
    state.library = [];
    indexedSongs = null;
    searchTexts = [];
  }
  $$(".view").forEach((section) => {
    section.hidden = section.id !== `view-${view}`;
    if (section.hidden) section.classList.remove("view-enter");
  });
  if (view !== previous && (view === "search" || previous === "search")) renderResults();
  const activeView = $(`#view-${view}`);
  if (activeView && view !== previous) activeView.classList.add("view-enter");
  $$("button[data-view]").forEach((tab) => {
    tab.classList.toggle("is-active", tab.dataset.view === view);
  });
  if (location.hash !== `#${view}`) {
    const url = new URL(location.href);
    url.hash = view;
    history.replaceState(null, "", url);
  }
  if (view === "library") loadLibrary();
  if (view === "settings") loadSettings();
  window.scrollTo(0, 0);
}

function routeFromHash() {
  const view = location.hash.replace("#", "");
  switchView(["now", "search", "library", "settings"].includes(view) ? view : location.search ? "search" : "now");
}

init();
