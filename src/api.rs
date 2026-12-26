//! Request router, repositories, files, branches and settings.
use crate::{actions, backup, bulk, db::Db, git, git::Change, github, http::*, jobs, md, net, remote, shell, social, stats, update};
use base64::Engine;
use git2::{Oid, Repository, Signature};
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub struct App {
    pub db: Db,
    pub data: PathBuf,
    pub native: bool,
    cache: Mutex<HashMap<String, Arc<Value>>>,
    /// Serialises everything that writes to a repository.
    pub git_lock: Mutex<()>,
    /// Set by the window, to keep its title bar in step with the app's colors.
    pub on_theme: Mutex<Option<Box<dyn Fn(&str) + Send>>>,
    #[cfg_attr(not(windows), allow(dead_code))]
    /// Shows a page (like `#/repos`) when LocalHub is launched again; empty means come to the front.
    pub on_open: Mutex<Option<Box<dyn Fn(String) + Send>>>,
    this: OnceLock<Weak<App>>,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A row from the `repos` table.
pub struct Rep {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub default: String,
    pub archived: bool,
    pub row: Value,
}

impl Rep {
    pub fn from(row: Value) -> Rep {
        Rep {
            id: row["id"].as_i64().unwrap_or(0),
            name: s(&row, "name").into(),
            path: row["path"].as_str().unwrap_or("").into(),
            default: s(&row, "default_branch").into(),
            archived: row["archived"] == 1,
            row,
        }
    }
    pub fn open(&self) -> R<Repository> {
        git::open(&self.path)
    }
    pub fn link(&self, rest: &str) -> String {
        format!("#/r/{}{rest}", self.name)
    }
}

const INDEX: &str = include_str!("../ui/index.html");
const CSP: &str = "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data: blob:; form-action 'none'; base-uri 'none'; frame-ancestors 'none'";

fn asset(name: &str) -> Option<Resp> {
    macro_rules! files { ($($n:literal => $t:literal),* $(,)?) => {
        match name { $($n => Some(Resp::new(200, $t, &include_bytes!(concat!("../ui/", $n))[..])),)* _ => None }
    }}
    files! {
        "app.css" => "text/css; charset=utf-8",
        "core.js" => "text/javascript; charset=utf-8",
        "code.js" => "text/javascript; charset=utf-8",
        "social.js" => "text/javascript; charset=utf-8",
        "sync.js" => "text/javascript; charset=utf-8",
        "actions.js" => "text/javascript; charset=utf-8",
        "home.js" => "text/javascript; charset=utf-8",
        "icons.js" => "text/javascript; charset=utf-8",
        "highlight.js" => "text/javascript; charset=utf-8",
        "mono.woff2" => "font/woff2",
        "icon.svg" => "image/svg+xml",
    }
}

impl App {
    pub fn new(data: PathBuf, native: bool) -> R<App> {
        std::fs::create_dir_all(data.join("files"))?;
        // The user explicitly adds each folder, so don't refuse ones on exFAT / external drives.
        // A server that stops answering shouldn't hold things up forever.
        unsafe {
            git2::opts::set_verify_owner_validation(false)?;
            git2::opts::set_server_connect_timeout_in_milliseconds(20_000)?;
            git2::opts::set_server_timeout_in_milliseconds(120_000)?;
        }
        let app = App { db: Db::open(&data.join("localhub.db"))?, data, native, cache: Default::default(), git_lock: Mutex::new(()), on_theme: Mutex::new(None), on_open: Mutex::new(None), this: OnceLock::new() };
        if app.db.setting("name").is_empty() {
            if let Ok(c) = git2::Config::open_default().and_then(|mut c| c.snapshot()) {
                for (k, g) in [("name", "user.name"), ("email", "user.email")] {
                    if let Ok(v) = c.get_bytes(g) {
                        app.db.set_setting(k, &git::lossy(v))?;
                    }
                }
            }
        }
        if app.db.setting("repos_dir").is_empty() {
            let home = std::env::var_os("USERPROFILE").or(std::env::var_os("HOME")).map(PathBuf::from).unwrap_or(".".into());
            let docs = home.join("Documents");
            let base = if docs.is_dir() { docs } else { home };
            app.db.set_setting("repos_dir", &base.join("LocalHub").to_string_lossy())?;
        }
        Ok(app)
    }

    /// Background work needs its own hold on the app.
    pub fn shared(self) -> Arc<App> {
        let a = Arc::new(self);
        let _ = a.this.set(Arc::downgrade(&a));
        a
    }
    pub fn arc(&self) -> R<Arc<App>> {
        match self.this.get().and_then(|w| w.upgrade()) {
            Some(a) => Ok(a),
            None => fail(500, "LocalHub is closing"),
        }
    }

    pub fn set_repos_dir(&self, dir: &str) -> R<()> {
        let dir = dir.trim().trim_matches('"');
        if !Path::new(dir).is_absolute() || dir.contains(['<', '>', '|', '*', '?', '\n']) {
            return fail(400, "Please give the full path of the repositories folder");
        }
        if let Err(e) = std::fs::create_dir_all(dir) {
            return fail(400, format!("Can't use {dir}: {e}"));
        }
        self.db.set_setting("repos_dir", dir)?;
        self.db.set_setting("repos_chosen", "1")?;
        crate::remember_repos_dir(dir);
        Ok(())
    }

    pub fn me(&self) -> String {
        let n = self.db.setting("name");
        if n.is_empty() { "you".into() } else { n }
    }

    pub fn sig(&self) -> R<Signature<'static>> {
        let e = self.db.setting("email");
        Ok(Signature::now(&self.me(), if e.is_empty() { "you@localhub" } else { &e })?)
    }

    pub fn cached(&self, key: String, f: impl FnOnce() -> R<Value>) -> R<Value> {
        if let Some(v) = self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok((**v).clone());
        }
        let v = f()?;
        let mut c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if c.len() > 400 {
            c.clear();
        }
        c.insert(key, Arc::new(v.clone()));
        Ok(v)
    }

    pub fn repo(&self, name: &str) -> R<Rep> {
        Ok(Rep::from(self.db.one("SELECT * FROM repos WHERE name=?1", params![name], "Repository")?))
    }

    pub fn log(&self, repo: i64, kind: &str, text: &str, link: &str) -> R<()> {
        self.db.exec("INSERT INTO activity(repo,kind,text,link,created) VALUES(?1,?2,?3,?4,?5)", params![repo, kind, text, link, now()])?;
        self.touch(repo)
    }

    pub fn touch(&self, repo: i64) -> R<()> {
        self.db.exec("UPDATE repos SET updated=?2 WHERE id=?1", params![repo, now()])?;
        Ok(())
    }

    /// Entry point: never panics outward, never leaks a non-JSON error to the UI.
    pub fn handle(&self, req: Req) -> Resp {
        let api = req.path.first().is_some_and(|p| p == "api");
        let mut r = if api {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| route(self, &req)))
                .unwrap_or_else(|_| fail(500, "Something went wrong inside LocalHub"))
                .unwrap_or_else(Resp::from)
        } else if let Some(a) = req.path.first().and_then(|p| asset(p)) {
            a
        } else if req.path.is_empty() || req.path[0] == "index.html" {
            Resp::new(200, "text/html; charset=utf-8", INDEX).header("Content-Security-Policy", CSP)
        } else {
            Resp::new(404, "text/plain", "Not found")
        };
        r = r.header("X-Content-Type-Options", "nosniff").header("Referrer-Policy", "no-referrer");
        if !r.headers.iter().any(|h| h.0 == "Cache-Control") {
            r = r.header("Cache-Control", "no-store");
        }
        r
    }
}

