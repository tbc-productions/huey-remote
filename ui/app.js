import { loadStrings, t, translatePage, percent } from "./i18n.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const INPUTS = ["input1", "input2", "input3", "input4"];
const $ = (sel) => document.querySelector(sel);
const $$ = (sel) => document.querySelectorAll(sel);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const icon = (id) => `<svg class="i"><use href="#ic-${id}" /></svg>`;

let settings = null;
let status = null;
let online = null;
let scanning = false;
let pairing = false;
let pollTimer = null;
let misses = 0;
let tvState = null; // "on" | "standby" | "unreachable" | null (checking)
let tvScanning = false;
let tvFound = null; // last search result
let tvConnecting = null; // the FoundTv being connected

// ------------------------------------------------------------------ helpers

function inputLabel(id) {
  return t("inputs.hdmi", { n: id.replace("input", "") });
}
function inputName(id) {
  const fromStatus = status?.inputs?.find((i) => i.id === id)?.name;
  const name = fromStatus || settings?.inputNames?.[id] || "";
  // The box names unnamed inputs "HDMI 1" etc. in English; treat that as no name.
  const generic = [inputLabel(id), `HDMI ${id.replace("input", "")}`].map((x) => x.toLowerCase());
  return name && !generic.includes(name.toLowerCase()) ? name : "";
}
function fullLabel(id) {
  const n = inputName(id);
  return n ? `${inputLabel(id)} · ${n}` : inputLabel(id);
}

let toastTimer;
function toast(msg, isError = false) {
  const el = $("#toast");
  el.textContent = typeof msg === "string" ? msg : msg?.message || String(msg);
  el.classList.toggle("error", isError);
  el.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.remove("show"), isError ? 5000 : 2500);
}

async function act(promise) {
  try {
    await promise;
  } catch (e) {
    toast(e, true);
  } finally {
    refreshStatus();
  }
}

// ------------------------------------------------------------------ routing

function render() {
  if (!settings) return;
  document.documentElement.classList.toggle("fx", !!settings.effects);
  const paired = settings.paired;
  // Right after pairing: ask which input this PC is on before anything else.
  const picking = paired && !settings.pcInputChosen;
  $("#setup").hidden = paired && !picking;
  $("#home").hidden = !paired || picking;
  $("#pick-pc-panel").hidden = !picking;
  if (picking) {
    stopPoll();
    $("#discover-panel").hidden = true;
    renderPick();
    return;
  }
  if (!pairing) $("#discover-panel").hidden = false;
  if (paired) {
    renderHome();
    schedulePoll(true);
  } else {
    stopPoll();
    if (!pairing && !scanning && !$("#found").children.length) scan();
  }
}

function selectTab(tab, focus = false) {
  $$('[role="tab"]').forEach((t) => {
    const on = t === tab;
    t.setAttribute("aria-selected", String(on));
    t.tabIndex = on ? 0 : -1;
    $("#" + t.dataset.panel).hidden = !on;
  });
  if (focus) tab.focus();
  if (tab.id === "tab-tv") onTvTabShown();
}

// ------------------------------------------------------------------ setup

async function scan() {
  scanning = true;
  $("#rescan").disabled = true;
  const state = $("#scan-state");
  state.innerHTML = `<span class="ring"></span><span>${esc(t("setup.searching"))}</span>`;
  state.hidden = false;
  $("#found").innerHTML = "";
  try {
    renderFound(await invoke("discover"));
  } catch (e) {
    state.innerHTML = `<span>${esc(t("setup.searchUnavailable", { error: e }))}</span>`;
  } finally {
    scanning = false;
    $("#rescan").disabled = false;
  }
}

