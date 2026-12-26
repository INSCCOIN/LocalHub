"use strict";
/* ---------- tiny templating: everything interpolated is escaped unless it came from html`` ---------- */
class Raw { constructor(s) { this.s = s; } toString() { return this.s; } }
const raw = s => new Raw(s ?? "");
const esc = s => String(s).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const out = v => v == null || v === false || v === true ? "" : v instanceof Raw ? v.s : Array.isArray(v) ? v.map(out).join("") : esc(v);
const html = (t, ...v) => new Raw(t.reduce((a, s, i) => a + out(v[i - 1]) + s));
const $ = (q, r = document) => r.querySelector(q), $$ = (q, r = document) => [...r.querySelectorAll(q)];
const icon = (n, c = "") => raw(`<svg class="i ${c}" viewBox="0 0 24 24" aria-hidden="true">${ICONS[n] || ""}</svg>`);
const store = { get(k, d) { try { return localStorage.getItem(k) ?? d; } catch { return d; } }, set(k, v) { try { localStorage.setItem(k, v); } catch { } } };

/* ---------- server ---------- */
async function api(method, url, body) {
  const o = { method };
  if (body instanceof Blob) o.body = body;
  else if (body !== undefined) o.body = JSON.stringify(body);
  let r, j;
  try { r = await fetch("/api/" + url, o); j = await r.json(); }
  catch { throw Object.assign(new Error("LocalHub isn't responding. Try restarting it."), { code: "down" }); }
  if (!r.ok) throw Object.assign(new Error(j.error), { code: j.code, status: r.status });
  return j;
}
const E = encodeURIComponent, get = u => api("GET", u), qs = o => "?" + Object.entries(o).filter(([, v]) => v != null && v !== "").map(([k, v]) => k + "=" + E(v)).join("&");
const R = (name, rest = "") => `repos/${E(name)}${rest}`;
const segs = p => p.split("/").map(E).join("/");
/* link to a page in a repository: L("app","blob","main","src/a.rs") */
const L = (repo, page, ref, path) => `#/r/${E(repo)}` + (page ? "/" + page : "") + (ref != null ? "/" + E(ref) : "") + (path ? "/" + segs(path) : "");

