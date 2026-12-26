//! Backup to one .zip file, and restore from it.
//!
//! A backup holds a snapshot of the database, attached files, and for every repository its git
//! data plus uncommitted files. Restoring only ever adds: whatever is already here stays as it is.
use crate::{
    api::{self, now, App, Rep},
    git,
    http::*,
    jobs::{self, Job},

};
use git2::{build::CheckoutBuilder, Repository, StatusOptions};
use rusqlite::{params, types::Value as Sql, Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const FORMAT: i64 = 1;

/* ---------- making one ---------- */

fn folder(app: &App) -> PathBuf {
    let d = app.db.setting("backup_dir");
    if d.is_empty() {
        let r = PathBuf::from(app.db.setting("repos_dir"));
        return r.with_file_name(format!("{} Backups", r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("LocalHub".into())));
    }
    d.into()
}

/// 2026-12-26-093005, in UTC, so names sort by age.
fn stamp(t: i64) -> String {
    let (days, sec) = (t.div_euclid(86400) + 719468, t.rem_euclid(86400));
    let era = days.div_euclid(146097);
    let doe = days - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y}-{m:02}-{d:02}-{:02}{:02}{:02}", sec / 3600, sec / 60 % 60, sec % 60)
}

pub fn status(app: &App) -> R<Value> {
    let dir = folder(app);
    let mut list: Vec<Value> = fs::read_dir(&dir).into_iter().flatten().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("LocalHub-") && e.path().extension().is_some_and(|x| x == "zip"))
        .map(|e| {
            let m = e.metadata().ok();
            let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
            json!({"path": e.path().to_string_lossy(), "name": e.file_name().to_string_lossy(), "size": m.map(|m| m.len()), "created": t})
        }).collect();
    list.sort_by_key(|x| std::cmp::Reverse(x["created"].as_u64()));
    Ok(json!({"dir": dir.to_string_lossy(), "every": app.db.setting("backup_every"), "keep": keep(app), "list": list, "error": app.db.setting("backup_error")}))
}

fn keep(app: &App) -> usize {
    app.db.setting("backup_keep").parse().unwrap_or(5)
}

pub fn configure(app: &App, b: &Value) -> R<Value> {
    let dir = PathBuf::from(s(b, "dir").trim_matches('"'));
    if !dir.is_absolute() {
        return fail(400, "Please give the full path of the backup folder");
    }
    // The folder may not exist yet, so look from the closest one that does.
    let near = dir.ancestors().find(|p| p.is_dir()).unwrap_or(&dir);
    if Repository::discover(near).is_ok() || dir.starts_with(&app.data) {
        return fail(400, "Pick a folder that isn't inside a repository or LocalHub's own data folder");
    }
    if let Err(e) = fs::create_dir_all(&dir) {
        return fail(400, format!("Can't use {}: {e}", dir.display()));
    }
    let every = s(b, "every");
    if !matches!(every, "" | "1" | "7") {
        return fail(400, "Unknown schedule");
    }
    let n = b["keep"].as_i64().or(s(b, "keep").parse().ok()).unwrap_or(5).clamp(1, 100);
    app.db.set_setting("backup_dir", &dir.to_string_lossy())?;
    app.db.set_setting("backup_every", every)?;
    app.db.set_setting("backup_keep", &n.to_string())?;
    Ok(json!({"ok": true}))
}

pub fn start(app: &App, auto: bool) -> R<Value> {
    jobs::start(app, if auto { "Scheduled backup" } else { "Backup" }, move |app, job| {
        let r = make(app, job, auto);
        if auto {
            let _ = app.db.set_setting("backup_error", r.as_ref().err().filter(|e| e.code != "cancelled").map(|e| e.msg.as_str()).unwrap_or(""));
        }
        r
    })
}

