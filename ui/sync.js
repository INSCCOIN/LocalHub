"use strict";
/* ---------- background tasks ---------- */
const JS = { running: ["blue", "loader-circle"], done: ["green", "check"], failed: ["red", "triangle-alert"], cancelled: ["grey", "circle-slash"] };
let jobTimer = 0;
async function pollJobs() {
  clearTimeout(jobTimer);
  let v; try { v = await get("jobs"); } catch { return; }
  const live = v.filter(j => j.phase === "running"), el = $("#jobs");
  if (el) el.innerHTML = live.length ? html`<a class="btn sm" href="#/jobs/${live[0].id}">${icon("loader-circle", "spin")}${live.length > 1 ? n_(live.length, "task") : live[0].title}</a>` : "";
  if (live.length) jobTimer = setTimeout(pollJobs, 1200);
}
/* quick tasks finish before the header would mention them */
const started = async p => { const { job } = await p; clearTimeout(jobTimer); jobTimer = setTimeout(pollJobs, 900); return job; };
/* wait for a short task and give back its result; problems become normal errors */
async function finish(p) {
  const id = await started(p);
  for (let w = 120; ; w = Math.min(w + 60, 600)) {
    const j = await get("jobs/" + id);
    if (j.phase !== "running") pollJobs();
    if (j.phase === "done") return j.result;
    if (j.phase !== "running") throw Object.assign(new Error(j.error), { code: j.code });
    await new Promise(r => setTimeout(r, w));
  }
}
const showJob = async p => go("#/jobs/" + await started(p));
page(/^\/jobs\/(\d+)$/, async id => {
  const j = await get("jobs/" + id), c = JS[j.phase], names = new Set((await get("repos")).map(r => r.name));
  const row = i => html`<div class="item">${icon({ ok: "check", skip: "circle-slash", fail: "triangle-alert" }[i.state], i.state === "fail" ? "t-red" : i.state === "ok" ? "t-green" : "mute")}<div class="grow">${names.has(i.name) ? html`<a class="b" href="${L(i.name)}">${i.name}</a>` : html`<b>${i.name}</b>`}<div class="mute small">${i.text}</div></div></div>`;
  const auth = j.code === "auth";
  return view(html`<div class="stack" style="max-width:760px;margin:auto"><div class="row"><h1>${j.title}</h1><span class="chip ${c[0]}">${icon(c[1], j.phase === "running" ? "spin" : "")}${j.phase[0].toUpperCase() + j.phase.slice(1)}</span>${j.phase === "running" && html`<button class="btn right" data-act="job-stop" data-id="${id}">Cancel</button>`}</div>
    ${j.phase === "running" && html`<div class="card pad"><div class="row small"><span class="cut">${j.text || "Starting"}</span>${j.pct != null && html`<span class="right mute">${Math.floor(j.pct)}%</span>`}</div><div class="prog" style="margin-top:8px"><i style="width:${j.pct ?? 0}%"></i></div></div>`}
    ${j.error && note("triangle-alert", j.phase === "failed" ? "red" : "grey", html`${j.error}${auth && html` <button class="btn sm" data-act="sign-in" data-host="github.com" style="margin-left:8px">Sign in to GitHub</button>`}`)}
    ${j.result?.text && html`<div>${j.result.text}</div>`}${j.result?.name && html`<div><a class="btn pri" href="${L(j.result.name)}">Open ${j.result.name}</a></div>`}
    ${!!j.items.length && html`<div class="box">${j.items.map(row)}</div>`}</div>`, { title: j.title, after: async () => {
      if (j.phase === "running") { const h = location.hash; setTimeout(() => location.hash === h && refresh(), 600); }
      else if (j.result?.settings && !store.get("seen:" + j.title + id)) { BOOT = await get("boot"); paint(); }
    } });
});
on("job-stop", async el => { await api("POST", `jobs/${el.dataset.id}/cancel`); refresh(); });