function renderFound(boxes) {
  const state = $("#scan-state");
  const list = $("#found");
  if (!boxes.length) {
    state.innerHTML = `<span>${esc(t("setup.noneFound"))}</span>`;
    return;
  }
  state.hidden = true;
  list.innerHTML = boxes
    .map(
      (b, i) => `
      <li>
        ${icon("box")}
        <span class="meta">
          <strong>${esc(b.name)}</strong>
          <span>${esc(b.host)}${b.deviceType ? " · " + esc(modelName(b.deviceType)) : ""}</span>
        </span>
        <button class="btn accent small" data-i="${i}" type="button">${esc(t("setup.pair"))}</button>
      </li>`
    )
    .join("");
  list.querySelectorAll("button").forEach((btn) => {
    btn.addEventListener("click", () => {
      const b = boxes[Number(btn.dataset.i)];
      startPair(b.host, b.name);
    });
  });
}

function modelName(type) {
  if (/HSB2|8K/i.test(type)) return t("setup.model8k");
  if (/HSB1/i.test(type)) return t("setup.model");
  return type;
}

async function onManualSubmit(e) {
  e.preventDefault();
  const host = $("#manual-ip").value.trim();
  if (!host) {
    $("#manual-ip").focus();
    return;
  }
  const btn = e.submitter || $("#manual button");
  btn.disabled = true;
  btn.textContent = t("setup.connecting");
  try {
    const device = await invoke("probe", { host });
    startPair(device.host, device.name);
  } catch (err) {
    toast(t("setup.notFoundAt", { host, error: err }), true);
  } finally {
    btn.disabled = false;
    btn.textContent = t("setup.connect");
  }
}

async function startPair(host, name) {
  pairing = true;
  const panel = $("#pair-panel");
  panel.classList.remove("success");
  $("#discover-panel").hidden = true;
  panel.hidden = false;
  $("#pair-title").textContent = t("pair.title");
  $("#pair-text").textContent = t("pair.text", { name: name || t("pair.yourBox") });
  $("#pair-cancel").hidden = false;

  const bar = $("#pair-progress");
  bar.style.transition = "none";
  bar.style.transform = "scaleX(1)";
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      bar.style.transition = "transform 45s linear";
      bar.style.transform = "scaleX(0)";
    })
  );

  try {
    const result = await invoke("pair", { host });
    panel.classList.add("success");
    $("#pair-title").textContent = t("pair.done");
    $("#pair-text").textContent = t("pair.doneText", { name: result.deviceName || name });
    $("#pair-cancel").hidden = true;
    bar.style.transition = "none";
    bar.style.transform = "scaleX(1)";
    await new Promise((r) => setTimeout(r, 1300));
    settings = result;
  } catch (e) {
    if (!/cancel/i.test(String(e))) toast(e, true);
  } finally {
    pairing = false;
    panel.hidden = true;
    $("#discover-panel").hidden = false;
    render();
  }
}

// ------------------------------------------------------------------ pick the PC input

async function renderPick() {
  const draw = () => {
    $("#pick-inputs").innerHTML = INPUTS.map((id) => {
      const info = status?.inputs?.find((i) => i.id === id);
      const connected = info && info.status && info.status !== "unplugged";
      const onScreen = status && status.hdmiActive && status.mode !== "powersave" && status.hdmiSource === id;
      return `
        <button class="input" data-input="${id}" type="button">
          <span class="top">${icon("hdmi")}${inputLabel(id)}${onScreen ? `<span class="chip">${esc(t("pickPc.onScreen"))}</span>` : ""}</span>
          <span class="name">${esc(inputName(id) || t("inputs.unnamed"))}</span>
          <span class="state ${connected ? "on" : ""}">${info ? esc(connected ? t("inputs.connected") : t("inputs.notConnected")) : "&nbsp;"}</span>
        </button>`;
    }).join("");
  };
  draw();
  try {
    status = await invoke("status");
    online = true;
  } catch {}
  draw();
}

async function choosePcInput(id) {
  try {
    settings = await invoke("update_settings", { patch: { pcInput: id, pcInputChosen: true } });
  } catch (e) {
    toast(e, true);
  }
  render();
}

