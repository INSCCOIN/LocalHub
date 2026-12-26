"use strict";
async function welcome() {
  const v = await dialog("Set up LocalHub", html`<label class="f">Your name<input type="text" name="name" value="${BOOT.name}" required></label>
    <label class="f">Your email<input type="text" name="email" value="${BOOT.email}"><span class="hint">Used as the author of commits you make here.</span></label>
    ${!BOOT.repos_chosen && html`<div><b>Repositories folder</b>${folderInput("w1", "repos_dir", "", BOOT.repos_dir)}</div>`}`, { ok: "Save", cancel: "Skip" });
  try { await api("PUT", "settings", { ...(v || {}), welcomed: "1" }); BOOT = await get("boot"); paint(); refresh(); } catch (e) { toast(e.message, true); }
}
const langDot = r => r.languages?.[0] && html`<span><span class="dot" style="background:${r.languages[0].color}"></span> ${r.languages[0].name}</span>`;
const badges = r => html`${!!r.archived && html`<span class="chip yellow">${icon("archive")}Archived</span>`}${r.missing && html`<span class="chip red">${icon("triangle-alert")}Folder missing</span>`}${r.fork_of && html`<span class="chip">${icon("git-fork")}Fork</span>`}`;
const topics = r => (r.topics || "").split(" ").filter(Boolean).map(t => html`<a class="chip blue" href="#/repos?q=${E(t)}">${t}</a>`);
const FI = { create: "plus", import: "folder-git-2", push: "git-commit-horizontal", issue: "circle-dot", close: "circle-check", reopen: "circle-dot", pull: "git-pull-request", merge: "git-merge", comment: "message-square", release: "tag", wiki: "book-open", branch: "git-branch", fork: "git-fork", clone: "cloud-download" };
const feed = list => list.map(a => html`<div class="item">${icon(FI[a.kind] || "activity")}<div class="grow"><a style="color:var(--ink)" href="${a.link}">${a.text[0].toUpperCase() + a.text.slice(1)}</a><div class="mute small"><a class="mute" href="${L(a.repo_name)}">${a.repo_name}</a> · ${when(a.created)}</div></div></div>`);

function heat(h) {
  const m = new Map(h.days), now = Math.floor((Date.now() / 6e4 - new Date().getTimezoneOffset()) / 1440), dow = (now + 4) % 7, start = now - dow - 52 * 7, max = Math.max(1, ...m.values()), cells = [];
  let last = -1;
  for (let w = 0; w < 53; w++) {
    const d0 = new Date((start + w * 7) * 864e5), mo = d0.getUTCMonth();
    cells.push(html`<b>${mo !== last && d0.getUTCDate() <= 7 ? d0.toLocaleDateString(undefined, { month: "short", timeZone: "UTC" }) : ""}</b>`); last = mo;
    for (let i = 0; i < 7; i++) {
      const d = start + w * 7 + i;
      if (d > now) { cells.push(html`<span></span>`); continue; }
      const n = m.get(d) || 0, l = n ? Math.min(4, Math.ceil(n / max * 4)) : 0;
      cells.push(html`<i class="h${l}" data-tip="${n_(n, "commit")} on ${new Date(d * 864e5).toLocaleDateString(undefined, { month: "long", day: "numeric", timeZone: "UTC" })}"></i>`);
    }
  }
  return html`<div class="heatwrap"><div class="heat" role="img" aria-label="${n_(h.total, "commit")} in the last year">${cells}</div></div><div class="row small mute" style="margin-top:8px"><span>${n_(h.total, "commit")} in the last year</span><span class="hk right">Less ${[0, 1, 2, 3, 4].map(i => html`<i class="h${i}"></i>`)} More</span></div>`;
}
const starter = html`<a class="btn pri" href="#/new">${icon("plus")}New repository</a><a class="btn" href="#/clone">${icon("cloud-download")}Clone</a><a class="btn" href="#/import">${icon("folder-git-2")}Add existing</a>`;