/* ---------- sign-ins ---------- */
async function signIn(host = "github.com", why = "") {
  const gh = host === "github.com", git = gh && (await get("accounts")).git;
  const v = await dialog(`Sign in to ${gh ? "GitHub" : host}`, html`${why && html`<p>${why}</p>`}
    ${gh ? html`<p class="mute">Create a token on GitHub and paste it here. Give it access to your repositories; the link below picks the right options.</p><p><a href="https://github.com/settings/tokens/new?scopes=repo,workflow&description=LocalHub">Create a token on github.com</a></p>` : html`<label class="f">User name<input type="text" name="user" required autocomplete="off"></label>`}
    <label class="f">Token<input type="password" name="token" autocomplete="off" ${raw(git ? "" : "required")}></label>${git && html`<label class="ck"><input type="checkbox" name="git"><span>Use the sign-in Git already has on this PC</span></label>`}
    <span class="hint">${BOOT.windows ? "Kept in Windows Credential Manager and" : "Kept on this computer and"} sent only to ${host}.</span>`, { ok: "Sign in" });
  if (!v) return false;
  const r = await api("POST", "accounts", v.git ? { host, source: "git" } : { host, user: v.user || "", token: v.token });
  toast("Signed in as " + r.user); return true;
}
on("sign-in", async el => { if (await signIn(el.dataset.host || "github.com")) refresh(); });
on("sign-out", async el => { if (await sure(`Sign out of ${el.dataset.host}?`, "LocalHub forgets its token. Your repositories stay.", "Sign out")) { await api("DELETE", "accounts" + qs({ host: el.dataset.host })); refresh(); } });
/* run something that may need a sign-in, and try once more after getting one */
async function withAuth(host, f) {
  try { return await f(); }
  catch (e) { if (e.code !== "auth" || !await signIn(host, e.message)) throw e; return f(); }
}
const hostOf = u => { try { return new URL(u).host; } catch { return "github.com"; } };
async function drawAccounts() {
  const box = $("#accts"); if (!box) return;
  const { accounts: a } = await get("accounts");
  box.innerHTML = html`${a.map(x => html`<div class="row"><b>${x.user}</b><span class="mute">on ${x.host}${x.source === "git" && ", using Git's sign-in"}</span><button type="button" class="btn sm right" data-act="sign-out" data-host="${x.host}">Sign out</button></div>`)}${!a.some(x => x.host === "github.com") && html`<div class="mute">Needed for private repositories, pushing, and importing issues.</div><div><button type="button" class="btn" data-act="sign-in">${icon("key-round")}Sign in to GitHub</button></div>`}`;
}

