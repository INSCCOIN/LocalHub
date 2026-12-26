//! Local Actions: scripts that run on this PC after a commit, for a release, or by hand.
//!
//! Scripts are typed into LocalHub and kept in its own database. Nothing found inside a
//! repository can add or change one, so cloning or importing never makes anything run.
use crate::{
    api::{now, App, Rep},
    git,
    http::*,
    social::num,
};
use git2::{build::{CheckoutBuilder, RepoBuilder}, Oid, Repository};
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicI64, Ordering::Relaxed},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

const MAX_LOG: u64 = 50 << 20;
const KEEP: i64 = 50;

static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static CURRENT: AtomicI64 = AtomicI64::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);

fn wake() {
    *WAKE.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    WAKE.1.notify_all();
}

fn dir(app: &App, run: i64) -> PathBuf {
    app.data.join("runs").join(run.to_string())
}

/// Only the copy of LocalHub that's really running calls this, not the installer's helper.
pub fn start(app: Arc<App>) {
    let _ = app.db.exec("UPDATE runs SET state='cancelled', finished=?1 WHERE state IN ('queued','running')", params![now()]);
    let a = app.clone();
    std::thread::spawn(move || loop {
        let next = a.db.maybe("SELECT * FROM runs WHERE state='queued' ORDER BY id LIMIT 1", &[]).ok().flatten();
        if QUIT.load(Relaxed) {
            return;
        }
        match next {
            Some(r) => execute(&a, &r),
            None => {
                let g = WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
                let mut g = WAKE.1.wait_timeout_while(g, Duration::from_secs(30), |w| !*w).unwrap_or_else(|e| e.into_inner()).0;
                *g = false;
            }
        }
    });
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(3));
        let _ = watch(&app);
    });
}

