"use strict";
const RS = { queued: ["grey", "clock", "Queued"], running: ["blue", "loader-circle", "Running"], passed: ["green", "circle-check", "Passed"], failed: ["red", "circle-x", "Failed"], cancelled: ["grey", "circle-slash", "Cancelled"] };
const WHY = { commit: "after a commit", pull: "after a pull", release: "for a release", manual: "by hand" };
const runIcon = st => html`<span class="t-${RS[st][0]}" data-tip="${RS[st][2]}">${icon(RS[st][1], st === "running" ? "spin" : "")}</span>`;
/* the mark beside a commit */
const check = (r, oid) => { const c = r.checks?.[oid]; return c ? html`<a href="${L(r.name, "actions/runs")}/${c.number}" aria-label="${RS[c.state][2]}">${runIcon(c.state)}</a>` : ""; };
const took = x => { const s = (x.finished || Date.now() / 1000) - x.started; return !x.started ? "" : s < 60 ? Math.max(1, Math.round(s)) + " s" : `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`; };
const runRow = (r, x) => html`<div class="item">${runIcon(x.state)}<div class="grow"><a class="b" href="${L(r.name, "actions/runs")}/${x.number}">${x.action_name}</a> <span class="mute">#${x.number}</span><div class="mute small"><span class="mono">${x.branch}</span> at <a class="mono" href="${L(r.name, "commit", x.oid)}">${x.oid.slice(0, 7)}</a> · ${WHY[x.event]} · ${when(x.created)}</div></div><span class="mute small">${took(x)}</span></div>`;
const again = (h, live) => { if (live) setTimeout(() => location.hash === h && !$("dialog[open]") && refresh(), 1000); };

rpage("/actions", "actions", async r => {
  const v = await get(R(r.name, "/actions")), h = location.hash;
  const on_ = a => [a.on_commit && "commits", a.on_pull && "pulled commits", a.on_release && "releases"].filter(Boolean).join(", ") || "only by hand";
  return view(html`<div class="stack"><div class="row"><h2>Actions</h2><span class="mute">Scripts that run on this PC</span>${canEdit(r) && html`<a class="btn pri right" href="${L(r.name, "actions/new")}">New action</a>`}</div>
    ${v.actions.length ? html`<div class="box">${v.actions.map(a => html`<div class="item" style="align-items:center"><div class="grow"><b>${a.name}</b> ${!a.enabled && html`<span class="chip">Off</span>`}<div class="mute small">Runs on: ${on_(a)}${a.branches && html` · ${a.branches}`}</div></div>${canEdit(r) && html`<button class="btn sm" data-act="action-run" data-id="${a.id}">${icon("play")}Run</button><a class="x" href="${L(r.name, "actions/edit")}/${a.id}" data-tip="Edit" aria-label="Edit ${a.name}">${icon("pencil")}</a>`}</div>`)}</div>
    <h2>Runs</h2><div class="box">${v.runs.length ? v.runs.map(x => runRow(r, x)) : html`<div class="pad mute">Nothing has run yet.</div>`}</div>`
      : html`<div class="card">${empty("circle-play", "No actions", "Build or test after every commit, and keep the files a build produces.", canEdit(r) && html`<a class="btn pri" href="${L(r.name, "actions/new")}">New action</a>`)}</div>`}</div>`, { title: "Actions", after: () => again(h, v.runs.some(x => /queued|running/.test(x.state))) });
});
on("action-run", async el => {
  const r = CUR.repo; if (r.empty) throw Object.assign(new Error("Commit something first"), { code: "x" });
  const v = r.branches.length > 1 ? await dialog("Run on", html`<label class="f">Branch<br><select name="ref">${refOpts(r, r.default_branch)}</select></label>`, { ok: "Run" }) : { ref: r.default_branch };
  if (v) go(`${L(r.name, "actions/runs")}/${(await api("POST", R(r.name, `/actions/${el.dataset.id}/run`), v)).number}`);
});

