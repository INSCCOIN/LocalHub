//! Clone, fetch, pull and push. Only ever run because someone pressed a button.
use crate::{
    actions,
    api::{self, App, Rep},
    git,
    http::*,
    jobs::{self, Job},
    net,
};
use git2::{build::RepoBuilder, *};
use rusqlite::params;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};

/// One conversation with a server: credentials, progress and cancelling, and what went wrong.
struct Link<'a> {
    app: &'a App,
    job: &'a Job,
    url: String,
    asked: Cell<bool>,
    denied: Cell<bool>,
    refused: RefCell<Option<String>>,
}

impl<'a> Link<'a> {
    fn new(app: &'a App, job: &'a Job, url: &str) -> Link<'a> {
        Link { app, job, url: net::transport(url), asked: Cell::new(false), denied: Cell::new(false), refused: RefCell::new(None) }
    }

    fn callbacks(&self) -> RemoteCallbacks<'_> {
        let mut cb = RemoteCallbacks::new();
        let host = net::host(&self.url);
        cb.credentials(move |url, _, _| {
            let again = self.asked.replace(true);
            // A token only goes to the host it was saved for, and only over HTTPS.
            let safe = net::host(url) == host && (url.starts_with("https://") || net::is_loopback(&host));
            match net::sign_in(self.app, &host) {
                Some((u, t)) if !again && safe => Cred::userpass_plaintext(if u.is_empty() { "git" } else { &u }, &t),
                _ => {
                    self.denied.set(true);
                    Err(Error::from_str("sign-in needed"))
                }
            }
        });
        cb.transfer_progress(|p| {
            let (got, all) = (p.received_objects() as u64, p.total_objects() as u64);
            if got < all {
                self.job.progress(format!("Downloading, {:.1} MB", p.received_bytes() as f64 / 1e6), got, all);
            } else {
                self.job.progress("Unpacking", p.indexed_deltas() as u64, p.total_deltas() as u64);
            }
            !self.job.cancelled()
        });
        cb.push_transfer_progress(|now, all, _| self.job.progress("Uploading", now as u64, all as u64));
        cb.push_update_reference(|name, status| {
            if let Some(why) = status {
                *self.refused.borrow_mut() = Some(format!("{}: {why}", name.rsplit('/').next().unwrap_or(name)));
            }
            Ok(())
        });
        cb
    }

    fn fetch_options(&self) -> FetchOptions<'_> {
        let mut o = FetchOptions::new();
        o.remote_callbacks(self.callbacks()).proxy_options(proxy());
        o
    }

    fn explain<T>(&self, r: Result<T, Error>) -> R<T> {
        let e = match r {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        self.job.check()?;
        let host = net::host(&self.url);
        let m = e.message().to_string();
        if self.denied.get() || e.code() == ErrorCode::Auth || m.contains("code: 401") {
            return fail_code(401, "auth", if net::sign_in(self.app, &host).is_some() {
                format!("{host} didn't accept the saved sign-in for this repository")
            } else {
                format!("{host} needs you to sign in for this repository")
            });
        }
        if m.contains("code: 403") {
            return fail_code(403, "auth", format!("Your {host} account isn't allowed to do that here"));
        }
        if m.contains("code: 404") {
            return fail(404, format!("There's no repository at {}", net::shown(&self.url)));
        }
        if e.code() == ErrorCode::NotFastForward {
            return fail_code(409, "behind", "The remote has commits you don't have yet. Pull first, then push.");
        }
        match e.class() {
            ErrorClass::Net | ErrorClass::Os if !host.is_empty() => fail(502, format!("Couldn't reach {host}: {m}")),
            _ => fail(500, m),
        }
    }
}

fn proxy<'a>() -> ProxyOptions<'a> {
    let mut p = ProxyOptions::new();
    p.auto();
    p
}

/* ---------- where a repository stands ---------- */

fn remote_name(repo: &Repository, branch: &str) -> Option<String> {
    if let Some(r) = repo.config().ok().and_then(|c| c.get_string(&format!("branch.{branch}.remote")).ok()) {
        if repo.find_remote(&r).is_ok() {
            return Some(r);
        }
    }
    if repo.find_remote("origin").is_ok() {
        return Some("origin".into());
    }
    let list = repo.remotes().ok()?;
    // A local fork calls its parent "upstream". That's not somewhere to push to by default.
    let v: Vec<String> = list.iter_bytes().map(git::lossy).filter(|n| n != "upstream").collect();
    v.into_iter().next()
}

fn url_of(repo: &Repository, remote: &str) -> R<String> {
    Ok(git::lossy(repo.find_remote(remote)?.url_bytes()))
}

fn current(repo: &Repository, default: &str) -> String {
    if repo.is_bare() { default.into() } else { git::head_branch(repo) }
}

