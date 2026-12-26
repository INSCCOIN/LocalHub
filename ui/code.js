"use strict";
/* ---------- repository frame ---------- */
function shell(r, tab, body, o = {}) {
  const T = (k, ic, n, c) => html`<a class="${k === tab ? "on" : ""}" href="${L(r.name, k)}">${icon(ic)}${n}${!!c && html`<span class="count">${c}</span>`}</a>`;
  return view(html`<div class="rh"><div class="in"><div class="row"><h1 class="row">${icon(r.fork_of ? "git-fork" : "book-marked", "mute")}<a href="${L(r.name)}"><b>${r.name}</b></a></h1>${badges(r)}<span class="right"></span>${syncBtns(r)}
    <button class="btn sm ${r.pinned ? "on" : ""}" data-act="flip" data-k="pinned" data-repo="${r.name}" data-v="${r.pinned ? "" : 1}">${icon("pin")}${r.pinned ? "Pinned" : "Pin"}</button>
    ${!r.missing && html`<button class="btn sm" data-act="fork">${icon("git-fork")}Fork${!!r.forks && html`<span class="count">${r.forks}</span>`}</button>`}
    <button class="btn sm ${r.starred ? "on" : ""}" data-act="flip" data-k="starred" data-repo="${r.name}" data-v="${r.starred ? "" : 1}">${icon("star")}${r.starred ? "Starred" : "Star"}</button></div>
    ${r.fork_of && html`<div class="small mute">forked from <a href="${L(r.fork_of)}">${r.fork_of}</a></div>`}
    <nav class="tabs">${T("", "code", "Code")}${T("issues", "circle-dot", "Issues", r.issues)}${T("pulls", "git-pull-request", "Pull requests", r.pulls)}${!r.bare && T("changes", "file-diff", "Changes")}${T("actions", "circle-play", "Actions")}${T("board", "square-kanban", "Board")}${T("wiki", "book-open", "Wiki")}${T("releases", "tag", "Releases", r.releases)}${T("insights", "chart-column", "Insights")}${T("settings", "settings", "Settings")}</nav></div></div>
    ${!!r.archived && tab !== "settings" && html`<div style="margin-bottom:16px">${note("archive", "", "This repository is archived. It's read-only until you unarchive it in Settings.")}</div>`}${body}`, { title: r.name, ...o });
}
/* repository page: loads the repository, then the body */
const rpage = (re, tab, f) => page(new RegExp("^/r/([^/]+)" + re + "$"), async (name, ...a) => {
  const r = await get(R(name)); CUR = { repo: r, ref: null };
  if (r.missing && tab !== "settings") return shell(r, tab, html`<div class="card">${empty("folder", "Folder not found", html`LocalHub looked in <span class="mono">${r.path}</span> but there's no git repository there.`, html`<a class="btn pri" href="${L(name, "settings")}">Update location</a>`)}</div>`);
  const v = await f(r, ...a);
  if (!(v instanceof Raw)) return v;
  return shell(r, tab, v, { title: v.title ? `${v.title} · ${r.name}` : r.name, wide: v.wide, after: v.after });
});
on("fork", async () => {
  const r = CUR.repo, v = await dialog(`Fork ${r.name}`, html`<p class="mute">Makes a separate copy with all branches and tags, kept separately.</p><label class="f">Name<input type="text" name="name" value="${r.name}-fork" required></label>`, { ok: "Create fork" });
  if (v) go(L((await api("POST", R(r.name, "/fork"), v)).name));
});
const canEdit = r => !r.archived;
const refMenu = (r, ref, link) => menu(html`${icon(r.tags.includes(ref) ? "tag" : "git-branch")}<span class="cut" style="max-width:220px">${/^[0-9a-f]{40}$/.test(ref) ? ref.slice(0, 7) : ref}</span>${icon("chevron-down")}`, html`<input type="search" placeholder="Find a branch or tag…" aria-label="Find a branch or tag" data-input="filter-pop" style="margin-bottom:6px"><h4>Branches</h4>${r.branches.map(b => html`<a href="${link(b)}">${icon(b === ref ? "check" : "git-branch", b === ref ? "" : "mute")}<span class="cut">${b}</span>${b === r.default_branch && html`<span class="chip right">default</span>`}</a>`)}${!!r.tags.length && html`<h4>Tags</h4>${r.tags.map(b => html`<a href="${link(b)}">${icon(b === ref ? "check" : "tag", "mute")}<span class="cut">${b}</span></a>`)}`}<hr><a href="${L(r.name, "branches")}">View all branches</a>`);
on("filter-pop", el => { const v = el.value.toLowerCase(); $$("a", el.closest(".pop")).forEach(a => a.classList.toggle("gone", !a.textContent.toLowerCase().includes(v))); });
const crumbs = (r, ref, path) => { const p = path ? path.split("/") : []; return html`<span class="crumbs"><a href="${L(r.name, "tree", ref)}">${r.name}</a>${p.map((s, i) => html` / ${i === p.length - 1 ? html`<b>${s}</b>` : html`<a href="${L(r.name, "tree", ref, p.slice(0, i + 1).join("/"))}">${s}</a>`}`)}</span>`; };
const commitBar = (r, c, extra) => c && html`<div class="bar">${av(c.author.name)}<b>${c.author.name}</b><a class="cut grow" style="color:var(--ink)" href="${L(r.name, "commit", c.oid)}">${c.summary}</a>${check(r, c.oid)}<a class="mono mute" href="${L(r.name, "commit", c.oid)}">${c.short}</a><span class="mute small">${when(c.time)}</span>${extra}</div>`;
const openers = r => html`<h4>On this computer</h4>${mi("folder-open", "Show in " + (BOOT.windows ? "Explorer" : "file manager"), "open", raw('data-what="folder"'))}${BOOT.windows && html`${mi("terminal", "Open a terminal here", "open", raw('data-what="terminal"'))}${mi("code", "Open in VS Code", "open", raw('data-what="editor"'))}`}`;
on("open", el => api("POST", R(CUR.repo.name, "/open"), { what: el.dataset.what }));
const cloneBox = r => html`<div style="padding:6px 10px"><b>Clone</b><div class="row nw" style="margin:6px 0"><input type="text" class="mono" readonly value="${'git clone "' + r.path + '"'}" aria-label="Clone command">${copyBtn('git clone "' + r.path + '"')}</div><span class="hint">Works with any git program on this computer.</span></div>`;

/* ---------- code ---------- */
async function treePage(r, ref, path = "") {
  if (r.empty) return html`<div class="cols"><div class="stack"><div class="card pad stack"><h2>This repository is empty</h2><div class="row">${canEdit(r) && html`<a class="btn pri" href="${L(r.name, "new", r.default_branch)}">${icon("file-plus")}Create a file</a><a class="btn" href="${L(r.name, "upload", r.default_branch)}">${icon("upload")}Upload files</a>`}${!r.bare && html`<a class="btn" href="${L(r.name, "changes")}">${icon("file-diff")}Commit files from the folder</a>`}</div></div>
    <div class="card pad"><h3>Push from the command line</h3><pre class="mono" style="background:var(--soft);padding:14px;border-radius:12px;overflow:auto">git remote add local "${r.path}"
git push local HEAD:${r.default_branch}</pre></div></div><aside class="card"><div class="pop" style="padding:8px">${openers(r)}</div></aside></div>`;
  ref ||= r.default_branch; CUR.ref = ref;
  const at = { ref, path }, [t, count] = await Promise.all([get(R(r.name, "/tree") + qs(at)), get(R(r.name, "/count") + qs({ ref }))]);
  const root = !path, isBranch = r.branches.includes(ref), up = path.split("/").slice(0, -1).join("/");
  const main = html`<div class="stack"><div class="row">${refMenu(r, ref, b => L(r.name, "tree", b, path))}${root ? html`<a class="btn sm" href="${L(r.name, "branches")}">${icon("git-branch")}${n_(r.branches.length, "branch", "branches")}</a><a class="btn sm" href="${L(r.name, "tags")}">${icon("tag")}${n_(r.tags.length, "tag")}</a>` : crumbs(r, ref, path)}
      <span class="right"></span><a class="btn" href="${L(r.name, "find", ref)}" data-tip="Press t">${icon("search")}Find file</a>${isBranch && canEdit(r) && menu(html`${icon("plus")}Add`, html`<a href="${L(r.name, "new", ref, path)}">${icon("file-plus")}New file</a><a href="${L(r.name, "upload", ref, path)}">${icon("upload")}Upload files</a>${!!path && mi("trash-2", "Delete this folder", "del-path", html`data-path="${path}"`)}`, "r")}
      ${menu(html`${icon("code")}Code${icon("chevron-down")}`, html`${cloneBox(r)}<hr>${openers(r)}<hr>${mi("download", "Download ZIP", "download", html`data-url="/api/${R(r.name, "/archive")}${qs({ ref })}"`)}`, "r", "btn pri")}</div>
    <div class="box">${commitBar(r, t.commit, html`<a class="btn sm" href="${L(r.name, "commits", ref, path)}">${icon("history")}${root ? n_(count, "commit") : "History"}</a>`)}<table class="files" aria-label="Files"><tbody>${!root && html`<tr><td colspan="3"><a href="${L(r.name, "tree", ref, up)}" aria-label="Up one folder">${icon("folder")}..</a></td></tr>`}
      ${t.entries.map(e => html`<tr class="${e.type}" data-n="${e.name}"><td>${icon({ dir: "folder", submodule: "package", link: "file-symlink" }[e.type] || "file")}${e.type === "submodule" ? e.name : html`<a href="${L(r.name, e.type === "dir" ? "tree" : "blob", ref, e.path)}">${e.name}</a>`}</td><td class="mute"></td><td class="mute small"></td></tr>`)}</tbody></table></div>
    ${t.readme && html`<div class="box"><div class="bar">${icon("book-open")}<b>${t.readme.path.split("/").pop()}</b>${isBranch && canEdit(r) && html`<a class="x right" href="${L(r.name, "edit", ref, t.readme.path)}" data-tip="Edit" aria-label="Edit README">${icon("pencil")}</a>`}</div>${t.readme.html != null ? md(t.readme.html, path, "pad") : html`<pre class="pad mono" style="white-space:pre-wrap;margin:0">${t.readme.text}</pre>`}</div>`}
    ${root && !t.readme && isBranch && canEdit(r) && html`<div><a href="${L(r.name, "new", ref)}?name=README.md">Add a README</a></div>`}</div>`;
  const after = async m => {
    const [last, langs] = await Promise.all([get(R(r.name, "/last") + qs(at)), root ? get(R(r.name, "/languages") + qs({ ref })) : []]).catch(() => [{}, []]);
    for (const tr of $$(".files tr[data-n]", m)) { const c = last[tr.dataset.n]; if (c) { tr.children[1].innerHTML = html`<a class="mute" href="${L(r.name, "commit", c.oid)}">${c.summary}</a>`; tr.children[2].innerHTML = when(c.time); } }
    const lb = $("#langs", m); if (lb && langs.length) lb.innerHTML = langBar(langs);
  };
  if (!root) return view(main, { after });
  return view(html`<div class="cols">${main}<aside class="side"><section><h3>About</h3><p>${r.description || html`<span class="mute">No description.</span>`}</p><div class="row">${topics(r)}</div>
      <div class="stack small" style="margin-top:12px">${t.readme && html`<div>${icon("book-open", "mute")} <a href="${L(r.name, "blob", ref, t.readme.path)}">Readme</a></div>`}${t.license && html`<div>${icon("scale", "mute")} <a href="${L(r.name, "blob", ref, t.license)}">License</a></div>`}<div>${icon("folder", "mute")} <span class="mono" style="overflow-wrap:anywhere">${r.path}</span></div></div></section>
    <section><h3>Releases</h3>${r.release ? html`<a class="b" href="${L(r.name, "releases")}">${icon("tag")} ${r.release.title}</a> <span class="chip green">Latest</span><div class="mute small">${when(r.release.created)}</div>` : html`<span class="mute small">None. </span><a class="small" href="${L(r.name, "releases/new")}">Create one</a>`}</section><section id="langs"></section></aside></div>`, { after });
}
const langBar = l => { const top = l.slice(0, 6), rest = l.slice(6).reduce((a, x) => a + x.pct, 0); if (rest) top.push({ name: "Other", color: "#D9CDC4", pct: rest }); return html`<h3>Languages</h3><div class="langbar" aria-hidden="true">${top.map(x => html`<i style="width:${x.pct}%;background:${x.color}" data-tip="${x.name} ${x.pct.toFixed(1)}%"></i>`)}</div><div class="row small" style="gap:4px 14px;margin-top:9px">${top.map(x => html`<span><span class="dot" style="background:${x.color}"></span> <b>${x.name}</b> <span class="mute">${x.pct.toFixed(1)}%</span></span>`)}</div>`; };
rpage("", "", r => treePage(r)); rpage("/tree/([^/]+)(?:/(.*))?", "", treePage);

async function blobPage(r, ref, path, q) {
  CUR.ref = ref; let b;
  try { b = await get(R(r.name, "/blob") + qs({ ref, path })); } catch (e) { if (e.code === "not_file") return { go: L(r.name, "tree", ref, path) }; throw e; }
  const rawUrl = `/api/${R(r.name, "/raw")}${qs({ ref, path })}`, plain = q.get("plain") || q.get("l"), edit = b.branch && canEdit(r), lines = b.text?.split("\n"); if (lines && lines.at(-1) === "") lines.pop();
  let body;
  if (b.image && !(plain && b.text)) body = html`<div class="chk"><img src="${rawUrl}" alt="${path}"></div>`;
  else if (b.html != null && !plain) body = md(b.html, path.split("/").slice(0, -1).join("/"), "pad");
  else if (b.text != null) body = html`<div class="scroll"><table class="code" id="src"><tbody>${hlLines(lines.join("\n"), langOf(path)).map((l, i) => html`<tr id="L${i + 1}"><td class="ln" data-n="${i + 1}" data-act="line"></td><td class="cd">${raw(l)}</td></tr>`)}</tbody></table></div>`;
  else body = empty("file", b.large ? "This file is too large to show" : "This isn't a text file", size(b.size), html`<button class="btn" data-act="download" data-url="${rawUrl}&download=1">${icon("download")}Download</button>`);
  const two = b.text != null && (b.html != null || b.image);
  return view(html`<div class="stack"><div class="row">${refMenu(r, ref, x => L(r.name, "blob", x, path))}${crumbs(r, ref, path)}${copyBtn(path)}</div><div class="box">${commitBar(r, b.last, html`<a class="btn sm" href="${L(r.name, "commits", ref, path)}">${icon("history")}History</a>`)}</div>
    <div class="box"><div class="bar">${two && html`<span class="seg"><a class="btn sm ${plain ? "" : "on"}" href="${L(r.name, "blob", ref, path)}">Preview</a><a class="btn sm ${plain ? "on" : ""}" href="${L(r.name, "blob", ref, path)}?plain=1">Code</a></span>`}${b.text != null && html`<a class="btn sm" href="${L(r.name, "blame", ref, path)}">Blame</a>`}<span class="mute small">${lines && n_(lines.length, "line") + " · "}${size(b.size)}${b.exec && " · executable"}</span><span class="right"></span>
      ${b.text != null && html`<button class="x" data-act="copy-src" data-tip="Copy contents" aria-label="Copy contents">${icon("copy")}</button>`}<button class="x" data-act="download" data-url="${rawUrl}&download=1" data-tip="Download" aria-label="Download">${icon("download")}</button>
      ${edit && html`${b.text != null && b.utf8 && html`<a class="x" href="${L(r.name, "edit", ref, path)}" data-tip="Edit" aria-label="Edit">${icon("pencil")}</a>`}<button class="x" data-act="del-path" data-path="${path}" data-tip="Delete" aria-label="Delete">${icon("trash-2")}</button>`}</div>${body}</div></div>`,
    { after: () => { CUR.src = b.text; const l = q.get("l"); if (l) mark(l, true); } });
}
rpage("/blob/([^/]+)/(.+)", "", (r, ref, path, q) => blobPage(r, ref, path, q));
const mark = (l, scroll) => { const [a, b] = l.split("-").map(Number); $$("#src tr.hl").forEach(x => x.classList.remove("hl")); for (let i = a; i <= (b || a) && i < a + 5000; i++) $("#L" + i)?.classList.add("hl"); if (scroll) $("#L" + a)?.scrollIntoView({ block: "center" }); };
let ANCHOR = 0;
on("line", (el, _, ev) => { const n = +el.dataset.n, l = ev.shiftKey && ANCHOR ? [ANCHOR, n].sort((a, b) => a - b).join("-") : (ANCHOR = n, "" + n); mark(l); history.replaceState(null, "", location.hash.split("?")[0] + "?l=" + l); });
on("copy-src", async () => { await navigator.clipboard.writeText(CUR.src); toast("Copied"); });

rpage("/blame/([^/]+)/(.+)", "", async (r, ref, path) => {
  CUR.ref = ref; const [b, h] = await Promise.all([get(R(r.name, "/blob") + qs({ ref, path })), get(R(r.name, "/blame") + qs({ ref, path }))]);
  if (b.text == null) return empty("file", "Blame only works on text files", "");
  const lines = hlLines(b.text, langOf(path));
  return view(html`<div class="stack"><div class="row">${refMenu(r, ref, x => L(r.name, "blame", x, path))}${crumbs(r, ref, path)}<a class="btn sm right" href="${L(r.name, "blob", ref, path)}">Back to file</a></div><div class="box scroll"><table class="code"><tbody>${h.map(k => Array.from({ length: k.lines }, (_, i) => html`<tr class="${i ? "" : "hs"}"><td class="who">${!i && k.commit && html`<div class="row nw">${av(k.commit.author.name)}<a class="cut grow" href="${L(r.name, "commit", k.commit.oid)}" data-tip="${k.commit.author.name}: ${k.commit.summary}">${k.commit.summary}</a><span class="mute">${ago(k.commit.time)}</span></div>`}</td><td class="ln" data-n="${k.start + i}"></td><td class="cd">${raw(lines[k.start + i - 1])}</td></tr>`))}</tbody></table></div></div>`, { wide: true });
});

/* ---------- editing ---------- */
const commitForm = (r, ref, msg, ok = "Commit changes") => html`<div class="card pad stack"><h3>Commit</h3><input type="text" name="message" placeholder="${msg}" data-default="${msg}" aria-label="Commit message"><textarea name="details" rows="2" style="min-height:60px" placeholder="More details (optional)" aria-label="More details"></textarea>
  ${!r.empty && html`<label class="ck"><input type="radio" name="where" value="" checked><span>Commit straight to <b class="mono">${ref}</b></span></label><label class="ck"><input type="radio" name="where" value="new"><span>Make a <b>new branch</b> and open a pull request</span></label><input type="text" name="new_branch" class="mono" value="patch-${Date.now().toString(36).slice(-4)}" aria-label="New branch name">`}<div class="row"><button class="btn pri">${ok}</button><button type="button" class="btn" data-act="back">Cancel</button></div></div>`;
on("back", () => history.back());
async function commitTo(r, ref, v, changes, then) {
  const nb = v.where === "new" ? v.new_branch.trim() : "";
  if (v.where === "new" && !nb) throw new Error("Please name the new branch");
  const x = await api("POST", R(r.name, "/files"), { branch: ref, new_branch: nb, message: v.message.trim() || $("[data-default]").dataset.default, details: v.details, changes });
  LEAVE = null; toast("Committed");
  go(nb ? L(r.name, "compare", `${ref}...${nb}`) : then); return x;
}
function editPage(r, ref, path, b, preset = "") {
  const isNew = !b, crlf = b && /\r\n/.test(b.text), text = b ? b.text : "", isMd = /\.(md|markdown)$/i.test(path);
  return view(html`<form class="stack" data-submit="save-file"><div class="row nw"><span class="crumbs">${r.name} /</span><input type="text" name="path" class="mono" style="max-width:520px" value="${isNew ? (path ? path + "/" : "") + preset : path}" placeholder="folder/name.txt" required aria-label="File path"><span class="mute">in <b class="mono">${ref}</b></span></div>
    <div class="box"><div class="bar"><span class="seg"><button type="button" class="btn sm on" data-act="ed-write">Edit</button><button type="button" class="btn sm" data-act="ed-view">${isMd || isNew ? "Preview" : "Review changes"}</button></span></div><textarea class="ed" name="text" spellcheck="false" data-tab="${/^\t/m.test(text) ? "t" : "s"}" aria-label="File contents">
${text}</textarea><div id="edv" class="gone"></div></div>${commitForm(r, ref, isNew ? "Create a file" : "Update " + path.split("/").pop())}</form>`,
    { after: m => {
      const t = $(".ed", m), p = $("[name=path]", m), d = $("[data-default]", m), was = t.value; CUR.ed = { r, ref, path, b, crlf };
      p.addEventListener("input", () => { const n = p.value.split("/").pop(); d.dataset.default = d.placeholder = isNew ? "Create " + (n || "a file") : p.value !== path ? "Rename to " + n : "Update " + n; });
      LEAVE = () => t.value !== was; (isNew ? p : t).focus(); if (!isNew) t.setSelectionRange(0, 0); p.dispatchEvent(new Event("input"));
    } });
}
rpage("/new/([^/]+)(?:/(.*))?", "", (r, ref, path, q) => editPage(r, ref, path || "", null, q.get("name") || ""));
rpage("/edit/([^/]+)/(.+)", "", async (r, ref, path) => { const b = await get(R(r.name, "/blob") + qs({ ref, path })); return b.text == null || !b.utf8 ? empty("file", "This file can't be edited here", "It isn't UTF-8 text.") : editPage(r, ref, path, b); });
on("ed-write", el => edTab(el, false));
on("ed-view", async el => {
  const { path, b } = CUR.ed, t = $(".ed").value, p = $("[name=path]").value, v = $("#edv");
  if (/\.(md|markdown)$/i.test(p)) { v.innerHTML = md((await api("POST", "markdown", { text: t })).html, path.split("/").slice(0, -1).join("/"), "pad"); dress(v); }
  else v.innerHTML = b ? lineDiff(b.text.replace(/\r\n/g, "\n"), t, path) : html`<div class="scroll"><table class="code">${hlLines(t, langOf(p)).map((l, i) => html`<tr><td class="ln" data-n="${i + 1}"></td><td class="cd">${raw(l)}</td></tr>`)}</table></div>`;
  edTab(el, true);
});
function edTab(el, view) { $(".ed").classList.toggle("gone", view); $("#edv").classList.toggle("gone", !view); $$(".btn", el.parentNode).forEach(b => b.classList.toggle("on", b === el)); }
/* quick preview diff: trims the common start and end, then shows what's between */
function lineDiff(a, b, path) {
  a = a.split("\n"); b = b.split("\n"); let s = 0, e = 0; while (s < a.length && s < b.length && a[s] === b[s]) s++; while (e < a.length - s && e < b.length - s && a.at(-1 - e) === b.at(-1 - e)) e++;
  if (s === a.length && s === b.length) return html`<div class="pad mute">No changes yet.</div>`;
  const c = Math.max(0, s - 3), g = langOf(path), row = (t, o, n, x) => html`<tr class="${{ "+": "a", "-": "d" }[t]}"><td class="ln" data-n="${o}"></td><td class="ln" data-n="${n}"></td><td class="cd" data-s="${t}">${raw(hl(x, g))}</td></tr>`;
  return html`<table class="code diff">${a.slice(c, s).map((x, i) => row(" ", c + i + 1, c + i + 1, x))}${a.slice(s, a.length - e).map((x, i) => row("-", s + i + 1, "", x))}${b.slice(s, b.length - e).map((x, i) => row("+", "", s + i + 1, x))}${b.slice(b.length - e, b.length - e + Math.min(3, e)).map((x, i) => row(" ", a.length - e + i + 1, b.length - e + i + 1, x))}</table>`;
}
on("save-file", async v => {
  const { r, ref, path, b, crlf } = CUR.ed, p = v.path.trim().replace(/^\/+/, ""), text = crlf ? v.text.replace(/\n/g, "\r\n") : v.text;
  const ch = b ? [p !== path && { op: "move", from: path, path: p }, { op: "put", path: p, text, ...(p === path ? { base_oid: b.oid } : {}) }].filter(Boolean) : [{ op: "put", path: p, text, create: true }];
  await commitTo(r, ref, v, ch, L(r.name, "blob", ref, p));
});
on("del-path", async el => {
  const r = CUR.repo, p = el.dataset.path, ref = CUR.ref;
  if (!await sure(`Delete ${p.split("/").pop()}?`, html`This commits the removal of <b class="mono">${p}</b> to ${ref}. Older commits still have it.`)) return;
  await api("POST", R(r.name, "/files"), { branch: ref, message: "Delete " + p, changes: [{ op: "delete", path: p }] }); toast("Deleted"); go(L(r.name, "tree", ref, p.split("/").slice(0, -1).join("/")));
});
let UP = [];
rpage("/upload/([^/]+)(?:/(.*))?", "", (r, ref, path = "") => { UP = []; return view(html`<form class="stack" data-submit="do-upload"><h2>Upload to ${crumbs(r, ref, path)}</h2><div class="drop" id="drop">${icon("upload")}<p><b>Drop files or folders here</b></p><label class="btn">Choose files<input type="file" multiple class="sr" data-change="up-pick"></label></div><div id="upl"></div>${commitForm(r, ref, "Add files")}</form>`, { after: m => {
  CUR.up = { r, ref, path }; const d = $("#drop", m); LEAVE = () => UP.length > 0;
  d.addEventListener("dragover", e => { e.preventDefault(); d.classList.add("over"); }); d.addEventListener("dragleave", () => d.classList.remove("over"));
  d.addEventListener("drop", async e => {
    e.preventDefault(); d.classList.remove("over"); const es = [...e.dataTransfer.items].map(i => i.webkitGetAsEntry?.()).filter(Boolean);
    const walk = async (n, pre) => { if (n.name === ".git") return; if (n.isFile) return addUp(await new Promise((a, b) => n.file(a, b)), pre + n.name); const rd = n.createReader(); for (;;) { const l = await new Promise((a, b) => rd.readEntries(a, b)); if (!l.length) break; for (const x of l) await walk(x, pre + n.name + "/"); } };
    for (const x of es) await walk(x, ""); drawUp();
  });
} }); });
const addUp = (f, name) => { UP = UP.filter(u => u.name !== name); UP.push({ f, name }); };
const drawUp = () => { $("#upl").innerHTML = UP.length ? html`<div class="box">${UP.map((u, i) => html`<div class="item">${icon("file")}<span class="grow mono">${u.name}</span><span class="mute small">${size(u.f.size)}</span><button type="button" class="x" data-act="up-x" data-i="${i}" aria-label="Remove">${icon("x")}</button></div>`)}</div>` : ""; };
on("up-pick", el => { for (const f of el.files) addUp(f, f.name); el.value = ""; drawUp(); }); on("up-x", el => { UP.splice(+el.dataset.i, 1); drawUp(); });
on("do-upload", async v => {
  if (!UP.length) throw new Error("Choose some files first");
  const { r, ref, path } = CUR.up, b64 = f => new Promise((a, b) => { const x = new FileReader(); x.onload = () => a(x.result.slice(x.result.indexOf(",") + 1)); x.onerror = () => b(new Error("Couldn't read " + f.name)); x.readAsDataURL(f); });
  const ch = []; for (const u of UP) ch.push({ op: "put", path: (path ? path + "/" : "") + u.name, base64: u.f.size ? await b64(u.f) : "" });
  await commitTo(r, ref, v, ch, L(r.name, "tree", ref, path));
});
rpage("/find/([^/]+)", "", async (r, ref) => { CUR.ref = ref; const f = await get(R(r.name, "/files") + qs({ ref })); return view(html`<div class="stack"><div class="row nw"><span class="crumbs">${r.name} /</span><input type="search" id="ff" placeholder="Type part of a file name…" aria-label="Find a file"></div><div class="box" id="fl"></div></div>`, { after: m => {
  const i = $("#ff", m), draw = () => { const q = i.value.toLowerCase().replace(/\s/g, ""), score = p => { const l = p.toLowerCase(), k = l.lastIndexOf(q); if (k >= 0) return k > l.lastIndexOf("/") ? 0 : 1; let j = 0; for (const c of l) if (c === q[j]) j++; return j >= q.length ? 2 : -1; }; const v = f.map(p => [score(p), p]).filter(x => x[0] >= 0).sort((a, b) => a[0] - b[0] || a[1].length - b[1].length).slice(0, 60); $("#fl").innerHTML = v.length ? html`${v.map(([, p]) => html`<a class="item mono" href="${L(r.name, "blob", ref, p)}">${icon("file", "mute")}${p}</a>`)}` : html`<div class="pad mute">No matching files.</div>`; };
  i.addEventListener("input", draw); i.addEventListener("keydown", e => { if (e.key === "Enter") $("#fl a")?.click(); }); draw(); i.focus();
} }); });

/* ---------- commits ---------- */
const commitRow = (r, c) => html`<div class="item"><div class="grow"><a class="b" style="color:var(--ink)" href="${L(r.name, "commit", c.oid)}">${c.summary || "(no message)"}</a>${c.body && html` <details class="menu" style="position:static;display:inline"><summary class="x" style="display:inline;cursor:pointer" aria-label="Show more">…</summary><div class="mute" style="white-space:pre-wrap;padding-top:6px">${refy(c.body, r.name)}</div></details>`}<div class="mute small">${av(c.author.name)} ${c.author.name} committed ${when(c.time)}${c.parents.length > 1 && html` <span class="chip purple">${icon("git-merge")}Merge</span>`}</div></div>${check(r, c.oid)}<a class="btn sm mono" href="${L(r.name, "commit", c.oid)}">${c.short}</a>${copyBtn(c.oid)}<a class="x" href="${L(r.name, "tree", c.oid)}" data-tip="Browse files at this point" aria-label="Browse files">${icon("code")}</a></div>`;
const commitList = (r, list) => { const g = []; for (const c of list) { const d = day(c.time); if (g.at(-1)?.[0] !== d) g.push([d, []]); g.at(-1)[1].push(c); } return g.map(([d, l]) => html`<div><h3 class="mute" style="margin:18px 0 8px;font-size:14px">${icon("git-commit-horizontal")} ${d}</h3><div class="box">${l.map(c => commitRow(r, c))}</div></div>`); };
rpage("/commits(?:/([^/]+)(?:/(.*))?)?", "", async (r, ref, path, q) => {
  ref ||= r.default_branch; path ||= ""; CUR.ref = ref; const skip = +(q.get("skip") || 0), author = q.get("author") || "", v = await get(R(r.name, "/commits") + qs({ ref, path, skip, author })), at = s => L(r.name, "commits", ref, path) + qs({ skip: s || "", author });
  return html`<div><div class="row">${refMenu(r, ref, b => L(r.name, "commits", b, path))}${path ? html`History of ${crumbs(r, ref, path)}` : html`<h2>Commits</h2>`}<form class="right" data-submit="by-author"><input type="search" name="author" value="${author}" placeholder="Filter by author" aria-label="Filter by author"></form></div>${v.commits.length ? commitList(r, v.commits) : empty("git-commit-horizontal", "No commits", "Nothing matches.")}<div class="row" style="justify-content:center;margin-top:20px">${skip > 0 && html`<a class="btn" href="${at(Math.max(0, skip - 30))}">Newer</a>`}${v.more && html`<a class="btn" href="${at(skip + 30)}">Older</a>`}</div></div>`;
});
on("by-author", v => go(location.hash.split("?")[0] + qs(v)));

/* ---------- diffs ---------- */
const split = () => store.get("split") === "1", ws = () => store.get("ws") === "1";
const diffBar = d => html`<div class="row"><span>${n_(d.total, "changed file")} ${stat(d)}</span>${d.files.length > 1 && menu(html`${icon("list")}Jump to file`, d.files.map((f, i) => html`<button class="mi" type="button" data-act="jump" data-i="${i}"><span class="cut grow mono">${f.path}</span>${stat(f)}</button>`), "", "btn sm")}<span class="right"></span><label class="ck small"><input type="checkbox" data-change="ws" ${raw(ws() ? "checked" : "")} style="margin-top:3px">Hide whitespace</label><span class="seg"><button class="btn sm ${split() ? "" : "on"}" data-act="split" data-v="0">Unified</button><button class="btn sm ${split() ? "on" : ""}" data-act="split" data-v="1">Split</button></span></div>`;
on("split", el => { store.set("split", el.dataset.v); refresh(); }); on("ws", el => { store.set("ws", el.checked ? "1" : "0"); refresh(); });
on("jump", el => { const f = $("#f" + el.dataset.i); f.open = true; f.scrollIntoView(); });
/* o.src(path): where to load one big file from. o.comments: line comments, for pull requests. */
function diffView(d, o = {}) { DIFF = { d, o }; return html`<div class="diffs">${d.files.map((f, i) => fileDiff(f, i, o))}${d.total > d.files.length && note("info", "grey", `Showing the first ${d.files.length} of ${d.total} files.`)}${!d.files.length && html`<div class="card">${empty("file-diff", "No changes to show", ws() ? "Only whitespace is different." : "Both sides are the same.")}</div>`}</div>`; }
let DIFF = {};
const fileDiff = (f, i, o) => html`<details class="box dfile" id="f${i}" ${raw(o.closed?.(f) ? "" : "open")}><summary>${icon("chevron-down", "chev")}<span class="mono cut grow b">${f.status === "renamed" && f.old_path !== f.path ? f.old_path + " → " : ""}${f.path}</span>${f.status !== "modified" && html`<span class="chip ${{ added: "green", deleted: "red", renamed: "blue" }[f.status]}">${f.status}</span>`}${f.mode_changed && html`<span class="chip">mode changed</span>`}${stat(f)}${o.extra?.(f)}</summary><div data-body="${i}">${diffBody(f, i, o)}</div></details>`;
function diffBody(f, i, o) {
  if (f.large) return html`<div class="empty"><div>This diff is large (${n_(f.adds + f.dels, "line")}).</div><div class="row"><button class="btn" data-act="big-diff" data-i="${i}">Load it anyway</button></div></div>`;
  if (f.binary) return html`<div class="pad mute">Binary file${f.status === "added" ? " added" : f.status === "deleted" ? " removed" : " changed"}.</div>`;
  if (!f.hunks.length) return html`<div class="pad mute">${f.status === "renamed" ? "Renamed without changes." : f.status === "added" ? "Empty file added." : "No visible changes."}</div>`;
  const g = langOf(f.path), lim = f.adds + f.dels < 3000, H = s => raw(lim ? hl(s, g) : esc(s)), cm = {};
  for (const c of o.comments || []) if (c.path === f.path) (cm[c.side + c.line] ??= []).push(c);
  const plus = (side, n) => o.canComment && html`<button class="plus" data-act="line-comment" data-path="${f.path}" data-side="${side}" data-line="${n}" aria-label="Comment on line ${n}">+</button>`;
  const cr = (keys, cols) => { const l = keys.flatMap(k => cm[k] || []); return l.length ? html`<tr class="cr"><td colspan="${cols}"><div class="stack">${l.map(c => o.comment(c))}</div></td></tr>` : ""; };
  if (!split() || f.status === "added" || f.status === "deleted") return html`<table class="code diff"><tbody>${f.hunks.map(h => html`<tr class="h"><td class="ln"></td><td class="ln"></td><td>${h.head}</td></tr>${h.lines.map(l => { if (l.t === "\\") return html`<tr><td class="ln"></td><td class="ln"></td><td class="mute">${l.s}</td></tr>`; const s = l.t === "-" ? "old" : "new", n = l.t === "-" ? l.o : l.n; return html`<tr class="${{ "+": "a", "-": "d" }[l.t]}"><td class="ln" data-n="${l.o}"></td><td class="ln" data-n="${l.n}"></td><td class="cd" data-s="${l.t}">${plus(s, n)}${H(l.s)}</td></tr>${cr(l.t === " " ? ["new" + l.n, "old" + l.o] : [s + n], 3)}`; })}`)}</tbody></table>`;
  const side = (l, s) => l ? html`<td class="ln ${l.t === " " ? "" : s === "old" ? "D" : "A"}" data-n="${s === "old" ? l.o : l.n}"></td><td class="cd ${l.t === " " ? "" : s === "old" ? "D" : "A"}" data-s="${l.t}">${plus(s, s === "old" ? l.o : l.n)}${H(l.s)}</td>` : html`<td class="ln N"></td><td class="N"></td>`;
  return html`<table class="code diff split"><colgroup><col style="width:52px"><col><col style="width:52px"><col></colgroup><tbody>${f.hunks.map(h => {
    const rows = []; let del = [], add = []; const flush = () => { for (let k = 0; k < Math.max(del.length, add.length); k++) rows.push([del[k], add[k]]); del = []; add = []; };
    for (const l of h.lines) if (l.t === "-") { if (add.length) flush(); del.push(l); } else if (l.t === "+") add.push(l); else if (l.t === " ") { flush(); rows.push([l, l]); } flush();
    return html`<tr class="h"><td class="ln"></td><td colspan="3">${h.head}</td></tr>${rows.map(([a, b]) => html`<tr>${side(a, "old")}${side(b, "new")}</tr>${cr([a && "old" + a.o, b && "new" + b.n].filter(Boolean), 4)}`)}`;
  })}</tbody></table>`;
}
on("big-diff", async el => { const i = +el.dataset.i, { d, o } = DIFF, r = await get(o.src(d.files[i].path)), f = (r.diff || r).files.find(x => x.path === d.files[i].path) || (r.diff || r).files[0]; d.files[i] = f; $(`[data-body="${i}"]`).innerHTML = diffBody(f, i, o); });

rpage("/commit/([^/]+)", "", async (r, oid) => {
  const w = ws() ? 1 : "", c = await get(R(r.name, "/commit/" + E(oid)) + qs({ ws: w }));
  return view(html`<div class="stack"><div class="card pad stack"><div class="row top nw"><h2 class="grow">${refy(c.summary, r.name)}</h2><a class="btn sm" href="${L(r.name, "tree", c.oid)}">${icon("code")}Browse files</a></div>${c.body && html`<div style="white-space:pre-wrap">${refy(c.body, r.name)}</div>`}
    <div class="row small mute">${av(c.author.name)} <b>${c.author.name}</b> committed ${when(c.time)}<span class="right">${c.parents.length ? html`${c.parents.length > 1 ? "Parents" : "Parent"} ${c.parents.map(p => html`<a class="mono" href="${L(r.name, "commit", p)}">${p.slice(0, 7)}</a> `)}` : "First commit"} · <span class="mono">${c.oid}</span>${copyBtn(c.oid)}</span></div><div class="row">${c.branches.slice(0, 12).map(b => html`<a class="chip" href="${L(r.name, "tree", b)}">${icon("git-branch")}${b}</a>`)}</div></div>${diffBar(c.diff)}${diffView(c.diff, { src: p => R(r.name, "/commit/" + c.oid) + qs({ path: p, ws: w }) })}</div>`, { wide: split() });
});

/* ---------- branches, tags ---------- */
rpage("/branches", "", async r => {
  const v = await get(R(r.name, "/branches"));
  return html`<div class="stack"><div class="row"><h2>Branches</h2><a class="btn sm" href="${L(r.name, "tags")}">${icon("tag")}Tags</a>${canEdit(r) && html`<button class="btn pri right" data-act="new-branch">${icon("git-branch")}New branch</button>`}</div><div class="box">${v.length ? v.map(b => html`<div class="item" style="align-items:center"><div class="grow"><a class="b mono" href="${L(r.name, "tree", b.name)}">${b.name}</a> ${b.default && html`<span class="chip">default</span>`} ${b.name === r.head && !r.bare && html`<span class="chip yellow">in your folder</span>`}<div class="mute small">${b.commit.summary} · ${when(b.commit.time)}</div></div>
    ${!b.default && html`<span class="small mute" data-tip="Compared with ${r.default_branch}">${b.behind} behind · ${b.ahead} ahead</span>${b.pull ? html`<a class="chip ${b.pull.state === "open" ? "green" : b.pull.state === "merged" ? "purple" : "red"}" href="${L(r.name, "pulls")}/${b.pull.number}">${icon("git-pull-request")}#${b.pull.number}</a>` : b.ahead > 0 && html`<a class="btn sm" href="${L(r.name, "compare", r.default_branch + "..." + b.name)}">Compare</a>`}`}
    ${canEdit(r) && html`<button class="x" data-act="ren-branch" data-b="${b.name}" data-tip="Rename" aria-label="Rename ${b.name}">${icon("pencil")}</button>${!b.default && html`<button class="x" data-act="del-branch" data-b="${b.name}" data-tip="Delete" aria-label="Delete ${b.name}">${icon("trash-2")}</button>`}`}</div>`) : empty("git-branch", "No branches yet", "Make a first commit to begin.")}</div>${!!r.remote?.only?.length && html`<h2>Only on ${r.remote.name}</h2><div class="box">${r.remote.only.map(b => html`<div class="item" style="align-items:center"><span class="grow mono">${b}</span>${canEdit(r) && html`<button class="btn sm" data-act="remote-branch" data-b="${b}">Get branch</button>`}</div>`)}</div>`}</div>`;
});
const refOpts = (r, cur) => html`${r.branches.map(b => html`<option ${raw(b === cur ? "selected" : "")}>${b}</option>`)}`;
on("new-branch", async () => { const r = CUR.repo, v = await dialog("New branch", html`<label class="f">Name<input type="text" class="mono" name="name" required></label><label class="f">Starting from<br><select name="from">${refOpts(r, r.default_branch)}</select></label>`, { ok: "Create branch" }); if (v) { await api("POST", R(r.name, "/branches"), v); go(L(r.name, "tree", v.name.trim())); } });
on("ren-branch", async el => { const v = await dialog("Rename branch", html`<label class="f">New name<input type="text" class="mono" name="to" value="${el.dataset.b}" required></label>`, { ok: "Rename" }); if (v) { await api("PATCH", R(CUR.repo.name, "/branches"), { from: el.dataset.b, to: v.to }); refresh(); } });
async function delBranch(r, b) {
  try { await api("DELETE", R(r.name, "/branches") + qs({ name: b })); }
  catch (e) { if (e.code !== "unmerged" || !await sure(`Delete ${b}?`, e.message)) { if (e.code === "unmerged") return false; throw e; } await api("DELETE", R(r.name, "/branches") + qs({ name: b, force: 1 })); }
  toast(`Deleted ${b}`); return true;
}
on("del-branch", async el => { if (await delBranch(CUR.repo, el.dataset.b)) refresh(); });
rpage("/tags", "", async r => {
  const v = await get(R(r.name, "/tags"));
  return html`<div class="stack"><div class="row"><h2>Tags</h2><a class="btn sm" href="${L(r.name, "releases")}">Releases</a>${!r.empty && canEdit(r) && html`<button class="btn pri right" data-act="new-tag">${icon("tag")}New tag</button>`}</div><div class="box">${v.length ? v.map(t => html`<div class="item"><div class="grow"><a class="b" href="${L(r.name, "tree", t.name)}">${icon("tag")} ${t.name}</a><div class="mute small"><a class="mono" href="${L(r.name, "commit", t.commit.oid)}">${t.commit.short}</a> ${t.commit.summary} · ${when(t.commit.time)}</div></div><button class="btn sm" data-act="download" data-url="/api/${R(r.name, "/archive")}${qs({ ref: t.name })}">${icon("download")}ZIP</button>${canEdit(r) && html`<button class="x" data-act="del-tag" data-t="${t.name}" aria-label="Delete ${t.name}">${icon("trash-2")}</button>`}</div>`) : empty("tag", "No tags yet", "Tags name a specific commit, such as v1.0.")}</div></div>`;
});
on("new-tag", async () => { const r = CUR.repo, v = await dialog("New tag", html`<label class="f">Name<input type="text" name="name" placeholder="v1.0.0" required></label><label class="f">On branch<br><select name="target">${refOpts(r, r.default_branch)}</select></label><label class="f">Message <span class="hint">(optional)</span><input type="text" name="message"></label>`, { ok: "Create tag" }); if (v) { await api("POST", R(r.name, "/tags"), v); refresh(); } });
on("del-tag", async el => { if (await sure(`Delete tag ${el.dataset.t}?`, "The commits stay; only the tag goes away.")) { await api("DELETE", R(CUR.repo.name, "/tags") + qs({ name: el.dataset.t })); refresh(); } });

/* ---------- uncommitted changes in the folder ---------- */
rpage("/changes", "changes", async (r, q) => {
  const s = await get(R(r.name, "/status")), cur = q.get("f") || s.files[0]?.path, d = cur && s.files.some(f => f.path === cur) ? await get(R(r.name, "/wdiff") + qs({ path: cur })) : null, C = { added: ["green", "A"], deleted: ["red", "D"], modified: ["yellow", "M"], conflict: ["red", "!"] };
  return view(html`<div class="stack"><div class="row"><h2>Changes in your folder</h2><span class="mute">on</span>${s.branch ? menu(html`${icon("git-branch")}${s.branch}${icon("chevron-down")}`, html`<h4>Switch to</h4>${r.branches.map(b => mi(b === s.branch ? "check" : "git-branch", b, "switch", html`data-b="${b}"`))}`) : html`<span class="chip yellow">no branch (detached)</span>`}<span class="right"></span><button class="btn" data-act="open" data-what="folder">${icon("folder-open")}Open folder</button><button class="btn" data-act="reload">${icon("history")}Refresh</button></div>
    ${!s.clean && note("triangle-alert", "", "A merge or rebase is in progress. Finish it with git before committing here.")}
    ${s.files.length ? html`<div class="home" style="grid-template-columns:350px minmax(0,1fr)"><form class="stack" data-submit="wt-commit"><div class="box"><label class="bar ck"><input type="checkbox" checked data-change="wt-all" style="margin-top:0"><b>${n_(s.total, "changed file")}</b></label><div style="max-height:52vh;overflow:auto">${s.files.map(f => html`<div class="item" style="padding:7px 16px;align-items:center;${f.path === cur ? "background:var(--soft)" : ""}"><input type="checkbox" class="wf" value="${f.path}" ${raw(CUR_OFF.has(f.path) ? "" : "checked")} data-change="wt-one" aria-label="Include ${f.path}"><a class="grow cut mono" style="color:var(--ink)" href="${L(r.name, "changes")}?f=${E(f.path)}" title="${f.path}">${f.path}</a><span class="chip ${C[f.status][0]}" data-tip="${f.status}">${C[f.status][1]}</span></div>`)}</div></div>
      ${canEdit(r) && html`<div class="card pad stack"><input type="text" name="message" placeholder="Commit message" value="${store.get("msg:" + r.id, "")}" data-input="wt-msg" required aria-label="Commit message"><textarea name="details" rows="2" style="min-height:60px" placeholder="More details (optional)" aria-label="More details"></textarea><button class="btn pri" style="width:100%">Commit to ${s.branch}</button></div>`}</form><div>${d && diffView(d, { src: p => R(r.name, "/wdiff") + qs({ path: p }) })}</div></div>`
      : html`<div class="card">${empty("check", "No uncommitted changes", "Edited files will be listed here.", html`<button class="btn" data-act="open" data-what="folder">${icon("folder-open")}Open folder</button>`)}</div>`}</div>`, { wide: true });
});
const CUR_OFF = new Set();
on("wt-one", el => { el.checked ? CUR_OFF.delete(el.value) : CUR_OFF.add(el.value); }); on("wt-all", el => $$(".wf").forEach(c => { c.checked = el.checked; acts["wt-one"](c); }));
on("wt-msg", el => store.set("msg:" + CUR.repo.id, el.value)); on("reload", () => refresh());
on("wt-commit", async v => { await api("POST", R(CUR.repo.name, "/commit"), { ...v, paths: $$(".wf:checked").map(c => c.value) }); store.set("msg:" + CUR.repo.id, ""); toast("Committed"); go(L(CUR.repo.name, "changes")); });
on("switch", async el => { await api("POST", R(CUR.repo.name, "/checkout"), { branch: el.dataset.b }); toast("Now on " + el.dataset.b); go(L(CUR.repo.name, "changes")); });

/* ---------- insights ---------- */
rpage("/insights", "insights", async r => {
  const v = await get(R(r.name, "/insights")); if (!v.commits) return html`<div class="card">${empty("chart-column", "No commits", "Insights appear after your first commit.")}</div>`;
  const mx = Math.max(1, ...v.weeks), pm = Math.max(1, ...v.punch.flat()), wd = i => new Date((v.week0 + i * 604800) * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" }), D = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"], hr = h => (h % 12 || 12) + (h < 12 ? " am" : " pm");
  const bars = (w, m, s = "") => html`<div class="wk ${s}">${w.map((n, i) => html`<span data-tip="Week of ${wd(i)}: ${n_(n, "commit")}"><i style="height:${n ? Math.max(3, n / m * 100) : 0}%"></i></span>`)}</div>`;
  const pmx = Math.max(1, ...v.people.flatMap(p => p.weeks));
  return html`<div class="stack"><div class="grid">${[[v.commits.toLocaleString(), "commits on " + r.default_branch], [v.contributors, v.contributors === 1 ? "contributor" : "contributors"], [ago(v.first), "first commit"]].map(([a, b]) => html`<div class="card pad"><div style="font-size:20px;font-weight:600">${a}</div><div class="mute">${b}</div></div>`)}</div>
    <div class="card pad"><h2>Commits per week, last year</h2><div class="mute small" style="margin:4px 0 12px">Busiest week: ${n_(mx, "commit")}</div>${bars(v.weeks, mx)}<div class="row small mute"><span>${wd(0)}</span><span class="right">${wd(51)}</span></div><details class="small" style="margin-top:8px"><summary class="mute">Show as a table</summary><table class="tb"><tr><th>Week of</th><th>Commits</th></tr>${v.weeks.map((n, i) => n > 0 && html`<tr><td>${wd(i)}</td><td>${n}</td></tr>`)}</table></details></div>
    <div class="card pad"><h2>Commits by day and hour</h2><div class="punch" style="margin-top:12px" role="img" aria-label="Commits by weekday and hour">${v.punch.map((h, d) => html`<span>${D[d]}</span>${h.map((n, i) => html`<i class="h${n ? Math.min(4, Math.ceil(n / pm * 4)) : 0}" data-tip="${D[d]} ${hr(i)}: ${n_(n, "commit")}"></i>`)}`)}<span></span>${Array.from({ length: 24 }, (_, i) => html`<span>${i % 6 ? "" : raw(`<span style="white-space:nowrap">${hr(i)}</span>`)}</span>`)}</div></div>
    <h2>Contributors</h2><div class="grid">${v.people.map(p => html`<div class="card pad"><div class="row nw">${av(p.name, "m")}<div class="grow"><div class="b cut">${p.name}</div><div class="mute small"><a href="${L(r.name, "commits", r.default_branch)}?author=${E(p.email)}">${n_(p.commits, "commit")}</a> · last ${ago(p.last)}</div></div></div><div style="margin-top:10px">${bars(p.weeks, pmx, "s")}</div></div>`)}</div></div>`;
});

/* ---------- repository settings ---------- */
rpage("/settings", "settings", r => html`<div style="max-width:760px;margin:auto" class="stack">${r.missing && note("triangle-alert", "red", html`<b>The folder can't be found.</b> Update its location below, or remove the repository.`)}
  <form class="card pad stack" data-submit="repo-save"><h2>General</h2><label class="f">Name<input type="text" name="name" value="${r.name}" required><span class="hint">Changes the name in LocalHub. The folder keeps its name.</span></label><label class="f">Description<input type="text" name="description" value="${r.description}"></label><label class="f">Topics<input type="text" name="topics" value="${r.topics}" ><span class="hint">Separate with spaces.</span></label>
    ${!r.missing && !!r.branches?.length && html`<label class="f">Default branch<br><select name="default_branch">${refOpts(r, r.default_branch)}</select></label>`}<button class="btn pri">Save</button></form>
  <form class="card pad stack" data-submit="repo-path"><h2>Location</h2>${folderInput("rp", "path", "")}<button class="btn">Update location</button></form>
  ${!r.missing && html`<div class="card pad stack"><h2>Remote</h2>${r.remote ? html`<div class="mono" style="overflow-wrap:anywhere">${r.remote.url}</div>` : html`<p class="mute">Not linked to an address, so there's nowhere to pull from or push to.</p>`}${canEdit(r) && html`<div class="row"><button class="btn" data-act="remote-set">${r.remote ? "Change address" : "Add remote"}</button>${r.remote && html`<button class="btn" data-act="remote-del">Remove</button>`}</div>`}</div>`}
  <div class="card pad stack"><h2>Labels and milestones</h2><div class="row"><a class="btn" href="${L(r.name, "labels")}">${icon("tag")}Labels</a><a class="btn" href="${L(r.name, "milestones")}">${icon("flag")}Milestones</a></div></div>
  <div class="card pad stack" style="border-color:var(--red-ink)"><h2>Danger zone</h2><div class="row nw"><div class="grow"><b>${r.archived ? "Unarchive" : "Archive"} this repository</b><div class="mute small">Archived repositories are read-only in LocalHub.</div></div><button class="btn" data-act="flip" data-k="archived" data-repo="${r.name}" data-v="${r.archived ? "" : 1}">${r.archived ? "Unarchive" : "Archive"}</button></div>
    <div class="row nw"><div class="grow"><b>Remove from LocalHub</b><div class="mute small">Deletes its issues, pull requests and wiki. The folder stays.</div></div><button class="btn bad" data-act="repo-del">Remove</button></div>
    ${!r.missing && html`<div class="row nw"><div class="grow"><b>Delete everything</b><div class="mute small">Also moves the folder to the Recycle Bin.</div></div><button class="btn bad" data-act="repo-del" data-files="1">Delete</button></div>`}</div></div>`);
on("repo-save", async v => { const x = await api("PATCH", R(CUR.repo.name), v); toast("Saved"); go(L(x.name, "settings")); });
on("repo-path", async v => { await api("PATCH", R(CUR.repo.name), v); toast("Location updated"); refresh(); });
on("repo-del", async el => {
  const r = CUR.repo, f = !!el.dataset.files, v = await dialog(f ? `Delete ${r.name}?` : `Remove ${r.name}?`, html`<p>${f ? html`The folder <span class="mono">${r.path}</span> goes to the Recycle Bin. ` : ""}Its issues, pull requests, wiki, board and releases will be permanently removed.</p><label class="f">Type <b>${r.name}</b> to confirm<input type="text" name="c" autocomplete="off"></label>`, { ok: f ? "Delete everything" : "Remove", bad: true });
  if (!v) return; if (v.c.trim() !== r.name) throw new Error("The name didn't match, so nothing was removed");
  await api("DELETE", R(r.name) + (f ? "?files=1" : "")); toast(f ? `Deleted ${r.name}` : `Removed ${r.name}`); go("#/repos");
});