fn route(app: &App, req: &Req) -> R<Resp> {
    let p: Vec<&str> = req.path[1..].iter().map(|s| s.as_str()).collect();
    let m = req.method.as_str();
    if let ["repos", name, rest @ ..] = p.as_slice() {
        if !matches!(*name, "import" | "scan") {
            let rep = app.repo(name)?;
            if rep.archived && m != "GET" && !rest.is_empty() && !matches!(rest, ["open"]) {
                return fail(403, "This repository is archived, so it's read-only. Unarchive it in Settings to make changes.");
            }
            return repo_route(app, req, rep, m, rest);
        }
    }
    let v = match (m, p.as_slice()) {
        ("GET", ["boot"]) => {
            let mut v = json!({"native": app.native, "windows": cfg!(windows), "version": env!("CARGO_PKG_VERSION"), "data_dir": app.data.to_string_lossy()});
            for k in SETTINGS {
                v[*k] = app.db.setting(k).into();
            }
            v["build"] = update::build().into();
            v["explorer"] = shell::enabled().into();
            v
        }
        ("PUT", ["settings"]) => {
            let b = req.json()?;
            if let Some(d) = b["repos_dir"].as_str() {
                app.set_repos_dir(d)?;
            }
            for k in SETTINGS.iter().filter(|k| !matches!(**k, "repos_dir" | "repos_chosen")) {
                if let Some(x) = b[*k].as_str() {
                    let x = x.trim();
                    if x.contains(['<', '>', '\n', '\0']) || (*k == "name" && x.is_empty()) {
                        return fail(400, format!("That {} isn't valid", k.replace('_', " ")));
                    }
                    app.db.set_setting(k, x)?;
                    if *k == "theme" {
                        if let Some(f) = &*app.on_theme.lock().unwrap_or_else(|e| e.into_inner()) {
                            f(x);
                        }
                    }
                }
            }
            json!({"ok": true})
        }
        ("GET", ["repos"]) => list_repos(app)?,
        ("POST", ["repos"]) => create_repo(app, &req.json()?)?,
        ("POST", ["repos", "import"]) => import(app, &req.json()?)?,
        ("POST", ["repos", "scan"]) => scan(app, s(&req.json()?, "path"))?,
        ("POST", ["pick-folder"]) => json!({"path": crate::pick_folder()}),
        ("POST", ["pick-backup"]) => json!({"path": crate::pick_backup()}),
        ("POST", ["save"]) => return save(app, s(&req.json()?, "url")),
        ("POST", ["external"]) => {
            let b = req.json()?;
            crate::open_external(s(&b, "url"))?;
            json!({"ok": true})
        }
        // Only the browser fallback needs this; the window has a close button.
        ("POST", ["quit"]) if !app.native => {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                actions::stop();
                jobs::stop_all();
                std::process::exit(0);
            });
            json!({"ok": true})
        }
        ("GET", ["jobs"]) => jobs::list(),
        ("GET", ["jobs", id]) => jobs::one(id)?,
        ("POST", ["jobs", id, "cancel"]) => jobs::cancel(id)?,
        ("POST", ["clone"]) => remote::clone_job(app, &req.json()?)?,
        ("POST", ["bulk"]) => bulk::start(app, &req.json()?)?,
        ("GET", ["accounts"]) => net::list(app),
        ("POST", ["accounts"]) => net::add(app, &req.json()?)?,
        ("DELETE", ["accounts"]) => net::remove(app, req.query("host"))?,
        ("GET", ["github", "repos"]) => github::repos(app, req.query("user"))?,
        ("POST", ["github", "import"]) => github::import(app, &req.json()?)?,
        ("GET", ["backup"]) => backup::status(app)?,
        ("PUT", ["backup"]) => backup::configure(app, &req.json()?)?,
        ("POST", ["backup"]) => backup::start(app, false)?,
        ("POST", ["backup", "inspect"]) => backup::inspect(app, s(&req.json()?, "path"))?,
        ("POST", ["backup", "restore"]) => backup::restore(app, &req.json()?)?,
        ("POST", ["open-path"]) => shell::open_path(app, s(&req.json()?, "path"))?,
        ("PUT", ["explorer"]) => {
            let on = req.json()?["on"] == true;
            shell::enable(on)?;
            app.db.set_setting("explorer_menu", if on { "1" } else { "0" })?;
            json!({"ok": true})
        }
        ("GET", ["update"]) => update::status(),
        ("POST", ["update", "check"]) => {
            std::thread::spawn(update::check);
            json!({"ok": true})
        }
        ("POST", ["update", "install"]) => {
            update::restart()?;
            json!({"ok": true})
        }
        ("POST", ["open-data"]) => {
            crate::open_folder(&app.data, "folder")?;
            json!({"ok": true})
        }
        ("POST", ["markdown"]) => json!({"html": md::render(s(&req.json()?, "text"), true)}),
        ("GET", ["activity"]) => app.db.rows(
            "SELECT a.*, r.name repo_name FROM activity a JOIN repos r ON r.id=a.repo ORDER BY a.id DESC LIMIT ?1", params![req.num("limit", 30) as i64])?.into(),
        ("GET", ["heat"]) => stats::heat(app, req.query("tz").parse().unwrap_or(0))?,
        ("GET", ["search"]) => stats::search(app, req.query("q"), req.query("type"), req.query("repo"))?,
        ("GET", ["issues"]) => social::all_issues(app, req.query("kind"))?,
        ("POST", ["attachments"]) => {
            let ext = req.query("name").rsplit('.').next().unwrap_or("").to_lowercase();
            if image_type(&ext).is_none() || ext == "svg" {
                return fail(400, "Only PNG, JPEG, GIF and WebP pictures can be attached");
            }
            let mut b = [0u8; 12];
            getrandom::fill(&mut b).map_err(|e| Fail { status: 500, msg: e.to_string(), code: "error" })?;
            let name = format!("{}.{ext}", b.iter().map(|x| format!("{x:02x}")).collect::<String>());
            std::fs::write(app.data.join("files").join(&name), &req.body)?;
            json!({"url": format!("/api/attachments/{name}")})
        }
        ("GET", ["attachments", name]) => {
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') || name.contains("..") {
                return fail(404, "Not found");
            }
            let Ok(b) = std::fs::read(app.data.join("files").join(name)) else { return fail(404, "Not found") };
            return Ok(blob_resp(name, b));
        }
        _ => return fail(404, "No such page"),
    };
    Ok(Resp::json(v))
}