// ------------------------------------------------------------------ home

function renderHome() {
  const name = settings.deviceName || t("box.defaultName");
  $("#device-name").textContent = name;
  $("#box-name").textContent = name;
  $("#box-host").textContent = settings.host || "–";

  // status line
  const sub = $("#device-sub");
  sub.classList.remove("online", "standby", "offline");
  let text;
  if (online === false) {
    sub.classList.add("offline");
    text = t("status.unreachable");
  } else if (!status) {
    text = t("status.connecting");
  } else if (!status.hdmiActive || status.mode === "powersave") {
    sub.classList.add("standby");
    text = t("status.standby");
  } else if (status.hdmiSource === settings.pcInput && !status.hasVideo) {
    sub.classList.add("standby");
    text = t("status.noPicture");
  } else {
    sub.classList.add("online");
    const input = fullLabel(status.hdmiSource);
    text = status.syncActive ? t("status.syncing", { mode: t(`mode.${status.mode}`), input }) : t("status.on", { input });
  }
  $("#device-status").textContent = text;

  // hero
  const pc = settings.pcInput;
  const showingPc = status && status.hdmiActive && status.hdmiSource === pc && status.hasVideo !== false;
  $("#hero").classList.toggle("active", !!showingPc);
  $("#hero-sub").textContent = fullLabel(pc);

  // input tiles
  $("#inputs").innerHTML = INPUTS.map((id) => {
    const info = status?.inputs?.find((i) => i.id === id);
    const connected = info && info.status && info.status !== "unplugged";
    const active = status && status.hdmiActive && status.hdmiSource === id;
    return `
      <button class="input ${active ? "active" : ""}" data-input="${id}" type="button" title="${esc(t("inputs.switchTo", { input: fullLabel(id) }))}">
        <span class="top">${icon("hdmi")}${inputLabel(id)}${id === pc ? `<span class="chip">${esc(t("inputs.pcChip"))}</span>` : ""}</span>
        <span class="name">${esc(inputName(id) || t("inputs.unnamed"))}</span>
        <span class="state ${connected ? "on" : ""}">${info ? esc(connected ? t("inputs.connected") : t("inputs.notConnected")) : "&nbsp;"}</span>
      </button>`;
  }).join("");

  // settings
  const sel = $("#pc-input");
  sel.innerHTML = INPUTS.map((id) => `<option value="${id}" ${id === pc ? "selected" : ""}>${esc(fullLabel(id))}</option>`).join("");
  $$("[data-setting]").forEach((el) => (el.checked = !!settings[el.dataset.setting]));
  $$("[data-windows-only]").forEach((el) => (el.hidden = !settings.canFixVideo));
  $("#autostart-hint").textContent = t(settings.platform === "macos" ? "settings.launchHintMenuBar" : "settings.launchHintTray");
  $("#auto-update-hint").textContent = t(
    !settings.canSelfUpdate ? "settings.autoUpdateHintDev" : settings.installsQuietly ? "settings.autoUpdateHint" : "settings.autoUpdateHintNotify",
  );
  $("#version").textContent = t("settings.version", { version: settings.version });

  // power: the TV when one is connected, otherwise only the box
  const hasTv = !!settings.tv;
  $$(".power-on-label").forEach((el) => (el.textContent = hasTv ? t("power.tvOn") : t("power.boxOn")));
  $$(".power-off-label").forEach((el) => (el.textContent = hasTv ? t("power.tvOff") : t("power.boxOff")));
  renderTv();

  // light sync
  const mode = status?.hdmiActive && status?.mode !== "powersave" ? status.mode : null;
  $$("#modes button").forEach((b) => b.setAttribute("aria-checked", String(b.dataset.mode === mode)));
  const br = $("#brightness");
  if (status && document.activeElement !== br) {
    br.value = status.brightness;
    paintSlider();
  }
}

