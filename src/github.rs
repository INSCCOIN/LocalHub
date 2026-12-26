//! Bring repositories over from GitHub: code, issues, pull requests, labels, milestones, releases.
//! Read-only towards GitHub, and only adds here: numbers that already exist are left alone.
use crate::{
    api::{self, now, App, Rep},
    git,
    http::*,
    jobs::{self, Job},
    net, remote,
    social::num,
};
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn base() -> String {
    // For tests, and only ever this computer.
    match std::env::var("LOCALHUB_GITHUB_API") {
        Ok(u) if net::split(&u).is_some_and(|x| net::is_loopback(x.1)) => u,
        _ => "https://api.github.com".into(),
    }
}

fn call(token: Option<&str>, path: &str) -> R<Value> {
    let url = if path.starts_with("http") { path.to_string() } else { format!("{}{path}", base()) };
    let mut rq = net::agent(60, url.starts_with("https://")).get(&url).header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(t) = token {
        rq = rq.header("Authorization", format!("Bearer {t}"));
    }
    let mut r = match rq.call() {
        Ok(r) => r,
        Err(e) => return fail(502, format!("Couldn't reach GitHub: {e}")),
    };
    let st = r.status().as_u16();
    let head = |k: &str| r.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let (left, reset) = (head("x-ratelimit-remaining"), head("x-ratelimit-reset"));
    let raw = r.body_mut().with_config().limit(64 << 20).read_to_vec()?;
    let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    match st {
        200..=299 => Ok(body),
        401 => fail_code(401, "auth", "GitHub didn't accept the token. It may have expired."),
        403 | 429 if st == 429 || left == "0" || s(&body, "message").contains("rate limit") => {
            let mins = reset.parse::<i64>().map(|r| ((r - now()) / 60 + 1).max(1)).unwrap_or(60);
            fail_code(429, "limit", format!("GitHub's hourly limit is used up. Try again in {mins} minute{}.", if mins == 1 { "" } else { "s" }))
        }
        404 | 410 => fail(404, "GitHub says that doesn't exist, or the token can't see it"),
        _ => fail(502, format!("GitHub answered {st}: {}", s(&body, "message"))),
    }
}

/// Every page of a list.
fn pages(job: Option<&Job>, token: Option<&str>, path: &str) -> R<Vec<Value>> {
    let mut out = vec![];
    for page in 1..=1000 {
        if let Some(j) = job {
            j.check()?;
        }
        let v = call(token, &format!("{path}{}per_page=100&page={page}", if path.contains('?') { "&" } else { "?" }))?;
        let Value::Array(v) = v else { return fail(502, "GitHub sent something unexpected") };
        let last = v.len() < 100;
        out.extend(v);
        if last {
            break;
        }
    }
    Ok(out)
}

/// Lists of a feature that's switched off come back as "not found".
fn optional(r: R<Vec<Value>>) -> R<Vec<Value>> {
    match r {
        Err(e) if e.status == 404 => Ok(vec![]),
        r => r,
    }
}

pub fn who(_: &App, token: &str) -> R<String> {
    Ok(s(&call(Some(token), "/user")?, "login").to_string())
}

fn token(app: &App) -> Option<String> {
    net::sign_in(app, "github.com").map(|x| x.1)
}

/// Which repositories here came from which address.
fn known(app: &App) -> R<HashMap<String, String>> {
    let mut m = HashMap::new();
    for r in app.db.rows("SELECT * FROM repos", &[])? {
        let rep = Rep::from(r);
        let Ok(g) = rep.open() else { continue };
        for n in g.remotes()?.iter_bytes() {
            // A local fork's parent isn't the fork itself.
            if n != b"upstream" {
                m.insert(net::key(&git::lossy(g.find_remote(&git::lossy(n))?.url_bytes())), rep.name.clone());
            }
        }
    }
    Ok(m)
}

pub fn repos(app: &App, user: &str) -> R<Value> {
    let t = token(app);
    let list = if user.is_empty() {
        if t.is_none() {
            return fail_code(401, "auth", "Sign in to GitHub first");
        }
        pages(None, t.as_deref(), "/user/repos?sort=pushed&affiliation=owner,collaborator,organization_member")?
    } else {
        if !user.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return fail(400, "That isn't a GitHub user name");
        }
        pages(None, t.as_deref(), &format!("/users/{user}/repos?sort=pushed"))?
    };
    let known = known(app)?;
    Ok(list.iter().map(|r| json!({"full": r["full_name"], "name": r["name"], "description": r["description"], "private": r["private"], "fork": r["fork"],
        "archived": r["archived"], "size": r["size"], "language": r["language"], "pushed": time(&r["pushed_at"]), "here": known.get(&net::key(s(r, "clone_url")))}))
        .collect::<Vec<_>>().into())
}