const SETTINGS: &[&str] = &["name", "email", "bio", "repos_dir", "theme", "default_branch", "welcomed", "repos_chosen", "auto_update"];

fn repo_route(app: &App, req: &Req, rep: Rep, m: &str, p: &[&str]) -> R<Resp> {
    let q = |k: &str| req.query(k);
    // Metadata works even when the folder has gone missing, so it can be fixed or removed.
    match (m, p) {
        ("GET", []) => return detail(app, rep).map(Resp::json),
        ("PATCH", []) => return patch_repo(app, rep, &req.json()?).map(Resp::json),
        ("DELETE", []) => return delete_repo(app, rep, q("files") == "1").map(Resp::json),
        _ => {}
    }
    if let Some(r) = social::route(app, req, &rep, m, p)? {
        return Ok(r);
    }
    if let Some(r) = actions::route(app, req, &rep, m, p)? {
        return Ok(r);
    }
    if let Some(v) = remote::route(app, req, &rep, m, p)? {
        return Ok(Resp::json(v));
    }
    let repo = rep.open()?;
    let commit = || git::resolve(&repo, if q("ref").is_empty() { &rep.default } else { q("ref") });
    let _guard = (m != "GET").then(|| app.git_lock.lock().unwrap_or_else(|e| e.into_inner()));
    let v = match (m, p) {
        ("GET", ["tree"]) => {
            let c = commit()?;
            let path = q("path").trim_matches('/');
            let entries = git::tree(&repo, &c, path)?;
            let find = |f: &dyn Fn(&str) -> bool| {
                entries.iter().find(|e| e["type"] == "file" && f(&s(e, "name").to_lowercase())).map(|e| s(e, "path").to_string())
            };
            let readme = find(&|n| n == "readme.md").or_else(|| find(&|n| n.starts_with("readme"))).and_then(|p| {
                let (o, _) = git::at(&c, &p)?;
                let b = repo.find_blob(o).ok()?;
                if b.size() > 1_000_000 || b.is_binary() {
                    return None;
                }
                let t = git::lossy(b.content());
                let is_md = p.to_lowercase().ends_with(".md") || p.to_lowercase().ends_with(".markdown");
                Some(json!({"path": p, "html": is_md.then(|| md::render(&t, false)), "text": (!is_md).then_some(t)}))
            });
            let license = find(&|n| n.starts_with("license") || n.starts_with("copying"));
            json!({"entries": entries, "commit": git::commit_json(&c), "readme": readme, "license": license})
        }
        ("GET", ["last"]) => {
            let c = commit()?;
            let path = q("path").trim_matches('/');
            app.cached(format!("last:{}:{}:{path}", rep.id, c.id()), || git::last_commits(&repo, &c, path))?
        }
        ("GET", ["count"]) => {
            let c = commit()?;
            app.cached(format!("count:{}:{}", rep.id, c.id()), || Ok(git::count_commits(&repo, c.id())?.into()))?
        }
        ("GET", ["languages"]) => {
            let c = commit()?;
            app.cached(format!("lang:{}:{}", rep.id, c.id()), || git::languages(&repo, &c))?
        }
        ("GET", ["files"]) => {
            let mut v = vec![];
            git::walk_files(&commit()?.tree()?, |p, _| {
                v.push(p.to_string());
                v.len() < 50000
            })?;
            v.into()
        }
        ("GET", ["blob"]) => {
            let c = commit()?;
            let (blob, mode) = find_blob(&repo, &c, q("path"))?;
            let b = blob.content();
            let bin = git::is_binary(b);
            let big = b.len() > 2_000_000;
            let text = (!bin && !big).then(|| git::lossy(b));
            let name = q("path").rsplit('/').next().unwrap_or("").to_lowercase();
            let html = text.as_ref().filter(|_| name.ends_with(".md") || name.ends_with(".markdown")).map(|t| md::render(t, false));
            let last = git::commits(&repo, &c, q("path"), "", 0, 1)?["commits"][0].clone();
            let ext = name.rsplit('.').next().unwrap_or("");
            json!({"oid": blob.id().to_string(), "size": b.len(), "binary": bin, "large": big, "image": image_type(ext).is_some(),
                "exec": mode == 0o100755, "utf8": std::str::from_utf8(b).is_ok(), "text": text, "html": html, "last": last,
                "branch": git::branch_tip(&repo, q("ref")).is_some()})
        }
        ("GET", ["raw"]) => {
            let (blob, _) = find_blob(&repo, &commit()?, q("path"))?;
            let name = q("path").rsplit('/').next().unwrap_or("file");
            let r = blob_resp(name, blob.content().to_vec());
            return Ok(if q("download") == "1" { r.attachment(name) } else { r });
        }
        ("GET", ["archive"]) => {
            let c = commit()?;
            let name = format!("{}-{}", rep.name, q("ref").replace('/', "-"));
            return Ok(Resp::new(200, "application/zip", archive(&repo, &c, &name)?).attachment(&format!("{name}.zip")));
        }
        ("GET", ["blame"]) => git::blame(&repo, &commit()?, q("path"))?.into(),
        ("GET", ["commits"]) => git::commits(&repo, &commit()?, q("path").trim_matches('/'), q("author"), req.num("skip", 0), 30)?,
        ("GET", ["commit", oid]) => {
            let c = git::resolve(&repo, oid)?;
            let parent = c.parent(0).ok().and_then(|p| p.tree().ok());
            let mut v = git::commit_json(&c);
            v["diff"] = git::diff_trees(&repo, parent.as_ref(), Some(&c.tree()?), q("path"), q("ws") == "1")?;
            let mut on = vec![];
            for b in git::branch_names(&repo)?.into_iter().take(100) {
                if git::branch_tip(&repo, &b).is_some_and(|t| t == c.id() || repo.graph_descendant_of(t, c.id()).unwrap_or(false)) {
                    on.push(b);
                }
            }
            v["branches"] = on.into();
            v
        }
        ("GET", ["compare"]) => {
            let (b, h) = (git::resolve(&repo, q("base"))?, git::resolve(&repo, q("head"))?);
            let mut v = git::compare(&repo, &b, &h, q("path"), q("ws") == "1")?;
            v["conflicts"] = git::conflicts(&repo, &b, &h)?.into();
            v
        }
        ("GET", ["branches"]) => {
            let def = git::branch_tip(&repo, &rep.default);
            let mut v = vec![];
            for n in git::branch_names(&repo)? {
                let Some(t) = git::branch_tip(&repo, &n) else { continue };
                let (a, b) = def.map(|d| repo.graph_ahead_behind(t, d)).transpose()?.unwrap_or((0, 0));
                let pr = app.db.maybe(
                    "SELECT number, state FROM issues WHERE repo=?1 AND kind='pull' AND head=?2 ORDER BY number DESC LIMIT 1", params![rep.id, n])?;
                v.push(json!({"name": n, "commit": git::commit_json(&repo.find_commit(t)?), "ahead": a, "behind": b, "default": n == rep.default, "pull": pr}));
            }
            v.sort_by_key(|b| std::cmp::Reverse(b["commit"]["time"].as_i64()));
            v.into()
        }
        ("POST", ["branches"]) => {
            let b = req.json()?;
            let c = git::resolve(&repo, s(&b, "from"))?;
            let name = s(&b, "name");
            if !git2::Branch::name_is_valid(name)? {
                return fail(400, format!("“{name}” isn't a valid branch name"));
            }
            if git::branch_tip(&repo, name).is_some() {
                return fail(409, format!("A branch called “{name}” already exists"));
            }
            repo.branch(name, &c, false)?;
            app.log(rep.id, "branch", &format!("created branch {name}"), &rep.link(&format!("/tree/{}", enc(name))))?;
            json!({"ok": true})
        }
        ("PATCH", ["branches"]) => {
            let b = req.json()?;
            let (from, to) = (s(&b, "from"), s(&b, "to"));
            if !git2::Branch::name_is_valid(to)? {
                return fail(400, format!("“{to}” isn't a valid branch name"));
            }
            if git::branch_tip(&repo, to).is_some() && !from.eq_ignore_ascii_case(to) {
                return fail(409, format!("A branch called “{to}” already exists"));
            }
            repo.find_branch(from, git2::BranchType::Local)?.rename(to, false)?;
            if from == rep.default {
                app.db.exec("UPDATE repos SET default_branch=?2 WHERE id=?1", params![rep.id, to])?;
            }
            app.db.exec("UPDATE issues SET head=?3 WHERE repo=?1 AND head=?2 AND state='open'", params![rep.id, from, to])?;
            app.db.exec("UPDATE issues SET base=?3 WHERE repo=?1 AND base=?2 AND state='open'", params![rep.id, from, to])?;
            json!({"ok": true})
        }
        ("DELETE", ["branches"]) => {
            let n = q("name");
            if n == rep.default {
                return fail(400, "The default branch can't be deleted");
            }
            let mut b = repo.find_branch(n, git2::BranchType::Local)?;
            if b.is_head() {
                return fail(409, format!("“{n}” is checked out in your folder right now. Switch branches in the Changes tab first."));
            }
            // Unmerged work deserves a second look; the UI asks, then sends force.
            if q("force") != "1" {
                let tip = b.get().peel_to_commit()?.id();
                let def = git::branch_tip(&repo, &rep.default);
                if !def.is_some_and(|d| d == tip || repo.graph_descendant_of(d, tip).unwrap_or(false)) {
                    return fail_code(409, "unmerged", format!("“{n}” has commits that aren't in {}. Delete it anyway?", rep.default));
                }
            }
            b.delete()?;
            json!({"ok": true})
        }
        ("GET", ["tags"]) => {
            let mut v = vec![];
            for r in repo.references_glob("refs/tags/*")? {
                let r = r?;
                if let Ok(c) = r.peel_to_commit() {
                    let n = git::lossy(r.name_bytes());
                    v.push(json!({"name": n.trim_start_matches("refs/tags/"), "commit": git::commit_json(&c)}));
                }
            }
            v.sort_by_key(|b| std::cmp::Reverse(b["commit"]["time"].as_i64()));
            v.into()
        }
        ("POST", ["tags"]) => {
            let b = req.json()?;
            make_tag(app, &repo, s(&b, "name"), s(&b, "target"), s(&b, "message"))?;
            json!({"ok": true})
        }
        ("DELETE", ["tags"]) => {
            repo.find_reference(&format!("refs/tags/{}", q("name")))?.delete()?;
            json!({"ok": true})
        }
        ("POST", ["files"]) => put_files(app, &rep, &repo, &req.json()?)?,
        ("GET", ["status"]) => git::status(&repo)?,
        ("GET", ["wdiff"]) => git::worktree_diff(&repo, q("path"))?,
        ("POST", ["commit"]) => {
            let b = req.json()?;
            let msg = message(&b)?;
            let paths: Vec<String> = b["paths"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
            if paths.is_empty() {
                return fail(400, "Choose at least one file to commit");
            }
            let o = git::worktree_commit(&repo, &app.sig()?, &msg, &paths)?;
            app.touch(rep.id)?;
            json!({"oid": o.to_string()})
        }
        ("POST", ["checkout"]) => {
            git::switch(&repo, s(&req.json()?, "branch"))?;
            json!({"ok": true})
        }
        ("POST", ["fork"]) => fork(app, &rep, s(&req.json()?, "name"))?,
        ("POST", ["open"]) => {
            crate::open_folder(Path::new(&rep.path), s(&req.json()?, "what"))?;
            json!({"ok": true})
        }
        ("GET", ["insights"]) => stats::insights(app, &rep, &repo)?,
        _ => return fail(404, "No such page"),
    };
    Ok(Resp::json(v))
}

/// Percent-encode one URL segment.
pub fn enc(x: &str) -> String {
    x.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn message(b: &Value) -> R<String> {
    let t = s(b, "message");
    if t.is_empty() {
        return fail(400, "Please write a commit message");
    }
    let d = s(b, "details");
    Ok(if d.is_empty() { t.into() } else { format!("{t}\n\n{d}") })
}

fn find_blob<'a>(repo: &'a Repository, c: &git2::Commit, path: &str) -> R<(git2::Blob<'a>, i32)> {
    match git::at(c, path) {
        Some((o, m)) => match repo.find_blob(o) {
            Ok(b) => Ok((b, m)),
            Err(_) => fail_code(400, "not_file", "That's a folder, not a file"),
        },
        None => fail(404, format!("“{path}” doesn't exist here")),
    }
}

fn image_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// Files from repositories are untrusted: images render, all else is plain text or a download,
/// and the sandbox policy keeps scripts inside an SVG from running.
fn blob_resp(name: &str, b: Vec<u8>) -> Resp {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    let t = image_type(&ext).unwrap_or(if git::is_binary(&b) { "application/octet-stream" } else { "text/plain; charset=utf-8" });
    Resp::new(200, t, b).header("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; sandbox")
}

fn archive(repo: &Repository, c: &git2::Commit, root: &str) -> R<Vec<u8>> {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let mut err = None;
    git::walk_files(&c.tree()?, |p, e| {
        let o = zip::write::SimpleFileOptions::default().unix_permissions(if e.filemode() == 0o100755 { 0o755 } else { 0o644 });
        let r = (|| -> R<()> {
            let b = repo.find_blob(e.id())?;
            z.start_file(format!("{root}/{p}"), o.large_file(b.size() > u32::MAX as usize))?;
            Ok(z.write_all(b.content())?)
        })();
        err = r.err();
        err.is_none()
    })?;
    match err {
        Some(e) => Err(e),
        None => Ok(z.finish()?.into_inner()),
    }
}

/// In the native window downloads go through a Save dialog.
fn save(app: &App, url: &str) -> R<Resp> {
    let inner = Req::new("GET", url, vec![]);
    let name = inner.q.get("name").cloned();
    let r = app.handle(inner);
    if r.status != 200 {
        return Ok(r);
    }
    let name = name
        .or_else(|| r.headers.iter().find(|h| h.0 == "Content-Disposition").and_then(|h| h.1.split('"').nth(1).map(String::from)))
        .unwrap_or("download".into());
    let to = crate::save_dialog(&name);
    if let Some(t) = &to {
        std::fs::write(t, r.body)?;
    }
    Ok(Resp::json(json!({"path": to.map(|t| t.to_string_lossy().into_owned())})))
}

fn list_repos(app: &App) -> R<Value> {
    let mut v = app.db.rows(
        "SELECT r.*, (SELECT COUNT(*) FROM issues i WHERE i.repo=r.id AND kind='issue' AND state='open') issues,
          (SELECT COUNT(*) FROM issues i WHERE i.repo=r.id AND kind='pull' AND state='open') pulls
         FROM repos r ORDER BY pinned DESC, updated DESC", &[])?;
    for r in &mut v {
        let rep = Rep::from(r.clone());
        match Repository::open(&rep.path) {
            Ok(g) => {
                if let Some(tip) = git::branch_tip(&g, &rep.default) {
                    let c = g.find_commit(tip)?;
                    r["last_commit"] = c.time().seconds().into();
                    let st = remote::info(&g, &rep.default);
                    r["remote"] = (!st.is_null()).then(|| json!({"ahead": st["ahead"], "behind": st["behind"]})).into();
                    r["languages"] = app.cached(format!("lang:{}:{tip}", rep.id), || git::languages(&g, &c)).unwrap_or(json!([]));
                }
            }
            Err(_) => r["missing"] = true.into(),
        }
    }
    Ok(v.into())
}

pub fn valid_name(app: &App, n: &str, except: i64) -> R<()> {
    if n.is_empty() || n.len() > 100 || !n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) || n.chars().all(|c| c == '.') || n.ends_with('.') {
        return fail(400, "Repository names can use letters, numbers, dashes, dots and underscores");
    }
    let stem = n.split('.').next().unwrap_or("").to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "IMPORT", "SCAN"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if reserved {
        return fail(400, format!("“{n}” is a reserved name. Please pick another."));
    }
    if app.db.count("SELECT COUNT(*) FROM repos WHERE name=?1 AND id<>?2", params![n, except])? > 0 {
        return fail(409, format!("You already have a repository called “{n}”"));
    }
    Ok(())
}

pub fn new_folder(app: &App, name: &str) -> R<PathBuf> {
    let dir = Path::new(&app.db.setting("repos_dir")).join(name);
    if dir.exists() && std::fs::read_dir(&dir).map_or(true, |mut d| d.next().is_some()) {
        return fail(409, format!("The folder {} already has something in it. Import it instead, or pick another name.", dir.display()));
    }
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn init(path: &Path, branch: &str) -> R<Repository> {
    let mut o = git2::RepositoryInitOptions::new();
    o.initial_head(branch)?.external_template(false);
    let r = Repository::init_opts(path, &o)?;
    // Lets `git push` into this folder update its files, instead of being refused.
    r.config()?.open_level(git2::ConfigLevel::Local)?.set_str("receive.denyCurrentBranch", "updateInstead")?;
    Ok(r)
}

pub fn register(app: &App, name: &str, path: &str, desc: &str, repo: &Repository, linked: bool, fork_of: Option<&str>) -> R<Rep> {
    let def = git::guess_default(repo);
    let tip = git::branch_tip(repo, &def).map(|o| o.to_string()).unwrap_or_default();
    let t = now();
    let id = app.db.insert(
        "INSERT INTO repos(name,path,description,default_branch,last_tip,linked,fork_of,created,updated) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8)",
        params![name, path, desc, def, tip, linked, fork_of, t])?;
    for (n, c, d) in social::LABELS {
        app.db.exec("INSERT INTO labels(repo,name,color,description) VALUES(?1,?2,?3,?4)", params![id, n, c, d])?;
    }
    app.repo(name)
}

fn default_branch(app: &App) -> String {
    let b = app.db.setting("default_branch");
    if git2::Branch::name_is_valid(&b).unwrap_or(false) { b } else { "main".into() }
}

fn create_repo(app: &App, b: &Value) -> R<Value> {
    let name = s(b, "name");
    valid_name(app, name, 0)?;
    let dir = new_folder(app, name)?;
    let branch = default_branch(app);
    let repo = init(&dir, &branch)?;
    let mut ch = vec![];
    let desc = s(b, "description");
    if b["readme"] == true {
        ch.push(Change::Put { path: "README.md".into(), data: format!("# {name}\n{}", if desc.is_empty() { String::new() } else { format!("\n{desc}\n") }).into() });
    }
    if let Some(t) = ignore_text(s(b, "gitignore")) {
        ch.push(Change::Put { path: ".gitignore".into(), data: t.into() });
    }
    if let Some(t) = license_filled(app, s(b, "license")) {
        ch.push(Change::Put { path: "LICENSE".into(), data: t.into() });
    }
    if !ch.is_empty() {
        git::commit_changes(&repo, &app.sig()?, &branch, &branch, "Initial commit", ch)?;
    }
    let rep = register(app, name, &dir.to_string_lossy(), desc, &repo, false, None)?;
    app.log(rep.id, "create", "created this repository", &rep.link(""))?;
    Ok(json!({"name": rep.name}))
}

/// With the year and the user's name filled in.
pub fn license_filled(app: &App, k: &str) -> Option<String> {
    let year = (1970 + now() / 31_556_952).to_string();
    Some(license_text(k)?.replace("<year>", &year).replace("<copyright holders>", &app.me()).replace("<owner>", &app.me()))
}

pub fn license_text(k: &str) -> Option<&'static str> {
    Some(match k {
        "MIT" => include_str!("../assets/licenses/MIT.txt"),
        "Apache-2.0" => include_str!("../assets/licenses/Apache-2.0.txt"),
        "GPL-3.0" => include_str!("../assets/licenses/GPL-3.0.txt"),
        "BSD-3-Clause" => include_str!("../assets/licenses/BSD-3-Clause.txt"),
        "MPL-2.0" => include_str!("../assets/licenses/MPL-2.0.txt"),
        "Unlicense" => include_str!("../assets/licenses/Unlicense.txt"),
        _ => return None,
    })
}

fn ignore_text(k: &str) -> Option<&'static str> {
    Some(match k {
        "Node" => "node_modules/\ndist/\nbuild/\ncoverage/\n*.log\n.env\n.env.*\n!.env.example\n.cache/\n",
        "Python" => "__pycache__/\n*.py[cod]\n.venv/\nvenv/\n.env\nbuild/\ndist/\n*.egg-info/\n.pytest_cache/\n.mypy_cache/\n.ipynb_checkpoints/\n",
        "Rust" => "target/\n**/*.rs.bk\n*.pdb\n",
        "Go" => "bin/\n*.exe\n*.test\n*.out\nvendor/\ngo.work\n.env\n",
        "C++" => "build/\nout/\ncmake-build-*/\n*.o\n*.obj\n*.a\n*.lib\n*.so\n*.dll\n*.exe\n*.pdb\nCMakeCache.txt\nCMakeFiles/\n",
        "Java" => "*.class\n*.jar\n*.war\ntarget/\nbuild/\n.gradle/\n!gradle/wrapper/gradle-wrapper.jar\nhs_err_pid*\n",
        "VisualStudio" => ".vs/\n[Bb]in/\n[Oo]bj/\n[Dd]ebug/\n[Rr]elease/\n*.user\n*.suo\npackages/\nTestResults/\n*.nupkg\n",
        "Unity" => "/[Ll]ibrary/\n/[Tt]emp/\n/[Oo]bj/\n/[Bb]uild/\n/[Bb]uilds/\n/[Ll]ogs/\n/[Uu]ser[Ss]ettings/\n*.csproj\n*.sln\n*.pidb\n",
        "Godot" => ".godot/\n.import/\nexport.cfg\nexport_credentials.cfg\n*.translation\n",
        _ => return None,
    })
}