/// Backups by the clock, while LocalHub is open.
pub fn schedule(app: Arc<App>) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        loop {
            let every: i64 = app.db.setting("backup_every").parse().unwrap_or(0);
            let last: i64 = app.db.setting("backup_last").parse().unwrap_or(0);
            if every > 0 && now() - last >= every * 86400 {
                // Set first: if one fails, the next try is tomorrow or next week, not in ten minutes.
                let _ = app.db.set_setting("backup_last", &now().to_string());
                let _ = start(&app, true);
            }
            std::thread::sleep(Duration::from_secs(600));
        }
    });
}

fn make(app: &App, job: &Job, auto: bool) -> R<Value> {
    let dir = folder(app);
    fs::create_dir_all(&dir)?;
    let to = dir.join(format!("LocalHub-{}-{}.zip", if auto { "auto" } else { "backup" }, stamp(now())));
    // Unfinished files never look like backups.
    let part = to.with_extension("partial");
    let snap = app.data.join(format!("backup-{}.db", std::process::id()));
    let _ = fs::remove_file(&snap);
    let r = write(app, job, &part, &snap, &dir);
    let _ = fs::remove_file(&snap);
    let skipped = match r {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_file(&part);
            return Err(e);
        }
    };
    fs::rename(&part, &to)?;
    if auto {
        // Only scheduled backups are thinned out. Ones made by hand are never touched.
        let mut old: Vec<PathBuf> = fs::read_dir(&dir)?.flatten().map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("LocalHub-auto-")) && p.extension().is_some_and(|x| x == "zip")).collect();
        old.sort();
        let extra = old.len().saturating_sub(keep(app));
        old.iter().take(extra).for_each(|p| drop(fs::remove_file(p)));
    }
    let size = fs::metadata(&to)?.len();
    Ok(json!({"path": to.to_string_lossy(), "size": size, "text": format!("Saved {}{}", to.display(), if skipped > 0 { format!(". {skipped} repositories couldn't be included") } else { String::new() })}))
}

struct Out<'a> {
    z: ZipWriter<File>,
    job: &'a Job,
}

impl Out<'_> {
    fn bytes(&mut self, name: &str, b: &[u8]) -> R<()> {
        self.z.start_file(name, SimpleFileOptions::default())?;
        Ok(self.z.write_all(b)?)
    }
    /// `packed`: git objects are compressed already, so just store them.
    fn file(&mut self, name: &str, from: &Path, packed: bool) -> R<()> {
        self.job.check()?;
        // Trouble reading one file is that file's problem; trouble writing is the backup's.
        let unreadable = |e: io::Error| Fail { status: 500, msg: format!("Couldn't read {}: {e}", from.display()), code: "skip" };
        let mut f = File::open(from).map_err(unreadable)?;
        let o = SimpleFileOptions::default().large_file(f.metadata()?.len() > u32::MAX as u64 / 2)
            .compression_method(if packed { CompressionMethod::Stored } else { CompressionMethod::Deflated });
        self.z.start_file(name, o)?;
        let mut buf = vec![0u8; 1 << 17];
        loop {
            match f.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => self.z.write_all(&buf[..n])?,
                Err(e) => {
                    self.z.abort_file()?;
                    return Err(unreadable(e));
                }
            }
        }
    }
    fn tree(&mut self, name: &str, from: &Path, packed: bool, skip: &dyn Fn(&str) -> bool) -> R<()> {
        for e in fs::read_dir(from)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if skip(&n) {
                continue;
            }
            let (p, t) = (e.path(), e.file_type()?);
            if t.is_dir() {
                self.tree(&format!("{name}/{n}"), &p, packed, &|n| n.ends_with(".lock"))?;
            } else if t.is_file() && p.exists() {
                self.file(&format!("{name}/{n}"), &p, packed)?;
            }
        }
        Ok(())
    }
}