function paintSlider() {
  const br = $("#brightness");
  br.style.setProperty("--fill", `${(br.value / 200) * 100}%`);
  $("#brightness-val").textContent = percent(br.value / 200);
}

async function refreshStatus() {
  if (!settings?.paired) return;
  try {
    status = await invoke("status");
    online = true;
    misses = 0;
  } catch {
    // One slow reply is normal for the Sync Box; only report it offline after two.
    if (++misses >= 2 || !status) online = false;
  }
  if (settings?.paired) renderHome();
}

function schedulePoll(immediate = false) {
  stopPoll();
  if (!settings?.paired || document.hidden) return;
  if (immediate) refreshStatus();
  pollTimer = setInterval(refreshStatus, 5000);
}
function stopPoll() {
  clearInterval(pollTimer);
  pollTimer = null;
}

async function updateSetting(patch) {
  try {
    settings = await invoke("update_settings", { patch });
  } catch (e) {
    toast(e, true);
  }
  renderHome();
}

// ------------------------------------------------------------------ tv

function brandName(b) {
  return { sony: "Sony", lg: "LG", samsung: "Samsung", roku: "Roku" }[b] || b;
}

function renderTv() {
  const tv = settings?.tv;
  $("#tv-connected").hidden = !tv;
  $("#tv-setup").hidden = !!tv;
  if (!tv) return;
  $("#tv-name").textContent = tv.name;
  $("#tv-meta").textContent = [brandName(tv.brand), tv.model, tv.host].filter(Boolean).join(" · ");
  $("#tv-untested-chip").hidden = tv.tested;
  const el = $("#tv-state");
  el.className = "tv-state" + (tvState ? " " + tvState : "");
  el.textContent =
    tvState === "on" ? t("tv.stateOn") : tvState === "standby" ? t("tv.stateStandby") : tvState === "unreachable" ? t("tv.stateUnreachable") : t("tv.checking");
}

function onTvTabShown() {
  if (settings?.tv) refreshTvState();
  else if (!tvScanning && !tvConnecting && tvFound === null) scanTvs();
}

async function refreshTvState() {
  if (!settings?.tv) return;
  try {
    tvState = await invoke("tv_status");
  } catch {
    tvState = "unreachable";
  }
  renderTv();
}

async function scanTvs() {
  tvScanning = true;
  $("#tv-rescan").disabled = true;
  const state = $("#tv-scan-state");
  state.innerHTML = `<span class="ring"></span><span>${esc(t("tv.searching"))}</span>`;
  state.hidden = false;
  $("#tv-found").innerHTML = "";
  try {
    tvFound = await invoke("discover_tvs");
  } catch (e) {
    tvFound = [];
    toast(e, true);
  } finally {
    tvScanning = false;
    $("#tv-rescan").disabled = false;
  }
  renderTvFound();
}

function renderTvFound() {
  const state = $("#tv-scan-state");
  const list = $("#tv-found");
  if (!tvFound?.length) {
    state.innerHTML = `<span>${esc(t("tv.noneFound"))}</span>`;
    list.innerHTML = "";
    return;
  }
  state.hidden = true;
  list.innerHTML = tvFound
    .map(
      (f, i) => `
      <li>
        ${icon("tv")}
        <span class="meta">
          <strong>${esc(f.name)}</strong>
          <span>${esc([brandName(f.brand), f.model, f.host].filter(Boolean).join(" · "))}</span>
        </span>
        ${f.tested ? "" : `<span class="chip muted" title="${esc(t("tv.untestedHint"))}">${esc(t("tv.untested"))}</span>`}
        <button class="btn accent small" data-i="${i}" type="button">${esc(t("tv.connect"))}</button>
      </li>`
    )
    .join("");
  list.querySelectorAll("button").forEach((btn) => btn.addEventListener("click", () => startTvConnect(tvFound[Number(btn.dataset.i)])));
}