/// Paths as Windows people expect to see them.
pub fn tidy(p: &Path) -> String {
    let t = p.to_string_lossy().into_owned();
    let t = if cfg!(windows) { t.replace('/', "\\") } else { t };
    let u = t.trim_end_matches(['/', '\\']);
    if u.is_empty() || u.ends_with(':') { t } else { u.to_string() }
}

/// The repository that lives in this folder, if it's been added.
pub fn at_path(app: &App, root: &Path) -> R<Option<String>> {
    let root = tidy(root);
    Ok(app.db.rows("SELECT name, path FROM repos", &[])?.into_iter().find(|r| {
        let p = s(r, "path");
        p == root || (cfg!(windows) && p.to_lowercase() == root.to_lowercase())
    }).map(|r| s(&r, "name").to_string()))
}

pub fn import(app: &App, b: &Value) -> R<Value> {
    let path = Path::new(s(b, "path").trim_matches('"'));
    if !path.is_absolute() || !path.is_dir() {
        return fail(400, "That folder doesn't exist. Please give its full path.");
    }
    let repo = match Repository::open(path) {
        Ok(r) => r,
        Err(_) if b["init"] == true => init(path, &default_branch(app))?,
        Err(_) => return fail_code(422, "not_repo", "This folder isn't a git repository yet"),
    };
    let root = tidy(repo.workdir().unwrap_or(repo.path()));
    if let Some(n) = at_path(app, Path::new(&root))? {
        return fail(409, format!("That folder is already here as “{n}”"));
    }
    let mut name = s(b, "name").to_string();
    if name.is_empty() {
        let raw = Path::new(&root).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let raw = raw.strip_suffix(".git").unwrap_or(&raw);
        let base: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
        let base = match base.trim_matches(['-', '.']) { "" => "repo", b => b }.to_string();
        name = base.clone();
        let mut i = 2;
        while valid_name(app, &name, 0).is_err() && i < 100 {
            name = format!("{base}-{i}");
            i += 1;
        }
    }
    valid_name(app, &name, 0)?;
    let rep = register(app, &name, &root, s(b, "description"), &repo, true, None)?;
    app.log(rep.id, "import", "added this repository", &rep.link(""))?;
    Ok(json!({"name": rep.name}))
}