fn write(app: &App, job: &Job, to: &Path, snap: &Path, dir: &Path) -> R<usize> {
    job.say("Saving issues, wikis and settings");
    app.db.exec("VACUUM INTO ?1", params![snap.to_string_lossy()])?;
    let repos = app.db.rows("SELECT * FROM repos ORDER BY name", &[])?;
    let mut o = Out { z: ZipWriter::new(File::create(to)?), job };
    o.file("localhub.db", snap, false)?;
    o.tree("files", &app.data.join("files"), true, &|n| n.starts_with("download-"))?;
    let (mut listed, mut skipped) = (vec![], 0);
    for (i, r) in repos.iter().enumerate() {
        let rep = Rep::from(r.clone());
        job.progress(format!("Saving {}", rep.name), i as u64, repos.len() as u64);
        match save_repo(&mut o, &rep, dir) {
            Ok(v) => listed.push(v),
            Err(e) if e.code == "cancelled" => return Err(e),
            // Not enough disk space ends the whole backup; one unreadable repository doesn't.
            Err(e) if e.code == "skip" || e.code == "missing" => {
                job.item(&rep.name, "fail", e.msg);
                skipped += 1;
            }
            Err(e) => return Err(Fail { msg: format!("{}: {}", rep.name, e.msg), ..e }),
        }
    }
    // Written last, so a file without it is known to be incomplete.
    let m = json!({"format": FORMAT, "version": env!("CARGO_PKG_VERSION"), "created": now(), "repos": listed});
    o.bytes("manifest.json", m.to_string().as_bytes())?;
    o.z.finish()?.sync_all()?;
    Ok(skipped)
}

fn save_repo(o: &mut Out, rep: &Rep, dir: &Path) -> R<Value> {
    let repo = rep.open()?;
    if repo.is_worktree() {
        return fail_code(400, "skip", "It's a linked worktree of another repository, so it wasn't included");
    }
    let base = format!("repos/{}", rep.name);
    let git = repo.path().to_path_buf();
    // Everything that points at objects goes first and the objects last. If someone commits in
    // between, the backup has a few objects too many, never too few.
    o.tree(&format!("{base}/git"), &git, false, &|n| n == "objects" || n == "worktrees" || n.ends_with(".lock"))?;
    let mut stores = vec![git.join("objects")];
    let mut i = 0;
    while i < stores.len() {
        // Objects borrowed from another repository are copied in, so the backup stands alone.
        for l in fs::read_to_string(stores[i].join("info/alternates")).unwrap_or_default().lines().filter(|l| !l.is_empty()) {
            let p = stores[i].join(l);
            if stores.iter().all(|s| *s != p) && stores.len() < 20 {
                stores.push(p);
            }
        }
        i += 1;
    }
    for (i, st) in stores.iter().enumerate() {
        for sub in fs::read_dir(st)?.flatten().filter(|e| e.path().is_dir()) {
            let n = sub.file_name().to_string_lossy().into_owned();
            if n == "info" {
                continue;
            }
            let at = format!("{base}/git/objects/{n}");
            if i == 0 {
                o.tree(&at, &sub.path(), true, &|n| n.starts_with("tmp_") || n.ends_with(".lock"))?;
            } else {
                for f in fs::read_dir(sub.path())?.flatten().filter(|f| f.path().is_file() && !stores[0].join(&n).join(f.file_name()).exists()) {
                    // The same object can be in two borrowed stores; one copy is enough.
                    if let Err(e) = o.file(&format!("{at}/{}", f.file_name().to_string_lossy()), &f.path(), true) {
                        if !e.msg.contains("uplicate") {
                            return Err(e);
                        }
                    }
                }
            }
        }
    }
    let mut gone = vec![];
    let mut changed = 0;
    if let Some(w) = repo.workdir() {
        let mut so = StatusOptions::new();
        so.include_untracked(true).recurse_untracked_dirs(true).exclude_submodules(true);
        for e in repo.statuses(Some(&mut so))?.iter() {
            let p = git::lossy(e.path_bytes());
            let full = w.join(&p);
            if full.starts_with(dir) {
                continue;
            }
            if full.is_file() {
                match o.file(&format!("{base}/work/{p}"), &full, false) {
                    Ok(()) => changed += 1,
                    Err(e) if e.code == "skip" => o.job.item(&rep.name, "fail", e.msg),
                    Err(e) => return Err(e),
                }
            } else if !full.exists() {
                gone.push(p);
            }
        }
    }
    Ok(json!({"name": rep.name, "path": rep.path, "bare": repo.is_bare(), "changed": changed, "deleted": gone}))
}