/// Closing the program stops whatever is running.
pub fn stop() {
    QUIT.store(true, Relaxed);
    STOP.store(true, Relaxed);
    let t = Instant::now();
    while CURRENT.load(Relaxed) != 0 && t.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/* ---------- when to run ---------- */

fn enqueue(app: &App, a: &Value, oid: &str, branch: &str, event: &str, release: Option<i64>) -> R<i64> {
    let repo = num(&a["repo"]);
    let id = app.db.insert(
        "INSERT INTO runs(repo,action,number,oid,branch,event,state,created,release) VALUES(?1,?2,(SELECT COALESCE(MAX(number),0)+1 FROM runs WHERE repo=?1),?3,?4,?5,'queued',?6,?7)",
        params![repo, num(&a["id"]), oid, branch, event, now(), release])?;
    wake();
    Ok(id)
}

/// `main, release/*`; empty means every branch.
fn branch_matches(list: &str, branch: &str) -> bool {
    let mut l = list.split([',', ' ', '\n']).filter(|x| !x.is_empty()).peekable();
    l.peek().is_none() || l.any(|p| glob(p, branch))
}

fn set_tip(app: &App, repo: i64, branch: &str, oid: Oid) -> R<()> {
    app.db.exec("INSERT OR REPLACE INTO action_tips VALUES(?1,?2,?3)", params![repo, branch, oid.to_string()])?;
    Ok(())
}

fn on_branch(app: &App, rep: &Rep, branch: &str, oid: Oid, column: &str, event: &str) -> R<()> {
    for a in app.db.rows(&format!("SELECT * FROM actions WHERE repo=?1 AND enabled=1 AND {column}=1"), params![rep.id])? {
        let done = app.db.count("SELECT COUNT(*) FROM runs WHERE action=?1 AND oid=?2", params![num(&a["id"]), oid.to_string()])? > 0;
        if !done && branch_matches(s(&a, "branches"), branch) {
            enqueue(app, &a, &oid.to_string(), branch, event, None)?;
        }
    }
    Ok(())
}

/// New commits that came from somewhere else. They only run where that was asked for.
pub fn pulled(app: &App, rep: &Rep, branch: &str, oid: Oid) -> R<()> {
    set_tip(app, rep.id, branch, oid)?;
    on_branch(app, rep, branch, oid, "on_pull", "pull")
}

/// Did the branch move because of work done on this PC, rather than code that was downloaded?
fn local_work(repo: &Repository, branch: &str) -> bool {
    let Ok(log) = repo.reflog(&format!("refs/heads/{branch}")) else { return true };
    let Some(m) = log.get(0).and_then(|e| e.message_bytes().map(git::lossy)) else { return true };
    let from_remote = m.contains("Fast-forward")
        || repo.remotes().is_ok_and(|r| r.iter_bytes().any(|n| m.starts_with(&format!("merge {}/", git::lossy(n)))))
        || m.starts_with("merge FETCH_HEAD");
    ["commit", "merge", "rebase", "push", "cherry-pick", "revert"].iter().any(|p| m.starts_with(p)) && !from_remote
}

/// Notices commits however they're made: here, in an editor, or with git on the command line.
fn watch(app: &App) -> R<()> {
    for row in app.db.rows("SELECT * FROM repos r WHERE archived=0 AND EXISTS(SELECT 1 FROM actions a WHERE a.repo=r.id AND enabled=1 AND (on_commit=1 OR on_pull=1))", &[])? {
        let rep = Rep::from(row);
        let _g = app.git_lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(repo) = rep.open() else { continue };
        let known = app.db.rows("SELECT branch, oid FROM action_tips WHERE repo=?1", params![rep.id])?;
        for b in git::branch_names(&repo)? {
            let Some(tip) = git::branch_tip(&repo, &b) else { continue };
            let old = known.iter().find(|k| s(k, "branch") == b);
            if old.is_some_and(|k| s(k, "oid") == tip.to_string()) {
                continue;
            }
            set_tip(app, rep.id, &b, tip)?;
            if local_work(&repo, &b) {
                on_branch(app, &rep, &b, tip, "on_commit", "commit")?;
            } else if old.is_some() {
                on_branch(app, &rep, &b, tip, "on_pull", "pull")?;
            }
        }
    }
    Ok(())
}

/// Start from where the branches are now, so turning an action on doesn't run old commits.
fn baseline(app: &App, rep: &Rep) -> R<()> {
    let repo = rep.open()?;
    for b in git::branch_names(&repo)? {
        if let Some(t) = git::branch_tip(&repo, &b) {
            set_tip(app, rep.id, &b, t)?;
        }
    }
    Ok(())
}

pub fn released(app: &App, rep: &Rep, release: i64, tag: &str) -> R<()> {
    let acts = app.db.rows("SELECT * FROM actions WHERE repo=?1 AND enabled=1 AND on_release=1", params![rep.id])?;
    if !acts.is_empty() {
        let oid = git::resolve(&rep.open()?, &format!("tags/{tag}"))?.id().to_string();
        for a in acts {
            enqueue(app, &a, &oid, tag, "release", Some(release))?;
        }
    }
    Ok(())
}

/* ---------- running ---------- */

fn execute(app: &App, run: &Value) {
    let id = num(&run["id"]);
    STOP.store(QUIT.load(Relaxed), Relaxed);
    // It may have been cancelled a moment ago.
    if app.db.exec("UPDATE runs SET state='running', started=?2 WHERE id=?1 AND state='queued'", params![id, now()]).unwrap_or(0) == 0 {
        return;
    }
    CURRENT.store(id, Relaxed);
    let home = dir(app, id);
    let r = perform(app, run, &home);
    let (state, exit) = match r {
        Ok(0) => ("passed", Some(0)),
        Ok(n) => ("failed", Some(n)),
        Err(e) => {
            if let Ok(mut f) = fs::OpenOptions::new().append(true).create(true).open(home.join("log.txt")) {
                let _ = writeln!(f, "\n{}", e.msg);
            }
            (if e.code == "cancelled" { "cancelled" } else { "failed" }, None)
        }
    };
    let _ = fs::remove_dir_all(home.join("src"));
    let _ = app.db.exec("UPDATE runs SET state=?2, exit=?3, finished=?4 WHERE id=?1", params![id, state, exit, now()]);
    CURRENT.store(0, Relaxed);
    let _ = prune(app, num(&run["action"]));
}

fn prune(app: &App, action: i64) -> R<()> {
    for r in app.db.rows("SELECT id FROM runs WHERE action=?1 AND state NOT IN ('queued','running') ORDER BY id DESC LIMIT -1 OFFSET ?2", params![action, KEEP])? {
        app.db.exec("DELETE FROM runs WHERE id=?1", params![num(&r["id"])])?;
        let _ = fs::remove_dir_all(dir(app, num(&r["id"])));
    }
    Ok(())
}

fn perform(app: &App, run: &Value, home: &Path) -> R<i64> {
    let act = app.db.one("SELECT * FROM actions WHERE id=?1", params![num(&run["action"])], "Action")?;
    let rep = Rep::from(app.db.one("SELECT * FROM repos WHERE id=?1", params![num(&run["repo"])], "Repository")?);
    fs::create_dir_all(home)?;
    let mut log = fs::OpenOptions::new().append(true).create(true).open(home.join("log.txt"))?;
    let oid = Oid::from_str(s(run, "oid"))?;
    let work = if act["place"] == "folder" {
        writeln!(log, "Running in {}", rep.path)?;
        if !Path::new(&rep.path).is_dir() {
            return fail(404, "The repository's folder can't be found");
        }
        PathBuf::from(&rep.path)
    } else {
        writeln!(log, "Copying commit {} of {}", &s(run, "oid")[..7], s(run, "branch"))?;
        let src = home.join("src");
        let repo = RepoBuilder::new().with_checkout({
            let mut c = CheckoutBuilder::new();
            c.dry_run();
            c
        }).clone(&rep.path, &src)?;
        repo.set_head_detached(oid)?;
        repo.checkout_head(Some(CheckoutBuilder::new().force()))?;
        src
    };
    let started = std::time::SystemTime::now();
    let (file, text) = script(s(&act, "shell"), act["script"].as_str().unwrap_or(""));
    let file = home.join(file);
    fs::write(&file, text)?;
    let mut cmd = match s(&act, "shell") {
        "powershell" => {
            let mut c = Command::new("powershell");
            c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&file);
            c
        }
        "sh" => {
            let mut c = Command::new("sh");
            c.arg(&file);
            c
        }
        _ => Command::new(&file),
    };
    cmd.current_dir(&work).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log.try_clone()?);
    for (k, v) in [("CI", "true"), ("LOCALHUB_COMMIT", s(run, "oid")), ("LOCALHUB_BRANCH", s(run, "branch")), ("LOCALHUB_EVENT", s(run, "event")),
        ("LOCALHUB_REPO", &rep.name), ("LOCALHUB_RUN", &run["number"].to_string())] {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(500, format!("Couldn't start {}: {e}", s(&act, "shell"))),
    };
    let limit = Duration::from_secs(num(&act["timeout"]).clamp(1, 1440) as u64 * 60);
    let t = Instant::now();
    let code = loop {
        if let Some(st) = child.try_wait()? {
            break st.code().unwrap_or(-1) as i64;
        }
        let why = if STOP.load(Relaxed) {
            Some(("cancelled", "Cancelled".to_string()))
        } else if t.elapsed() > limit {
            Some(("error", format!("Stopped after {} minutes, the limit set for this action", limit.as_secs() / 60)))
        } else if fs::metadata(home.join("log.txt")).is_ok_and(|m| m.len() > MAX_LOG) {
            Some(("error", "Stopped because it printed more than 50 MB".to_string()))
        } else {
            None
        };
        if let Some((code, m)) = why {
            kill(&mut child);
            return fail_code(500, code, m);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    writeln!(log, "\nFinished with exit code {code} after {:.1} s", t.elapsed().as_secs_f64())?;
    if code == 0 && !s(&act, "artifacts").is_empty() {
        let n = collect(app, run, s(&act, "artifacts"), &work, home, (act["place"] == "folder").then_some(started))?;
        writeln!(log, "Kept {n} file{}", if n == 1 { "" } else { "s" })?;
        if n == 0 {
            return fail(500, format!("Nothing matched “{}”, so there are no files to keep", s(&act, "artifacts").replace('\n', ", ")));
        }
    }
    Ok(code)
}

/// The script and everything it started.
fn kill(c: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &c.id().to_string()]).creation_flags(0x0800_0000).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill").args(["-9", "--", &format!("-{}", c.id())]).status();
    }
    let _ = c.kill();
    let _ = c.wait();
}