fn scan(app: &App, root: &str) -> R<Value> {
    let root = Path::new(root.trim_matches('"'));
    if !root.is_absolute() || !root.is_dir() {
        return fail(400, "That folder doesn't exist. Please give its full path.");
    }
    let known: Vec<String> = app.db.rows("SELECT path FROM repos", &[])?.iter().map(|r| s(r, "path").to_lowercase()).collect();
    let start = Instant::now();
    let mut stack = vec![(root.to_path_buf(), 0)];
    let mut found = vec![];
    let mut partial = false;
    while let Some((dir, depth)) = stack.pop() {
        if start.elapsed() > Duration::from_secs(20) || found.len() >= 500 {
            partial = true;
            break;
        }
        let bare = dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir();
        if bare || dir.join(".git").exists() {
            let p = tidy(&dir);
            found.push(json!({"path": p, "name": dir.file_name().map(|n| n.to_string_lossy().into_owned()), "known": known.contains(&p.to_lowercase())}));
            continue;
        }
        if depth >= 7 {
            continue;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            let skip = n.starts_with(['.', '$']) || matches!(n.as_str(), "node_modules" | "appdata" | "windows" | "program files" | "program files (x86)" | "programdata" | "target");
            if !skip && e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push((e.path(), depth + 1));
            }
        }
    }
    found.sort_by_key(|f| s(f, "path").to_lowercase());
    Ok(json!({"found": found, "partial": partial}))
}