/// The remote's copy of a branch: its short name there, and the commit last seen.
fn upstream(repo: &Repository, remote: &str, branch: &str) -> (String, Option<Oid>) {
    let merge = repo.config().ok().and_then(|c| {
        (c.get_string(&format!("branch.{branch}.remote")).ok()? == remote).then(|| c.get_string(&format!("branch.{branch}.merge")).ok())?
    });
    let there = merge.and_then(|m| m.strip_prefix("refs/heads/").map(String::from)).unwrap_or(branch.into());
    let tip = repo.find_reference(&tracking(remote, &there)).ok().and_then(|r| r.peel_to_commit().ok()).map(|c| c.id());
    (there, tip)
}

fn tracking(remote: &str, branch: &str) -> String {
    format!("refs/remotes/{remote}/{branch}")
}

/// What the page header shows. Purely local, so it's as fresh as the last fetch.
pub fn info(repo: &Repository, default: &str) -> Value {
    let branch = current(repo, default);
    let Some(remote) = remote_name(repo, &branch) else { return Value::Null };
    let url = url_of(repo, &remote).unwrap_or_default();
    let (there, tip) = upstream(repo, &remote, &branch);
    let count = git::branch_tip(repo, &branch).zip(tip).and_then(|(a, b)| repo.graph_ahead_behind(a, b).ok());
    let last = std::fs::metadata(repo.path().join("FETCH_HEAD")).and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    let prefix = format!("{remote}/");
    let only: Vec<String> = repo.branches(Some(BranchType::Remote)).into_iter().flatten().flatten()
        .filter_map(|(b, _)| git::lossy(b.name_bytes().ok()?).strip_prefix(&prefix).map(String::from))
        .filter(|b| b != "HEAD" && git::branch_tip(repo, b).is_none()).collect();
    let web = net::split(&net::transport(&url)).filter(|x| x.0 == "https").map(|(_, h, p)| format!("https://{h}/{}", p.trim_end_matches(".git")));
    json!({"name": remote, "url": net::shown(&url), "web": web, "branch": branch, "there": there, "published": tip.is_some(),
        "ahead": count.map(|c| c.0), "behind": count.map(|c| c.1), "fetched": last, "only": only})
}

/* ---------- the four operations ---------- */

/// Branches the remote no longer has are forgotten, but only our record of them: refspecs that
/// would write anywhere outside refs/remotes are never used.
fn fetch_from(app: &App, job: &Job, repo: &Repository, remote: &str) -> R<()> {
    let r = repo.find_remote(remote)?;
    let url = git::lossy(r.url_bytes());
    let mut specs: Vec<String> = r.fetch_refspecs()?.iter_bytes().map(git::lossy)
        .filter(|x| x.split_once(':').is_some_and(|(_, d)| d.starts_with("refs/remotes/"))).collect();
    if specs.is_empty() {
        specs.push(format!("+refs/heads/*:refs/remotes/{remote}/*"));
    }
    job.say(format!("Contacting {}", net::host(&url)));
    let l = Link::new(app, job, &url);
    let mut o = l.fetch_options();
    o.prune(FetchPrune::On).download_tags(AutotagOption::Auto);
    let mut a = repo.remote_anonymous(&l.url)?;
    l.explain(a.fetch(&specs, Some(&mut o), Some("fetch")))
}

/// Extra refs, such as pull request heads.
pub fn fetch_refs(app: &App, job: &Job, repo: &Repository, url: &str, specs: &[String]) -> R<()> {
    let l = Link::new(app, job, url);
    let mut o = l.fetch_options();
    o.download_tags(AutotagOption::None).update_fetchhead(false);
    let mut a = repo.remote_anonymous(&l.url)?;
    l.explain(a.fetch(specs, Some(&mut o), Some("fetch")))
}

fn need_remote(repo: &Repository, branch: &str) -> R<String> {
    match remote_name(repo, branch) {
        Some(r) => Ok(r),
        None => fail_code(409, "no_remote", "This repository isn't linked to a remote address yet"),
    }
}

pub fn fetch(app: &App, job: &Job, rep: &Rep) -> R<String> {
    let repo = rep.open()?;
    let remote = need_remote(&repo, &current(&repo, &rep.default))?;
    fetch_from(app, job, &repo, &remote)?;
    let i = info(&repo, &rep.default);
    Ok(match (i["ahead"].as_u64().unwrap_or(0), i["behind"].as_u64().unwrap_or(0)) {
        (_, 0) => "Nothing new".into(),
        (_, n) => format!("{n} new commit{}", if n == 1 { "" } else { "s" }),
    })
}