const repoTable = list => html`<table class="rt"><thead><tr><th>Name</th><th>Language</th><th class="num">Issues</th><th class="num">Pulls</th><th class="num">Last commit</th></tr></thead><tbody>${list.map(r => html`<tr><td><a class="b" href="${L(r.name)}">${r.name}</a> ${badges(r)} ${arrows(r)}${!!r.pinned && html`<span class="mute" data-tip="Pinned">${icon("pin")}</span>`}${r.description && html`<div class="mute small">${r.description}</div>`}</td><td class="small mute">${langDot(r)}</td><td class="num"><a class="mute" href="${L(r.name, "issues")}">${r.issues}</a></td><td class="num"><a class="mute" href="${L(r.name, "pulls")}">${r.pulls}</a></td><td class="num mute small">${r.last_commit ? when(r.last_commit) : "–"}</td></tr>`)}</tbody></table>`;
page(/^\/$/, async () => {
  const [repos, act, h] = await Promise.all([get("repos"), get("activity?limit=20"), get("heat?tz=" + -new Date().getTimezoneOffset())]);
  if (!repos.length) return html`<div class="card">${empty("folder-git-2", "No repositories", "Create one, clone one, or add git folders you already have.", html`${starter}<a class="btn" href="#/github">${icon("download")}Import from GitHub</a>`)}</div>`;
  const show = repos.filter(r => !r.archived).slice(0, 15);
  return html`<div class="dash"><div class="stack"><div class="row"><h1>Repositories</h1><span class="right"></span>${starter}</div><div class="box">${repoTable(show)}${repos.length > show.length && html`<div class="item"><a href="#/repos">All ${repos.length} repositories</a></div>`}</div>
    <h2>Commits</h2><div class="card pad">${heat(h)}</div></div><div class="stack"><h2>Activity</h2><div class="box feed">${act.length ? feed(act) : html`<div class="pad mute">No activity yet.</div>`}</div></div></div>`;
});

page(/^\/repos$/, async q => {
  const repos = await get("repos"), t = (q.get("q") || "").toLowerCase(), f = q.get("f") || "all", sort = q.get("sort") || "updated", lang = q.get("lang") || "";
  const langs = [...new Set(repos.map(r => r.languages?.[0]?.name).filter(Boolean))].sort();
  let v = repos.filter(r => (r.name + " " + r.description + " " + r.topics).toLowerCase().includes(t) && (!lang || r.languages?.[0]?.name === lang) &&
    (f === "all" ? !r.archived : f === "starred" ? r.starred : f === "forks" ? r.fork_of : f === "archived" ? r.archived : r.missing));
  v.sort(sort === "name" ? (a, b) => a.name.localeCompare(b.name) : (a, b) => Math.max(b.last_commit || 0, b.updated) - Math.max(a.last_commit || 0, a.updated));
  const opt = (k, n, cur) => html`<option value="${k}" ${raw(k === cur ? "selected" : "")}>${n}</option>`;
  return view(html`<div class="stack"><div class="row"><h1>Repositories</h1><span class="count">${repos.length}</span><span class="right"></span>${starter}</div>
    <form class="row nw" data-submit="repos-f" data-change="repos-c"><input type="search" name="q" value="${q.get("q") || ""}" placeholder="Find by name, description or topic" aria-label="Find repositories">
      <select name="f" aria-label="Show">${[["all", "All"], ["starred", "Starred"], ["forks", "Forks"], ["archived", "Archived"], ["missing", "Folder missing"]].map(([k, n]) => opt(k, n, f))}</select>
      <select name="lang" aria-label="Language">${opt("", "Any language", lang)}${langs.map(l => opt(l, l, lang))}</select><select name="sort" aria-label="Sort">${opt("updated", "Last updated", sort)}${opt("name", "Name", sort)}</select></form>
    <div class="box">${!!v.length && bulkBar(v)}${v.length ? v.map(r => html`<div class="item"><input type="checkbox" class="sel" value="${r.name}" data-change="sel" ${raw(SEL.has(r.name) ? "checked" : "")} style="margin-top:4px" aria-label="Select ${r.name}"><div class="grow"><div class="row"><a class="b" href="${L(r.name)}">${r.name}</a>${badges(r)}${arrows(r)}</div><div class="mute">${r.description}</div><div class="row" style="margin-top:5px">${topics(r)}</div>
      <div class="row small mute" style="gap:16px;margin-top:6px">${langDot(r)}<a class="mute" href="${L(r.name, "issues")}">${icon("circle-dot")} ${r.issues}</a><a class="mute" href="${L(r.name, "pulls")}">${icon("git-pull-request")} ${r.pulls}</a>${r.last_commit && html`<span>Last commit ${when(r.last_commit)}</span>`}</div></div>
      <button class="btn sm ${r.starred ? "on" : ""}" data-act="flip" data-k="starred" data-repo="${r.name}" data-v="${r.starred ? "" : 1}">${icon("star")}${r.starred ? "Starred" : "Star"}</button></div>`) : empty("search", "No repositories here", "Try another filter, or add one.")}</div></div>`, { title: "Repositories" });
});
on("repos-f", v => go("#/repos" + qs(v))); on("repos-c", el => go("#/repos" + qs(vals(el))));
on("flip", async el => { await api("PATCH", R(el.dataset.repo), { [el.dataset.k]: !!el.dataset.v }); refresh(); });