/// Like GitHub, stop at the first command that fails. Neither cmd nor PowerShell does that on its
/// own, so a check goes after each complete command.
fn script(shell: &str, text: &str) -> (&'static str, Vec<u8>) {
    let ps = shell == "powershell";
    if shell == "sh" {
        return ("run.sh", format!("set -e\n{}\n", text.replace('\r', "")).into_bytes());
    }
    let mut out = if ps {
        "\u{feff}$ErrorActionPreference = 'Stop'\r\n$ProgressPreference = 'SilentlyContinue'\r\ntry { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch {}\r\n$global:LASTEXITCODE = 0\r\n".to_string()
    } else {
        "@echo off\r\nchcp 65001 >nul\r\n".to_string()
    };
    let (mut depth, mut here, mut cont) = (0i32, false, false);
    for l in text.lines().map(str::trim_end) {
        let t = l.trim_start();
        let fresh = depth <= 0 && !here && !cont;
        if ps {
            if here {
                here = !(t.starts_with("'@") || t.starts_with("\"@"));
            } else {
                here = l.ends_with("@'") || l.ends_with("@\"");
                depth += count(l, &['{', '('], &['}', ')'], '\'');
            }
            cont = !here && l.ends_with(['`', '|', ',']);
            out += &format!("{l}\r\n");
            if depth <= 0 && !here && !cont && (!fresh || !(t.is_empty() || t.starts_with('#'))) {
                out += "if ($LASTEXITCODE) { exit $LASTEXITCODE }\r\n";
            }
            continue;
        }
        depth += count(l, &['('], &[')'], '"');
        cont = l.ends_with('^');
        let plain = fresh && depth <= 0 && !cont && !t.is_empty() && !t.starts_with([':', '@', ')']) && !t.to_lowercase().starts_with("rem ");
        if plain {
            out += &format!("echo ^> {}\r\n", echo(t));
        }
        // Without "call", running another batch file would end this one.
        let first = t.split([' ', '\t']).next().unwrap_or("").trim_matches('"').to_lowercase();
        let batch = plain && (first.ends_with(".bat") || first.ends_with(".cmd"));
        out += &format!("{}{l}\r\n", if batch { "call " } else { "" });
        if plain || (!fresh && depth <= 0 && !cont) {
            out += "if not %errorlevel%==0 exit /b %errorlevel%\r\n";
        }
        depth = depth.max(0);
    }
    (if ps { "run.ps1" } else { "run.cmd" }, out.into_bytes())
}