fn detail(app: &App, rep: Rep) -> R<Value> {
    let mut v = rep.row.clone();
    let rid = rep.id;
    let cnt = |k: &str| app.db.count("SELECT COUNT(*) FROM issues WHERE repo=?1 AND kind=?2 AND state='open'", params![rid, k]);
    v["issues"] = cnt("issue")?.into();
    v["pulls"] = cnt("pull")?.into();
    let repo = match Repository::open(&rep.path) {
        Ok(r) => r,
        Err(e) => {
            v["missing"] = e.message().into();
            return Ok(v);
        }
    };
    let rep = fix_default(app, rep, &repo)?;
    social::sync(app, &rep, &repo)?;
    v["issues"] = cnt("issue")?.into();
    v["pulls"] = cnt("pull")?.into();
    v["default_branch"] = rep.default.clone().into();
    v["branches"] = git::branch_names(&repo)?.into();
    let mut tags: Vec<String> = repo.tag_names(None)?.iter_bytes().map(git::lossy).collect();
    tags.reverse();
    v["tags"] = tags.into();
    v["empty"] = git::branch_names(&repo)?.is_empty().into();
    v["bare"] = repo.is_bare().into();
    v["head"] = git::head_branch(&repo).into();
    v["remote"] = remote::info(&repo, &rep.default);
    v["checks"] = actions::checks(app, rep.id)?;
    v["release"] = app.db.maybe("SELECT tag, title, created FROM releases WHERE repo=?1 ORDER BY created DESC, id DESC LIMIT 1", params![rep.id])?.into();
    v["releases"] = app.db.count("SELECT COUNT(*) FROM releases WHERE repo=?1", params![rep.id])?.into();
    v["forks"] = app.db.count("SELECT COUNT(*) FROM repos WHERE fork_of=?1", params![rep.name])?.into();
    Ok(v)
}