page(/^\/new$/, () => view(html`<div style="max-width:680px;margin:auto" class="stack"><h1>New repository</h1><form class="card pad stack" data-submit="new-repo">
  <label class="f">Name<input type="text" name="name" required maxlength="100" autocomplete="off" autofocus ></label>
  <label class="f">Description <span class="hint">(optional)</span><input type="text" name="description"></label>
  <label class="ck"><input type="checkbox" name="readme" checked><span><b>Add a README</b><br><span class="hint">Shown on the repository's front page.</span></span></label>
  <div class="row" style="gap:18px"><label class="f">.gitignore<br><select name="gitignore"><option value="">None</option>${["Node", "Python", "Rust", "Go", "C++", "Java", "VisualStudio", "Unity", "Godot"].map(x => html`<option>${x}</option>`)}</select></label>
  <label class="f">License<br><select name="license"><option value="">None</option>${["MIT", "Apache-2.0", "GPL-3.0", "BSD-3-Clause", "MPL-2.0", "Unlicense"].map(x => html`<option>${x}</option>`)}</select></label></div>
  <div class="hint">${icon("folder")} It becomes a normal folder inside ${BOOT.repos_dir}</div><button class="btn pri">Create repository</button></form></div>`, { title: "New repository", after: m => $("[name=name]", m).focus() }));
on("new-repo", async v => { const r = await api("POST", "repos", v); go(L(r.name)); });

const folderInput = (id, name, ph, val = "") => html`<div class="row nw" style="margin-top:5px"><input type="text" id="${id}" name="${name}" value="${val}" placeholder="${ph}" required aria-label="Folder">${BOOT.native && html`<button type="button" class="btn" data-act="pick" data-for="${id}">${icon("folder-open")}Browse</button>`}</div>`;
page(/^\/import$/, () => { const ph = BOOT.windows ? "C:\\Users\\you\\Projects" : "/home/you/projects"; return view(html`<div style="max-width:760px;margin:auto" class="stack"><h1>Add existing folders</h1><p class="mute">Folders stay where they are.</p>
  <form class="card pad stack" data-submit="import"><h2>Add one folder</h2>${folderInput("p1", "path", ph + (BOOT.windows ? "\\app" : "/app"))}<button class="btn pri">Add repository</button></form>
  <form class="card pad stack" data-submit="scan"><h2>Scan for repositories</h2><p class="mute">Searches a folder and its subfolders.</p>${folderInput("p2", "path", ph)}<button class="btn">${icon("search")}Scan</button></form><div id="found"></div></div>`, { title: "Add folders" }); });