const actionForm = async (r, id) => {
  const a = id ? (await get(R(r.name, "/actions"))).actions.find(x => x.id === +id) : { name: "", script: "", shell: BOOT.windows ? "cmd" : "sh", place: "copy", on_commit: 1, enabled: 1, timeout: 30, branches: "", artifacts: "" };
  if (!a) throw Object.assign(new Error("That action doesn't exist"), { status: 404, code: "x" });
  const ck = (k, t, h) => html`<label class="ck"><input type="checkbox" name="${k}" ${raw(a[k] ? "checked" : "")}><span>${t}${h && html`<br><span class="hint">${h}</span>`}</span></label>`;
  const opt = (k, n, cur) => html`<option value="${k}" ${raw(k === cur ? "selected" : "")}>${n}</option>`;
  const shells = BOOT.windows ? [["cmd", "Command Prompt"], ["powershell", "PowerShell"]] : [["sh", "sh"]];
  return view(html`<form class="card pad stack" style="max-width:820px;margin:auto" data-submit="action-save" data-id="${id || ""}"><h2>${id ? "Edit action" : "New action"}</h2>
    <label class="f">Name<input type="text" name="name" value="${a.name}" placeholder="Build" required></label>
    <div><div class="row"><b>Script</b><select name="shell" class="right" aria-label="Shell">${shells.map(([k, n]) => opt(k, n, a.shell))}</select></div><textarea name="script" class="mono" rows="9" spellcheck="false" style="margin-top:6px" placeholder="${BOOT.windows ? "cmake -B build -G Ninja\ncmake --build build" : "make\nmake test"}" required aria-label="Script">${a.script}</textarea><span class="hint">Runs from the top of the repository and stops at the first command that fails. It has the same access to this PC as you do.</span></div>
    <div class="stack" style="gap:8px"><b>Run it</b>${ck("on_commit", "After I commit", "Also notices commits made in your editor or on the command line, while LocalHub is open.")}${ck("on_pull", "After pulling new commits", "This runs other people's changes on your PC.")}${ck("on_release", "When I publish a release", "The files it keeps are attached to the release.")}</div>
    <label class="f">Only on branches <span class="hint">(optional)</span><input type="text" name="branches" value="${a.branches}" placeholder="main, release/*"></label>
    <label class="f">Files to keep <span class="hint">(optional, one pattern per line)</span><textarea name="artifacts" class="mono" rows="2" style="min-height:58px" placeholder="build/*.uf2">${a.artifacts}</textarea></label>
    <div class="row" style="gap:18px"><label class="f">Run in<br><select name="place">${opt("copy", "A clean copy of the commit", a.place)}${opt("folder", "The repository's folder", a.place)}</select></label><label class="f">Stop after (minutes)<br><input type="number" name="timeout" min="1" max="1440" value="${a.timeout}" style="width:100px"></label></div><span class="hint">A clean copy has only committed files, without submodules. The repository's folder is faster for big builds, but uses whatever is in it at the time.</span>
    ${ck("enabled", "Run automatically")}<div class="row"><button class="btn pri">Save</button><a class="btn" href="${L(r.name, "actions")}">Cancel</a>${id && html`<button type="button" class="btn bad right" data-act="action-del" data-id="${id}" data-n="${a.name}">Delete</button>`}</div></form>`, { title: "Action", after: guard });
};
rpage("/actions/new", "actions", r => actionForm(r)); rpage("/actions/edit/(\\d+)", "actions", actionForm);
on("action-save", async (v, f) => { const id = f.dataset.id; await api(id ? "PUT" : "POST", R(CUR.repo.name, "/actions" + (id ? "/" + id : "")), v); LEAVE = null; go(L(CUR.repo.name, "actions")); });
on("action-del", async el => { if (await sure(`Delete “${el.dataset.n}”?`, "Its runs, logs and kept files go too.")) { await api("DELETE", R(CUR.repo.name, "/actions/" + el.dataset.id)); LEAVE = null; go(L(CUR.repo.name, "actions")); } });

const runHead = (r, x) => html`<div class="row"><h2>${x.action_name} <span class="mute">#${x.number}</span></h2><span class="chip ${RS[x.state][0]}">${icon(RS[x.state][1], x.state === "running" ? "spin" : "")}${RS[x.state][2]}</span><span class="mute small">${took(x)}</span><span class="right"></span>${canEdit(r) && (/queued|running/.test(x.state) ? html`<button class="btn" data-act="run-stop" data-n="${x.number}">Cancel</button>` : html`<button class="btn" data-act="run-again" data-id="${x.action}" data-ref="${x.oid}">${icon("refresh-cw")}Run again</button>`)}</div>
  <div class="small mute"><span class="mono">${x.branch}</span> at <a class="mono" href="${L(r.name, "commit", x.oid)}">${x.oid.slice(0, 7)}</a> ${x.commit?.summary} · ${WHY[x.event]} · ${when(x.created)}</div>`;
const runFiles = (r, x) => !!x.artifacts.length && html`<div class="box"><div class="bar"><b>Files</b><span class="count">${x.artifacts.length}</span></div>${x.artifacts.map(a => html`<div class="item">${icon("package", "mute")}<a class="grow b" href="#" data-act="download" data-url="/api/${R(r.name, `/runs/${x.number}/artifact`)}${qs({ name: a.name })}">${a.name}</a><span class="mute small">${size(a.size)}</span></div>`)}</div>`;
rpage("/actions/runs/(\\d+)", "actions", async (r, n) => {
  const x = await get(R(r.name, "/runs/" + n));
  return view(html`<div class="stack"><div><a href="${L(r.name, "actions")}">${icon("arrow-left")} All runs</a></div><div id="rhead" class="stack">${runHead(r, x)}</div><div id="rfiles">${runFiles(r, x)}</div><div class="box"><div class="bar"><b>Log</b></div><pre id="rlog" class="log mono"></pre></div></div>`, { title: x.action_name, after: async m => {
    const el = $("#rlog", m); let from = 0, st = x.state;
    while (el.isConnected) {
      const v = await get(R(r.name, `/runs/${n}/log`) + qs({ from })).catch(() => null); if (!v || !el.isConnected) return;
      from = v.next;
      const end = innerHeight + scrollY > document.body.scrollHeight - 60;
      if (v.text) el.append(v.text.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, ""));
      if (end && from && st === "running") scrollTo(0, document.body.scrollHeight);
      if (v.state !== st) { st = v.state; const y = await get(R(r.name, "/runs/" + n)); if (!el.isConnected) return; $("#rhead").innerHTML = runHead(r, y); $("#rfiles").innerHTML = out(runFiles(r, y)); }
      if (!v.more && !/queued|running/.test(st)) break;
      if (!v.more) await new Promise(z => setTimeout(z, 500));
    }
  } });
});
on("run-stop", async el => { await api("POST", R(CUR.repo.name, `/runs/${el.dataset.n}/cancel`)); });
on("run-again", async el => go(`${L(CUR.repo.name, "actions/runs")}/${(await api("POST", R(CUR.repo.name, `/actions/${el.dataset.id}/run`), { ref: el.dataset.ref })).number}`));