pub fn import(app: &App, b: &Value) -> R<Value> {
    let list: Vec<String> = b["repos"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    let ok = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if list.is_empty() || !list.iter().all(|x| x.split('/').count() == 2 && x.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && p.chars().all(ok))) {
        return fail(400, "Choose at least one repository");
    }
    let (data, files) = (b["data"] == true, b["files"] == true);
    if data && token(app).is_none() {
        return fail_code(401, "auth", "Sign in to GitHub to import issues, pull requests and releases");
    }
    jobs::start(app, format!("Import {} from GitHub", if list.len() == 1 { list[0].clone() } else { format!("{} repositories", list.len()) }), move |app, job| {
        let (mut done, mut failed) = (0, 0);
        for (i, full) in list.iter().enumerate() {
            job.check()?;
            job.progress(full, i as u64, list.len() as u64);
            match one(app, job, full, data, files) {
                Ok(t) => {
                    job.item(full, "ok", t);
                    done += 1;
                }
                Err(e) if matches!(e.code, "cancelled" | "limit") => return Err(e),
                Err(e) => {
                    job.item(full, "fail", e.msg);
                    failed += 1;
                }
            }
        }
        Ok(json!({"text": format!("{done} imported{}", if failed > 0 { format!(", {failed} failed") } else { String::new() })}))
    })
}