on("import", async v => {
  let r;
  try { r = await api("POST", "repos/import", v); }
  catch (e) {
    if (e.code !== "not_repo") throw e;
    if (!await dialog("Not a git repository", html`<p>Initialize git in this folder? Your files won't be changed.</p>`, { ok: "Initialize" })) return;
    r = await api("POST", "repos/import", { ...v, init: true }); return go(L(r.name, "changes"));
  }
  go(L(r.name));
});
on("scan", async v => {
  $("#found").innerHTML = html`<div class="card pad mute">Scanning…</div>`;
  let r; try { r = await api("POST", "repos/scan", v); } catch (e) { $("#found").innerHTML = ""; throw e; }
  const fresh = r.found.filter(f => !f.known);
  $("#found").innerHTML = html`<form class="box" data-submit="import-many"><div class="bar"><b>Found ${n_(r.found.length, "repository", "repositories")}</b>${r.partial && html`<span class="mute small">There may be more. Try a smaller folder.</span>`}${!!fresh.length && html`<button class="btn pri sm right">Add selected</button>`}</div>
    ${r.found.map(f => html`<label class="item"><input type="checkbox" class="fp" value="${f.path}" ${raw(f.known ? "disabled" : "checked")} style="margin-top:4px"><span class="grow"><b>${f.name}</b> ${f.known && html`<span class="chip green">Already here</span>`}<br><span class="mute mono">${f.path}</span></span></label>`)}${!r.found.length && html`<div class="pad mute">No git repositories in there.</div>`}</form>`;
});
on("import-many", async () => {
  let ok = 0;
  for (const c of $$(".fp:checked:not(:disabled)")) try { await api("POST", "repos/import", { path: c.value }); ok++; } catch (e) { toast(c.value + ": " + e.message, true); }
  if (ok) { toast(`Added ${n_(ok, "repository", "repositories")}`); go("#/repos"); }
});

const ST = i => i.kind === "pull" ? i.state === "merged" ? ["purple", "git-merge", "Merged"] : i.state === "closed" ? ["red", "git-pull-request-closed", "Closed"] : i.draft ? ["grey", "git-pull-request-draft", "Draft"] : ["green", "git-pull-request", "Open"] : i.state === "open" ? ["green", "circle-dot", "Open"] : ["purple", "circle-check", "Closed"];
const issueRow = (i, repo, showRepo) => { const [c, ic, t] = ST(i), k = i.kind === "pull" ? "pulls" : "issues"; return html`<div class="item"><span class="t-${c}" data-tip="${t}" style="padding-top:2px">${icon(ic)}</span><div class="grow"><div class="row" style="gap:6px">${showRepo && html`<a class="mute" href="${L(repo)}">${repo}</a>`}<a class="b" style="color:var(--ink);" href="${L(repo, k)}/${i.number}">${i.title}</a>${(i.labels || []).map(label)}</div>
  <div class="mute small">#${i.number} ${i.state === "open" ? html`opened ${when(i.created)}` : html`${i.state} ${when(i.closed || i.updated)}`} by ${i.author}${i.milestone_title && html` · ${icon("flag")} ${i.milestone_title}`}${i.head && html` · <span class="mono">${i.head} → ${i.base}</span>`}</div></div>${!!i.pinned && html`<span class="mute" data-tip="Pinned">${icon("pin")}</span>`}${!!i.comments && html`<span class="mute small">${icon("message-square")} ${i.comments}</span>`}</div>`; };