/* ---------- fetch, pull and push for one repository ---------- */
function syncBtns(r) {
  if (r.archived || r.missing) return "";
  const m = r.remote;
  if (!m) return html`<button class="btn sm" data-act="remote-set">${icon("cloud-download")}Add remote</button>`;
  const [act, ic, text] = !m.published ? ["push", "arrow-up", "Publish branch"] : m.behind ? ["pull", "arrow-down", "Pull " + m.behind] : m.ahead ? ["push", "arrow-up", "Push " + m.ahead] : ["fetch", "refresh-cw", "Fetch"];
  return html`<span class="split-btn"><button class="btn sm ${m.behind || m.ahead ? "pri" : ""}" data-act="sync" data-op="${act}" data-tip="${m.fetched ? "Last fetched " + ago(m.fetched) : "Not fetched yet"}">${icon(ic)}${text}</button>${menu(icon("chevron-down"), html`<h4>${m.branch || "No branch"} and ${m.name}</h4><div class="small mute" style="padding:0 10px 6px;overflow-wrap:anywhere">${m.url}</div>
    ${mi("refresh-cw", "Fetch", "sync", raw('data-op="fetch"'))}${mi("arrow-down", "Pull" + (m.behind ? " " + m.behind : ""), "sync", raw('data-op="pull"'))}${mi("arrow-up", "Push" + (m.ahead ? " " + m.ahead : ""), "sync", raw('data-op="push"'))}${mi("tag", "Push with tags", "sync", raw('data-op="push" data-tags="1"'))}<hr>
    ${m.web && html`<a href="${m.web}">${icon("external-link")}Open on ${hostOf(m.web)}</a>`}${mi("pencil", "Change address", "remote-set")}`, "r", "btn sm")}</span>`;
}
on("sync", async el => {
  const r = CUR.repo, { op, tags } = el.dataset, host = hostOf(r.remote?.web);
  const run = body => withAuth(host, () => finish(api("POST", R(r.name, "/" + op), body)));
  let v;
  try { v = await run({ tags: !!tags }); }
  catch (e) {
    if (e.code !== "diverged") { refresh(); throw e; }
    if (!await dialog("Both sides have new commits", html`<p>${e.message}. LocalHub can join them with a merge commit. If the same lines changed on both sides, it stops and changes nothing.</p>`, { ok: "Merge" })) return refresh();
    v = await run({ merge: true });
  }
  toast(v.text); refresh();
});
on("remote-set", async () => {
  const r = CUR.repo, v = await dialog(r.remote ? "Change address" : "Add remote", html`<label class="f">Address<input type="text" name="url" value="${r.remote?.url || ""}" placeholder="https://github.com/owner/project" required></label>${!r.remote && html`<span class="hint">Create an empty repository there first, then push.</span>`}`, { ok: "Save" });
  if (v) { await api("PUT", R(r.name, "/remote"), v); refresh(); }
});
on("remote-del", async () => { if (await sure("Remove the remote?", "This repository stays as it is. It just won't be linked to that address.", "Remove")) { await api("DELETE", R(CUR.repo.name, "/remote")); refresh(); } });
on("remote-branch", async el => { await api("POST", R(CUR.repo.name, "/remote/branch"), { name: el.dataset.b }); refresh(); });
const arrows = r => r.remote && (r.remote.ahead || r.remote.behind) ? html`<span class="mute small" data-tip="${r.remote.ahead || 0} to push, ${r.remote.behind || 0} to pull">${!!r.remote.ahead && html`${icon("arrow-up")}${r.remote.ahead}`}${!!r.remote.behind && html` ${icon("arrow-down")}${r.remote.behind}`}</span>` : "";

/* ---------- clone and import ---------- */
page(/^\/clone$/, q => view(html`<div style="max-width:760px;margin:auto" class="stack"><h1>Clone a repository</h1><form class="card pad stack" data-submit="clone">
  <label class="f">Address<input type="text" name="url" value="${q.get("url") || ""}" placeholder="https://github.com/owner/project" required autocomplete="off"><span class="hint">Any https:// git address, or owner/project for GitHub.</span></label>
  <label class="f">Name <span class="hint">(optional)</span><input type="text" name="name" autocomplete="off"></label><div class="hint">${icon("folder")} Goes into ${BOOT.repos_dir}</div><button class="btn pri">Clone</button></form><p><a href="#/github">Import several repositories from GitHub, with their issues</a></p></div>`, { title: "Clone", after: m => $("[name=url]", m).focus() }));