fn one(app: &App, job: &Job, full: &str, data: bool, files: bool) -> R<String> {
    let t = token(app);
    let r = call(t.as_deref(), &format!("/repos/{full}"))?;
    let url = s(&r, "clone_url");
    let (rep, fresh) = match known(app)?.get(&net::key(url)) {
        Some(n) => (app.repo(n)?, false),
        None => {
            let base = remote::name_from(url);
            let mut name = base.clone();
            for i in 2..100 {
                if api::valid_name(app, &name, 0).is_ok() {
                    break;
                }
                name = format!("{base}-{i}");
            }
            // Already downloaded, just not added to LocalHub yet.
            let dir = std::path::Path::new(&app.db.setting("repos_dir")).join(&name);
            let same = git2::Repository::open(&dir).is_ok_and(|g| g.find_remote("origin").is_ok_and(|o| net::key(&git::lossy(o.url_bytes())) == net::key(url)));
            let rep = if same {
                let v = api::import(app, &json!({"path": dir.to_string_lossy()}))?;
                app.repo(s(&v, "name"))?
            } else {
                remote::clone(app, job, url, &name, s(&r, "description"))?
            };
            let topics: Vec<&str> = r["topics"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
            app.db.exec("UPDATE repos SET topics=?2 WHERE id=?1", params![rep.id, topics.join(" ")])?;
            if data {
                // GitHub's own labels replace the starter set.
                app.db.exec("DELETE FROM labels WHERE repo=?1", params![rep.id])?;
            }
            (rep, true)
        }
    };
    let mut text = if fresh { format!("Added as {}", rep.name) } else { format!("Already here as {}", rep.name) };
    if data {
        let got = import_data(app, job, &rep, full, url, files, t.as_deref()).map_err(|e| Fail {
            msg: if e.code == "error" && fresh { format!("The code was cloned, but the rest wasn't: {}", e.msg) } else { e.msg }, ..e
        })?;
        text += &format!(". {got}");
    }
    if fresh && r["archived"] == true {
        app.db.exec("UPDATE repos SET archived=1 WHERE id=?1", params![rep.id])?;
    }
    Ok(text)
}

fn author(v: &Value) -> &str {
    v["user"]["login"].as_str().unwrap_or("ghost")
}

fn tail(v: &Value) -> i64 {
    v.as_str().and_then(|u| u.rsplit('/').next()).and_then(|n| n.parse().ok()).unwrap_or(0)
}

fn import_data(app: &App, job: &Job, rep: &Rep, full: &str, url: &str, files: bool, token: Option<&str>) -> R<String> {
    let db = &app.db;
    let list = |what: &str, path: &str| {
        job.say(format!("{full}: {what}"));
        optional(pages(Some(job), token, &format!("/repos/{full}/{path}")))
    };
    // Read everything first. If GitHub stops answering halfway, nothing half-finished is kept.
    let labels = list("labels", "labels")?;
    let miles = list("milestones", "milestones?state=all")?;
    let issues: Vec<Value> = list("issues", "issues?state=all&direction=asc")?.into_iter().filter(|i| i["pull_request"].is_null()).collect();
    let pulls = list("pull requests", "pulls?state=all&direction=asc")?;
    let comments = list("comments", "issues/comments")?;
    let reviews = list("review comments", "pulls/comments")?;
    let releases = list("releases", "releases")?;

    let have: HashSet<i64> = db.rows("SELECT number FROM issues WHERE repo=?1", params![rep.id])?.iter().map(|r| num(&r["number"])).collect();
    let new_pulls: Vec<i64> = pulls.iter().map(|p| num(&p["number"])).filter(|n| !have.contains(n)).collect();
    let repo = rep.open()?;
    // GitHub keeps the commits of every pull request, even after its branch is deleted.
    for part in new_pulls.chunks(200) {
        job.say(format!("{full}: pull request commits"));
        remote::fetch_refs(app, job, &repo, url, &part.iter().map(|n| format!("refs/pull/{n}/head:refs/pull/{n}/head")).collect::<Vec<_>>())?;
    }
    job.check()?;
    job.say(format!("{full}: saving"));

    for l in &labels {
        db.exec("INSERT OR IGNORE INTO labels(repo,name,color,description) VALUES(?1,?2,?3,?4)", params![rep.id, s(l, "name"), format!("#{}", s(l, "color")), s(l, "description")])?;
    }
    let ids: HashMap<String, i64> = db.rows("SELECT id,name FROM labels WHERE repo=?1", params![rep.id])?.iter().map(|l| (s(l, "name").to_lowercase(), num(&l["id"]))).collect();
    let mut mile = HashMap::new();
    for m in &miles {
        let old = db.maybe("SELECT id FROM milestones WHERE repo=?1 AND title=?2", params![rep.id, s(m, "title")])?;
        let i = match old {
            Some(o) => num(&o["id"]),
            None => db.insert("INSERT INTO milestones(repo,title,description,due,state,created) VALUES(?1,?2,?3,?4,?5,?6)",
                params![rep.id, s(m, "title"), s(m, "description"), s(m, "due_on").get(..10).unwrap_or(""), s(m, "state"), time(&m["created_at"])])?,
        };
        mile.insert(num(&m["number"]), i);
    }
    let mut row = HashMap::new();
    let (mut ni, mut np) = (0, 0);
    for (kind, i) in issues.iter().map(|i| ("issue", i)).chain(pulls.iter().map(|p| ("pull", p))) {
        let n = num(&i["number"]);
        if n < 1 || have.contains(&n) {
            continue;
        }
        let merged = !i["merged_at"].is_null();
        let state = if merged { "merged" } else { s(i, "state") };
        let head = if kind == "pull" && state == "open" { Some(local_head(&repo, i)?) } else { i["head"]["ref"].as_str().map(String::from) };
        let id = db.insert(
            "INSERT INTO issues(repo,number,kind,title,body,state,author,created,updated,closed,milestone,draft,base,head,base_oid,head_oid,merge_oid)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![rep.id, n, kind, s(i, "title"), i["body"].as_str().unwrap_or(""), state, author(i), time(&i["created_at"]), time(&i["updated_at"]),
                (state != "open").then(|| time(&i["closed_at"])), mile.get(&num(&i["milestone"]["number"])), i["draft"] == true, i["base"]["ref"].as_str(), head,
                i["base"]["sha"].as_str(), i["head"]["sha"].as_str(), if merged { i["merge_commit_sha"].as_str() } else { None }])?;
        for l in i["labels"].as_array().into_iter().flatten() {
            if let Some(l) = ids.get(&s(l, "name").to_lowercase()) {
                db.exec("INSERT OR IGNORE INTO issue_labels VALUES(?1,?2)", params![id, l])?;
            }
        }
        row.insert(n, id);
        *(if kind == "pull" { &mut np } else { &mut ni }) += 1;
    }
    for (kind, c, n) in comments.iter().map(|c| ("comment", c, tail(&c["issue_url"]))).chain(reviews.iter().map(|c| ("review", c, tail(&c["pull_request_url"])))) {
        let Some(i) = row.get(&n) else { continue };
        let line = c["line"].as_i64().or(c["original_line"].as_i64());
        db.exec("INSERT INTO comments(issue,kind,body,author,created,updated,path,line,side) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![i, kind, c["body"].as_str().unwrap_or(""), author(c), time(&c["created_at"]), time(&c["updated_at"]), c["path"].as_str(), line,
                (kind == "review").then_some(if c["side"] == "LEFT" { "old" } else { "new" })])?;
    }
    let top = row.keys().max().copied().unwrap_or(0);
    db.exec("UPDATE repos SET next_number=MAX(next_number,?2+1) WHERE id=?1", params![rep.id, top])?;

    let (mut nr, mut missed) = (0, 0);
    for r in releases.iter().filter(|r| r["draft"] != true) {
        let tag = s(r, "tag_name");
        if db.count("SELECT COUNT(*) FROM releases WHERE repo=?1 AND tag=?2", params![rep.id, tag])? > 0 {
            continue;
        }
        let title = if s(r, "name").is_empty() { tag } else { s(r, "name") };
        let id = db.insert("INSERT INTO releases(repo,tag,title,body,prerelease,created) VALUES(?1,?2,?3,?4,?5,?6)",
            params![rep.id, tag, title, r["body"].as_str().unwrap_or(""), r["prerelease"] == true, time(&r["published_at"])])?;
        nr += 1;
        for a in r["assets"].as_array().into_iter().flatten().filter(|_| files) {
            if let Err(e) = asset(app, job, id, a, token) {
                job.check()?;
                job.item(&format!("{full} {}", s(a, "name")), "fail", e.msg);
                missed += 1;
            }
        }
    }
    let count = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    let mut text = format!("Added {}, {} and {}", count(ni, "issue"), count(np, "pull request"), count(nr, "release"));
    if missed > 0 {
        text += &format!(" ({} couldn't be downloaded)", count(missed, "file"));
    }
    if !have.is_empty() {
        text += ". Numbers that were already here were left as they are";
    }
    if ni + np + nr > 0 {
        app.log(rep.id, "import", &format!("imported {}, {} and {} from GitHub", count(ni, "issue"), count(np, "pull request"), count(nr, "release")), &rep.link("/issues"))?;
    }
    Ok(text)
}

