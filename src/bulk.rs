//! One action on many repositories, with a result for each.
use crate::{
    api::{self, App, Rep},
    git::{self, Change},
    http::*,
    jobs::{self, Job},
    remote,
};
use rusqlite::params;
use serde_json::{json, Value};

pub fn start(app: &App, b: &Value) -> R<Value> {
    let names: Vec<String> = b["repos"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    if names.is_empty() {
        return fail(400, "Choose at least one repository");
    }
    let title = match s(b, "op") {
        "fetch" => "Fetch",
        "pull" => "Pull",
        "push" => "Push",
        "tag" => "Tag",
        "archive" => "Archive",
        "unarchive" => "Unarchive",
        "license" => "Add a license to",
        "topic" => "Add a topic to",
        _ => return fail(400, "Unknown action"),
    };
    if s(b, "op") == "license" && api::license_text(s(b, "license")).is_none() {
        return fail(400, "Choose a license");
    }
    if matches!(s(b, "op"), "tag" | "topic") && s(b, "text").is_empty() {
        return fail(400, "Please fill in the name");
    }
    let b = b.clone();
    jobs::start(app, format!("{title} {} repositories", names.len()), move |app, job| {
        let mut n = [0; 3];
        for (i, name) in names.iter().enumerate() {
            job.check()?;
            job.progress(name, i as u64, names.len() as u64);
            let (k, state, text) = match app.repo(name).and_then(|r| one(app, job, &r, &b)) {
                Ok(t) => (0, "ok", t),
                Err(e) if e.code == "cancelled" => return Err(e),
                Err(e) if matches!(e.code, "skip" | "no_remote") => (1, "skip", e.msg),
                Err(e) => (2, "fail", e.msg),
            };
            n[k] += 1;
            job.item(name, state, text);
        }
        let more = |n: i32, w: &str| if n > 0 { format!(", {n} {w}") } else { String::new() };
        Ok(json!({"text": format!("{} done{}{}", n[0], more(n[1], "skipped"), more(n[2], "failed"))}))
    })
}

fn one(app: &App, job: &Job, rep: &Rep, b: &Value) -> R<String> {
    let op = s(b, "op");
    let skip = |t: &str| fail_code(400, "skip", t);
    if rep.archived && op != "unarchive" {
        return skip(if op == "archive" { "Already archived" } else { "Archived, so it's read-only" });
    }
    let lock = || app.git_lock.lock().unwrap_or_else(|e| e.into_inner());
    match op {
        "fetch" => remote::fetch(app, job, rep),
        "pull" => remote::pull(app, job, rep, false),
        "push" => remote::push(app, job, rep, false),
        "archive" | "unarchive" => {
            if op == "unarchive" && !rep.archived {
                return skip("Not archived");
            }
            app.db.exec("UPDATE repos SET archived=?2 WHERE id=?1", params![rep.id, op == "archive"])?;
            Ok(if op == "archive" { "Archived" } else { "Unarchived" }.into())
        }
        "tag" => {
            let _g = lock();
            api::make_tag(app, &rep.open()?, s(b, "text"), &rep.default, s(b, "message"))?;
            Ok(format!("Tagged {}", rep.default))
        }
        "topic" => {
            let t: String = s(b, "text").to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '-').collect();
            let mut have: Vec<&str> = s(&rep.row, "topics").split(' ').filter(|x| !x.is_empty()).collect();
            if t.is_empty() || have.contains(&t.as_str()) {
                return skip("Already has it");
            }
            have.push(&t);
            app.db.exec("UPDATE repos SET topics=?2 WHERE id=?1", params![rep.id, have.join(" ")])?;
            Ok("Added".into())
        }
        _ => {
            let _g = lock();
            let repo = rep.open()?;
            if let Some(o) = git::branch_tip(&repo, &rep.default) {
                let has = repo.find_commit(o)?.tree()?.iter().any(|e| {
                    let n = git::lossy(e.name_bytes()).to_lowercase();
                    ["license", "licence", "copying", "unlicense"].iter().any(|p| n.starts_with(p))
                });
                if has {
                    return skip("Already has a license");
                }
            }
            let text = api::license_filled(app, s(b, "license")).unwrap_or_default();
            git::commit_changes(&repo, &app.sig()?, &rep.default, &rep.default, "Add license", vec![Change::Put { path: "LICENSE".into(), data: text.into() }])?;
            app.touch(rep.id)?;
            Ok(format!("Committed LICENSE to {}", rep.default))
        }
    }
}