/* ---------- little helpers ---------- */
function ago(t) {
  const s = Date.now() / 1000 - t, u = [[31536000, "year"], [2592000, "month"], [604800, "week"], [86400, "day"], [3600, "hour"], [60, "minute"]];
  for (const [n, w] of u) if (s >= n) { const k = Math.floor(s / n); return k === 1 && w === "day" ? "yesterday" : `${k} ${w}${k > 1 ? "s" : ""} ago`; }
  return "just now";
}
const full = t => new Date(t * 1000).toLocaleString();
const day = t => new Date(t * 1000).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" });
const when = t => html`<span data-tip="${full(t)}">${ago(t)}</span>`;
const n_ = (n, w, p) => `${n.toLocaleString()} ${n === 1 ? w : p || w + "s"}`;
const size = b => b < 1024 ? b + " B" : b < 1048576 ? (b / 1024).toFixed(1) + " KB" : (b / 1048576).toFixed(1) + " MB";
const PAL = ["#9FDCBE", "#A9CDEE", "#CBBEF2", "#ECD596", "#F2B3B5", "#97D3E0", "#C3DDA0", "#E3B7DA"];
function av(name, cls = "") {
  const h = [...(name || "?")].reduce((a, c) => (a * 31 + c.codePointAt(0)) >>> 0, 7), p = (name || "?").trim().split(/\s+/);
  return html`<span class="av ${cls}" style="background:${PAL[h % 8]}" aria-hidden="true">${((p[0]?.[0] || "?") + (p.length > 1 ? p.at(-1)[0] : "")).toUpperCase()}</span>`;
}
/* labels from GitHub can be dark, so the text color follows the background */
const label = l => html`<span class="label" style="background:${/^#[0-9a-f]{6}$/i.test(l.color) ? l.color : "#EEE"}${/^#[0-9a-f]{6}$/i.test(l.color) && [1, 3, 5].reduce((a, i, k) => a + parseInt(l.color.slice(i, i + 2), 16) * [.299, .587, .114][k], 0) < 128 ? ";color:#fff" : ""}">${l.name}</span>`;
const stat = d => html`<span class="stat"><b>+${d.adds}</b> <s>−${d.dels}</s></span>`;
const empty = (ic, title, text, extra) => html`<div class="empty">${icon(ic)}<h3>${title}</h3><div>${text}</div>${extra ? html`<div class="row">${extra}</div>` : ""}</div>`;
const note = (ic, cls, c) => html`<div class="note ${cls}">${icon(ic)}<div class="grow">${c}</div></div>`;
const menu = (summary, items, cls = "", btn = "btn") => html`<details class="menu ${cls}"><summary class="${btn}">${summary}</summary><div class="pop" popover="manual">${items}</div></details>`;
/* Menus open in the browser's top layer, so no box, header or list around them can cut them off. */
function placeMenu(m) {
  const pop = m.querySelector(":scope>.pop"), b = m.firstElementChild.getBoundingClientRect(), gap = 6, edge = 8;
  pop.style.maxHeight = "";
  const w = pop.offsetWidth, h = pop.offsetHeight, below = innerHeight - b.bottom - gap - edge, above = b.top - gap - edge;
  const up = h > below && above > below, tall = Math.min(h, Math.max(up ? above : below, 80));
  pop.style.maxHeight = tall + "px";
  pop.style.left = Math.max(edge, Math.min(m.classList.contains("r") ? b.right - w : b.left, innerWidth - w - edge)) + "px";
  pop.style.top = (up ? b.top - gap - tall : b.bottom + gap) + "px";
}
const placeMenus = () => $$(".pop:popover-open").forEach(p => placeMenu(p.parentElement));
addEventListener("toggle", e => {
  const m = e.target, pop = m.matches?.("details.menu") && m.querySelector(":scope>.pop");
  if (!pop) return;
  if (!m.open) { if (pop.matches(":popover-open")) pop.hidePopover(); return; }
  if (!pop.matches(":popover-open")) pop.showPopover();
  placeMenu(m);
}, true);
addEventListener("scroll", e => { if (!e.target.closest?.(".pop")) placeMenus(); }, true);
addEventListener("resize", placeMenus);
const mi = (ic, text, act, data = "") => html`<button class="mi" type="button" data-act="${act}" ${data}>${icon(ic)}${text}</button>`;
const copyBtn = t => html`<button class="x" type="button" data-act="copy" data-text="${t}" data-tip="Copy" aria-label="Copy">${icon("copy")}</button>`;
/* turn #12 and commit ids in plain text into links */
const refy = (t, repo) => raw(esc(t).replace(/(^|[\s(])#(\d+)\b/g, (_, a, n) => `${a}<a href="${L(repo, "issues")}/${n}">#${n}</a>`));

function toast(msg, bad) {
  const d = document.createElement("div");
  d.className = "toast" + (bad ? " bad" : ""); d.textContent = msg; $("#toasts").append(d);
  setTimeout(() => d.remove(), bad ? 8000 : 3500);
}
/* dialog(): resolves to the form's values, or null when cancelled */
function dialog(title, body, { ok = "OK", bad = false, cancel = "Cancel", after } = {}) {
  return new Promise(res => {
    const d = document.createElement("dialog");
    d.innerHTML = html`<form method="dialog" class="stack"><h2>${title}</h2><div class="stack">${body}</div><div class="row end">
      ${cancel && html`<button class="btn" type="button" data-x>${cancel}</button>`}<button class="btn ${bad ? "bad" : "pri"}">${ok}</button></div></form>`;
    document.body.append(d);
    let v = null;
    $("form", d).addEventListener("submit", () => { v = vals($("form", d)); });
    $("[data-x]", d)?.addEventListener("click", () => d.close());
    d.addEventListener("close", () => { d.remove(); res(v); });
    d.showModal(); after?.(d);
    $("input[type=text],textarea", d)?.focus();
  });
}
const sure = (title, text, ok = "Delete") => dialog(title, html`<p>${text}</p>`, { ok, bad: true });
function vals(f) {
  const o = {};
  for (const e of f.elements) if (e.name) {
    if (e.type === "checkbox") { if (e.dataset.list != null) { (o[e.name] ??= []); if (e.checked) o[e.name].push(+e.value); } else o[e.name] = e.checked; }
    else if (e.type === "radio") { if (e.checked) o[e.name] = e.value; }
    else o[e.name] = e.value;
  }
  return o;
}

/* ---------- actions: data-act / data-submit / data-change / data-input ---------- */
const acts = {}, on = (n, f) => { acts[n] = f; };
async function fire(kind, ev) {
  const el = ev.target.closest?.(`[data-${kind}]`);
  if (!el || el.disabled) return;
  const f = acts[el.dataset[kind]];
  if (!f) return;
  if (kind === "submit" || (kind === "act" && el.tagName !== "INPUT")) ev.preventDefault();
  const b = kind === "submit" ? ev.submitter || $("button:not([type=button])", el) : kind === "act" && el.tagName === "BUTTON" ? el : null;
  if (b) b.disabled = true;
  try { await f(kind === "submit" ? vals(el) : el, el, ev); }
  catch (e) { toast(e.message, true); if (!e.code) console.error(e); }
  finally { if (b) b.disabled = false; }
}
document.addEventListener("click", e => {
  fire("act", e);
  for (const m of $$("details.menu[open]")) if (!m.contains(e.target) || e.target.closest(".pop a,.pop .mi")) m.open = false;
  const a = e.target.closest("a[href]");
  if (a && /^(https?:|mailto:)/i.test(a.getAttribute("href"))) { e.preventDefault(); BOOT.native ? api("POST", "external", { url: a.href }).catch(x => toast(x.message, true)) : window.open(a.href, "_blank", "noopener"); }
});
document.addEventListener("submit", e => { if (e.target.method !== "dialog") { e.preventDefault(); fire("submit", e); } });
document.addEventListener("change", e => fire("change", e));
document.addEventListener("input", e => fire("input", e));
document.addEventListener("mouseover", e => {
  const el = e.target.closest?.("[data-tip]"), t = $("#tip");
  if (!el) { t.hidden = true; return; }
  t.textContent = el.dataset.tip; t.hidden = false;
  const r = el.getBoundingClientRect(), w = t.offsetWidth;
  t.style.left = Math.max(6, Math.min(innerWidth - w - 6, r.left + r.width / 2 - w / 2)) + "px";
  t.style.top = (r.top > 40 ? r.top - t.offsetHeight - 6 : r.bottom + 6) + "px";
});
document.addEventListener("scroll", () => { $("#tip").hidden = true; }, true);
document.addEventListener("keydown", e => {
  if (e.key === "Escape") $$("details.menu[open]").forEach(m => m.open = false);
  const ta = e.target;
  if (ta.tagName === "TEXTAREA") {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && ta.form) { e.preventDefault(); ta.form.requestSubmit($("button.pri", ta.form)); }
    if (e.key === "Tab" && ta.classList.contains("ed") && !e.shiftKey) { e.preventDefault(); ta.setRangeText(ta.dataset.tab === "t" ? "\t" : "    ", ta.selectionStart, ta.selectionEnd, "end"); ta.dispatchEvent(new Event("input", { bubbles: true })); }
    return;
  }
  if (/^(INPUT|SELECT)$/.test(ta.tagName) || e.ctrlKey || e.metaKey || e.altKey || $("dialog[open]")) return;
  if (e.key === "/") { e.preventDefault(); $("#q").focus(); }
  if (e.key === "t" && CUR.repo && !CUR.repo.missing) go(L(CUR.repo.name, "find", CUR.ref || CUR.repo.default_branch));
});
on("copy", async el => { await navigator.clipboard.writeText(el.dataset.text); toast("Copied"); });
on("theme", async () => { const d = document.documentElement.dataset.theme === "dark" ? "light" : "dark"; await api("PUT", "settings", { theme: d }); BOOT.theme = d; paint(); });
/* every download: a Save dialog in the app window, a plain download in a browser */
on("download", async el => {
  if (BOOT.native) { const r = await api("POST", "save", { url: el.dataset.url }); if (r.path) toast("Saved to " + r.path); }
  else { const a = document.createElement("a"); a.href = el.dataset.url; a.download = ""; a.click(); }
});
const pick = async () => (await api("POST", "pick-folder")).path;
on("pick", async el => { const p = await pick(); if (p) { const i = $("#" + el.dataset.for); i.value = p; } });

/* ---------- markdown ---------- */
const EXT = { js: "javascript", mjs: "javascript", cjs: "javascript", jsx: "javascript", ts: "typescript", tsx: "typescript", py: "python", rs: "rust", rb: "ruby", go: "go", java: "java", kt: "kotlin", kts: "kotlin", swift: "swift", c: "c", h: "c", cpp: "cpp", cc: "cpp", cxx: "cpp", hpp: "cpp", ino: "cpp", cs: "csharp", php: "php", sh: "bash", bash: "bash", zsh: "bash", ps1: "powershell", psm1: "powershell", bat: "dos", cmd: "dos", html: "xml", htm: "xml", xml: "xml", svg: "xml", vue: "xml", svelte: "xml", csproj: "xml", xaml: "xml", css: "css", scss: "scss", sass: "scss", less: "less", json: "json", yml: "yaml", yaml: "yaml", toml: "ini", ini: "ini", cfg: "ini", md: "markdown", sql: "sql", lua: "lua", pl: "perl", r: "r", hs: "haskell", scala: "scala", dart: "dart", ex: "elixir", exs: "elixir", glsl: "glsl", frag: "glsl", vert: "glsl", nix: "nix", proto: "protobuf", asm: "x86asm", fs: "fsharp", vb: "vbnet", diff: "diff", patch: "diff", graphql: "graphql", cmake: "cmake" };
const NAMES = { dockerfile: "dockerfile", makefile: "makefile", "cmakelists.txt": "cmake", "nginx.conf": "nginx" };
function langOf(path) { const n = path.split("/").pop().toLowerCase(), l = NAMES[n] || EXT[n.split(".").pop()]; return l && hljs.getLanguage(l) ? l : null; }
const hl = (s, l) => { if (!l || s.length > 400000) return esc(s); try { return hljs.highlight(s, { language: l, ignoreIllegals: true }).value; } catch { return esc(s); } };
/* highlighted source as one string per line, re-opening spans that cross line ends */
function hlLines(s, l) {
  let open = [];
  return hl(s, l).split("\n").map(x => {
    const pre = open.join("");
    for (const m of x.matchAll(/<span[^>]*>|<\/span>/g)) m[0][1] === "/" ? open.pop() : open.push(m[0]);
    return pre + x + "</span>".repeat(open.length);
  });
}
const md = (h, dir = "", cls = "") => html`<div class="md ${cls}" data-dir="${dir}">${raw(h)}</div>`;
function join(dir, p) { const o = p.startsWith("/") ? [] : dir.split("/").filter(Boolean); for (const s of p.split("/")) s === ".." ? o.pop() : s && s !== "." && o.push(s); return o.join("/"); }
const dec = s => { try { return decodeURIComponent(s); } catch { return s; } };
function dress(root) {
  for (const m of $$(".md:not([data-ok])", root)) {
    m.dataset.ok = 1;
    const repo = CUR.repo?.name, ref = CUR.ref || CUR.repo?.default_branch, dir = m.dataset.dir;
    for (const c of $$("pre code", m)) { const l = (c.className.match(/language-(\S+)/) || [])[1]; if (l) c.innerHTML = hl(c.textContent, hljs.getLanguage(l) ? l : null); }
    for (const im of $$("img", m)) {
      const s = im.getAttribute("src") || "";
      im.addEventListener("error", () => { const c = document.createElement("span"); c.className = "chip"; c.textContent = (im.alt || "picture") + (/^https?:/i.test(s) ? " (online picture)" : ""); im.replaceWith(c); });
      if (/^https?:/i.test(s)) im.src = "data:,"; /* stay offline */
      else if (repo && s && !/^(data:|\/api\/)/.test(s)) im.src = `/api/${R(repo, "/raw")}${qs({ ref, path: join(dir, dec(s.split(/[?#]/)[0])) })}`;
    }
    for (const a of $$("a[href]", m)) {
      const h = a.getAttribute("href");
      if (/^[a-z][a-z0-9+.-]*:/i.test(h) || h.startsWith("//")) { a.dataset.tip = h; continue; }
      if (h.startsWith("#")) {
        if (h.startsWith("#/")) continue;
        a.addEventListener("click", e => { e.preventDefault(); const id = dec(h.slice(1)); (document.getElementById(id) || document.getElementById("md-" + id))?.scrollIntoView({ behavior: "smooth" }); });
      } else if (CUR.wiki) a.setAttribute("href", L(repo, "wiki", dec(h)));
      else if (repo) a.setAttribute("href", L(repo, "blob", ref, join(dir, dec(h.split(/[?#]/)[0]))));
    }
    if (repo) {
      const w = document.createTreeWalker(m, NodeFilter.SHOW_TEXT), list = [];
      while (w.nextNode()) if (/#\d|\b[0-9a-f]{7,40}\b/.test(w.currentNode.data) && !w.currentNode.parentElement.closest("a,code,pre")) list.push(w.currentNode);
      for (const t of list) {
        const s = document.createElement("span");
        s.innerHTML = refy(t.data, repo).s.replace(/(^|[\s(])((?=[0-9a-f]*\d)(?=\d*[a-f])[0-9a-f]{7,40})\b/g, (_, a, h) => `${a}<a class="mono" href="${L(repo, "commit", h)}">${h.slice(0, 7)}</a>`);
        t.replaceWith(...s.childNodes);
      }
    }
  }
}
/* a comment box with formatting buttons, preview, and picture pasting */
const editor = (name, value = "", ph = "Markdown supported", rows = 6) => html`<div class="box mdbox"><div class="mdt">
  <button type="button" class="btn sm on" data-act="md-write">Write</button><button type="button" class="btn sm" data-act="md-view">Preview</button><span class="grow"></span>
  ${[["heading", "### ", "", "Heading"], ["bold", "**", "**", "Bold"], ["italic", "_", "_", "Italic"], ["code", "`", "`", "Code"], ["link", "[", "](url)", "Link"], ["quote", "> ", "", "Quote"], ["list", "- ", "", "List"], ["list-checks", "- [ ] ", "", "Checklist"]].map(([i, a, b, t]) => html`<button type="button" class="x" data-act="md-fmt" data-a="${a}" data-b="${b}" data-tip="${t}" aria-label="${t}">${icon(i)}</button>`)}
  </div><textarea name="${name}" rows="${rows}" placeholder="${ph}" aria-label="${ph}">${value}</textarea><div class="md pad gone"></div></div>`;
on("md-fmt", el => {
  const t = $("textarea", el.closest(".mdbox")), { a, b } = el.dataset, s = t.selectionStart, e = t.selectionEnd, x = t.value.slice(s, e);
  t.focus(); t.setRangeText(b ? a + x + b : x.split("\n").map(l => a + l).join("\n"), s, e, "end"); if (b && !x) t.selectionStart = t.selectionEnd = s + a.length;
});
on("md-write", el => tabMd(el, false));
on("md-view", async el => { const b = el.closest(".mdbox"), v = $(".md", b); v.innerHTML = (await api("POST", "markdown", { text: $("textarea", b).value })).html || "<p class='mute'>Nothing to preview</p>"; delete v.dataset.ok; v.dataset.dir = ""; dress(b); tabMd(el, true); });
function tabMd(el, view) { const b = el.closest(".mdbox"); $("textarea", b).classList.toggle("gone", view); $(".md", b).classList.toggle("gone", !view); $$("[data-act^=md-w],[data-act=md-view]", b).forEach(x => x.classList.toggle("on", x === el)); }
document.addEventListener("paste", async e => {
  const t = e.target, f = [...(e.clipboardData?.files || [])].find(f => f.type.startsWith("image/"));
  if (!f || t.tagName !== "TEXTAREA" || !t.closest(".mdbox")) return;
  e.preventDefault();
  try { const r = await api("POST", "attachments" + qs({ name: f.name || "image.png" }), f); t.setRangeText(`![${f.name || "picture"}](${r.url})`, t.selectionStart, t.selectionEnd, "end"); } catch (x) { toast(x.message, true); }
});

/* ---------- router ---------- */
let BOOT = {}, CUR = { repo: null, ref: null }, TICK = 0;
const routes = [], page = (re, f) => routes.push([re, f]);
const go = h => { if (location.hash === h) render(); else location.hash = h; };
const refresh = () => render(true);
const loc = () => { const [p, q] = location.hash.slice(1).split("?"); return { path: p || "/", q: new URLSearchParams(q || "") }; };
let LEAVE = null, BACK = null, skip = false;
async function render(keep) {
  const tick = ++TICK, { path, q } = loc(), y = scrollY;
  LEAVE = null; BACK = location.hash;
  const m = routes.map(([re, f]) => [path.match(re), f]).find(x => x[0]);
  const main = $("#main");
  let v;
  CUR.wiki = false;
  if (!path.startsWith("/r/")) CUR = { repo: null, ref: null };
  try { v = m ? await m[1](...m[0].slice(1).map(x => x == null ? x : dec(x)), q) : empty("search", "Nothing here", "That page doesn't exist."); }
  catch (e) {
    if (!e.code) console.error(e);
    v = empty(e.status === 404 ? "search" : "triangle-alert", e.status === 404 ? "Not found" : "Something went wrong", e.message, html`<a class="btn" href="#/">Go home</a>`);
    if (CUR.repo && path.startsWith("/r/")) v = shell(CUR.repo, "", v);
  }
  if (tick !== TICK) return;
  if (!(v instanceof Raw)) { if (v?.go) return location.replace(v.go); }
  main.className = v.wide ? "wide" : "";
  main.innerHTML = v; document.title = (v.title ? v.title + " · " : "") + "LocalHub";
  dress(main); v.after?.(main);
  if (keep === true) scrollTo(0, y); else { scrollTo(0, 0); }
}
addEventListener("hashchange", async () => {
  if (skip) { skip = false; return; }
  if (LEAVE?.()) {
    const to = location.hash; skip = true; history.replaceState(null, "", BACK); skip = false;
    if (!await sure("Leave without saving?", "The changes you typed on this page will be lost.", "Leave")) return;
    LEAVE = null; history.replaceState(null, "", to);
  }
  render();
});
/* attach extras to a page: view(html`...`, {title, wide, after}) */
const view = (h, o = {}) => Object.assign(h, o);

function paint() {
  const dark = BOOT.theme === "system" ? matchMedia("(prefers-color-scheme:dark)").matches : BOOT.theme !== "light";
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  $("#top").innerHTML = html`<div class="in"><a class="logo" href="#/"><img src="/icon.svg" alt="">LocalHub</a>
    <form data-submit="search">${icon("search")}<input id="q" name="q" type="search" placeholder="Search everything" aria-label="Search everything" autocomplete="off"><kbd>/</kbd></form>
    <nav class="right"><a href="#/repos">${icon("book-marked")}<span>Repositories</span></a><a href="#/issues">${icon("circle-dot")}<span>Issues</span></a><a href="#/pulls">${icon("git-pull-request")}<span>Pull requests</span></a></nav>
    <span id="jobs"></span><span id="upd"></span>${menu(icon("plus"), html`<a href="#/new">${icon("plus")}New repository</a><a href="#/clone">${icon("cloud-download")}Clone</a><a href="#/github">${icon("download")}Import from GitHub</a><a href="#/import">${icon("folder-git-2")}Add existing folders</a>`, "r", "ib")}
    <button class="ib" data-act="theme" data-tip="${dark ? "Light" : "Dark"} theme" aria-label="Switch theme">${icon(dark ? "sun" : "moon")}</button>
    <a class="ib" style="padding:3px" href="#/settings" data-tip="Settings" aria-label="Settings">${av(BOOT.name || "You", "m")}</a></div>`;
  if (UPD.phase) pollUpdate();
  pollJobs();
}
/* shows a button once an update has been downloaded */
let UPD = {};
async function pollUpdate() {
  try { UPD = await get("update"); } catch { return UPD; }
  const u = $("#upd"); if (u) u.innerHTML = UPD.phase === "ready" ? html`<button class="btn pri sm" data-act="update-install">${icon("download")}Restart to update</button>` : "";
  return UPD;
}
on("update-install", async () => {
  if (LEAVE?.() && !await sure("Restart now?", "You have unsaved text on this page.", "Restart")) return;
  await api("POST", "update/install"); $("#main").innerHTML = empty("download", "Restarting", "LocalHub is starting the new version.");
});
on("search", v => { if (v.q.trim()) go("#/search?q=" + E(v.q.trim()) + (CUR.repo ? "&repo=" + E(CUR.repo.name) + "&type=code" : "")); });
addEventListener("DOMContentLoaded", async () => {
  try { BOOT = await get("boot"); } catch (e) { $("#main").innerHTML = empty("triangle-alert", "LocalHub couldn't start", e.message); return; }
  paint(); await render();
  if (!BOOT.welcomed) welcome();
  pollUpdate(); setInterval(() => { pollUpdate(); pollJobs(); }, 60000);
});