/// An open pull request needs a real branch here, so it can be compared and merged.
fn local_head(repo: &git2::Repository, p: &Value) -> R<String> {
    let name = s(&p["head"], "ref");
    let Ok(want) = git2::Oid::from_str(s(&p["head"], "sha")) else { return Ok(name.into()) };
    if git::branch_tip(repo, name) == Some(want) && p["head"]["repo"]["full_name"] == p["base"]["repo"]["full_name"] {
        return Ok(name.into());
    }
    let own = format!("pr/{}", p["number"]);
    if let (None, Ok(c)) = (git::branch_tip(repo, &own), repo.find_commit(want)) {
        repo.branch(&own, &c, false)?;
    }
    Ok(own)
}

fn asset(app: &App, job: &Job, release: i64, a: &Value, token: Option<&str>) -> R<()> {
    use std::io::{Read, Write};
    let (name, url) = (s(a, "name"), s(a, "url"));
    if !url.starts_with(&base()) {
        return fail(502, "GitHub gave an unexpected download address");
    }
    let mut rq = net::agent(3600, url.starts_with("https://")).get(url).header("Accept", "application/octet-stream");
    if let Some(t) = token {
        // Not passed on when GitHub redirects to its storage.
        rq = rq.header("Authorization", format!("Bearer {t}"));
    }
    let mut r = rq.call()?;
    if !r.status().is_success() {
        return fail(502, format!("GitHub answered {}", r.status().as_u16()));
    }
    let size = num(&a["size"]) as u64;
    let part = app.data.join("files").join(format!("download-{}-{}", std::process::id(), num(&a["id"])));
    let got = (|| -> R<u64> {
        let (mut rd, mut f, mut n, mut buf) = (r.body_mut().as_reader(), std::fs::File::create(&part)?, 0u64, vec![0u8; 1 << 16]);
        loop {
            job.check()?;
            let k = rd.read(&mut buf)?;
            if k == 0 {
                return Ok(n);
            }
            f.write_all(&buf[..k])?;
            n += k as u64;
            job.progress(format!("Downloading {name}"), n, size);
        }
    })();
    let r = got.and_then(|n| {
        if size > 0 && n != size {
            return fail(502, "The download was cut short");
        }
        let id = app.db.insert("INSERT INTO assets(release,name,size) VALUES(?1,?2,?3)", params![release, name, n as i64])?;
        Ok(std::fs::rename(&part, app.data.join("files").join(format!("asset-{id}")))?)
    });
    let _ = std::fs::remove_file(&part);
    r
}

/// "2024-01-02T03:04:05Z" to seconds since 1970; 0 when absent.
fn time(v: &Value) -> i64 {
    let t = v.as_str().unwrap_or("");
    let n = |a: usize, b: usize| t.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d), Some(h), Some(mi), Some(sec)) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19)) else { return 0 };
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    days * 86400 + h * 3600 + mi * 60 + sec
}

#[cfg(test)]
mod tests {
    #[test]
    fn times() {
        let t = |s: &str| super::time(&s.into());
        assert_eq!((t("1970-01-01T00:00:00Z"), t("2024-02-29T12:34:56Z"), t("2026-12-26T09:39:22Z"), t("")), (0, 1709210096, 1798277962, 0));
    }
}