/// Brackets opened minus closed, leaving out quoted text.
fn count(l: &str, open: &[char], close: &[char], quote: char) -> i32 {
    let (mut n, mut q) = (0, false);
    for c in l.chars() {
        if c == quote {
            q = !q;
        } else if !q {
            n += open.contains(&c) as i32 - close.contains(&c) as i32;
        }
    }
    n
}

fn echo(t: &str) -> String {
    t.chars().map(|c| match c {
        '%' => "%%".into(),
        '&' | '|' | '<' | '>' | '^' | '"' | '(' | ')' => format!("^{c}"),
        c => c.to_string(),
    }).collect()
}

/* ---------- files to keep ---------- */

/// `*` and `?` stay within one folder, `**` crosses folders.
pub fn glob(p: &str, t: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p {
            [] => t.is_empty(),
            [b'*', b'*', b'/', r @ ..] => go(r, t) || t.iter().enumerate().any(|(i, c)| *c == b'/' && go(r, &t[i + 1..])),
            [b'*', b'*', r @ ..] => (0..=t.len()).any(|i| go(r, &t[i..])),
            [b'*', r @ ..] => (0..=t.len()).take_while(|i| *i == 0 || t[i - 1] != b'/').any(|i| go(r, &t[i..])),
            [b'?', r @ ..] => t.first().is_some_and(|c| *c != b'/') && go(r, &t[1..]),
            [c, r @ ..] => t.first() == Some(c) && go(r, &t[1..]),
        }
    }
    go(p.as_bytes(), t.as_bytes())
}

fn collect(app: &App, run: &Value, patterns: &str, work: &Path, home: &Path, newer: Option<std::time::SystemTime>) -> R<usize> {
    let pats: Vec<String> = patterns.lines().map(|p| p.trim().replace('\\', "/").trim_start_matches("./").to_string()).filter(|p| !p.is_empty()).collect();
    let to = home.join("artifacts");
    let (mut stack, mut n) = (vec![work.to_path_buf()], 0);
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d)?.flatten() {
            let (p, t) = (e.path(), e.file_type()?);
            if t.is_dir() && e.file_name() != ".git" {
                stack.push(p);
                continue;
            }
            let rel = p.strip_prefix(work).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            if !t.is_file() || !pats.iter().any(|x| glob(x, &rel)) {
                continue;
            }
            // In the real folder, leave out what an earlier build produced. File times are coarse.
            if newer.is_some_and(|s| e.metadata().and_then(|m| m.modified()).is_ok_and(|m| m + Duration::from_secs(2) < s)) {
                continue;
            }
            fs::create_dir_all(&to)?;
            let base = e.file_name().to_string_lossy().into_owned();
            let name = if to.join(&base).exists() { rel.replace('/', "-") } else { base };
            fs::copy(&p, to.join(&name))?;
            n += 1;
            if n >= 200 {
                return fail(500, "More than 200 files matched. Please use a narrower pattern.");
            }
        }
    }
    if let Some(rel) = run["release"].as_i64() {
        for (name, size) in artifacts(app, num(&run["id"])) {
            // The release may have been deleted while this was running.
            if app.db.count("SELECT COUNT(*) FROM releases WHERE id=?1", params![rel])? == 0 {
                break;
            }
            let a = app.db.insert("INSERT INTO assets(release,name,size) VALUES(?1,?2,?3)", params![rel, name, size as i64])?;
            fs::copy(to.join(&name), app.data.join("files").join(format!("asset-{a}")))?;
        }
    }
    Ok(n)
}