/// The default branch can vanish or be renamed from the command line; pick a sensible new one.
fn fix_default(app: &App, mut rep: Rep, repo: &Repository) -> R<Rep> {
    if git::branch_tip(repo, &rep.default).is_none() {
        let g = git::guess_default(repo);
        if g != rep.default {
            app.db.exec("UPDATE repos SET default_branch=?2, last_tip='' WHERE id=?1", params![rep.id, g])?;
            rep = app.repo(&rep.name)?;
        }
    }
    Ok(rep)
}

fn patch_repo(app: &App, rep: Rep, b: &Value) -> R<Value> {
    let mut name = rep.name.clone();
    if let Some(n) = b["name"].as_str().map(str::trim).filter(|n| *n != rep.name) {
        valid_name(app, n, rep.id)?;
        app.db.exec("UPDATE repos SET name=?2 WHERE id=?1", params![rep.id, n])?;
        app.db.exec("UPDATE repos SET fork_of=?2 WHERE fork_of=?1", params![rep.name, n])?;
        app.db.exec("UPDATE activity SET link=replace(link||'/', ?2, ?3) WHERE repo=?1", params![rep.id, format!("#/r/{}/", rep.name), format!("#/r/{n}/")])?;
        name = n.into();
    }
    if let Some(d) = b["description"].as_str() {
        app.db.exec("UPDATE repos SET description=?2 WHERE id=?1", params![rep.id, d.trim()])?;
    }
    if let Some(t) = b["topics"].as_str() {
        let mut t: Vec<String> = t.to_lowercase().split([',', ' ']).filter(|x| !x.is_empty()).map(|x| x.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect()).collect();
        t.dedup();
        app.db.exec("UPDATE repos SET topics=?2 WHERE id=?1", params![rep.id, t.join(" ")])?;
    }
    for k in ["starred", "pinned", "archived"] {
        if let Some(x) = b[k].as_bool() {
            app.db.exec(&format!("UPDATE repos SET {k}=?2 WHERE id=?1"), params![rep.id, x])?;
        }
    }
    if let Some(d) = b["default_branch"].as_str() {
        let Some(tip) = git::branch_tip(&rep.open()?, d) else { return fail(404, format!("There's no branch called “{d}”")) };
        app.db.exec("UPDATE repos SET default_branch=?2, last_tip=?3 WHERE id=?1", params![rep.id, d, tip.to_string()])?;
    }
    if let Some(p) = b["path"].as_str() {
        let Ok(r) = Repository::open(p.trim().trim_matches('"')) else { return fail(400, "There's no git repository in that folder") };
        app.db.exec("UPDATE repos SET path=?2 WHERE id=?1", params![rep.id, tidy(r.workdir().unwrap_or(r.path()))])?;
    }
    Ok(json!({"name": name}))
}