/// `merge`: when both sides have new commits, join them with a merge commit.
pub fn pull(app: &App, job: &Job, rep: &Rep, merge: bool) -> R<String> {
    let repo = rep.open()?;
    let branch = current(&repo, &rep.default);
    if branch.is_empty() {
        return fail(409, "The folder isn't on a branch (detached HEAD). Switch to a branch first.");
    }
    let remote = need_remote(&repo, &branch)?;
    fetch_from(app, job, &repo, &remote)?;
    job.check()?;
    job.say("Updating your branch");
    let _g = app.git_lock.lock().unwrap_or_else(|e| e.into_inner());
    let (there, tip) = upstream(&repo, &remote, &branch);
    let Some(tip) = tip else { return fail(404, format!("{remote} has no branch called “{there}”. Push yours to create it.")) };
    let ours = git::branch_tip(&repo, &branch);
    let (ahead, behind) = ours.map(|o| repo.graph_ahead_behind(o, tip)).transpose()?.unwrap_or((0, 1));
    let text = if behind == 0 {
        "Already up to date".to_string()
    } else if ahead == 0 {
        git::advance(&repo, &branch, ours, tip, "pull: Fast-forward")?;
        actions::pulled(app, rep, &branch, tip)?;
        if ours.is_none() { "Got the first commits".into() } else { format!("Got {behind} new commit{}", if behind == 1 { "" } else { "s" }) }
    } else if merge {
        let r = git::merge(&repo, &app.sig()?, &branch, tip, "merge", &format!("Merge branch '{there}' of {}", net::shown(&url_of(&repo, &remote)?)));
        let new = match r {
            Err(e) if e.code == "conflict" => return fail_code(409, "conflict", format!("{}. Nothing was changed. Merge these by hand with git or your editor.", e.msg)),
            r => r?,
        };
        actions::pulled(app, rep, &branch, new)?;
        format!("Merged {behind} commit{} from {remote}", if behind == 1 { "" } else { "s" })
    } else {
        return fail_code(409, "diverged", format!("You have {ahead} commit{} that {remote} doesn't, and it has {behind} that you don't", if ahead == 1 { "" } else { "s" }));
    };
    // Other branches with nothing of their own simply follow along.
    let mut also = 0;
    for b in git::branch_names(&repo)?.into_iter().filter(|b| *b != branch) {
        if repo.find_branch(&b, BranchType::Local)?.upstream().is_err() {
            continue;
        }
        let (Some(o), (_, Some(t))) = (git::branch_tip(&repo, &b), upstream(&repo, &remote, &b)) else { continue };
        if repo.graph_ahead_behind(o, t)? .0 == 0 && o != t && git::advance(&repo, &b, Some(o), t, "pull: Fast-forward").is_ok() {
            actions::pulled(app, rep, &b, t)?;
            also += 1;
        }
    }
    Ok(if also > 0 { format!("{text}, and updated {also} other branch{}", if also == 1 { "" } else { "es" }) } else { text })
}

pub fn push(app: &App, job: &Job, rep: &Rep, tags: bool) -> R<String> {
    let repo = rep.open()?;
    let branch = current(&repo, &rep.default);
    let Some(tip) = git::branch_tip(&repo, &branch) else { return fail(409, "There's nothing to push yet. Commit something first.") };
    let remote = need_remote(&repo, &branch)?;
    let (there, seen) = upstream(&repo, &remote, &branch);
    let mut specs = vec![format!("refs/heads/{branch}:refs/heads/{there}")];
    if tags {
        for t in repo.references_glob("refs/tags/*")? {
            let n = git::lossy(t?.name_bytes());
            specs.push(format!("{n}:{n}"));
        }
    }
    let url = url_of(&repo, &remote)?;
    job.say(format!("Contacting {}", net::host(&url)));
    let l = Link::new(app, job, &url);
    let mut o = PushOptions::new();
    o.remote_callbacks(l.callbacks()).proxy_options(proxy());
    let mut a = repo.remote_anonymous(&l.url)?;
    l.explain(a.push(&specs, Some(&mut o)))?;
    drop(o);
    if let Some(why) = l.refused.borrow().as_ref() {
        return fail(409, format!("The remote refused {why}"));
    }
    repo.reference(&tracking(&remote, &there), tip, true, "push")?;
    let mut b = repo.find_branch(&branch, BranchType::Local)?;
    if b.upstream().is_err() {
        let _ = b.set_upstream(Some(&format!("{remote}/{there}")));
    }
    let n = match seen {
        Some(s) => repo.graph_ahead_behind(tip, s)?.0,
        None => return Ok(format!("Published {branch}")),
    };
    Ok(match (n, tags) {
        (0, true) => "Pushed your tags".into(),
        (0, false) => "Nothing to push".into(),
        (n, _) => format!("Pushed {n} commit{}", if n == 1 { "" } else { "s" }),
    })
}