on("clone", async v => {
  const host = /^[\w.-]+\/[\w.-]+$/.test(v.url.trim()) ? "github.com" : hostOf(v.url.trim());
  const id = await started(api("POST", "clone", v)); go("#/jobs/" + id);
  for (;;) {
    await new Promise(r => setTimeout(r, 400));
    const j = await get("jobs/" + id);
    if (j.phase === "running") continue;
    if (location.hash !== "#/jobs/" + id) return;
    if (j.phase === "done") return go(L(j.result.name));
    if (j.code === "auth" && await signIn(host, j.error)) return showJob(api("POST", "clone", v));
    return;
  }
});
let GH = null;
page(/^\/github$/, async q => {
  const { accounts } = await get("accounts"), me = accounts.find(a => a.host === "github.com"), user = q.get("user") || "";
  const ask = html`<form class="row nw" data-submit="gh-user"><input type="text" name="user" value="${user}" placeholder="GitHub user name" aria-label="GitHub user name" required><button class="btn">Show public repositories</button></form>`;
  const top = html`<div class="row"><h1>Import from GitHub</h1>${me && html`<span class="mute right">Signed in as ${me.user}</span>`}</div>`;
  if (!me && !user) return view(html`<div style="max-width:760px;margin:auto" class="stack">${top}<div class="card pad stack"><h2>Your repositories</h2><p class="mute">Sign in to see private repositories, and to bring in issues, pull requests and releases.</p><div><button class="btn pri" data-act="sign-in">${icon("key-round")}Sign in to GitHub</button></div></div><div class="card pad stack"><h2>Without signing in</h2><p class="mute">Public repositories, code only.</p>${ask}</div></div>`, { title: "Import from GitHub" });
  if (GH?.key !== (me?.user || "") + "/" + user) GH = { key: (me?.user || "") + "/" + user, list: await get("github/repos" + qs({ user })) };
  const have = new Map((await get("repos")).map(r => [r.name, 1])), l = GH.list;
  return view(html`<div style="max-width:860px;margin:auto" class="stack">${top}<form class="stack" data-submit="gh-import"><div class="card pad stack">
      <label class="ck"><input type="checkbox" name="data" ${raw(me ? "checked" : "disabled")}><span><b>Issues, pull requests, labels, milestones and releases</b><br><span class="hint">${me ? "Only adds what isn't here yet. Nothing on GitHub changes." : "Needs a sign-in."}</span></span></label>
      <label class="ck"><input type="checkbox" name="files" ${raw(me ? "checked" : "disabled")}><span><b>Files attached to releases</b><br><span class="hint">Can be large.</span></span></label></div>
    <div class="box"><div class="bar"><input type="checkbox" data-change="gh-all" aria-label="Select all"><b>${n_(l.length, "repository", "repositories")}</b><input type="search" data-input="gh-filter" placeholder="Filter" aria-label="Filter" style="width:200px"><button type="button" class="btn sm" data-act="gh-reload">${icon("refresh-cw")}Reload</button><button class="btn pri sm right">Import selected</button></div>
    ${l.map(r => { const here = r.here && have.has(r.here); return html`<label class="item gh"><input type="checkbox" class="ghr" value="${r.full}" style="margin-top:4px"><span class="grow"><b>${r.full}</b> ${r.private && html`<span class="chip">Private</span>`}${r.fork && html`<span class="chip">Fork</span>`}${r.archived && html`<span class="chip yellow">Archived</span>`}${here && html`<span class="chip green">Here as ${r.here}</span>`}<br><span class="mute small">${r.description}</span></span><span class="mute small">${r.language}</span><span class="mute small" style="white-space:nowrap">${size(r.size * 1024)} · ${ago(r.pushed)}</span></label>`; })}${!l.length && html`<div class="pad mute">No repositories.</div>`}</div></form>${me && ask}</div>`, { title: "Import from GitHub" });
});
on("gh-user", v => go("#/github" + qs({ user: v.user.trim() })));
on("gh-reload", () => { GH = null; refresh(); });
on("gh-all", el => $$(".gh:not(.gone) .ghr").forEach(c => { c.checked = el.checked; }));
on("gh-filter", el => { const t = el.value.toLowerCase(); $$(".gh").forEach(x => x.classList.toggle("gone", !x.textContent.toLowerCase().includes(t))); });
on("gh-import", async v => { const repos = $$(".ghr:checked").map(c => c.value); if (!repos.length) throw Object.assign(new Error("Choose at least one repository"), { code: "x" }); await showJob(api("POST", "github/import", { repos, data: !!v.data, files: !!v.files })); GH = null; });