fn delete_repo(app: &App, rep: Rep, files: bool) -> R<Value> {
    if files && Path::new(&rep.path).exists() {
        // Goes to the Recycle Bin, so a mistake can be undone.
        if let Err(e) = trash::delete(&rep.path) {
            return fail(500, format!("Couldn't move the folder to the Recycle Bin, so nothing was removed: {e}"));
        }
    }
    let assets = app.db.rows("SELECT a.id FROM assets a JOIN releases r ON r.id=a.release WHERE r.repo=?1", params![rep.id])?;
    app.db.exec("DELETE FROM repos WHERE id=?1", params![rep.id])?;
    for a in assets {
        let _ = std::fs::remove_file(app.data.join("files").join(format!("asset-{}", a["id"])));
    }
    Ok(json!({"ok": true}))
}

fn fork(app: &App, rep: &Rep, name: &str) -> R<Value> {
    valid_name(app, name, 0)?;
    let dir = new_folder(app, name)?;
    let repo = git::fork(&rep.path, &dir)?;
    repo.config()?.open_level(git2::ConfigLevel::Local)?.set_str("receive.denyCurrentBranch", "updateInstead")?;
    let f = register(app, name, &dir.to_string_lossy(), s(&rep.row, "description"), &repo, false, Some(&rep.name))?;
    app.log(f.id, "fork", &format!("forked this from {}", rep.name), &f.link(""))?;
    Ok(json!({"name": f.name}))
}

pub fn make_tag(app: &App, repo: &Repository, name: &str, target: &str, msg: &str) -> R<()> {
    if !git2::Reference::is_valid_name(&format!("refs/tags/{name}")) || name.is_empty() || name.starts_with('-') {
        return fail(400, format!("“{name}” isn't a valid tag name"));
    }
    if repo.find_reference(&format!("refs/tags/{name}")).is_ok() {
        return fail(409, format!("A tag called “{name}” already exists"));
    }
    let c = git::resolve(repo, target)?;
    if msg.is_empty() {
        repo.tag_lightweight(name, c.as_object(), false)?;
    } else {
        repo.tag(name, c.as_object(), &app.sig()?, msg, false)?;
    }
    Ok(())
}

fn put_files(app: &App, rep: &Rep, repo: &Repository, b: &Value) -> R<Value> {
    let from = if s(b, "branch").is_empty() { &rep.default } else { s(b, "branch") };
    let to = if s(b, "new_branch").is_empty() { from } else { s(b, "new_branch") };
    let tip = git::branch_tip(repo, from).map(|o| repo.find_commit(o)).transpose()?;
    let mut ch = vec![];
    for c in b["changes"].as_array().into_iter().flatten() {
        let path = c["path"].as_str().unwrap_or("").to_string();
        match s(c, "op") {
            "put" => {
                let data = match c["text"].as_str() {
                    Some(t) => t.as_bytes().to_vec(),
                    None => base64::engine::general_purpose::STANDARD.decode(s(c, "base64"))?,
                };
                let now_at = tip.as_ref().and_then(|t| git::at(t, &path)).map(|x| x.0);
                if c["create"] == true && now_at.is_some() {
                    return fail(409, format!("“{path}” already exists"));
                }
                if let Some(o) = c["base_oid"].as_str() {
                    if now_at != Oid::from_str(o).ok() {
                        return fail_code(409, "stale", "This file changed while you were editing. Copy your text, reload, and try again.");
                    }
                }
                ch.push(Change::Put { path, data });
            }
            "delete" => ch.push(Change::Delete { path }),
            "move" => ch.push(Change::Move { from: s(c, "from").into(), to: path }),
            _ => return fail(400, "Unknown change"),
        }
    }
    let oid = git::commit_changes(repo, &app.sig()?, from, to, &message(b)?, ch)?;
    app.touch(rep.id)?;
    Ok(json!({"oid": oid.to_string(), "branch": to}))
}