fn artifacts(app: &App, run: i64) -> Vec<(String, u64)> {
    let mut v: Vec<_> = fs::read_dir(dir(app, run).join("artifacts")).into_iter().flatten().flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.metadata().map(|m| m.len()).unwrap_or(0))).collect();
    v.sort();
    v
}

/// Commit id to its overall result, for the marks beside commits.
pub fn checks(app: &App, repo: i64) -> R<Value> {
    let mut out = serde_json::Map::new();
    for r in app.db.rows("SELECT oid, state, number FROM runs WHERE id IN (SELECT MAX(id) FROM runs WHERE repo=?1 AND state<>'cancelled' GROUP BY oid, action) ORDER BY id DESC LIMIT 500", params![repo])? {
        let rank = |v: &str| ["passed", "queued", "running", "failed"].iter().position(|x| *x == v).unwrap_or(0);
        let e = out.entry(s(&r, "oid").to_string()).or_insert(r.clone());
        if rank(s(&r, "state")) > rank(s(e, "state")) {
            *e = r;
        }
    }
    Ok(out.into())
}

const RUN: &str = "SELECT r.*, a.name action_name FROM runs r JOIN actions a ON a.id=r.action";

pub fn route(app: &App, req: &Req, rep: &Rep, m: &str, p: &[&str]) -> R<Option<Resp>> {
    let db = &app.db;
    let run = |n: &str| db.one(&format!("{RUN} WHERE r.repo=?1 AND r.number=?2"), params![rep.id, n.parse::<i64>().unwrap_or(0)], "Run");
    let act = |i: &str| db.one("SELECT * FROM actions WHERE repo=?1 AND id=?2", params![rep.id, i.parse::<i64>().unwrap_or(0)], "Action");
    Ok(Some(Resp::json(match (m, p) {
        ("GET", ["actions"]) => json!({
            "actions": db.rows("SELECT * FROM actions WHERE repo=?1 ORDER BY name", params![rep.id])?,
            "runs": db.rows(&format!("{RUN} WHERE r.repo=?1 ORDER BY r.id DESC LIMIT 60"), params![rep.id])?}),
        ("POST", ["actions"]) | ("PUT", ["actions", _]) => {
            let b = req.json()?;
            let (name, text, shell) = (s(&b, "name"), b["script"].as_str().unwrap_or("").trim_end(), s(&b, "shell"));
            if name.is_empty() || text.trim().is_empty() {
                return fail(400, "Please give the action a name and a script");
            }
            if !matches!(shell, "cmd" | "powershell" | "sh") || !matches!(s(&b, "place"), "copy" | "folder") {
                return fail(400, "Unknown shell or place");
            }
            let mins = b["timeout"].as_i64().or(s(&b, "timeout").parse().ok()).unwrap_or(30).clamp(1, 1440);
            let i = match p.get(1) {
                Some(i) => num(&act(i)?["id"]),
                None => db.insert("INSERT INTO actions(repo,name,script,shell,place,created) VALUES(?1,?2,'','','',?3)", params![rep.id, name, now()])?,
            };
            db.exec("UPDATE actions SET name=?2,script=?3,shell=?4,place=?5,on_commit=?6,on_pull=?7,on_release=?8,branches=?9,artifacts=?10,timeout=?11,enabled=?12 WHERE id=?1",
                params![i, name, text, shell, s(&b, "place"), b["on_commit"] == true, b["on_pull"] == true, b["on_release"] == true, s(&b, "branches"), s(&b, "artifacts"), mins, b["enabled"] != false])?;
            baseline(app, rep)?;
            json!({"id": i})
        }
        ("DELETE", ["actions", i]) => {
            let a = act(i)?;
            let runs = db.rows("SELECT id, state FROM runs WHERE action=?1", params![num(&a["id"])])?;
            if runs.iter().any(|r| r["state"] == "running") {
                return fail(409, "This action is running. Cancel the run first.");
            }
            db.exec("DELETE FROM actions WHERE id=?1", params![num(&a["id"])])?;
            for r in runs {
                let _ = fs::remove_dir_all(dir(app, num(&r["id"])));
            }
            json!({"ok": true})
        }
        ("POST", ["actions", i, "run"]) => {
            let (a, b) = (act(i)?, req.json()?);
            let r = if s(&b, "ref").is_empty() { rep.default.clone() } else { s(&b, "ref").into() };
            let oid = git::resolve(&rep.open()?, &r)?.id().to_string();
            let id = enqueue(app, &a, &oid, &r, "manual", None)?;
            json!({"number": db.count("SELECT number FROM runs WHERE id=?1", params![id])?})
        }
        ("GET", ["runs", n]) => {
            let mut r = run(n)?;
            r["artifacts"] = artifacts(app, num(&r["id"])).into_iter().map(|(n, z)| json!({"name": n, "size": z})).collect::<Vec<_>>().into();
            r["commit"] = rep.open().ok().and_then(|g| git::resolve(&g, s(&r, "oid")).ok().map(|c| git::commit_json(&c))).into();
            r
        }
        ("GET", ["runs", n, "log"]) => {
            let r = run(n)?;
            let from = req.query("from").parse::<u64>().unwrap_or(0);
            let mut b = vec![];
            if let Ok(mut f) = fs::File::open(dir(app, num(&r["id"])).join("log.txt")) {
                f.seek(SeekFrom::Start(from))?;
                f.take(1 << 20).read_to_end(&mut b)?;
            }
            // Don't cut a character in half while more is coming.
            if matches!(s(&r, "state"), "queued" | "running") || b.len() == 1 << 20 {
                b.truncate(b.iter().rposition(|c| *c == b'\n').map(|i| i + 1).unwrap_or(0));
            }
            json!({"text": git::lossy(&b), "next": from + b.len() as u64, "state": r["state"], "more": b.len() > 900_000})
        }
        ("POST", ["runs", n, "cancel"]) => {
            let r = run(n)?;
            let id = num(&r["id"]);
            if db.exec("UPDATE runs SET state='cancelled', finished=?2 WHERE id=?1 AND state='queued'", params![id, now()])? == 0 && CURRENT.load(Relaxed) == id {
                STOP.store(true, Relaxed);
            }
            json!({"ok": true})
        }
        ("GET", ["runs", n, "artifact"]) => {
            let r = run(n)?;
            let name = req.query("name");
            // Only names that are in the list, so this can't reach any other file.
            if !artifacts(app, num(&r["id"])).iter().any(|a| a.0 == name) {
                return fail(404, "File not found");
            }
            return Ok(Some(Resp::new(200, "application/octet-stream", fs::read(dir(app, num(&r["id"])).join("artifacts").join(name))?).attachment(name)));
        }
        _ => return Ok(None),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn globs() {
        assert!(glob("build/*.uf2", "build/app.uf2") && !glob("build/*.uf2", "build/x/app.uf2"));
        assert!(glob("**/*.uf2", "app.uf2") && glob("**/*.uf2", "a/b/app.uf2") && glob("out/**", "out/a/b"));
        assert!(glob("release/*", "release/1") && !glob("main", "maintenance") && glob("v?.txt", "v1.txt"));
        assert!(branch_matches("", "x") && branch_matches("main, dev", "dev") && !branch_matches("main", "dev"));
    }
    #[test]
    fn batch_scripts_stop_on_failure() {
        let t = String::from_utf8(script("cmd", "build.bat fast\nif exist a (\n  echo 1\n)\nset X=^\n1\necho \"a&b\" 100%").1).unwrap();
        let l: Vec<&str> = t.lines().collect();
        let chk = "if not %errorlevel%==0 exit /b %errorlevel%";
        assert_eq!(l[2..5], ["echo ^> build.bat fast", "call build.bat fast", chk]);
        assert_eq!(l[5..9], ["if exist a (", "  echo 1", ")", chk]);
        assert_eq!(l[9..12], ["set X=^", "1", chk]);
        assert!(t.contains("echo ^> echo ^\"a^&b^\" 100%%"));
        let p = String::from_utf8(script("powershell", "make\nif ($x) {\n  make b\n}\n$t = @'\n}{\n'@\nmake c").1).unwrap();
        assert_eq!(p.matches("exit $LASTEXITCODE").count(), 4);
    }
}