/* ---------- restoring ---------- */

fn open(path: &str) -> R<(ZipArchive<File>, Value)> {
    let f = match File::open(path.trim_matches('"')) {
        Ok(f) => f,
        Err(e) => return fail(400, format!("Can't open that file: {e}")),
    };
    let bad = || Fail { status: 400, msg: "That isn't a complete LocalHub backup".into(), code: "error" };
    let mut z = ZipArchive::new(f).map_err(|_| bad())?;
    let mut t = String::new();
    z.by_name("manifest.json").map_err(|_| bad())?.take(50 << 20).read_to_string(&mut t)?;
    let m: Value = serde_json::from_str(&t).map_err(|_| bad())?;
    if m["format"].as_i64().unwrap_or(0) > FORMAT {
        return fail(400, "This backup was made by a newer version of LocalHub. Update first.");
    }
    Ok((z, m))
}

pub fn inspect(app: &App, path: &str) -> R<Value> {
    let (_, mut m) = open(path)?;
    for r in m["repos"].as_array_mut().into_iter().flatten() {
        r["here"] = app.repo(s(r, "name")).is_ok().into();
    }
    Ok(m)
}

pub fn restore(app: &App, b: &Value) -> R<Value> {
    let path = s(b, "path").to_string();
    let names: Vec<String> = b["repos"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    let settings = b["settings"] == true;
    let (z, m) = open(&path)?;
    jobs::start(app, "Restore", move |app, job| {
        let tmp = app.data.join(format!("restore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp)?;
        let r = unpack(app, job, z, &m, &names, settings, &tmp);
        let _ = fs::remove_dir_all(&tmp);
        r
    })
}

/// A name inside the file may only lead somewhere below the folder it's meant for.
fn inside(root: &Path, rel: &str) -> R<PathBuf> {
    let p = Path::new(rel);
    if rel.is_empty() || rel.contains(['\\', ':', '\0']) || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return fail(400, format!("The backup contains an unsafe file name: {rel}"));
    }
    Ok(root.join(p))
}

fn extract(z: &mut ZipArchive<File>, i: usize, to: &Path) -> R<()> {
    if let Some(d) = to.parent() {
        fs::create_dir_all(d)?;
    }
    let mut e = z.by_index(i)?;
    // Checks the file's CRC on the way.
    io::copy(&mut e, &mut File::create(to)?)?;
    Ok(())
}

fn unpack(app: &App, job: &Job, mut z: ZipArchive<File>, m: &Value, names: &[String], settings: bool, tmp: &Path) -> R<Value> {
    job.say("Reading the backup");
    let all: Vec<String> = (0..z.len()).map(|i| z.name_for_index(i).unwrap_or("").to_string()).collect();
    let Some(i) = all.iter().position(|n| n == "localhub.db") else { return fail(400, "The backup has no database in it") };
    extract(&mut z, i, &tmp.join("localhub.db"))?;
    let src = Connection::open_with_flags(tmp.join("localhub.db"), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    let ok: String = src.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return fail(400, "The backup's database is damaged");
    }
    // Pictures used in issues and wikis have unique names, so they can't replace anything.
    for (i, n) in all.iter().enumerate() {
        if let Some(f) = n.strip_prefix("files/").filter(|f| !f.starts_with("asset-") && !f.contains('/')) {
            let to = inside(&app.data.join("files"), f)?;
            if !to.exists() {
                extract(&mut z, i, &to)?;
            }
        }
    }
    let (mut done, mut failed) = (0, 0);
    for (k, name) in names.iter().enumerate() {
        job.check()?;
        job.progress(format!("Restoring {name}"), k as u64, names.len() as u64);
        let Some(info) = m["repos"].as_array().into_iter().flatten().find(|r| s(r, "name") == name) else { continue };
        match restore_repo(app, job, &mut z, &all, &src, info) {
            Ok(t) => {
                job.item(name, "ok", t);
                done += 1;
            }
            Err(e) if e.code == "cancelled" => return Err(e),
            Err(e) => {
                job.item(name, "fail", e.msg);
                failed += 1;
            }
        }
    }
    if settings {
        for k in ["name", "email", "bio", "theme", "default_branch"] {
            if let Ok(v) = src.query_row("SELECT value FROM settings WHERE key=?1", [k], |r| r.get::<_, String>(0)) {
                app.db.set_setting(k, &v)?;
            }
        }
    }
    Ok(json!({"text": format!("{done} restored{}", if failed > 0 { format!(", {failed} failed") } else { String::new() }), "settings": settings}))
}

fn restore_repo(app: &App, job: &Job, z: &mut ZipArchive<File>, all: &[String], src: &Connection, info: &Value) -> R<String> {
    let name = s(info, "name");
    let dir = {
        let _g = app.git_lock.lock().unwrap_or_else(|e| e.into_inner());
        api::valid_name(app, name, 0)?;
        api::new_folder(app, name)?
    };
    let r = (|| {
        let bare = info["bare"] == true;
        let git = if bare { dir.clone() } else { dir.join(".git") };
        let prefix = format!("repos/{name}/git/");
        for (i, n) in all.iter().enumerate() {
            if let Some(rel) = n.strip_prefix(&prefix) {
                job.check()?;
                extract(z, i, &inside(&git, rel)?)?;
            }
        }
        // Empty folders aren't in the file, and git insists on these.
        for d in ["refs/heads", "refs/tags", "objects/info", "objects/pack"] {
            fs::create_dir_all(git.join(d))?;
        }
        let repo = match Repository::open(&dir) {
            Ok(r) => r,
            Err(e) => return fail(500, format!("The repository in the backup can't be opened: {}", e.message())),
        };
        if !bare {
            // Keep what was staged: checking out rewrites the index, so put it back afterwards.
            let index = fs::read(git.join("index")).ok();
            if repo.head().is_ok() {
                repo.checkout_head(Some(CheckoutBuilder::new().force()))?;
            }
            if let Some(b) = index {
                fs::write(git.join("index"), b)?;
            }
            for d in info["deleted"].as_array().into_iter().flatten().filter_map(|d| d.as_str()) {
                let _ = fs::remove_file(inside(&dir, d)?);
            }
            let prefix = format!("repos/{name}/work/");
            for (i, n) in all.iter().enumerate() {
                if let Some(rel) = n.strip_prefix(&prefix) {
                    if rel.split('/').any(|c| c.eq_ignore_ascii_case(".git")) {
                        return fail(400, "The backup contains an unsafe file name");
                    }
                    extract(z, i, &inside(&dir, rel)?)?;
                }
            }
        }
        rows(app, src, name, &api::tidy(&dir))
    })();
    let assets = match r {
        Ok(a) => a,
        Err(e) => {
            // The folder was new or empty when this started.
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let mut missed = 0;
    for (old, new) in assets {
        let n = format!("files/asset-{old}");
        match all.iter().position(|x| *x == n) {
            Some(i) => extract(z, i, &app.data.join("files").join(format!("asset-{new}")))?,
            None => missed += 1,
        }
    }
    Ok(format!("Restored to {}{}", dir.display(), if missed > 0 { format!(". {missed} release files weren't in the backup") } else { String::new() }))
}

type Ids = HashMap<i64, i64>;

/// Copy a table's rows, giving each a new id and pointing it at the new ids of what it belongs to.
fn copy(src: &Connection, dst: &Connection, table: &str, filter: &str, repo: i64, links: &[(&str, &Ids)], set: &[(&str, Sql)]) -> R<Ids> {
    let cols = |c: &Connection| -> R<Vec<String>> {
        let mut st = c.prepare(&format!("PRAGMA table_info({table})"))?;
        let v = st.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    };
    let here = cols(dst)?;
    let names: Vec<String> = cols(src)?.into_iter().filter(|c| here.contains(c)).collect();
    let mut ids = Ids::new();
    if names.is_empty() {
        return Ok(ids);
    }
    let mut st = src.prepare(&format!("SELECT {} FROM {table} WHERE {filter}", names.join(",")))?;
    let mut rows = st.query([repo])?;
    let ins = names.iter().filter(|n| *n != "id").cloned().collect::<Vec<_>>();
    let sql = format!("INSERT INTO {table}({}) VALUES({})", ins.join(","), (1..=ins.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(","));
    'row: while let Some(r) = rows.next()? {
        let (mut old, mut vals) = (0, vec![]);
        for (i, n) in names.iter().enumerate() {
            let mut v: Sql = r.get(i)?;
            if n == "id" {
                old = r.get(i)?;
                continue;
            }
            if let Some((_, map)) = links.iter().find(|l| l.0 == n) {
                if let Sql::Integer(x) = v {
                    match map.get(&x) {
                        Some(y) => v = Sql::Integer(*y),
                        None => continue 'row,
                    }
                }
            }
            if let Some((_, x)) = set.iter().find(|x| x.0 == n) {
                v = x.clone();
            }
            vals.push(v);
        }
        dst.execute(&sql, rusqlite::params_from_iter(vals))?;
        ids.insert(old, dst.last_insert_rowid());
    }
    Ok(ids)
}

/// Everything LocalHub knows about one repository, in a single transaction.
fn rows(app: &App, src: &Connection, name: &str, path: &str) -> R<Vec<(i64, i64)>> {
    let id: i64 = src.query_row("SELECT id FROM repos WHERE name=?1", [name], |r| r.get(0))?;
    app.db.transaction(|dst| {
        let own = "repo=?1";
        let of = |t: &str, c: &str| format!("{c} IN (SELECT id FROM {t} WHERE repo=?1)");
        let repo = copy(src, dst, "repos", "id=?1", id, &[], &[("path", Sql::Text(path.into())), ("linked", Sql::Integer(0))])?;
        let r = ("repo", &repo);
        let labels = copy(src, dst, "labels", own, id, &[r], &[])?;
        let miles = copy(src, dst, "milestones", own, id, &[r], &[])?;
        let issues = copy(src, dst, "issues", own, id, &[r, ("milestone", &miles)], &[])?;
        copy(src, dst, "issue_labels", &of("issues", "issue"), id, &[("issue", &issues), ("label", &labels)], &[])?;
        copy(src, dst, "comments", &of("issues", "issue"), id, &[("issue", &issues)], &[])?;
        let rels = copy(src, dst, "releases", own, id, &[r], &[])?;
        let assets = copy(src, dst, "assets", &of("releases", "release"), id, &[("release", &rels)], &[])?;
        let wiki = copy(src, dst, "wiki", own, id, &[r], &[])?;
        copy(src, dst, "wiki_revs", &of("wiki", "page"), id, &[("page", &wiki)], &[])?;
        let cols = copy(src, dst, "columns", own, id, &[r], &[])?;
        copy(src, dst, "cards", &of("columns", "col"), id, &[("col", &cols), ("issue", &issues)], &[])?;
        copy(src, dst, "activity", own, id, &[r], &[])?;
        // Actions come back switched off: a backup file shouldn't be able to start programs.
        copy(src, dst, "actions", own, id, &[r], &[("enabled", Sql::Integer(0))])?;
        Ok(assets.into_iter().collect())
    })
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stamps_and_paths() {
        assert_eq!(stamp(1709210096), "2024-02-29-123456");
        assert_eq!(stamp(1798277962), "2026-12-26-093922");
        let r = Path::new("/r");
        assert!(inside(r, "a/b.txt").is_ok());
        for bad in ["../x", "a/../../x", "/etc/x", "C:/x", "a\\..\\x", ""] {
            assert!(inside(r, bad).is_err(), "{bad}");
        }
    }
}