function startTvConnect(found) {
  tvConnecting = found;
  $("#tv-discover").hidden = true;
  $("#tv-connect").hidden = false;
  $("#tv-wait").hidden = true;
  if (found.brand === "sony") {
    $("#tv-connect-title").textContent = t("tv.sonyTitle");
    $("#tv-connect-text").textContent = t("tv.sonyText");
    $("#tv-key-form").hidden = false;
    $("#tv-key").value = "";
    $("#tv-key").focus();
  } else {
    $("#tv-key-form").hidden = true;
    $("#tv-connect-title").textContent = found.brand === "roku" ? found.name : t("tv.promptTitle");
    $("#tv-connect-text").textContent = found.brand === "roku" ? t("tv.rokuText") : t("tv.promptText", { name: found.name });
    finishTvConnect(null);
  }
}

async function finishTvConnect(key) {
  const found = tvConnecting;
  if (!found) return;
  $("#tv-wait").hidden = false;
  $("#tv-key-form").querySelectorAll("input, button").forEach((el) => (el.disabled = true));
  try {
    const result = await invoke("connect_tv", { found, key });
    if (tvConnecting !== found) return; // cancelled meanwhile
    settings = result;
    tvState = null;
    toast(t("tv.connected", { name: found.name }));
    endTvConnect();
    renderHome();
    refreshTvState();
  } catch (e) {
    if (tvConnecting === found) toast(e, true);
  } finally {
    $("#tv-wait").hidden = true;
    $("#tv-key-form").querySelectorAll("input, button").forEach((el) => (el.disabled = false));
  }
}

function endTvConnect() {
  tvConnecting = null;
  $("#tv-connect").hidden = true;
  $("#tv-discover").hidden = false;
}

// ------------------------------------------------------------------ wiring