/* ---------- many repositories at once ---------- */
const SEL = new Set();
const bulkBar = list => html`<div class="bar" id="bulk"><input type="checkbox" data-change="sel-all" aria-label="Select all" ${raw(list.length && list.every(r => SEL.has(r.name)) ? "checked" : "")}><span class="mute" id="seln">${SEL.size ? SEL.size + " selected" : "Select repositories to change several at once"}</span><span id="selx" class="row right ${SEL.size ? "" : "gone"}">
  <button type="button" class="btn sm" data-act="bulk" data-op="fetch">${icon("refresh-cw")}Fetch</button><button type="button" class="btn sm" data-act="bulk" data-op="pull">${icon("arrow-down")}Pull</button><button type="button" class="btn sm" data-act="bulk" data-op="push">${icon("arrow-up")}Push</button>
  ${menu(html`More${icon("chevron-down")}`, html`${mi("tag", "Tag…", "bulk", raw('data-op="tag"'))}${mi("scale", "Add a license…", "bulk", raw('data-op="license"'))}${mi("plus", "Add a topic…", "bulk", raw('data-op="topic"'))}<hr>${mi("archive", "Archive", "bulk", raw('data-op="archive"'))}${mi("archive-restore", "Unarchive", "bulk", raw('data-op="unarchive"'))}<hr>${mi("x", "Clear selection", "sel-none")}`, "r", "btn sm")}</span></div>`;
function selDraw() { $("#seln").textContent = SEL.size ? SEL.size + " selected" : "Select repositories to change several at once"; $("#selx").classList.toggle("gone", !SEL.size); $$(".sel").forEach(c => { c.checked = SEL.has(c.value); }); }
on("sel", el => { el.checked ? SEL.add(el.value) : SEL.delete(el.value); selDraw(); });
on("sel-all", el => { $$(".sel").forEach(c => el.checked ? SEL.add(c.value) : SEL.delete(c.value)); selDraw(); });
on("sel-none", () => { SEL.clear(); selDraw(); });
on("bulk", async el => {
  const op = el.dataset.op, repos = [...SEL], n = n_(repos.length, "repository", "repositories");
  let v = {};
  if (op === "tag") v = await dialog(`Tag ${n}`, html`<p class="mute">Tags the latest commit on each default branch.</p><label class="f">Tag<input type="text" name="text" placeholder="v1.0.0" required></label><label class="f">Message <span class="hint">(optional)</span><input type="text" name="message"></label>`, { ok: "Tag" });
  if (op === "topic") v = await dialog(`Add a topic to ${n}`, html`<label class="f">Topic<input type="text" name="text" required></label>`, { ok: "Add" });
  if (op === "license") v = await dialog(`Add a license to ${n}`, html`<p class="mute">Commits a LICENSE file. Repositories that have one are skipped.</p><label class="f">License<br><select name="license">${["MIT", "Apache-2.0", "GPL-3.0", "BSD-3-Clause", "MPL-2.0", "Unlicense"].map(x => html`<option>${x}</option>`)}</select></label>`, { ok: "Commit" });
  if (op === "push") v = await dialog(`Push ${n}?`, html`<p>Sends each repository's current branch to its remote. Repositories without a remote are skipped.</p>`, { ok: "Push" });
  if (op === "archive") v = await dialog(`Archive ${n}?`, html`<p>They become read-only in LocalHub until you unarchive them.</p>`, { ok: "Archive" });
  if (v) { await showJob(api("POST", "bulk", { ...v, op, repos })); SEL.clear(); }
});

