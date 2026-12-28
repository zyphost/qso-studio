// QSO Studio's pages: in the app's own window, and on a phone, tablet or browser from the app's
// web server. Plain JavaScript, no build step.
//
// Data: /api/state every second (what the Dashboard shows); everything else when its page is open
// and `versions` says it changed. Controls: POST /api/action (JSON).
"use strict";
(() => {

// The computer (the app's window, or a browser with a mouse and room): a compact desktop
// layout. Phones and tablets keep the touch layout.
{
  const wide = matchMedia("(min-width: 900px)"), mouse = matchMedia("(pointer: fine)");
  const set = () => document.documentElement.classList.toggle("desk", (!!window.QSO_APP || mouse.matches) && wide.matches);
  set();
  wide.addEventListener("change", set);
  mouse.addEventListener("change", set);
}
const desk = () => document.documentElement.classList.contains("desk");

// ---------------------------------------------------------------- helpers

const $ = (id) => document.getElementById(id);
const loopbackPage = ["127.0.0.1", "localhost", "[::1]", "::1"].includes(location.hostname);
function h(tag, props, ...kids) {
  const e = document.createElement(tag);
  if (props) for (const [k, v] of Object.entries(props)) {
    if (v == null || v === false) continue;
    if (k === "class") e.className = v;
    else if (k === "text") e.textContent = v;
    else if (k === "html") e.innerHTML = v;
    else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (k === "style") e.style.cssText = v;
    else e.setAttribute(k, v === true ? "" : v);
  }
  for (const k of kids.flat()) if (k != null && k !== false) e.append(k.nodeType ? k : String(k));
  return e;
}
const signed = (n) => (n == null ? "" : (n >= 0 ? "+" : "") + n);
const dB = (n) => (n == null ? "" : signed(n) + " dB");
const join = (...a) => a.filter((x) => x != null && x !== "").join(" · ");
const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
// Storage can throw (blocked in some private/locked-down browsers) and a value can be corrupt.
const pref = (k, d) => { try { const v = localStorage.getItem("qs." + k); return v == null ? d : JSON.parse(v); } catch { return d; } };
const setPref = (k, v) => { try { localStorage.setItem("qs." + k, JSON.stringify(v)); } catch { /* not saved */ } };
const css = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
// Only controls with a stable identity can recover focus after their container is replaced.
function swap(el, kids) {
  const active = document.activeElement;
  const key = el.contains(active) ? active.dataset.focusKey : null;
  el.replaceChildren(...kids);
  if (key == null) return;
  const matches = [...el.querySelectorAll("[data-focus-key]")].filter((control) => control.dataset.focusKey === key);
  if (matches.length !== 1) return;
  const control = matches[0];
  // At a stepper limit, move to the other button in the same stepper.
  const target = !control.matches(":disabled") ? control : control.parentElement.matches(".stepper")
    ? control.parentElement.querySelector(":scope > button:enabled") : null;
  target?.focus({ preventScroll: true });
}

/** Replace a container's children only when what it shows changed (no flicker, keeps scroll). */
function fill(el, sig, build) {
  if (el._sig === sig) return false;
  el._sig = sig;
  // swap() puts the keyboard back on a rebuilt control that carries a data-focus-key.
  swap(el, [].concat(build()).filter(Boolean));
  return true;
}

/** The "Loading…" / "Couldn't load … Retrying…" line of a list that has nothing to show yet. */
const waiting = (el) => !el._sig || String(el._sig).startsWith("wait|");
const waitMsg = (el, failed, thing) => fill(el, "wait|" + failed, () =>
  h("div", { class: "empty", role: "status", text: failed ? `Couldn't load ${thing}. Retrying…` : "Loading…" }));

const svg = (body, extra = "") =>
  `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" ${extra}>${body}</svg>`;
const ICON = {
  dash: svg('<rect x="3" y="3" width="7.5" height="7.5" rx="1.6"/><rect x="13.5" y="3" width="7.5" height="7.5" rx="1.6"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="1.6"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="1.6"/>'),
  band: svg('<path d="M3 12h2l2-6 3 12 3-9 2 5 2-2h4"/>'),
  roster: svg('<circle cx="9" cy="8" r="3.2"/><path d="M3 20c0-3.3 2.7-6 6-6s6 2.7 6 6"/><circle cx="17" cy="9" r="2.6"/><path d="M16 14.2c2.9.2 5 2.6 5 5.8"/>'),
  goals: svg('<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="5"/><circle cx="12" cy="12" r="1"/>'),
  map: svg('<path d="M9 4 3 6.5v13.5l6-2.5 6 2.5 6-2.5V4l-6 2.5z"/><path d="M9 4v13.5M15 6.5V20"/>'),
  peaks: svg('<path d="m2 20 8-16 5 10 3-6 5 12H2Zm5-10 3 2 3-2m2 4 3 6"/>'),
  psk: svg('<circle cx="12" cy="12" r="1.6"/><path d="M12 13.6V21M8.5 8.5a5 5 0 0 0 0 7M15.5 8.5a5 5 0 0 1 0 7M5.6 5.6a9 9 0 0 0 0 12.8M18.4 5.6a9 9 0 0 1 0 12.8"/>'),
  prop: svg('<circle cx="12" cy="12" r="4"/><path d="M12 2v2.5M12 19.5V22M2 12h2.5M19.5 12H22M4.9 4.9l1.8 1.8M17.3 17.3l1.8 1.8M4.9 19.1l1.8-1.8M17.3 6.7l1.8-1.8"/>'),
  log: svg('<path d="M8 6h12M8 12h12M8 18h12"/><circle cx="4" cy="6" r="1"/><circle cx="4" cy="12" r="1"/><circle cx="4" cy="18" r="1"/>'),
  stats: svg('<path d="M5 20V10M12 20V4M19 20v-7"/>'),
  activity: svg('<path d="M4 6h16M4 10h10M4 14h16M4 18h8"/>'),
  settings: svg('<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>'),
  more: svg('<circle cx="5" cy="12" r="1.3"/><circle cx="12" cy="12" r="1.3"/><circle cx="19" cy="12" r="1.3"/>'),
  ear: svg('<path d="M6 8.5a6 6 0 0 1 12 0c0 3.5-3 4.5-3 7.5a3 3 0 0 1-6 0"/><path d="M9.5 9a2.5 2.5 0 0 1 5 0c0 1.5-1.5 2-1.5 3"/>'),
  chat: svg('<path d="M4 5h16a1.5 1.5 0 0 1 1.5 1.5v9A1.5 1.5 0 0 1 20 17h-8l-5 4v-4H4a1.5 1.5 0 0 1-1.5-1.5v-9A1.5 1.5 0 0 1 4 5z"/><path d="M7 9.5h10M7 13h6"/>'),
  picture: svg('<rect x="3" y="4.5" width="18" height="15" rx="2"/><circle cx="8.5" cy="9.5" r="1.6"/><path d="M3.5 17.5l5-5 4 4 2.5-2.5 5.5 5"/>'),
  antenna: svg('<path d="M5 12.5a7 7 0 0 1 14 0"/><path d="M8.5 12.5a3.5 3.5 0 0 1 7 0"/><circle cx="12" cy="13" r="1.2"/><path d="M12 14v6"/>'),
  tx: svg('<circle cx="8" cy="12" r="1.6"/><path d="M12 8.5a5 5 0 0 1 0 7M15.5 6a8.5 8.5 0 0 1 0 12M19 4a12 12 0 0 1 0 16"/>'),
  fork: svg('<path d="M9 3v8a3 3 0 0 0 6 0V3M12 14v7"/>'),
  warn: svg('<path d="M12 3 2 20h20z"/><path d="M12 10v4M12 17v.5"/>'),
  check: svg('<circle cx="12" cy="12" r="9"/><path d="m8 12 3 3 5-6"/>'),
  micOff: svg('<path d="M9 9v2a3 3 0 0 0 5.1 2.1M15 9.3V5a3 3 0 0 0-5.9-.7"/><path d="M19 11a7 7 0 0 1-1.3 4M5 11a7 7 0 0 0 11.3 5.5M12 18v3M3 3l18 18"/>'),
  cable: svg('<path d="M7 7l10 10M14 4l6 6-3 3-6-6zM10 20l-6-6 3-3 6 6z"/>'),
  house: '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M12 3 2 11.5h3V21h5.5v-6h3v6H19v-9.5h3z"/></svg>',
  sun: '<svg viewBox="0 0 24 24" fill="currentColor"><circle cx="12" cy="12" r="5"/><g stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 1.5v2.5M12 20v2.5M1.5 12H4M20 12h2.5M4.6 4.6l1.8 1.8M17.6 17.6l1.8 1.8M4.6 19.4l1.8-1.8M17.6 6.4l1.8-1.8"/></g></svg>',
  scope: svg('<circle cx="12" cy="12" r="7"/><path d="M12 2v4M12 18v4M2 12h4M18 12h4"/>'),
};

// ---------------------------------------------------------------- talking to the Mac

/** The page's own version (index.html); the server sends its current one with every answer. */
const VERSION = (document.querySelector('meta[name="qs-version"]') || {}).content || "";
/** GET some JSON. Gives up after `ms`: a Mac that's asleep or gone off the network otherwise
 *  leaves the request hanging for a minute or more, and the page with it. */
async function getJSON(path, ms = 6000) {
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), ms);
  try {
    const r = await fetch(path, { cache: "no-store", signal: ctl.signal });
    const v = r.headers.get("X-Page-Version");
    // QSO Studio was updated while this page was open: load the new page.
    if (v && VERSION && !VERSION.includes("{") && v !== VERSION) { location.reload(); throw new Error("reloading"); }
    if (!r.ok) throw new Error(String(r.status));
    return await r.json();
  } finally { clearTimeout(timer); }
}

let toastTimer = 0;
function toast(msg, ok = true) {
  const t = $("toast");
  delete t.dataset.lotw;
  // A refusal reads differently from a confirmation: red edge, announced at once.
  t.classList.toggle("bad", ok === false);
  t.setAttribute("role", ok === false ? "alert" : "status");
  t.textContent = msg; t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), ok === false ? 5000 : 3200);
}

/** Runs a control on the Mac. `confirm`: ask first (a sheet). */
async function act(action, value = null, confirm = null, report = toast) {
  if (confirm) {
    const ok = await ask(confirm);
    if (!ok) return false;
  }
  if (S?.scout?.locked && scoutBlockedActions.has(action)) {
    report("Finish Band Scout and verify the return dial to use this control.", false);
    return false;
  }
  if (rxLocked() && scoutBlockedActions.has(action) && !(action === "set" && value === "privacyMode=1")) {
    report(`Stop ${rxLockName()} to use this control.`, false);
    return false;
  }
  const ctl = new AbortController();
  // LoTW downloads may take the server's full 5 minutes (DOWNLOAD_LIMIT), then stage and save.
  const timer = setTimeout(() => ctl.abort(), ["awardDownload", "awardSync"].includes(action) ? 420000
    : action === "catalogImport" ? 35000 : action.startsWith("lotw") ? 30000 : 8000);
  try {
    const r = await fetch("/api/action", {
      method: "POST", cache: "no-store", signal: ctl.signal,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ action, value: value == null ? null : String(value) }),
    });
    const j = await r.json().catch(() => ({}));
    if (!j.ok) { report(j.message || "Didn't work", false); return false; }
    if (j.message) report(j.message, true);
  } catch (e) {
    report(e && e.name === "AbortError" ? "No answer from QSO Studio" : "Can't reach QSO Studio", false);
    return false;
  } finally { clearTimeout(timer); }
  refreshState();
  return true;
}

// ---------------------------------------------------------------- sheet

let sheetDone = null, sheetFocus = null, sheetUpdate = null;
function closeSheet(result) {
  $("sheet").hidden = true; $("sheetBack").hidden = true;
  $("sheet").replaceChildren();
  const f = sheetDone; sheetDone = null;
  sheetUpdate = null;
  const focus = sheetFocus; sheetFocus = null;
  if (focus && focus.isConnected) focus.focus({ preventScroll: true });
  if (f) f(result);
}
$("sheetBack").addEventListener("click", () => closeSheet(false));
document.addEventListener("keydown", (e) => {
  if (!sheetDone || S?.swrAlert) return;
  if (e.key === "Escape") { e.preventDefault(); closeSheet(false); }
  if (e.key !== "Tab") return;
  const focusable = [...$("sheet").querySelectorAll("button:not(:disabled), input:not(:disabled), summary")];
  const first = focusable[0], last = focusable.at(-1);
  if (e.shiftKey ? document.activeElement === first : document.activeElement === last) {
    e.preventDefault();
    (e.shiftKey ? last : first).focus();
  }
});
/** A bottom sheet: title, text, an optional message (mono), and buttons. Resolves with the value
 *  of the button pressed (false for Cancel). */
function sheet({ title, text, msg, content, actions = [], list = null }) {
  return new Promise((resolve) => {
    if (sheetDone) closeSheet(false);
    sheetDone = resolve;
    sheetFocus = document.activeElement;
    const s = $("sheet");
    const kids = [];
    if (title) kids.push(h("div", { id: "sheetTitle", class: "s-title", text: title }));
    if (text) kids.push(h("div", { class: "s-text", text }));
    if (msg) kids.push(h("div", { class: "s-msg", text: msg }));
    if (content) kids.push(content);
    if (list) kids.push(h("div", { class: "s-list" }, list.map((it) =>
      h("button", { onclick: () => closeSheet(it.value) }, h("span", { html: it.icon || "" }), it.label))));
    kids.push(h("div", { class: "s-actions" },
      actions.map((a) => h("button", { class: "btn " + (a.cls || ""), "data-choice": a.value, disabled: a.disabled, onclick: () => closeSheet(a.value ?? true) }, a.label)),
      h("button", { class: "btn", onclick: () => closeSheet(false) }, "Cancel")));
    s.replaceChildren(...kids);
    s.hidden = false; $("sheetBack").hidden = false;
    s.querySelector("button:not(:disabled)").focus({ preventScroll: true });
  });
}
const ask = (q) => sheet({ title: q.title || q, text: q.text, actions: [{ label: q.ok || "OK", cls: q.cls || "primary" }] });

/** Tap on a station anywhere: what it sent, and Call. */
async function stationSheet({ call, info, message, id, freq, goalReason, goalGrid, fresh, listInfo, allowCall = true }) {
  const can = S && S.canStart && !S.scout?.locked;
  const actions = [];
  if (allowCall && (id || call)) actions.push({ label: "Call " + call, cls: "primary", value: "call", disabled: !can });
  if (freq != null) actions.push({ label: `Set Rx to ${freq} Hz`, value: "rx", disabled: !S || !!S.scout?.locked });
  const band = S?.band, mode = S?.mode.name;
  const valid = () => !!S && $("offline").hidden && !S.swrAlert && S.band === band && S.mode.name === mode && (!fresh || fresh());
  const canDraft = !!call && S && !S.privacy;
  if (canDraft) actions.push({ label: "Watch call", value: "watchCall", disabled: !valid() });
  if (canDraft && goalGrid) actions.push({ label: "Create goal for this grid", value: "watchGrid", disabled: !valid() });
  if (call && potaOnline()) actions.push({ label: "Confirm park or summit", value: "potaPark", disabled: !valid() });
  const response = sheet({ title: call, text: join(info, listInfo, goalReason ? `Goal match — ${goalReason}` : ""), msg: message, actions });
  sheetUpdate = () => {
    const validRow = valid();
    for (const button of $("sheet").querySelectorAll("[data-choice]")) {
      button.disabled = !validRow || (button.dataset.choice === "call" && !S.canStart)
        || (button.dataset.choice === "potaPark" && !potaOnline());
      if (["call", "rx"].includes(button.dataset.choice) && S.scout?.locked) button.disabled = true;
    }
    let note = $("stationSheetStale");
    if (!validRow && !note) {
      note = h("div", { id: "stationSheetStale", class: "s-text", role: "status", text: "This selection is out of date. Close it and select the station again." });
      $("sheet").querySelector(".s-actions").before(note);
    }
    if (note) note.hidden = validRow;
  };
  const r = await response;
  if (!r || !valid()) return;
  if ((r === "call" || r === "rx") && S.scout?.locked) return;
  if (r === "call" && allowCall) act(id ? "call" : "callStation", id || call);
  if (r === "rx") act("rxFreq", freq);
  if (r === "potaPark" && potaOnline()) openPotaPartner(call);
  if (canDraft && !S.privacy && (r === "watchCall" || r === "watchGrid")) {
    const grid = r === "watchGrid";
    setPage("goals");
    openGoalEditor(null, { kind: grid ? "grid" : "call", target: grid ? goalGrid : call });
  }
}

// ---------------------------------------------------------------- pages and navigation

const PAGES = [
  { id: "dash", title: "Dashboard", icon: "dash", tab: "Dashboard" },
  { id: "band", title: "Band Activity", icon: "band", tab: "Band" },
  { id: "roster", title: "Call Roster", icon: "roster", tab: "Roster" },
  { id: "goals", title: "Goals", icon: "goals" },
  { id: "map", title: "Map", icon: "map" },
  { id: "pota", title: "POTA / SOTA", icon: "peaks" },
  { id: "prop", title: "Propagation", icon: "prop" },
  { id: "wspr", title: "WSPR", icon: "antenna" },
  { id: "sstv", title: "SSTV", icon: "picture" },
  { id: "js8", title: "JS8", icon: "chat" },
  { id: "psk", title: "PSK Reporter", icon: "psk" },
  { id: "log", title: "Log", icon: "log", tab: "Log" },
  { id: "stats", title: "Statistics", icon: "stats" },
  { id: "activity", title: "Activity", icon: "activity" },
  { id: "settings", title: "Settings", icon: "settings" },
];
const linked = (location.hash.match(/page=(\w+)/) || [])[1];      // a link straight to a page
let page = [linked, pref("page", "dash")].find((id) => PAGES.some((p) => p.id === id)) || "dash";

function buildNav() {
  $("sideNav").replaceChildren(...PAGES.map((p) =>
    h("button", { "data-p": p.id, onclick: () => setPage(p.id) }, h("span", { html: ICON[p.icon] }), p.title)));
  const tabs = PAGES.filter((p) => p.tab).map((p) =>
    h("button", { "data-p": p.id, onclick: () => setPage(p.id) }, h("span", { html: ICON[p.icon] }), p.tab));
  tabs.push(h("button", { "data-p": "more", onclick: moreSheet }, h("span", { html: ICON.more }), "More"));
  $("tabs").replaceChildren(...tabs);
}
async function moreSheet() {
  const r = await sheet({ title: "More", list: PAGES.filter((p) => !p.tab).map((p) => ({ label: p.title, value: p.id, icon: ICON[p.icon] })) });
  if (r) setPage(r);
}
function setPage(id) {
  if (page === "goals" && id !== page) goalsLoadSeq++;
  if (page === "roster" && id !== page) rosterPath = null;
  if (page === "settings" && id !== page) {
    awardWriteKey = "";
    awardMessage = "";
  }
  if (page !== id) invalidateAwardView();
  if (page === "prop" && id !== page) leavePropagation();
  if (page === "wspr" && id !== page) leaveWspr();
  if (page === "sstv" && id !== page) leaveSstv();
  if (page === "js8" && id !== page) leaveJs8();
  page = id; setPref("page", id);
  for (const p of PAGES) $("p-" + p.id).classList.toggle("on", p.id === id);
  const inMore = !PAGES.find((p) => p.id === id).tab;
  for (const b of document.querySelectorAll("#tabs button")) b.classList.toggle("on", b.dataset.p === id || (inMore && b.dataset.p === "more"));
  for (const b of document.querySelectorAll("#sideNav button")) b.classList.toggle("on", b.dataset.p === id);
  for (const b of document.querySelectorAll("#sideNav button, #tabs button")) {
    if (b.classList.contains("on") && (b.dataset.p === id)) b.setAttribute("aria-current", "page"); else b.removeAttribute("aria-current");
  }
  $("topPage").textContent = PAGES.find((p) => p.id === id).title;
  window.scrollTo(0, 0);
  onPageShown();
}

// ---------------------------------------------------------------- state

const fieldBatterySaver = () => S?.fieldBatterySaver === true;
let S = null;                 // the latest /api/state
let clockOffset = 0;          // the Mac's clock minus this device's, ms
let lastOK = 0, inflight = false, reqStart = 0, graceUntil = 0;
const seen = {};              // versions already fetched, per resource

async function refreshState() {
  if (inflight) return;
  inflight = true;
  const t0 = reqStart = Date.now();
  try {
    const s = await getJSON("/api/state", 4000);
    const t1 = Date.now();
    // The Mac's clock, for the period bar: a slow answer says little, and one answer's jitter
    // shouldn't make the bar jump, so it's smoothed (unless it moved a lot: a new clock).
    const off = s.now * 1000 - (t0 + t1) / 2;
    if (t1 - t0 < 400 || !lastOK) clockOffset = !lastOK || Math.abs(off - clockOffset) > 1000 ? off : clockOffset * 0.75 + off * 0.25;
    const privacyChanged = S && S.privacy !== s.privacy;
    const atlasAccessChanged = S && (privacyChanged || S.local !== s.local);
    const newGoalNotice = s.goal?.notice && s.goal.notice !== S?.goal?.notice;
    const saverChanged = fieldBatterySaver() !== (s.fieldBatterySaver === true);
    S = s; lastOK = t1;
    if (saverChanged) {
      document.body.classList.toggle("field-battery-saver", fieldBatterySaver());
      for (const k of ["map", "psk", "prop"]) delete seen[k];
      syncPeriodAnimation();
    }
    if (privacyChanged) {
      clearBandDecodes();
      clearPrivateGoalState();
      clearPrivateAwardState();
      clearPrivatePathState();
      clearExternalDecodes();
      clearWsprData();
      eventsSeq++; EVENTS = []; eventsLoaded = false; eventsError = false;
      renderEvents();
    }
    if (atlasAccessChanged) clearPrivateAtlasState();
    if (atlasAccessChanged && !privacyChanged) clearPrivateAwardState();
    if (newGoalNotice && !s.privacy && !s.swrAlert && !s.notice && $("toast").hidden) toast(s.goal.notice);
    setOffline(false);
    renderLotwNotice(s);
  } catch {
    checkOffline();
    return;
  } finally { inflight = false; }
  try { render(); } catch (e) { console.error("render", e); }
}
/** A request failed with no answer for a few seconds: say so, and dim what's shown (it's out of
 *  date). */
function checkOffline() { const n = Date.now(); if (n - lastOK > 4000 && n > graceUntil) setOffline(true); }
/** A request still waiting after 4 s counts as failed (its timeout is longer). */
function checkStalled() { if (inflight && Date.now() - reqStart > 4000) checkOffline(); }
/** Back from the background: dim what's shown until the Mac answers, but no "can't reach"
 *  banner (the content would jump) unless a request actually fails: Wi-Fi is still waking. */
function markStale() {
  if (Date.now() - lastOK <= 4000) return;
  document.body.classList.add("stale");
  graceUntil = Date.now() + 4000;        // the first requests after waking often fail at once, or were cut off asleep
}
function setOffline(off) {
  if (!off) document.body.classList.remove("stale");
  if ($("offline").hidden === !off) return;
  $("offline").hidden = !off;
  document.body.classList.toggle("stale", off);
  sheetUpdate?.();
  if (page === "goals") renderGoals();
  if (page === "settings") renderAwardSettings();
  if (page === "prop" && propView === "scout") renderScout();
  if (page === "prop" && propView === "station") renderPaths();
  if (page === "wspr") renderWspr();
  $("topScoutStop").disabled = off;
  $("topWsprStop").disabled = off || wsprPending || sstvPending || js8Pending;
  if (page === "sstv") renderSstv();
  if (page === "js8") renderJs8();
  renderPota();
}

// ---------------------------------------------------------------- high-SWR alert

/** Transmitting was stopped for a high SWR: a popup on every open page until someone presses OK
 *  (here or on another device). The computer QSO Studio runs on sounds its own alarm; a page on a
 *  phone or tablet beeps too. The window on that computer doesn't: its sound could be the radio. */
let swrShown = "", swrBeeped = "";
function renderSwrAlert() {
  const a = S.swrAlert, el = $("swrAlert");
  if (!a) { if (swrShown) { el.hidden = true; el.replaceChildren(); swrShown = ""; } return; }
  if (swrShown === a.id) return;
  swrShown = a.id;
  if (sheetDone) closeSheet(false);
  if (page === "goals") renderGoals();
  const mhz = a.dialHz ? ` (${(a.dialHz / 1e6).toFixed(3)} MHz)` : "";
  const at = new Date(a.at * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  el.replaceChildren(h("div", { class: "alarm" },
    h("div", { class: "alarm-icon", html: ICON.warn }),
    h("div", { id: "swrTitle", class: "alarm-title", text: "High SWR" }),
    h("div", { class: "alarm-value", text: a.swr.toFixed(1) + " : 1" }),
    h("div", { class: "alarm-text", text: `Transmitting stopped at ${at} local time on ${a.band}${mhz}: the SWR was over ${a.limit.toFixed(1)}. Operating is stopped too.` }),
    h("div", { class: "alarm-text", text: "Check the antenna, its feed line and connectors, and the tuner before transmitting again." }),
    h("button", { class: "btn primary", onclick: () => act("dismissSwr") }, "OK")));
  el.hidden = false;
  el.querySelector("button").focus();
  if (!loopbackPage && swrBeeped !== a.id && Date.now() / 1000 - a.at < 120) { swrBeeped = a.id; beepAlarm(); }
}

/** Three falling two-tone beeps, on this device (a phone or tablet), and a buzz where there's one. */
function beepAlarm() {
  try { navigator.vibrate && navigator.vibrate([300, 150, 300, 150, 300]); } catch (_) {}
  try {
    const C = window.AudioContext || window.webkitAudioContext;
    if (!C) return;
    const ctx = new C();
    if (ctx.state === "suspended") ctx.resume();
    const t0 = ctx.currentTime + 0.05;
    [0, 0.5, 1.0].forEach((s) => [[1318.5, 0], [988, 0.18]].forEach(([f, d]) => {
      const o = ctx.createOscillator(), g = ctx.createGain();
      o.frequency.value = f; o.connect(g); g.connect(ctx.destination);
      const t = t0 + s + d;
      g.gain.setValueAtTime(0.0001, t); g.gain.exponentialRampToValueAtTime(0.4, t + 0.01); g.gain.exponentialRampToValueAtTime(0.0001, t + 0.16);
      o.start(t); o.stop(t + 0.17);
    }));
    setTimeout(() => ctx.close(), 2000);
  } catch (_) {}
}

function render() {
  renderShell();
  renderSwrAlert();
  renderPota();
  updateActivationOutlook();
  sheetUpdate?.();
  if (page === "goals") renderGoals();
  if (page === "roster") renderRoster();
  if (page === "dash") renderDash();
  if (page === "band") renderBand();
  if (page === "wspr") renderWspr();
  if (page === "sstv") renderSstv();
  if (page === "js8") renderJs8();
  if (isPropView("station")) renderPaths();
  if (isPropView("scout")) renderScout();
  fetchForPage();
}

/** What the open page needs, when it changed. */
function fetchForPage(force = false) {
  if (!S) return;
  const v = S.versions;
  const changed = (k, ver) => { if (force || seen[k] !== ver) { seen[k] = ver; return true; } return false; };
  if (page === "band") {
    if (changed("decodes", v.rows + "|" + v.preview + "|" + S.privacy)) loadDecodes();
    scheduleBandRefresh();
  }
  if (page === "band" && $("externalDecodes").open && changed("externalDecodes", v.externalDecodes + "|" + S.privacy)) loadExternalDecodes();
  if (page === "roster" && changed("roster", goalRowsKey())) loadRoster();
  if (page === "goals" && changed("goals", goalsKey())) loadGoals();
  if (page === "dash" || page === "map") {
    const mapKey = fieldBatterySaver() && page === "dash"
      ? JSON.stringify([S.privacy, S.band, S.qsoCall, v.goals, Math.floor(Date.now() / 30000)])
      : goalRowsKey() + "|" + S.qsoCall + "|" + Math.floor(Date.now() / 20000);
    if ((!fieldBatterySaver() || !document.hidden) && changed("map", mapKey)) loadMap();
  }
  if ((page === "pota" || (page === "roster" && POTA)) && potaReady() && changed("pota", JSON.stringify([potaKey(), Math.floor(S.now / 60)]))) loadPota();
  if (page === "log" && changed("log", awardKey())) loadLog();
  if (page === "stats") {
    if (awardSubview === "overview" && changed("stats", JSON.stringify([v.log, S.privacy]))) loadStats();
    if (awardSubview === "awards" && changed("awards", awardKey())) loadAwards();
  }
  if (page === "activity" && changed("events", v.events + "|" + S.privacy)) loadEvents();
  if (page === "wspr" && changed("wspr", wsprStateKey())) loadWspr();
  if (page === "sstv" && changed("sstv", sstvStateKey())) loadSstv();
  if (page === "js8" && changed("js8", js8StateKey())) loadJs8();
  if (page === "prop") {
    if (propView === "weather" && changed("prop", Math.floor(Date.now() / 60000))) loadProp();
    if (propView === "station" && changed("paths", pathKey())) loadPaths();
    if (propView === "scout" && changed("scout", scoutKey())) loadScout();
  }
  // New reports, or a minute on (the "ago" times, and it keeps the Mac asking while the page is open).
  if (page === "psk" && changed("psk", v.psk + "|" + S.privacy + "|" + S.band + "|" + Math.floor(Date.now() / 60000))) loadPSK();
  // Also every 3 s while open (as on the Mac): a radio or sound device plugged in shows up, and
  // the radio and LoTW lines stay current. Not while a control here is in use.
  const idle = !$("setBody").contains(document.activeElement);
  const settingsKey = JSON.stringify([v.settings, S.scout?.locked, S.scout?.phase === "checkDial", rxLocked()]);
  if (page === "settings" && (changed("settings", settingsKey) || (idle && Date.now() - settingsAt > 3000))) loadSettings();
  if (page === "settings" && changed("awards", awardKey())) loadAwards();
  if (page === "settings") renderAwardSettings();
}

function onPageShown() {
  syncPeriodAnimation();
  for (const k of ["decodes", "externalDecodes", "roster", "map", "goals", "pota", "log", "stats", "awards", "events", "prop", "paths", "scout", "settings"]) delete seen[k];
  if (page === "dash") { ensureDashMap(); setTimeout(() => { dashMap && dashMap.invalidateSize(); drawWF(); }, 60); }
  if (page === "map") { ensureFullMap(); setTimeout(() => fullMap && fullMap.invalidateSize(), 60); }
  if (page === "prop") renderPropagation();
  if (page === "sstv") delete seen.sstv;
  if (page === "js8") delete seen.js8;
  if (page === "wspr") {
    delete seen.wspr;
    if (wsprMap) requestAnimationFrame(() => { if (page === "wspr") wsprMap.invalidateSize(); });
  }
  if (S) render();
}

// ---------------------------------------------------------------- shell

function renderShell() {
  const s = S;
  // DX only: the buttons, and the lists again when it changed (here or on another device).
  const dx = dxOn();
  for (const b of document.querySelectorAll(".dx-toggle")) {
    b.disabled = !!s.scout?.locked || rxLocked();
    b.classList.toggle("on", dx);
    b.setAttribute("aria-pressed", String(dx));
    b.title = s.scout?.locked ? "Paused during Band Scout" : rxLocked() ? `Paused during ${rxLockName()}` : `Show and answer only stations outside ${s.myCountry || "your country"}, and call CQ DX. Stations calling you are still shown and answered.`;
  }
  renderHideWorked();
  if (renderShell._dx !== dx) {
    const changed = renderShell._dx !== undefined;
    renderShell._dx = dx;
    if (changed) setTimeout(rerenderDx, 0);
  }
  $("topStation").textContent = join(s.station.call, s.station.grid, fieldBatterySaver() ? "Battery saver on" : "", s.radio.state === "connected" ? s.radio.text : "Radio not connected");
  const b = $("txBadge");
  let cls = "off", text = "Listening";
  if (s.tuner.busy) { cls = "atu"; text = s.tuner.atu ? "Tuner tuning" : "Radio transmitting"; }
  else if (s.tuner.starting) { cls = "atu"; text = "Tuner starting"; }
  else if (s.transmitting) { cls = "tx"; text = s.tuning ? "Tuning" : s.sstv?.sending ? "SSTV TX" : s.js8 ? "JS8 TX" : "Transmitting"; }
  else if (s.running) { cls = "on"; text = "Tx Enabled"; }
  else if (s.beacon) { cls = "on"; text = "Beacon enabled"; }
  else if (s.wspr) text = "WSPR RX";
  else if (s.sstv?.sending) { cls = "on"; text = "SSTV TX starting"; }
  else if (s.sstv) text = "SSTV RX";
  else if (s.js8?.sending || s.js8?.automatic) { cls = "on"; text = s.js8.sending ? "JS8 TX starting" : "JS8 automatic"; }
  else if (s.js8) text = "JS8 RX";
  else if (s.superHound?.enabled) text = "Super Hound RX";
  else if (s.scout?.locked) text = s.scout.phase === "checkDial" ? "Check dial" : "Receive only";
  else if (s.connected) { cls = "off"; text = "Tx Off"; }
  b.className = "txbadge " + cls;
  b.replaceChildren(h("span", { class: "dot" }), text);
  // Halt and Skip on every page, as in the Mac toolbar (the touch Dashboard has its own, bigger
  // ones); on a computer, Auto zoom there too.
  const onDash = page === "dash" && !desk();
  $("top").classList.toggle("scout-active", !!s.scout?.locked);
  $("top").classList.toggle("wspr-active", rxLocked());
  $("topScoutStop").hidden = !canStopScout(s.scout?.phase);
  $("topScoutStop").disabled = scoutPending || !propagationOnline();
  $("topWsprStop").hidden = !rxLocked();
  $("topWsprStop").disabled = wsprPending || sstvPending || js8Pending || !propagationOnline();
  setText($("topWsprStop"), s.beacon ? "Stop beacon" : s.sstv ? "Stop SSTV" : s.js8 ? "Stop JS8" : "Stop WSPR");
  $("topWsprStop").title = s.beacon ? "Stop the WSPR beacon session" : s.sstv ? "Stop the SSTV monitor" : s.js8 ? "Stop JS8 and return to the previous dial" : "Stop listening for WSPR signals";
  $("topHalt").hidden = onDash && !s.scout?.locked && !rxLocked();
  $("topZoom").hidden = !(desk() && page === "dash") || !!s.scout?.locked || rxLocked();
  renderAutoZoom();
  $("topHalt").disabled = !s.connected;
  const sk = $("topSkip"), skip = s.running && s.contact.working && s.qsoCall;
  sk.hidden = onDash || !skip;
  if (skip) sk.textContent = "Skip " + s.qsoCall;
  // As in the Mac sidebar: the radio and the audio, each with a dot, and Connect when it isn't.
  const r = s.radio, au = s.audio;
  const radioLine = r.state === "connected" ? join("CAT", r.port) : s.followingWSJTX ? `Following WSJT-X · ${s.band}` : `Listening only · ${s.band}`;
  const canConnect = s.local && !rxLocked() && (!s.scout?.locked || s.scout.phase === "checkDial");
  fill($("sideStatus"), JSON.stringify([r, canConnect, s.followingWSJTX, s.band, au.ok, au.name, Math.round(au.level), s.decodeMs, s.privacy, s.mode.name, s.counts.today, s.appVersion]), () => [
    h("div", { class: "ss-row" }, h("span", { class: "ss-dot " + (r.state === "connected" ? "ok" : r.state === "failed" ? "bad" : "off") }),
      h("div", null, h("b", { text: r.state === "connected" ? r.text : "Radio" }), h("small", { text: radioLine }))),
    !canConnect || r.state === "connected" ? null : h("button", { class: "btn small ss-btn", onclick: () => act("connect") }, "Connect radio"),
    h("div", { class: "ss-row" }, h("span", { class: "ss-dot " + (au.ok ? "ok" : "bad") }),
      h("div", null, h("b", { text: au.name || "Audio" }),
        h("small", { text: au.ok ? join(`${Math.round(au.level)} dBFS`, s.decodeMs > 0 ? `decode ${s.decodeMs} ms` : "") : "Check Settings › Audio" }))),
    h("div", { class: "ss-foot", text: join(s.mode.name, s.band, s.counts.today + " today", s.privacy ? "privacy on" : "") }),
    s.appVersion ? h("div", { class: "ss-version", text: "QSO Studio " + s.appVersion }) : null,
  ]);
}

/** Heads up, audio, radio, and the antenna tuner: above everything (Dashboard, Band Activity). */
function renderNotices(el) {
  const s = S, out = [];
  const notice = (cls, icon, title, text, action, big) => h("div", { class: "notice " + cls },
    h("div", { class: "n-icon", html: icon }),
    h("div", { class: "n-body" }, h("div", { class: "n-title", text: title }), text ? h("div", { class: "n-text", text }) : null),
    big || null, action || null);
  const t = s.tuner;
  // SWR, coloured: up to 1.5 good, to 2 fair, above 2 high.
  const swrBig = (v) => h("div", { class: "n-big" },
    h("b", { class: v > 2 ? "bad" : v > 1.5 ? "warn" : v > 0 ? "good" : "", text: v > 0 ? v.toFixed(1) : "–" }), h("span", { text: "SWR" }));
  if (t.starting) {
    out.push(notice("live", ICON.fork, "Starting the antenna tuner…", "Waiting for the radio to start tuning"));
  } else if (t.busy) {
    out.push(notice("live", ICON.fork, t.atu ? "Antenna tuner tuning…" : "Radio transmitting by itself",
      `${t.seconds} s · QSO Studio won't transmit until it's done`, null, swrBig(t.swr)));
  } else if (s.tuning) {
    out.push(notice("live red", ICON.fork, "Tune: steady tone",
      join(`${s.txFreq} Hz`, t.po >= 0 ? `PO ${t.po}%` : "", `stops in ${Math.floor(s.tuneLeft / 60)}:${String(s.tuneLeft % 60).padStart(2, "0")}`),
      h("button", { class: "btn small danger", onclick: () => act("tune", "0") }, "Stop"),
      swrBig(t.swr)));
  } else if (t.result) {
    out.push(notice(t.resultWarn ? "" : "green", t.resultWarn ? ICON.warn : ICON.check, t.result,
      t.resultWarn ? "The tuner couldn't bring it down: check the antenna and its connections" : null, null,
      t.resultSWR > 0 ? swrBig(t.resultSWR) : null));
  }
  if (s.notice) out.push(notice("", ICON.warn, "Heads up", s.notice,
    h("button", { class: "btn small", onclick: () => act("dismissNotice") }, "Dismiss")));
  if (!s.audio.ok && (s.audio.title === "Microphone access is off" || s.audio.title === "No sound from the radio")) out.push(notice("red", ICON.micOff, s.audio.title, s.audio.detail));
  if (s.radio.state === "failed") out.push(notice("red", ICON.cable, "Radio", s.radio.text,
    s.local && !rxLocked() && (!s.scout?.locked || s.scout.phase === "checkDial") ? h("button", { class: "btn small", onclick: () => act("connect") }, "Connect") : null));
  fill(el, JSON.stringify([t, s.tuning, s.tuneLeft, s.txFreq, s.notice, s.audio.title, s.radio, s.scout?.phase]), () => out);
}

// ---------------------------------------------------------------- Dashboard

function isTx(slot) {
  const i = slot - S.slot + 1;
  return i >= 0 && i < S.txSlots.length ? S.txSlots[i] : false;
}
function segment(el, items, current, onPick, disabled, label) {
  if (label) { el.setAttribute("role", "group"); el.setAttribute("aria-label", label); }
  const sig = JSON.stringify([items, current, disabled]);
  if (el._sig !== sig) {
    el._sig = sig;
    swap(el, items.map(([v, label, title]) => h("button", {
      class: v === current ? "on" : "", "aria-pressed": String(v === current), "data-focus-key": JSON.stringify(v),
      title, disabled, onclick: () => v !== current && onPick(v),
    }, label)));
  }
}

function renderDash() {
  const s = S, wspr = rxLocked(), can = !s.scout?.locked && !wspr;
  const superHound = !!s.superHound?.enabled;
  const canConfigure = can && !superHound;
  renderNotices($("dNotices"));
  $("pCanvas").closest(".periodbar").hidden = wspr;

  // Status
  const icon = $("stIcon");
  const iconKind = s.tuner.busy ? "atu" : s.transmitting ? "tx" : s.running ? "run" : "";
  if (icon._k !== iconKind) {
    icon._k = iconKind; icon.className = "status-icon " + iconKind;
    icon.innerHTML = iconKind === "atu" ? ICON.fork : iconKind === "tx" ? ICON.tx : iconKind === "run" ? ICON.antenna : ICON.ear;
  }
  const head = $("stHead");
  head.textContent = can || s.swrAlert || s.notice ? s.headline : rxSession()?.title || "Band Scout";
  head.className = "headline" + (s.tuner.busy ? " atu" : "");
  const sub = $("stSub");
  if (s.tuner.busy) {
    fill(sub, "t" + s.tuner.seconds + s.tuner.swr, () => [`${s.tuner.seconds} s` + (s.tuner.swr > 0 ? ` · SWR ${s.tuner.swr.toFixed(1)}` : "") + " · QSO Studio waits until it's done"]);
  } else if (s.tuner.result && !s.transmitting) {
    fill(sub, "r" + s.tuner.result, () => [h("span", { class: s.tuner.resultWarn ? "warn" : "ok", text: s.tuner.result })]);
  } else if (!wspr && (s.transmitting || (s.running && s.txText))) {
    fill(sub, "x" + s.transmitting + s.txText, () => [s.transmitting ? "Sending " : "Next ",
      h("span", { class: "sending" + (s.transmitting ? " tx" : ""), text: s.txText })]);
  } else if (wspr) {
    const detail = join(...rxSession().status, "QSO controls paused");
    fill(sub, "wspr" + detail, () => [detail]);
  } else if (!can && !s.swrAlert && !s.notice) {
    const progress = s.scout.legCount > 0 && s.scout.legIndex != null ? `Band ${s.scout.legIndex + 1} of ${s.scout.legCount}` : "";
    const status = join(s.scout.phase === "checkDial" ? "Check dial" : "Receive only", s.scout.band, progress, scoutPhase(s.scout.phase, s.scout.simulated, s.scout.autoDial));
    fill(sub, "scout" + status, () => [status]);
  } else {
    fill(sub, "s" + s.subline, () => [s.subline]);
  }

  // Automatic / Manual, strategy, Start / Stop / Call CQ, Halt
  segment($("ctlMode"), [
    [false, "Automatic", "Use the selected strategy to work stations after you press Start."],
    [true, "Manual", "Choose a station or call CQ. Stop after one contact."],
  ], s.manual, (v) => act("manual", v ? "1" : "0"), !canConfigure, "Operating style");
  $("autoRow").hidden = s.manual;
  segment($("strategy"), s.opModes.map((m) => [m.id, m.label, m.detail]), s.opMode, (v) => act("strategy", v), !canConfigure, "Strategy");
  $("strategyHint").textContent = (s.opModes.find((m) => m.id === s.opMode) || {}).detail || "";
  $("strategyHint").hidden = s.running;
  const go = $("goBtn");
  const goKind = s.running ? "stop" : s.manual ? "cq" : "start";
  if (go._k !== goKind) {
    go._k = goKind;
    go.className = "btn big " + (goKind === "stop" ? "stop" : "primary");
    go.textContent = goKind === "stop" ? "Stop" : goKind === "cq" ? "Call CQ" : "Start";
  }
  go.disabled = !can || (!s.running && !s.canStart);
  const goHint = s.running ? "Stop operating. Use Halt Tx to interrupt a transmission immediately."
    : s.manual ? "Call CQ until someone answers, then work one contact."
    : "Start the selected strategy. The radio may transmit.";
  const startWhy = s.running ? "" : s.scout?.locked ? "Finish Band Scout before operating"
    : s.tuning ? "Stop tuning before operating" : s.startWhy;
  go.title = startWhy || `${goHint} (${KEYS.go})`;
  const hint = $("controlHint");
  const guidance = join(startWhy, s.followingWSJTX ? "Change the band and mode in WSJT-X" : "");
  setText(hint, guidance);
  hint.hidden = !guidance;
  $("haltBtn").disabled = !s.connected;

  // Mode, band, Tx
  const lockBand = !canConfigure || s.followingWSJTX;
  modeControls($("modeSeg"), lockBand);
  bandSelect($("bandSel"), lockBand);
  stepper($("txStep"), "Tx", s.txFreq, "txFreq", !canConfigure);
  $("clearSpot").disabled = !canConfigure;
  renderDashGoal(!s.privacy && s.goal);
  tuneButtons($("dashTune"), $("dashAtu"), canConfigure);
  $("metaMeters").textContent = s.meters;
  const cd = s.clockDT, dtBad = cd && Math.abs(cd.dt) > 1 ? " bad" : cd && Math.abs(cd.dt) > 0.5 ? " warn" : "";
  fill($("metaCounts"), JSON.stringify([s.counts.today, s.counts.session, s.counts.lastHour, cd && cd.dt.toFixed(1), cd && cd.count, dtBad]), () => [
    h("span", { text: `Today ${s.counts.today} · Session ${s.counts.session} · Last hour ${s.counts.lastHour}` }),
    cd ? h("span", { class: "clockdt" + dtBad, text: ` · DT ${cd.dt >= 0 ? "+" : "−"}${Math.abs(cd.dt).toFixed(1)} s`,
      title: `Median time offset of the ${cd.count} stations heard in the latest period. Near zero means the station clock is in sync.` }) : null,
  ]);

  if (!fieldBatterySaver()) drawPeriod();
  if (periodAnimation === null && periodTimer === null) syncPeriodAnimation();
  renderContact(startWhy);
  renderCQs();
  renderWFHeader();
  drawWF(fieldBatterySaver());
}

function renderDashGoal(goal) {
  const button = $("dashGoal");
  button.hidden = !goal;
  setText(button, goal ? `Goal · ${goal.label}` : "");
  button.dataset.compact = goal ? `Goal${goal.matches ? " · " + goal.matches : ""}` : "";
  button.title = goal ? join("Open Goals", goal.label, goal.status, goal.prefer ? "Answer first" : "Watch") : "";
  button.setAttribute("aria-label", button.title);
}
$("dashGoal").addEventListener("click", () => setPage("goals"));

function bandSelect(sel, disabled) {
  const s = S;
  sel.title = "Select the operating band";
  const sig = JSON.stringify([s.bands, s.band, s.bandKnown]);
  if (sel._sig !== sig) {
    sel._sig = sig;
    sel.replaceChildren(...(s.bandKnown ? [] : [new Option("—", "", true, true)]),
      ...s.bands.map((b) => new Option(b, b, false, b === s.band)));
  }
  sel.value = s.bandKnown ? s.band : "";          // a rejected change snaps back
  sel.disabled = disabled;
}
function stepper(el, label, value, action, disabled) {
  const span = el.querySelector("span");
  if (!el._wired) {
    el._wired = true;
    for (const b of el.querySelectorAll("button")) {
      const delta = Number(b.dataset.d);
      b.title = `${delta < 0 ? "Lower" : "Raise"} ${label} frequency by ${Math.abs(delta)} Hz`;
      b.setAttribute("aria-label", b.title);
      b.addEventListener("click", () => {
        const next = clamp((el._value ?? value) + delta, 200, 2900);
        el._value = next; el._hold = Date.now();
        span.textContent = `${label} ${next} Hz`;
        act(action, next);
      });
    }
  }
  for (const b of el.querySelectorAll("button")) b.disabled = disabled;
  // Show what was pressed until the Mac reports it back.
  if (el._hold && Date.now() - el._hold < 2500 && el._value !== value) return;
  el._value = value; el._hold = 0;
  span.textContent = `${label} ${value} Hz`;
}

/** The call QRZ.com knows a station by: "F4MXT/P" → F4MXT, "VE3/W1AW" → W1AW. Empty if
 *  it isn't a call ("<...>", a hashed call not yet heard in full). */
function qrzBase(call) {
  const c = String(call || "").toUpperCase().replace(/[<>]/g, "").trim();
  if (!/^[A-Z0-9/]+$/.test(c)) return "";
  const calls = c.split("/").filter((p) => p.length >= 3 && /[A-Z]/.test(p) && /\d/.test(p));
  return calls.sort((a, b) => b.length - a.length)[0] || "";
}
/** A call as a link to its QRZ.com page (in the browser; the window keeps QSO Studio). */
function qrzLink(call) {
  const base = qrzBase(call);
  if (!base) return document.createTextNode(call || "");
  return h("a", { class: "qrz", href: `https://www.qrz.com/db/${encodeURIComponent(base)}`, target: "_blank", rel: "noopener noreferrer",
    title: `Open ${base} on QRZ.com`, onclick: (e) => e.stopPropagation(), text: call });
}

function renderContact(startWhy) {
  const s = S, c = s.contact;
  $("cTitle").textContent = c.title;
  const who = s.qsoCall;
  fill($("cTrail"), JSON.stringify([c.working, c.tries, who]), () => c.working ? [
    h("span", { text: `${c.tries} ${c.tries === 1 ? "try" : "tries"}` }),
    h("button", { class: "btn small", title: $("topSkip").title, onclick: () => act("skip", who) }, "Skip"),
  ] : []);
  const locked = !!s.scout?.locked;
  const wspr = rxLocked();
  const goal = !s.privacy && !locked && !wspr && !s.tuner.busy && !s.running && !s.transmitting && !s.swrAlert && !c.call ? s.goal : null;
  fill($("cBody"), JSON.stringify([c, s.manual, s.running, startWhy, goal, locked, wspr && rxLockName()]), () => {
    if (goal) return h("div", { class: "contact-goal" },
      h("div", null, h("b", { text: goal.label }), h("div", { class: "hint", text: join(goal.status, matchingCQs(goal.matches)) })),
      goalButton("View path", () => openPropagation("station", GOALS?.items.find((item) => item.id === goal.id))));
    if (!c.call && locked) return h("div", { class: "empty" }, "QSO controls are paused during Band Scout. ",
      propButton("Survey status", () => openPropagation("scout")));
    if (!c.call && wspr) return h("div", { class: "empty" }, `QSO controls are paused during ${rxLockName()}. `,
      propButton(`${rxSession().name} status`, () => setPage(rxSession().page)));
    if (!c.call && startWhy) return h("div", { class: "empty", text: startWhy });
    if (!c.call) return h("div", { class: "empty", text: s.running ? "Your next contact will appear here."
      : s.manual ? "Choose Call next to a CQ to work that station." : "Press Start to begin. Your contact will appear here." });
    const kids = [h("div", { class: "c-call" }, h("b", null, qrzLink(c.call)), h("span", { class: "where", text: join(c.country, c.region) }))];
    if (c.working) {
      kids.push(h("div", { class: "c-meta" }, h("span", { class: "c-step", text: c.step }), c.path ? h("span", { class: "c-path", text: c.path }) : null));
      kids.push(h("div", { class: "c-reports" },
        h("span", null, h("span", { class: "lab", text: "Sent " }), c.sent || "—"),
        h("span", null, h("span", { class: "lab", text: "Rcvd " }), c.rcvd || "—"),
        c.manual ? h("span", { class: "lab", text: "picked by you" }) : null));
    }
    return h("div", null, kids);
  });
  const ex = $("cExchange");
  if (fill(ex, JSON.stringify([c.call, s.exchange]), () => !c.call ? [] : s.exchange.length === 0
    ? [h("div", { class: "hint", text: "Nothing sent or received yet" })]
    : s.exchange.map((x) => h("div", { class: "xline " + (x.sent ? "sent" : "rcvd") },
        h("span", { class: "arrow", text: x.sent ? "↗" : "↙" }), h("span", { class: "utc", text: x.utc }),
        h("span", { class: "msg", text: x.message }), h("span", { class: "snr", text: x.sent ? "sent" : dB(x.snr) }))))) {
    ex.scrollTop = ex.scrollHeight;
  }
  fill($("cFeed"), JSON.stringify(s.events.slice(0, 3)), () => [
    ...s.events.slice(0, 3).map((e) => h("div", { class: "fline" }, h("span", { class: "t", text: e.t }), h("span", { text: e.text }))),
    s.events.length > 3 ? h("button", { class: "more", onclick: () => setPage("activity") }, "All activity ›") : null,
  ]);
}

// ---------------------------------------------------------------- call sign filter

/** The call sign filter shared by CQs Now, Band Activity and the Call Roster, on this device. */
let callQ = "";
const GRID4 = /^[A-R]{2}\d{2}$/;
/** Any part of the call, or of a call in the message (not grids or reports). */
function callMatch(call, message) {
  if (!callQ || (call || "").toUpperCase().includes(callQ)) return true;
  return (message || "").toUpperCase().split(/\s+/).some((t) => t.length >= 3 && t.includes(callQ) && /\d/.test(t) && /[A-Z]/.test(t)
    && !GRID4.test(t) && !/^(R?[+-]|RR73$)/.test(t));
}
function updateCallFilter(value) {
  callQ = value.toUpperCase().replace(/[^A-Z0-9/]/g, "");
  for (const o of document.querySelectorAll(".callq")) if (o.value !== value) o.value = value;
  if (S) renderCQs();
  renderDecodes();
  renderRoster();
}
for (const el of document.querySelectorAll(".callq")) el.addEventListener("input", () => updateCallFilter(el.value));

// Hide worked today (one setting on this device, for CQs Now and the Call Roster). A station
// already worked on this band today is dropped from those lists, but never the one you're working,
// one calling you, or your own lines.
const hideWorkedOn = () => pref("hideWorked", false);
const workedKeep = (r) => !hideWorkedOn() || !r.workedBand || r.kind === "toMe" || r.kind === "mine" || r.working || r.isTarget
  || !!(S?.qsoCall && r.call === S.qsoCall);
function renderHideWorked() {
  const on = hideWorkedOn();
  for (const b of document.querySelectorAll(".hw-toggle")) {
    b.classList.toggle("on", on);
    b.setAttribute("aria-pressed", String(on));
    b.title = "Hide stations you already worked today on this band. The station you're working and stations calling you stay.";
  }
}
for (const b of document.querySelectorAll(".hw-toggle")) {
  b.addEventListener("click", () => {
    setPref("hideWorked", !hideWorkedOn());
    renderHideWorked();
    if (S) renderCQs();
    renderRoster();
  });
}

// DX only (one setting, in the app: it also tells Answer and Adaptive to answer only DX). The lists and
// maps then show only stations from other countries, but never hide a station calling you, the one
// you're working, or your own lines.
const dxOn = () => !!(S && S.dxOnly);
const dxKeep = (r) => !dxOn() || r.dx || r.kind === "toMe" || r.kind === "mine" || r.working || r.isTarget;
function rerenderDx() {
  if (S) { renderShell(); renderCQs(); }
  renderDecodes();
  renderRoster();
  if (dashMap) drawDashMap();
  if (fullMap) drawFullMap();
}
for (const b of document.querySelectorAll(".dx-toggle")) {
  b.addEventListener("click", () => {
    if (!S || S.scout?.locked || rxLocked()) return;
    const on = !S.dxOnly;
    S.dxOnly = on;                                    // at once; the app confirms on the next refresh
    rerenderDx();
    act("set", `dxOnly=${on ? 1 : 0}`);
  });
}

/** When a CQ or caller was heard (UTC), and its time offset (DT). */
function heardCell(r) {
  const dt = r.dt == null ? "" : `DT ${r.dt >= 0 ? "+" : "−"}${Math.abs(r.dt).toFixed(1)}`;
  return h("span", { class: "heard mono", title: `Heard at ${r.heard} UTC` + (dt ? `, time offset ${dt.slice(3)} s` : "") },
    h("span", { text: r.heard }), dt ? h("span", { class: "hdt" + (Math.abs(r.dt) > 1 ? " warn" : ""), text: dt }) : null);
}

const watchBadge = (row) => !S?.privacy && row.watchlists?.length
  ? h("span", { class: "badge goal-badge", title: row.watchlists.join(", "), text: row.watchlists.length > 1 ? `List ×${row.watchlists.length}` : "List" }) : null;
const watchInfo = (row) => !S?.privacy && row.watchlists?.length ? "Watchlist · " + row.watchlists.join(", ") : "";
const goalBadge = (reason) => reason ? h("span", { class: "badge goal-badge", title: reason, text: "Goal" }) : null;
const stationLink = (call, onclick, worked = false) => h("button", {
  type: "button", class: "call station-link" + (worked ? " worked" : ""), onclick,
  "aria-label": `Details for ${call}`,
}, call);
function showCQ(r) {
  const fresh = () => [...S.cqs, ...S.callers].some((current) => current.id === r.id &&
    current.call === r.call && current.working === r.working && current.goalReason === r.goalReason && current.goalGrid === r.goalGrid);
  stationSheet({ call: r.call, id: r.id, allowCall: !r.working, message: r.message,
    info: join(dB(r.snr), r.country, r.region, r.workedBand ? "worked today" : ""),
    fresh, listInfo: watchInfo(r), goalReason: S.privacy ? "" : r.goalReason, goalGrid: S.privacy ? "" : r.goalGrid });
}

/** A list row's signal report: the number with a small dB unit, sized to its column. */
const snrCell = (n) => h("span", { class: "snr", title: n == null ? null : `Signal report ${signed(n)} dB` },
  n == null ? "" : signed(n), n == null ? null : h("span", { class: "unit", text: "dB" }));

function renderCQs() {
  const s = S, can = s.canStart;
  const hw = hideWorkedOn();
  const filtered = !!callQ || dxOn() || hw;
  const keep = (r) => dxKeep(r) && workedKeep(r) && callMatch(r.call, r.message);
  const cqs = filtered ? s.cqs.filter(keep) : s.cqs;
  const fresh = cqs.filter((r) => r.badge === "NEW" || r.badge === "BAND").length;
  $("qTitle").textContent = s.callers.length ? "Calling You · CQs Now" : "CQs Now";
  const qc = $("qCount");
  qc.textContent = filtered ? `${cqs.length} of ${s.cqs.length}` + (dxOn() && !callQ ? " · DX" : "")
    : fresh ? `${cqs.length} · ${fresh} new` : String(cqs.length);
  qc.style.color = fresh ? "var(--new)" : "";
  // The station being called or worked: marked in the list, or pinned on top when it is not in it.
  const c = s.contact || {};
  const target = c.working ? c.call : "";
  const calling = c.step === "calling";
  const tries = `${c.tries || 0} ${c.tries === 1 ? "try" : "tries"}`;
  const stateLabel = () => h("span", { class: "working-label", title: calling
    ? `Calling ${c.call}: ${tries} so far` : `In contact with ${c.call} (${c.step || "working"})` },
    calling ? "Calling" : "Working");
  const pinned = target && ![...s.callers, ...cqs].some((r) => r.working);
  const pinnedRow = () => h("div", { class: "row working pinned",
    title: `${calling ? "Still calling" : "Still working"} ${c.call}.` },
    h("span", { class: "arrow-out", text: "↗" }),
    h("div", { class: "mid" },
      h("div", { class: "l1" }, h("span", { class: "call", text: c.call })),
      h("div", { class: "l2", text: join(c.country, c.region, calling ? tries : c.step) })),
    stateLabel());
  fill($("qList"), JSON.stringify([s.callers, cqs, can, callQ, s.privacy, hw, target, c.step, c.tries, pinned && [c.country, c.region]]), () => {
    const empty = () => h("div", { class: "empty", text: callQ
      ? `No CQ from “${callQ}” in the latest period. It shows here when heard.` : hw && s.cqs.length ? "Every CQ in the latest period is a station you worked today. Turn off Hide worked today to see them." : dxOn() ? `No DX calling CQ in the latest period (DX only: outside ${s.myCountry || "your country"}).` : "Stations calling CQ appear here after each period." });
    const rows = [];
    if (pinned) rows.push(pinnedRow());
    for (const r of s.callers) rows.push(h("div", { class: "row caller" + (r.working ? " working" : ""), onclick: (e) => !e.target.closest("button") && showCQ(r) },
      h("span", { class: "arrow-in", text: "↙" }),
      h("div", { class: "mid" },
        h("div", { class: "l1" }, stationLink(r.call, () => showCQ(r)), r.badge ? h("span", { class: "badge " + r.badge, text: r.badge }) : null,
          goalBadge(!s.privacy && r.goalReason), watchBadge(r),
          h("span", { class: "hint", text: join(r.snr != null ? signed(r.snr) + " dB" : "", r.country, r.region) })),
        h("div", { class: "l2 mono", text: r.message }),
        !s.privacy && r.goalReason ? h("div", { class: "l2 goal-reason", text: r.goalReason }) : null),
      heardCell(r),
      r.working ? stateLabel() : h("button", { class: "btn small answer", disabled: !can, onclick: () => act("call", r.id) }, "Answer")));
    for (const r of cqs) rows.push(h("div", { class: "row" + (r.working ? " working" : ""), onclick: (e) => !e.target.closest("button") && showCQ(r) },
      snrCell(r.snr),
      h("div", { class: "mid" },
        h("div", { class: "l1" }, stationLink(r.call, () => showCQ(r), r.workedBand),
          r.badge ? h("span", { class: "badge " + r.badge, text: r.badge }) : null,
          goalBadge(!s.privacy && r.goalReason), watchBadge(r),
          r.directed ? h("span", { class: "dtag", text: r.directed }) : null),
        h("div", { class: "l2", text: join(r.country, r.region, r.workedBand ? "worked today" : "", !s.privacy ? r.goalReason : "") })),
      heardCell(r),
      r.working ? stateLabel()
        : h("button", { class: "btn small", disabled: !can, onclick: () => act("call", r.id) }, "Call")));
    if (!cqs.length) rows.push(empty());
    return rows;
  });
}

// ---------------------------------------------------------------- period bar

const TXC = "#f2403a", RXC = "#33bf59";
let lastPeriodFrame = 0;
const themeColors = { warn: "", text: "" };
function readTheme() { themeColors.warn = css("--warn"); themeColors.text = css("--text"); }
/** Text or class of an element, set only when it changes (no style work 30 times a second). */
function setText(el, text) { if (el.textContent !== text) el.textContent = text; }
let periodAnimation = null, periodTimer = null;
function syncPeriodAnimation() {
  if (periodAnimation !== null) cancelAnimationFrame(periodAnimation);
  if (periodTimer !== null) clearTimeout(periodTimer);
  periodAnimation = periodTimer = null;
  if (!S || page !== "dash" || document.hidden || rxLocked()) return;
  if (fieldBatterySaver()) {
    periodTimer = setTimeout(() => {
      periodTimer = null;
      drawPeriod();
      syncPeriodAnimation();
    }, 250);
  } else {
    periodAnimation = requestAnimationFrame((t) => {
      periodAnimation = null;
      if (t - lastPeriodFrame >= 32) {
        lastPeriodFrame = t;
        drawPeriod();
      }
      syncPeriodAnimation();
    });
  }
}
function drawPeriod() {
  if (!S || page !== "dash" || document.hidden || rxLocked()) return;
  const m = S.mode;
  const now = (Date.now() + clockOffset) / 1000;
  const slot = Math.floor(now / m.period);
  const into = now - slot * m.period;
  const atu = S.tuner.busy;
  const tx = S.tuning || isTx(slot) || atu;
  if (!themeColors.text) readTheme();
  const color = atu ? themeColors.warn : tx ? TXC : RXC;
  const cap = $("pCap");
  setText(cap, atu ? "ATU" : tx ? (S.tuning ? "TUNE" : "TX") : "RX");
  if (cap._bg !== color) { cap._bg = color; cap.style.background = color; }
  const c = $("pCanvas"), dpr = window.devicePixelRatio || 1;
  const w = c.clientWidth, hh = c.clientHeight;
  if (c.width !== Math.round(w * dpr)) { c.width = Math.round(w * dpr); c.height = Math.round(hh * dpr); }
  const g = c.getContext("2d");
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, hh);
  const x = (t) => (t / m.period) * w;
  const r = hh / 2;
  g.save();
  g.beginPath(); g.roundRect(0, 0, w, hh, r); g.clip();
  g.fillStyle = "rgba(128,128,128,.2)"; g.fillRect(0, 0, w, hh);
  g.globalAlpha = 0.18; g.fillStyle = color; g.fillRect(x(m.txStart), 0, x(m.txDuration), hh);
  g.globalAlpha = 0.9; g.fillRect(0, 0, x(into), hh);
  g.restore();
  if (!tx) {
    g.strokeStyle = themeColors.text; g.globalAlpha = 0.55; g.lineWidth = 1.5;
    g.beginPath(); g.moveTo(x(m.decodeAt), 0); g.lineTo(x(m.decodeAt), hh); g.stroke(); g.globalAlpha = 1;
  }
  setText($("pSec"), Math.max(0, m.period - into).toFixed(1) + " s");
  const nextTx = isTx(slot + 1);
  const n = $("pNext");
  setText(n, "Next: " + (nextTx ? "Tx" : "Rx"));
  n.classList.toggle("tx", nextTx);
}

// ---------------------------------------------------------------- waterfall

const WF = { seq: 0, cols: 600, rowsMax: 240, maxHz: 3000, img: null, raw: null, colors: wfColors(pref("wfTheme", "classic"), pref("wfGain", 0)), times: pref("wfTimes", true) !== false, meta: [], spec: null, preview: null, hover: null, tap: pref("wfTap", "rx") };
function wfReset(cols, rowsMax) {
  WF.cols = cols; WF.rowsMax = rowsMax; WF.seq = 0; WF.meta = [];
  WF.img = document.createElement("canvas");
  WF.img.width = cols; WF.img.height = rowsMax;
  WF.raw = new Uint8Array(cols * rowsMax);   // the levels, newest line first, to recolor for another theme
  paintWF(rowsMax);
}
/** Colors the newest `n` lines. */
function paintWF(n) {
  const g = WF.img.getContext("2d"), lines = g.createImageData(WF.cols, n), out = lines.data, ramp = WF.colors.ramp;
  for (let i = 0, o = 0; i < WF.cols * n; i++, o += 4) {
    const p = ramp[WF.raw[i]];
    out[o] = p[0]; out[o + 1] = p[1]; out[o + 2] = p[2]; out[o + 3] = 255;
  }
  g.putImageData(lines, 0, 0);
}
{
  const groups = [...new Set(WF_THEMES.map((t) => t.group))];
  $("wfTheme").append(...groups.map((label) => h("optgroup", { label },
    WF_THEMES.filter((t) => t.group === label).map((t) => h("option", { value: t.id, text: t.name })))));
  const saved = pref("wfTheme", "classic");
  $("wfTheme").value = WF_THEMES.some((t) => t.id === saved) ? saved : "classic";
}
/** Uses the theme and gain now shown in the controls, also for the lines already on screen. */
function recolorWF() {
  const gain = +$("wfGain").value, text = (gain > 0 ? "+" : "") + gain;
  $("wfGain").title = `Gain ${text}: how bright signals are on the waterfall. Double-click for 0. Reception doesn't change.`;
  $("wfGain").setAttribute("aria-valuetext", text);
  WF.colors = wfColors($("wfTheme").value, gain);
  if (WF.img) paintWF(WF.rowsMax);
  drawWF();
}
function setWFGain(gain) { $("wfGain").value = gain; setPref("wfGain", +$("wfGain").value); recolorWF(); }
function renderWFTimes() { $("wfTimes").classList.toggle("on", WF.times); $("wfTimes").setAttribute("aria-pressed", String(WF.times)); }
$("wfTheme").addEventListener("change", () => { setPref("wfTheme", $("wfTheme").value); recolorWF(); });
$("wfGain").addEventListener("input", () => setWFGain($("wfGain").value));
$("wfGain").addEventListener("dblclick", () => setWFGain(0));
$("wfTimes").addEventListener("click", () => { WF.times = !WF.times; setPref("wfTimes", WF.times); renderWFTimes(); drawWF(); });
$("wfGain").value = Number(pref("wfGain", 0)) || 0;
function b64(s) { const bin = atob(s); const a = new Uint8Array(bin.length); for (let i = 0; i < bin.length; i++) a[i] = bin.charCodeAt(i); return a; }

function waterfallVisible() {
  return page === "dash" && !document.hidden && (!fieldBatterySaver() || WF.inView !== false);
}

async function loadWaterfall(force = false) {
  if (!S || !waterfallVisible() || WF.busy) return;
  const now = performance.now();
  if (!force && fieldBatterySaver() && now - (WF.requestAt ?? -Infinity) < 2900) return;
  WF.requestAt = now;
  WF.busy = true;
  let d;
  try { d = await getJSON("/api/waterfall?since=" + WF.seq, WF.seq ? 4000 : 12000); } catch { return; } finally { WF.busy = false; }
  if (fieldBatterySaver() && !waterfallVisible()) return;
  if (!WF.img || d.columns !== WF.cols || d.seq < WF.seq) { wfReset(d.columns, d.rowsMax); if (d.seq < WF.seq) return; }
  WF.maxHz = d.maxHz;
  const rows = d.rows.filter((r) => r.seq == null || r.seq > WF.seq);
  if (rows.length) {
    const n = Math.min(rows.length, WF.rowsMax);
    const g = WF.img.getContext("2d");
    if (n < WF.rowsMax) g.drawImage(WF.img, 0, 0, WF.cols, WF.rowsMax - n, 0, n, WF.cols, WF.rowsMax - n);
    WF.raw.copyWithin(WF.cols * n, 0, WF.cols * (WF.rowsMax - n));
    const recent = rows.slice(-n);
    for (let i = 0; i < n; i++) WF.raw.set(b64(recent[n - 1 - i].px).subarray(0, WF.cols), i * WF.cols);   // newest at the top
    paintWF(n);
    for (const r of rows) WF.meta.unshift({ t: r.t, band: r.band });
    if (WF.meta.length > WF.rowsMax) WF.meta.length = WF.rowsMax;
  }
  WF.seq = d.seq;
  if (d.spectrum) WF.spec = b64(d.spectrum);
  drawWF();
}

function renderWFHeader() {
  const a = S.audio, lv = $("wfLevel");
  const txing = S.transmitting || S.tuning;
  // The device too where there's room (as on the Mac), and the level to aim for.
  const wide = window.innerWidth > 1240;
  lv.textContent = !a.ok || txing ? "" : (wide && a.name ? `${a.name} · ` : "") + `${Math.round(a.level)} dBFS`;
  lv.title = a.name ? `${a.name}: aim for −40 to −20 dBFS` : "Aim for −40 to −20 dBFS";
  lv.className = "wf-level" + (txing ? "" : a.level > -10 ? " hot" : a.level < -60 ? " low" : "");
  segment($("wfTap"), [["rx", "Tap: Rx"], ["tx", "Tx"]], WF.tap, (v) => { WF.tap = v; setPref("wfTap", v); renderWFHeader(); }, false, "Waterfall tap sets");
  const msg = $("wfMsg");
  msg.hidden = a.ok;
  if (!a.ok) fill(msg, a.title, () => h("div", null, h("b", { text: a.title }), h("span", { text: a.detail })));
}

function drawWF(onlyIfStateChanged = false) {
  if (!S || !waterfallVisible()) return;
  const s = S, m = s.mode, bw = m.bandwidth;
  const rx = s.rxFreq, tx = s.txFreq;
  const slot = Math.floor((Date.now() + clockOffset) / 1000 / m.period);
  const txNow = s.transmitting || s.tuning || isTx(slot);
  const c0 = s.contact;
  const key = JSON.stringify([rx, tx, m.name, txNow, s.tuning, c0.working, c0.freq, c0.call]);
  if (onlyIfStateChanged && key === WF.overlayKey) return;
  const c = $("wfCanvas"), dpr = window.devicePixelRatio || 1;
  const W = c.clientWidth, H = c.clientHeight;
  if (!W || !H) return;
  if (c.width !== Math.round(W * dpr) || c.height !== Math.round(H * dpr)) { c.width = Math.round(W * dpr); c.height = Math.round(H * dpr); }
  const g = c.getContext("2d"), col = WF.colors;
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  WF.overlayKey = key;
  const stripH = 22, scaleH = 20;
  const specH = Math.max(50, (H - stripH - scaleH) * 0.28), fallH = H - stripH - scaleH - specH;
  const y0 = stripH + scaleH;
  const x = (hz) => (hz / WF.maxHz) * W;
  const awaiting = !txNow && c0.working;

  // Label strip: what to watch this period (solid) and the other (faint).
  g.fillStyle = "#171717"; g.fillRect(0, 0, W, stripH);
  g.font = "bold 11px -apple-system, system-ui, sans-serif"; g.textBaseline = "middle";
  const tag = (text, hz, color, active, avoid) => {
    const tw = g.measureText(text).width + 12, th = 16;
    let x0 = Math.min(W - tw - 2, Math.max(2, x(hz)));
    if (avoid && x0 < avoid.x1 + 4 && x0 + tw > avoid.x0 - 4) x0 = avoid.x1 + 4 + tw <= W ? avoid.x1 + 4 : Math.max(2, avoid.x0 - 4 - tw);
    g.globalAlpha = active ? 0.95 : 0.35; g.fillStyle = color;
    g.beginPath(); g.roundRect(x0, (stripH - th) / 2, tw, th, th / 2); g.fill();
    g.globalAlpha = 1; g.fillStyle = "#fff"; g.fillText(text, x0 + 6, stripH / 2 + 0.5);
    return { x0, x1: x0 + tw };
  };
  const onTarget = c0.working && Math.abs((c0.freq ?? -99) - rx) <= 10;
  const rxText = onTarget ? (awaiting ? `Listening for ${c0.call} · ${rx}` : `RX ${c0.call} · ${rx}`) : `RX ${rx}`;
  const txText = txNow ? (s.tuning ? `TUNE ${tx}` : `TX ${tx} · sending`) : `TX ${tx}`;
  const tr = tag(txText, tx, "#ff3333", txNow, null);
  tag(rxText, rx, "#33e64d", awaiting, tr);

  // Scale
  g.fillStyle = col.scale; g.fillRect(0, stripH, W, scaleH);
  g.strokeStyle = g.fillStyle = col.scaleInk; g.globalAlpha = 0.85; g.lineWidth = 1;
  g.font = "10px -apple-system, system-ui, sans-serif"; g.textAlign = "center";
  for (let hz = 0; hz <= 3000; hz += 100) {
    const major = hz % 500 === 0, xx = Math.round(x(hz)) + 0.5;
    g.beginPath(); g.moveTo(xx, y0); g.lineTo(xx, y0 - (major ? 7 : 4)); g.stroke();
    if (major && hz > 0 && hz < 3000) g.fillText(String(hz), xx, stripH + 7);
  }
  g.textAlign = "left"; g.globalAlpha = 1;
  // Strokes the path, over an outline where the theme hides red or green.
  const outlined = (color, width) => {
    if (col.outline) { g.strokeStyle = col.outline; g.lineWidth = width + 2; g.stroke(); }
    g.strokeStyle = color; g.lineWidth = width; g.stroke();
  };
  const bracket = (a, b, yy, color) => { g.beginPath(); g.moveTo(a, yy + 3); g.lineTo(a, yy); g.lineTo(b, yy); g.lineTo(b, yy + 3); outlined(color, 2); };
  bracket(x(rx), x(rx + bw), y0 - 2, col.rx);
  bracket(x(tx), x(tx + bw), y0 - 5, col.tx);

  // Waterfall and the period lines
  g.fillStyle = `rgb(${col.ramp[0]})`; g.fillRect(0, y0, W, fallH);
  if (WF.img) { g.imageSmoothingEnabled = true; g.drawImage(WF.img, 0, 0, WF.cols, WF.rowsMax, 0, y0, W, fallH); }
  const rowH = fallH / WF.rowsMax, p = m.period;
  g.font = "500 10px -apple-system, system-ui, sans-serif"; g.textBaseline = "bottom";
  for (let i = 0; i < WF.meta.length - 1; i++) {
    const a = Math.floor(WF.meta[i].t / p), b = Math.floor(WF.meta[i + 1].t / p);
    if (a === b) continue;
    const yy = y0 + (i + 1) * rowH;
    g.strokeStyle = col.outline || col.rx; g.lineWidth = 1; g.globalAlpha = 0.9;
    g.beginPath(); g.moveTo(0, yy); g.lineTo(W, yy); g.stroke(); g.globalAlpha = 1;
    if (WF.times && yy - 12 > y0) {
      const st = Math.round(a * p) % 86400;
      const label = `${String(Math.floor(st / 3600)).padStart(2, "0")}:${String(Math.floor(st / 60) % 60).padStart(2, "0")}:${String(st % 60).padStart(2, "0")}  ${WF.meta[i].band || ""}`;
      g.fillStyle = "rgba(0,0,0,.55)";
      g.beginPath(); g.roundRect(2, yy - 14, g.measureText(label).width + 6, 13, 3); g.fill();
      g.fillStyle = "#fff";
      g.fillText(label, 5, yy - 2);
    }
  }

  // Spectrum
  const sy = y0 + fallH;
  g.fillStyle = col.spectrum; g.fillRect(0, sy, W, specH);
  g.strokeStyle = col.ink; g.globalAlpha = 0.35; g.lineWidth = 0.8; g.setLineDash([1, 3]);
  g.beginPath();
  for (let hz = 500; hz < 3000; hz += 500) { g.moveTo(x(hz), sy); g.lineTo(x(hz), sy + specH); }
  for (let k = 1; k < 4; k++) { const yy = sy + (specH * k) / 4; g.moveTo(0, yy); g.lineTo(W, yy); }
  g.stroke(); g.setLineDash([]); g.globalAlpha = 1;
  if (WF.spec && WF.spec.length) {
    g.strokeStyle = col.trace; g.lineWidth = 1.2; g.beginPath();
    const n = WF.spec.length;
    for (let i = 0; i < n; i++) {
      const db = WF.spec[i] / 5 - 6, f = clamp((db + 6) / 40, 0, 1);
      const px = ((i + 0.5) / n) * W, py = sy + specH - f * specH;
      i ? g.lineTo(px, py) : g.moveTo(px, py);
    }
    g.stroke();
  }

  // Tx and Rx passbands: the one that matters now shaded and bold.
  const lines = (hz, color, active) => {
    if (active) { g.globalAlpha = 0.1; g.fillStyle = color; g.fillRect(x(hz), y0, x(hz + bw) - x(hz), H - y0); g.globalAlpha = 1; }
    g.globalAlpha = active ? 1 : col.outline ? 0.8 : 0.45;
    g.beginPath(); for (const e of [hz, hz + bw]) { g.moveTo(x(e), y0); g.lineTo(x(e), H); } outlined(color, active ? 2 : 1); g.globalAlpha = 1;
  };
  lines(rx, col.rx, awaiting);
  lines(tx, col.tx, txNow);
  if (WF.preview != null) {
    const xx = x(WF.preview);
    g.strokeStyle = col.ink; g.lineWidth = 1.5; g.beginPath(); g.moveTo(xx, y0); g.lineTo(xx, H); g.stroke();
    g.font = "600 12px -apple-system, system-ui, sans-serif"; g.textBaseline = "top"; g.fillStyle = col.ink;
    const label = `${WF.tap === "rx" ? "Rx" : "Tx"} ${WF.preview} Hz`;
    const lw = g.measureText(label).width;
    g.fillText(label, Math.min(W - lw - 4, xx + 6), y0 + 6);
  } else if (WF.hover != null) {
    // A mouse over the waterfall: where it points, before any click.
    const xx = x(WF.hover);
    g.strokeStyle = col.ink; g.globalAlpha = 0.6; g.lineWidth = 1; g.setLineDash([4, 3]);
    g.beginPath(); g.moveTo(xx, y0); g.lineTo(xx, H); g.stroke(); g.setLineDash([]); g.globalAlpha = 1;
    g.font = "600 12px -apple-system, system-ui, sans-serif"; g.textBaseline = "top"; g.fillStyle = col.ink;
    const label = `${WF.hover} Hz`;
    const lw = g.measureText(label).width;
    g.fillText(label, Math.min(W - lw - 4, xx + 6), y0 + 6);
  }
}

// Tap (or drag, then let go) on the waterfall: sets Rx, or Tx with "Tap: Tx". With a mouse, as
// in WSJT-X: click Rx, Shift-click Tx, Ctrl- (or Cmd-) click both.
(() => {
  const c = $("wfCanvas");
  const hzAt = (e) => { const r = c.getBoundingClientRect(); return clamp(Math.round((((e.clientX - r.left) / r.width) * WF.maxHz) / 5) * 5, 200, 2900); };
  c.addEventListener("pointerdown", (e) => { if (!S || S.scout?.locked) return; WF.preview = hzAt(e); drawWF(); });
  c.addEventListener("pointermove", (e) => {
    if (WF.preview != null) { WF.preview = hzAt(e); drawWF(); return; }
    if (e.pointerType === "mouse" && S) { const f = hzAt(e); if (f !== WF.hover) { WF.hover = f; drawWF(); } }
  });
  c.addEventListener("pointerup", (e) => {
    if (WF.preview == null) return;
    const f = hzAt(e); WF.preview = null; drawWF();
    if (S?.scout?.locked) return;
    if (e.ctrlKey || e.metaKey) { act("rxFreq", f); act("txFreq", f); }
    else act(e.shiftKey || WF.tap === "tx" ? "txFreq" : "rxFreq", f);
  });
  c.addEventListener("pointercancel", () => { WF.preview = null; drawWF(); });
  c.addEventListener("contextmenu", (e) => e.preventDefault());   // Ctrl-click on a Mac: both, not a menu
  c.addEventListener("pointerleave", () => { if (WF.preview != null || WF.hover != null) { WF.preview = null; WF.hover = null; drawWF(); } });
})();

// ---------------------------------------------------------------- maps

// You (home, your QSO's line, the station you're working) in a colour nothing else uses: other
// stations' QSOs are blue, so yours mustn't be.
const HUE = { toMe: "#e07c0a", cq: "#2fa866", other: "#3a86ff", mine: "#ff3ad8" };

/** Your QSO's line, home to them: a glow, the line, and white dashes flowing toward them. */
function myLine(layer, path) {
  L.polyline(path, { color: HUE.mine, opacity: 0.3, weight: 11, interactive: false }).addTo(layer);
  L.polyline(path, { color: HUE.mine, weight: 3.2, interactive: false }).addTo(layer);
  L.polyline(path, { color: "#fff", weight: 1.6, opacity: 0.9, dashArray: "4 12", lineCap: "round", className: "my-flow", interactive: false }).addTo(layer);
}
let MAPDATA = null, mapSig = "";
let mapSeq = 0;
/** "Loading…" or the error, under a map with nothing to draw yet. */
function mapStatus(failed) {
  const text = MAPDATA ? "" : failed ? "Couldn't load the map. Retrying…" : "Loading…";
  for (const el of [$("mapStatusD"), $("mapStatusF")]) { el.textContent = text; el.hidden = !text; }
}
async function loadMap() {
  const seq = ++mapSeq, privacy = S?.privacy, mapPage = page;
  let d;
  mapStatus(false);
  try { d = await getJSON("/api/map?all=" + (pref("mapAll", false) ? 1 : 0)); } catch { if (seq === mapSeq) { delete seen.map; mapStatus(true); } return; }
  if (seq !== mapSeq || S?.privacy !== privacy || page !== mapPage) return;
  mapStatus(false);
  if (fieldBatterySaver() && document.hidden) { delete seen.map; return; }
  // The same stations as last time: leave the markers be (no flicker, no work).
  const sig = JSON.stringify(d) + "|" + page;
  if (sig === mapSig) return;
  mapSig = sig; MAPDATA = d;
  mapStatus(false);
  if (page === "dash") drawDashMap();
  if (page === "map") drawFullMap();
}

/** Longitude moved by whole turns to within 180° of home, so lines and dots agree (no seam). */
function near(at, homeLon) {
  let lon = at[1];
  while (lon - homeLon > 180) lon -= 360;
  while (lon - homeLon < -180) lon += 360;
  return [at[0], lon];
}
/** The great circle from a to b. A short one, nearly straight on the map, is bowed a little
 *  toward the pole so it reads as a path; a long one curves by itself, and is drawn true (a bow
 *  there would move it off the real path, over land it doesn't cross). */
function arc(a, b, bow = 0.16, steps = 48) {
  const r = Math.PI / 180;
  const vec = (c) => [Math.cos(c[0] * r) * Math.cos(c[1] * r), Math.cos(c[0] * r) * Math.sin(c[1] * r), Math.sin(c[0] * r)];
  const p = vec(a), q = vec(b);
  const dot = clamp(p[0] * q[0] + p[1] * q[1] + p[2] * q[2], -1, 1);
  const omega = Math.acos(dot);
  let dLon = b[1] - a[1];
  if (dLon > 180) dLon -= 360; else if (dLon < -180) dLon += 360;
  const dLat = b[0] - a[0];
  const len = Math.hypot(dLon, dLat);
  let perp = len > 0 ? [-dLat / len, dLon / len] : [0, 0];
  const pole = a[0] + b[0] >= 0 ? 1 : -1;
  if (perp[1] * pole < 0) perp = [-perp[0], -perp[1]];
  // Full bow up to 20° of arc (about 1,400 mi), none from 60° (about 4,100 mi).
  const fade = clamp(1 - (omega / r - 20) / 40, 0, 1);
  const out = [];
  let prev = a[1];
  for (let i = 0; i <= steps; i++) {
    const t = i / steps;
    let v = p;
    if (omega > 1e-9) {
      const s0 = Math.sin((1 - t) * omega) / Math.sin(omega), s1 = Math.sin(t * omega) / Math.sin(omega);
      v = [s0 * p[0] + s1 * q[0], s0 * p[1] + s1 * q[1], s0 * p[2] + s1 * q[2]];
    }
    let lat = Math.atan2(v[2], Math.hypot(v[0], v[1])) / r;
    let lon = Math.atan2(v[1], v[0]) / r;
    while (lon - prev > 180) lon -= 360;
    while (lon - prev < -180) lon += 360;
    prev = lon;
    const k = Math.sin(Math.PI * t) * Math.min(len * bow, 6) * fade;
    out.push([clamp(lat + perp[1] * k, -85, 85), lon + perp[0] * k]);
  }
  return out;
}

const ESRI = "https://server.arcgisonline.com/ArcGIS/rest/services/";
/** The Dashboard map's look: Clean (dimmed imagery), Detailed (street map) or Political (coloured
 *  countries). Older versions kept a true/false "mapClean"; that reads as Clean/Detailed once. */
const MAP_STYLES = ["clean", "detailed", "political"];
function mapStyle() {
  const v = pref("mapStyle", null);
  if (MAP_STYLES.includes(v)) return v;
  const old = pref("mapClean", null);
  return old === false ? "detailed" : "clean";
}
function setMapStyle(v) {
  setPref("mapStyle", v);
  try { localStorage.removeItem("qs.mapClean"); } catch { /* ignore */ }
}

// Political: Natural Earth's 1:50m countries, state and province lines and label points (public
// domain, reduced: see vendor/LICENSE-naturalearth.txt), fetched the first time it's chosen and
// drawn here, so it works offline. Fills follow Natural Earth's 9-colour scheme, so no two
// neighbours match; both sets stay quiet enough for the station dots and lines on top.
const POLITICAL = {
  light: { fill: ["#f1d9a7", "#cfe3b4", "#f3cbbb", "#c9dbef", "#e4cfe5", "#f4e8ad", "#bfe1d9", "#ead3bd", "#d6d1ee"],
           border: "#5f6b7a", state: "#8a94a3", text: "#2f3742", halo: "rgba(255,255,255,.85)" },
  dark: { fill: ["#375c76", "#37765c", "#4e3776", "#763751", "#377476", "#374076", "#37763d", "#713776", "#764437"],
          border: "#d5dce6", state: "#aab3c0", text: "#eef2f7", halo: "rgba(6,12,22,.85)" },
};
let politicalLoad = null;
function loadPolitical() {
  if (!politicalLoad) politicalLoad = fetch("vendor/political.json").then((r) => { if (!r.ok) throw new Error(r.status); return r.json(); })
    .catch((e) => { politicalLoad = null; throw e; });
  return politicalLoad;
}
function politicalLayer(map, dark) {
  for (const [name, z] of [["political", 250], ["politicalLabels", 350]]) {
    if (!map.getPane(name)) {
      map.createPane(name).style.zIndex = z;
      map.getPane(name).style.pointerEvents = "none";
    }
  }
  const c = POLITICAL[dark ? "dark" : "light"];
  const renderer = L.canvas({ pane: "political", padding: 0.5 });
  const shapes = L.layerGroup();
  const labels = L.layerGroup();
  // [marker, rank, width]: names appear as the map zooms in, most important first, and only
  // where they fit without touching another name.
  const named = [];
  const showNames = () => {
    const z = map.getZoom(), size = map.getSize(), placed = [];
    for (const [m, rank, w] of named) {
      let on = rank <= z + 0.5;
      if (on) {
        const p = map.latLngToContainerPoint(m.getLatLng());
        const box = [p.x - w / 2 - 4, p.y - 8, p.x + w / 2 + 4, p.y + 8];
        on = box[2] > 0 && box[0] < size.x && box[3] > 0 && box[1] < size.y
          && !placed.some((b) => box[0] < b[2] && box[2] > b[0] && box[1] < b[3] && box[3] > b[1]);
        if (on) placed.push(box);
      }
      if (on && !labels.hasLayer(m)) labels.addLayer(m);
      else if (!on && labels.hasLayer(m)) labels.removeLayer(m);
    }
  };
  const group = L.layerGroup([shapes, labels]);
  group.getAttribution = () => "Made with Natural Earth";
  group.on("add", () => { map.on("zoomend moveend", showNames); showNames(); });
  group.on("remove", () => {
    map.off("zoomend moveend", showNames);
    map.removeLayer(renderer);
  });
  loadPolitical().then((geo) => {
    if (!map.hasLayer(group)) return;        // another style was chosen meanwhile
    // The map repeats east and west of the date line, so draw the land there too.
    const flip = (rings, d) => rings.map((r) => r.map(([x, y]) => [y, x + d]));
    for (const d of [-360, 0, 360]) {
      for (const k of geo.countries) {
        L.polygon(k.p.map((poly) => flip(poly, d)), { renderer, interactive: false, fillColor: c.fill[(k.c || 1) - 1] || c.fill[0],
          fillOpacity: 1, color: c.border, weight: 0.7, opacity: dark ? 0.55 : 0.75, smoothFactor: 0.6 }).addTo(shapes);
        const big = k.r <= 2.5;
        named.push([L.marker([k.at[0], k.at[1] + d], { pane: "politicalLabels", interactive: false, keyboard: false,
          icon: L.divIcon({ className: "pol-name" + (big ? " big" : ""), html: escapeHTML(k.n), iconSize: [0, 0] }) }),
          k.r || 9, k.n.length * (big ? 8.4 : 7.2)]);
      }
      L.polyline(geo.states.map((line) => line.map(([x, y]) => [y, x + d])), { renderer, interactive: false,
        color: c.state, weight: 0.6, opacity: dark ? 0.6 : 0.8, dashArray: "3 3" }).addTo(shapes);
    }
    named.sort((a, b) => a[1] - b[1]);
    const box = map.getContainer();
    box.style.setProperty("--pol-text", c.text);
    box.style.setProperty("--pol-halo", c.halo);
    showNames();
  }).catch(() => {});                       // offline before the first load: the plain ocean shows
  return group;
}

const ESRI_ATTR = "© Esri, HERE, Garmin, © OpenStreetMap contributors";
function tiles(map, style) {
  if (map._tiles) map.removeLayer(map._tiles);
  const dark = matchMedia("(prefers-color-scheme: dark)").matches;
  const layer = (path, o) => L.tileLayer(ESRI + path + "/MapServer/tile/{z}/{y}/{x}", Object.assign({ maxZoom: 16 }, o));
  map._tiles = style === "clean"
    ? layer("World_Imagery", { attribution: "Imagery © Esri" })
    : style === "political" ? politicalLayer(map, dark)
    : dark
      ? L.layerGroup([layer("Canvas/World_Dark_Gray_Base", { attribution: ESRI_ATTR }),
                      layer("Canvas/World_Dark_Gray_Reference")])
      : layer("World_Street_Map", { attribution: ESRI_ATTR });
  map._tiles.addTo(map);
  const box = map.getContainer();
  box.classList.toggle("clean", style === "clean");
  box.classList.toggle("political", style === "political");
}
function newMap(el) {
  const map = L.map(el, { worldCopyJump: false, minZoom: 1, maxZoom: 16, zoomSnap: 0.25, attributionControl: true });
  map.attributionControl.setPrefix(false);
  L.control.scale({ imperial: true, metric: false, position: "bottomright" }).addTo(map);   // as on the Mac map
  map.setView([39, -95], 2);
  map._layer = L.layerGroup().addTo(map);
  // Finger-sized tap areas for small dots, under every visible marker so a dot always gets its own tap.
  map.createPane("hits").style.zIndex = 390;
  return map;
}
const homeIcon = () => L.divIcon({ className: "", html: `<div class="m-home">${ICON.house}</div>`, iconSize: [22, 22], iconAnchor: [11, 11] });
const labelIcon = (text, color, bold) => L.divIcon({ className: "", html: `<span class="m-label${bold ? " bold" : ""}" style="background:${color}e6">${escapeHTML(text)}</span>`, iconSize: [0, 0], iconAnchor: [0, 0] });
function escapeHTML(s) { return String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c])); }

/** A station on the air: a dot (hollow if worked on this band, ringed if needed), a label for the
 *  ones that matter, and on tap what it sent and Call. */
function heardMarker(layer, s, at, big) {
  const color = s.isTarget ? HUE.mine : HUE[s.kind] || HUE.other;
  // Small, so a busy band stays readable; an invisible larger circle in the "hits" pane, under all
  // the dots, keeps the tap target finger-sized.
  const rad = s.isTarget ? 5 : big ? 4.6 : 3.7;
  const open = () => stationSheet({ call: s.call, info: s.info, message: s.message,
    listInfo: watchInfo(s), goalReason: S?.privacy ? "" : s.goalReason, goalGrid: S?.privacy ? "" : s.goalGrid,
    fresh: () => !!MAPDATA?.heard.some((row) => row.call === s.call && row.message === s.message &&
      row.goalReason === s.goalReason && row.goalGrid === s.goalGrid) });
  L.circleMarker(at, { pane: "hits", radius: Math.max(rad + 4, 9), stroke: false, fillOpacity: 0 }).on("click", open).addTo(layer);
  if (s.ringed) L.circleMarker(at, { radius: rad + 2.4, color: "#fff", weight: 1, opacity: 0.9, fill: false, interactive: false }).addTo(layer);
  L.circleMarker(at, { radius: rad, color, weight: 1.6, fillColor: color, fillOpacity: s.workedBand ? 0 : 1 }).on("click", open).addTo(layer);
  if (s.labelled) L.marker(at, { icon: labelIcon(s.call, color, s.isTarget), interactive: false, keyboard: false }).addTo(layer);
}

let dashMap = null, dashFramed = null, programmatic = false;
function renderAutoZoom() {
  const on = pref("autoZoom", true);
  for (const button of [$("topZoom"), $("autoZoom")]) {
    button.classList.toggle("on", on);
    button.setAttribute("aria-pressed", String(on));
  }
}
function ensureDashMap() {
  if (dashMap) return;
  dashMap = newMap($("dMap"));
  tiles(dashMap, mapStyle());
  const off = () => { if (!programmatic && pref("autoZoom", true)) { setPref("autoZoom", false); renderAutoZoom(); } };
  dashMap.on("dragstart", off);
  dashMap.on("zoomstart", off);
  dashMap.on("moveend", () => (programmatic = false));
  renderDashLegend();
}
$("topZoom").addEventListener("click", () => $("autoZoom").click());
$("autoZoom").addEventListener("click", () => {
  const on = !pref("autoZoom", true);
  setPref("autoZoom", on);
  renderAutoZoom();
  if (on) { dashFramed = null; drawDashMap(); }
});
/** A small segmented control for a map legend (built with segment(), so it has aria-pressed). */
function mapSeg(items, current, onPick, label) {
  const el = h("span", { class: "seg seg-small" });
  segment(el, items, current, onPick, false, label);
  return el;
}
function renderDashLegend() {
  const style = mapStyle(), qsos = pref("mapQSOs", true);
  $("dLegend").replaceChildren(
    mapSeg([["clean", "Clean"], ["detailed", "Detailed"], ["political", "Political"]], style, (v) => { setMapStyle(v); tiles(dashMap, v); renderDashLegend(); }, "Map style"),
    h("span", { class: "key" }, h("i", { class: "line", style: "display:inline-block;width:14px;height:3px;border-radius:2px;background:" + HUE.mine }), "Your QSO"),
    h("span", { class: "key" }, h("i", { style: "background:" + HUE.toMe }), "Calling you"),
    h("span", { class: "key" }, h("i", { style: "background:" + HUE.cq }), "CQ"),
    h("label", { class: "check" }, h("input", { type: "checkbox", checked: qsos, onchange: (e) => { setPref("mapQSOs", e.target.checked); drawDashMap(); } }),
      h("i", { class: "line", style: "display:inline-block;width:14px;height:3px;border-radius:2px;background:" + HUE.other }), "QSOs"),
    h("span", { class: "key" }, h("i", { style: "background:" + HUE.other }), "In a QSO"),
    h("span", { class: "key" }, h("i", { class: "sq" }), "Worked today"));
}

/** The map's stations with DX only applied (the station you're working and callers stay). */
function mapView() {
  if (!dxOn()) return MAPDATA;
  return Object.assign({}, MAPDATA, { heard: MAPDATA.heard.filter(dxKeep), others: MAPDATA.others.filter((q) => q.dx) });
}

function drawDashMap() {
  if (!dashMap || !MAPDATA) return;
  const d = mapView(), layer = dashMap._layer;
  layer.clearLayers();
  const homeLon = d.home ? d.home.at[1] : 0;
  const N = (at) => near(at, homeLon);
  const target = d.target ? Object.assign({}, d.target, { at: N(d.target.at) }) : null;
  if (pref("mapQSOs", true)) {
    const heardCalls = new Set(d.heard.map((s) => s.call));
    for (const q of d.others) {
      const a = N(q.aAt), b = N(q.bAt);
      L.polyline(arc(a, b, 0.12, 40), { color: HUE.other, opacity: 0.55, weight: 1.3, interactive: false }).addTo(layer);
      if (!q.bHeard && !heardCalls.has(q.b) && (!target || target.call !== q.b))
        L.circleMarker(b, { radius: 3.2, color: HUE.other, weight: 1.3, opacity: 0.9, fill: false, dashArray: q.bExact ? null : "2 2" })
          .on("click", () => stationSheet({ call: q.b, info: `${q.b} · working ${q.a}` + (q.bExact ? "" : " · placed by country (grid not heard)"), message: q.message }))
          .addTo(layer);
    }
  }
  if (d.home) {
    for (const s of d.heard) if (s.kind === "toMe" && !s.isTarget)
      L.polyline(arc(N(s.at), d.home.at), { color: HUE.toMe, opacity: 0.85, weight: 1.6, dashArray: "5 4", interactive: false }).addTo(layer);
    if (target) {
      myLine(layer, arc(d.home.at, target.at));
    }
  }
  for (const p of d.pins) {
    L.marker(N(p.at), { icon: L.divIcon({ className: "", html: '<div class="m-pin"></div>', iconSize: [7, 7], iconAnchor: [3.5, 3.5] }) })
      .on("click", () => sheet({ title: p.call, text: p.info })).addTo(layer);
  }
  for (const s of d.heard) heardMarker(layer, s, N(s.at), false);
  if (target && !d.heard.some((s) => s.call === target.call))
    L.marker(target.at, { icon: labelIcon(target.call, HUE.mine, true), interactive: false }).addTo(layer);
  if (d.home) L.marker(d.home.at, { icon: homeIcon(), interactive: false }).addTo(layer);
  autoFrame(d, target, N);
}

/** Auto zoom: working someone, just you, them and the line between; otherwise everyone heard. */
function autoFrame(d, target, N) {
  if (!pref("autoZoom", true) || !d.home) return;
  const home = d.home.at;
  let lat, lon, dLat, dLon;
  if (target) {
    // The line as drawn: a long path bulges well past its two ends.
    const path = arc(home, target.at);
    const lats = path.map((p) => p[0]), lons = path.map((p) => p[1]);
    const la0 = Math.min(...lats), la1 = Math.max(...lats), lo0 = Math.min(...lons), lo1 = Math.max(...lons);
    dLat = Math.min(140, Math.max(9, (la1 - la0) * 1.2 + 5));
    dLon = Math.min(340, Math.max(14, (lo1 - lo0) * 1.15 + 8));
    lat = clamp((la0 + la1) / 2, -60, 70); lon = (lo0 + lo1) / 2;
  } else {
    const pts = [home, ...d.heard.map((s) => N(s.at))];
    const lats = pts.map((p) => p[0]), lons = pts.map((p) => p[1]);
    const la0 = Math.min(...lats), la1 = Math.max(...lats), lo0 = Math.min(...lons), lo1 = Math.max(...lons);
    dLat = Math.min(140, Math.max(20, (la1 - la0) * 1.3 + 8));
    dLon = Math.min(340, Math.max(30, (lo1 - lo0) * 1.3 + 10));
    lat = clamp((la0 + la1) / 2, -60, 70); lon = (lo0 + lo1) / 2;
  }
  const key = target ? target.call : "";
  const f = dashFramed;
  if (f && f.key === key && Math.abs(f.lat - lat) < f.dLat * 0.15 && Math.abs(f.lon - lon) < f.dLon * 0.15
      && Math.abs(f.dLat - dLat) < f.dLat * 0.25 && Math.abs(f.dLon - dLon) < f.dLon * 0.25) return;
  dashFramed = { key, lat, lon, dLat, dLon };
  programmatic = true;
  dashMap.fitBounds([[lat - dLat / 2, lon - dLon / 2], [lat + dLat / 2, lon + dLon / 2]], { animate: !!f && !fieldBatterySaver(), padding: [6, 6] });
  setTimeout(() => (programmatic = false), 900);
}

let fullMap = null;
function ensureFullMap() {
  if (fullMap) return;
  fullMap = newMap($("fMap"));
  tiles(fullMap, "detailed");
  fullMap._grids = L.layerGroup().addTo(fullMap);
  fullMap._framed = false;
  renderFullLegend();
}
function renderFullLegend() {
  const all = pref("mapAll", false), band = MAPDATA ? MAPDATA.band : (S ? S.band : "");
  $("fLegend").replaceChildren(
    mapSeg([[false, `Grids on ${band}`], [true, "All bands"]], all, (v) => { setPref("mapAll", v); renderFullLegend(); loadMap(); }, "Grids shown"),
    h("span", { class: "key" }, h("i", { class: "line", style: "display:inline-block;width:14px;height:3px;border-radius:2px;background:" + HUE.mine }), "Your QSO"),
    h("span", { class: "key" }, h("i", { style: "background:" + HUE.toMe }), "Calling you"),
    h("span", { class: "key" }, h("i", { style: "background:" + HUE.cq }), "CQ"),
    h("span", { class: "key" }, h("i", { style: "background:" + HUE.other }), "In a QSO"),
    h("span", { text: `Hollow: worked on ${band}. Ringed: needed. Shaded squares: grids worked.` }));
}
function drawFullMap() {
  if (!fullMap || !MAPDATA) return;
  const d = mapView(), layer = fullMap._layer, grids = fullMap._grids;
  layer.clearLayers(); grids.clearLayers();
  const homeLon = d.home ? d.home.at[1] : 0;
  const N = (at) => near(at, homeLon);
  const acc = css("--accent") || "#0a84ff";
  for (const g of d.grids) {
    const A = g.charCodeAt(0) - 65, B = g.charCodeAt(1) - 65, c = +g[2], e = +g[3];
    const lon0 = A * 20 - 180 + c * 2, lat0 = B * 10 - 90 + e;
    const [, lo] = N([lat0 + 0.5, lon0 + 1]);
    const lon = lo - 1;
    L.rectangle([[lat0, lon], [lat0 + 1, lon + 2]], { color: acc, weight: 0.5, opacity: 0.5, fillColor: acc, fillOpacity: 0.22, interactive: false }).addTo(grids);
  }
  const target = d.heard.find((s) => s.isTarget);
  if (d.home && target) myLine(layer, arc(d.home.at, N(target.at)));
  for (const s of d.heard) heardMarker(layer, Object.assign({}, s, { labelled: false, isTarget: false }), N(s.at), true);
  if (d.home) L.marker(d.home.at, { icon: homeIcon(), interactive: false }).addTo(layer);
  if (!fullMap._framed && d.home && !d.heard.length) {
    // Nobody heard yet: around home, not zoomed into its grid square; framed once some are.
    if (!fullMap._homed) { fullMap._homed = true; fullMap.setView(d.home.at, 3); }
  } else if (!fullMap._framed && d.home) {
    fullMap._framed = true;
    const pts = [d.home.at, ...d.heard.map((s) => N(s.at))];
    const b = L.latLngBounds(pts.map((p) => L.latLng(p[0], p[1])));
    fullMap.fitBounds(b.pad(0.25), { maxZoom: 6, animate: !fieldBatterySaver() });
  }
  renderFullLegend();
}

// ---------------------------------------------------------------- Band Activity

let DECODES = null, decodeRequest = 0, bandRefresh;
// The usual 1 s poll can miss the entire native pass. Request state just
// after the expected cutoff and while a preview is waiting for the merge.
function scheduleBandRefresh() {
  clearTimeout(bandRefresh);
  if (S.privacy || S.mode.name === "FT2" || S.scout?.locked || rxLocked() ||
      document.hidden || fieldBatterySaver()) return;
  const now = Date.now();
  const phase = ((now + clockOffset) / 1000) % S.mode.period;
  // Also refresh just after the early pass, which takes a few milliseconds.
  const early = S.mode.earlyAt != null ? S.mode.earlyAt + 0.16 - phase : -1;
  const until = early > 0 && early <= 1 ? early : S.mode.decodeAt + 0.16 - phase;
  if (until > 1 || (until < -0.25 && !S.versions.preview)) return;
  const delay = Math.max(1000 * until, reqStart + 200 - now, 50);
  if (phase + delay / 1000 >= S.mode.period) return;
  bandRefresh = setTimeout(() => {
    if (page === "band" && !document.hidden && !fieldBatterySaver()) refreshState();
  }, delay);
}
function clearBandDecodes() {
  ++decodeRequest;
  DECODES = null;
  delete seen.decodes;
  for (const id of ["decAll", "decRx"]) {
    $(id).replaceChildren();
    $(id)._sig = null;
  }
}
async function loadDecodes() {
  const request = ++decodeRequest;
  try {
    const data = await getJSON("/api/decodes");
    if (request !== decodeRequest) return;
    DECODES = data;
    renderDecodes();
  } catch { if (request === decodeRequest) delete seen.decodes; }
}

function modeControls(el, locked) {
  const options = S.modes.map((m) => [m, m === "FT2" ? "FT2 (experimental)" : m,
    m === "FT2" ? "Use experimental FT2. Check the dial in Band Activity." : `Use ${m} for contacts`]);
  segment(el, options, S.mode.name, (v) => act("mode", v), locked, "Mode");
}

$("superHound").addEventListener("click", () => {
  if (!S.local) return;
  if (S.superHound?.enabled) return act("superHoundDisable");
  if (!S.superHound?.available) return;
  return act("superHoundEnable", S.receiveDialHz, {
    title: "Enable Super Hound?",
    text: `Listen on ${dialLabel(S.receiveDialHz)}. A deliberate Call from a local SuperFox decode starts one FT8 contact on the selected Tx offset. SuperFox call signs are unverified.`,
    ok: "Enable Super Hound",
  });
});

let externalDecodes = null, externalDecodeRequest = 0;
$("externalDecodes").addEventListener("toggle", () => {
  if ($("externalDecodes").open) fetchForPage();
});

function clearExternalDecodes() {
  externalDecodeRequest++;
  delete seen.externalDecodes;
  externalDecodes = null;
  const el = $("externalDecodeRows");
  el.replaceChildren();
  el._sig = null;
}

async function loadExternalDecodes() {
  const request = ++externalDecodeRequest;
  try {
    const data = await getJSON("/api/externalDecodes");
    if (request !== externalDecodeRequest) return;
    externalDecodes = data;
  } catch {
    if (request !== externalDecodeRequest) return;
    delete seen.externalDecodes;
    externalDecodes = null;
  }
  renderExternalDecodes();
}

function renderExternalDecodes() {
  const el = $("externalDecodeRows");
  if (S.privacy && externalDecodes) externalDecodes.rows = [];
  const data = externalDecodes;
  const sh = S.superHound;
  const candidates = new Map(sh?.candidates || []);
  const verification = new Map((sh?.candidates || []).map(([id, , status]) => [id, status]));
  $("superHound").textContent = sh?.enabled ? "Stop Super Hound" : "Enable Super Hound";
  $("superHound").disabled = !S.local || (!sh?.enabled && !sh?.available);
  $("superHoundStatus").textContent = sh?.working ? S.contact.step
    : sh?.enabled ? "Pick a local decode to call. Verify checks a single transmission with DXVerify."
    : !S.local ? "Enable Super Hound from the station computer."
    : "Tune to the DXpedition dial in FT8 and select your Tx offset before enabling.";
  const hint = S.privacy ? "Decodes are hidden in Privacy mode."
    : !data ? "Loading receiver status…"
      : data.port ? `In WS or WSJT-X Improved, set the UDP server to 127.0.0.1:${data.port} and select FT2.`
        : "Optional external receivers use QSOSTUDIO_WSJTX_UDP_PORT for FT2 and QSOSTUDIO_SUPERFOX_ALL for WSJT-X SuperFox.";
  const sfAudio = !S.privacy && data?.sfrxEnabled
    ? data.sfrxFailed ? "The optional WSJT-X sfrx helper failed or the decoder is busy."
      : sh?.enabled ? "Local SuperFox listens in even FT8 periods near 750 Hz." : "Native SuperFox reception runs while idle in FT8." : "";
  $("externalDecodeHint").textContent = join(sfAudio, !S.privacy && data?.superFoxRxEnabled ? "SuperFox from WSJT-X ALL.TXT." : "",
    !S.privacy && !data?.port && (data?.superFoxRxEnabled || sh?.enabled) ? "" : hint);
  const rows = data?.rows || [];
  const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 60;
  const sig = JSON.stringify([S.versions.externalDecodes, rows.length, rows.at(-1), S.privacy, data?.port, data?.superFoxRxEnabled, sh?.enabled, sh?.candidates]);
  if (fill(el, sig, () => {
    if (!rows.length) return !S.privacy && (sh?.enabled || data?.port || data?.superFoxRxEnabled || data?.sfrxEnabled)
      ? h("div", { class: "empty", text: "Waiting for decodes." }) : [];
    const out = [];
    let last = "";
    for (const r of rows) {
      const utc = new Date(r.utcMs).toISOString().slice(11, 23);
      const dial = r.dialHz == null ? "" : `${(r.dialHz / 1e6).toFixed(3)} MHz`;
      const status = verification.get(r.superHoundCandidate);
      const proof = ({verified:"Verified frame", invalid:"Invalid code", checking:"Checking…", unavailable:"Verification unavailable"})[status];
      const group = join(utc + " UTC", r.mode, dial, r.source, r.offAir ? "WAV playback" : "",
        r.mode === "SuperFox" ? proof || "Unverified" : "");
      if (last !== group) {
        last = group;
        out.push(h("div", { class: "dsep", text: group }));
      }
      const call = candidates.get(r.superHoundCandidate);
      out.push(h("div", { class: "dline" },
        h("span", { class: "n snr", text: signed(r.snr), title: "Signal-to-noise ratio (dB)" }),
        h("span", { class: "n dt", text: r.dt == null ? "" : r.dt.toFixed(1), title: "Time offset (s)" }),
        h("span", { class: "n df", text: r.freq, title: "Audio offset (Hz)" }),
        h("span", { class: "bar" }),
        h("span", { class: "m", text: r.message }),
        call && status === "available" ? h("button", { type: "button", class: "btn small",
          onclick: () => act("verifyFox", r.superHoundCandidate, {
            title: "Check this SuperFox transmission?", ok: "Verify",
            text: "DXVerify (9dx.cc) will receive the Fox call sign, UTC time and the verification code from this frame."
          }) }, "Verify") : null,
        call ? h("button", { type: "button", class: "btn small", disabled: status === "checking" || status === "invalid",
          onclick: () => act("superHoundCall", r.superHoundCandidate) }, `Call ${call}`)
          : r.lowConfidence ? h("span", { class: "ctry", text: "Low confidence" }) : null));
    }
    return out;
  }) && atBottom) el.scrollTop = el.scrollHeight;
}

function renderBand() {
  const s = S, wspr = rxLocked(), can = !s.scout?.locked && !wspr && !s.superHound?.enabled;
  renderNotices($("bNotices"));
  const lock = !can || s.followingWSJTX;
  modeControls($("bMode"), lock);
  if (s.superHound?.enabled) $("externalDecodes").open = true;
  bandSelect($("bBand"), lock);
  $("bBandHint").textContent = s.superHound?.enabled ? "Super Hound stays on the current dial" : wspr ? `${rxSession().name} controls the receive dial` : s.scout?.locked ? "Band Scout controls receive sampling"
    : s.followingWSJTX ? "Following WSJT-X's band and mode"
    : s.mode.name === "FT2" && !s.ft2DialReady ? "Select a preset or set a custom FT2 dial." : "";
  $("ft2Dial").hidden = s.mode.name !== "FT2" || !s.local;
  $("ft2Dial").disabled = lock || s.running || s.transmitting || s.tuning || s.tuner?.busy;
  stepper($("bTx"), "Tx", s.txFreq, "txFreq", !can);
  stepper($("bRx"), "Rx", s.rxFreq, "rxFreq", !can);
  $("bClear").disabled = !can;
  tuneButtons($("tuneBtn"), $("autotuneBtn"), can);
  $("tuneHint").textContent = s.superHound?.enabled ? "Stop Super Hound before tuning." : wspr ? `Stop ${rxLockName()} to restore station controls.`
    : s.scout?.locked ? "Finish Band Scout before tuning." : !s.connected ? "Connect the radio before tuning."
    : s.tuner.busy || s.tuner.starting ? "Wait for the antenna tuner to finish."
    : s.transmitting && !s.tuning ? "Wait for the transmission to finish before tuning." : s.tuning
    ? `Transmitting a steady tone at ${s.txFreq} Hz · stops by itself in ${Math.floor(s.tuneLeft / 60)}:${String(s.tuneLeft % 60).padStart(2, "0")}`
    : (s.running ? "Stops the automation first. " : "") + "Tune: a steady tone for adjusting power, 2 minutes at most." + (s.tuner.supported ? " Antenna tuner: the radio's automatic tuner." : " Monitor SWR on the radio.");
  const pane = pref("pane", "all");
  segment($("paneSeg"), [["all", "Band Activity"], ["rx", "Rx frequency"]], pane, (v) => { setPref("pane", v); renderBand(); }, false, "Band Activity pane");
  $("p-band").querySelector(".panes").className = "panes show-" + pane;
  if (DECODES) renderDecodes();
  renderExternalDecodes();
}
/** Tune and Antenna tuner, on the Dashboard and the Band page alike. */
function tuneButtons(tb, ab, can) {
  const s = S;
  tb.textContent = s.tuning ? "Stop tuning" : "Tune";
  tb.title = s.tuning ? "Stop transmitting the tuning tone" : "Transmit a steady tone for up to two minutes";
  tb.classList.toggle("danger", s.tuning);
  tb.disabled = !can || !s.connected || (!s.tuning && (s.transmitting || s.tuner.busy || s.tuner.starting));
  ab.hidden = !s.tuner.supported;
  ab.title = "Start the antenna tuner. The radio will transmit briefly.";
  ab.disabled = !s.tuner.supported || !can || !s.connected || s.transmitting || s.tuning || s.tuner.busy || s.tuner.starting;
  ab.textContent = s.tuner.busy ? "Tuning…" : s.tuner.starting ? "Starting…" : "Antenna tuner";
}
const tuneClick = () => S && (S.tuning ? act("tune", "0")
  : act("tune", "1", { title: "Transmit a steady tone?", text: `Tune keys the radio with a tone at ${S.txFreq} Hz for up to 2 minutes.`, ok: "Tune", cls: "danger" }));
const atuClick = () => act("autotune", null, { title: "Start the radio's antenna tuner?", text: "The radio transmits briefly while it tunes. The result and SWR show at the top.", ok: "Start tuner" });
$("tuneBtn").addEventListener("click", tuneClick);
$("dashTune").addEventListener("click", tuneClick);
$("autotuneBtn").addEventListener("click", atuClick);
$("dashAtu").addEventListener("click", atuClick);
$("bClear").addEventListener("click", () => act("clearSpot"));
$("clearSpot").addEventListener("click", () => act("clearSpot"));
$("goBtn").addEventListener("click", () => {
  if (!S) return;
  if (S.running) act("stop"); else if (S.manual) act("callCQ"); else act("start");
});
$("haltBtn").addEventListener("click", () => act("halt"));
$("topHalt").addEventListener("click", () => act("halt"));
$("topSkip").addEventListener("click", () => S && S.qsoCall && act("skip", S.qsoCall));

// Keyboard shortcuts (⌘ on a Mac, Ctrl elsewhere):
// ⌘↩ Start / Stop / Call CQ · ⌘. Halt Tx · ⇧⌘M Manual · ⇧⌘K Skip · ⇧⌘F clear frequency · ⇧⌘P Privacy
const MAC = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
document.addEventListener("keydown", (e) => {
  if (!S || e.repeat || e.altKey || !(MAC ? e.metaKey : e.ctrlKey)) return;
  const k = e.key.toLowerCase();
  let done = true;
  if (k === "." && !e.shiftKey) act("halt");
  // Privacy mode also ends WSPR, SSTV and JS8, which pause the other shortcuts.
  else if (k === "p" && e.shiftKey && S.local && !S.privacy && rxLocked() && !sheetDone) act("set", "privacyMode=1");
  else if (sheetDone || S.swrAlert || S.scout?.locked || rxLocked() || e.target.closest?.("input, select, textarea, form, [contenteditable]")) return;
  else if (k === "enter" && !e.shiftKey) {
    if (S.running) act("stop"); else if (S.canStart) act(S.manual ? "callCQ" : "start"); else toast(S.startWhy || "Can't start yet");
  } else if (e.shiftKey && k === "m") act("manual", S.manual ? "0" : "1");
  else if (e.shiftKey && k === "k") { if (S.running && S.qsoCall) act("skip", S.qsoCall); }
  else if (e.shiftKey && k === "f") act("clearSpot");
  else if (S.local && e.shiftKey && k === "p") act("set", `privacyMode=${S.privacy ? 0 : 1}`);
  else done = false;
  if (done) e.preventDefault();
});
const KEYS = MAC ? { go: "⌘↩", halt: "⌘." } : { go: "Ctrl+Enter", halt: "Ctrl+." };
$("haltBtn").title = $("topHalt").title = `Stop operating and interrupt transmission immediately (${KEYS.halt})`;
$("topSkip").title = `Skip the current contact (${MAC ? "⇧⌘K" : "Ctrl+Shift+K"})`;
$("clearSpot").title = $("bClear").title = `Move Tx to a clear frequency (${MAC ? "⇧⌘F" : "Ctrl+Shift+F"})`;
$("autoZoom").title = $("topZoom").title;
$("bandSel").addEventListener("change", (e) => e.target.value && act("band", e.target.value));
$("bBand").addEventListener("change", (e) => e.target.value && act("band", e.target.value));
$("ft2Dial").addEventListener("click", async () => {
  const dial = h("input", { type: "number", min: "1", step: "1", value: S.receiveDialHz || "", "aria-label": "FT2 dial in Hz" });
  const result = await sheet({
    title: "Custom FT2 dial",
    text: "Enter the USB dial in Hz for your local band plan.",
    content: dial,
    actions: [{ value: "set", label: "Set dial", cls: "primary" }],
  });
  if (result === "set" && dial.value) await act("ft2Dial", dial.value);
});

function renderDecodes() {
  if (!DECODES || !S) return;
  const rx = S.rxFreq, q = S.qsoCall;
  const isRx = (r) => Math.abs(r.freq - rx) <= 10 || r.kind === "toMe" || r.kind === "mine" || (q && r.call === q);
  // Late batches are merged in frequency order, so the newest ID can be anywhere in the preview.
  const rows = DECODES.rows.some((r) => r.preview && r.id === S.versions.preview)
    ? DECODES.rows : DECODES.rows.filter((r) => !r.preview);
  const all = rows.filter((r) => r.kind !== "mine" && dxKeep(r) && callMatch(r.call, r.message));
  const rxs = rows.filter(isRx);
  $("allCount").textContent = `${all.length} lines`;
  $("rxCount").textContent = `${rx} Hz ±10`;
  decodeList($("decAll"), all, callQ ? `Nothing heard with “${callQ}” yet. It shows here when heard.` : "Decodes appear here at the end of each period.");
  decodeList($("decRx"), rxs, "Decodes on your Rx frequency, calls to you and your own transmissions appear here.");
}
function decodeList(el, rows, emptyText) {
  const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 60;
  const sig = rows.length + "|" + (rows.length ? rows[rows.length - 1].id : "") + "|" + S.privacy + "|" + emptyText;
  if (!fill(el, sig, () => {
    if (!rows.length) return h("div", { class: "empty", style: "font-family:inherit", text: emptyText });
    const out = [];
    let lastSlot = null;
    for (const r of rows) {
      if (r.slot !== lastSlot) {
        lastSlot = r.slot;
        const status = r.early ? " · Early · receiving" : r.preview && !r.late ? " · Preview · decoding" : "";
        out.push(h("div", { class: "dsep", text: `${r.utc.slice(0, 2)}:${r.utc.slice(2, 4)}:${r.utc.slice(4, 6)} · ${r.band} ${r.mode}${status}` }));
      }
      const bold = r.kind === "toMe" || r.kind === "mine";
      out.push(h("div", {
        class: "dline " + (r.kind === "toMe" || r.kind === "mine" ? r.kind : "") + (r.canCall ? " tappable" : ""),
        onclick: r.canCall ? () => stationSheet({ call: r.call, id: r.id, message: r.message, freq: r.freq, info: join(r.snr != null ? signed(r.snr) + " dB" : "", r.freq + " Hz", r.country) }) : null,
      },
        h("span", { class: "n snr", text: r.snr == null ? "Tx" : signed(r.snr) }),
        h("span", { class: "n dt", text: r.dt == null ? "" : r.dt.toFixed(1) }),
        h("span", { class: "n df", text: r.freq }),
        h("span", { class: "bar", style: "background:" + (HUE[r.kind] || HUE.other) }),
        h("span", { class: "m" + (bold ? " b" : "") + (r.workedBand && r.kind === "cq" ? " worked" : ""), text: r.message }),
        r.late ? h("span", { class: "badge", text: "Deep", title: "Late decode · read-only" }) : null,
        r.newCountry || r.newCountryBand ? h("span", { class: "badge " + (r.newCountry ? "NEW" : "BAND"), text: r.newCountry ? "NEW" : "BAND" }) : null,
        h("span", { class: "ctry", text: r.country })));
    }
    return out;
  })) return;
  if (atBottom || !el._scrolled) { el.scrollTop = el.scrollHeight; el._scrolled = true; }
}

// ---------------------------------------------------------------- Goals

const GOAL_TYPES = { call: "Call watch", entity: "Entity", grid: "Grid square", newGrid: "New grid squares", newEntity: "New entity" };
const newGoalType = (kind) => kind === "newGrid" || kind === "newEntity";
const matchingCQs = (count) => `${count} matching CQ${count === 1 ? "" : "s"}`;
const goalRowsKey = () => JSON.stringify([S.versions.rows, S.versions.goals, S.privacy, S.goal?.id]);
const goalsKey = () => JSON.stringify([goalRowsKey(), S.versions.log, S.versions.settings, S.goal, S.running, S.band, S.mode.name]);
let GOALS = null, goalsLoadSeq = 0, goalLoadError = false;
let goalDraft = null, goalMutation = false, goalNeedsReload = false;

function clearPrivateGoalState() {
  if (sheetDone) closeSheet(false);
  goalsLoadSeq++;
  GOALS = null;
  ROSTER = null;
  rosterPath = null;
  $("pathRosterNotice").hidden = true;
  $("pathRosterNotice").replaceChildren();
  delete $("pathRosterNotice")._sig;
  MAPDATA = null;
  mapSig = "";
  delete seen.goals;
  delete seen.roster;
  delete seen.map;
  $("rList").replaceChildren();
  $("rList")._sig = null;
  $("rCaption").textContent = "";
  ["qList", "cBody", "qCount", "goalCurrent", "goalSaved"].forEach((id) => {
    $(id).replaceChildren();
    $(id)._sig = null;
  });
  renderDashGoal(null);
  dashMap?._layer.clearLayers();
  fullMap?._layer.clearLayers();
  fullMap?._grids.clearLayers();
  closeGoalEditor();
  if (S.privacy) $("toast").hidden = true;
}

async function loadGoals() {
  const seq = ++goalsLoadSeq;
  const key = goalsKey();
  try {
    const data = await getJSON("/api/goals");
    if (seq !== goalsLoadSeq || page !== "goals" || key !== goalsKey() || data.privacy !== S.privacy) return;
    GOALS = data;
    goalNeedsReload = false;
    goalLoadError = false;
    if (goalDraft && !goalDraft.revision) goalDraft.revision = data.revision;
  } catch {
    if (seq !== goalsLoadSeq || page !== "goals") return;
    delete seen.goals;
    goalLoadError = true;
  }
  renderGoals();
}

const goalButton = (label, onclick, disabled = false, style = "") =>
  h("button", { type: "button", class: `btn small ${style}`, disabled, onclick }, label);
const goalBusy = () => !GOALS || GOALS.busy || GOALS.readOnly || goalLoadError || goalMutation ||
  goalNeedsReload || S.privacy || S.swrAlert || !$("offline").hidden;
const goalsPart = (label) => h("h2", { class: "goal-section-label", text: label });

function goalActions(item, busy) {
  return [
    goalButton("Edit", () => openGoalEditor(item), busy || !!goalDraft),
    GOALS.local && item.id !== GOALS.selectedId && item.kind === "call" && item.completion === "watch"
      ? goalButton(item.pinned ? "Unpin" : "Pin watchlist", () => changeGoal("goalPin", item.id, { enabled: !item.pinned }), busy || (!item.available && !item.pinned)) : null,
    GOALS.local && newGoalType(item.kind) ? goalButton("Start over", () => confirmGoal(
      "Start over?", "This uses the current log to set a new baseline.", "Start over", "goalRestart", item.id), busy || !item.available) : null,
    GOALS.local ? goalButton("Delete", () => confirmGoal(
      "Delete goal?", "This removes the saved goal.", "Delete goal", "goalDelete", item.id), busy) : null,
  ];
}

function renderGoals() {
  if (!S) return;
  const data = GOALS;
  const busy = goalBusy();
  const ready = !S.privacy && !!data;
  const active = ready ? data.items.find((item) => item.id === data.selectedId) : null;
  const live = active && S.goal?.id === active.id ? S.goal : null;
  fill($("goalCurrent"), JSON.stringify([data, busy, live, S.privacy, goalLoadError, !!goalDraft]), () => {
    if (S.privacy) return goalNotice("Goals are hidden while Privacy mode is on.");
    if (!data) return goalNotice(goalLoadError ? "Couldn't load goals. Retrying…" : "Loading goals…");
    const cards = [];
    if (data.error) cards.push(goalNotice(data.error));
    if (!data.stationReady) cards.push(goalNotice("Set your station call and grid in Settings to save goals."));
    if (goalLoadError) cards.push(goalNotice("Couldn't refresh goals. Retrying…"));
    else if (data.busy || goalMutation) cards.push(goalNotice("Updating goals…"));
    if (!active) {
      cards.push(h("div", { class: "panel goal-card goal-current" },
        goalsPart("Active goal"),
        h("h3", { text: "No active goal" }),
        h("div", { class: "goal-meta", text: "Watch for a call, entity or grid as stations come in." }),
        h("div", { class: "goal-actions" }, goalButton("New goal", () => openGoalEditor(), !data.stationReady || busy || !!goalDraft, "primary"))));
    } else {
      cards.push(h("div", { class: "panel goal-card goal-current" },
        goalsPart("Active goal"),
        h("div", { class: "goal-card-head" }, h("h3", { text: active.label }),
          h("span", { class: "badge goal-badge", text: data.prefer ? "Answer first" : "Watch" })),
        goalScope(active),
        h("div", { class: "goal-meta", text: join(live?.status || active.status, live?.progress || active.progress, matchingCQs(live?.matches ?? active.matches)) }),
        live?.notice ? h("div", { class: "goal-notice", text: live.notice }) : null,
        h("div", { class: "goal-actions" },
          goalButton("View path", () => openPropagation("station", active)),
          goalButton("Scout bands", () => openPropagation("scout", active)),
          goalButton("Pause", () => changeGoal("goalPause", active.id), busy),
          data.local ? goalButton(data.prefer ? "Return to Watch" : "Answer first",
            () => changeGoal("goalPreference", active.id, { enabled: !data.prefer }), busy || (!data.prefer && !data.canPrefer)) : null,
          ...goalActions(active, busy),
          goalButton("New goal", () => openGoalEditor(), !data.stationReady || busy || !!goalDraft, "primary")),
        h("div", { class: "goal-meta", text: !data.local
          ? "Use the station computer to turn on Answer first."
          : !data.prefer && !data.canPrefer
            ? "To answer a goal's stations first, connect the radio and select Automatic and Answer while idle on a matching band and mode. The goal must be available and incomplete."
            : "Answer ranks eligible CQs by new country, then goal match, then the usual score. Completion restores normal priority. Pause keeps the session running." })));
    }
    if (data.local) cards.push(h("div", { class: "goal-meta", text: "To follow several groups, create an ongoing call goal and choose Save as watchlist. Pinned lists highlight calls independently. Only the active goal can notify or affect Answer." }));
    return cards;
  });
  fill($("goalSaved"), JSON.stringify([data?.items, data?.selectedId, data?.local, busy, ready, !!goalDraft]), () => {
    const saved = ready ? data.items.filter((item) => item.id !== data.selectedId) : [];
    if (!saved.length) return [];
    return [goalsPart("Watchlists & saved goals"), h("div", { class: "goal-list" }, saved.map((item) => {
      return h("article", { class: "panel goal-card goal-saved" },
        h("div", { class: "goal-card-head" }, h("h3", { text: item.label }),
          h("span", { class: "goal-meta", text: item.status })),
        goalScope(item),
        item.progress ? h("div", { class: "goal-meta", text: item.progress }) : null,
        h("div", { class: "goal-actions" },
          goalButton("Watch", () => changeGoal("goalActivate", item.id), busy || !item.available),
          ...goalActions(item, busy)));
    }))];
  });
  updateGoalEditor();
}

const goalNotice = (text) => h("div", { class: "goal-notice", role: "status", text });
function goalScope(item) {
  const expiry = item.expiresUtc ? `Expires ${new Date(item.expiresUtc * 1000).toLocaleString()} local time` : "";
  const target = item.targets.join(", ");
  const completion = { watch: "Ongoing watch", worked: "Until worked", confirmed: "Until confirmed" }[item.completion];
  return h("div", { class: "goal-meta", text: join(GOAL_TYPES[item.kind], target, item.bands.join(", "), item.modes.join(" / "), completion, expiry) });
}

async function confirmGoal(title, text, ok, action, id) {
  if (goalBusy()) return;
  const revision = GOALS.revision;
  if (await ask({ title, text, ok })) changeGoal(action, id, {}, revision);
}

async function changeGoal(action, id, extra = {}, revision = GOALS?.revision) {
  if (goalBusy()) return;
  await submitGoal(action, { id, expectedRevision: revision, ...extra });
}

async function submitGoal(action, payload, draft = null) {
  if (goalBusy()) return;
  const preview = action === "goalPreview";
  let result = "";
  goalMutation = true;
  renderGoals();
  const ok = await act(action, JSON.stringify(payload), null, (message) => { result = message; });
  goalMutation = false;
  if (ok && !preview && goalDraft && goalDraft === draft) closeGoalEditor(true);
  if (!S.privacy && page === "goals" && (!draft || goalDraft === draft || !preview)) {
    if (draft && goalDraft === draft && (preview || !ok)) {
      draft.result.textContent = result || (ok ? "Preview ready." : "Goal action failed.");
    }
    if (result && !preview) toast(result);
  }
  if (!preview || !ok) {
    goalNeedsReload = true;
    if (page === "goals") {
      seen.goals = goalsKey();
      await loadGoals();
    }
  }
  if (page === "goals") renderGoals();
}

function closeGoalEditor(restoreFocus = false) {
  const focus = goalDraft?.focus;
  goalDraft = null;
  $("goalEditor").hidden = true;
  $("goalEditor").replaceChildren();
  if (restoreFocus) {
    renderGoals();
    if (focus && focus.isConnected && !focus.disabled) focus.focus();
    else $("goalCurrent").querySelector("button:not(:disabled)")?.focus();
  }
}

const goalField = (label, input) => h("label", null, h("span", { text: label }), input);
const goalOptions = (choices, current) =>
  choices.map(([value, text]) => h("option", { value, selected: current === value, text }));
const goalChecks = (name, choices, selected) =>
  choices.map((value) => h("label", { class: "goal-check" },
    h("input", { type: "checkbox", name, value, checked: selected.includes(value) }), value));
const checkedGoals = (group) => [...group.querySelectorAll(":checked")].map((input) => input.value);

function openGoalEditor(item = null, shortcut = null) {
  if (S?.privacy || S?.swrAlert || goalDraft) {
    if (goalDraft) $("goalEditorTitle").focus();
    return;
  }
  const initialKind = shortcut?.kind || item?.kind || "call";
  const label = h("input", { type: "text", maxlength: "64", required: true,
    value: item?.label || (shortcut ? `Watch ${shortcut.targetLabel || shortcut.target}`.slice(0, 64) : "") });
  const kind = h("select", null, goalOptions(Object.entries(GOAL_TYPES), initialKind));
  const target = h("textarea", { rows: "2", autocomplete: "off", autocapitalize: "characters", spellcheck: "false" });
  target.value = initialKind === "entity" ? "" : shortcut?.target || item?.targets.join(", ") || "";
  const targetLabel = h("span", { text: "Targets" });
  const targetField = h("label", null, targetLabel, target);
  const entity = h("select", { required: true });
  const entityField = goalField("Entity", entity);
  const count = h("input", { type: "number", min: "1", max: "100", required: true, value: item?.count || 1 });
  const countField = goalField("Distinct squares", count);
  const completion = h("select");
  const modes = h("div", { class: "goal-checks" }, goalChecks("modes", S.modes, shortcut?.modes || item?.modes || [S.mode.name]));
  const bands = h("div", { class: "goal-checks" });
  const expiry = h("input", { type: "datetime-local", step: "1" });
  if (item?.expiresUtc) {
    const date = new Date(item.expiresUtc * 1000);
    expiry.value = new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 19);
  }
  const notify = h("input", { type: "checkbox", checked: item?.notify });
  const summary = h("div", { class: "goal-notice goal-summary" });
  const result = h("div", { class: "goal-meta", role: "status" });
  const notice = goalNotice("");
  const reload = goalButton("Reload current", () => {
    if (goalBusy() || !goalDraft || (goalDraft.id && !GOALS.items.some(({ id }) => id === goalDraft.id))) return;
    goalDraft.revision = GOALS.revision;
    result.textContent = "Current revision loaded. Review your draft before saving.";
    updateGoalEditor();
  });
  const preview = goalButton("Preview matches", () => sendDraft("goalPreview"));
  const save = h("button", { type: "submit", class: "btn small primary", text: "Save & watch" });
  const pin = goalButton("Save as watchlist", () => sendDraft("goalSaveList"));
  const form = h("form", { onsubmit: (e) => { e.preventDefault(); sendDraft("goalSave"); } },
    h("div", { class: "goal-fields" },
      goalField("Goal type", kind), goalField("Name", label), targetField, entityField, countField,
      goalField("Completion", completion), goalField("Expires (optional, local time)", expiry)),
    h("fieldset", null, h("legend", { text: "Modes" }), modes),
    h("fieldset", null, h("legend", { text: "Bands" }), bands),
    h("label", { class: "goal-check" }, notify, "Notify when a station matches"),
    summary, notice, result,
    h("div", { class: "goal-actions" }, preview, save, pin, reload,
      goalButton("Cancel", () => closeGoalEditor(true))));
  const title = h("h2", { id: "goalEditorTitle", tabindex: "-1", text: item ? `Edit ${item.label}` : "New goal" });
  goalDraft = {
    id: item?.id || null, revision: GOALS?.revision, focus: document.activeElement,
    form, label, kind, target, targetLabel, targetField, entity, entityField, count, countField,
    completion, modes, bands, expiry, notify, summary, result, notice, reload, preview, save, pin,
    initialCompletion: shortcut?.completion || item?.completion || "watch",
    initialEntity: initialKind === "entity" ? shortcut?.target || item?.targets[0] : "",
    selectedBands: new Set(shortcut?.bands || item?.bands || [S.band]),
  };
  form.addEventListener("input", () => {
    for (const checkbox of bands.querySelectorAll("input")) {
      if (checkbox.checked) goalDraft.selectedBands.add(checkbox.value);
      else goalDraft.selectedBands.delete(checkbox.value);
    }
    result.textContent = "";
    updateGoalEditor();
  });
  $("goalEditor").replaceChildren(h("div", { class: "panel goal-card goal-editor" }, title, form));
  $("goalEditor").hidden = false;
  renderGoals();
  title.focus();
  title.scrollIntoView({ block: "nearest" });
}

function updateGoalEditor() {
  const d = goalDraft, data = GOALS;
  if (!d) return;
  const kind = d.kind.value;
  const isNew = newGoalType(kind);
  d.targetField.hidden = isNew || kind === "entity";
  d.target.required = !d.targetField.hidden;
  d.target.placeholder = kind === "grid" ? "FN42, EM12" : "JA1ABC, K1ABC/P";
  d.targetLabel.textContent = kind === "grid" ? "Grids (comma separated)" : "Calls (commas or new lines)";
  d.entityField.hidden = kind !== "entity";
  d.entity.required = kind === "entity";
  d.countField.hidden = kind !== "newGrid";
  d.count.required = !d.countField.hidden;
  d.count.disabled = d.countField.hidden;
  const choices = [["watch", "Keep watching"], ["worked", "When worked"], ["confirmed", "When confirmed"]];
  const choice = d.completion.value || d.initialCompletion;
  fill(d.completion, String(isNew), () => goalOptions(isNew ? [choices[1]] : choices, isNew ? "worked" : choice));
  fill(d.entity, JSON.stringify(data?.entities || []), () => goalOptions(
    [["", "Choose an entity"], ...(data?.entities || []).map((name) => [name, name])], d.entity.value || d.initialEntity));
  const modes = checkedGoals(d.modes);
  const bands = modes.length ? (data?.bands[modes[0]] || []).filter((band) =>
    modes.every((mode) => data.bands[mode]?.includes(band))) : [];
  fill(d.bands, JSON.stringify(bands), () => goalChecks("bands", bands, [...d.selectedBands]));
  const scope = checkedGoals(d.bands);
  const stale = !!data && d.revision !== data.revision;
  const deleted = stale && d.id && !data.items.some(({ id }) => id === d.id);
  const busy = goalBusy();
  const blocked = busy || stale || !data.stationReady || !scope.length;
  d.reload.hidden = !stale || deleted;
  d.reload.disabled = busy;
  d.save.textContent = data && !data.local ? "Save on station computer" : "Save & watch";
  d.save.disabled = blocked || !data.local;
  d.pin.hidden = kind !== "call" || d.completion.value !== "watch" || !!(d.id && d.id === data?.selectedId);
  d.pin.disabled = d.pin.hidden || d.save.disabled;
  d.preview.disabled = blocked || !data.local;
  d.notice.textContent = deleted ? "This goal was deleted on another screen. Cancel and create a new goal."
    : stale ? "Goals changed on another screen. Reload the current revision and review your draft."
    : data && !data.local ? "Preview and save goals on the station computer."
    : data && !data.stationReady ? "Set the station call and grid in Settings to save goals."
    : !scope.length ? "Choose a mode and at least one band." : "";
  d.notice.hidden = !d.notice.textContent;
  const target = isNew ? (kind === "newGrid" ? `${d.count.value || 1} new grid squares` : "a new entity")
    : (kind === "entity" ? d.entity.value : d.target.value.trim()) || (kind === "entity" ? "an entity" : kind === "call" ? "a call" : "a grid square");
  const match = { watch: "", worked: " until worked", confirmed: " until confirmed" }[d.completion.value];
  const evidence = d.completion.value === "confirmed" ? " Confirmation uses LoTW evidence matched to the local log." : "";
  d.summary.textContent = `Watch for ${target}${scope.length ? " on " + scope.join(", ") : ""}${modes.length ? " in " + modes.join(" or ") : ""}${match}.${evidence}`;
}

function sendDraft(action) {
  const d = goalDraft;
  const button = action === "goalSave" ? d.save : action === "goalSaveList" ? d.pin : d.preview;
  if (button.disabled || !d.form.reportValidity()) return;
  const kind = d.kind.value;
  const targets = newGoalType(kind) ? [] : kind === "entity" ? [d.entity.value] : d.target.value.trim().split(/[\s,;]+/).filter(Boolean);
  if (!newGoalType(kind) && !targets.length) {
    d.result.textContent = "Enter at least one target.";
    return;
  }
  submitGoal(action, { expectedRevision: d.revision, id: d.id, label: d.label.value.trim(), kind, targets,
    bands: checkedGoals(d.bands), modes: checkedGoals(d.modes), completion: d.completion.value,
    count: kind === "newGrid" ? Number(d.count.value) : 1, notify: d.notify.checked,
    expiresUtc: d.expiry.value ? Math.floor(new Date(d.expiry.value).getTime() / 1000) : null }, d);
}

// ---------------------------------------------------------------- Call Roster

let ROSTER = null, rosterSeq = 0, rosterGoalId = null, rosterPath = null, rosterError = false;
async function loadRoster() {
  const seq = ++rosterSeq, key = goalRowsKey();
  try {
    const rows = await getJSON("/api/roster");
    if (seq !== rosterSeq || page !== "roster" || key !== goalRowsKey()) return;
    ROSTER = rows; rosterError = false;
  } catch { if (seq === rosterSeq) { delete seen.roster; if (!ROSTER) { rosterError = true; renderRoster(); } } return; }
  renderRoster();
  sheetUpdate?.();
}
$("rGoalFilter").addEventListener("click", () => {
  rosterGoalId = rosterGoalId ? null : S?.goal?.id || null;
  renderRoster();
});

function renderRoster() {
  if (!S) return;   // a filter typed before the first state: drawn when it arrives
  const spots = rosterSpots(), spotKey = [[...spots], S.pota?.revision];
  const goal = !S?.privacy && S?.goal;
  if (rosterGoalId !== goal?.id) rosterGoalId = null;
  const matches = !!rosterGoalId;
  const toggle = $("rGoalFilter");
  toggle.hidden = !goal;
  toggle.classList.toggle("on", matches);
  toggle.setAttribute("aria-pressed", String(matches));
  const notice = $("pathRosterNotice");
  if (rosterPath && (S.privacy || S.band !== rosterPath.band || S.mode.name !== rosterPath.mode)) rosterPath = null;
  notice.hidden = !rosterPath;
  if (rosterPath) fill(notice, rosterPath.name, () => [
    h("span", { text: `Live roster · ${rosterPath.name} ` }),
    propButton("Clear destination", () => { rosterPath = null; renderRoster(); }),
  ]);
  if (!ROSTER) {
    waitMsg($("rList"), rosterError, "the roster");
    return;
  }
  const f = S.privacy && pref("rFilter", "all") === "list" ? "all" : pref("rFilter", "all");
  segment($("rFilter"), [["all", "Everyone"], ["cq", "CQ only"], ["new", "Needed"], ...(!S.privacy ? [["list", "Watchlists"]] : [])], f, (v) => { setPref("rFilter", v); renderRoster(); }, false, "Roster filter");
  const list = ROSTER.entries.filter((e) => (f === "cq" ? e.kind === "cq" || e.kind === "toMe" : f === "new" ? !!e.tag : f === "list" ? !!e.watchlists?.length : true)
    && (!matches || e.goalReason) && (!rosterPath || e.country === rosterPath.name) && dxKeep(e) && workedKeep(e) && callMatch(e.call, e.message));
  const caption = `Heard in the last ${ROSTER.minutes} min on ${ROSTER.band} ${ROSTER.mode} · ${list.length} station${list.length === 1 ? "" : "s"}`;
  $("rCaption").textContent = matches ? caption + " · Matches goal only on this screen" : caption;
  const show = (e) => stationSheet({ call: e.call, message: e.message, info: join(e.country, e.region, e.grid, e.dist),
    listInfo: watchInfo(e), goalReason: goal ? e.goalReason : "", goalGrid: S.privacy ? "" : e.goalGrid,
    fresh: () => !!ROSTER?.entries.some((row) => row.call === e.call && row.message === e.message &&
      row.freq === e.freq && row.goalGrid === e.goalGrid && row.goalReason === e.goalReason) });
  // "heard" is the station computer's local clock; the title says UTC, so it comes from heardAt.
  const lastHeard = (e) => Number.isFinite(e.heardAt) ? `Last heard ${new Date(e.heardAt * 1000).toISOString().slice(11, 19)} UTC` : "";
  const empty = () => {
    if (rosterPath) return h("div", { class: "empty", text: "No live stations from this destination match the current filters." });
    if (!matches) {
      const active = [f === "cq" ? "CQ only" : f === "new" ? "Needed" : f === "list" ? "Watchlists" : "", callQ ? `“${callQ}”` : "", dxOn() ? "DX only" : "", hideWorkedOn() ? "Hide worked today" : ""].filter(Boolean);
      if (active.length) return h("div", { class: "empty", text: `No stations match ${active.join(" · ")} right now. They show here when heard.` });
      return h("div", { class: "empty", text: "Stations appear here as they're decoded. New countries, new countries on this band and new grids are flagged." });
    }
    const hidden = ROSTER.entries.filter((e) => !!e.goalReason);
    const hiddenByDx = hidden.length && hidden.every((e) => !dxKeep(e));
    return h("div", { class: "empty goal-filter-empty" },
      h("div", { text: hiddenByDx ? "DX only hides these matches and also applies to Answer."
        : hidden.length ? "Roster or search filters hide the matching stations."
        : "No matching stations in the current roster." }),
      hidden.length && (f !== "all" || callQ) ? goalButton("Clear screen filters", () => {
        setPref("rFilter", "all");
        updateCallFilter("");
      }) : null);
  };
  if (desk()) {
    // On a computer, a table with the Mac roster's columns.
    fill($("rList"), JSON.stringify([list, f, "t", matches, !!goal, dxOn(), hideWorkedOn(), callQ, rosterPath, spotKey]), () => list.length ? table(
      ["Call", "Needed", "Country", "Grid", "Distance", "Heading", ["dB", "num"], ["Hz", "num"], "LoTW", "Last message"],
      list.map((e) => ({ onclick: (event) => !event.target.closest("button") && show(e), cells: [
        h("span", { class: "tcall" + (e.workedBand ? " worked" : "") }, h("i", { class: "kbar", style: "background:" + (HUE[e.kind] || HUE.other) }), stationLink(e.call, () => show(e), e.workedBand)),
        e.tag ? h("span", { class: "badge " + (e.newCountry ? "NEW" : e.newCountryBand ? "BAND" : "GRID"), text: e.tag })
          : h("span", { class: "muted", text: e.workedBand ? "Worked today" : e.workedAny === false ? "New call" : "" }),
        h("div", { class: "roster-country" }, join(e.country, e.region) || "—", goalBadge(goal && e.goalReason), watchBadge(e), huntBadge(spots, e.call),
          watchInfo(e) || (goal && e.goalReason) ? h("div", { class: "goal-reason", text: join(goal ? e.goalReason : "", watchInfo(e)) }) : null),
        e.grid, e.dist || "—", e.heading || "—", [dB(e.snr), "num"],
        [h("span", { text: String(e.freq), title: lastHeard(e) }), "num muted"],
        e.lotw ? h("span", { class: "seal", text: "✓", title: "Uses LoTW", "aria-label": "Uses LoTW" }) : "",
        [e.message, "mono"],
      ] })))
      : empty());
    return;
  }
  fill($("rList"), JSON.stringify([list, f, matches, !!goal, dxOn(), hideWorkedOn(), callQ, rosterPath, spotKey]), () => list.length ? list.map((e) => h("div", {
    class: "r-item tappable", onclick: (event) => !event.target.closest("button") && show(e),
  },
    h("span", { class: "kbar", style: "background:" + (HUE[e.kind] || HUE.other) }),
    h("div", { class: "mid" },
      h("div", { class: "top" }, stationLink(e.call, () => show(e), e.workedBand),
        goalBadge(goal && e.goalReason), watchBadge(e), huntBadge(spots, e.call),
        e.tag ? h("span", { class: "badge " + (e.newCountry ? "NEW" : e.newCountryBand ? "BAND" : "GRID"), text: e.tag }) : null,
        e.lotw ? h("span", { class: "seal", text: "Uses LoTW" }) : null),
      h("div", { class: "sub", text: join(e.country, e.region, goal ? e.goalReason : "", watchInfo(e)) }),
      h("div", { class: "sub", text: join(e.grid, e.dist, e.heading) }),
      h("div", { class: "msg", text: e.message })),
    h("div", { class: "right" }, h("b", { text: dB(e.snr) }), h("div", { text: e.freq + " Hz", title: lastHeard(e) }),
      // As on the Mac: worked today on this band, or a call never worked anywhere.
      e.tag ? null : e.workedBand ? h("div", { text: "Worked today" }) : e.workedAny === false ? h("div", { class: "newcall", text: "New call" }) : null)))
    : empty());
}

// ---------------------------------------------------------------- POTA / SOTA

let POTA = null;
let potaIdentity = null;
let potaExport = null;
let potaExportRequest = 0;
let potaExportTrigger = null;
let potaPartnerFocus = null;
const potaPending = new Set();
let potaLoad = 0;
let potaRosterSpot = null;
let potaMapMarker = null;
let potaMapSpot = null;

const potaReady = () => S?.pota && !S.privacy && S.local && loopbackPage;
const potaOnline = () => potaReady() && !document.body.classList.contains("stale");
const potaKey = () => JSON.stringify([S.pota, S.station.call, S.station.grid]);
const potaDate = (s) => s?.replace(/^(\d{4})(\d{2})(\d{2})$/, "$1-$2-$3") || "";
const portableRefs = (s) => s.trim().toUpperCase().split(/[\s,]+/).filter(Boolean);
const potaFreshSpot = (s) => potaOnline() && S.now < s.expires;

function potaParkLink(park) {
  return h("a", { class: "pota-site mono", href: "https://pota.app/#/park/" + encodeURIComponent(park),
    target: "_blank", rel: "noopener noreferrer" }, park);
}

async function loadPota() {
  if (!potaReady()) return;
  const sequence = ++potaLoad;
  const identity = S.station.call;
  try {
    const data = await getJSON("/api/pota");
    if (sequence !== potaLoad || !potaReady() || S.station.call !== identity) return;
    POTA = data;
    potaIdentity = identity;
    if (page === "pota") renderPotaPage();
    if (page === "roster") renderRoster();
  } catch {
    delete seen.pota;
  }
}

function renderPota() {
  const usable = potaReady();
  const identity = usable ? S.station.call : null;
  if (potaIdentity !== identity) {
    POTA = null;
    potaPartnerFocus = null;
    potaIdentity = identity;
    potaLoad++;
    huntRequest++;
    huntStamp = "";
    huntRoster = null;
    $("spotDraftText").textContent = "";
    $("spotDraft").hidden = true;
    $("spotDraft").open = false;
    resetPortableActivationForm();
    $("potaPartnerForm").reset();
    for (const id of ["potaCurrent", "potaPartnerStatus", "potaDraftStatus", "potaHistory", "potaSpots"]) {
      fill($(id), null, () => []);
    }
    for (const id of ["potaActivationMessage", "potaPartnerMessage"]) portableMessage(id, "");
    closePotaExport();
    delete seen.pota;
  }
  renderPotaDashboard(usable || (!S?.privacy && S?.pota?.countsOnly) ? S.pota : null);
  if (potaMapSpot && !potaFreshSpot(potaMapSpot)) {
    potaMapMarker?.remove();
    potaMapMarker = potaMapSpot = null;
  }
  if (potaRosterSpot && !potaFreshSpot(potaRosterSpot)) potaRosterSpot = null;
  const notice = $("potaRosterNotice");
  notice.hidden = !potaRosterSpot || !usable;
  if (notice.hidden) fill(notice, null, () => []);
  else fill(notice, JSON.stringify(potaRosterSpot), () => [
    h("span", { text: `${join(`${potaRosterSpot.program} spot for ${potaRosterSpot.call}`, potaRosterSpot.reference)}. The roster shows locally heard stations. ` }),
    h("button", { class: "btn small", type: "button", onclick: () => { potaRosterSpot = null; updateCallFilter(""); renderPota(); } }, "Clear"),
  ]);
  if (page === "pota") renderPotaPage();
}

function renderPotaDashboard(state) {
  const dash = $("potaDash");
  if (state?.countsOnly) {
    const counts = [...state.parks.map((p, i) => "Park " + (i + 1) + " · " + p.count + "/" + p.target)];
    if (state.summit) counts.push("Summit · " + state.summit.count + "/" + state.summit.target);
    const offline = document.body.classList.contains("stale");
    dash.hidden = false;
    $("potaDashOpen").hidden = true;
    $("potaDashSummary").textContent = join(offline ? "Offline" : "POTA / SOTA",
      state.logStatus === "ready" ? counts.join(" · ") : "Checking log…");
    fill($("potaDashBody"), "shared", () => h("div", { class: "hint", text: "Counts only. Manage this activation on the station computer." }));
    return;
  }
  const parks = state?.activeParks?.map((p) => p.park) || (state?.activePark ? [state.activePark] : []);
  const refs = [...parks, state?.activeSummit].filter(Boolean);
  dash.hidden = !state || (!refs.length && !state.draft);
  if (dash.hidden) {
    dash.open = false;
    $("potaDashSummary").textContent = "";
    fill($("potaDashBody"), null, () => []);
    return;
  }
  const progress = state.parkProgress || [];
  const summit = state.summitProgress;
  const numbers = [...progress.map((p) => `${p.day.park} ${p.qsos}/${p.target || 10}`),
    ...(summit ? [`${summit.day.summit} ${summit.stations}/${summit.target || 4}`] : [])];
  const ready = state.logStatus !== "error" && state.logStatus !== "loading";
  const status = refs.length ? (ready && numbers.length ? numbers : refs).join(" · ") : "Activation draft";
  const stale = document.body.classList.contains("stale");
  $("potaDashSummary").textContent = join("POTA / SOTA", status, stale ? "Offline" : "");
  $("potaDashOpen").hidden = !potaReady();
  fill($("potaDashBody"), JSON.stringify([state.date, refs, progress, summit, state.draft, state.logStatus, state.lastIssue]), () => refs.length ? [
    state.lastIssue && h("div", { class: "hint", text: state.lastIssue }),
    h("div", { class: "hint", text: join(...refs, `UTC day ${potaDate(state.date)}`, "Reconfirm at 00:00 UTC") }),
    renderPortableProgress(progress, summit, ready, 10),
  ] : h("div", { class: "hint", text: "Confirm your station and field location to resume tagging contacts." }));
}

function renderPortableProgress(parks, summit, ready, parkTarget) {
  const tile = (p, program, ref, count, target, detail) => h("section", { class: "pota-progress-card" },
    h("div", { class: "pota-progress-heading" },
      h("strong", { text: join(program, ref) }),
      ready && h("span", { class: "mono", text: `${count} / ${target}` })),
    ready ? h("progress", { max: target, value: Math.min(count, target), "aria-label": `${program} progress for ${ref}` }) : null,
    h("div", { class: "hint", text: ready ? detail : "Saved progress unavailable" }),
    ready && p.lastQso ? h("div", { class: "hint", text: portableLastQso(p.lastQso) }) : null,
    ready && p.warnings?.length ? h("div", { class: "hint", text: p.warnings.at(-1) }) : null);
  if (!parks.length && !summit) return null;
  return h("div", { class: "pota-progress" },
    parks.map((p) => tile(p, "POTA", join(p.day.park, p.day.location), p.qsos, p.target || parkTarget,
      `${p.qsos} qualifying QSOs · ${p.parkToPark} park-to-park`)),
    summit && tile(summit, "SOTA", summit.day.summit, summit.stations, summit.target || 4,
      `${summit.stations} distinct stations · ${summit.summitToSummit} summit-to-summit`));
}

function portableLastQso(last) {
  if (typeof last === "string") return `Last saved QSO · ${last}`;
  const time = last.time?.replace(/^(\d{2})(\d{2})(?:\d{2})?$/, "$1:$2");
  return join("Last saved QSO", last.call, potaDate(last.date), time ? time + " UTC" : "", last.band, last.mode);
}

function renderPotaPage() {
  renderAtlasAvailability();
  const enabled = potaReady();
  $("potaContent").hidden = !enabled || !POTA;
  const unavailable = $("potaUnavailable");
  unavailable.hidden = !!(enabled && POTA);
  if (!enabled) {
    unavailable.textContent = !S ? "Connecting to QSO Studio…" : S.privacy ? "Turn off Privacy mode to use POTA / SOTA."
      : "Open POTA / SOTA on the station computer.";
    return;
  }
  if (!POTA) { unavailable.textContent = "Loading POTA / SOTA…"; return; }

  const parks = POTA.currentParks || (POTA.current ? [POTA.current] : []);
  const summit = POTA.summitCurrent;
  const active = parks.length > 0 || !!summit;
  const draft = !active && ("draft" in POTA ? POTA.draft : S.pota.draft);
  const ready = POTA.logStatus === "ready";
  const can = potaOnline();
  const saving = POTA.draftPending ?? S.pota.draftPending;
  const waiting = potaPending.has("potaActivationMessage") || saving;
  const blocked = !POTA.validCall ? "Set your station call sign in Settings"
    : S.running || S.tuning || S.transmitting || S.qsoCall ? "Stop operating before changing the activation" : "";
  if (active && !$("potaActivationForm").hidden) resetPortableActivationForm();
  $("potaActivationForm").hidden = active || !!draft;
  $("potaStart").disabled = active || !!draft || !can || !!blocked || waiting;
  $("potaResume").disabled = !draft || !can || !!blocked || waiting;
  $("potaActivationHint").textContent = saving ? "Saving activation changes…" : blocked || POTA.lastIssue || "";
  $("potaActivationHint").hidden = !$("potaActivationHint").textContent;
  $("potaShare").hidden = !active || !S.pota.canShare;
  $("potaShare").disabled = !can || waiting;
  $("potaShare").textContent = S.pota.sharing ? "Stop sharing counts on LAN" : "Share counts on LAN";
  $("potaEnd").hidden = !active;
  $("potaEnd").disabled = !can || !!blocked || waiting;
  $("potaDraft").hidden = !draft;
  $("potaDiscard").disabled = !can || waiting;
  fill($("potaDraftStatus"), JSON.stringify(draft || null), () => draft && [
    h("strong", { text: "Saved activation draft" }),
    h("div", { class: "hint", text: join(draft.station.call, draft.grid || draft.station.grid,
      ...draft.parks.map((p) => join(p.park, p.location)), draft.summit) }),
    h("div", { class: "hint", text: "Verify your call sign, field grid and location before resuming." }),
  ]);
  fill($("potaCurrent"), JSON.stringify([parks, summit, ready, POTA.target, S.pota.date]), () => active ? [
    h("div", { class: "hint", text: join(S.station.call, POTA.grid || S.pota.grid || S.station.grid,
      `UTC day ${potaDate(S.pota.date)}`, "Progress estimate") }),
    renderPortableProgress(parks, summit, ready, POTA.target || 10),
  ] : []);

  const partner = POTA.partner;
  const partnerWaiting = potaPending.has("potaPartnerMessage");
  $("potaConfirmPartner").disabled = !can || !POTA.validCall || partnerWaiting;
  $("potaClearPartner").hidden = !partner;
  $("potaClearPartner").disabled = !can || partnerWaiting;
  $("potaPartnerHelp").textContent = `Applies once to the next matching ${S.mode.name} QSO on ${S.band} within 15 minutes.`;
  $("potaPartnerStatus").textContent = partner ? join(partner.call,
    ...(partner.parks || [partner.park]), partner.summit,
    partner.stationIdentity && partner.stationIdentity !== partner.call ? `Station identity ${partner.stationIdentity}` : "",
    `${partner.mode} on ${partner.band}`,
    `until ${new Date(partner.expires * 1000).toISOString().slice(11, 16)} UTC`) : "";

  const lists = [POTA.history || [], POTA.summitHistory || [], POTA.hunts || [], POTA.chases || []];
  fill($("potaHistory"), JSON.stringify([POTA.logStatus, lists, can]), () => {
    if (!ready || lists.every((list) => !list.length)) return h("div", { class: "empty", text:
      POTA.logStatus === "error" ? "Couldn't read the station log. Reload it from Settings after restoring access."
        : !ready ? "Reading the station log…" : "No saved portable contacts for this call sign." });
    const rows = [
      ["POTA activations", lists[0], (p) => [join(p.day.park, p.day.location), p.day, "ADIF", `${p.parkToPark} park-to-park`]],
      ["SOTA activations", lists[1], (p) => [p.day.summit, { ...p.day, program: "sota" }, "CSV", `${p.stations} distinct stations`]],
      ["POTA hunts", lists[2], (p) => ["Hunt log", { date: p.date, program: "pota-hunt" }, "ADIF"]],
      ["SOTA chases", lists[3], (p) => ["Chase log", { date: p.date, program: "sota" }, "CSV"]],
    ];
    return rows.filter(([, entries]) => entries.length).map(([title, entries, fields]) =>
      h("section", { class: "pota-history-group" }, h("h3", { text: title }),
        h("div", { class: "pota-list" }, entries.map((p) => {
          const [ref, query, format, detail] = fields(p);
          const date = `${potaDate(query.date)} UTC`;
          return h("div", { class: "pota-list-row" },
            h("div", null, h("strong", { class: "mono", text: ref }),
              h("div", { class: "hint", text: join(date, `${p.qsos} QSO${p.qsos === 1 ? "" : "s"}`, detail) })),
            h("button", { class: "btn small", type: "button", disabled: !can,
              onclick: (e) => previewPotaExport(query, e.currentTarget),
              "aria-label": `Review ${format} for ${ref}, ${date}` }, `Review ${format}`));
        }))));
  });
  $("potaExportDownload").disabled = !can;
  potaPartnerFocus?.focus();
  potaPartnerFocus = null;
  renderPotaSpots();
}

async function previewPotaExport(query, button) {
  if (!potaOnline()) return;
  const identity = S.station.call;
  const sequence = ++potaExportRequest;
  potaExportTrigger = button;
  showPotaExport(null, "Checking the export…");
  $("potaExportClose").focus();
  try {
    const data = await getJSON("/api/pota-export?" + new URLSearchParams(query));
    if (sequence !== potaExportRequest || !potaOnline() || identity !== S.station.call) return;
    if (!data.filename || typeof (data.csv ?? data.adif) !== "string") throw new Error("Missing export");
    showPotaExport(data, data.filename);
  } catch {
    if (sequence === potaExportRequest && potaReady() && identity === S.station.call) {
      showPotaExport(null, "Couldn't prepare the export. Check that the log is readable and try again.");
    }
  }
}

function showPotaExport(data, status) {
  potaExport = data;
  $("potaExportPreview").hidden = false;
  const warnings = data?.warnings || [];
  const raw = data?.csv ?? data?.adif ?? "";
  const lines = raw.split(/\r?\n/);
  const limit = 20;
  const trimmed = lines.length > limit || raw.length > 12000;
  $("potaExportStatus").textContent = join(status, data ? (warnings.length ? `${warnings.length} validation notice(s)` : "No validation notices") : "",
    trimmed ? "Preview truncated" : "");
  $("potaExportWarnings").replaceChildren(...warnings.map((warning) => h("li", { text: warning })));
  $("potaExportWarnings").hidden = !warnings.length;
  $("potaExportText").hidden = !data;
  $("potaExportText").textContent = lines.slice(0, limit).join("\n").slice(0, 12000);
  $("potaExportDownload").hidden = !data;
}

function closePotaExport(restoreFocus = false) {
  potaExportRequest++;
  const trigger = potaExportTrigger;
  potaExportTrigger = null;
  showPotaExport(null, "");
  $("potaExportPreview").hidden = true;
  if (restoreFocus && trigger?.isConnected) trigger.focus();
}

function downloadPotaExport() {
  if (!potaOnline() || !potaExport || potaIdentity !== S.station.call) return;
  const data = potaExport;
  const uri = URL.createObjectURL(new Blob([data.csv ?? data.adif], { type: data.csv == null ? "application/octet-stream" : "text/csv" }));
  const link = h("a", { href: uri, download: data.filename });
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(uri), 30000);
}

// Public reports never make a station callable. Only an exact match to our own
// recent decodes is marked heard, and even that requires manual confirmation.
let huntRoster = null, huntRequest = 0, huntStamp = "";
const huntKey = () => JSON.stringify([S.station, S.band, S.mode.name, S.versions.rows]);
const spotStale = (feed) => feed.error || feed.stale || S.now - feed.fetchedAt >= 300;
const spotFeeds = () => [POTA.spots, POTA.sotaSpots];
const currentSpots = () => spotFeeds().flatMap(feed =>
  feed.items.filter(spot => S.now < spot.expires).map(spot => ({ ...spot, stale: spotStale(feed) })));

async function loadHuntRoster() {
  const stamp = huntKey();
  if (stamp === huntStamp) return;
  const seq = ++huntRequest;
  huntStamp = stamp;
  huntRoster = null;
  try {
    const rows = await getJSON("/api/roster");
    if (seq !== huntRequest || !potaReady() || !POTA) return;
    if (!potaOnline() || stamp !== huntKey()) { huntStamp = ""; return; }
    huntRoster = rows;
    if (page === "pota") renderPotaSpots();
  } catch {
    if (seq === huntRequest) huntStamp = "";
  }
}

function heardSpot(spot, roster) {
  if (!roster || roster.mode !== S.mode.name || roster.band !== S.band || spot.band !== roster.band ||
      (spot.mode && spot.mode !== roster.mode)) return null;
  return roster.entries.find(e => e.call === spot.call && e.heardAt <= S.now + 2 && S.now - e.heardAt <= 120);
}

function rosterSpots() {
  const badges = new Map();
  if (POTA && potaOnline()) {
    for (const spot of currentSpots()) {
      if (!spot.stale && heardSpot(spot, ROSTER)) {
        if (!badges.has(spot.call)) badges.set(spot.call, []);
        badges.get(spot.call).push(spot);
      }
    }
  }
  return badges;
}

function huntTag(spot) {
  const summit = spot.program === "SOTA";
  const worked = summit ? POTA.workedSummits : POTA.workedParks;
  const cross = summit
    ? S.pota.activeSummit && S.pota.activeSummit !== spot.reference
    : S.pota.activePark && !S.pota.activeParks.some(p => p.park === spot.reference);
  return join(cross ? (summit ? "S2S?" : "P2P?") : "", spot.reference,
    POTA.logStatus === "ready" && !worked?.includes(spot.reference) ? "New" : "");
}

function huntBadge(matches, call) {
  return (matches.get(call) || []).map(spot => h("button", {
    type: "button", class: "btn small hunt-ref", text: huntTag(spot),
    title: join(spot.source || spot.program, new Date(spot.at * 1000).toISOString().slice(11, 16) + " UTC",
      "Review this " + spot.program + " reference before logging"),
    onclick: () => reviewPotaSpot(spot),
  }));
}

function showSpotRefresh(id, feed, program) {
  const refresh = $(id);
  const seconds = Math.max(0, Math.ceil((feed.refreshAt || 0) - S.now));
  refresh.disabled = !potaOnline() || POTA.simulate || feed.loading || seconds > 0;
  refresh.textContent = feed.loading ? "Fetching " + program + "…" : "Refresh " + program + (seconds ? " · " + seconds + "s" : "");
  if (feed.fetchedAt == null) return feed.error ? program + " unavailable" : "";
  const time = new Date(feed.fetchedAt * 1000).toISOString().slice(11, 16);
  return join(program + " " + time + " UTC", feed.error ? "refresh failed" : spotStale(feed) ? "cached" : "");
}

function renderPotaSpots() {
  const [parks, summits] = spotFeeds();
  const pota = showSpotRefresh("potaRefresh", parks, "POTA");
  const sota = showSpotRefresh("sotaRefresh", summits, "SOTA");
  $("potaSpotsStatus").textContent = POTA.simulate ? "Public spot requests are disabled in a dry run."
    : join(pota, sota) || "Refresh a feed to see public spots. SOTA reports come via Spothole.";
  renderSpotDraft();
  const filter = $("huntScope").value;
  const program = $("huntProgram").value;
  const ready = POTA.logStatus === "ready";
  const worked = new Set([...(POTA.workedParks || []), ...(POTA.workedSummits || [])]);
  const spots = currentSpots();
  if (spots.length && potaOnline()) loadHuntRoster();
  const roster = huntStamp === huntKey() && potaOnline() ? huntRoster : null;
  const rows = [];
  for (const spot of spots) {
    if (program && program !== spot.program) continue;
    const heard = !spot.stale && heardSpot(spot, roster);
    const needed = ready && !worked.has(spot.reference);
    if ((filter === "new" && !needed) || (filter === "heard" && !heard) ||
        (filter === "band" && spot.band !== S.band)) continue;
    rows.push({ spot, heard: heard ? dB(heard.snr) : "", needed });
  }
  rows.sort((a,b) => Number(b.heard !== "") - Number(a.heard !== "") ||
    Number(a.spot.stale) - Number(b.spot.stale) || Number(b.needed) - Number(a.needed) || b.spot.at - a.spot.at);
  fill($("potaSpots"), JSON.stringify([rows, Math.floor(S.now / 60), filter, program, ready, potaOnline()]), () => {
    if (!rows.length) {
      if (filter === "new" && !ready) return h("div", { class: "empty", text: "Waiting for the station log." });
      return parks.fetchedAt || summits.fetchedAt ? h("div", { class: "empty", text: "No current spots match these filters." }) : [];
    }
    return h("div", { class: "pota-list" }, rows.map(({spot, heard, needed}) =>
      h("div", { class: "pota-list-row" },
        h("div", null, h("strong", { class: "mono", text: spot.call }), " · ",
          spot.park ? potaParkLink(spot.park) : h("strong", { class: "mono", text: spot.reference }),
          heard && h("span", { class: "hunt-heard", text: "Heard here " + heard }),
          h("div", { class: "hint", text: join(spot.name, spot.band, spot.mode, spot.khz + " kHz",
            Math.max(0, Math.floor((S.now - spot.at) / 60)) + " min ago", spot.source || spot.program,
            spot.stale ? "Cached" : "", ready ? (needed ? "New reference" : "Worked") : "") })),
        h("div", { class: "pota-actions" },
          h("button", { class: "btn small", type: "button", disabled: !potaOnline(), onclick: () => showPotaRoster(spot) }, "Roster"),
          spot.parkAt && h("button", { class: "btn small", type: "button", disabled: !potaOnline(), onclick: () => showPotaMap(spot) }, "Map"),
          h("button", { class: "btn small", type: "button", disabled: !potaOnline() || spot.stale,
            onclick: () => reviewPotaSpot(spot) }, "Review")))));
  });
}

function renderSpotDraft() {
  const refs = [...(S.pota.activeParks || []).map(p => p.park), S.pota.activeSummit].filter(Boolean);
  $("spotDraft").hidden = !refs.length;
  if (!refs.length) $("spotDraft").open = false;
  const dial = S.receiveDialHz > 0 ? (S.receiveDialHz / 1000).toFixed(3) + " kHz" : "";
  $("spotDraftText").textContent = refs.length ? [S.station.call, dial, S.mode.name, ...refs].filter(Boolean).join(" ") : "";
  $("spotCopy").disabled = !refs.length || !potaOnline();
  $("spotPotaLink").hidden = !S.pota.activePark;
  $("spotSotaLink").hidden = !S.pota.activeSummit;
}

$("spotCopy").addEventListener("click", async () => {
  if (!potaOnline() || $("spotDraft").hidden) return;
  const draft = $("spotDraftText").textContent;
  if (!draft) return;
  try {
    await navigator.clipboard.writeText(draft);
    toast("Copied. Check frequency, mode and references before posting.");
  } catch {
    toast("Select the draft text to copy it manually.");
  }
});
for (const id of ["huntScope", "huntProgram"]) $(id).addEventListener("change", () => {
  if (POTA && potaReady()) renderPotaSpots();
});
$("sotaRefresh").addEventListener("click", () => potaAction("potaRefreshSummitSpots"));

function showPotaRoster(spot) {
  if (!potaFreshSpot(spot)) return;
  potaRosterSpot = spot;
  setPage("roster");
  updateCallFilter(spot.call);
}

function showPotaMap(spot) {
  if (!potaFreshSpot(spot) || !spot.parkAt) return;
  setPage("map");
  potaMapMarker?.remove();
  potaMapSpot = spot;
  fullMap._framed = true;
  fullMap.setView(spot.parkAt, 7);
  const popup = h("div", null, h("strong", { text: spot.name || spot.park }), " ", potaParkLink(spot.park),
    h("div", { text: `Approximate park location · public POTA spot for ${spot.call}` }));
  potaMapMarker = L.circleMarker(spot.parkAt, { radius: 8, color: "#d0a335", fillOpacity: 0.65 })
    .addTo(fullMap).bindPopup(popup).openPopup();
}

function openPotaPartner(call, park = "") {
  if (!potaOnline()) return;
  const spot = typeof call === "object" ? call : { call, park };
  if (page !== "pota") setPage("pota");
  $("potaPartnerForm").reset();
  $("potaPartnerCall").value = spot.call;
  $("potaPartnerPark").value = spot.parks?.join(", ") || spot.park || "";
  $("sotaPartnerSummit").value = spot.summit || "";
  portableMessage("potaPartnerMessage", "");
  const focus = spot.summit && !$("potaPartnerPark").value ? $("sotaPartnerSummit") : $("potaPartnerPark");
  if ($("potaContent").hidden) potaPartnerFocus = focus;
  else focus.focus();
}

function reviewPotaSpot(spot) {
  if (!potaFreshSpot(spot)) return;
  const feed = spot.program === "SOTA" ? POTA?.sotaSpots : POTA?.spots;
  if (!feed || spotStale(feed) || !feed.items.some(s => s.call === spot.call && s.reference === spot.reference && s.at === spot.at)) return;
  openPotaPartner(spot.park ? spot : { call: spot.call, summit: spot.reference });
  toast("Verify the call sign and reference before confirming");
}

function portableMessage(id, message, ok = false) {
  const element = $(id);
  element.textContent = message;
  element.hidden = !message;
  element.classList.toggle("error", !!message && !ok);
}

async function potaAction(action, data = null, status = null) {
  if (!potaOnline() || potaPending.has(status)) return false;
  const identity = S.station.call;
  const report = status ? (message, ok) => {
    if (ok && status === "potaActivationMessage") return;
    if (potaReady() && identity === S.station.call) portableMessage(status, message, ok);
  } : toast;
  if (status) {
    portableMessage(status, "");
    potaPending.add(status);
    renderPotaPage();
  }
  try {
    const ran = await act(action, data == null ? null : JSON.stringify(data), null, report);
    if (ran) await loadPota();
    return ran && potaReady() && identity === S.station.call;
  } finally {
    if (status) {
      potaPending.delete(status);
      if (page === "pota") renderPotaPage();
    }
  }
}

function resetPortableActivationForm() {
  $("potaActivationForm").reset();
  for (const row of $("potaParkRows").querySelectorAll(".pota-park-row:not(:first-child)")) row.remove();
}

function addPortableParkRow(park = "", location = "") {
  const input = (field, example, length) => h("input", { class: "search mono portable-" + field,
    placeholder: example, maxlength: length, autocomplete: "off", autocapitalize: "characters", spellcheck: "false" });
  const parkInput = input("park", "US-0123", 240);
  const locationInput = input("location", "US-CA", 6);
  parkInput.value = park;
  locationInput.value = location;
  const row = h("div", { class: "pota-fields pota-park-row" },
    h("label", null, "Park references", parkInput),
    h("label", null, "Park location (optional)", locationInput),
    h("button", { type: "button", class: "btn small", "aria-label": "Remove this park location",
      onclick: () => { row.remove(); $("potaAddPark").focus(); } }, "Remove"));
  $("potaParkRows").append(row);
  parkInput.focus();
}

$("potaDashOpen").addEventListener("click", () => setPage("pota"));
$("potaAddPark").addEventListener("click", () => addPortableParkRow());
$("potaActivationForm").addEventListener("submit", async (e) => {
  e.preventDefault();
  if (!potaOnline() || $("potaStart").disabled) return;
  const rows = [...$("potaParkRows").querySelectorAll(".pota-park-row")];
  const parks = rows.flatMap((row) => portableRefs(row.querySelector(".portable-park").value)
    .map((park) => ({ park, location: row.querySelector(".portable-location").value.trim().toUpperCase() })));
  const summit = $("sotaSummit").value.trim().toUpperCase();
  const grid = $("potaGrid").value.trim().toUpperCase();
  const status = "potaActivationMessage";
  if (!parks.length && !summit) {
    portableMessage(status, "Enter a park reference or a summit reference.");
    return;
  }
  if (rows.some((row) => row.querySelector(".portable-location").value.trim() && !portableRefs(row.querySelector(".portable-park").value).length)) {
    portableMessage(status, "Enter a park reference for each park location.");
    return;
  }
  await potaAction("potaStart", { station: S.station, date: S.pota.date, parks, summit, grid }, status);
});
$("potaPartnerForm").addEventListener("submit", async (e) => {
  e.preventDefault();
  if (!potaOnline() || $("potaConfirmPartner").disabled) return;
  const form = e.currentTarget;
  const parks = portableRefs($("potaPartnerPark").value);
  const summit = $("sotaPartnerSummit").value.trim().toUpperCase();
  const stationIdentity = $("potaPartnerIdentity").value.trim().toUpperCase();
  const status = "potaPartnerMessage";
  if (!parks.length && !summit && !stationIdentity) {
    portableMessage(status, "Enter a confirmed park, summit or station identity.");
    return;
  }
  if (await potaAction("potaConfirmPartner", { station: S.station, parks, summit, stationIdentity,
    call: $("potaPartnerCall").value, band: S.band, mode: S.mode.name }, status)) form.reset();
});
$("potaResume").addEventListener("click", () => {
  if (!potaOnline() || $("potaResume").disabled) return;
  const draft = POTA?.draft || S.pota.draft;
  if (!draft) return;
  potaAction("potaResume", { station: S.station, date: S.pota.date, parks: draft.parks,
    summit: draft.summit || "", grid: draft.grid || "" }, "potaActivationMessage");
});
$("potaDiscard").addEventListener("click", () => potaAction("potaClearDraft", null, "potaActivationMessage"));
$("potaShare").addEventListener("click", () => {
  if (potaOnline() && S.pota.canShare) act("potaShareProgress", S.pota.sharing ? "0" : "1");
});
$("potaEnd").addEventListener("click", () => potaAction("potaEnd", null, "potaActivationMessage"));
$("potaClearPartner").addEventListener("click", () => potaAction("potaClearPartner", null, "potaPartnerMessage"));
$("potaExportClose").addEventListener("click", () => closePotaExport(true));
$("potaExportDownload").addEventListener("click", downloadPotaExport);
$("potaRefresh").addEventListener("click", () => potaAction("potaRefreshSpots"));


// ---------------------------------------------------------------- Log

let logTimer = 0, logSeq = 0;
async function loadLog() {
  const scope = pref("logScope", "today"), q = $("logSearch").value.trim();
  const mine = ++logSeq, key = awardKey();
  let d;
  // On a computer, sorted by the column picked (by the app, so it's the whole log, not just the
  // part sent); the phone's list stays newest first.
  const sort = desk() ? pref("logSort", "-time") : "";
  if (waiting($("logList"))) waitMsg($("logList"), false, "the log");
  try { d = await getJSON(`/api/log?scope=${encodeURIComponent(scope)}&q=${encodeURIComponent(q)}&sort=${encodeURIComponent(sort)}`); } catch {
    if (mine === logSeq) { delete seen.log; if (waiting($("logList"))) waitMsg($("logList"), true, "the log"); }
    return;
  }
  if (mine !== logSeq || page !== "log" || key !== awardKey()) return;
  segment($("logScope"), [["today", "Today"], ["session", "This session"], ["all", "All"]], scope, (v) => { setPref("logScope", v); loadLog(); }, false, "Log scope");
  $("logCaption").textContent = `${d.count} QSO${d.count === 1 ? "" : "s"}` + (d.count > d.entries.length ? ` · showing the ${!desk() || sort === "-time" ? "latest" : "first"} ${d.entries.length}${!desk() || sort === "-time" ? "" : " in this order"}` : "");
  const none = q ? `No QSOs match “${q}”.` : `No QSOs logged ${scope === "today" ? "today" : scope === "session" ? "this session" : "yet"}.`;
  if (desk()) {
    // On a computer, a table with the Mac log's columns.
    const key = sort.replace(/^-/, ""), desc = sort.startsWith("-");
    const sorting = { key, desc, onSort: (k) => {
      // The same column again: the other way. Another: A→Z, low to high (time: newest first).
      setPref("logSort", k === key ? (desc ? k : "-" + k) : k === "time" ? "-time" : k);
      loadLog();
    } };
    fill($("logList"), JSON.stringify([d.entries, "t", sort, d.entries.length ? "" : none]), () => d.entries.length ? table(
      [["Time (UTC)", "", "time"], ["Call", "", "call"], ["Country", "", "country"], ["Grid", "", "grid"], ["Band", "", "band"],
        ["Mode", "", "mode"], ["Sent", "num", "sent"], ["Rcvd", "num", "rcvd"], ["Distance", "num", "dist"], "LoTW QSL"],
      d.entries.map((e) => ({ cells: [[e.time, "muted mono-digits"], h("b", null, qrzLink(e.call)), e.country || "—", e.grid, e.band, e.mode,
        [e.sent, "num"], [e.rcvd, "num"], [e.dist || "—", "num"], awardLogState(e)] })), sorting)
      : h("div", { class: "empty", text: none }));
    return;
  }
  fill($("logList"), JSON.stringify([d.entries, d.entries.length ? "" : none]), () => d.entries.length ? d.entries.map((e) => h("div", { class: "r-item" },
    h("div", { class: "mid" },
      h("div", { class: "top" }, h("span", { class: "call" }, qrzLink(e.call)), h("span", { class: "sub", text: join(e.band, e.mode) })),
      h("div", { class: "sub", text: join(e.country, e.grid, e.dist) }),
      e.confirmed != null ? awardLogState(e) : null),
    h("div", { class: "right" }, h("div", { text: e.time.slice(5) + " UTC" }), h("div", { text: `↗ ${e.sent}  ↙ ${e.rcvd}`, title: "Sent / received" }))))
    : h("div", { class: "empty", text: none }));
}
$("logSearch").addEventListener("input", () => { clearTimeout(logTimer); logTimer = setTimeout(loadLog, 300); });

/** A table: `cols` are titles (or [title, class, sort key]); each row's cells are
 *  text, an element, or [either, class]. With `sorting` ({key, desc, onSort}), a column with a
 *  sort key sorts when its title is clicked, and shows which way. */
function table(cols, rows, sorting) {
  const cell = (tag, c) => {
    const [v, cls] = Array.isArray(c) ? c : [c, ""];
    return h(tag, { class: cls, scope: tag === "th" ? "col" : null }, v instanceof Node ? v : String(v ?? ""));
  };
  const head = (c) => {
    const [title, cls = "", key] = Array.isArray(c) ? c : [c];
    if (!sorting || !key) return cell("th", [title, cls]);
    const on = sorting.key === key;
    return h("th", { class: `${cls} sortable${on ? " sorted" : ""}`, scope: "col", title: `Sort by ${title}`, tabindex: "0", onclick: () => sorting.onSort(key),
      onkeydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); sorting.onSort(key); } },
      "aria-sort": on ? (sorting.desc ? "descending" : "ascending") : "none" },
      title, h("span", { class: "sort-arrow", text: on ? (sorting.desc ? " ▼" : " ▲") : "" }));
  };
  return h("table", { class: "tbl" },
    h("thead", null, h("tr", null, ...cols.map(head))),
    h("tbody", null, ...rows.map((r) => h("tr", { class: r.onclick ? "tappable" : "", onclick: r.onclick }, ...r.cells.map((c) => cell("td", c))))));
}

// ---------------------------------------------------------------- charts

function canvasFor(el, height) {
  const c = h("canvas", { class: "chart", style: `height:${height}px` });
  el.append(c);
  return c;
}
/** Bars (or a line) on a canvas, drawn after layout. */
function chart(c, opts) {
  c._opts = opts;
  drawChart(c);
}
function drawChart(c) {
  const { values, labels, colors, yMax, yMin = 0, yTicks, line, line2, logY, xLabelEvery, rule } = c._opts;
  {
    const dpr = window.devicePixelRatio || 1, W = c.clientWidth, H = c.clientHeight;
    if (!W) return;
    c.width = W * dpr; c.height = H * dpr;
    const g = c.getContext("2d"); g.setTransform(dpr, 0, 0, dpr, 0, 0);
    const padL = 30, padB = 18, padT = 6, w = W - padL - 4, hh = H - padB - padT;
    const muted = css("--muted"), lineC = css("--line"), acc = css("--accent");
    const n = values.length;
    const ymax = yMax ?? Math.max(1, ...values.filter((v) => v != null));
    const yOf = logY ? (v) => padT + hh - ((Math.log10(Math.max(v, 1e-9)) - logY[0]) / (logY[1] - logY[0])) * hh
                     : (v) => padT + hh - ((v - yMin) / (ymax - yMin)) * hh;
    g.font = "10px -apple-system, system-ui, sans-serif"; g.fillStyle = muted; g.strokeStyle = lineC; g.lineWidth = 0.5;
    const ticks = yTicks || [0, Math.round(ymax / 2), Math.round(ymax)];
    g.textAlign = "right"; g.textBaseline = "middle";
    for (const t of ticks) {
      const yy = logY ? yOf(t.v) : yOf(t);
      g.beginPath(); g.moveTo(padL, yy); g.lineTo(W - 4, yy); g.stroke();
      g.fillText(logY ? t.label : String(t), padL - 4, yy);
    }
    if (rule != null) { g.setLineDash([4, 3]); g.strokeStyle = "#f18a59"; g.lineWidth = 1; const yy = yOf(rule); g.beginPath(); g.moveTo(padL, yy); g.lineTo(W - 4, yy); g.stroke(); g.setLineDash([]); }
    const bw = w / Math.max(1, n);
    if (line) {
      const path = (vals, color, dash) => {
        g.strokeStyle = color; g.lineWidth = 1.6; g.setLineDash(dash || []); g.beginPath();
        let started = false;
        vals.forEach((v, i) => { if (v == null) return; const xx = padL + (i + 0.5) * bw, yy = yOf(v); started ? g.lineTo(xx, yy) : g.moveTo(xx, yy); started = true; });
        g.stroke(); g.setLineDash([]);
      };
      path(values, colors || acc);
      if (line2) path(line2, muted, [4, 3]);
    } else {
      values.forEach((v, i) => {
        if (!v) return;
        g.fillStyle = Array.isArray(colors) ? colors[i] : colors || acc;
        const yy = yOf(v);
        g.beginPath(); g.roundRect(padL + i * bw + bw * 0.12, yy, Math.max(1, bw * 0.76), padT + hh - yy, 2); g.fill();
      });
    }
    g.fillStyle = muted; g.textAlign = "center"; g.textBaseline = "top";
    const every = xLabelEvery || Math.ceil(n / 6);
    let lastRight = -Infinity;
    labels.forEach((l, i) => {
      if (!l || i % every !== 0) return;
      const xx = clamp(padL + (i + 0.5) * bw, padL + g.measureText(l).width / 2, W - 4 - g.measureText(l).width / 2);
      const half = g.measureText(l).width / 2;
      if (xx - half < lastRight + 6) return;          // would overlap the previous label
      g.fillText(l, xx, H - padB + 4);
      lastRight = xx + half;
    });
  }
}
function hbars(data) {
  const top = Math.max(1, ...data.map((d) => d.count));
  return h("div", { class: "hbars" }, data.map((d) => h("div", { class: "hbar" },
    h("span", { class: "lab", text: d.label }),
    h("div", { class: "track" }, h("div", { class: "fill", style: `width:${(d.count / top) * 100}%` })),
    h("span", { class: "num", text: d.count }))));
}
const tilesEl = (tiles) => h("div", { class: "tiles" }, tiles.map((t) => h("div", { class: "tile" },
  h("div", { class: "k", text: t.title }), h("div", { class: "v", text: t.value }), h("div", { class: "d", text: t.detail || "" }))));

// ---------------------------------------------------------------- Statistics

const awardViewLink = new URLSearchParams(location.hash.slice(1)).get("view");
let awardSubview = (awardViewLink || pref("statsView", "overview")) === "awards" ? "awards" : "overview";
let awardData = null, awardDataKey = "", awardLoadSeq = 0, awardDetailSeq = 0;
let awardMessage = "", awardMessageError = false, awardBusy = false;
let awardDetailSheet = false, awardLoadFailed = false, awardWriteKey = "";
let awardForm = null, awardDataStation = "", lastLotwNotice = "";
const awardStates = { unworked: "Unworked", worked: "Worked", confirmed: "Confirmed", review: "Review" };
const awardEvidenceNote = {
  entity: "Award eligibility depends on the entity and contact date.",
  state: "Official Worked All States review includes operating-location eligibility.",
  grid: "Counts valid four-character grid squares in the selected scope.",
};
const awardKey = () => JSON.stringify([S?.versions.awards, S?.versions.log, S?.versions.settings, S?.station, S?.privacy, S?.local]);
const awardStationKey = () => JSON.stringify([S?.station?.call, S?.station?.grid]);
const awardMode = () => $("awardMode").value;
const awardScopeKey = () => JSON.stringify([awardKey(), page, page === "stats" ? awardMode() : "all"]);
const awardButton = (label, onclick, disabled = false, primary = false) => h("button", {
  type: "button", class: primary ? "btn primary" : "btn", onclick, disabled,
}, label);
const awardTimestamp = (seconds) => Number.isFinite(seconds) && seconds > 0
  ? new Date(seconds * 1000).toISOString().replace("T", " ").slice(0, 16) + " UTC" : "";
const awardNotice = (message) => h("div", { class: "award-notice", text: message });

function invalidateAwardView() {
  awardLoadSeq++;
  awardDetailSeq++;
  awardDataKey = "";
  delete seen.awards;
  if (awardDetailSheet && sheetDone) closeSheet(false);
  if (awardForm) awardForm.form.reset();
  awardForm = null;
}

function clearPrivateAwardState() {
  invalidateAwardView();
  awardData = null;
  awardDataStation = "";
  awardMessage = "";
  awardWriteKey = "";
  for (const id of ["awardContext", "awardSummary", "awardMatrix", "awardSettings", "statsBody", "logList"]) {
    const el = $(id);
    el.replaceChildren();
    delete el._sig;
  }
  $("logCaption").textContent = "";
  $("awardSearch").value = "";
  const notice = $("toast");
  if (notice.dataset.lotw) {
    notice.hidden = true;
    notice.textContent = "";
    delete notice.dataset.lotw;
  }
  delete seen.log;
  delete seen.stats;
}

function showAwardSubview(view) {
  if (awardSubview !== view) invalidateAwardView();
  awardSubview = view;
  $("statsBody").hidden = view !== "overview";
  $("awardBody").hidden = view !== "awards";
  for (const button of $("awardTabs").querySelectorAll("button")) {
    const selected = button.dataset.v === view;
    button.classList.toggle("on", selected);
    button.setAttribute("aria-pressed", String(selected));
  }
}

showAwardSubview(awardSubview);
$("awardTabs").addEventListener("click", ({ target }) => {
  const view = target.closest("button")?.dataset.v;
  if (!view || view === awardSubview) return;
  showAwardSubview(view);
  setPref("statsView", view);
  fetchForPage(true);
});
for (const id of ["awardProgram", "awardBand"]) $(id).addEventListener("change", () => {
  awardDetailSeq++;
  renderAwards();
});
$("awardMode").addEventListener("change", () => {
  invalidateAwardView();
  renderAwards();
  fetchForPage();
});
$("awardSearch").addEventListener("input", renderAwards);

async function loadAwards() {
  const seq = ++awardLoadSeq, key = awardScopeKey(), station = awardStationKey();
  const mode = page === "stats" ? awardMode() : "all";
  try {
    const data = await getJSON(mode === "all" ? "/api/awards" : "/api/awards?" + new URLSearchParams({ mode }));
    if (seq !== awardLoadSeq || key !== awardScopeKey() || station !== awardStationKey()) return false;
    awardData = data;
    awardDataKey = key;
    awardDataStation = station;
    awardLoadFailed = false;
    if (page === "stats") renderAwards();
    if (page === "settings") renderAwardSettings();
    return true;
  } catch {
    if (seq !== awardLoadSeq || key !== awardScopeKey() || station !== awardStationKey()) return false;
    delete seen.awards;
    awardLoadFailed = true;
    if (page === "stats") renderAwards();
    if (page === "settings") renderAwardSettings();
    return false;
  }
}

function awardLogState(entry) {
  const confirmed = entry.confirmed;
  return h("span", { class: "award-qsl" + (confirmed === true ? " confirmed" : ""),
    title: confirmed == null ? "LoTW confirmation status unavailable" : confirmed === true
      ? "Matched LoTW confirmation" : "No matched LoTW confirmation",
    text: confirmed == null ? "—" : confirmed === true ? "Confirmed" : "Unmatched" });
}

function renderAwards() {
  const current = awardDataKey === awardScopeKey() ? awardData : null;
  const { scope, programs = [], bands = [], hasConfirmations, issues = [], lastUpdateUtc, earliestUtc, latestUtc, error } = current || {};
  const scopeLabel = join(scope?.call, scope?.grid) || "Unavailable";
  const firstDay = awardTimestamp(earliestUtc)?.slice(0, 10), lastDay = awardTimestamp(latestUtc)?.slice(0, 10);
  const coverage = firstDay && lastDay ? (firstDay === lastDay ? firstDay + " UTC" : `${firstDay} to ${lastDay} UTC`) : "";
  const bandPicker = $("awardBand");
  const band = bands.includes(bandPicker.value) ? bandPicker.value : "all";
  fill(bandPicker, JSON.stringify(bands), () =>
    [["all", "All bands"], ...bands.map((b) => [b, b])].map(([value, label]) => new Option(label, value, false, band === value)));
  const program = programs.find(({ id }) => id === $("awardProgram").value);
  const mode = awardMode(), filter = $("awardSearch").value.trim().toLowerCase();
  const notice = current?.hidden || S?.privacy ? "Awards details are hidden in Privacy mode."
    : current?.loading ? "Building the award index…"
    : current?.available ? "" : awardLoadFailed ? "Couldn't load Awards. Retrying…"
    : current ? error || "Award progress is unavailable for this station." : "Loading award progress…";
  fill($("awardContext"), JSON.stringify([notice, scopeLabel, mode, lastUpdateUtc, coverage, hasConfirmations, issues, error]), () => {
    if (notice) return awardNotice(notice);
    return h("section", { class: "card award-context", "aria-label": "Award scope" },
      h("div", null, h("span", { class: "award-kicker", text: "Station" }), h("strong", { text: scopeLabel }),
        h("span", { class: "award-meta", text: mode === "all" ? S.modes.join(" + ") : mode })),
      h("div", null, h("span", { class: "award-kicker", text: "Last confirmation update" }),
        h("strong", { text: awardTimestamp(lastUpdateUtc) || "Unavailable" }),
        coverage ? h("span", { class: "award-meta", text: coverage }) : null),
      h("p", { text: "Progress estimate for scoped contacts in the local logs. Award credit is decided by the issuing organization." }),
      !hasConfirmations ? h("p", { text: "Confirmation data is unavailable. A dash indicates unknown confirmation status." }) : null,
      error ? awardNotice(error) : null,
      h("details", { ontoggle: loadAwardReview }, h("summary", { text: "Review unmatched receipts and conflicts" }), h("div", { class: "award-evidence" })),
      issues.length ? h("details", null, h("summary", { text: "Scope and evidence exclusions" }), h("ul", null,
        issues.map((issue) => h("li", { text: issue })))) : null);
  });
  const rows = !notice && program ? program.rows : [];
  const shown = rows.filter((row) => String(row.label).toLowerCase().includes(filter) || String(row.id).toLowerCase().includes(filter));
  const columns = band === "all" ? ["all", ...bands] : [band];
  const cells = rows.map((row) => row.cells[band]).filter(Boolean);
  const counts = {
    worked: cells.filter((cell) => cell.worked > 0).length,
    confirmed: hasConfirmations ? cells.filter((cell) => cell.confirmed > 0).length : null,
    review: cells.filter((cell) => cell.status === "review").length,
  };
  const bandResult = band === "all" ? program : program?.byBand?.[band];
  const total = { worked: bandResult?.worked ?? counts.worked,
    confirmed: bandResult?.confirmed ?? counts.confirmed, review: bandResult?.review ?? counts.review };
  const toTarget = program?.target == null ? "—" : total.confirmed == null ? "Unknown" : Math.max(0, program.target - total.confirmed);
  fill($("awardSummary"), JSON.stringify([!!rows.length, program?.id, total, toTarget, program?.target, current?.available]), () =>
    notice || !program ? [] : tilesEl([
      { title: "Worked", value: total.worked, detail: "Distinct targets in scope" },
      { title: "Confirmed", value: total.confirmed ?? "Unknown", detail: "Targets with matched LoTW evidence" },
      { title: "To target", value: toTarget, detail: program.target ? `Towards ${program.target} confirmed` : "Tracking distinct squares" },
      { title: "Needs review", value: total.review, detail: "Targets with unresolved evidence" },
    ]));
  const matrix = $("awardMatrix"), previousScroll = matrix.querySelector(".award-table-wrap");
  const active = matrix.contains(document.activeElement) ? document.activeElement : null;
  const changed = fill(matrix, JSON.stringify([notice, program?.id, band, mode, bands, shown]), () => {
    if (notice || !program) return [];
    if (!shown.length) return awardNotice(filter ? "No matching award targets." : "No targets in the scoped log.");
    const title = (b) => b === "all" ? "All bands" : b;
    const cellButton = (row, b) => {
      const state = row.cells[b]?.status || "unworked";
      const label = awardStates[state] || "Review";
      return h("button", { type: "button", class: `award-cell ${state}`,
        "data-unit": row.id, "data-band": b,
        "aria-label": join(row.label, title(b), label),
        onclick: () => showAwardCell(program, row, b) }, label);
    };
    return [
      h("div", { class: "award-table-wrap", tabindex: "0", "aria-label": `${program.label} matrix` },
        h("table", { class: "award-table" },
          h("thead", null, h("tr", null, h("th", { scope: "col", text: "Target" }),
            columns.map((b) => h("th", { scope: "col", text: title(b) })))),
          h("tbody", null, shown.map((row) => h("tr", null, h("th", { scope: "row", text: row.label }),
            columns.map((b) => h("td", null, cellButton(row, b)))))))),
      h("ul", { class: "award-cards", "aria-label": program.label }, shown.map((row) =>
        h("li", null, h("strong", { text: row.label }), cellButton(row, band)))),
    ];
  });
  if (changed && previousScroll) {
    const tableScroll = matrix.querySelector(".award-table-wrap");
    if (tableScroll) {
      tableScroll.scrollTop = previousScroll.scrollTop;
      tableScroll.scrollLeft = previousScroll.scrollLeft;
    }
  }
  if (changed && active?.dataset.unit) {
    for (const button of matrix.querySelectorAll(".award-cell")) {
      if (button.dataset.unit === active.dataset.unit && button.dataset.band === active.dataset.band && button.offsetParent) {
        button.focus({ preventScroll: true });
        break;
      }
    }
  }
}

async function loadAwardReview(event) {
  const box = event.currentTarget, list = box.lastElementChild, key = awardScopeKey();
  if (!box.open || S?.privacy || awardDataKey !== key) return;
  list.textContent = "Checking all bands and modes…";
  try {
    const data = await getJSON("/api/awards?review=1");
    if (!box.isConnected || S?.privacy || key !== awardScopeKey() || data.hidden) return;
    list.replaceChildren(h("p", { text: data.count ? `${plural(data.count, "item")} across all bands and modes${data.truncated ? " · First 250 shown" : ""}` : "No unresolved evidence." }),
      ...data.entries.map((r) => h("p", { text: join(r.call, r.band, r.mode, awardTimestamp(r.utc), r.reason) })));
  } catch {
    list.textContent = "Couldn't load evidence. Reopen to retry.";
  }
}

async function showAwardCell(program, row, band) {
  if (awardDataKey !== awardScopeKey() || S?.swrAlert || !$("offline").hidden) return;
  const seq = ++awardDetailSeq, key = awardScopeKey();
  const cell = row.cells[band] || { worked: 0, confirmed: awardData.hasConfirmations ? 0 : null };
  const query = new URLSearchParams({ program: program.id, unit: row.id, band });
  if (awardMode() !== "all") query.set("mode", awardMode());
  const view = band === "all" ? "All bands" : band;
  const status = cell.status || "unworked";
  const supported = program.id === "entity" || program.id === "grid";
  const reply = sheet({
    title: row.label,
    text: join(program.label, view, awardStates[status]),
    actions: [
      ...(program.id === "entity" ? [{ value: "path", label: "View path" }] : []),
      ...(supported ? [{ value: "goal", label: "Create goal", cls: "primary", disabled: true }] : []),
    ],
  });
  awardDetailSheet = true;
  const content = h("div", { class: "award-evidence", "aria-live": "polite", text: "Loading contact evidence…" });
  const action = $("sheet").querySelector('[data-choice="goal"]');
  $("sheet").querySelector(".s-actions").before(content);
  const valid = () => content.isConnected && seq === awardDetailSeq && key === awardScopeKey()
    && $("offline").hidden && !document.body.classList.contains("stale") && !S.privacy && !S.swrAlert;
  sheetUpdate = () => {
    if (valid()) return;
    content.textContent = "The award scope or contact evidence changed. Reopen this cell for the current result.";
    for (const button of $("sheet").querySelectorAll("[data-choice]")) button.disabled = true;
  };
  getJSON("/api/awards?" + query).then((data) => {
    if (!valid()) return;
    if (data.hidden) {
      content.textContent = "Contact evidence is hidden in Privacy mode.";
      return;
    }
    if (!Array.isArray(data.contacts)) {
      content.textContent = "Contact evidence unavailable.";
      return;
    }
    const contacts = data.contacts.slice().sort((a, b) => b.utc - a.utc);
    const props = [
      cell?.worked != null ? `${cell.worked} worked` : "",
      cell?.confirmed != null ? `${cell.confirmed} confirmed` : "Confirmations unknown",
    ];
    content.replaceChildren(h("div", null,
      h("p", { text: join(...props) }),
      h("p", { class: "award-meta", text: awardEvidenceNote[program.id] }),
      data.reason ? awardNotice(data.reason) : null,
      status === "review" || data.review ? awardNotice("Check the recorded station scope and evidence before relying on this cell.") : null,
      contacts.length ? h("ul", { class: "award-contacts" }, contacts.map((c) =>
        h("li", null,
          h("strong", { text: c.call }), awardLogState(c),
          h("span", { text: join(awardTimestamp(c.utc), c.band, c.mode, c.grid, c.state, c.minutePrecision ? "Minute precision" : "") }),
          Array.isArray(c.sources) && c.sources.length ? h("span", { text: c.sources.join(" · ") }) : null,
          Array.isArray(c.confirmationSources) && c.confirmationSources.length
            ? h("span", { text: join("Confirmation", c.confirmationSources.join(", ")) }) : null,
          c.review ? h("span", { text: "Conflicting evidence needs review." }) : null,
          c.reason ? h("span", { text: c.reason }) : null))) : awardNotice("No matched contacts for this cell."),
      data.truncated ? awardNotice("Showing the latest contacts in this cell.") : null,
    ));
    if (action && !S.privacy) action.disabled = false;
  }).catch(() => {
    if (valid()) content.textContent = "Couldn't load contact evidence. Reopen the cell to retry.";
  });
  const result = await reply;
  awardDetailSheet = false;
  if (key !== awardScopeKey() || seq !== awardDetailSeq || S.privacy || S.swrAlert || !$("offline").hidden) return;
  if (result === "path" && program.id === "entity") {
    openPropagation("station", { kind: "entity", targets: [row.id],
      bands: [band === "all" ? S.band : band], modes: [awardMode() === "all" ? S.mode.name : awardMode()] });
    return;
  }
  if (result !== "goal") return;
  const modes = awardMode() === "all" ? S.modes : [awardMode()];
  const bands = band === "all" ? awardData.bands : [band];
  setPage("goals");
  openGoalEditor(null, {
    kind: program.id, target: program.id === "entity" ? row.label : row.id, targetLabel: row.label,
    bands, modes, completion: status === "worked" ? "confirmed" : status === "unworked" ? "worked" : "watch",
  });
}

function awardGainLabels(gains) {
  return [
    [gains?.confirmations, "confirmation"], [gains?.entities, "DXCC entity", "DXCC entities"],
    [gains?.states, "US state"], [gains?.grids, "grid square"],
  ].filter(([count]) => Number.isSafeInteger(count) && count > 0).map(([count, singular, many]) =>
    `${count.toLocaleString()} new ${count === 1 ? singular : many || singular + "s"}`);
}

function renderLotwNotice(state) {
  const notice = state.lotwNotice;
  if (!state.local || !loopbackPage || state.privacy || !notice?.id || notice.id === lastLotwNotice) return;
  if (state.swrAlert || !$("toast").hidden) return;
  lastLotwNotice = notice.id;
  const labels = awardGainLabels(notice);
  if (labels.length) {
    toast(join("LoTW", ...labels));
    $("toast").dataset.lotw = "1";
  }
}

function awardActionEnabled(action, data) {
  if (!S?.local || !loopbackPage || S.privacy || S.swrAlert || !$("offline").hidden
      || document.body.classList.contains("stale") || page !== "settings"
      || !data?.local || data.hidden || data.busy || data.previewLoading || awardBusy
      || typeof data.revision !== "string" || awardDataKey !== awardScopeKey()) return false;
  if (action === "awardOpenImports") return true;
  if (action === "awardForget") return data.sync?.saved === true;
  if (action === "awardAuto" && data.sync?.automatic) return true;
  if (action === "awardCancelImport") return !!data.preview;
  if (data.readOnly || data.loading || data.available === false) return false;
  if (action === "awardApplyImport") {
    return data.preview?.revision === data.revision && data.preview?.canApply !== false;
  }
  if (action === "awardSync") return data.downloadEnabled === true && !data.simulated && !data.preview;
  if (action === "awardDownload") return data.downloadEnabled === true && !data.simulated;
  if (action === "awardAuto") return data.sync?.saved === true && data.sync.available === true && !data.simulated;
  return true;
}

async function writeAwards(action, payload, pending, done) {
  if (!awardActionEnabled(action, awardData)) return;
  const station = awardStationKey();
  const key = awardWriteKey = awardScopeKey();
  awardBusy = true;
  awardMessage = pending;
  awardMessageError = false;
  renderAwardSettings();
  let message = done;
  const succeeded = await act(action, payload == null ? null : JSON.stringify(payload), null, (msg) => {
    // The award actions return server-generated messages. Provider responses and credentials
    // are never included in those messages.
    message = msg;
  });
  awardBusy = false;
  if (awardWriteKey !== key || page !== "settings" || S.privacy || station !== awardStationKey()) return;
  if (succeeded && action === "awardForget" && awardForm) {
    awardForm.form.reset();
    awardForm = null;
  }
  awardMessage = message;
  awardMessageError = !succeeded;
  // An action may have succeeded even if the browser timed out. Refresh before another write.
  awardDataKey = "";
  renderAwardSettings();
  delete seen.awards;
  await loadAwards();
}

function syncLoTW(values = {}) {
  if (!values.login && !awardData?.sync?.available) return;
  return writeAwards("awardSync", { ...values, expectedRevision: awardData?.revision },
    "Downloading and applying confirmations…", "LoTW confirmations synchronized.");
}

function buildAwardForm(station) {
  const initialSince = "2000-01-01";
  const login = h("input", { type: "text", maxlength: "128", required: true, autocomplete: "off",
    spellcheck: "false", autocapitalize: "none" });
  const password = h("input", { type: "password", maxlength: "512", required: true, autocomplete: "off" });
  const since = h("input", { type: "date", required: true, value: initialSince, "aria-describedby": "awardDateHelp" });
  const remember = h("input", { type: "checkbox", autocomplete: "off" });
  const rememberLabel = h("label", { class: "award-option" }, remember, "Remember in system credential manager when I choose Sync now");
  const credentialHelp = h("p", { class: "award-meta", id: "awardDateHelp",
    text: "Use your LoTW website login. The date filters when LoTW confirmed the contact." });
  const replacement = h("p", { class: "award-meta", hidden: true,
    text: "Saving this login replaces the credentials for this call sign and grid and turns automatic sync off." });
  const download = h("button", { type: "submit", class: "btn", value: "preview", "data-award-action": "awardDownload" },
    "Download preview");
  const sync = h("button", { type: "submit", class: "btn primary", value: "sync", "data-award-action": "awardSync" }, "Sync now");
  const form = h("form", { class: "award-download", autocomplete: "off", onsubmit: (event) => {
    event.preventDefault();
    const direct = event.submitter?.value === "sync";
    if (!awardActionEnabled(direct ? "awardSync" : "awardDownload", awardData)) return;
    const values = { login: login.value.trim(), password: password.value, since: since.value };
    if (!values.login || !values.password || !values.since) return;
    const saveLogin = !remember.disabled && remember.checked;
    password.value = "";
    remember.checked = false;
    if (direct) {
      void syncLoTW({ ...values, remember: saveLogin });
    } else {
      void writeAwards("awardDownload", { ...values, expectedRevision: awardData.revision },
        "Downloading and checking the LoTW report…", "LoTW preview ready.");
    }
  } }, h("fieldset", null,
    h("legend", { text: "Download from LoTW" }), credentialHelp,
    h("div", { class: "award-credential-grid" },
      h("label", null, "LoTW username", login),
      h("label", null, "Password", password),
      h("label", null, "Confirmed since (UTC)", since)),
    rememberLabel, replacement,
    h("div", { class: "award-actions" }, download, sync),
    h("p", { class: "award-meta award-action-help", text: "Sync now applies matches immediately. Download preview lets you review them first." })));
  remember.addEventListener("change", () => {
    replacement.hidden = !remember.checked || awardData?.sync?.saved !== true;
  });
  return { station, form, since, remember, rememberLabel, replacement, defaultSince: initialSince };
}

function updateAwardForm(form, data) {
  const { since, remember, rememberLabel, replacement } = form;
  const today = new Date().toISOString().slice(0, 10);
  if (since.max !== today) since.max = today;
  const suggested = data.sync?.since;
  if (suggested && suggested <= since.max && since.value === form.defaultSince) since.value = suggested;
  form.defaultSince = suggested || form.defaultSince;
  const vault = data.sync?.available === true;
  rememberLabel.hidden = !vault;
  remember.disabled = !vault;
  if (!vault) remember.checked = false;
  replacement.hidden = !remember.checked || !data.sync?.saved;
}

async function loadAwardExclusions(event) {
  const box = event.currentTarget, list = box.lastElementChild, key = awardScopeKey();
  if (!box.open || !box.isConnected || !S?.local || !loopbackPage || S.privacy || awardDataKey !== key) return;
  list.textContent = "Loading excluded contacts…";
  const current = () => box.open && box.isConnected && page === "settings" && S?.local && !S.privacy
    && awardDataKey === key && awardScopeKey() === key;
  try {
    const result = await getJSON("/api/awards?exclusions=1");
    if (!current() || result.hidden) return;
    list.replaceChildren(
      h("p", { class: "award-meta", text: join(result.count ? plural(result.count, "excluded record") : "No excluded contacts",
        result.truncated ? `First ${result.entries.length} shown` : "") }));
    if (!result.entries.length) return;
    list.append(h("ul", { class: "award-exclusions" }, result.entries.map((row) =>
      h("li", null,
        h("strong", { text: row.call || "Unknown contact" }),
        h("span", { text: join(row.band, row.mode, awardTimestamp(row.utc)) }),
        h("span", { text: join(row.source, row.stationCall, row.stationGrid) }),
        h("p", { text: row.reason })))));
  } catch {
    if (current()) list.textContent = "Couldn't load excluded contacts. Reopen to retry.";
  }
}

function renderAwardSettings() {
  const root = $("awardSettings");
  const key = awardScopeKey(), station = awardStationKey();
  const data = awardDataStation === station ? awardData : null;
  const stage = data?.preview;
  const staleStage = stage && stage.revision !== data.revision;
  const usableStage = stage && !staleStage && stage.canApply !== false;
  const offline = !$("offline").hidden || document.body.classList.contains("stale");
  const restricted = !S?.local || !loopbackPage ? "Manage confirmations on the station computer."
    : S.privacy || data?.hidden ? "Confirmation import is hidden in Privacy mode."
    : offline ? "Waiting for the station to reconnect…"
    : awardLoadFailed ? "Couldn't load LoTW confirmations. Retrying…" : "";
  if (awardForm && (awardForm.station !== station || !loopbackPage || !S?.local || S.privacy)) {
    awardForm.form.reset();
    awardForm = null;
    awardMessage = "";
    awardWriteKey = "";
  }
  const focused = awardForm?.form.contains(document.activeElement) ? document.activeElement : null;
  const hadSavedFormOpen = root.querySelector("[data-award-login]")?.open === true;
  const hadExclusionsOpen = root.querySelector("[data-award-exclusions]")?.open === true;
  const exclusionKey = data?.excluded && awardDataKey === key ? key : "";
  const signature = JSON.stringify([restricted, station, stage, usableStage, data?.simulated, data?.downloadEnabled,
    data?.error, data?.lastUpdateUtc, data?.issues, data?.excluded, exclusionKey, data?.readOnly, data?.available,
    data?.scope, data?.totals, data?.sync]);
  fill(root, signature, () => {
    const title = h("h4", { text: "LoTW confirmations", tabindex: "-1" });
    if (restricted) return [title, h("div", { class: "card", text: restricted })];
    if (!data) return [title, h("div", { class: "card", text: "Loading station confirmations…" })];
    const saved = data.sync?.saved === true;
    const last = awardTimestamp(data.lastUpdateUtc);
    const lastSync = awardTimestamp(data.sync?.lastUtc), nextSync = awardTimestamp(data.sync?.nextUtc);
    const scope = join(data.scope?.call, data.scope?.grid);
    const totals = data.totals;
    const gains = awardGainLabels(data.sync?.gains);
    const stats = stage ? [
      ["Matched", stage.matched], ["Unchanged", stage.unchanged], ["Updated", stage.updated],
      ["Unmatched", stage.unmatched], ["Ambiguous", stage.ambiguous], ["Invalid", stage.invalid],
    ] : [];
    const run = (action, payload, pending, done) => () => writeAwards(action, payload, pending, done);
    const button = (action, label, onClick, primary = false) => {
      const result = awardButton(label, onClick, false, primary);
      result.dataset.awardAction = action;
      return result;
    };
    const automatic = data.sync?.automatic === true;
    const savedSync = button("awardSync", "Sync now", () => syncLoTW(), true);
    savedSync.dataset.awardSavedSync = "1";
    const syncControls = saved ? h("section", { class: "award-sync", "aria-label": "Saved LoTW login" },
      h("p", { text: `LoTW login saved for ${scope || "this call sign and grid"}.` }),
      h("p", { class: "award-meta", text: join(lastSync ? "Last sync " + lastSync : "",
        nextSync && automatic ? "Next check " + nextSync : "",
        data.sync?.since ? "Next download starts " + data.sync.since + " UTC" : "") }),
      h("div", { class: "award-actions" },
        savedSync,
        button("awardForget", "Forget saved login", () => writeAwards("awardForget", { expectedRevision: awardData?.revision },
          "Removing saved login…", "Saved login removed."))),
      h("label", { class: "award-option" },
        h("input", { type: "checkbox", checked: automatic, "data-award-action": "awardAuto", onchange: (event) => {
          const enabled = event.target.checked;
          event.target.checked = automatic;
          void writeAwards("awardAuto", { expectedRevision: awardData?.revision, enabled },
            enabled ? "Enabling automatic sync…" : "Disabling automatic sync…",
            enabled ? "Automatic sync enabled." : "Automatic sync disabled.");
        } }), "Automatically sync every 6 hours while QSO Studio is open and idle")) : null;
    let download = null;
    if (data.downloadEnabled && !data.simulated) {
      awardForm ??= buildAwardForm(station);
      download = saved ? h("details", { class: "award-account", "data-award-login": true, open: hadSavedFormOpen },
        h("summary", { text: "Use a different LoTW login or date" }), awardForm.form) : awardForm.form;
    }
    return [title, h("div", { class: "card award-settings" },
      totals ? h("div", { class: "award-totals", "aria-label": "Station confirmation summary" },
        h("div", null, h("strong", { text: totals.worked.toLocaleString() }), h("span", { text: "Worked" })),
        h("div", null, h("strong", { text: totals.confirmed.toLocaleString() }), h("span", { text: "Confirmed" })),
        h("div", null, h("strong", { text: totals.worked ? totals.percent.toLocaleString() + "%" : "—" }),
          h("span", { text: "Confirmation rate" }))) : null,
      h("p", { class: "award-meta", text: join(scope, last ? "Last applied " + last : "No confirmation report applied") }),
      gains.length ? h("p", { class: "award-gains", text: join("Last update", ...gains) }) : null,
      syncControls, download,
      data.downloadEnabled && data.sync?.available === false
        ? h("p", { class: "award-meta", text: "System credential storage is unavailable. You can use your LoTW login for a single request." }) : null,
      data.simulated ? h("p", { class: "award-meta", text: "In a dry run, use Preview import to check a local report." }) : null,
      data.readOnly ? awardNotice("Confirmation evidence is read-only. Restore the evidence file before importing reports.") : null,
      h("div", { "data-award-message": true, role: "status", class: "award-meta" }),
      data.error ? awardNotice(data.error) : null,
      stage ? h("section", { class: "award-preview", "aria-label": "LoTW import preview" },
        h("h5", { text: "Review matches" }), h("dl", null, stats.flatMap(([label, value]) =>
          [h("dt", { text: label }), h("dd", { text: value ?? "—" })])),
        h("p", { text: "Unmatched and ambiguous reports can be checked again when the station log changes. Apply or discard this preview before syncing." }),
        staleStage ? awardNotice("The log or scope changed. Preview the report again before applying.")
          : !usableStage ? awardNotice("This report has no eligible confirmation evidence to apply.") : null,
        h("div", { class: "award-actions" },
          button("awardApplyImport", "Apply confirmations", run("awardApplyImport", { id: stage.id, revision: stage.revision },
            "Saving confirmations…", "Confirmations applied."), true),
          button("awardCancelImport", "Discard preview", run("awardCancelImport", null, "Discarding preview…", "Preview discarded.")))) : null,
      h("div", { class: "award-file-import" },
        h("p", { text: "To import manually, save an LoTW confirmation report named lotw.adi in the imports folder." }),
        h("div", { class: "award-actions" },
          button("awardOpenImports", "Open imports folder", run("awardOpenImports", null, "Opening imports…", "Imports folder opened.")),
          button("awardPreviewImport", "Preview import", run("awardPreviewImport", null, "Checking the report…", "Import preview ready.")))),
      data.excluded || data.issues?.length ? h("details", { class: "award-exclusion-details", "data-award-exclusions": true,
        open: hadExclusionsOpen, ontoggle: data.excluded ? loadAwardExclusions : null },
        h("summary", { text: data.excluded ? `Review exclusions (${data.excluded.toLocaleString()})` : "Review exclusions" }),
        data.issues?.length ? h("ul", null, data.issues.map((issue) => h("li", { text: issue }))) : null,
        h("div")) : null)];
  });
  if (data && awardForm?.form.isConnected) updateAwardForm(awardForm, data);
  if (focused?.isConnected && document.activeElement !== focused) focused.focus({ preventScroll: true });
  const status = root.querySelector("[data-award-message]");
  if (status) {
    const message = awardBusy ? awardMessage : data?.busy ? "Checking LoTW confirmations…"
      : awardMessageError ? join(awardMessage, awardMessage.startsWith("Confirmations applied.") ? data?.sync?.error : "")
      : data?.sync?.error || awardMessage || (data?.loading ? "Loading station evidence…" : "");
    if (status.textContent !== message) status.textContent = message;
    status.classList.toggle("warn", !awardBusy && !data?.busy && (awardMessageError || !!data?.sync?.error));
  }
  for (const control of root.querySelectorAll("[data-award-action]")) {
    control.disabled = !awardActionEnabled(control.dataset.awardAction, data)
      || (control.dataset.awardSavedSync === "1" && !data?.sync?.available);
  }
}

async function loadStats() {
  const key = seen.stats, el = $("statsBody");
  let d;
  if (waiting(el)) waitMsg(el, false, "statistics");
  try { d = await getJSON("/api/stats"); } catch { if (key === seen.stats) { delete seen.stats; if (waiting(el)) waitMsg(el, true, "statistics"); } return; }
  if (page !== "stats" || awardSubview !== "overview" || key !== seen.stats) return;
  el._sig = "stats";
  if (!d.total) { el.replaceChildren(h("div", { class: "empty", text: "No QSOs logged yet. Statistics come from your log." })); return; }
  const perDay = h("div", { class: "card" }, h("h3", null, "QSOs per day", h("small", { text: `Last ${d.perDay.length} days, UTC` })));
  const byHour = h("div", { class: "card" }, h("h3", null, "Hour of day", h("small", { text: "UTC" })));
  el.replaceChildren(
    tilesEl(d.tiles), perDay,
    h("div", { class: "two" },
      h("div", { class: "card" }, h("h3", { text: "By band" }), hbars(d.byBand)),
      h("div", { class: "card" }, h("h3", { text: "By continent" }), hbars(d.continents))),
    h("div", { class: "two" }, byHour, h("div", { class: "card" }, h("h3", { text: "Top countries" }), hbars(d.topCountries))),
    h("div", { class: "card" }, h("h3", { text: "This session" }),
      h("div", { class: "kv" }, d.session.flatMap(([k, v]) => [h("span", { class: "k", text: k }), h("span", { text: v })]))));
  chart(canvasFor(perDay, 170), { values: d.perDay.map((x) => x.count), labels: d.perDay.map((x) => { const [, m, dd] = x.day.split("-"); return `${+m}/${+dd}`; }) });
  const hours = Array.from({ length: 24 }, (_, i) => (d.byHour.find((x) => +x.label === i) || { count: 0 }).count);
  chart(canvasFor(byHour, 170), { values: hours, labels: hours.map((_, i) => (i % 6 === 0 ? String(i).padStart(2, "0") + ":00" : "")), xLabelEvery: 1 });
}

// ---------------------------------------------------------------- Activity

let EVENTS = [], eventsSeq = 0, eventsLoaded = false, eventsError = false;
function renderEvents() {
  $("actCopy").disabled = !EVENTS.length;
  fill($("actList"), JSON.stringify([EVENTS, eventsLoaded, eventsError]), () => !EVENTS.length
    ? h("div", { class: "empty", role: "status", text: eventsError ? "Couldn't load activity. Retrying…" : eventsLoaded ? "No activity yet." : "Loading…" })
    : EVENTS.map((e) => h("div", { class: "a-item" }, h("span", { class: "t", text: e.t }), h("span", { text: e.text }))));
}
async function loadEvents() {
  const seq = ++eventsSeq;
  let d;
  try { d = await getJSON("/api/events"); } catch { if (seq === eventsSeq) { delete seen.events; eventsError = true; renderEvents(); } return; }
  if (seq !== eventsSeq) return;
  EVENTS = d.events; eventsLoaded = true; eventsError = false;
  renderEvents();
}

/** Text to the clipboard: the Clipboard API where the page may use it (this computer), else the
 *  older copy command (a phone on http://). */
async function copyText(text) {
  try { if (navigator.clipboard && window.isSecureContext) { await navigator.clipboard.writeText(text); return true; } } catch {}
  const t = h("textarea", { readonly: true, style: "position:fixed;opacity:0;top:0;left:0" });
  t.value = text;
  document.body.append(t);
  t.select();
  let ok = false;
  try { ok = document.execCommand("copy"); } catch {}
  t.remove();
  return ok;
}
$("actCopy").addEventListener("click", async () => {
  // Oldest first, as a log reads.
  const text = EVENTS.slice().reverse().map((e) => `${e.t}  ${e.text}`).join("\n");
  toast((await copyText(text)) ? `Copied ${EVENTS.length} lines` : "Couldn't copy");
});

const supportReport = $("supportReport");
supportReport.hidden = !loopbackPage;
supportReport.addEventListener("click", async () => {
  supportReport.disabled = true;
  try {
    const response = await fetch("/api/support-report", {
      method: "POST", headers: { "Content-Type": "application/json" }, body: "{}",
    });
    if (!response.ok || !(await copyText(await response.text()))) throw new Error();
    toast("Support report copied");
  } catch {
    toast("Couldn't copy support report");
  } finally {
    supportReport.disabled = false;
  }
});

// ---------------------------------------------------------------- PSK Reporter

const SNR_HUE = (snr) => (snr == null ? "#8e8e93" : snr >= -10 ? STATUS_COLOR.good : snr >= -17 ? STATUS_COLOR.warning : STATUS_COLOR.serious);
let pskMap = null, pskSeq = 0, pskFramed = "";
async function loadPSK() {
  const win = pref("pskWindow", 3600), all = pref("pskAll", false), sort = pref("pskSort", "latest");
  const seq = ++pskSeq, body = $("pskBody");
  let d;
  if (waiting(body)) waitMsg(body, false, "PSK Reporter");
  try { d = await getJSON(`/api/psk?window=${win}&all=${all ? 1 : 0}`); } catch {
    if (seq === pskSeq) { delete seen.psk; if (waiting(body)) waitMsg(body, true, "PSK Reporter"); }
    return;
  }
  if (seq !== pskSeq || page !== "psk" || (fieldBatterySaver() && document.hidden)) return;
  const redo = () => { delete seen.psk; loadPSK(); };
  segment($("pskWindow"), d.windows.map((w) => [w.s, w.label]), d.window, (v) => { setPref("pskWindow", +v); redo(); }, false, "Time window");
  segment($("pskScope"), [[false, d.band], [true, "All bands"]], d.allBands, (v) => { setPref("pskAll", v === true || v === "true"); redo(); }, false, "Bands");

  $("pskTop").replaceChildren(
    h("div", { class: "card" },
      h("div", { class: "summary", style: "align-items:center" },
        h("div", { class: "sun st-" + d.status, html: ICON.psk }),
        h("div", { class: "h", style: "flex:1;min-width:0", text: d.headline + (d.loading ? " …" : "") })),
      h("div", { class: "summary-body" },
        fieldBatterySaver() ? h("div", { class: "d" },
          "Automatic refresh paused. PSK Reporter allows one update every 5 minutes. ",
          h("button", { class: "btn small", disabled: d.loading, onclick: async () => {
            if (await act("refreshPSK") && page === "psk") loadPSK();
          } }, "Refresh")) : null,
        d.detail && (d.updated || (!fieldBatterySaver() && !d.error)) ? h("div", { class: "d", text: d.detail }) : null,
        d.error ? h("div", { class: "d", text: d.error }) : null,
        d.updated ? h("div", { class: "hint", style: "margin-top:4px", text: "Updated " + d.updated + (fieldBatterySaver() ? "" : " · checked every 5 minutes") }) : null)),
    tilesEl(d.tiles));

  // The map: made once, its dots redrawn.
  if (!pskMap) { pskMap = newMap($("pskMap")); pskMap.setMinZoom(0); tiles(pskMap, "detailed"); }      // 0: the whole world fits a phone
  const layer = pskMap._layer, homeLon = d.home ? d.home.at[1] : 0, pts = [];
  layer.clearLayers();
  for (const r of d.receivers.slice().reverse()) {          // newest drawn last, on top
    if (!r.at) continue;
    const at = near(r.at, homeLon); pts.push(at);
    L.circleMarker(at, { radius: 4.5, color: "#fff", weight: 0.8, fillColor: SNR_HUE(r.snr), fillOpacity: 0.95 })
      .bindPopup(`<b>${escapeHTML(r.call)}</b> ${escapeHTML(dB(r.snr))}<br>${escapeHTML(join(r.country, r.region))}<br>${escapeHTML(join(r.dist, r.band, r.ago))}`)
      .addTo(layer);
  }
  if (d.home) { L.marker(d.home.at, { icon: homeIcon(), interactive: false }).addTo(layer); pts.push(d.home.at); }
  pskMap.invalidateSize();                                  // its size, before framing (the page was hidden)
  const frameKey = `${d.window}|${d.allBands}|${d.band}|${pts.length > 1}`;
  if (pskFramed !== frameKey && pts.length) {
    pskFramed = frameKey;
    if (pts.length > 1) pskMap.fitBounds(pts, { padding: [24, 24], maxZoom: 6, animate: !fieldBatterySaver() }); else pskMap.setView(pts[0], 4, { animate: !fieldBatterySaver() });
  }

  const list = d.receivers.slice();
  if (sort === "farthest") list.sort((a, b) => (b.km ?? -1) - (a.km ?? -1));
  if (sort === "strongest") list.sort((a, b) => (b.snr ?? -99) - (a.snr ?? -99));
  const sortSeg = h("div", { class: "seg seg-small" });
  segment(sortSeg, [["latest", "Latest"], ["farthest", "Farthest"], ["strongest", "Strongest"]], sort, (v) => { setPref("pskSort", v); redo(); }, false, "Sort receivers");
  body._sig = "psk";
  body.replaceChildren(
    h("div", { class: "two" },
      h("div", { class: "card" }, h("h3", { text: "Receivers by band" }), d.byBand.length ? hbars(d.byBand) : h("div", { class: "hint", text: "—" })),
      h("div", { class: "card" }, h("h3", { text: "By continent" }), d.byContinent.length ? hbars(d.byContinent) : h("div", { class: "hint", text: "—" }))),
    h("div", { class: "card" }, h("h3", null, "Both ways", h("small", { text: "them hearing you vs. you hearing them" })),
      h("div", { class: "d", style: "margin-bottom:8px", text: d.compareText }),
      d.pairs.length ? h("table", { class: "pairs" },
        h("tr", null, h("th", { scope: "col", text: "Station" }), h("th", { scope: "col", class: "num", text: "They hear you" }), h("th", { scope: "col", class: "num", text: "You hear them" }), h("th", { scope: "col", class: "num", text: "Diff" })),
        d.pairs.map((p) => h("tr", null, h("td", { class: "call", text: p.call }), h("td", { class: "num", text: p.them + " dB" }), h("td", { class: "num", text: p.me + " dB" }),
          h("td", { class: "num" + (p.them - p.me <= -6 ? " bad" : ""), text: (p.them - p.me >= 0 ? "+" : "−") + Math.abs(p.them - p.me) + " dB" })))) : null),
    h("div", { class: "psk-listhead" }, h("h3", { text: `Receivers (${d.total})` + (d.total > d.receivers.length ? `, latest ${d.receivers.length}` : "") }), sortSeg),
    h("div", { class: "list cards" }, list.length ? list.map((r) => h("div", { class: "r-item" },
      h("span", { class: "kbar", style: "background:" + SNR_HUE(r.snr) }),
      h("div", { class: "mid" },
        h("div", { class: "top" }, h("span", { class: "call", text: r.call })),
        h("div", { class: "sub", text: join(r.country, r.region) }),
        h("div", { class: "sub", text: join(r.dist, r.grid) })),
      h("div", { class: "right" }, h("b", { style: "color:" + SNR_HUE(r.snr), text: dB(r.snr) }), h("div", { text: r.band }), h("div", { text: r.ago }))))
      : h("div", { class: "empty", text: "No one has reported you in this time. Reports show 5–10 minutes after you transmit." })),
    h("div", { class: "hint", style: "margin:10px 4px", text: "From PSK Reporter (pskreporter.info): reports uploaded by stations running WSJT-X, JTDX and skimmers. Only your call sign is sent." }));
}

// ---------------------------------------------------------------- Propagation

const propViews = { station: "pathBody", scout: "scoutBody", weather: "propBody" };
let propView = pref("propView", "weather");
if (!Object.hasOwn(propViews, propView)) propView = "weather";
let propTimer = 0, weatherSeq = 0, pathSeq = 0, scoutSeq = 0;
let paths = null, pathError = false, pathBand = "", pathMode = "", pathDestination = "";
let scout = null, scoutError = false, scoutBands = [], scoutPreset = "standard", scoutPending = false;
let showOperatingHistory = false;
const isPropView = (view) => page === "prop" && propView === view;
const propagationOnline = () => $("offline").hidden && !document.body.classList.contains("stale");
const propButton = (label, onclick, disabled = false, style = "") =>
  h("button", { type: "button", class: "btn small " + style, onclick, disabled }, label);
const propNote = (text) => h("p", { class: "prop-note", text });
const propStatus = (text) => h("div", { class: "card prop-status", role: "status", text });
const dialLabel = (hz) => hz ? `${(hz / 1e6).toFixed(6)} MHz` : "Waiting for verified dial";
const utcTime = (seconds) => seconds ? new Date(seconds * 1000).toISOString().slice(11, 16) + " UTC" : "";
const utcWindow = (hour) => `${String(hour).padStart(2, "0")}:00–${String((hour + 1) % 24).padStart(2, "0")}:00 UTC`;
const equivalentTime = (seconds) => seconds >= 60 ? `${+(seconds / 60).toFixed(1)} min` : `${seconds || 0} s`;
const plural = (count, noun) => `${count} ${noun}${count === 1 ? "" : "s"}`;

function leavePropagation() {
  clearTimeout(propTimer);
  weatherSeq++;
  pathSeq++;
  scoutSeq++;
}
function clearPrivatePathState() {
  leavePropagation();
  paths = scout = null;
  pathError = scoutError = false;
  pathBand = pathMode = pathDestination = "";
  scoutBands = [];
  showOperatingHistory = false;
  settingsSeq++;
  for (const key of ["paths", "scout", "settings", "prop"]) delete seen[key];
  for (const id of ["pathBody", "scoutBody", "setBody"]) {
    $(id).replaceChildren();
    delete $(id)._sig;
  }
  if (sheetDone) closeSheet(false);
  if (page === "prop") renderPropagation();
}
function openPropagation(view, goal = null) {
  leavePropagation();
  if (goal && view === "station") {
    pathBand = goal.bands.includes(S.band) ? S.band : goal.bands[0] || "";
    pathMode = goal.modes.includes(S.mode.name) ? S.mode.name : goal.modes[0] || "";
    pathDestination = goal.kind === "entity" && goal.targets.length === 1 ? goal.targets[0] : "";
    paths = null;
  }
  if (goal && view === "scout") scoutBands = goal.bands.slice(0, 6);
  propView = view;
  setPref("propView", view);
  if (page !== "prop") setPage("prop");
  else {
    renderPropagation();
    fetchForPage(true);
  }
}
for (const button of document.querySelectorAll(".prop-views button")) {
  button.addEventListener("click", () => {
    if (propView !== button.dataset.prop) openPropagation(button.dataset.prop);
  });
}
function renderPropagation() {
  for (const button of document.querySelectorAll(".prop-views button")) {
    const selected = button.dataset.prop === propView;
    button.classList.toggle("on", selected);
    button.setAttribute("aria-pressed", String(selected));
    $(propViews[button.dataset.prop]).hidden = !selected;
  }
  if (propView === "station") renderPaths();
  if (propView === "scout") renderScout();
}

const pathScope = () => [pathBand || S?.band, pathMode || S?.mode.name];
const pathKey = () => JSON.stringify([S?.versions.paths, S?.versions.psk, S?.versions.goals, S?.privacy,
  S?.scout?.locked, S?.band, S?.mode.name, pathDestination, ...pathScope(), Math.floor(Date.now() / 30000)]);
async function loadPaths() {
  const seq = ++pathSeq, key = pathKey();
  if (S.privacy) { renderPaths(); return; }
  const [band, mode] = pathScope();
  try {
    const query = new URLSearchParams({ mode });
    if (band && S.bands.includes(band)) query.set("band", band);
    if (pathDestination) query.set("destination", pathDestination);
    const result = await getJSON("/api/paths?" + query);
    if (seq !== pathSeq || !isPropView("station") || key !== pathKey()) return;
    if (result.stale) { delete seen.paths; return; }
    paths = result;
    pathError = false;
  } catch {
    if (seq !== pathSeq || !isPropView("station")) return;
    pathError = true;
    delete seen.paths;
  }
  renderPaths();
}
function pathSelect(label, value, choices, choose) {
  return h("label", { class: "prop-select" }, label,
    h("select", { class: "select", "data-focus-key": label, onchange: (e) => choose(e.target.value) },
      choices.map(([key, text]) => new Option(text, key, false, key === value))));
}
function selectDestination(value) {
  pathDestination = value;
  paths = null;
  renderPaths();
  fetchForPage(true);
}
function changePathScope(band, mode) {
  pathBand = band;
  pathMode = mode;
  pathError = false;
  paths = null;
  renderPaths();
  fetchForPage(true);
}
function pathHistory(history, destination) {
  if (history?.status === "unavailable") return "Listening history is unavailable.";
  if (history?.status === "clearing" || history?.status === "loading") return "Updating listening history…";
  const base = destination?.baseline;
  if (!base?.daysMonitored) return history?.enabled
    ? "No comparable listening days in the last 30 days."
    : "Listening history recording is off.";
  return `${base.daysHeard} of ${plural(base.daysMonitored, "monitored day")} heard · ${equivalentTime(base.equivalentSeconds)} equivalent listening.`;
}
function renderPaths() {
  const el = $("pathBody"), s = S;
  if (s?.privacy || paths?.private) {
    fill(el, "private", () => propStatus("My station is hidden while Privacy mode is on."));
    return;
  }
  if (!s) {
    fill(el, "loading state", () => propStatus("Waiting for station state…"));
    return;
  }
  const [band, mode] = pathScope();
  const d = paths?.band === band && paths?.mode === mode ? paths : null;
  const destinations = d?.destinations || [];
  const target = pathDestination ? destinations.find((p) => p.name === pathDestination) : destinations[0];
  const current = d?.status === "current" && s.now < d.freshUntil && !pathError && propagationOnline()
    && band === s.band && mode === s.mode.name && !s.scout?.locked;
  const latest = utcTime(d?.latestSampleAt);
  if (!$("pathControls")) {
    el.replaceChildren(
      h("div", { class: "prop-heading" }, h("h2", { text: "My station" }), h("div", { id: "pathControls", class: "prop-controls" })),
      h("div", { id: "pathDestinations", class: "prop-destinations" }),
      h("div", { id: "pathEvidence" }));
  }
  fill($("pathControls"), JSON.stringify([pathBand, pathMode, s.bands, s.modes]), () => [
    pathSelect("Band", pathBand, [["", "Station band"], ...s.bands.map((b) => [b, b])], (value) => changePathScope(value, pathMode)),
    pathSelect("Mode", pathMode, [["", "Station mode"], ...s.modes.map((m) => [m, m])], (value) => changePathScope(pathBand, value)),
  ]);
  const names = (d?.choices || destinations.map((p) => p.name)).map((name) => [name, name]);
  if (pathDestination && !names.some(([name]) => name === pathDestination)) names.push([pathDestination, pathDestination]);
  fill($("pathDestinations"), JSON.stringify([names, pathDestination, !!target]), () => names.length ? [
    pathSelect("Destination", pathDestination, [["", "Best available evidence"], ...names], selectDestination),
    d && pathDestination && !target ? propNote("No observations for this destination in the selected scope.") : null,
  ] : []);
  fill($("pathEvidence"), JSON.stringify([{ ...d, asOf: null }, band, mode, current, pathDestination, pathError]), () => {
    if (!d) return propStatus(pathError ? "Couldn't load listening evidence. Retrying…" : "Collecting listening evidence…");
    const state = current ? "Recent local listening" : latest ? `Last sampled at ${latest}` : "No monitoring coverage";
    const evidence = target?.active && current ? `${target.name} is active on ${band} ${mode}.`
      : target?.uniqueCalls ? `${target.name} was heard on ${band} ${mode}.`
        : target ? `${target.name} · ${band} ${mode}` : `Collecting local evidence on ${band} ${mode}.`;
    const details = target ? join(
      target.matchesGoal && current ? "Matches active goal" : "",
      target.uncommon && current ? "Uncommon here" : "",
      target.trendDb != null && current ? `${dB(target.trendDb)} across repeat stations` : "") : "";
    const heard = target?.uniqueCalls
      ? `${plural(target.uniqueCalls, "distinct call")} across ${plural(target.qualifyingPeriods, "period")}.`
      : target && d.monitoredPeriods ? `No recent decodes from ${target.name}.`
      : d.uniqueCalls ? `${plural(d.uniqueCalls, "distinct call")} across this band and mode.`
        : d.monitoredPeriods ? "No stations decoded in the sampled periods." : "Waiting for usable receive periods.";
    const reports = target?.heardYou;
    const otherOpenings = current ? d.openings.filter((o) => o.name !== target?.name) : [];
    return [
      pathError ? propStatus("Couldn't refresh listening evidence. Retrying…") : null,
      h("article", { class: "card prop-overview" },
        h("div", { class: "prop-state", text: state }),
        h("h3", { text: evidence }),
        details ? propNote(details) : null,
        target?.log ? h("p", { class: "prop-contacts", text: join("Station log", `${target.log.worked} worked`,
          target.log.confirmed == null ? "Confirmations unknown" : `${target.log.confirmed} confirmed`,
          target.log.status === "review" ? "Needs review" : "") }) : null,
        propNote(join(plural(d.monitoredPeriods, "monitored period"), equivalentTime(d.equivalentSeconds) + " equivalent listening",
          d.excludedPeriods ? plural(d.excludedPeriods, "excluded period") : "",
          d.source === "scout" ? "Scout sample" : "")),
        d.incompletePeriods ? propNote(`Decode lists were truncated in ${plural(d.incompletePeriods, "period")}.`) : null,
        d.droppedPeriods ? propNote(`The listening recorder missed ${plural(d.droppedPeriods, "period")} since launch.`) : null,
        d.exclusions?.length ? h("details", { class: "prop-exclusions" },
          h("summary", { text: "Why periods were excluded" }),
          h("ul", null, d.exclusions.map((e) => h("li", { text: `${e.reason} · ${e.periods}` })))) : null),
      otherOpenings.length ? h("div", { class: "prop-actions prop-openings" },
        h("span", { class: "prop-state", text: "Active now" }),
        otherOpenings.map((o) => propButton(join(o.name, plural(o.calls, "call"),
          o.currentCqs ? plural(o.currentCqs, "CQ") : ""), () => selectDestination(o.name)))) : null,
      h("div", { class: "prop-evidence" },
        h("article", { class: "card prop-card" }, h("h3", { text: "Heard here" }),
          propNote(join(d.source === "scout" ? "Scout receiver sample" : "Local receiver", utcTime(target?.lastHeardAt) || latest)),
          h("p", { text: heard }),
          current && target?.currentCqs ? propNote(`${plural(target.currentCqs, "CQ")} in the latest period.`) : null,
          target?.stations?.length ? h("div", { class: "prop-actions" },
            current ? propButton("Live roster", () => {
              if (S.privacy || S.now >= d.freshUntil || S.band !== band || S.mode.name !== mode || !propagationOnline()) return;
              rosterPath = { name: target.name, band, mode };
              potaRosterSpot = null;
              rosterGoalId = null;
              ROSTER = null;
              $("rList").replaceChildren();
              delete $("rList")._sig;
              $("rCaption").textContent = "";
              updateCallFilter("");
              setPage("roster");
            }) : null,
            propButton(current ? "View sample" : "Review sample", () => showPathStations(target))) : null),
        h("article", { class: "card prop-card" }, h("h3", { text: "Heard you" }),
          propNote(join("PSK Reporter", utcTime(reports?.latestAt) || (d.psk?.lastFetchAt ? `Checked ${utcTime(d.psk.lastFetchAt)}` : ""))),
          h("p", { text: reports?.receivers ? `${plural(reports.receivers, "receiver")} reported your signal.` : "No recent reports." }),
          propNote(`Reports can take ${d.psk?.delayMinutes || 10} minutes to arrive.`),
          propButton("View reports", () => setPage("psk"))),
        h("article", { class: "card prop-card" }, h("h3", { text: "History" }),
          propNote("Past 30 days · comparable listening during this UTC hour"),
          h("p", { text: pathHistory(d.history, target) }),
          target?.hours?.length ? propButton("View UTC hours", () => showPathHours(target)) : null)),
      h("div", { class: "prop-actions" },
        target && s.bands.includes(band) ? propButton("Create goal", () => {
          if (S.privacy || S.swrAlert || !$("offline").hidden) return;
          setPage("goals");
          openGoalEditor(null, { kind: "entity", target: target.name, bands: [band], modes: [mode],
            completion: target.log?.status === "worked" ? "confirmed" : target.log?.status === "unworked" ? "worked" : "watch" });
        }) : null,
        propButton("Scout bands", () => openPropagation("scout", { bands: band ? [band] : [] })),
        s.local ? propButton("Operating record", () => {
          showOperatingHistory = true;
          setPage("settings");
        }) : null),
    ];
  });
}
function showPathStations(target) {
  if (S?.privacy || S?.swrAlert) return;
  sheet({ title: `${target.name} · Recent stations`,
    text: "Local decodes from the recent listening sample.",
    content: h("ul", { class: "prop-sample-list" }, target.stations.map((s) => h("li", null,
      h("b", { class: "mono", text: s.call }), h("span", { text: join(s.grid, dB(s.snr), s.cq ? "CQ" : "", utcTime(s.lastHeardAt),
        watchInfo(s), s.heardYouAt ? `Reported you at ${utcTime(s.heardYouAt)}` : "") })))) });
}
async function showPathHours(target) {
  if (S?.privacy || S?.swrAlert) return;
  const hours = target.hours.filter((hour) => hour.daysMonitored > 0);
  const grid = h("div", { class: "prop-hour-grid", role: "img", "aria-label": "UTC hour grid. Exact values follow in a list." },
    Array.from({ length: 24 }, (_, hour) => {
      const entry = hours.find((value) => value.hour === hour);
      const heard = entry ? entry.daysHeard / entry.daysMonitored * 36 + 8 : 0;
      return h("div", { class: "prop-hour", "aria-hidden": "true", style: `--heard: ${heard}%` },
        h("span", { text: String(hour).padStart(2, "0") }), h("b", { text: entry ? `${entry.daysHeard}/${entry.daysMonitored}` : "—" }));
    }));
  const details = h("div", { class: "prop-hour-details" });
  sheet({
    title: `${target.name} · UTC hours`,
    text: "Days heard out of days monitored. An hour counts after five equivalent minutes of listening that day.",
    content: hours.length ? h("div", null, grid, h("ul", { class: "prop-sample-list", "aria-label": "UTC hour observations" },
      hours.map((entry) => h("li", null, h("b", { text: utcWindow(entry.hour) }),
        h("span", { text: `${entry.daysHeard} of ${entry.daysMonitored} days heard · ${equivalentTime(entry.equivalentSeconds)}` })))), details)
      : propNote("No hours with comparable listening time."),
  });
  if (!hours.length) return;
  const [band, mode] = pathScope();
  try {
    const query = new URLSearchParams({ band, mode, destination: target.name });
    const result = hours.every((h) => Array.isArray(h.dates)) ? { destinations: [target] } : await getJSON("/api/paths?" + query);
    if (!details.isConnected || !isPropView("station") || S?.privacy || S?.swrAlert || result.private) return;
    if (result.stale) { details.append(propNote("The listening scope changed. Reopen this view to see the latest dates.")); return; }
    const dated = result.destinations.find((entry) => entry.name === target.name)?.hours.filter((hour) => hour.dates?.length) || [];
    for (const hour of dated) {
      details.append(h("details", null,
        h("summary", { text: `Dates for ${utcWindow(hour.hour)}` }),
        h("ul", { class: "prop-sample-list" }, hour.dates.map((entry) => h("li", {
          text: join(entry.day, entry.heard ? "Heard" : "No qualifying reception", equivalentTime(entry.equivalentSeconds)),
        })))));
    }
  } catch {
    if (details.isConnected) details.append(propNote("Couldn't load the detailed dates."));
  }
}

const scoutPhase = (phase, simulated, auto) => ({
  preflight: "Waiting for radio",
  moving: simulated ? "Moving simulated radio" : auto ? "Tuning the radio" : "Set the radio dial",
  settling: "Waiting for a complete receive period",
  listening: "Listening",
  returning: simulated || auto ? "Returning" : "Return the radio dial",
  finished: "Restored",
  stopped: "Stopped",
  checkDial: "Check dial",
}[phase] || "Waiting for radio");
const scoutBlockedActions = new Set(["ft2Dial",
  "start", "callCQ", "call", "callStation", "tune", "autotune", "mode", "band",
  "set", "manual", "strategy", "importWSJTX", "testSound", "txFreq", "rxFreq", "clearSpot",
]);
const canStopScout = (phase) => ["preflight", "moving", "settling", "listening"].includes(phase);
const scoutKey = () => JSON.stringify([S?.versions.scout, S?.band, S?.mode.name, S?.privacy, Math.floor(Date.now() / 3000)]);
async function loadScout() {
  const seq = ++scoutSeq, privacy = S?.privacy;
  try {
    const result = await getJSON("/api/scout");
    if (seq !== scoutSeq || !isPropView("scout") || privacy !== S?.privacy) return;
    scout = result;
    scoutError = false;
  } catch {
    if (seq !== scoutSeq || !isPropView("scout")) return;
    scoutError = true;
    delete seen.scout;
  }
  renderScout();
}
function scoutSelection() {
  return scoutBands.filter((name) => scout?.bands?.some((b) => b.band === name));
}
function scoutCanStart() {
  return scout?.local && !scout.readiness && !!scout.dialHz && !scoutPending && !scoutError && !S?.scout?.locked
    && !canStopScout(scout.survey?.phase) && !["returning", "checkDial"].includes(scout.survey?.phase)
    && !S?.swrAlert && !S?.notice && !rxLocked() && propagationOnline() && scoutSelection().length > 0;
}
const scoutListenSeconds = () => scoutPreset === "quick" ? 30 : 60;
async function changeScout(action, value = null) {
  if (scoutPending || !propagationOnline()) return;
  scoutPending = true;
  $("topScoutStop").disabled = true;
  if (isPropView("scout")) renderScout();
  await act(action, value);
  await refreshState();
  if (isPropView("scout")) await loadScout();
  scoutPending = false;
  $("topScoutStop").disabled = !propagationOnline();
  if (isPropView("scout")) renderScout();
}
$("topScoutStop").addEventListener("click", () => changeScout("scoutStop"));

async function confirmScout() {
  if (!scoutCanStart()) return;
  const { dialHz, mode, simulated } = scout;
  const bands = scoutSelection(), preset = scoutPreset;
  const plan = bands.map((name) => {
    const item = scout.bands.find((entry) => entry.band === name);
    return join(name, dialLabel(item.dialHz));
  });
  const valid = () => isPropView("scout") && scoutCanStart() && S.mode.name === mode
    && scout.mode === mode && scout.dialHz === dialHz;
  const result = sheet({
    title: "Start receive-only survey?",
    text: join(mode, `${scoutListenSeconds()} s per band plus retuning and alignment`,
      `Return to ${dialLabel(dialHz)}`,
      simulated ? "The simulated radio follows the survey automatically." : "The radio is tuned to each frequency and back to the original dial. If it doesn't follow, set the dial when prompted."),
    msg: plan.join("\n") + "\n\nQSO, Tune and band controls are paused until the survey ends and the return dial is verified.",
    actions: [{ label: "Start receive-only survey", value: "scout", cls: "primary" }],
  });
  sheetUpdate = () => {
    if (S.swrAlert || S.notice) { closeSheet(false); return; }
    $("sheet").querySelector('[data-choice="scout"]').disabled = !valid();
  };
  if (await result && valid()) await changeScout("scoutStart", JSON.stringify({ bands, preset, dialHz, mode }));
}
function scoutSetup(d, locked) {
  const selection = scoutSelection();
  const change = (name, checked) => {
    if (checked) scoutBands.push(name);
    else scoutBands = scoutBands.filter((band) => band !== name);
    updateScoutSetup();
  };
  return h("article", { class: "card prop-scout-setup" },
    h("h3", { text: "Survey setup" }),
    propNote(join(d.mode, dialLabel(d.dialHz), d.simulated ? "Simulated radio" : "Tuned over CAT")),
    !d.simulated ? propNote("Scout checks the dial frequency only. Check your VFO, split, antenna and data mode before operating again.") : null,
    d.readiness ? propNote(d.readiness) : null,
    !d.local ? propNote("Start a survey on the station computer. You can watch and stop it here.") : null,
    d.local ? h("fieldset", { class: "prop-field", disabled: locked || scoutPending },
      h("legend", { text: "Bands to sample in selection order" }),
      h("div", { class: "prop-bandlist" }, d.bands.map((item) =>
        h("label", { class: "prop-bandcheck" },
          h("input", { type: "checkbox", value: item.band, checked: selection.includes(item.band), "data-focus-key": item.band,
            onchange: (e) => change(item.band, e.target.checked) }),
          h("span", null, h("b", { text: item.band }), h("small", { text: dialLabel(item.dialHz) }))))),
      d.bands.length ? propNote("Choose up to six bands supported by your radio and antenna.") : propNote("No bands available for this mode."),
      pathSelect("Listening per band", scoutPreset, [["quick", "Quick · 30 s"], ["standard", "Standard · 60 s"]],
        (value) => { scoutPreset = value; updateScoutSetup(); }),
      h("div", { id: "scoutEstimate", class: "prop-note", role: "status" }),
      h("div", { class: "prop-actions" }, h("button", {
        type: "button", id: "scoutStart", class: "btn primary", onclick: confirmScout,
      }, "Review receive-only survey"))) : null);
}
function updateScoutSetup() {
  const start = $("scoutStart");
  if (!start) return;
  const selection = scoutSelection();
  start.disabled = !scoutCanStart();
  for (const field of $("scoutSetup").querySelectorAll("input[type=checkbox]")) field.disabled = !field.checked && selection.length >= 6;
  $("scoutEstimate").textContent = selection.length
    ? `${selection.join(" → ")} · ${equivalentTime(selection.length * scoutListenSeconds())} listening, plus retuning and alignment.`
    : "Select bands to see the plan.";
}
function renderScout() {
  const root = $("scoutBody"), d = scout;
  if (!d) {
    fill(root, "scout waiting " + scoutError, () => propStatus(scoutError ? "Couldn't load Band Scout. Retrying…" : "Loading Band Scout…"));
    return;
  }
  const locked = !!S?.scout?.locked;
  if (!$("scoutSetup")) {
    root.replaceChildren(h("h2", { class: "prop-heading", text: "Band Scout" }),
      h("div", { id: "scoutProgress" }), h("div", { id: "scoutResults" }), h("div", { id: "scoutSetup" }));
  }
  $("scoutSetup").hidden = locked;
  fill($("scoutSetup"), JSON.stringify([d.bands, d.mode, d.dialHz, d.local, d.readiness, d.simulated, locked, scoutPending,
    scoutSelection().join("|")]), () => scoutSetup(d, locked));
  updateScoutSetup();
  const survey = d.survey;
  fill($("scoutProgress"), JSON.stringify([survey?.phase, survey?.reason, survey?.legIndex, survey?.originalHz, survey?.finalHz,
    survey?.legs[survey?.legIndex]?.dialHz, survey?.legs.length, survey?.autoDial, d.simulated, d.local, scoutPending, propagationOnline(), scoutError]),
  () => {
    if (!survey) return scoutError ? propStatus("Couldn't refresh Band Scout. Retrying…") : [];
    const leg = survey.legs[survey.legIndex], phase = survey.phase;
    const auto = d.simulated || survey.autoDial;
    const guidance = phase === "moving" ? (auto ? `Tuning to ${dialLabel(leg?.dialHz)}` : `Set your radio to ${dialLabel(leg?.dialHz)}`)
      : phase === "returning" && auto ? `Returning to ${dialLabel(survey.originalHz)}`
      : phase === "returning" || phase === "checkDial" ? (survey.originalHz ? `Return to ${dialLabel(survey.originalHz)}` : "Original dial unavailable")
        : phase === "finished" || phase === "stopped" ? join(survey.finalHz ? dialLabel(survey.finalHz) : "", "Operating stopped") : "";
    return [
      scoutError ? propStatus("Couldn't refresh Band Scout. Retrying…") : null,
      h("article", { class: "card prop-overview" },
        h("div", { class: "prop-state", role: "status", text: scoutPhase(phase, d.simulated, survey.autoDial) }),
        h("h3", { text: guidance || (leg && locked ? `${leg.band} · Band ${survey.legIndex + 1} of ${survey.legs.length}` : "Receive-only survey") }),
        locked && survey.originalHz ? propNote(`Return dial ${dialLabel(survey.originalHz)}`) : null,
        survey.reason ? propNote(survey.reason) : null,
        canStopScout(phase) ? propButton("Stop scout", () => changeScout("scoutStop"), scoutPending || !propagationOnline(), "danger-outline") : null,
        phase === "checkDial" && d.local ? propButton("Verify return dial", () => changeScout("scoutVerify"), scoutPending || !propagationOnline() || !!S?.swrAlert) : null),
    ];
  });
  fill($("scoutResults"), JSON.stringify([survey?.legs, survey?.expectedPeriods, survey?.recommendedBand, survey?.rankingStale, survey?.preview, S?.privacy]), () => survey?.legs?.length
    ? [!S?.privacy && survey.preview?.length ? h("section", { class: "card prop-card" },
        h("h3", { text: "Latest Scout decodes" }),
        survey.preview.map((row) => h("div", { class: "prop-note", text: join(row.utc, row.band, signed(row.snr) + " dB", row.freq + " Hz", row.message) }))) : null,
      h("h3", { class: "prop-results-heading", text: "Survey results" }),
      survey.recommendedBand && !survey.rankingStale ? propNote(`${survey.recommendedBand} had the most useful sampled activity.`) : null,
      survey.rankingStale ? propNote("The goal or station scope changed. Goal matches reflect the time of the survey.") : null,
      h("div", { class: "prop-scout-results" }, survey.legs.map((leg) => h("article", { class: "card prop-card" },
        h("div", { class: "prop-heading" }, h("h3", { text: leg.band }), h("span", { class: "prop-state", text: ({
          pending: "Waiting", sampling: "Sampling", complete: "Sampled", incomplete: "Partial sample",
        })[leg.status] || "Waiting" })),
        propNote(join(dialLabel(leg.dialHz), utcTime(leg.startedAt), leg.endedAt ? `Ended ${utcTime(leg.endedAt)}` : "")),
        h("p", { text: `${leg.validPeriods} of ${plural(survey.expectedPeriods, "receive period")} monitored` }),
        leg.excludedPeriods ? propNote(`${plural(leg.excludedPeriods, "period")} excluded`) : null,
        leg.validPeriods ? propNote(join(plural(leg.calls, "distinct call"), plural(leg.cqs, "CQ"))) : null,
        leg.validPeriods && leg.eligibleCqs != null ? propNote(join(plural(leg.eligibleCqs, "eligible CQ"),
          `${leg.entities} ${leg.entities === 1 ? "entity" : "entities"}`,
          leg.newEntities ? `${leg.newEntities} new` : "",
          leg.goalMatches ? `${leg.goalMatches} goal ${leg.goalMatches === 1 ? "match" : "matches"}` : "")) : null)))] : []);
  sheetUpdate?.();
}

const STATUS_COLOR = { good: "#0aac23", warning: "#fbb315", serious: "#f18a59", critical: "#dc3c3d" };
const bandStatus = (s) => ({ good: "good", fair: "warning" }[String(s).toLowerCase()] || "critical");
const kpStatus = (k) => (k < 4 ? "good" : k < 5 ? "warning" : k < 7 ? "serious" : "critical");
async function loadProp() {
  const seq = ++weatherSeq;
  let d;
  try { d = await getJSON("/api/propagation"); } catch { if (seq === weatherSeq) delete seen.prop; return; }
  if (seq !== weatherSeq || !isPropView("weather")) return;
  clearTimeout(propTimer);
  if (d.loading || (!fieldBatterySaver() && !d.kp.length && !d.error)) {
    propTimer = setTimeout(() => !document.hidden && isPropView("weather") && loadProp(), 4000);
  }
  const el = $("propBody");
  const chip = (st, text, now) => h("span", { class: "chipst", style: `background:${STATUS_COLOR[st]}` + (now ? ";outline:1px solid var(--text);outline-offset:1px" : ""), text });
  const kpCard = h("div", { class: "card" }, h("h3", null, "Planetary K index", h("small", { text: "last 7 days, every 3 hours" })));
  const fluxCard = h("div", { class: "card" }, h("h3", null, "Solar flux", h("small", { text: "10.7 cm, with the 90-day mean (dashed)" })));
  const xrayCard = h("div", { class: "card" }, h("h3", null, "X-ray flux", h("small", { text: "GOES, last 24 hours" })));
  el.replaceChildren(...[
    d.error ? h("div", { class: "caption", text: d.error }) : null,
    h("div", { class: "card" },
      h("div", { class: "summary", style: "align-items:center" },
        h("div", { class: "sun st-" + d.status, html: ICON.sun }),
        h("div", { class: "h", style: "flex:1;min-width:0", text: fieldBatterySaver() && !d.updated && !d.loading ? "Space weather" : d.headline + (d.loading ? " …" : "") }),
        h("button", { class: "btn small", onclick: async () => {
          if (!await act("refreshPropagation")) return;
          if (!isPropView("weather") || seq !== weatherSeq) return;
          clearTimeout(propTimer);
          if (!document.hidden) loadProp();
        } }, "Refresh")),
      h("div", { class: "summary-body" },
        fieldBatterySaver() ? h("div", { class: "d", text: "Automatic refresh paused." }) : null,
        (!fieldBatterySaver() || d.updated || d.loading) ? h("div", { class: "d", text: d.detail }) : null,
        d.qth ? h("div", { class: "d", text: d.qth }) : null,
        d.updated ? h("div", { class: "hint", style: "margin-top:4px", text: "Updated " + d.updated }) : null)),
    tilesEl(d.tiles),
    h("div", { class: "two" },
      h("div", { class: "card" }, h("h3", { text: "Band conditions" }),
        h("table", { class: "bandtable" },
          h("tr", null, h("th", { scope: "col", text: "Bands" }), h("th", { scope: "col", class: d.isDay === true ? "now" : "", text: "☀︎ Day" }), h("th", { scope: "col", class: d.isDay === false ? "now" : "", text: "☾ Night" })),
          d.bands.map((b) => h("tr", null,
            h("td", null, h("span", { style: b.mine ? "font-weight:600" : "", text: b.group.replace("-", "–") }), b.mine ? h("span", { class: "you", text: "You" }) : null),
            h("td", null, b.day ? chip(bandStatus(b.day), b.day, d.isDay === true) : "—"),
            h("td", null, b.night ? chip(bandStatus(b.night), b.night, d.isDay === false) : "—")))),
        h("div", { class: "hint", style: "margin-top:8px", text: "Outlined: now at your station." })),
      kpCard),
    h("div", { class: "two" }, fluxCard, xrayCard),
    h("div", { class: "caption", text: "Sources: N0NBH (hamqsl.com) for indices and band conditions, NOAA SWPC for the charts. Band conditions are N0NBH's estimates from the indices, not measurements." }),
  ].filter(Boolean));
  const wd = (t) => new Date(t).toLocaleDateString(undefined, { weekday: "short" });
  const kpLabels = d.kp.map((p, i) => (i === 0 || wd(p.t) !== wd(d.kp[i - 1].t) ? wd(p.t) : ""));
  chart(canvasFor(kpCard, 180), { values: d.kp.map((p) => p.kp), labels: kpLabels, colors: d.kp.map((p) => STATUS_COLOR[kpStatus(p.kp)]), yMax: 9, yTicks: [0, 3, 5, 7, 9], rule: 5, xLabelEvery: 1 });
  kpCard.append(h("div", { class: "legend-row" }, chip("good", "Quiet–unsettled (0–3)"), chip("warning", "Active (4)"), chip("serious", "Storm (5–6)"), chip("critical", "Severe (7+)")));
  if (d.flux.length) {
    const fl = d.flux.map((p) => p.flux).concat(d.flux.map((p) => p.mean).filter((v) => v != null));
    const lo = Math.floor((Math.min(...fl) - 5) / 10) * 10, hi = Math.ceil((Math.max(...fl) + 5) / 10) * 10;
    chart(canvasFor(fluxCard, 170), {
      values: d.flux.map((p) => p.flux), line: true, line2: d.flux.map((p) => p.mean),
      yMin: lo, yMax: hi, yTicks: [lo, Math.round((lo + hi) / 2), hi],
      labels: d.flux.map((p) => new Date(p.t).toLocaleDateString(undefined, { month: "numeric", day: "numeric" })), xLabelEvery: Math.ceil(d.flux.length / 5),
    });
  }
  if (d.xray.length) {
    chart(canvasFor(xrayCard, 170), {
      values: d.xray.map((p) => p.flux), line: true, logY: [-8, -3], colors: "#f18a59",
      yTicks: [{ v: 1e-8, label: "A" }, { v: 1e-7, label: "B" }, { v: 1e-6, label: "C" }, { v: 1e-5, label: "M" }, { v: 1e-4, label: "X" }],
      labels: d.xray.map((p) => new Date(p.t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hourCycle: "h23" })), xLabelEvery: Math.ceil(d.xray.length / 5),
    });
  }
}

// ---------------------------------------------------------------- Settings

// Read the sections that are actually available on this device. Settings and
// confirmations refresh independently, so resolve the current node on selection.
const sectionHeadings = () => [...$("p-settings").querySelectorAll(".set-section > h4")];
function renderSectionJump() {
  const names = sectionHeadings().map((heading) => heading.textContent);
  fill($("sectionJump"), JSON.stringify(names), () => [
    new Option("Jump to section…", ""), ...names.map((name) => new Option(name, name)),
  ]);
}
function goToSection(heading) {
  if (!heading) return;
  $("p-settings").style.setProperty("--nav-height", $("settingsNav").offsetHeight + "px");
  heading.tabIndex = -1;
  heading.focus({ preventScroll: true });
  heading.scrollIntoView({ block: "start" });
}
// Escape closes a LoTW form without saving it.
$("setBody").addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  const form = e.target.closest?.(".lotw-form");
  if (form) { e.preventDefault(); [...form.querySelectorAll("button[type=button]")].at(-1)?.click(); }
});
$("sectionJump").addEventListener("change", (event) => {
  const select = event.target;
  goToSection(sectionHeadings().find((heading) => heading.textContent === select.value));
  select.value = "";
});
$("settingsTop").addEventListener("click", () => {
  $("main").scrollTop = 0;
  window.scrollTo(0, 0);
  $("sectionJump").focus({ preventScroll: true });
});
// On phones the sticky station header can wrap while a session is active.
function sizeSettingsHeader() {
  $("p-settings").style.setProperty("--header-height", $("top").offsetHeight + "px");
}
if (window.ResizeObserver) new ResizeObserver(sizeSettingsHeader).observe($("top"));

let settingsSeq = 0, settingsAt = 0;
let historyPending = false, historyRevision;
async function changeHistory(action, payload) {
  if (historyPending || !S?.local || S.swrAlert || !propagationOnline()) return;
  historyPending = true;
  $("setBody").classList.add("busy");
  try {
    await act(action, JSON.stringify(payload));
  } finally {
    historyPending = false;
    if (page === "settings") await loadSettings();
  }
}
async function confirmHistoryClear(history) {
  const dateRange = history.firstDay && history.lastDay && history.firstDay !== history.lastDay
    ? `${history.firstDay}–${history.lastDay}` : history.firstDay;
  const ok = await ask({
    title: "Clear listening history?",
    text: join(dateRange ? `Recorded dates ${dateRange}` : "", "This permanently deletes the local listening aggregates."),
    ok: "Clear history", cls: "danger",
  });
  if (!ok || page !== "settings" || S?.privacy) return;
  if (historyRevision === history.revision) {
    await changeHistory("historyClear", { confirm: true, revision: history.revision });
  } else toast("Listening history settings changed. Review the latest details and try again.");
}
// ---- Settings › LoTW: signing, certificates and station locations ----
// The page rebuilds every few seconds, so what's half typed here lives in lotwUi, not in the DOM.

const LOTW_BODY_LIMIT = 16000;   // the server refuses action bodies over 16 KB
const LOTW_FILE_LIMIT = 11 * 1024;
const lotwUi = { panel: null, form: { password: "", keyPassword: "", file: "", data: "", error: "" }, loc: null, note: null, focus: null, last: null };
const lotwTitle = (s) => String(s || "").toLowerCase().replace(/(^|[\s(/-])([a-z])/g, (m, a, b) => a + b.toUpperCase())
  .replace(/ (Of|And|The|De|Da|Du|Des)(?= )/g, (m) => m.toLowerCase());
const lotwDay = (s) => s || "—";

function lotwOpen(panel, focus) {
  lotwUi.panel = panel;
  lotwUi.form = { password: "", keyPassword: "", file: "", data: "", error: "" };
  lotwUi.loc = null; lotwUi.note = null; lotwUi.focus = focus || null;
  lotwRefresh();
}
function lotwClose(back) {
  lotwUi.panel = null; lotwUi.loc = null;
  lotwUi.form = { password: "", keyPassword: "", file: "", data: "", error: "" };
  lotwUi.focus = back || null;
  lotwRefresh();
}
/** Rebuild just the LoTW section (the rest of Settings is left alone) and put focus back. */
function lotwRefresh() {
  const last = lotwUi.last, host = $("lotwSection");
  if (!last || !host || !host.isConnected) return;
  host.replaceWith(lotwSection(last.d, last.ctx));
  const key = lotwUi.focus; lotwUi.focus = null;
  if (key) (document.querySelector(`[data-lotw-focus="${CSS.escape(key)}"]`) || null)?.focus({ preventScroll: false });
}
/** Runs a LoTW control. Failures stay next to the form that caused them. */
async function lotwDo(action, value, { confirm = null, panelError = false } = {}) {
  lotwUi.note = null;
  let message = "", ok = false;
  const report = (m, good) => { message = m; ok = good !== false; toast(m); };
  const body = $("setBody");
  body.classList.add("busy");
  try { ok = await act(action, value == null ? null : typeof value === "string" ? value : JSON.stringify(value), confirm, report); }
  finally { setTimeout(loadSettings, 150); }
  if (!ok && !message) return false;   // cancelled in the confirmation sheet
  if (ok) { if (message) lotwUi.note = { text: message, ok: true }; }
  else if (panelError) lotwUi.form.error = message;
  else lotwUi.note = { text: message, ok: false };
  if (!ok) lotwRefresh();
  return ok;
}
function lotwReadFile(file) {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).split(",", 2)[1] || "");
    r.onerror = () => reject(new Error("Couldn't read that file"));
    r.readAsDataURL(file);
  });
}
/** A file picker that keeps the file's contents in lotwUi.form (checked for size first). */
function lotwFilePicker(label, accept, key) {
  const input = h("input", { type: "file", accept, id: "lotwFile", class: "visually-hidden-file", "aria-describedby": "lotwFileName",
    onchange: async (e) => {
      const file = e.target.files[0];
      if (!file) return;
      const f = lotwUi.form;
      f.error = "";
      if (file.size > LOTW_FILE_LIMIT) {
        f.file = ""; f.data = "";
        f.error = `${file.name} is ${(file.size / 1024).toFixed(0)} KB. A LoTW certificate file is normally 3–8 KB, and QSO Studio takes at most ${LOTW_FILE_LIMIT / 1024} KB here. Check it's the right file.`;
      } else {
        try { f.data = await lotwReadFile(file); f.file = file.name; }
        catch (err) { f.file = ""; f.data = ""; f.error = err.message; }
      }
      lotwUi.focus = key;
      lotwRefresh();
    } });
  const pickBtn = h("button", { type: "button", class: "btn small", "data-lotw-focus": key, onclick: () => input.click() }, lotwUi.form.file ? "Choose another file" : label);
  return h("div", { class: "lotw-file" }, input, pickBtn,
    h("span", { id: "lotwFileName", class: "lotw-filename", text: lotwUi.form.file || "No file chosen" }));
}
const lotwBodyTooBig = (action, value) => new TextEncoder().encode(JSON.stringify({ action, value: JSON.stringify(value) })).length > LOTW_BODY_LIMIT;

/** A labelled field with its message beside it. */
function lotwField(id, label, control, error, hint) {
  const err = error ? h("div", { class: "lotw-err", id: `${id}-err`, role: "alert", text: error }) : null;
  const help = hint ? h("div", { class: "lotw-hint", id: `${id}-hint`, text: hint }) : null;
  const ids = [error ? `${id}-err` : "", hint ? `${id}-hint` : ""].filter(Boolean).join(" ");
  if (ids) control.setAttribute("aria-describedby", ids);
  if (error) control.setAttribute("aria-invalid", "true");
  control.id = id;
  return h("div", { class: "lotw-field" + (error ? " bad" : "") }, h("label", { for: id, text: label }), control, help, err);
}
const lotwPassword = (key, value, oninput, auto = "off") => h("input", { type: "password", value, maxlength: 256, autocomplete: auto,
  "data-lotw-focus": key, oninput: (e) => oninput(e.target.value) });

function lotwCertPanel(c, kind) {
  const f = lotwUi.form, label = `${c.call} (${c.id})`;
  const unlock = kind === "unlock";
  const submit = async (e) => {
    e.preventDefault();
    if (!f.password) { f.error = unlock ? "Enter the certificate's password" : "Choose a password for the backup"; lotwRefresh(); return; }
    const ok = await lotwDo(unlock ? "lotwUnlock" : "lotwExportCertificate", { id: c.id, password: f.password }, { panelError: true });
    if (ok) { f.password = ""; document.activeElement?.blur(); lotwClose(`cert-${c.id}`); }
  };
  return h("form", { class: "lotw-form", onsubmit: submit, "aria-label": unlock ? `Unlock ${label}` : `Back up ${label}` },
    lotwField(`lotwPw-${c.id}`, unlock ? "Certificate password" : "Password for the backup file",
      lotwPassword(`pw-${c.id}`, f.password, (v) => { f.password = v; }, unlock ? "current-password" : "new-password"), f.error || "",
      unlock ? "The password you set in TQSL or when you imported the .p12. It's kept until QSO Studio quits, never saved."
        : "The backup is a .p12 file TQSL and OpenSSL can read. It's saved in QSO Studio's LoTW folder. Keep it somewhere safe."),
    h("div", { class: "btn-row" },
      h("button", { type: "submit", class: "btn small primary" }, unlock ? "Unlock" : "Back up"),
      h("button", { type: "button", class: "btn small", onclick: () => lotwClose(`cert-${c.id}`) }, "Cancel")));
}

function lotwCertItem(c, can) {
  const soon = c.expiresSoon && !c.expired;
  const pills = [
    c.key === "ready" ? (c.expired || c.superseded ? null : [c.protected ? "Unlocked" : "Ready to sign", "good"]) : c.key === "locked" ? ["Password needed", "warn"] : ["No key here", "bad"],
    c.expired ? ["Expired", "bad"] : c.superseded ? ["Replaced by a newer one", "warn"] : soon ? [`Expires in ${c.daysLeft} day${c.daysLeft === 1 ? "" : "s"}`, "warn"] : null,
  ].filter(Boolean);
  const panel = lotwUi.panel === `unlock:${c.id}` ? lotwCertPanel(c, "unlock") : lotwUi.panel === `backup:${c.id}` ? lotwCertPanel(c, "backup") : null;
  return h("div", { class: "lotw-item", role: "group", "aria-label": `Certificate for ${c.call}` },
    h("div", { class: "lotw-head" },
      h("div", { class: "lotw-title" }, h("strong", { text: c.call }), h("span", { class: "lotw-entity", text: lotwTitle(c.entity) })),
      h("div", { class: "lotw-pills" }, pills.map(([t, k]) => h("span", { class: `lotw-pill ${k}`, text: t })))),
    h("div", { class: "lotw-meta", text: join(`QSOs ${lotwDay(c.qsoFrom)} to ${lotwDay(c.qsoTo)}`, `valid until ${lotwDay(c.validTo)}`, `serial ${c.id}`, ({ tqsl: "from TQSL", p12: "from a .p12 file", tq6: "from a .tq6 file" })[c.source]) }),
    c.key === "missing" ? h("div", { class: "lotw-meta warn", text: "This certificate has no private key here. Import its .p12 backup to sign with it." }) : null,
    c.renewable || soon || c.expired ? h("div", { class: "lotw-meta warn", text: "Renew it in TQSL, then bring the new certificate in here." }) : null,
    h("div", { class: "btn-row" },
      c.key === "locked" ? h("button", { class: "btn small", "data-lotw-focus": `cert-${c.id}`, disabled: !can, onclick: () => lotwOpen(`unlock:${c.id}`, `pw-${c.id}`) }, "Unlock") : null,
      c.key === "ready" && c.protected ? h("button", { class: "btn small", disabled: !can, title: "Forget the password until you unlock it again",
        "aria-label": `Lock the certificate for ${c.call}`, onclick: () => lotwDo("lotwLock", null) }, "Lock") : null,
      c.key === "locked" ? null : h("button", { class: "btn small", "data-lotw-focus": `cert-${c.id}`, disabled: !can || c.key === "missing",
        onclick: () => lotwOpen(`backup:${c.id}`, `pw-${c.id}`) }, "Back up"),
      h("button", { class: "btn small danger-outline", disabled: !can, "aria-label": `Remove the certificate for ${c.call}, serial ${c.id}`,
        onclick: () => lotwDo("lotwRemoveCertificate", c.id, { confirm: { title: `Remove the ${c.call} certificate?`,
          text: `Serial ${c.id}. Its key is deleted from QSO Studio. Back it up first unless TQSL or a .p12 file still has it.`, ok: "Remove", cls: "danger" } }) }, "Remove")),
    panel);
}

function lotwImportPanel(kind) {
  const f = lotwUi.form, p12 = kind === "p12";
  const submit = async (e) => {
    e.preventDefault();
    f.error = "";
    if (!f.data) { f.error = `Choose a ${p12 ? ".p12" : ".tq6"} file first`; lotwRefresh(); return; }
    const action = p12 ? "lotwImportP12" : "lotwImportTq6";
    const value = p12 ? { data: f.data, password: f.password, keyPassword: f.keyPassword } : { data: f.data };
    if (lotwBodyTooBig(action, value)) {
      f.error = "That file is too big for QSO Studio to take here. A LoTW certificate file is normally 3–8 KB. Check it's the right file."; lotwRefresh(); return;
    }
    const ok = await lotwDo(action, value, { panelError: true });
    if (ok) { f.password = f.keyPassword = f.data = ""; document.activeElement?.blur(); lotwClose(p12 ? "import-p12" : "import-tq6"); }
  };
  return h("form", { class: "lotw-form", onsubmit: submit, "aria-label": p12 ? "Import a .p12 certificate backup" : "Load a .tq6 certificate" },
    h("div", { class: "lotw-hint", text: p12
      ? "A .p12 file is a backup of your certificate and its key, from TQSL (Save callsign certificate) or an earlier QSO Studio backup."
      : "A .tq6 file is the certificate ARRL sent you. It needs the request made in TQSL: import from TQSL first so QSO Studio has the key waiting." }),
    h("div", { class: "lotw-field" }, lotwFilePicker(p12 ? "Choose .p12 file" : "Choose .tq6 file", p12 ? ".p12,.pfx" : ".tq6,.tq5", "pick-file")),
    p12 ? lotwField("lotwP12pw", "Password of the .p12 file", lotwPassword("p12pw", f.password, (v) => { f.password = v; }, "off"), /password/i.test(f.error) ? f.error : "") : null,
    p12 ? lotwField("lotwKeyPw", "Password to protect the key here (optional)", lotwPassword("keypw", f.keyPassword, (v) => { f.keyPassword = v; }, "new-password"), "",
      "Leave it empty to keep the key unprotected, like TQSL does. QSO Studio will then sign without asking.") : null,
    f.error && !(p12 && /password/i.test(f.error)) ? h("div", { class: "lotw-err", role: "alert", text: f.error }) : null,
    h("div", { class: "btn-row" },
      h("button", { type: "submit", class: "btn small primary" }, p12 ? "Import" : "Load certificate"),
      h("button", { type: "button", class: "btn small", onclick: () => lotwClose(p12 ? "import-p12" : "import-tq6") }, "Cancel")));
}

// ---- Station location editor ----

function lotwNewLocation(d, existing) {
  const fields = existing ? { ...existing.fields } : { CALL: d.station?.call || "", GRIDSQUARE: d.station?.grid || "" };
  return { replacing: existing ? existing.name : "", name: existing ? existing.name : "", fields, spec: [], problem: "", errors: {}, seq: 0, loading: true, failed: "" };
}
async function lotwLoadSpec(first) {
  const L = lotwUi.loc;
  if (!L) return;
  const seq = ++L.seq;
  L.loading = true;
  try {
    const q = encodeURIComponent(JSON.stringify({ name: L.name, fields: L.fields }));
    const r = await getJSON(`/api/lotwLocationForm?location=${q}`);
    if (lotwUi.loc !== L || seq !== L.seq) return;
    L.spec = r.fields || [];
    L.problem = r.problem || "";
    L.failed = "";
    // Lists narrow by the other answers; the server clears a choice that no longer fits.
    for (const fl of L.spec) if (fl.kind === "select") L.fields[fl.id] = fl.value || "";
  } catch {
    if (lotwUi.loc !== L || seq !== L.seq) return;
    L.failed = "Couldn't load the station location fields. Try again.";
  }
  L.loading = false;
  lotwRenderEditor(first ? "loc-name" : null);
}
/** Redraw only the editor, keeping focus on the field being used. */
function lotwRenderEditor(focusKey) {
  const host = $("lotwEditor");
  if (!host) return;
  const key = focusKey || document.activeElement?.getAttribute?.("data-lotw-focus");
  host.replaceChildren(...lotwEditorBody());
  if (key) host.querySelector(`[data-lotw-focus="${CSS.escape(key)}"]`)?.focus({ preventScroll: !focusKey });
}
function lotwFieldFor(message, L) {
  const m = message.toLowerCase();
  if (/name/.test(m) && /(station location|name the)/.test(m)) return "name";
  const hit = [...L.spec].sort((a, b) => b.label.length - a.label.length).find((fl) => m.includes(fl.label.toLowerCase()));
  if (hit) return hit.id;
  if (/call sign/.test(m)) return "CALL";
  if (/grid/.test(m)) return "GRIDSQUARE";
  if (/dxcc|entity/.test(m)) return "DXCC";
  return "";
}
function lotwEditorBody() {
  const L = lotwUi.loc;
  if (!L) return [];
  const er = L.errors;
  const change = () => { L.errors = {}; lotwLoadSpec(false); };
  const kids = [lotwField("lotwLocName", "Name", h("input", { type: "text", value: L.name, maxlength: 40, autocomplete: "off", spellcheck: "false",
    "data-lotw-focus": "loc-name", oninput: (e) => { L.name = e.target.value; delete er.name; } }), er.name, "Shown in the list, for example Home or Portable.")];
  if (L.loading && !L.spec.length) kids.push(h("div", { class: "empty", role: "status", text: "Loading…" }));
  if (L.failed) kids.push(h("div", { class: "lotw-err", role: "alert", text: L.failed }));
  for (const fl of L.spec) {
    const id = `lotwF-${fl.id}`, key = `loc-${fl.id}`, err = er[fl.id];
    let control;
    if (fl.id === "DXCC") {
      const cur = fl.options.find((o) => o.value === L.fields.DXCC);
      const list = h("datalist", { id: "lotwDxccList" }, fl.options.map((o) => h("option", { value: lotwTitle(o.label) })));
      control = h("input", { type: "text", list: "lotwDxccList", value: cur ? lotwTitle(cur.label) : L.dxccText || "", autocomplete: "off", spellcheck: "false",
        placeholder: "Start typing a country", "data-lotw-focus": key,
        oninput: (e) => { L.dxccText = e.target.value; },
        onchange: (e) => {
          const want = e.target.value.trim().toLowerCase();
          const hit = fl.options.find((o) => lotwTitle(o.label).toLowerCase() === want || o.label.toLowerCase() === want || o.value === want);
          if (hit) { L.fields.DXCC = hit.value; L.dxccText = ""; change(); }
          else if (!want) { L.fields.DXCC = ""; L.dxccText = ""; change(); }
          else { er.DXCC = `${e.target.value.trim()} isn't in the list. Pick an entity from the suggestions.`; lotwRenderEditor(key); }
        } });
      kids.push(h("div", { class: "lotw-fieldwrap" }, lotwField(id, fl.label + (fl.required ? " *" : ""), control, err), list));
      continue;
    }
    if (fl.kind === "select") {
      if (!fl.options.length && !fl.required) continue;
      control = h("select", { class: "select", "data-lotw-focus": key, onchange: (e) => { L.fields[fl.id] = e.target.value; change(); } },
        new Option(fl.required ? "Choose" : "Not set", ""), fl.options.map((o) => new Option(o.label, o.value, false, o.value === L.fields[fl.id])));
    } else {
      const upper = fl.id === "CALL" || fl.id === "GRIDSQUARE";
      control = h("input", { type: "text", class: upper ? "upper" : null, value: L.fields[fl.id] || "", maxlength: fl.maxLength || 30,
        autocomplete: "off", autocapitalize: upper ? "characters" : "off", autocorrect: "off", spellcheck: "false", "data-lotw-focus": key,
        oninput: (e) => { L.fields[fl.id] = e.target.value; delete er[fl.id]; } });
    }
    kids.push(lotwField(id, fl.label + (fl.required ? " *" : ""), control, err));
  }
  if (L.problem) kids.push(h("div", { class: "lotw-problem", role: "status", text: L.problem }));
  if (er._) kids.push(h("div", { class: "lotw-err", role: "alert", text: er._ }));
  kids.push(h("div", { class: "btn-row" },
    h("button", { type: "submit", class: "btn small primary", disabled: L.loading && !L.spec.length }, L.replacing ? "Save changes" : "Add location"),
    h("button", { type: "button", class: "btn small", onclick: () => lotwClose(L.replacing ? `loc-edit-${L.replacing}` : "loc-add") }, "Cancel")));
  return kids;
}
async function lotwSaveLoc(e) {
  e.preventDefault();
  const L = lotwUi.loc;
  L.errors = {};
  if (!L.name.trim()) L.errors.name = "Name the station location";
  for (const fl of L.spec) if (fl.required && !String(L.fields[fl.id] || "").trim()) L.errors[fl.id] = `${fl.label} is required`;
  if (Object.keys(L.errors).length) { lotwRenderEditor(); $("lotwEditor").querySelector(".lotw-field.bad input, .lotw-field.bad select")?.focus(); return; }
  const fields = {};
  for (const [k, v] of Object.entries(L.fields)) if (String(v || "").trim()) fields[k] = String(v).trim();
  let message = "";
  const ok = await act("lotwSaveLocation", JSON.stringify({ location: { name: L.name.trim(), fields }, replacing: L.replacing }), null, (m) => { message = m; toast(m); });
  if (ok) {
    // The first location becomes the one automatic uploads use. Wait for it before re-reading the page.
    if (!L.replacing && !lotwUi.last?.d.lotw.location) await act("set", `lotwLocation=${L.name.trim()}`, null, () => {});
    setTimeout(loadSettings, 150);
    lotwUi.note = { text: message, ok: true }; document.activeElement?.blur(); lotwClose(L.replacing ? `loc-edit-${L.name.trim()}` : "loc-add");
    return;
  }
  setTimeout(loadSettings, 150);
  const target = lotwFieldFor(message, L);
  L.errors[target || "_"] = message;
  lotwRenderEditor();
  $("lotwEditor").querySelector(".lotw-field.bad input, .lotw-field.bad select")?.focus();
}
function lotwOpenEditor(d, existing) {
  lotwOpen("loc", null);
  lotwUi.loc = lotwNewLocation(d, existing);
  lotwRefresh();
  lotwLoadSpec(true);
}

// ---- The section ----

function lotwSection(d, ctx) {
  lotwUi.last = { d, ctx };
  const { can, row, ro, toggle, seg, pick } = ctx;
  const w = d.lotw, nat = w.native || {}, certs = nat.certificates || [], pending = nat.pending || [], locs = nat.stationLocations || [];
  const busy = w.busy === true;
  const off = !can;
  const sub = (title, ...actions) => h("div", { class: "lotw-sub" }, h("h5", { text: title }), h("div", { class: "btn-row" }, actions));
  const none = w.route === "none";
  // Only the locations the chosen signer can use; with Automatic both, marked by who signs.
  const locChoices = (w.locations || []).map((x) => (typeof x === "string" ? { id: x, label: x, source: "tqsl" } : x))
    .filter((x) => w.signer === "tqsl" ? x.source === "tqsl" : w.signer === "builtin" ? x.source === "qsoStudio" : true)
    .map((x) => (w.signer === "auto" || !w.signer ? { ...x, label: `${x.label} (${x.source === "tqsl" ? "TQSL" : "built in"})` } : x));
  const routeText = w.route === "builtin" ? "QSO Studio's built-in signer" : w.route === "tqsl" ? "TQSL" : "Nothing set up yet";
  const importTqsl = (key) => !w.tqslFolder ? null : h("button", { class: "btn small", "data-lotw-focus": key, disabled: off,
    title: "Certificates, keys and station locations from TQSL",
    onclick: () => lotwDo("lotwImportTqsl", null) }, "Import from TQSL");
  const wholeLog = () => lotwDo("lotwUploadLog", null, { confirm: { title: "Upload the whole log to LoTW?",
    text: (w.route === "builtin" ? "QSO Studio signs every QSO in the log with your certificate. " : "Every QSO goes through TQSL. ")
      + "Contacts logged from a different place need a matching station location. QSOs already on LoTW are skipped.", ok: "Upload" } });

  const rows = [
    seg("Sign with", "lotwSigner", w.signer || "auto", [["auto", "Automatic"], ["builtin", "Built in"], ["tqsl", "TQSL"]]),
    toggle("Upload each QSO to LoTW as it's logged", "lotwUpload", w.upload),
    ro("Signing with", routeText),
    row(w.status, h("div", { class: "btn-row" },
      w.queued > 0 || w.storageFailed ? h("button", { class: "btn small", disabled: off || busy, onclick: () => lotwDo("lotwRetry", null) }, "Retry now") : null,
      h("button", { class: "btn small", disabled: off || busy || none, title: none ? "Add a certificate first" : null, onclick: wholeLog }, "Upload whole log")),
      w.queued > 0 ? `${w.queued} QSO${w.queued === 1 ? "" : "s"} waiting` : null),
    none ? h("div", { class: "set-note", text: w.tqslFolder
      ? "Choose Import from TQSL below to bring in its certificates and station locations, or add your certificate from a .p12 backup and a station location. You don't need TQSL running."
      : "To upload to LoTW, import your certificate below (from a .p12 backup) and add a station location. You don't need TQSL for that." }) : null,
    /reach LoTW/i.test(w.status || "") ? h("div", { class: "set-note warn", text: "QSO Studio couldn't connect to LoTW. Check the internet connection. If this computer reaches the internet through a proxy, QSO Studio can't use it yet, so uploads wait until it has a direct connection." }) : null,
    nat.storageError ? h("div", { class: "set-note warn", role: "alert", text: nat.storageError }) : null,
    ...(nat.warnings || []).map((t) => h("div", { class: "set-note warn", text: t })),
    lotwUi.note ? h("div", { class: "set-note" + (lotwUi.note.ok ? "" : " warn"), role: "status", text: lotwUi.note.text }) : null,

    sub("Certificates", importTqsl("import-tqsl"),
      h("button", { class: "btn small", "data-lotw-focus": "import-p12", disabled: off, "aria-expanded": String(lotwUi.panel === "p12"), onclick: () => lotwUi.panel === "p12" ? lotwClose("import-p12") : lotwOpen("p12", "pick-file") }, "Import .p12"),
      h("button", { class: "btn small", "data-lotw-focus": "import-tq6", disabled: off, "aria-expanded": String(lotwUi.panel === "tq6"), onclick: () => lotwUi.panel === "tq6" ? lotwClose("import-tq6") : lotwOpen("tq6", "pick-file") }, "Load .tq6")),
    lotwUi.panel === "p12" || lotwUi.panel === "tq6" ? lotwImportPanel(lotwUi.panel) : null,
    ...(certs.length ? certs.map((c) => lotwCertItem(c, can))
      : [h("div", { class: "empty lotw-empty", text: w.tqslFolder ? "No certificates yet. Import your callsign certificate from TQSL, or from a .p12 backup."
        : "No certificates yet. Import your callsign certificate from a .p12 backup." })]),
    ...pending.map((p) => h("div", { class: "set-note", text: `Waiting for ARRL's certificate for ${p.call} (requested ${p.created}). When you have the .tq6 file, choose Load .tq6.` })),
    h("div", { class: "set-note", text: w.tqslFolder ? "To request or renew a certificate, use TQSL, then choose Import from TQSL here."
      : "To request or renew a certificate, use TQSL, then back it up as a .p12 file and choose Import .p12 here." }),

    sub("Station locations", importTqsl("import-tqsl-loc"),
      h("button", { class: "btn small primary", "data-lotw-focus": "loc-add", disabled: off, onclick: () => lotwOpenEditor(d, null) }, "Add location")),
    lotwUi.panel === "loc" && lotwUi.loc && !lotwUi.loc.replacing
      ? h("form", { class: "lotw-form", id: "lotwEditor", "aria-label": "New station location", novalidate: true, onsubmit: lotwSaveLoc }, lotwEditorBody()) : null,
    ...(locs.length ? locs.flatMap((l) => {
      const editing = lotwUi.panel === "loc" && lotwUi.loc && lotwUi.loc.replacing === l.name;
      return [h("div", { class: "lotw-item" },
        h("div", { class: "lotw-head" }, h("div", { class: "lotw-title" }, h("strong", { text: l.name }), h("span", { class: "lotw-entity", text: join(l.call, l.grid, lotwTitle(l.entity)) }))),
        h("div", { class: "btn-row" },
          h("button", { class: "btn small", "data-lotw-focus": `loc-edit-${l.name}`, disabled: off, "aria-label": `Edit ${l.name}`, onclick: () => lotwOpenEditor(d, l) }, "Edit"),
          h("button", { class: "btn small danger-outline", disabled: off, "aria-label": `Remove ${l.name}`,
            onclick: () => lotwDo("lotwRemoveLocation", l.name, { confirm: { title: `Remove the station location ${l.name}?`, text: "QSOs already uploaded are not affected.", ok: "Remove", cls: "danger" } }) }, "Remove"))),
        editing ? h("form", { class: "lotw-form", id: "lotwEditor", "aria-label": `Edit ${l.name}`, novalidate: true, onsubmit: lotwSaveLoc }, lotwEditorBody()) : null];
    }) : [h("div", { class: "empty lotw-empty", text: "No station locations yet. Add one for each place you operate from." })]),
    locChoices.length
      ? row("Location for automatic uploads", pick("lotwLocation", w.location, locChoices, "Choose"),
        w.signer === "tqsl" ? "TQSL's locations" : w.signer === "builtin" ? "QSO Studio's locations"
          : "Built in is used for QSO Studio's locations, TQSL for its own. Used when a QSO doesn't say where it was made") : ro("Location for automatic uploads", w.location),
    row("Matched confirmations", h("button", { class: "btn small", onclick: () => goToSection($("awardSettings").querySelector("h4")) }, "Manage confirmations")),
  ].filter(Boolean);
  const sec = ctx.section("LoTW", rows, "QSO Studio signs your contacts with your LoTW certificate and uploads them, like TQSL does. TQSL is optional. Passwords are never saved. If you're offline, QSOs wait, even across restarts, and are retried every 5 minutes.");
  sec.id = "lotwSection";
  return sec;
}

async function loadSettings() {
  if (historyPending) return;
  const seq = ++settingsSeq;
  const privacy = S?.privacy;
  let d;
  try { d = await getJSON("/api/settings"); } catch { delete seen.settings; return; }
  if (seq !== settingsSeq || historyPending || S?.privacy !== privacy) return;
  settingsAt = Date.now();
  const body = $("setBody");
  // Don't wipe what's being typed (Directed CQ): try again once it's done. A date keeps focus
  // after it's picked, so only an unsent date edit holds the page.
  const typing = document.activeElement;
  body.classList.remove("busy");
  if (typing && body.contains(typing) && typing.tagName === "INPUT"
    && (typing.type === "text" || (typing.type === "date" && typing.value !== typing.defaultValue))) { delete seen.settings; return; }
  // Same for a LoTW password or station location field.
  if (typing && typing.closest?.(".lotw-form") && /^(INPUT|SELECT)$/.test(typing.tagName) && typing.type !== "file") { delete seen.settings; return; }
  const can = !S?.scout?.locked && !rxLocked();
  $("settingsHint").hidden = can;
  setText($("settingsHint"), can ? "" : `Radio and operating settings are paused during ${rxLocked() ? rxLockName() : "Band Scout"}.`);
  // Until the answer is back, the page shows the old values: one change at a time, so a quick
  // second tap on a stepper can't send the same value again.
  const set = (k, v) => { body.classList.add("busy"); return act("set", `${k}=${v}`).finally(() => setTimeout(loadSettings, 150)); };
  // The visible label also names the field, so a screen reader announces "Grid, edit text".
  let rowSeq = 0;
  const row = (label, control, small, focusKey = label) => {
    const id = `setLab${++rowSeq}`;
    const focusable = "button, input, select, textarea, a[href]";
    const controls = control?.matches?.(focusable) ? [control] : (control?.querySelectorAll?.(focusable) ?? []);
    for (const item of controls) {
      const name = item.getAttribute("aria-label") || item.getAttribute("href")
        || (item.tagName === "BUTTON" ? item.textContent : item.getAttribute("type"));
      item.dataset.focusKey = JSON.stringify([typeof focusKey === "string" ? focusKey : focusKey?.textContent, item.tagName, name]);
      if (item.matches("input, select, textarea") && !item.hasAttribute("aria-label") && !item.hasAttribute("aria-labelledby")) {
        item.setAttribute("aria-labelledby", id);
      }
    }
    return h("div", { class: "set-row" }, h("div", { class: "lab", id }, label, small ? h("small", { text: small }) : null), control);
  };
  const ro = (label, value) => row(label, h("span", { class: "val", text: value || "—" }));
  const toggle = (label, k, v, small) => row(label, h("label", { class: "switch" },
    h("input", { type: "checkbox", checked: v, disabled: !can && !(rxLocked() && k === "privacyMode" && !v),
      onchange: (e) => set(k, e.target.checked ? 1 : 0) }), h("span")), small);
  const step = (label, k, v, min, max, by, fmt) => row(label, h("div", { class: "stepper" },
    h("button", { disabled: !can || v <= min, title: `Lower ${label}`, "aria-label": `Lower ${label}`, onclick: () => set(k, Math.round(Math.max(min, v - by) * 100) / 100) }, "−"),
    h("span", { text: fmt(v) }),
    h("button", { disabled: !can || v >= max, title: `Raise ${label}`, "aria-label": `Raise ${label}`, onclick: () => set(k, Math.round(Math.min(max, v + by) * 100) / 100) }, "+")));
  const seg = (label, k, v, opts) => row(label, h("div", { class: "seg seg-small", role: "group", "aria-label": label }, opts.map(([ov, ol]) =>
    h("button", { class: ov === v ? "on" : "", "aria-pressed": String(ov === v), disabled: !can, onclick: () => ov !== v && set(k, ov) }, ol))));
  const section = (title, rows, foot) => h("div", { class: "set-section" }, h("h4", { text: title }), h("div", { class: "set-group" }, rows), foot ? h("div", { class: "foot", text: foot }) : null);
  // Text that's saved when it's done (Enter or leaving the field), and lists to pick from.
  const text = (k, v, ph, max, upper) => h("input", { type: "text", class: upper ? "upper" : null, value: v || "", placeholder: ph, maxlength: max, disabled: !can,
    autocapitalize: "characters", autocorrect: "off", autocomplete: "off", spellcheck: "false",
    onchange: (e) => { e.target.blur(); set(k, e.target.value.trim()); } });
  const pick = (k, v, items, none) => {
    const list = (items || []).slice();
    if (v && !list.some((x) => x.id === v)) list.unshift({ id: v, label: v + " (not found)" });
    const sel = h("select", { class: "select", disabled: !can, onchange: (e) => set(k, e.target.value) },
      v ? null : new Option(none, "", true, true), list.map((x) => new Option(x.label, x.id, false, x.id === v)));
    return sel;
  };
  const host = d.hostName || "this computer";
  const o = d.operating, a = d.audio, history = d.history;
  historyRevision = history?.revision;
  const operatingHistory = () => {
    const canEdit = !S?.swrAlert && propagationOnline() && !historyPending
      && history.status !== "loading" && history.status !== "clearing";
    const setHistory = (enabled, retentionDays) => changeHistory("historySet", {
      enabled, retentionDays, revision: history.revision,
    });
    const retentionDays = history.retentionDays;
    const options = [...new Set([1, 7, 14, 30, 60, 90, retentionDays])].sort((left, right) => left - right);
    const size = history.bytes == null ? "" : history.bytes >= 1048576 ? `${(history.bytes / 1048576).toFixed(1)} MiB`
      : history.bytes >= 1024 ? `${(history.bytes / 1024).toFixed(1)} KiB` : `${history.bytes} B`;
    const range = history.firstDay ? join(history.firstDay === history.lastDay || !history.lastDay ? history.firstDay
      : `${history.firstDay}–${history.lastDay}`, size) : size;
    return h("div", { id: "operatingHistory", class: "set-section" },
      h("h4", { text: "Operating record" }),
      h("div", { class: "set-group" },
        row("Record listening history", h("label", { class: "switch" },
          h("input", { type: "checkbox", "aria-label": "Record listening history", checked: history.enabled, disabled: !canEdit,
            onchange: (e) => setHistory(e.target.checked, retentionDays) }), h("span"))),
        row("Retention", h("select", { class: "select", "aria-label": "History retention", disabled: !canEdit,
          onchange: (e) => setHistory(history.enabled, Number(e.target.value)) },
          options.map((days) => new Option(plural(days, "day"), days, false, days === retentionDays)))),
        !privacy ? row("Stored history", propButton("Clear history", () => confirmHistoryClear(history), !canEdit, "danger-outline"),
          history.status === "unavailable" ? "Listening history unavailable" : range || "No history stored") : null),
      h("div", { class: "foot", text: "Saves local listening aggregates. Turning recording off keeps the history already stored." }));
  };
  const sounds = a.sounds;
  const fx4cr = d.radio.fx4cr;
  swap($("setBody"), [
    d.local ? section("Station", [
      // Privacy mode shows masks, not the call and grid: nothing to edit there.
      d.alerts.privacyMode ? ro("Call sign", d.station.call) : row("Call sign", text("myCall", d.station.call, "K1ABC", 12, true)),
      d.alerts.privacyMode ? ro("Grid", d.station.grid) : row("Grid", text("myGrid", d.station.grid, "FN42", 6, true)),
      ...(d.wsjtxFound ? [row("Copy station, radio and audio settings from WSJT-X",
        h("button", { class: "btn small", disabled: !can, onclick: () => act("importWSJTX", null, { title: "Copy WSJT-X's settings?", ok: "Copy" }).then(() => setTimeout(loadSettings, 300)) }, "Import"))] : []),
    ]) : section("Station", [ro("Radio", d.radio.text)],
      "Use QSO Studio on the station computer to change station details, hardware, sharing, privacy or uploads."),
    !d.local ? null : (() => {
      const r = d.radio;
      const ports = r.ports || [];
      return section("Radio", [
        row(r.text, r.connected
          ? h("button", { class: "btn small", onclick: () => act("disconnect", null, { title: "Disconnect the radio?", ok: "Disconnect" }).then(() => setTimeout(loadSettings, 600)) }, "Disconnect")
          : h("button", { class: "btn small primary", disabled: (!can && S.scout?.phase !== "checkDial") || !r.canConnect, onclick: () => act("connect").then(() => setTimeout(loadSettings, 1500)) }, "Connect"), null, "Radio connection"),
        row("Radio type", pick("rigType", r.kind, r.kinds, "")),
        ...(r.kind === "hamlib" ? [r.hamlibFound
          ? row("Model", pick("hamlibModel", r.hamlibModel, r.hamlibModels, "Choose your radio's model"), r.hamlibNote || null)
          : h("div", { class: "set-note", text: "Hamlib's rigctld isn't installed on this computer. Install WSJT-X (on macOS and Windows it includes rigctld) or Hamlib (Linux: the libhamlib-utils or hamlib package), then open Settings again." })] : []),
        ...(r.kind === "rigctld" ? [h("div", { class: "set-note", text: "For a rigctld you run yourself (on this computer or another), or one shared with other programs. QSO Studio doesn't start or stop it." })] : []),
        ...(r.serial ? [
          row("Serial port", pick("serialPort", r.port, ports, "Choose the radio's port"), fx4cr
            ? "Choose the CH340 USB serial port for CAT. The radio's USB audio device is selected under Audio."
            : r.kind === "auto" || r.kind === "yaesu" ? r.portHint : null),
          row("Baud rate", pick("baud", String(r.baud), r.bauds.map((b) => ({ id: String(b), label: String(b) })))),
        ] : []),
        ...(r.address ? [row(r.kind === "rigctld" ? "rigctld address" : "Address", text("rigAddress", r.rigAddress, r.addressHint, 64), "host:port")] : []),
        ...(r.kind === "icom" ? [row("CI-V address", text("civAddress", r.civ, "auto", 4), "hex, as set on the radio (the IC-7300's is 94); blank finds it")] : []),
        seg("PTT", "pttMethod", r.ptt, fx4cr ? [["cat", "CAT"], ["rts", "RTS"]] : [["cat", "CAT"], ["rts", "RTS"], ["dtr", "DTR"], ["vox", "VOX"]]),
        ...(r.ptt === "rts" || r.ptt === "dtr" ? [row("PTT port", pick("pttPort", r.pttPort, (r.pttPort ? [{ id: "", label: "The CAT port" }] : []).concat(ports), "The CAT port"))] : []),
        toggle("Connect at launch, and when WSJT-X quits", "connectAtLaunch", r.connectAtLaunch),
        fx4cr ? h("div", { class: "set-note", text: "Monitor SWR on the radio. Automatic high-SWR shutdown is unavailable with this profile." }) : row("Stop transmitting at high SWR", h("div", { class: "seg seg-small", role: "group", "aria-label": "Stop transmitting at high SWR" }, [[0, "Off"], [2, "2.0"], [2.5, "2.5"], [3, "3.0"]].map(([ov, ol]) =>
          h("button", { class: ov === r.swrLimit ? "on" : "", "aria-pressed": String(ov === r.swrLimit), disabled: !can, onclick: () => ov !== r.swrLimit && set("swrLimit", ov) }, ol))),
          "stops, sounds an alarm and shows an alert when the radio reads this SWR twice in a row"),
      ], fx4cr
        ? "Use DATA-U and VFO A with split and RIT/XIT off. For CAT PTT, turn off RTS as PTT on the radio."
        : "Connecting only reads the radio; nothing is sent on the air until you press Start. The radio is put in its data mode (DATA-USB, USB-D…), and unkeyed if anything goes wrong (a transmission over its time, Halt Tx, quitting, or a crash). With VOX, the radio keys itself on the audio.");
    })(),
    section("Audio", [
      d.local ? row("Input (from radio)", pick("audioIn", a.in, a.inputs, "Choose the radio's audio input")) : null,
      d.local ? seg("Channel", "inRight", a.right ? 1 : 0, [[0, "Left / Mono"], [1, "Right"]]) : null,
      d.local ? row("Output (to radio)", pick("audioOut", a.out, a.outputs, "Choose the radio's audio output")) : null,
      row("Tx level", (() => {
        // The setting is attenuation (0 to 30 dB). The slider shows level, so right is louder as on any
        // other level control: its position is 30 minus the attenuation.
        const MAXATT = 30;
        const text = (att) => (att === 0 ? "Full" : `−${att.toFixed(1)} dB`);
        const lab = h("span", { class: "mono slider-val", text: text(a.attenuation) });
        const r = h("input", { type: "range", class: "slider", min: 0, max: MAXATT, step: 0.5, value: MAXATT - a.attenuation, disabled: !can,
          oninput: (e) => { lab.textContent = text(MAXATT - +e.target.value); e.target.setAttribute("aria-valuetext", lab.textContent); },
          onchange: (e) => set("attenuation", MAXATT - +e.target.value) });
        r.setAttribute("aria-valuetext", text(a.attenuation));
        return h("div", { class: "slider-row" }, r, lab);
      })()),
      step("PTT to audio delay", "txDelay", a.txDelay, 0, 0.5, 0.1, (v) => `${v.toFixed(1)} s`),
      d.local && fx4cr ? h("div", { class: "set-note", text: "Select the FX-4CR's USB audio device for radio input and output." }) : null,
      sounds ? row("Application sounds", h("div", { class: "sound-output" },
        h("select", { class: "select", "aria-label": "Application sound output", disabled: !can, onchange: (e) => set("soundOutput", e.target.value) },
          new Option(join("System default", sounds.default), "", false, !sounds.output),
          sounds.output && sounds.problem ? h("option", { value: sounds.output, selected: true, disabled: true, text: sounds.output }) : null,
          sounds.options.map((x) => new Option(x.label, x.id, false, x.id === sounds.output))),
        h("button", { class: "btn small", disabled: !can || !!sounds.problem, title: "Play the log sound", onclick: () => act("testSound") }, "Test")),
        "Log chime, new country alerts and high SWR alarm") : null,
      sounds && sounds.problem ? h("div", { class: "set-note sound-warning", text: sounds.problem }) : null,
    ]),
    section("Operating", [
      seg("Call CQ on", "txFirst", o.txFirst ? 1 : 0, [[1, "Even (first)"], [0, "Odd (second)"]]),
      row("Directed CQ", h("input", { type: "text", class: "upper", value: o.cqWord, placeholder: S && S.dxOnly ? "DX (DX only is on)" : "DX, NA, POTA", maxlength: 4, disabled: !can,
        autocapitalize: "characters", autocorrect: "off", spellcheck: "false",
        onchange: (e) => { e.target.blur(); set("cqWord", e.target.value.trim()); } }), "optional"),
      step("FT8: give up after", "maxCalls", o.maxCalls, 1, 20, 1, (v) => `${v} calls`),
      step("FT4: give up after", "maxCallsFT4", o.maxCallsFT4, 1, 30, 1, (v) => `${v} calls`),
      step("FT2: give up after", "maxCallsFT2", o.maxCallsFT2, 1, 30, 1, (v) => `${v} calls`),
      toggle("No repeat QSOs", "skipWorked", o.skipWorked, "skip stations already worked on this band today (UTC)"),
      toggle("Split operation (Fake It)", "splitFakeIt", o.splitFakeIt, "as in WSJT-X: Tx audio always 1500–2000 Hz. The dial moves in 500 Hz steps while transmitting, so the audio stays where the passband is flat and its harmonics fall outside it."),
      toggle("Move off busy Tx frequencies automatically (before a CQ or a call)", "autoClearFreq", o.autoClearFreq),
      row("Highest Tx audio", h("div", { class: "stepper" },
        h("button", { disabled: !can || o.txMaxHz <= 1000, title: "Lower highest Tx audio", "aria-label": "Lower highest Tx audio", onclick: () => set("txMaxHz", o.txMaxHz - 100) }, "−"),
        h("span", { text: `${o.txMaxHz} Hz` }),
        h("button", { disabled: !can || o.txMaxHz >= 3000, title: "Raise highest Tx audio", "aria-label": "Raise highest Tx audio", onclick: () => set("txMaxHz", o.txMaxHz + 100) }, "+")),
        `the top of a JS8 signal${o.splitFakeIt ? "" : ", and of where moving off a busy frequency may go"}. Lower it if the radio loses power on high audio.`),
      step("Tx watchdog", "watchdogMinutes", o.watchdogMinutes, 0, 60, 5, (v) => (v === 0 ? "Off" : `${v} min`)),
      step("Keep stations in the roster", "rosterMinutes", o.rosterMinutes, 1, 15, 1, (v) => `${v} min`),
      seg("Decoding", "depth", o.depth, [[1, "Fast"], [2, "Normal"], [3, "Deep"]]),
      d.local ? row("FT8 / FT4 decoder", pick("decoderChoice", o.decoderChoice, [
        { id: "native", label: "Native" },
        { id: "wsjtx", label: "WSJT-X" }, { id: "jtdx", label: "JTDX CE" },
        { id: "auto", label: "Hybrid" },
      ])) : null,
      ro("Decoder in use", o.decoder),
      h("div", { class: "set-note", text: "Native is the default and uses only the built-in decoder. Hybrid runs Native alongside WSJT-X when available. WSJT-X and JTDX CE fall back to Native if unavailable or late. FT2 always uses Native." }),
      o.decoderChoice === "jtdx" && d.local ? h("div", { class: "set-note", text: "Set QSO_STUDIO_JTDX to the full path of jtdxjt9 and restart QSO Studio." }) : null,
    ], "Answer picks new countries first, then new countries on this band, new grids, and then the strongest signal. Contest CQs, and directed CQs that aren't for you, are never answered."),
    section("Power", [
      row("Field battery saver", d.local ? h("label", { class: "switch" },
        h("input", { type: "checkbox", "aria-label": "Field battery saver", checked: d.fieldBatterySaver === true, disabled: !can,
          onchange: (e) => set("fieldBatterySaver", e.target.checked ? 1 : 0) }), h("span"))
        : h("span", { class: "val", text: d.fieldBatterySaver ? "On" : "Off" }),
        d.local ? "Slower waterfall and Dashboard map updates, reduced motion, and manual refresh for PSK Reporter and space weather."
          : "Change this on the station computer."),
    ]),
    d.local && history ? operatingHistory() : null,
    section("Log", [
      ...(d.log.path ? [row("QSO Studio's log", h("div", { class: "btn-row" },
        h("button", { class: "btn small", onclick: () => act("openLogFolder") }, `Show on ${host}`),
        h("button", { class: "btn small", onclick: () => act("reloadLog") }, "Reload")), d.log.path)] : []),
      d.local ? toggle("Also add QSOs to WSJT-X's log (wsjtx_log.adi), if WSJT-X is installed", "writeWSJTXLog", d.log.writeWSJTXLog) : null,
      toggle("Play a sound when a QSO is logged", "soundOnLog", d.log.soundOnLog, `plays on ${host}`),
      row("Sound", h("div", { class: "btn-row" },
        h("select", { class: "select", disabled: !can || !d.log.soundOnLog,
          // Picked: heard at once.
          onchange: (e) => set("logSound", e.target.value).then((ok) => ok && act("testSound")) },
          d.log.sounds.map((x) => new Option(x, x, false, x === d.log.logSound))),
        h("button", { class: "btn small", title: "Play it", disabled: !can || !d.log.soundOnLog, onclick: () => act("testSound") }, "▶"))),
    ], "Every QSO goes into QSO Studio's own log. Worked-before (new country, band, grid) also counts anything in WSJT-X's log."),
    !d.local ? null : lotwSection(d, { can, row, ro, toggle, seg, pick, section }),
    !d.local || !d.qrz ? null : (() => {
      const q = d.qrz, busy = q.busy === true;
      // QRZ doesn't use the radio, so Band Scout and WSPR don't pause it. Re-read the page after
      // every action: a refused one doesn't bump the settings version.
      const qrz = (action, value) => act(action, value).finally(() => setTimeout(loadSettings, 150));
      const imported = () => qrz("qrzImported");
      const count = (n) => n.toLocaleString();
      const plural = (n, one, many) => `${count(n)} ${n === 1 ? one : many}`;
      const pending = (q.newQsos || 0) + (q.newQsls || 0);
      const since = awardTimestamp(q.importedUtc);
      const found = q.newQsos == null ? "Not checked yet" : pending === 0 ? "Nothing new in LoTW"
        : join(q.newQsos ? plural(q.newQsos, "new QSO", "new QSOs") : "", q.newQsls ? plural(q.newQsls, "new confirmation", "new confirmations") : "");
      const checked = q.lastCheckUtc && q.lastCheckUtc > q.importedUtc ? "checked " + awardTimestamp(q.lastCheckUtc) : "";
      const status = busy ? "Checking LoTW…" : join(found, checked);
      return section("QRZ Logbook", [
        row(status, h("div", { class: "btn-row" },
          h("a", { class: "btn small" + (pending > 0 ? " primary" : ""), href: "https://logbook.qrz.com/", target: "_blank", rel: "noopener noreferrer",
            title: "Open your QRZ logbook, then Settings › LoTW Settings › Import", onclick: imported, onauxclick: (e) => e.button === 1 && imported() }, "Import on QRZ"),
          h("button", { class: "btn small", disabled: busy, onclick: () => qrz("qrzCheck") }, busy ? "Checking…" : "Check LoTW")),
          "Since your last QRZ import", "QRZ import and check"),
        // LoTW opened in 2003. The minimum also keeps a year typed digit by digit (0002, 0020,
        // 0201) from being sent before it's finished.
        row("Last QRZ import", h("input", { type: "date", value: since.slice(0, 10), min: "2003-01-01", max: new Date().toISOString().slice(0, 10),
          "aria-label": "Last QRZ import (UTC)", disabled: busy,
          onchange: (e) => {
            if (!e.target.value || !e.target.validity.valid) return;
            // Sent: the page may refresh while the field still has focus.
            e.target.defaultValue = e.target.value;
            qrz("qrzImportedOn", e.target.value);
          } }),
          "Set when you import on QRZ, or pick the day you last did"),
        row("Check LoTW every hour", h("label", { class: "switch" },
          h("input", { type: "checkbox", "aria-label": "Check LoTW every hour", checked: q.automatic === true,
            disabled: busy, onchange: (e) => qrz("qrzAuto", e.target.checked ? "1" : "0") }), h("span")),
          "while QSO Studio is open"),
        q.error ? row("Last problem", h("span", { class: "val warn", text: q.error })) : null,
      ], "QRZ's LoTW import is free; other programs can only add QSOs to QRZ with a QRZ subscription. QSO Studio counts the QSOs and confirmations LoTW has received since your last import, using the LoTW login saved under LoTW confirmations. Import on QRZ opens your QRZ logbook (Settings › LoTW Settings › Import there) and starts the count again.");
    })(),
    ...(d.local && d.web ? [section("Web page", [
      row("Web page on the local network", h("label", { class: "switch" },
        h("input", { type: "checkbox", checked: d.web.enabled === true, disabled: !can, onchange: async (e) => {
          const on = e.target.checked;
          const input = e.target;
          if (on && !(await ask({ title: "Share station controls?", text: "Anyone who can reach this computer on the network can view the log and operate the radio without a password. Only enable sharing on a trusted network.", ok: "Enable sharing" }))) {
            input.checked = false;
            return;
          }
          set("webEnabled", on ? 1 : 0);
        } }), h("span"))),
      ...(d.web.urls || []).map((u) => row(h("span", { class: "mono", text: u }), h("a", { class: "btn small", href: u, target: "_blank", rel: "noopener noreferrer" }, "Open"))),
    ], "The same pages and controls on a phone or tablet on your network. Open the address there, then Share › Add to Home Screen. Anyone on your network can use it, controls included.")] : []),
    section("Alerts and privacy", [
      toggle("Sound when a new country calls CQ", "alertNewCountry", d.alerts.alertNewCountry, `plays on ${host}`),
      d.local ? toggle("Privacy mode", "privacyMode", d.alerts.privacyMode, "hides your call and grid on screen") : null,
    ]),
  ].filter(Boolean));
  renderSectionJump();
  if (showOperatingHistory) {
    showOperatingHistory = false;
    if (page === "settings") goToSection($("operatingHistory")?.querySelector("h4"));
  }
}

// ---------------------------------------------------------------- WSPR

let wsprData = null, wsprSeq = 0, wsprError = false, wsprPending = false, wsprReportPending = false;
let wsprReportCall = "";
let wsprMap = null, wsprPoints = [], wsprMapKey = "";
const wsprSlotSeconds = 120;

function wsprLocked() { return !!(S?.wspr || S?.beacon); }
/** A receive-only session has the radio: QSO controls are paused. */
function rxLocked() { return wsprLocked() || !!S?.sstv || !!S?.js8; }
const rxLockName = () => S?.sstv?.sending ? "the SSTV transmission" : S?.sstv ? "the SSTV monitor" : S?.js8 ? "JS8" : "WSPR";
/** The session that has the radio: its name, title and page, and what it's doing. */
function rxSession() {
  if (wsprLocked()) return { name: "WSPR", title: S.beacon ? "WSPR beacon" : "WSPR monitor", page: "wspr", status: [wsprPhase(), dialLabel((S.beacon || S.wspr).dialHz)] };
  if (S?.sstv) return { name: "SSTV", title: S.sstv.sending ? "Sending SSTV" : "SSTV monitor", page: "sstv", status: sstvStatus(S.sstv) };
  if (!S?.js8) return null;
  const { phase, dialHz } = S.js8;
  return { name: "JS8", title: "JS8", page: "js8",
    status: [({ moving: "Tuning", tuneByHand: "Set the dial", sending: "Sending" })[phase] || "Listening", dialHz ? dialLabel(dialHz) : ""] };
}
function wsprPhase() {
  if (S.beacon) return S.beacon.phase === "transmitting" ? "Transmitting" : "Waiting for beacon slot";
  if (!S.wspr) return "Idle";
  return ({ scheduled: "Waiting for start", listening: "Listening", decoding: "Decoding" })[S.wspr.phase] || "Listening";
}
const wsprStateKey = () => JSON.stringify([
  S.versions.wspr, S.privacy, S.receiveDialHz, S.station.call, S.station.grid,
  S.wspr?.phase, S.beacon?.phase, Math.floor(S.now / 3),
]);
const wsprUtc = (seconds) => seconds ? new Date(seconds * 1000).toISOString().slice(0, 16).replace("T", " ") + " UTC" : "";
const wsprPreset = () => Number($("wsprPreset").value);
const wsprRequestOnline = () => !!S && propagationOnline() && !S.swrAlert && !S.notice;

async function loadWspr() {
  const seq = ++wsprSeq, privacy = S.privacy;
  try {
    const data = await getJSON("/api/wspr");
    if (page !== "wspr" || seq !== wsprSeq || privacy !== S.privacy) return;
    wsprData = data;
    wsprError = false;
  } catch {
    if (page !== "wspr" || seq !== wsprSeq) return;
    wsprError = true;
  }
  renderWspr();
}

function leaveWspr() {
  wsprSeq++;
  if (sheetUpdate === updateWsprConfirmation) closeSheet(false);
}

function clearWsprData() {
  wsprData = null;
  wsprError = false;
  wsprReportCall = "";
  wsprSeq++;
  delete seen.wspr;
  $("wsprUpload").checked = false;
  for (const id of ["wsprHistory", "wsprDecodedRows", "wsprReportRows"]) {
    const el = $(id);
    fill(el, "", () => []);
  }
  $("wsprDecodeCount").textContent = "";
  $("wsprReportStatus").textContent = "";
  drawWsprMap([], []);
}

function wsprCanChange() {
  return page === "wspr" && wsprRequestOnline() && !wsprError && !wsprPending && S.local && !S.privacy && !!wsprData?.local;
}

async function changeWspr(action, value = null) {
  if (wsprPending || !S || !propagationOnline()) return false;
  wsprPending = true;
  renderShell();
  if (page === "wspr") renderWspr();
  try {
    return await act(action, value == null ? null : JSON.stringify(value));
  } finally {
    wsprPending = false;
    if (page === "wspr") {
      await loadWspr();
      renderWspr();
    }
    renderShell();
  }
}

let wsprConfirmation = null;
function updateWsprConfirmation() {
  if (!wsprConfirmation || S.swrAlert || S.notice || S.privacy) { closeSheet(false); return; }
  $("sheet").querySelector('[data-choice="wspr"]').disabled = !wsprConfirmation();
}
async function confirmWspr({ title, text, msg, label, danger = false }, valid) {
  const answer = sheet({ title, text, msg, actions: [{ label, value: "wspr", cls: danger ? "danger" : "primary" }] });
  wsprConfirmation = valid;
  sheetUpdate = updateWsprConfirmation;
  updateWsprConfirmation();
  const confirmed = await answer;
  wsprConfirmation = null;
  return confirmed && valid();
}

function wsprReceivePlan() {
  const timestamp = (id) => Date.parse($(id).value) / 1000;
  return {
    dialHz: wsprPreset(),
    start: $("wsprStartKind").value === "later" ? timestamp("wsprStartAt") : 0,
    end: $("wsprStopKind").value === "later" ? timestamp("wsprStopAt") : 0,
    upload: $("wsprUpload").checked,
  };
}
function wsprScheduleError({ start, end }) {
  if (!Number.isFinite(start)) return "Choose a start time.";
  if (!Number.isFinite(end)) return "Choose a stop time.";
  if (start && start <= S.now) return "Choose a start time in the future.";
  if (end && end <= Math.max(start, S.now)) return "The stop time must come after the start.";
  return "";
}
function wsprVerifiedDial(dialHz) {
  return !!dialHz && wsprData?.dialHz === dialHz && S.receiveDialHz === dialHz;
}
function wsprCanSetDial(dialHz, fromHz) {
  return wsprCanChange() && !wsprLocked() && wsprData.dialReady && !!fromHz &&
    wsprData.dialHz === fromHz && S.receiveDialHz === fromHz && fromHz !== dialHz &&
    wsprData.presets.some((preset) => preset.dialHz === dialHz && preset.supported !== false);
}
async function setWsprDial() {
  const dialHz = wsprPreset(), fromHz = S.receiveDialHz;
  const valid = () => wsprCanSetDial(dialHz, fromHz) && dialHz === wsprPreset();
  if (!valid()) return;
  if (await confirmWspr({
    title: "Set the radio's WSPR dial?",
    text: "Move the dial from " + dialLabel(fromHz) + " to " + dialLabel(dialHz) + ". The station stays stopped.",
    label: "Set dial",
  }, valid)) await changeWspr("wsprDial", { fromHz, dialHz });
}
function wsprCanListen(plan) {
  return wsprCanChange() && !wsprLocked() && wsprData.ready && wsprVerifiedDial(plan.dialHz) && !wsprScheduleError(plan);
}
async function startWspr() {
  const plan = wsprReceivePlan();
  const { dialHz, start, end, upload } = plan;
  const { call, grid } = wsprData || {};
  const valid = () => wsprCanListen(plan) && dialHz === wsprPreset() &&
    (!upload || (!!call && !!grid && wsprData.call === call && wsprData.grid === grid &&
      S.station.call === call && S.station.grid?.startsWith(grid)));
  if (!valid()) return;
  if (await confirmWspr({
    title: "Start WSPR listening?",
    text: join(dialLabel(dialHz), start ? "Start " + wsprUtc(start) : "Next complete receive slot",
      end ? "Stop " + wsprUtc(end) : "Until stopped"),
    msg: "Set your radio to USB or data USB. QSO controls are paused during the session." +
      (upload ? "\n\nUpload enabled. WSPRnet will receive " + join(call, grid) + " and your decoded spots." : ""),
    label: "Start listening",
  }, valid)) {
    if (await changeWspr("wsprStart", upload ? { ...plan, call, grid } : plan)) $("wsprUpload").checked = false;
  }
}

async function startWsprBeacon(event) {
  event.preventDefault();
  const call = wsprData?.call, grid = wsprData?.grid?.slice(0, 4);
  const dialHz = wsprPreset();
  const { value: dbm } = $("wsprBeaconPower");
  const plan = {
    call, grid, dialHz, dbm: Number(dbm),
    hz: $("wsprBeaconHz").valueAsNumber, percent: Number($("wsprBeaconPercent").value),
    periods: $("wsprBeaconPeriods").valueAsNumber,
  };
  const valid = () => wsprCanChange() && !wsprLocked() && wsprData.beaconReady &&
    wsprVerifiedDial(dialHz) && dialHz === wsprPreset() && !!dbm && wsprData.powers.includes(plan.dbm) &&
    !!call && !!grid && wsprData.call === call && wsprData.grid?.slice(0, 4) === grid &&
    S.station.call === call && S.station.grid?.slice(0, 4) === grid;
  if (!valid()) return;
  if (await confirmWspr({
    title: wsprData.simulated ? "Simulate a WSPR beacon?" : "Enable WSPR beacon transmissions?",
    text: join(call, grid, dialLabel(dialHz), plan.hz + " Hz audio", plan.dbm + " dBm",
      "Every " + (100 / plan.percent) + " slots", (2 * plan.periods) + " min session"),
    msg: "Confirm the radio is in USB or data USB, with split, RIT, XIT and VOX off. Set its actual transmit power to match the declared level. QSO Studio leaves the radio's power setting alone.\n\nThe first period transmits for about 110.6 seconds. The selected interval limits repeats, so a short session can have a higher duty cycle. Check your station can handle that duty, use adequate cooling and supervise the complete session.",
    label: wsprData.simulated ? "Start simulated beacon" : "Confirm and enable beacon", danger: true,
  }, valid)) {
    if (await changeWspr("beaconStart", plan)) $("wsprBeaconPower").value = "";
  }
}

async function lookupWsprReports() {
  const call = wsprData?.call;
  const valid = () => wsprCanChange() && !!call && call === wsprData.call && call === S.station.call &&
    !wsprData.simulated && !S.beacon && !wsprData.reports?.busy && !wsprReportPending;
  if (!valid() || !await confirmWspr({
    title: "Look up reception reports?",
    text: "QSO Studio will send " + call + " to WSPR.live to look up stations that reported hearing your beacon.",
    label: "Look up reports",
  }, valid)) return;
  wsprReportPending = true;
  renderWspr();
  try { if (await act("wsprReports", call) && !S.privacy) wsprReportCall = call; }
  finally {
    wsprReportPending = false;
    if (page === "wspr") await loadWspr();
  }
}

function drawWsprClock() {
  if (page !== "wspr" || !$("wsprSlot") || $("wsprSlot").hidden) return;
  const rx = S?.wspr, beacon = S?.beacon;
  const now = (Date.now() + clockOffset) / 1000;
  const duringRx = rx?.phase === "listening" && rx.periodStart;
  const duringTx = beacon?.phase === "transmitting";
  const currentSlot = Math.floor(now / wsprSlotSeconds) * wsprSlotSeconds;
  const deadline = duringTx ? currentSlot + wsprSlotSeconds : duringRx ? rx.periodStart + wsprSlotSeconds
    : beacon?.nextTx || (rx?.phase === "scheduled" ? rx.start : 0);
  const countdown = deadline && propagationOnline() ? Math.max(0, Math.ceil(deadline - now)) : null;
  const label = duringTx ? "Beacon slot" : duringRx ? "Complete receive slot"
    : beacon?.nextTx ? "Next beacon" : rx?.phase === "scheduled" ? "Scheduled start" : wsprPhase();
  setText($("wsprSlotLabel"), label);
  setText($("wsprCountdown"), countdown != null ? Math.floor(countdown / 60) + ":" + String(countdown % 60).padStart(2, "0") : "");
  const bar = $("wsprProgress");
  bar.hidden = !(duringRx || duringTx);
  if (!bar.hidden && countdown != null) {
    bar.max = wsprSlotSeconds;
    bar.value = clamp(wsprSlotSeconds - (deadline - now), 0, wsprSlotSeconds);
  }
}

function renderWspr() {
  if (!S) return;
  const d = wsprData, rx = S.wspr, beacon = S.beacon, active = rx || beacon;
  const hidden = S.privacy;
  const available = wsprCanChange(), locked = wsprLocked();
  const preset = $("wsprPreset"), dial = S.receiveDialHz || d?.dialHz;
  const oldPreset = preset.value;
  fill(preset, JSON.stringify(d?.presets || []), () => [
    new Option("Choose a band", ""),
    ...(d?.presets || []).map((p) => new Option(join(p.band, dialLabel(p.dialHz)), p.dialHz)),
  ]);
  if (oldPreset && [...preset.options].some((option) => option.value === oldPreset)) preset.value = oldPreset;
  else if (dial && [...preset.options].some((option) => Number(option.value) === dial)) preset.value = dial;
  if (active?.dialHz && [...preset.options].some((option) => Number(option.value) === active.dialHz)) preset.value = active.dialHz;
  preset.disabled = !available || locked;
  $("wsprStartField").hidden = $("wsprStartKind").value !== "later";
  $("wsprStopField").hidden = $("wsprStopKind").value !== "later";
  $("wsprRxConfig").disabled = !available || locked;
  $("wsprUpload").disabled = !!d?.simulated;
  if (d?.simulated) $("wsprUpload").checked = false;
  $("wsprOptions").hidden = locked;

  const status = $("wsprPhase");
  setText(status, !d && !active ? wsprError ? "Status unavailable" : "Loading…" : wsprPhase());
  status.classList.toggle("wspr-rx", !!rx);
  status.classList.toggle("wspr-tx", beacon?.phase === "transmitting");
  const dialTitle = dial ? "Current dial " + dialLabel(dial) : "Waiting for verified radio dial";
  setText($("wsprDialStatus"), join(dialTitle, d?.simulated ? "Simulated radio" : ""));
  $("wsprSlot").hidden = !active;
  $("wsprSlot").classList.toggle("wspr-tx", beacon?.phase === "transmitting");
  $("wsprListen").hidden = locked;
  const plan = wsprReceivePlan();
  $("wsprListen").disabled = !wsprCanListen(plan);
  const showSetDial = !!d?.local && !locked && !hidden && !!plan.dialHz && !wsprVerifiedDial(plan.dialHz);
  $("wsprSetDial").hidden = !showSetDial;
  $("wsprSetDial").disabled = !wsprCanSetDial(plan.dialHz, S.receiveDialHz);
  $("wsprSetDial").title = $("wsprSetDial").disabled ? d?.dialReason || "" : "";
  $("wsprStop").hidden = !rx;
  $("wsprStop").disabled = wsprPending || !propagationOnline();
  let guidance = "";
  if (rx) guidance = join(
    rx.start && rx.phase === "scheduled" ? "Start " + wsprUtc(rx.start) : "", rx.end ? "Stop " + wsprUtc(rx.end) : "",
    plural(rx.periods, "completed slot"), rx.skipped ? plural(rx.skipped, "skipped slot") : "");
  else if (beacon) guidance = "Listening between transmissions. Spots stay local during beacon operation.";
  else if (hidden) guidance = "Turn off Privacy mode to start WSPR.";
  else if (!d || wsprError) guidance = wsprError ? "Couldn't load WSPR status. Retrying…" : "Reading station status…";
  else if (!d.local) guidance = "Start a listening session on the station computer.";
  else if (plan.dialHz && !wsprVerifiedDial(plan.dialHz)) guidance = join(
    "Set the radio's USB dial to " + dialLabel(plan.dialHz) + " and wait for readback.",
    $("wsprSetDial").disabled ? d.dialReason : "");
  else if (!d.ready && d.reason) guidance = d.reason;
  else if (!plan.dialHz) guidance = "Choose a band and tune the radio to its WSPR USB dial.";
  else guidance = wsprScheduleError(plan) || "Decodes appear after a complete two-minute receive slot.";
  setText($("wsprGuidance"), guidance);
  drawWsprClock();

  setText($("wsprBeaconState"), beacon?.phase === "transmitting" ? (d?.simulated ? "Simulated Tx" : "On air") : beacon ? "Enabled" : "Off");
  $("wsprBeaconState").classList.toggle("wspr-tx", beacon?.phase === "transmitting");
  $("wsprBeaconOptions").hidden = locked || !d?.local || hidden;
  $("wsprBeaconStopRow").hidden = !beacon;
  $("wsprBeaconStop").disabled = wsprPending || !propagationOnline();
  const beaconPower = $("wsprBeaconPower"), oldPower = beaconPower.value;
  if (fill(beaconPower, JSON.stringify(d?.powers || []), () => [
    new Option("Match your radio", ""), ...(d?.powers || []).map((dbm) => new Option(dbm + " dBm", dbm)),
  ]) && [...beaconPower.options].some((option) => option.value === oldPower)) beaconPower.value = oldPower;
  $("wsprTxConfig").disabled = !available || !d?.beaconReady || !wsprVerifiedDial(plan.dialHz);
  setText($("wsprBeaconGuidance"), beacon ? join(dialLabel(beacon.dialHz), beacon.hz + " Hz audio", beacon.dbm + " dBm",
    plural(beacon.sent, "transmission"), beacon.end ? "Ends " + wsprUtc(beacon.end) : "")
    : rx ? "Stop listening before starting a beacon session."
      : hidden ? "Beacon operation is unavailable in Privacy mode."
        : !d ? "" : !d.local ? "Enable a beacon from the station computer."
          : d.beaconReason || (!wsprVerifiedDial(plan.dialHz) ? "Select a preset and verify the radio dial." : join(d.call, d.grid)));
  setText($("wsprBeaconPlan"), beacon ? join("Every " + (100 / beacon.percent) + " slots",
    beacon.nextTx ? "Next " + wsprUtc(beacon.nextTx) : "", "Stop beacon or Halt Tx to cancel") : "");

  const history = hidden ? null : d?.history;
  const live = hidden ? [] : d?.rows || [];
  const archived = history?.rows || [];
  const decoded = live.length ? live : archived;
  const reports = hidden ? null : d?.reports;
  const reportRows = reports?.rows || [];
  renderWsprHistory(history);
  setText($("wsprDecodeCount"), decoded.length ? join(live.length ? "Current decodes" : "Last 24 hours", plural(decoded.length, "spot")) : "");
  renderWsprTable("wsprDecodedRows", decoded, false, hidden ? "Decodes are hidden in Privacy mode." : rx ? "Waiting for decodes from a complete slot." : "No WSPR decodes yet.");
  const lookingUp = reports?.busy || wsprReportPending;
  $("wsprReportLookup").disabled = !available || !d?.call || !!lookingUp || !!d?.simulated || !!beacon;
  const reportSummary = reportRows.length ? plural(reportRows.length, "report") + " from WSPR.live"
    : !reports?.error && wsprReportCall === d?.call ? "No reception reports found." : "";
  setText($("wsprReportStatus"), hidden ? "Report lookup and display are unavailable in Privacy mode."
    : !d ? "" : !d.local ? "Request reports on the station computer."
      : d.simulated ? "Uploads and report lookups are disabled in a dry run."
      : beacon ? "Look up reception reports after the beacon session."
      : lookingUp ? "Looking up reports on WSPR.live…"
        : join(reports?.error, reportSummary, reports?.uploaded ? plural(reports.uploaded, "spot") + " uploaded to WSPRnet" : "",
          reports?.failed ? plural(reports.failed, "upload failure") : ""));
  renderWsprTable("wsprReportRows", reportRows, true, "");
  drawWsprMap(archived.length ? archived : live, reportRows);
}

function renderWsprHistory(history) {
  const utcHour = S.now - S.now % 3600;
  fill($("wsprHistory"), JSON.stringify([history, utcHour, S.privacy, wsprError]), () => {
    if (S.privacy) return propNote("Listening history is hidden in Privacy mode.");
    if (!history) return propNote(wsprError ? "Listening history unavailable." : "Loading listening history…");
    const samples = new Map((history.hours || []).map((hour) => [hour.utc - hour.utc % 3600, hour]));
    const hours = Array.from({ length: 24 }, (_, i) => {
      const utc = utcHour - (23 - i) * 3600;
      return samples.get(utc) || { utc, count: 0, stations: 0 };
    });
    const max = Math.max(1, ...hours.map(({ count }) => count));
    const axis = (utc) => new Date(utc * 1000).toISOString().slice(11, 16);
    return [
      h("div", { class: "wspr-totals" },
        h("span", null, h("b", { text: history.total }), "Spots"),
        h("span", null, h("b", { text: history.stations }), "Stations"),
        h("span", null, h("b", { text: "24 h" }), "Window")),
      h("div", { class: "wspr-hours", role: "list", "aria-label": "Hourly decoded spots, last 24 hours" },
        hours.map((hour) => {
          const label = join(wsprUtc(hour.utc), plural(hour.count, "spot"), plural(hour.stations, "station"));
          return h("div", { class: "wspr-hour", role: "listitem", title: label, "aria-label": label,
            "data-empty": hour.count === 0 ? "true" : "false" },
          h("i", { "aria-hidden": "true", style: "--wspr-height:" + (hour.count / max * 54) + "px" }));
        })),
      h("div", { class: "wspr-hour-axis", "aria-hidden": "true" }, h("span", { text: axis(hours[0].utc) }),
        h("span", { text: axis(hours[8].utc) }), h("span", { text: axis(hours[16].utc) }), h("span", { text: axis(utcHour) })),
      history.error ? propNote(history.error) : null,
      history.dropped ? propNote(plural(history.dropped, "spot") + " dropped from history.") : null,
    ];
  });
}

function renderWsprTable(id, rows, report, empty) {
  fill($(id), JSON.stringify([rows, empty]), () => {
    if (!rows.length) return empty ? propNote(empty) : [];
    const header = ["Call sign", "Grid", "UTC", "Band", ["SNR", "num"], ["Power", "num"], ["RF (MHz)", "num"]];
    if (!report) header.push(["DT (s)", "num"], ["Drift", "num"]);
    const cell = (text, num) => h("td", { text: text ?? "—", class: "mono-digits" + (num ? " num" : "") });
    const sorted = rows.slice().sort((a, b) => b.utc - a.utc);
    return h("div", { class: "wspr-table-wrap", tabindex: "0", role: "region",
      "aria-label": report ? "WSPR.live reception reports" : "WSPR stations decoded here" },
      h("table", { class: "wspr-table" },
        h("thead", null, h("tr", null, header.map((c) => { const [text, cls] = Array.isArray(c) ? c : [c]; return h("th", { scope: "col", class: cls, text }); }))),
        h("tbody", null, sorted.map((row) => h("tr", null,
          h("th", { scope: "row", text: row.call }), cell(row.grid || "—"),
          h("td", { class: "mono-digits", text: utcTime(row.utc).replace(" UTC", ""), title: wsprUtc(row.utc) }),
          cell(row.band), cell(dB(row.snr), true), cell(row.dbm != null ? row.dbm + " dBm" : null, true),
          cell(row.hz ? (row.hz / 1e6).toFixed(6) : null, true),
          report ? null : cell(row.dt?.toFixed(1), true), report ? null : cell(row.drift, true))))));
  });
}

// Plot the centre of the transmitted locator. Standard WSPR spots may carry only a four-character
// locator, so a marker is an area estimate rather than a precise antenna location.
function wsprGridCentre(grid) {
  const g = String(grid || "").toUpperCase();
  if (!/^[A-R]{2}[0-9]{2}(?:[A-X]{2})?$/.test(g)) return null;
  const lon = (g.charCodeAt(0) - 65) * 20 - 180 + Number(g[2]) * 2;
  const lat = (g.charCodeAt(1) - 65) * 10 - 90 + Number(g[3]);
  if (g.length === 4) return [lat + .5, lon + 1];
  return [lat + (g.charCodeAt(5) - 65 + .5) / 24, lon + (g.charCodeAt(4) - 65 + .5) / 12];
}

function fitWsprMap() {
  if (wsprPoints.length) wsprMap.fitBounds(wsprPoints, { maxZoom: 6, padding: [20, 20] });
}
function drawWsprMap(decoded, reports) {
  if (!wsprMap && page === "wspr" && !S.privacy) {
    $("wsprMap").hidden = false;
    wsprMap = newMap($("wsprMap"));
    wsprMap.setView([15, 0], 1);
    tiles(wsprMap, "detailed");
  }
  $("wsprMap").hidden = S.privacy;
  if (S.privacy) setText($("wsprMapStatus"), "Station locations are hidden in Privacy mode.");
  if (!wsprMap) return;
  const key = JSON.stringify([S.privacy, decoded, reports]);
  if (wsprMapKey === key) return;
  wsprMapKey = key;
  wsprMap._layer.clearLayers();
  wsprPoints = [];
  $("wsprFit").hidden = true;
  if (S.privacy) {
    wsprMap.setView([15, 0], 1);
    return;
  }
  const sources = [
    { rows: decoded, label: "Decoded here", color: css("--gridc"), reporter: false },
    { rows: reports, label: "Reported via WSPR.live", color: css("--me"), reporter: true },
  ];
  for (const { rows, label, color, reporter } of sources) {
    const latest = new Map();
    for (const row of rows) {
      const key = row.call + "|" + row.grid;
      if (!latest.has(key) || latest.get(key).utc < row.utc) latest.set(key, row);
    }
    for (const row of latest.values()) {
      const point = wsprGridCentre(row.grid);
      if (!point) continue;
      const spot = reporter
        ? L.marker(point, { icon: L.divIcon({ className: "wspr-reporter-marker", iconSize: [11, 11] }),
          title: join(row.call, row.grid, label) })
        : L.circleMarker(point, { radius: 5, color, fillOpacity: .8, weight: 2 });
      spot.addTo(wsprMap._layer).bindPopup(h("div", null,
        h("b", { text: join(row.call, row.grid) }),
        h("div", { text: label }),
        h("div", { text: join(wsprUtc(row.utc), row.band, dB(row.snr)) })));
      wsprPoints.push(point);
    }
  }
  $("wsprFit").hidden = !wsprPoints.length;
  setText($("wsprMapStatus"), wsprPoints.length ? "Markers show the centres of reported grids." : "No stations with grid locators to map.");
  if (page === "wspr") wsprMap.invalidateSize();
}

for (const id of ["wsprPreset", "wsprStartKind", "wsprStopKind"]) $(id).addEventListener("change", renderWspr);
for (const id of ["wsprStartAt", "wsprStopAt"]) $(id).addEventListener("input", renderWspr);
$("wsprListen").addEventListener("click", startWspr);
$("wsprSetDial").addEventListener("click", setWsprDial);
$("wsprStop").addEventListener("click", () => changeWspr("wsprStop"));
$("topWsprStop").addEventListener("click", () => S?.sstv ? changeSstv("sstvStop") : S?.js8 ? changeJs8("js8Stop") : changeWspr(S?.beacon ? "beaconStop" : "wsprStop"));
$("wsprBeaconStop").addEventListener("click", () => changeWspr("beaconStop"));
$("wsprBeaconForm").addEventListener("submit", startWsprBeacon);
$("wsprReportLookup").addEventListener("click", lookupWsprReports);
$("wsprFit").addEventListener("click", fitWsprMap);

// ---------------------------------------------------------------- SSTV

let sstvData = null, sstvError = false, sstvPending = false, sstvSeq = 0;
const sstvStateKey = () => JSON.stringify([
  S.versions.sstv, S.privacy, S.receiveDialHz, S.connected, S.running, S.tuning, S.transmitting,
  rxLocked(), !!S.scout?.locked, S.radio.state, Math.floor(S.now / 5),
]);
const sstvTime = (utc) => new Date(utc * 1000).toISOString().slice(0, 16).replace("T", " ") + " UTC";
const sstvMHz = (hz) => (hz / 1e6).toFixed(3) + " MHz";
const sstvImage = (name) => "/api/sstv-image?name=" + encodeURIComponent(name);

async function loadSstv() {
  const seq = ++sstvSeq, privacy = S.privacy;
  try {
    const data = await getJSON("/api/sstv");
    if (page !== "sstv" || seq !== sstvSeq || privacy !== S.privacy) return;
    sstvData = data;
    sstvError = false;
  } catch {
    if (page !== "sstv" || seq !== sstvSeq) return;
    sstvError = true;
  }
  renderSstv();
}

function leaveSstv() {
  sstvSeq++;
}

async function changeSstv(action, value = null) {
  if (sstvPending || !S || !propagationOnline()) return false;
  sstvPending = true;
  renderShell();
  if (page === "sstv") renderSstv();
  try {
    return await act(action, value);
  } finally {
    sstvPending = false;
    delete seen.sstv;
    if (page === "sstv") await loadSstv();
    renderShell();
  }
}

/** What SSTV is doing, for the Dashboard: from the station's state, which every page has. */
function sstvStatus(state) {
  const { sending } = state;
  if (sending) return [sending.mode, sending.label, sstvLeft(sending)];
  return [state.phase === "moving" ? "Tuning" : state.phase === "tuneByHand" ? "Set the dial" : state.receiving ? "Receiving " + state.receiving : "Listening", state.label];
}
const sstvLeft = (sending) => sending.phase === "transmitting" && sending.ends
  ? `${sstvDuration(Math.max(0, sending.ends - S.now))} left` : "tuning and checking the radio";

function sstvPhase(session) {
  if (!session) return "Idle";
  if (session.phase === "moving") return "Tuning";
  if (session.phase === "tuneByHand") return "Set the dial";
  return sstvData?.arriving ? "Receiving " + sstvData.arriving.mode : "Listening";
}

function renderSstv() {
  if (!S) return;
  const d = sstvData, session = d?.session, privacy = S.privacy || d?.privacy;
  const sending = S.sstv?.sending || null;
  const canChange = propagationOnline() && !sstvPending && !sstvError && S.local && !privacy && !!d?.local;
  const preset = $("sstvPreset");
  const old = preset.value;
  fill(preset, JSON.stringify(d?.presets || []), () => (d?.presets || []).map((p) =>
    new Option(join(p.label, p.note), p.id)));
  if (session) preset.value = session.preset;
  else if (old && [...preset.options].some((o) => o.value === old)) preset.value = old;
  else {
    const here = (d?.presets || []).find((p) => p.dialHz === S.receiveDialHz)
      || (d?.presets || []).find((p) => p.band === S.band) || (d?.presets || []).find((p) => p.id === "20m");
    if (here) preset.value = here.id;
  }
  preset.disabled = !canChange || !!sending || (!session && !d?.ready && !d?.send?.ready);

  const status = $("sstvPhase");
  setText(status, privacy ? "Private" : !d ? sstvError ? "Status unavailable" : "Loading…" : sending && !session ? "Paused" : sstvPhase(session));
  status.classList.toggle("wspr-rx", !!session);
  const chosen = (d?.presets || []).find((p) => p.id === preset.value);
  setText($("sstvDialStatus"), join(
    session ? `Radio dial ${sstvMHz(session.dialHz)} USB` : S.receiveDialHz ? "Current dial " + dialLabel(S.receiveDialHz) : "",
    d?.simulated ? "Simulated radio" : ""));
  $("sstvListen").hidden = !!session || !!sending;
  $("sstvListen").disabled = !canChange || !d?.ready || !chosen;
  $("sstvStop").hidden = !session;
  $("sstvStop").disabled = sstvPending || !propagationOnline();

  let guidance = "";
  if (privacy) guidance = "Turn off Privacy mode to monitor SSTV.";
  else if (!d) guidance = sstvError ? "Couldn't load SSTV status. Retrying…" : "Reading station status…";
  else if (session?.phase === "tuneByHand") guidance = `The radio can't be tuned from here. Set it to ${sstvMHz(session.dialHz)} in its data USB mode.`;
  else if (session?.phase === "moving") guidance = `Tuning the radio to ${sstvMHz(session.dialHz)}…`;
  else if (session) guidance = join(
    `Listening on ${session.label}`, session.sideband === "LSB" ? `heard on a USB dial at ${sstvMHz(session.dialHz)}` : "",
    session.heard ? `${session.heard} received` : "", "QSO controls are paused");
  else if (sending) guidance = d.local ? "Listening is paused while a picture is sent."
    : join(`Sending ${sending.mode} on ${sending.label}`, sstvLeft(sending), "Stop SSTV or Halt Tx unkeys at once");
  else if (!d.local) guidance = "Start the SSTV monitor on the station computer.";
  else if (!d.ready) guidance = d.reason;
  else if (chosen) guidance = chosen.sideband === "LSB"
    ? `${chosen.band} SSTV uses lower sideband. The radio stays in data USB at ${sstvMHz(chosen.dialHz)} and the picture is decoded from the mirrored audio. Transmitting is locked while listening.`
    : `The radio is tuned to ${sstvMHz(chosen.dialHz)} in data USB. Transmitting is locked while listening.`;
  setText($("sstvGuidance"), guidance);
  if (d?.error) setText($("sstvGuidance"), join(guidance, d.error));

  // The picture arriving: a preview, redrawn as lines come in.
  const a = !privacy && d?.arriving, live = $("sstvLive");
  if (a?.preview != null) {
    const src = "/api/sstv-image?preview=" + a.preview;
    if (live.dataset.src !== src) { live.dataset.src = src; live.src = src; }
    live.hidden = false;
  } else if (!a && live.dataset.src) {
    delete live.dataset.src;
    live.removeAttribute("src");
    live.hidden = true;
  }
  $("sstvLiveEmpty").hidden = !live.hidden;
  setText($("sstvLiveEmpty"), a ? `Receiving ${a.mode}…` : session?.phase === "listening" ? "Waiting for a picture" : "No picture being received");
  setText($("sstvLiveTitle"), a ? `Receiving ${a.mode}` : "Receiving");
  // Recognised partway through (its start code missed): drawn from the first line heard, so how
  // far it has to go isn't known.
  const progress = $("sstvProgress");
  progress.hidden = !a || a.joined;
  if (a && !a.joined) {
    progress.max = a.height;
    progress.value = a.rows;
  }
  const elapsed = a ? Math.max(0, S.now - a.since) : 0;
  setText($("sstvLiveInfo"), !a ? "" : a.joined
    ? join(`${a.width}×${a.height}`, "joined partway", plural(a.rows, "line"))
    : join(`${a.width}×${a.height}`, `${Math.min(100, Math.round(100 * a.rows / a.height))}%`, `${Math.max(0, Math.round(a.seconds - elapsed))} s left`));

  const pictures = privacy ? [] : d?.pictures || [];
  setText($("sstvCount"), d && !privacy ? d.total > pictures.length ? `Newest ${pictures.length} of ${d.total}` : plural(d.total, "picture") : "");
  fill($("sstvGallery"), JSON.stringify([privacy, pictures.map((p) => p.name), !!d]), () => pictures.length
    ? pictures.map((p) => h("button", { class: "sstv-thumb", type: "button", "data-focus-key": p.name, onclick: () => showSstvPicture(p) },
      h("img", { src: sstvImage(p.name), alt: `${p.mode} picture ${p.sent ? "sent" : "received"} ${sstvTime(p.utc)}`, loading: "lazy" }),
      h("span", {}, h("b", { text: p.mode }), " · " + join(p.band, p.sent ? "sent" : p.complete ? "" : "partial")),
      h("span", { class: "mono-digits", text: sstvTime(p.utc) })))
    : [h("div", { class: "hint", text: privacy ? "Hidden in Privacy mode." : !d ? "" : "Pictures you receive and send are saved here." })]);
  setText($("sstvFolder"), d?.folder && pictures.length ? "Saved in " + d.folder : "");
  renderSstvSend(d, sending, canChange, chosen);
  $("sstvOpenFolder").hidden = !d?.folder;
}

async function showSstvPicture(p) {
  const content = h("div", { class: "sstv-view" },
    h("img", { src: sstvImage(p.name), alt: `${p.mode} picture` }),
    h("div", { class: "hint", text: join(p.mode, `${p.width}×${p.height}`, sstvMHz(p.hz) + " " + p.sideband, p.complete ? "" : "Partial picture") }));
  const actions = S?.local
    ? [{ label: "Show in folder", value: "reveal", cls: "primary" }, { label: "Delete", value: "delete", cls: "danger" }]
    : [{ label: "Download", value: "save", cls: "primary" }];
  if (sstvData?.send && !p.sent) actions.splice(1, 0, { label: "Reply with this picture", value: "reply" });
  const r = await sheet({ title: join(p.sent ? "Sent" : "", sstvTime(p.utc)), content, actions });
  if (r === "reveal") await act("sstvReveal", p.name);
  else if (r === "reply") useSstvPicture(sstvImage(p.name), "received");
  else if (r === "save") {
    const link = h("a", { href: sstvImage(p.name), download: p.name });
    document.body.append(link);
    link.click();
    link.remove();
  } else if (r === "delete") {
    const ok = await ask({ title: "Delete this picture?", text: "It's removed from the SSTV folder.", ok: "Delete", cls: "danger" });
    if (ok) await changeSstv("sstvDelete", p.name);
  }
}

// Sending: the page composes the picture at the mode's exact size, so what's shown is what's sent.
let sstvTxSource = null, sstvTxComposed = "";

function sstvTxMode() {
  return sstvData?.send?.modes.find((m) => m.id === $("sstvTxMode").value) || null;
}

let sstvTxSources = 0;
function setSstvSource(image, kind) {
  sstvTxSource = { image, kind, id: ++sstvTxSources };
  composeSstv();
  $("sstvSendCard").scrollIntoView({ block: "nearest", behavior: "smooth" });
}

/** A picture to send from this page's server: one received, to reply with. */
function useSstvPicture(url, kind) {
  const image = new Image();
  image.onload = () => setSstvSource(image, kind);
  image.onerror = () => toast("That picture couldn't be opened.", false);
  image.src = url;
}

/** A picture file: decoded here (the page's policy allows no blob: images), turned upright. */
async function useSstvFile(file) {
  try {
    setSstvSource(await createImageBitmap(file, { imageOrientation: "from-image" }), "file");
    return;
  } catch { /* an older engine: read it as a data: URL */ }
  const reader = new FileReader();
  reader.onload = () => useSstvPicture(String(reader.result), "file");
  reader.onerror = () => toast("That picture couldn't be opened.", false);
  reader.readAsDataURL(file);
}

function sstvFitText(g, text, size, max, weight = 700) {
  let px = size;
  do {
    g.font = `${weight} ${px}px -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif`;
    if (g.measureText(text).width <= max) break;
    px -= 1;
  } while (px > 6);
  return px;
}

function sstvOutlined(g, text, x, y, px) {
  g.lineJoin = "round";
  g.lineWidth = Math.max(2, px / 7);
  g.strokeStyle = "rgba(0,0,0,0.85)";
  g.strokeText(text, x, y);
  g.fillStyle = "#fff";
  g.fillText(text, x, y);
}

/** The call sign card: the station's call and grid on a plain background. */
function sstvCard(g, w, h, send) {
  const sky = g.createLinearGradient(0, 0, w, h);
  sky.addColorStop(0, "#123a6b");
  sky.addColorStop(1, "#1d8a8a");
  g.fillStyle = sky;
  g.fillRect(0, 0, w, h);
  g.textAlign = "center";
  g.textBaseline = "middle";
  const call = send.call || "";
  const px = sstvFitText(g, call, Math.round(h * 0.26), w * 0.86, 800);
  sstvOutlined(g, call, w / 2, h * 0.4, px);
  const line = join(send.grid, "SSTV");
  const small = sstvFitText(g, line, Math.round(h * 0.09), w * 0.8, 600);
  sstvOutlined(g, line, w / 2, h * 0.4 + px * 0.75, small);
}

function composeSstv() {
  const send = sstvData?.send, m = sstvTxMode(), c = $("sstvTxCanvas");
  if (!send || !m) return;
  const { width: w, height: h } = m;
  if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
  const g = c.getContext("2d");
  g.save();
  g.fillStyle = "#000";
  g.fillRect(0, 0, w, h);
  const image = sstvTxSource?.image;
  if (image) {
    // Fill the frame, cropping the longer side.
    const nw = image.naturalWidth || image.width, nh = image.naturalHeight || image.height;
    const scale = Math.max(w / nw, h / nh);
    const iw = nw * scale, ih = nh * scale;
    g.imageSmoothingQuality = "high";
    g.drawImage(image, (w - iw) / 2, (h - ih) / 2, iw, ih);
  } else {
    sstvCard(g, w, h, send);
  }
  const caption = join($("sstvTxCall").checked && image ? send.call : "", $("sstvTxText").value.trim());
  if (caption) {
    const bar = Math.round(h * 0.14);
    g.fillStyle = "rgba(0,0,0,0.55)";
    g.fillRect(0, h - bar, w, bar);
    g.textAlign = "center";
    g.textBaseline = "middle";
    const px = sstvFitText(g, caption, Math.round(bar * 0.62), w * 0.94);
    sstvOutlined(g, caption, w / 2, h - bar / 2, px);
  }
  g.restore();
  sstvTxComposed = JSON.stringify([m.id, send.call, send.grid, $("sstvTxCall").checked, $("sstvTxText").value, sstvTxSource?.id || 0]);
  c.setAttribute("aria-label", join("Picture to send", m.name, sstvTxSource ? (sstvTxSource.kind === "received" ? "reply" : "your picture") : "call sign card", caption));
}

function sstvDuration(seconds) {
  const s = Math.round(seconds);
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min ${String(s % 60).padStart(2, "0")} s`;
}

function renderSstvSend(d, sending, canChange, chosen) {
  const send = d?.send, card = $("sstvSendCard");
  card.hidden = !send || !!S.privacy;
  if (card.hidden) return;
  const select = $("sstvTxMode");
  fill(select, JSON.stringify(send.modes.map((m) => m.id)), () =>
    send.modes.map((m) => new Option(`${m.name} · ${sstvDuration(m.seconds)}`, m.id)));
  if (!select.value || !send.modes.some((m) => m.id === select.value)) select.value = pref("sstvTxMode", "MartinM1");
  if (!send.modes.some((m) => m.id === select.value)) select.value = send.modes[0]?.id || "";
  const key = JSON.stringify([select.value, send.call, send.grid, $("sstvTxCall").checked, $("sstvTxText").value, sstvTxSource?.id || 0]);
  if (key !== sstvTxComposed) composeSstv();

  const phase = $("sstvSendPhase");
  const on = sending?.phase === "transmitting";
  setText(phase, !sending ? "Ready" : on ? "Transmitting" : sending.phase === "starting" ? "Keying" : "Preparing");
  phase.classList.toggle("sstv-state-tx", !!sending);
  for (const id of ["sstvTxMode", "sstvTxText", "sstvTxChoose", "sstvTxCard", "sstvTxCall"]) $(id).disabled = !!sending || !canChange;
  $("sstvTxSend").hidden = !!sending;
  $("sstvTxSend").disabled = !canChange || !send.ready || !chosen || !sstvTxMode();
  $("sstvTxStop").hidden = !sending;
  $("sstvTxStop").disabled = !propagationOnline();
  const progress = $("sstvTxProgress");
  progress.hidden = !sending?.ends;
  let guidance;
  if (sending) {
    const left = sending.ends ? Math.max(0, sending.ends - S.now) : sending.seconds;
    if (sending.ends) {
      progress.max = sending.seconds;
      progress.value = clamp(sending.seconds - left, 0, sending.seconds);
    }
    guidance = join(`Sending ${sending.mode} on ${sending.label}`, sstvLeft(sending),
      "Stop sending or Halt Tx unkeys at once");
  } else if (!send.ready) guidance = send.reason;
  else if (!chosen) guidance = "Choose a frequency above.";
  else {
    const m = sstvTxMode();
    guidance = join(m ? `${m.name} keeps the transmitter on for ${sstvDuration(m.seconds)}` : "",
      chosen.sideband === "LSB" ? `sent as LSB from the USB dial at ${sstvMHz(chosen.dialHz)}` : "",
      d.session ? "listening pauses while sending" : "");
  }
  setText($("sstvTxGuidance"), guidance);
}

async function sendSstv() {
  const d = sstvData, m = sstvTxMode(), p = (d?.presets || []).find((x) => x.id === $("sstvPreset").value);
  if (!d?.send?.ready || !m || !p || sstvPending) return;
  composeSstv();
  const preview = h("img", { class: "sstv-sheet-preview", src: $("sstvTxCanvas").toDataURL("image/png"), alt: "Picture to send" });
  // Highest Tx audio (without split) is set below SSTV's top tone: perhaps because the radio
  // loses power on high audio. SSTV's tones can't move, so say so rather than refuse.
  const top = d.send.highestTone?.[p.sideband === "LSB" ? "lsb" : "usb"] || 2300;
  const audio = !d.send.split && d.send.txMaxHz < top
    ? h("div", { class: "s-text", text: `SSTV uses audio up to ${top} Hz, above your Highest Tx audio (${d.send.txMaxHz} Hz). If you set that lower because the radio loses power on high audio, the picture's bright parts may go out weaker.` })
    : null;
  const content = h("div", {}, preview, audio,
    h("div", { class: "s-text", text: `The radio transmits continuously for ${sstvDuration(m.seconds)} at its current power. SSTV keeps the transmitter on the whole time: turn the power down if the radio or amplifier isn't rated for that.` }),
    h("div", { class: "s-text", text: "Listen first and make sure the frequency is clear. Identify with your call sign, on the picture or as your licence requires." }));
  const ok = await sheet({ title: `Send ${m.name} on ${p.label}?`, content, actions: [{ label: "Send", value: "send", cls: "primary" }] });
  if (ok !== "send" || !sstvData?.send?.ready) return;
  const blob = await new Promise((resolve) => $("sstvTxCanvas").toBlob(resolve, "image/png"));
  if (!blob) { toast("The picture couldn't be prepared.", false); return; }
  let res;
  try {
    const r = await fetch("/api/sstv-picture?mode=" + encodeURIComponent(m.id), { method: "POST", headers: { "Content-Type": "image/png" }, body: blob });
    res = await r.json();
  } catch {
    res = { ok: false, message: "The picture couldn't be sent to QSO Studio." };
  }
  if (!res.ok) { toast(res.message, false); return; }
  await changeSstv("sstvSend", JSON.stringify({ preset: p.id, mode: m.id, picture: Number(res.message) }));
}

$("sstvListen").addEventListener("click", () => changeSstv("sstvStart", $("sstvPreset").value));
$("sstvPreset").addEventListener("change", () => {
  if (sstvData?.session) changeSstv("sstvStart", $("sstvPreset").value);
  else renderSstv();
});
$("sstvStop").addEventListener("click", () => changeSstv("sstvStop"));
$("sstvOpenFolder").addEventListener("click", () => act("sstvReveal"));
$("sstvTxChoose").addEventListener("click", () => $("sstvTxFile").click());
$("sstvTxFile").addEventListener("change", () => {
  const file = $("sstvTxFile").files?.[0];
  $("sstvTxFile").value = "";
  if (file) useSstvFile(file);
});
$("sstvTxCard").addEventListener("click", () => { sstvTxSource = null; composeSstv(); });
$("sstvTxMode").addEventListener("change", () => { setPref("sstvTxMode", $("sstvTxMode").value); composeSstv(); renderSstv(); });
$("sstvTxText").addEventListener("input", () => { setPref("sstvTxText", $("sstvTxText").value); composeSstv(); });
$("sstvTxCall").addEventListener("change", composeSstv);
$("sstvTxSend").addEventListener("click", sendSstv);
// At once, whatever else is waiting for an answer.
$("sstvTxStop").addEventListener("click", () => act("sstvStop").then(loadSstv));
$("sstvTxText").value = pref("sstvTxText", "");

// ---------------------------------------------------------------- JS8

let js8Data = null, js8Error = false, js8Pending = false, js8Seq = 0;
let js8PreviewSeq = 0, js8PreviewTimer = 0, js8PreviewKey = "", js8Preview = null;
/** The message Enter was pressed on before its preview came: sent as soon as it does. */
let js8SendKey = "";
const js8StateKey = () => JSON.stringify([
  S.versions.js8, S.privacy, S.receiveDialHz, S.connected, S.running, S.tuning, S.transmitting, S.js8?.phase, S.js8?.sending?.phase,
  rxLocked(), !!S.scout?.locked, S.radio.state, Math.floor(S.now / 5),
]);
const js8Report = (snr) => snr == null ? "" : (snr < 0 ? "−" : "+") + String(Math.abs(snr)).padStart(2, "0") + " dB";
const js8Sent = (snr) => (snr < 0 ? "-" : "+") + String(Math.abs(snr)).padStart(2, "0");
/** The usual messages. The ones to a station need one in To. */
const JS8_QUICK = [
  { label: "CQ", title: "Call anyone", text: (d) => "CQ CQ CQ " + js8Grid(d), all: true },
  { label: "Heartbeat", title: "Say you're here; stations set to answer send a report", text: (d) => "HB " + js8Grid(d), all: true },
  { label: "Report", title: "How well you hear them", text: (d) => {
    const heard = js8Heard(d, $("js8To").value);
    return heard ? "SNR " + js8Sent(heard.snr) : "";
  } },
  { label: "SNR?", title: "Ask how well they hear you", text: () => "SNR?" },
  { label: "GRID?", title: "Ask for their grid", text: () => "GRID?" },
  { label: "INFO?", title: "Ask about their station", text: () => "INFO?" },
  { label: "STATUS?", title: "Ask for their status", text: () => "STATUS?" },
  { label: "HEARING?", title: "Ask whom they hear", text: () => "HEARING?" },
  { label: "AGN?", title: "Ask them to repeat", text: () => "AGN?" },
  { label: "73", title: "Best regards", text: () => "73" },
];
const js8Grid = (d) => (d?.send?.grid || "").slice(0, 4).toUpperCase();
const js8Heard = (d, call) => (d?.stations || []).find((s) => s.call === call.trim().toUpperCase());

async function loadJs8() {
  const seq = ++js8Seq, privacy = S.privacy;
  try {
    const data = await getJSON("/api/js8");
    if (page !== "js8" || seq !== js8Seq || privacy !== S.privacy) return;
    js8Data = data;
    js8Error = false;
  } catch {
    if (page !== "js8" || seq !== js8Seq) return;
    js8Error = true;
  }
  renderJs8();
}

function leaveJs8() {
  js8Seq++;
}

async function changeJs8(action, value = null) {
  if (js8Pending || !S || !propagationOnline()) return false;
  js8Pending = true;
  renderShell();
  if (page === "js8") renderJs8();
  try {
    return await act(action, value);
  } finally {
    js8Pending = false;
    delete seen.js8;
    if (page === "js8") await loadJs8();
    renderShell();
  }
}

/** How the message would go out: its frames depend on the station's own coding, so it's asked. */
function previewJs8() {
  const text = $("js8Text").value.trim(), to = $("js8To").value.trim(), speed = $("js8Speed").value;
  const key = JSON.stringify([text, to, speed]);
  if (key === js8PreviewKey) return;
  js8PreviewKey = key;
  js8Preview = null;
  js8SendKey = "";
  const seq = ++js8PreviewSeq;
  clearTimeout(js8PreviewTimer);
  if (!text || !speed) return;
  js8PreviewTimer = setTimeout(async () => {
    let got = null;
    try { got = await getJSON("/api/js8-preview?" + new URLSearchParams({ text, to, speed })); } catch { got = null; }
    if (seq !== js8PreviewSeq) return;
    js8Preview = got;
    // Asked again a little later if it failed.
    if (!got) js8PreviewTimer = setTimeout(() => { js8PreviewKey = ""; if (page === "js8") renderJs8(); }, 2000);
    const send = got && js8SendKey === key;
    js8SendKey = "";
    if (page !== "js8") return;
    renderJs8();
    if (send) sendJs8();
  }, 200);
}

function chooseJs8(call, speed) {
  if (!js8Data?.local) return;
  $("js8To").value = call;
  if (speed) { $("js8Speed").value = speed; setPref("js8Speed", speed); }
  renderJs8();
  $("js8Text").focus();
}

function js8AutoRequest() {
  return JSON.stringify({
    preset: js8Data.session.preset, speed: $("js8Speed").value, hz: Number($("js8Hz").value), reply: $("js8Reply").checked,
    ack: $("js8Ack").checked, heartbeat: Number($("js8Heartbeat").value), info: $("js8Info").value, status: $("js8Status").value,
  });
}
const js8Automatic = () => { const a = js8Data?.session?.auto; return !!a && (a.reply || a.ack || a.heartbeat > 0); };
/** Settings the automatic messages use changed. */
function updateJs8Auto() {
  if (js8Data?.session && js8Automatic()) changeJs8("js8Auto", js8AutoRequest());
}

function renderJs8() {
  if (!S) return;
  const d = js8Data, session = d?.session, privacy = S.privacy || d?.privacy;
  const sending = d?.sending || null;
  const canChange = propagationOnline() && !js8Pending && !js8Error && S.local && !privacy && !!d?.local;
  const preset = $("js8Preset");
  const old = preset.value;
  fill(preset, JSON.stringify(d?.presets || []), () => (d?.presets || []).map((p) => new Option(p.label, p.id)));
  if (session) preset.value = session.preset;
  else if (old && [...preset.options].some((o) => o.value === old)) preset.value = old;
  else {
    const here = (d?.presets || []).find((p) => p.id === S.band) || (d?.presets || []).find((p) => p.id === "40m");
    if (here) preset.value = here.id;
  }
  preset.disabled = !canChange || !!sending || (!session && !d?.ready);

  const status = $("js8Phase");
  setText(status, privacy ? "Private" : !d ? js8Error ? "Status unavailable" : "Loading…" : !session ? "Idle"
    : ({ moving: "Tuning", tuneByHand: "Set the dial", sending: "Sending" })[session.phase] || "Listening");
  status.classList.toggle("wspr-rx", !!session && !sending);
  status.classList.toggle("wspr-tx", !!sending);
  const chosen = (d?.presets || []).find((p) => p.id === preset.value);
  setText($("js8DialStatus"), join(
    session ? `Radio dial ${sstvMHz(session.dialHz)} USB` : S.receiveDialHz ? "Current dial " + dialLabel(S.receiveDialHz) : "",
    d?.simulated ? "Simulated radio" : ""));
  $("js8Listen").hidden = !!session;
  $("js8Listen").disabled = !canChange || !d?.ready || !chosen;
  $("js8Stop").hidden = !session;
  $("js8Stop").disabled = js8Pending || !propagationOnline();
  let guidance = "";
  if (privacy) guidance = "Turn off Privacy mode to use JS8.";
  else if (!d) guidance = js8Error ? "Couldn't load JS8 status. Retrying…" : "Reading station status…";
  else if (session?.phase === "tuneByHand") guidance = `The radio can't be tuned from here. Set it to ${sstvMHz(session.dialHz)} in its data USB mode.`;
  else if (session?.phase === "moving") guidance = `Tuning the radio to ${sstvMHz(session.dialHz)}…`;
  else if (session) guidance = "Decoding Slow, Normal, Fast and Turbo together. FT8 and FT4 are paused.";
  else if (!d.local) guidance = "Start JS8 on the station computer.";
  else if (!d.ready) guidance = d.reason;
  else guidance = "Typed messages with stations using JS8Call or QSO Studio. FT8 and FT4 pause while JS8 is on.";
  setText($("js8Guidance"), d?.error && !privacy ? join(guidance, d.error) : guidance);

  // Sending: only on the station computer.
  $("js8SendCard").hidden = $("js8AutoCard").hidden = !d?.local || privacy || !session;
  const speeds = d?.speeds || [], speed = $("js8Speed"), want = speed.value || pref("js8Speed", "Normal");
  fill(speed, JSON.stringify(speeds), () => speeds.map((s) => new Option(`${s.name} · ${s.period} s, ${Math.round(s.bandwidth)} Hz`, s.name)));
  if (speeds.some((s) => s.name === want)) speed.value = want;
  previewJs8();
  const to = $("js8To").value.trim();
  fill($("js8Quick"), JSON.stringify([!!to, js8Grid(d), js8Heard(d, to)?.snr]), () => JS8_QUICK.map((q) => {
    const text = q.text(d).trim();
    return h("button", { class: "btn small", type: "button", "data-focus-key": q.label, title: q.title, disabled: !text || (!q.all && !to), onclick: () => {
      if (q.all) $("js8To").value = "";
      $("js8Text").value = text;
      renderJs8();
      $("js8Text").focus();
    } }, q.label);
  }));
  const p = js8Preview;
  setText($("js8Preview"), !$("js8Text").value.trim() ? "Click a station or a message to answer it. A call sign or @ALLCALL works in To; leave it empty to send to everyone listening."
    : !p ? "…" : p.error || `Sends “${p.text}” in ${plural(p.frames, "frame")}, ${plural(p.seconds, "second")}.`);
  const tx = sending && $("js8Progress");
  $("js8Progress").hidden = !sending;
  if (tx) {
    const now = S.now, total = (sending.ends || 0) - (sending.starts || 0);
    if (sending.phase === "transmitting" && total > 0) { tx.max = total; tx.value = Math.min(total, Math.max(0, now - sending.starts)); }
    else tx.removeAttribute("value");
  }
  const sendPhase = $("js8SendPhase");
  setText(sendPhase, !sending ? d?.send?.ready ? "Ready" : "Not ready" : sending.phase === "transmitting" ? "Transmitting" : "Waiting for its period");
  sendPhase.classList.toggle("wspr-tx", !!sending);
  $("js8Send").hidden = !!sending;
  // Without a preview yet, a click or Enter waits for it.
  $("js8Send").disabled = !canChange || !d?.send?.ready || !$("js8Text").value.trim() || !!p?.error;
  $("js8Cancel").hidden = !sending;
  $("js8Cancel").disabled = !propagationOnline();
  $("js8Log").disabled = !canChange;
  setText($("js8SendGuidance"), sending ? `${sending.automatic ? "Automatic: " : ""}${sending.text} · ${sending.hz} Hz · ${sending.speed}`
    : session && !d?.send?.ready ? d?.send?.reason || "" : "Listen first, and choose an offset nobody is using.");

  const a = session?.auto, on = js8Automatic();
  if (a && !js8Pending) {
    $("js8Reply").checked = a.reply;
    $("js8Ack").checked = a.ack;
    // Even while it has the focus: after Halt Tx, an old choice left here would go out with the next change.
    const every = String(a.heartbeat);
    if ($("js8Heartbeat").value !== every) $("js8Heartbeat").value = every;
  }
  for (const id of ["js8Reply", "js8Ack", "js8Heartbeat"]) $(id).disabled = !canChange || !session;
  setText($("js8AutoState"), on ? "On" : "Off");
  $("js8AutoState").classList.toggle("wspr-tx", on);
  setText($("js8AutoGuidance"), a?.heartbeat > 0 && a.nextHeartbeat
    ? `Next heartbeat after ${new Date(a.nextHeartbeat * 1000).toISOString().slice(11, 16)} UTC. The radio transmits by itself: stay with it.`
    : on ? "The radio transmits by itself: stay with it. This goes off after an hour without anyone at this page."
      : "Answers SNR?, GRID?, HEARING?, AGN?, INFO? and STATUS?, and acknowledges MSG. Off each time JS8 starts.");

  renderJs8Lists(privacy ? null : d);
}

function renderJs8Lists(d) {
  const show = $("js8Show").value, minute = Math.floor(S.now / 30);
  const messages = (d?.messages || []).filter((m) => show === "all" || (show === "talk" ? m.kind !== "heartbeat" : m.mine || m.toMe));
  // Rows fill in To, on the station computer while there's something to send with.
  const writable = !!d?.local && !!d?.session;
  fill($("js8Messages"), JSON.stringify([messages, writable]), () => messages.length ? messages.map((m) => {
    const who = m.from || "Unknown station";
    const line = h("span", { class: "js8-what" }, h("b", { text: who }), " ", m.to && m.to !== "@HB" && m.to !== "@ALLCALL" ? h("span", { text: "to " + m.to + ": " }) : "", m.text,
      m.state === "receiving" ? h("small", { text: " receiving…" }) : m.state === "cut" ? h("small", { text: m.mine ? " stopped" : " cut off" }) : "");
    const info = h("small", { class: "js8-info", text: join(m.mine ? "Sent" : js8Report(m.snr), `${m.hz} Hz`, m.speed,
      m.lost && m.state !== "receiving" ? "incomplete" : "", m.doubtful ? "may be wrong" : "") });
    const time = h("small", { text: new Date(m.utc * 1000).toISOString().slice(11, 19) });
    const cls = "js8-row" + (m.mine ? " js8-mine" : m.toMe ? " js8-me" : "") + (m.doubtful ? " js8-doubtful" : "");
    return m.mine || !m.from || !writable ? h("div", { class: cls }, line, time, info)
      : h("button", { class: cls, type: "button", "data-focus-key": `m${m.id}`, title: `Write to ${m.from}`, onclick: () => chooseJs8(m.from, m.speed) }, line, time, info);
  }) : h("div", { class: "sstv-empty", text: d?.session ? "Nothing heard yet" : "Start listening to see messages" }));
  const stations = d?.stations || [];
  setText($("js8Count"), stations.length ? plural(stations.length, "station") : "");
  fill($("js8Stations"), JSON.stringify([stations, minute, writable]), () => stations.length ? stations.map((s) => {
    const age = Math.max(0, Math.round((S.now - s.utc) / 60));
    const kids = [h("span", { class: "js8-what" }, h("b", { text: s.call }), " ", s.grid), h("small", { text: age ? `${age} min ago` : "now" }),
      h("small", { class: "js8-info", text: join(js8Report(s.snr), s.report != null ? `hears you ${js8Report(s.report)}` : "", `${s.hz} Hz`, s.speed) })];
    return writable ? h("button", { class: "js8-row", type: "button", "data-focus-key": s.call, title: `Write to ${s.call}`, onclick: () => chooseJs8(s.call, s.speed) }, kids)
      : h("div", { class: "js8-row" }, kids);
  }) : h("div", { class: "sstv-empty", text: "None yet" }));
  $("js8Folder").hidden = !d?.local;
}

async function sendJs8(event) {
  event?.preventDefault();
  const d = js8Data;
  if (!d?.send?.ready || !d.session || js8Pending) return;
  previewJs8();
  if (!js8Preview) js8SendKey = js8PreviewKey;
  if (!js8Preview || js8Preview.error) return;
  const ok = await changeJs8("js8Send", JSON.stringify({
    preset: d.session.preset, speed: $("js8Speed").value, hz: Number($("js8Hz").value), to: $("js8To").value, text: $("js8Text").value,
  }));
  if (ok) { $("js8Text").value = ""; renderJs8(); }
}

async function logJs8() {
  const d = js8Data, call = $("js8To").value.trim().toUpperCase(), heard = js8Heard(d, call);
  const field = (id, label, value, max) => h("label", { class: "wspr-field" }, label,
    h("input", { class: "search", type: "text", id, value, maxlength: max, autocomplete: "off", spellcheck: "false" }));
  const content = h("div", { class: "js8-log" },
    field("js8LogCall", "Call sign", call.startsWith("@") ? "" : call, 12), field("js8LogGrid", "Grid", heard?.grid || "", 6),
    field("js8LogSent", "Report sent, dB", heard ? js8Sent(heard.snr) : "", 4),
    field("js8LogRcvd", "Report received, dB", heard?.report != null ? js8Sent(heard.report) : "", 4));
  const typed = () => JSON.stringify(Object.fromEntries([["call", "js8LogCall"], ["grid", "js8LogGrid"], ["sent", "js8LogSent"], ["rcvd", "js8LogRcvd"]]
    .map(([k, id]) => [k, content.querySelector("#" + id).value.trim()])));
  const ok = await sheet({ title: "Log a JS8 contact", text: "Logged now, on this frequency, as MFSK with submode JS8.", content, actions: [{ label: "Log contact", value: "log", cls: "primary" }] });
  if (ok === "log" && await changeJs8("js8Log", typed())) toast("Contact logged");
}

$("js8Listen").addEventListener("click", () => changeJs8("js8Start", $("js8Preset").value));
$("js8Preset").addEventListener("change", () => {
  if (js8Data?.session) changeJs8("js8Start", $("js8Preset").value);
  else renderJs8();
});
$("js8Stop").addEventListener("click", () => changeJs8("js8Stop"));
// At once, whatever else is waiting for an answer.
$("js8Cancel").addEventListener("click", () => act("js8Cancel").then(loadJs8));
$("js8SendCard").addEventListener("submit", sendJs8);
$("js8Log").addEventListener("click", logJs8);
$("js8Folder").addEventListener("click", () => act("js8Folder"));
$("js8Show").addEventListener("change", () => { setPref("js8Show", $("js8Show").value); renderJs8(); });
for (const id of ["js8To", "js8Text"]) $(id).addEventListener("input", renderJs8);
$("js8Text").addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.isComposing) { e.preventDefault(); $("js8SendCard").requestSubmit(); }
});
$("js8Speed").addEventListener("change", () => { setPref("js8Speed", $("js8Speed").value); renderJs8(); updateJs8Auto(); });
$("js8Hz").addEventListener("change", () => { setPref("js8Hz", $("js8Hz").value); updateJs8Auto(); });
for (const id of ["js8Reply", "js8Ack", "js8Heartbeat"]) $(id).addEventListener("change", () => {
  if (js8Data?.session) changeJs8("js8Auto", js8AutoRequest());
});
for (const id of ["js8Info", "js8Status"]) {
  $(id).value = pref(id, "");
  $(id).addEventListener("change", () => { setPref(id, $(id).value); updateJs8Auto(); });
}
$("js8Hz").value = pref("js8Hz", "1500");
$("js8Show").value = pref("js8Show", "all");

// ---------------------------------------------------------------- offline reference atlas

let atlasPosition = null, atlasItems = [], atlasSearchSeq = 0, atlasGpsSeq = 0;
let atlasSession = 0, atlasBusy = false, atlasGpsPending = false, atlasLoaded = false;
const atlasAvailable = () => !!(S?.local && loopbackPage && !S.privacy);
const atlasOnline = () => atlasAvailable() && $("offline").hidden && !document.body.classList.contains("stale");
const atlasPoint = (lat, lon) => Number.isFinite(lat) && Math.abs(lat) <= 90
  && Number.isFinite(lon) && Math.abs(lon) <= 180;
const atlasStatus = (id, message) => setText($(id), message);
const atlasSource = (item) => join(item.source === "csv" ? "Local CSV" : item.source === "manual" ? "Manual entry" : item.source,
  item.sourceDate ? (item.source === "csv" ? "file date " : "") + item.sourceDate : "",
  item.ageDays == null ? "" : plural(item.ageDays, "day") + " old");

function clearPrivateAtlasState() {
  atlasSession++;
  atlasSearchSeq++;
  atlasGpsSeq++;
  atlasPosition = null;
  atlasItems = [];
  atlasBusy = atlasGpsPending = atlasLoaded = false;
  for (const id of ["atlasSearchForm", "atlasCoordinateForm", "atlasLocatorForm", "atlasManualForm"]) $(id).reset();
  for (const id of ["atlasMap", "atlasMapCaption", "atlasResults", "atlasSources", "atlasSearchStatus", "atlasPositionStatus", "atlasToolsStatus"])
    $(id).replaceChildren();
  $("atlasPanel").hidden = true;
  $("atlasPanel").open = false;
}

function renderAtlasAvailability() {
  const available = atlasAvailable();
  const panel = $("atlasPanel");
  if (!available && !panel.hidden) clearPrivateAtlasState();
  panel.hidden = !available;
  if (!available || !panel.open) return;
  const writable = atlasOnline() && !atlasBusy;
  $("atlasUseGrid").hidden = !atlasPosition;
  $("atlasUseGrid").disabled = !atlasCanCopy();
  $("atlasClearPosition").hidden = !atlasPosition && !atlasGpsPending;
  $("atlasGps").disabled = atlasGpsPending;
  for (const el of panel.querySelectorAll("#atlasImportPota, #atlasImportSota, #atlasManualForm button, .atlas-pin"))
    el.disabled = !writable;
  for (const el of panel.querySelectorAll(".atlas-copy")) el.disabled = !atlasCanCopy();
  if (!atlasLoaded && atlasOnline()) searchAtlas();
}

async function searchAtlas() {
  if (!atlasAvailable()) return;
  if (!atlasOnline()) {
    atlasStatus("atlasSearchStatus", "Reconnect to QSO Studio to search its local reference lists.");
    return;
  }
  atlasLoaded = true;
  const seq = ++atlasSearchSeq;
  const params = new URLSearchParams();
  const q = $("atlasQuery").value.trim(), program = $("atlasProgram").value, date = $("atlasDate").value;
  if (q) params.set("q", q);
  if (program) params.set("program", program);
  if (date) params.set("date", date);
  if ($("atlasSaved").checked) params.set("saved", "1");
  if (atlasPosition) {
    params.set("lat", atlasPosition.latitude);
    params.set("lon", atlasPosition.longitude);
  }
  atlasItems = [];
  $("atlasResults").replaceChildren();
  drawAtlasMap();
  atlasStatus("atlasSearchStatus", "Searching local reference lists…");
  try {
    const data = await getJSON("/api/catalog?" + params);
    if (seq !== atlasSearchSeq || !atlasAvailable()) return;
    if (!data.available) {
      $("atlasSources").replaceChildren();
      atlasStatus("atlasSearchStatus", data.message || "Reference lists are unavailable.");
      return;
    }
    atlasItems = data.items || [];
    const sources = (data.sources || []).map((s) => join(s.program?.toUpperCase(), atlasSource(s)));
    atlasStatus("atlasSources", sources.join("  /  "));
    atlasStatus("atlasSearchStatus", atlasItems.length
      ? join(plural(atlasItems.length, "reference"), atlasPosition ? "closest mapped references first" : "",
        data.asOfDate ? "validity checked for " + data.asOfDate + " UTC" : "", data.message)
      : data.message || "No matching references. Import a local list or add a reference manually.");
    renderAtlasResults();
    drawAtlasMap();
  } catch {
    if (seq !== atlasSearchSeq || !atlasAvailable()) return;
    atlasStatus("atlasSearchStatus", "Couldn't read the local reference lists. Try searching again.");
  }
}

function atlasCanCopy() {
  return atlasOnline() && !$("potaContent").hidden && !$("potaActivationForm").hidden;
}

function copyAtlasReference(item) {
  if (!atlasCanCopy()) return;
  if (item.program === "sota") {
    const summit = $("sotaSummit");
    if (!summit) return;
    summit.value = item.reference;
    summit.focus();
    return;
  }
  const park = $("potaPark"), location = $("potaLocation");
  const existing = park.value.trim().toUpperCase();
  if (existing.split(/[\s,]+/).includes(item.reference)) {
    park.focus();
    return;
  }
  const region = /^[A-Z]{2}-[A-Z0-9]{1,3}$/.test(item.region || "") ? item.region : "";
  if (existing) {
    if (typeof addPortableParkRow === "function") addPortableParkRow(item.reference, region);
    else atlasStatus("atlasSearchStatus", "Clear or add to the existing park field before copying another park.");
    return;
  }
  park.value = item.reference;
  if (region) location.value = region;
  park.focus();
}

function renderAtlasResults() {
  $("atlasResults").replaceChildren(...atlasItems.map((item, i) => {
    const details = join(item.region, item.distanceKm == null ? "" : formatAtlasDistance(item.distanceKm),
      item.validFrom || item.validTo ? `Valid ${item.validFrom || "…"} to ${item.validTo || "…"}` : "",
      item.active === false ? "Marked inactive" : item.valid === false ? "Outside validity dates" : "");
    const source = atlasSource(item);
    return h("div", { class: "pota-list-row", id: "atlasResult" + i, tabindex: "-1" },
      h("div", null, h("strong", { class: "mono", text: item.reference }), item.name ? " · " + item.name : "",
        h("div", { class: "hint", text: join(item.program?.toUpperCase(), details) }),
        source ? h("div", { class: "hint", text: source }) : null),
      h("div", { class: "pota-actions" },
        h("button", { class: "btn small atlas-pin", type: "button", "aria-pressed": String(!!item.saved),
          "aria-label": `${item.saved ? "Unsave" : "Save"} ${item.reference}`, onclick: () => changeAtlas("catalogPin",
            JSON.stringify({ program: item.program, reference: item.reference, saved: !item.saved }), "atlasSearchStatus") },
        item.saved ? "Saved" : "Save"),
        h("button", { class: "btn small atlas-copy", type: "button", "aria-label": "Copy " + item.reference + " to activation",
          onclick: () => copyAtlasReference(item) }, "Copy to activation")));
  }));
  renderAtlasAvailability();
}

function formatAtlasDistance(km) {
  return (km < 10 ? km.toFixed(1) : Math.round(km).toLocaleString()) + " km";
}

// North is up. Use great-circle distance and initial bearing so nearby markers across
// the antimeridian stay close and the radial scale works at high latitudes.
function atlasPolar(center, point) {
  const rad = Math.PI / 180, from = center.latitude * rad, to = point.latitude * rad;
  const lon = (point.longitude - center.longitude) * rad;
  const hav = Math.sin((to - from) / 2) ** 2 + Math.cos(from) * Math.cos(to) * Math.sin(lon / 2) ** 2;
  return {
    km: 12742 * Math.asin(Math.sqrt(Math.min(1, hav))),
    bearing: Math.atan2(Math.sin(lon) * Math.cos(to), Math.cos(from) * Math.sin(to) - Math.sin(from) * Math.cos(to) * Math.cos(lon)),
  };
}

function drawAtlasMap() {
  const map = $("atlasMap");
  const mapped = atlasItems.map((item, i) => ({ item, i })).filter(({ item }) => atlasPoint(item.latitude, item.longitude));
  const center = atlasPosition || mapped[0]?.item;
  map.hidden = !center;
  if (!center) {
    map.replaceChildren();
    atlasStatus("atlasMapCaption", "Enter a position or find references with coordinates to plot them.");
    return;
  }
  const points = mapped.map(({ item, i }) => ({ item, i, ...atlasPolar(center, item) }));
  const farthest = Math.max(1, ...points.map(({ km }) => km));
  const radius = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 21000].find((km) => km >= farthest);
  const label = (text, className) => h("span", { class: "atlas-map-label " + className, "aria-hidden": "true", text });
  map.replaceChildren(label("N", "north"), label("E", "east"), label("S", "south"), label("W", "west"),
    h("i", { class: "atlas-map-ring atlas-map-ring-outer", "aria-hidden": "true" }),
    h("i", { class: "atlas-map-ring atlas-map-ring-inner", "aria-hidden": "true" }),
    ...points.map(({ item, i, km, bearing }) => {
      const title = join(item.reference, item.name, formatAtlasDistance(km));
      const x = 50 + Math.sin(bearing) * km / radius * 43;
      const y = 50 - Math.cos(bearing) * km / radius * 43;
      return h("button", { class: "atlas-marker " + (item.program === "sota" ? "atlas-summit" : "atlas-park"),
        type: "button", "aria-label": title, title, style: `left:${x}%;top:${y}%`,
        onclick: () => $("atlasResult" + i)?.focus() });
    }));
  if (atlasPosition) map.append(h("span", { class: "atlas-marker atlas-origin", role: "img",
    "aria-label": "Portable position", title: "Portable position" }));
  atlasStatus("atlasMapCaption", join(atlasPosition ? "Centered on your portable position" : "Centered on " + center.reference,
    `outer ring ${formatAtlasDistance(radius)}`, "circle park / diamond summit", "local reference lists and Maidenhead"));
}

// Use half-open Maidenhead fields, including the longitude wrap and the northern endpoint.
function atlasGrid(latitude, longitude) {
  const x = longitude === 180 ? 0 : Math.min(longitude + 180, 360 - 1e-12);
  const y = Math.min(latitude + 90, 180 - 1e-12);
  const fieldX = Math.floor(x / 20), fieldY = Math.floor(y / 10);
  const squareX = Math.floor(x / 2) % 10, squareY = Math.floor(y) % 10;
  const subX = Math.min(23, Math.floor((x % 2) * 12));
  const subY = Math.min(23, Math.floor((y % 1) * 24));
  const alpha = (i) => String.fromCharCode(65 + i);
  return alpha(fieldX) + alpha(fieldY) + squareX + squareY + alpha(subX) + alpha(subY);
}

function useAtlasPosition(latitude, longitude, grid, note) {
  if (!atlasAvailable()) return;
  if (!atlasPoint(latitude, longitude)) {
    atlasStatus("atlasPositionStatus", "Enter a latitude from −90 to 90 and a longitude from −180 to 180.");
    return;
  }
  atlasGpsSeq++;
  atlasGpsPending = false;
  atlasPosition = { latitude, longitude, grid: grid || atlasGrid(latitude, longitude) };
  atlasStatus("atlasPositionStatus", join(atlasPosition.grid, note));
  renderAtlasAvailability();
  drawAtlasMap();
  searchAtlas();
}

function clearAtlasPosition() {
  atlasSearchSeq++;
  atlasGpsSeq++;
  atlasGpsPending = false;
  atlasPosition = null;
  atlasItems = [];
  $("atlasResults").replaceChildren();
  $("atlasCoordinateForm").reset();
  $("atlasLocatorForm").reset();
  atlasStatus("atlasPositionStatus", "");
  renderAtlasAvailability();
  drawAtlasMap();
  searchAtlas();
}

function getAtlasGps() {
  if (!atlasAvailable() || atlasGpsPending) return;
  if (!navigator.geolocation || !window.isSecureContext) {
    atlasStatus("atlasPositionStatus", "Device location is unavailable here. Enter coordinates or a Maidenhead locator.");
    return;
  }
  const seq = ++atlasGpsSeq;
  atlasGpsPending = true;
  renderAtlasAvailability();
  atlasStatus("atlasPositionStatus", "Requesting location permission…");
  const failed = (error) => {
    if (seq !== atlasGpsSeq || !atlasAvailable()) return;
    atlasGpsPending = false;
    renderAtlasAvailability();
    atlasStatus("atlasPositionStatus", (error?.code === 1 ? "Location access was denied." : "Device location is unavailable.")
      + " Enter coordinates or a Maidenhead locator.");
  };
  try {
    navigator.geolocation.getCurrentPosition(({ coords }) => {
      if (seq !== atlasGpsSeq || !atlasAvailable()) return;
      const { latitude, longitude, accuracy } = coords;
      if (!atlasPoint(latitude, longitude)) { failed(); return; }
      useAtlasPosition(latitude, longitude, "", `device location, accuracy about ${Math.round(accuracy)} m`);
    }, failed, { enableHighAccuracy: true, timeout: 10000, maximumAge: 0 });
  } catch { failed(); }
}

async function changeAtlas(action, value, status) {
  if (atlasBusy || !atlasOnline()) return false;
  const session = atlasSession;
  atlasBusy = true;
  renderAtlasAvailability();
  atlasStatus(status, action === "catalogImport" ? "Importing local reference list…" : "Saving…");
  let report = "";
  const ok = await act(action, value, null, (message) => { report = message; });
  if (session !== atlasSession || !atlasAvailable()) return false;
  atlasBusy = false;
  renderAtlasAvailability();
  atlasStatus(status, report || (ok ? "Saved." : "Couldn't save the reference list."));
  if (ok) await searchAtlas();
  return session === atlasSession && ok;
}

$("atlasPanel").addEventListener("toggle", renderAtlasAvailability);
$("atlasSearchForm").addEventListener("submit", (e) => { e.preventDefault(); searchAtlas(); });
$("atlasSaved").addEventListener("change", searchAtlas);
$("atlasCoordinateForm").addEventListener("submit", (e) => {
  e.preventDefault();
  useAtlasPosition($("atlasLatitude").valueAsNumber, $("atlasLongitude").valueAsNumber, "", "operator-entered coordinates");
});
$("atlasLocatorForm").addEventListener("submit", (e) => {
  e.preventDefault();
  const grid = $("atlasLocator").value.trim().toUpperCase();
  const center = wsprGridCentre(grid);
  if (!center) {
    atlasStatus("atlasPositionStatus", "Enter a four- or six-character Maidenhead locator, such as FN42 or FN42AB.");
    return;
  }
  useAtlasPosition(...center, grid, "locator center, approximate");
});
$("atlasGps").addEventListener("click", getAtlasGps);
$("atlasClearPosition").addEventListener("click", clearAtlasPosition);
$("atlasUseGrid").addEventListener("click", () => {
  const grid = $("potaGrid");
  if (!grid || !atlasCanCopy() || !atlasPosition) return;
  grid.value = atlasPosition.grid;
  grid.focus();
});
$("atlasImportPota").addEventListener("click", () => changeAtlas("catalogImport", "pota", "atlasToolsStatus"));
$("atlasImportSota").addEventListener("click", () => changeAtlas("catalogImport", "sota", "atlasToolsStatus"));
$("atlasManualForm").addEventListener("submit", async (e) => {
  e.preventDefault();
  if (!atlasAvailable()) return;
  const field = (id) => $(id).value.trim();
  const latitude = $("atlasManualLat").valueAsNumber, longitude = $("atlasManualLon").valueAsNumber;
  if ((Number.isNaN(latitude) !== Number.isNaN(longitude)) ||
      (!Number.isNaN(latitude) && !atlasPoint(latitude, longitude))) {
    atlasStatus("atlasToolsStatus", "Enter both reference coordinates or leave both empty.");
    return;
  }
  const item = { program: field("atlasManualProgram"), reference: field("atlasManualRef").toUpperCase(),
    name: field("atlasManualName") || undefined, region: field("atlasManualRegion").toUpperCase() || undefined,
    latitude: Number.isNaN(latitude) ? undefined : latitude, longitude: Number.isNaN(longitude) ? undefined : longitude,
    validFrom: field("atlasManualFrom") || undefined, validTo: field("atlasManualTo") || undefined };
  await changeAtlas("catalogSave", JSON.stringify(item), "atlasToolsStatus");
});

// ---------------------------------------------------------------- Activation planning

const activationOutlookPanel = $("activationOutlook");
const activationOutlookForm = $("activationOutlookForm");
const activationOutlookGrid = $("activationOutlookGrid");
const activationOutlookResult = $("activationOutlookResult");
const activationOutlookCopyGrid = $("activationOutlookCopyGrid");
let activationOutlookSequence = 0;
let activationOutlookPending = false;
let activationOutlookContext = "";

const activationOutlookAvailable = () => !!S?.local && loopbackPage && !S.privacy;
const activationOutlookKey = () => activationOutlookAvailable()
  ? JSON.stringify([S.station.call, S.station.grid, S.versions.settings, Math.floor(S.now / 86400)]) : "";

function resetActivationOutlookResult() {
  activationOutlookSequence++;
  activationOutlookPending = false;
  activationOutlookResult.replaceChildren();
}

function updateActivationOutlook() {
  const context = activationOutlookKey();
  if (context !== activationOutlookContext) {
    activationOutlookContext = context;
    resetActivationOutlookResult();
  }
  activationOutlookPanel.hidden = !context;
  if (!context) {
    activationOutlookPanel.open = false;
    activationOutlookForm.reset();
    return;
  }
  activationOutlookCopyGrid.hidden = !$("potaGrid")?.value.trim();
  $("activationOutlookRun").disabled = activationOutlookPending;
}

function activationOutlookSamples(title, evidence, data) {
  const windowTime = (hour) => String(hour).padStart(2, "0") + ":00";
  const suggestions = evidence.suggestions;
  const message = !evidence.sampled ? "No valid listening recorded for this grid in the period."
    : evidence.mostValidDays < data.minValidDays
      ? `Insufficient listening history. The best-covered band, mode and hour has ${plural(evidence.mostValidDays, "valid day")}.`
      : "No identified stations were heard in windows with enough listening.";
  return h("section", { class: "activation-outlook-samples" }, h("h2", { text: title }),
    suggestions.length ? h("ul", { class: "activation-outlook-list" }, suggestions.map((row) => h("li", null,
      h("strong", { text: `${row.band} ${row.mode} · ${windowTime(row.hour)}–${windowTime(row.hour + 1)} UTC` }),
      h("span", { class: "hint", text: `Heard on ${row.heardDays} of ${row.validDays} valid days · ${Math.round(row.monitoredSeconds / 60)} min listened` }))))
      : h("p", { class: "hint", text: message }));
}

function renderActivationOutlook(data) {
  const messages = {
    invalidGrid: "Enter a valid 4- or 6-character Maidenhead grid.",
    stationNotReady: "Set your station call sign and grid in Settings first.",
    loading: "Listening history is loading. Try again in a moment.",
    clearing: "Listening history is being cleared. Try again in a moment.",
    unavailable: "Listening history is unavailable.",
    stale: "Station or history settings changed. Compare again.",
  };
  if (data.status !== "ready") {
    activationOutlookResult.textContent = messages[data.status] || messages.unavailable;
    return;
  }
  const period = data.firstDay
    ? `UTC dates checked · ${data.firstDay} to ${data.lastDay}`
    : "The retention setting includes no completed UTC days.";
  activationOutlookResult.replaceChildren(
    h("p", { class: "hint", text: period }),
    h("p", { class: "hint", text: `A valid day has at least ${data.minMinutesPerHour} minutes of listening for that band, mode and hour. Suggestions require ${data.minValidDays} valid days and rank by the share with an identified station heard.` }),
    activationOutlookSamples(`Site grid · ${data.siteGrid}`, data.site, data),
    data.homeCoveredBySite ? h("p", { class: "hint", text: `The site search includes the home grid (${data.homeGrid}).` })
      : activationOutlookSamples(`Home grid reference · ${data.homeGrid}`, data.home, data),
    !data.homeCoveredBySite ? h("p", { class: "hint", text: "Conditions at the activation site can differ from those at home." }) : "",
    !data.recording ? h("p", { class: "hint", text: "Recording is off. Enable Record listening history in Settings › Operating to collect more samples." }) : "");
}

activationOutlookGrid.addEventListener("input", () => {
  resetActivationOutlookResult();
  updateActivationOutlook();
});
activationOutlookCopyGrid.addEventListener("click", () => {
  const grid = $("potaGrid")?.value.trim();
  if (!grid) return;
  activationOutlookGrid.value = grid;
  resetActivationOutlookResult();
  updateActivationOutlook();
  activationOutlookGrid.focus();
});
activationOutlookForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (!activationOutlookAvailable() || activationOutlookPending) return;
  if (document.body.classList.contains("stale")) {
    activationOutlookResult.textContent = "Wait for the station connection to return.";
    return;
  }
  const context = activationOutlookKey();
  const sequence = ++activationOutlookSequence;
  const grid = activationOutlookGrid.value.trim();
  activationOutlookPending = true;
  updateActivationOutlook();
  activationOutlookResult.textContent = "Comparing listening history…";
  try {
    const data = await getJSON("/api/activation-outlook?" + new URLSearchParams({ grid }));
    if (sequence === activationOutlookSequence && context === activationOutlookKey()) renderActivationOutlook(data);
  } catch {
    if (sequence === activationOutlookSequence && context === activationOutlookKey()) {
      activationOutlookResult.textContent = "Couldn't load listening history. Try again.";
    }
  } finally {
    if (sequence === activationOutlookSequence) {
      activationOutlookPending = false;
      updateActivationOutlook();
    }
  }
});

// ---------------------------------------------------------------- start

if ("IntersectionObserver" in window) {
  new IntersectionObserver(([entry]) => {
    const entered = entry.isIntersecting && WF.inView === false;
    WF.inView = entry.isIntersecting;
    if (entered && fieldBatterySaver()) loadWaterfall(true);
  }).observe($("wfCanvas"));
}
buildNav();
setPage(page);
renderWFTimes();
recolorWF();
refreshState().then(() => loadWaterfall());
let pollTick = 0;
setInterval(() => {
  if (document.hidden) return;
  // The server isn't answering: ask every 5 s, not every second.
  if (!$("offline").hidden && !inflight && ++pollTick % 5) return;
  checkStalled();
  refreshState();
  loadWaterfall();
}, 1000);
document.addEventListener("visibilitychange", () => {
  syncPeriodAnimation();
  if (document.hidden) return;
  delete seen.psk;
  // Back from the background (or the lock screen): what's shown is old until the Mac answers.
  markStale();
  if (Date.now() - reqStart > 4000) inflight = false;      // frozen while suspended: its answer is old anyway
  for (const k of ["settings", "stats", "awards", "log", "events", "prop", "paths", "scout", "wspr", "sstv"]) delete seen[k];
  refreshState();
  loadWaterfall(true);
});
// iOS can restore the page from its back/forward cache, timers and all, long after it was left.
window.addEventListener("pageshow", (e) => { if (e.persisted) { markStale(); refreshState(); } });
window.addEventListener("resize", () => {
  drawWF();
  for (const c of document.querySelectorAll(".page.on canvas.chart")) if (c._opts) drawChart(c);
});
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
  readTheme();
  if (dashMap) tiles(dashMap, mapStyle());
  if (fullMap) tiles(fullMap, "detailed");
  if (wsprMap && !S?.privacy) tiles(wsprMap, "detailed");
  if (pskMap) tiles(pskMap, "detailed");
  for (const c of document.querySelectorAll(".page.on canvas.chart")) if (c._opts) drawChart(c);
});

})();