function wire() {
  $("#rescan").addEventListener("click", scan);
  $("#pick-inputs").addEventListener("click", (e) => {
    const tile = e.target.closest("[data-input]");
    if (tile) choosePcInput(tile.dataset.input);
  });
  $("#manual").addEventListener("submit", onManualSubmit);
  $("#pair-cancel").addEventListener("click", () => invoke("cancel_pair"));

  // tabs: click, arrow keys, Ctrl+Tab
  const tabs = [...$$('[role="tab"]')];
  tabs.forEach((t) => t.addEventListener("click", () => selectTab(t)));
  $(".tabs").addEventListener("keydown", (e) => {
    const i = tabs.indexOf(document.activeElement);
    if (i < 0) return;
    if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      e.preventDefault();
      selectTab(tabs[(i + (e.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length], true);
    }
  });
  document.addEventListener("keydown", (e) => {
    if (e.ctrlKey && e.key === "Tab" && settings?.paired) {
      e.preventDefault();
      const i = tabs.findIndex((t) => t.getAttribute("aria-selected") === "true");
      selectTab(tabs[(i + (e.shiftKey ? tabs.length - 1 : 1)) % tabs.length], true);
    }
  });

  $("#hero").addEventListener("click", async () => {
    const hero = $("#hero");
    hero.classList.add("busy");
    if (status) status = { ...status, hdmiSource: settings.pcInput, hdmiActive: true };
    renderHome();
    await act(invoke("switch_to_pc"));
    hero.classList.remove("busy");
  });

  $("#inputs").addEventListener("click", (e) => {
    const tile = e.target.closest("[data-input]");
    if (!tile) return;
    const input = tile.dataset.input;
    if (status) status = { ...status, hdmiSource: input, hdmiActive: true };
    renderHome();
    act(invoke("switch_input", { input }));
  });

  const power = (on) => {
    const hasTv = !!settings?.tv;
    toast(on ? (hasTv ? t("power.tvTurningOn") : t("power.boxTurningOn")) : hasTv ? t("power.tvTurningOff") : t("power.boxTurningOff"));
    act(invoke("set_power", { on }).finally(() => setTimeout(refreshTvState, 4000)));
  };
  $("#power-on").addEventListener("click", () => power(true));
  $("#power-off").addEventListener("click", () => power(false));
  $("#tv-power-on").addEventListener("click", () => power(true));
  $("#tv-power-off").addEventListener("click", () => power(false));

  $("#tv-rescan").addEventListener("click", scanTvs);
  $("#tv-connect-cancel").addEventListener("click", endTvConnect);
  $("#tv-key-form").addEventListener("submit", (e) => {
    e.preventDefault();
    const key = $("#tv-key").value.trim();
    if (!key) return $("#tv-key").focus();
    finishTvConnect(key);
  });
  $("#tv-forget").addEventListener("click", async () => {
    settings = await invoke("forget_tv");
    tvState = null;
    tvFound = null;
    renderHome();
    scanTvs();
  });

  $("#modes").addEventListener("click", (e) => {
    const b = e.target.closest("[data-mode]");
    if (!b) return;
    $$("#modes button").forEach((x) => x.setAttribute("aria-checked", String(x === b)));
    act(invoke("set_mode", { mode: b.dataset.mode }));
  });

  const br = $("#brightness");
  br.addEventListener("input", paintSlider);
  br.addEventListener("change", () => {
    act(invoke("set_brightness", { value: Number(br.value) }));
    br.blur();
  });

  $("#pc-input").addEventListener("change", (e) => updateSetting({ pcInput: e.target.value }));
  $$("[data-setting]").forEach((el) => {
    el.addEventListener("change", () => updateSetting({ [el.dataset.setting]: el.checked }));
  });

  $("#open-log").addEventListener("click", () => invoke("open_log").catch((e) => toast(e, true)));

  $("#check-updates").addEventListener("click", async (e) => {
    const btn = e.currentTarget;
    if (btn.disabled) return;
    btn.disabled = true;
    toast(t("update.checking"));
    try {
      const r = await invoke("check_for_updates");
      if (r.result === "upToDate") toast(t("update.upToDate"));
      else if (r.result === "installing") toast(t("update.installing", { version: r.version }));
      else toast(t("update.availableDev", { version: r.version }));
    } catch (err) {
      toast(err, true);
    } finally {
      btn.disabled = false;
    }
  });

  let forgetArmed = null;
  $("#forget").addEventListener("click", async (e) => {
    const btn = e.currentTarget;
    if (!forgetArmed) {
      btn.textContent = t("settings.confirmForget");
      btn.classList.add("danger");
      forgetArmed = setTimeout(() => {
        btn.textContent = t("settings.forget");
        btn.classList.remove("danger");
        forgetArmed = null;
      }, 4000);
      return;
    }
    clearTimeout(forgetArmed);
    forgetArmed = null;
    btn.textContent = t("settings.forget");
    btn.classList.remove("danger");
    settings = await invoke("forget");
    status = null;
    online = null;
    $("#found").innerHTML = "";
    selectTab($("#tab-controls"));
    render();
  });

  document.addEventListener("visibilitychange", () => (document.hidden ? stopPoll() : schedulePoll(true)));
  window.addEventListener("focus", () => schedulePoll(true));
  document.addEventListener("contextmenu", (e) => {
    if (!e.target.closest("input[type=text]")) e.preventDefault();
  });
}

async function main() {
  await loadStrings(invoke);
  document.title = t("app.name");
  translatePage();
  wire();
  listen("settings-changed", (e) => {
    settings = e.payload;
    if (!pairing) render();
  });
  listen("box-changed", () => refreshStatus());
  listen("action-error", (e) => toast(e.payload, true));
  listen("update-installing", (e) => toast(t("update.installing", { version: e.payload })));
  // Only automatic checks that found an update they won't install send this.
  listen("update-available", (e) => {
    if (settings?.canSelfUpdate) toast(t("update.available", { version: e.payload }));
  });
  settings = await invoke("get_settings");
  render();
}

main();