/* ---------- backup ---------- */
page(/^\/backup$/, async () => {
  const b = await get("backup"), opt = (k, n) => html`<option value="${k}" ${raw(k === b.every ? "selected" : "")}>${n}</option>`;
  return view(html`<div style="max-width:760px;margin:auto" class="stack"><h1>Backup</h1>${b.error && note("triangle-alert", "red", "The last scheduled backup failed: " + b.error)}
    <div class="card pad stack"><p>Saves every repository with its history and uncommitted files, plus issues, pull requests, wikis, releases, actions and settings, in one .zip file.</p><p class="mute small">Ignored files, submodules and saved sign-ins aren't included. The file isn't encrypted, so keep it somewhere private.</p><div><button class="btn pri" data-act="backup-now">${icon("hard-drive-download")}Back up now</button></div></div>
    <form class="card pad stack" data-submit="backup-set"><h2>Where and when</h2><div><b>Backup folder</b>${folderInput("bk", "dir", "", b.dir)}<span class="hint">Best on another drive.</span></div><div class="row" style="gap:18px"><label class="f">Schedule<br><select name="every">${opt("", "Only by hand")}${opt("1", "Every day")}${opt("7", "Every week")}</select></label><label class="f">Scheduled backups to keep<br><input type="number" name="keep" min="1" max="100" value="${b.keep}" style="width:90px"></label></div><div class="hint">Scheduled backups happen while LocalHub is open.</div><div><button class="btn">Save</button></div></form>
    <h2>Restore</h2><div class="box">${b.list.map(x => html`<div class="item" style="align-items:center">${icon("archive", "mute")}<div class="grow"><b>${x.name}</b><div class="mute small">${when(x.created)} · ${size(x.size)}</div></div><button class="btn sm" data-act="restore" data-path="${x.path}">Restore…</button></div>`)}<form class="item" data-submit="restore-from"><input type="text" id="rf" name="path" placeholder="Another backup file" required aria-label="Backup file">${BOOT.native && html`<button type="button" class="btn" data-act="pick-backup">${icon("folder-open")}Browse</button>`}<button class="btn">Open</button></form></div></div>`, { title: "Backup" });
});
on("backup-now", () => showJob(api("POST", "backup")));
on("backup-set", async v => { await api("PUT", "backup", v); toast("Saved"); refresh(); });
on("pick-backup", async () => { const p = (await api("POST", "pick-backup")).path; if (p) $("#rf").value = p; });
on("restore-from", v => restoreFrom(v.path)); on("restore", el => restoreFrom(el.dataset.path));
async function restoreFrom(path) {
  const m = await api("POST", "backup/inspect", { path }), fresh = m.repos.filter(r => !r.here);
  let pickd = [];
  const v = await dialog("Restore a backup", html`<p class="mute">Made ${full(m.created)}. Repositories that are already here stay as they are. To replace one, remove it from LocalHub first.</p><div class="box" style="max-height:40vh;overflow:auto">${m.repos.map(r => html`<label class="item"><input type="checkbox" class="rr" value="${r.name}" ${raw(r.here ? "disabled" : "checked")} style="margin-top:4px"><span class="grow"><b>${r.name}</b> ${r.here && html`<span class="chip">Already here</span>`}${!!r.changed && html`<div class="mute small">${n_(r.changed, "uncommitted file")}</div>`}</span></label>`)}</div><label class="ck"><input type="checkbox" name="settings"><span>Also restore my name, email and theme</span></label><span class="hint">Goes into ${BOOT.repos_dir}. Actions come back switched off.</span>`, { ok: "Restore", after: d => { const save = () => { pickd = $$(".rr:checked:not(:disabled)", d).map(c => c.value); }; save(); d.addEventListener("change", save); } });
  if (!v) return;
  if (!pickd.length && !v.settings) throw Object.assign(new Error(fresh.length ? "Choose at least one repository" : "Everything in this backup is already here"), { code: "x" });
  await showJob(api("POST", "backup/restore", { path, repos: pickd, settings: v.settings }));
}

/* ---------- a folder handed over by Explorer ---------- */
page(/^\/open$/, async q => {
  const path = q.get("path"), r = await api("POST", "open-path", { path });
  if (r.repo) return { go: r.sub ? L(r.repo, "tree", r.branch, r.sub) : L(r.repo) };
  return view(html`<div class="card">${empty("folder", "Not a git repository", html`<span class="mono">${r.path}</span>`, html`<button class="btn pri" data-act="open-init" data-path="${r.path}">Initialize git here</button><a class="btn" href="#/repos">Cancel</a>`)}</div>`, { title: "Open folder" });
});
on("open-init", async el => { const r = await api("POST", "repos/import", { path: el.dataset.path, init: true }); go(L(r.name, "changes")); });
on("explorer", async el => { try { await api("PUT", "explorer", { on: el.checked }); BOOT.explorer = el.checked; } catch (e) { el.checked = !el.checked; throw e; } });