for (const [k, kind, name] of [["issues", "issue", "Issues"], ["pulls", "pull", "Pull requests"]]) page(new RegExp(`^/${k}$`), async q => {
  const all = await get("issues?kind=" + kind), open = q.get("s") !== "closed", v = all.filter(i => (i.state === "open") === open), n = all.filter(i => i.state === "open").length;
  return view(html`<div class="stack"><h1>${name}</h1><div class="box"><div class="bar"><a class="${open ? "b" : "mute"}" href="#/${k}">${n} Open</a><a class="${open ? "mute" : "b"}" href="#/${k}?s=closed">${all.length - n} Closed</a><span class="mute small right">Across all repositories</span></div>${v.length ? v.map(i => issueRow(i, i.repo_name, true)) : empty(kind === "pull" ? "git-pull-request" : "circle-check", "None", `No ${open ? "open" : "closed"} ${name.toLowerCase()}.`)}</div></div>`, { title: name });
});

page(/^\/search$/, async q => {
  const t = q.get("q") || "", type = q.get("type") || "repos", repo = q.get("repo") || "", { items } = await get("search" + qs({ q: t, type, repo: type === "repos" ? "" : repo }));
  const mark = s => { const i = s.toLowerCase().indexOf(t.toLowerCase()); return i < 0 ? s : html`${s.slice(0, i)}<mark>${s.slice(i, i + t.length)}</mark>${s.slice(i + t.length)}`; };
  const row = { repos: r => html`<div class="item">${icon("book-marked", "mute")}<div class="grow"><a class="b" href="${L(r.repo)}">${mark(r.repo)}</a><div class="mute">${r.description}</div></div></div>`,
    code: r => html`<div class="item"><div class="grow"><a class="mute" href="${L(r.repo)}">${r.repo}</a> / <a class="b" href="${L(r.repo, "blob", r.ref, r.path)}">${mark(r.path)}</a>${!!r.hits.length && html`<div class="scroll"><table class="code" style="margin-top:6px">${r.hits.map(h => html`<tr><td class="ln" data-n="${h.n}"></td><td class="cd"><a style="color:inherit" href="${L(r.repo, "blob", r.ref, r.path)}?l=${h.n}">${mark(h.s)}</a></td></tr>`)}</table></div>`}</div></div>`,
    issues: i => issueRow(i, i.repo, true), pulls: i => issueRow(i, i.repo, true),
    commits: c => html`<div class="item">${icon("git-commit-horizontal", "mute")}<div class="grow"><a class="mute" href="${L(c.repo)}">${c.repo}</a> <a class="b" href="${L(c.repo, "commit", c.oid)}">${mark(c.summary)}</a><div class="mute small">${c.author.name} · ${when(c.time)}</div></div><span class="mono mute">${c.short}</span></div>`,
    wiki: w => html`<div class="item">${icon("book-open", "mute")}<div><a class="mute" href="${L(w.repo)}">${w.repo}</a> / <a class="b" href="${L(w.repo, "wiki", w.title)}">${w.title}</a></div></div>` }[type];
  return view(html`<div class="stack"><h1>Results for “${t}”</h1>${repo && html`<div class="row"><span class="chip">${icon("book-marked")}Only in ${repo}</span><a href="#/search${qs({ q: t, type })}">Search everywhere</a></div>`}
    <div class="row">${[["repos", "Repositories"], ["code", "Code"], ["issues", "Issues"], ["pulls", "Pull requests"], ["commits", "Commits"], ["wiki", "Wiki"]].map(([k, n]) => html`<a class="btn ${k === type ? "on" : ""}" href="#/search${qs({ q: t, type: k, repo })}">${n}</a>`)}</div>
    <div class="box">${items.length ? items.map(row) : empty("search", "Nothing found", "Try different words or another category.")}</div></div>`, { title: "Search" });
});