/// Download a repository into the repositories folder and add it. Every branch gets a local copy.
pub fn clone(app: &App, job: &Job, url: &str, name: &str, desc: &str) -> R<Rep> {
    let dir = {
        let _g = app.git_lock.lock().unwrap_or_else(|e| e.into_inner());
        api::valid_name(app, name, 0)?;
        api::new_folder(app, name)?
    };
    job.say(format!("Contacting {}", net::host(url)));
    let l = Link::new(app, job, url);
    let r = (|| {
        let mut o = l.fetch_options();
        o.download_tags(AutotagOption::All);
        let repo = l.explain(RepoBuilder::new().fetch_options(o).clone(&l.url, &dir))?;
        job.check()?;
        repo.config()?.open_level(ConfigLevel::Local)?.set_str("receive.denyCurrentBranch", "updateInstead")?;
        for b in repo.branches(Some(BranchType::Remote))? {
            let full = git::lossy(b?.0.name_bytes()?);
            let short = full.strip_prefix("origin/").unwrap_or(&full);
            if short != "HEAD" && git::branch_tip(&repo, short).is_none() {
                let c = repo.find_reference(&format!("refs/remotes/{full}"))?.peel_to_commit()?;
                repo.branch(short, &c, false)?.set_upstream(Some(&full))?;
            }
        }
        let _g = app.git_lock.lock().unwrap_or_else(|e| e.into_inner());
        api::valid_name(app, name, 0)?;
        api::register(app, name, &api::tidy(repo.workdir().unwrap_or(&dir)), desc, &repo, false, None)
    })();
    match r {
        Ok(rep) => {
            app.log(rep.id, "clone", &format!("cloned this from {}", net::shown(&l.url)), &rep.link(""))?;
            Ok(rep)
        }
        Err(e) => {
            // The folder was empty or new a moment ago, so all that's in it is the failed download.
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

pub fn name_from(url: &str) -> String {
    let last = url.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    let n: String = last.strip_suffix(".git").unwrap_or(last).chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
    n.trim_matches(['-', '.']).to_string()
}

pub fn clone_job(app: &App, b: &Value) -> R<Value> {
    let url = net::parse(s(b, "url"))?;
    let name = if s(b, "name").is_empty() { name_from(&url) } else { s(b, "name").to_string() };
    api::valid_name(app, &name, 0)?;
    jobs::start(app, format!("Clone {name}"), move |app, job| {
        let rep = clone(app, job, &url, &name, "")?;
        Ok(json!({"name": rep.name, "text": "Cloned"}))
    })
}

/* ---------- routes under a repository ---------- */

pub fn route(app: &App, req: &Req, rep: &Rep, m: &str, p: &[&str]) -> R<Option<Value>> {
    let name = rep.name.clone();
    let run = |title: String, f: fn(&App, &Job, &Rep, bool) -> R<String>, flag: bool| {
        jobs::start(app, title, move |app, job| Ok(json!({"name": name, "text": f(app, job, &app.repo(&name)?, flag)?})))
    };
    Ok(Some(match (m, p) {
        ("POST", ["fetch"]) => run(format!("Fetch {}", rep.name), |a, j, r, _| fetch(a, j, r), false)?,
        ("POST", ["pull"]) => run(format!("Pull {}", rep.name), pull, req.json()?["merge"] == true)?,
        ("POST", ["push"]) => run(format!("Push {}", rep.name), push, req.json()?["tags"] == true)?,
        ("PUT", ["remote"]) => {
            let url = net::parse(s(&req.json()?, "url"))?;
            let repo = rep.open()?;
            match remote_name(&repo, &current(&repo, &rep.default)) {
                Some(r) => repo.remote_set_url(&r, &url)?,
                None => drop(repo.remote("origin", &url)?),
            }
            json!({"ok": true})
        }
        ("DELETE", ["remote"]) => {
            let repo = rep.open()?;
            repo.remote_delete(&need_remote(&repo, &current(&repo, &rep.default))?)?;
            json!({"ok": true})
        }
        // A branch that so far only exists on the remote.
        ("POST", ["remote", "branch"]) => {
            let b = req.json()?;
            let repo = rep.open()?;
            let remote = need_remote(&repo, &current(&repo, &rep.default))?;
            let c = repo.find_reference(&tracking(&remote, s(&b, "name")))?.peel_to_commit()?;
            app.db.exec("INSERT OR REPLACE INTO action_tips VALUES(?1,?2,?3)", params![rep.id, s(&b, "name"), c.id().to_string()])?;
            repo.branch(s(&b, "name"), &c, false)?.set_upstream(Some(&format!("{remote}/{}", s(&b, "name"))))?;
            json!({"ok": true})
        }
        _ => return Ok(None),
    }))
}