page(/^\/settings$/, () => view(html`<div style="max-width:700px;margin:auto" class="stack"><h1>Settings</h1><form class="card pad stack" data-submit="settings">  <label class="f">Name<input type="text" name="name" value="${BOOT.name}" required></label><label class="f">Email<input type="text" name="email" value="${BOOT.email}"><span class="hint">Name and email are used as the author of commits you make here.</span></label>
  <div><b>Repositories folder</b>${folderInput("s1", "repos_dir", "", BOOT.repos_dir)}<span class="hint">Used for new repositories. Existing ones don't move.</span></div>
  <label class="f">Default branch for new repositories<input type="text" name="default_branch" value="${BOOT.default_branch || "main"}"></label>
  <label class="f">Theme<br><select name="theme">${[["dark", "Dark"], ["light", "Light"], ["system", "Same as Windows"]].map(([k, n]) => html`<option value="${k}" ${raw(k === (BOOT.theme || "dark") ? "selected" : "")}>${n}</option>`)}</select></label><button class="btn pri">Save</button></form>
  <div class="card pad"><h2>Accounts</h2><div id="accts" class="stack" style="margin-top:8px"></div></div>
  ${BOOT.windows && html`<div class="card pad"><h2>Explorer</h2><label class="ck" style="margin-top:8px"><input type="checkbox" data-change="explorer" ${raw(BOOT.explorer ? "checked" : "")}><span>Show “Open in LocalHub” when right-clicking a folder<br><span class="hint">On Windows 11 it's under “Show more options”.</span></span></label></div>`}
  <div class="card pad"><h2>Updates</h2><div id="ustat" class="stack" style="margin-top:8px"></div></div>
  <div class="card pad"><h2>Data</h2><p class="mute">Issues, pull requests, wikis and settings are stored in <span class="mono">${BOOT.data_dir}</span>. </p><a class="btn" href="#/backup">${icon("hard-drive-download")}Backup and restore</a> <button class="btn" data-act="open-data">${icon("folder-open")}Open data folder</button>${!BOOT.native && html` <button class="btn" data-act="quit">${icon("x")}Quit LocalHub</button>`}</div></div>`, { title: "Settings", after: () => { drawUpdate(); drawAccounts(); } }));
on("settings", async v => { await api("PUT", "settings", v); BOOT = await get("boot"); paint(); refresh(); toast("Saved"); });
async function drawUpdate() {
  const box = $("#ustat"); if (!box) return;
  const u = await pollUpdate(), i = u.info || {}, busy = u.phase === "checking" || u.phase === "downloading";
  if (!$("#ustat")) return;
  box.innerHTML = html`<div>Version ${BOOT.version}${u.build ? `, build ${u.build}` : ""}</div>${!u.enabled ? html`<div class="mute">This copy was built by hand, so it doesn't update itself. Copies from the GitHub release do.</div>` : html`
    <div class="mute">${{ idle: "Not checked yet.", checking: "Checking…", downloading: `Downloading build ${i.build}…`, current: "Up to date.", ready: `Build ${i.build} is ready. It installs when you restart or close LocalHub.`, error: "Couldn't update: " + i.error }[u.phase]}</div>
    ${u.phase === "ready" && i.notes && html`<pre class="mono" style="white-space:pre-wrap;margin:0">${i.notes}</pre>`}
    <label class="ck"><input type="checkbox" data-change="auto-upd" ${raw(BOOT.auto_update === "0" ? "" : "checked")}><span>Check GitHub for updates automatically</span></label>
    <div>${u.phase === "ready" ? html`<button type="button" class="btn pri" data-act="update-install">Restart to update</button>` : html`<button type="button" class="btn" data-act="update-check" ${raw(busy ? "disabled" : "")}>Check now</button>`}</div>`}`;
  if (busy) setTimeout(drawUpdate, 700);
}
on("update-check", async () => { await api("POST", "update/check"); setTimeout(drawUpdate, 200); });
on("auto-upd", async el => { BOOT.auto_update = el.checked ? "1" : "0"; await api("PUT", "settings", { auto_update: BOOT.auto_update }); });
on("quit", async () => { await api("POST", "quit"); $("#top").innerHTML = ""; $("#main").innerHTML = empty("check", "LocalHub has stopped", "You can close this tab."); });
on("open-data", () => api("POST", "open-data"));
