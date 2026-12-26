//! Search, contribution calendar and repository insights.
use crate::{
    api::{now, App, Rep},
    git,
    http::*,
    social::num,
};
use git2::Repository;
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::{Duration, Instant},
};

const DAY: i64 = 86400;

fn reps(app: &App, only: &str) -> R<Vec<Rep>> {
    Ok(app.db.rows("SELECT * FROM repos WHERE ?1='' OR name=?1 ORDER BY updated DESC", params![only])?.into_iter().map(Rep::from).collect())
}

/// Commits per local day over the last year, across every repository.
pub fn heat(app: &App, tz: i64) -> R<Value> {
    let since = now() - 372 * DAY;
    let (mut seen, mut days, mut total) = (HashSet::new(), BTreeMap::<i64, i64>::new(), 0);
    for rep in reps(app, "")? {
        let Ok(repo) = Repository::open(&rep.path) else { continue };
        for t in git::commit_times(&repo, since, &mut seen).unwrap_or_default() {
            *days.entry((t + tz * 60).div_euclid(DAY)).or_default() += 1;
            total += 1;
        }
    }
    Ok(json!({"days": days.iter().map(|(d, n)| json!([d, n])).collect::<Vec<_>>(), "total": total}))
}

pub fn insights(app: &App, rep: &Rep, repo: &Repository) -> R<Value> {
    let Some(tip) = git::branch_tip(repo, &rep.default) else { return Ok(json!({"commits": 0})) };
    let week0 = (now() / DAY - 51 * 7).div_euclid(7);
    app.cached(format!("ins:{}:{tip}:{week0}", rep.id), || {
        let mut w = repo.revwalk()?;
        w.push(tip)?;
        let mut people: HashMap<String, (String, i64, i64, Vec<i64>)> = HashMap::new();
        let mut weeks = vec![0i64; 52];
        let mut punch = vec![vec![0i64; 24]; 7];
        let (mut n, mut first) = (0i64, i64::MAX);
        for o in w {
            let c = repo.find_commit(o?)?;
            let a = c.author();
            let t = a.when().seconds();
            let local = t + a.when().offset_minutes() as i64 * 60;
            n += 1;
            first = first.min(t);
            let p = people.entry(git::lossy(a.email_bytes()).to_lowercase()).or_insert_with(|| (git::lossy(a.name_bytes()), 0, 0, vec![0; 52]));
            p.1 += 1;
            p.2 = p.2.max(t);
            let wk = t.div_euclid(DAY).div_euclid(7) - week0;
            if (0..52).contains(&wk) {
                weeks[wk as usize] += 1;
                p.3[wk as usize] += 1;
            }
            // 1 January 1970 was a Thursday.
            punch[(local.div_euclid(DAY) + 4).rem_euclid(7) as usize][(local.rem_euclid(DAY) / 3600) as usize] += 1;
        }
        let mut people: Vec<_> = people.into_iter().collect();
        people.sort_by_key(|p| std::cmp::Reverse(p.1 .1));
        let count = people.len();
        Ok(json!({"commits": n, "first": first, "weeks": weeks, "week0": week0 * 7 * DAY, "punch": punch, "contributors": count,
            "people": people.into_iter().take(50).map(|(e, p)| json!({"email": e, "name": p.0, "commits": p.1, "last": p.2, "weeks": p.3})).collect::<Vec<_>>()}))
    })
}

pub fn search(app: &App, q: &str, kind: &str, only: &str) -> R<Value> {
    let q = q.trim();
    if q.is_empty() {
        return Ok(json!({"items": []}));
    }
    let low = q.to_lowercase();
    let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let items: Vec<Value> = match kind {
        "issues" | "pulls" => {
            let mut v = app.db.rows(
                "SELECT i.number,i.title,i.kind,i.state,i.draft,i.updated,i.author,r.name repo FROM issues i JOIN repos r ON r.id=i.repo
                 WHERE i.kind=?1 AND (?3='' OR r.name=?3) AND (i.title LIKE ?2 ESCAPE '\\' OR i.body LIKE ?2 ESCAPE '\\'
                   OR EXISTS(SELECT 1 FROM comments c WHERE c.issue=i.id AND c.kind<>'event' AND c.body LIKE ?2 ESCAPE '\\'))
                 ORDER BY i.updated DESC LIMIT 100", params![kind.trim_end_matches('s'), like, only])?;
            v.sort_by_key(|i| (!s(i, "title").to_lowercase().contains(&low), std::cmp::Reverse(num(&i["updated"]))));
            v
        }
        "wiki" => app.db.rows(
            "SELECT w.title, r.name repo FROM wiki w JOIN repos r ON r.id=w.repo JOIN wiki_revs v ON v.id=(SELECT MAX(id) FROM wiki_revs WHERE page=w.id)
             WHERE (?2='' OR r.name=?2) AND (w.title LIKE ?1 ESCAPE '\\' OR v.body LIKE ?1 ESCAPE '\\') LIMIT 100", params![like, only])?,
        "code" | "commits" => {
            let list = reps(app, only)?;
            let start = Instant::now();
            // One thread per repository, a few at a time.
            let mut out = vec![];
            for chunk in list.chunks(std::thread::available_parallelism().map_or(4, |n| n.get())) {
                std::thread::scope(|sc| {
                    let hs: Vec<_> = chunk.iter().map(|r| { let low = &low; sc.spawn(move || if kind == "code" { code(r, low, start) } else { commits(r, low, start) }) }).collect();
                    for h in hs {
                        out.extend(h.join().ok().and_then(|r| r.ok()).unwrap_or_default());
                    }
                });
                if out.len() >= 200 || start.elapsed() > Duration::from_secs(8) {
                    break;
                }
            }
            out.truncate(200);
            out
        }
        _ => app.db.rows(
            "SELECT name repo, description, topics, updated FROM repos WHERE name LIKE ?1 ESCAPE '\\' OR description LIKE ?1 ESCAPE '\\' OR topics LIKE ?1 ESCAPE '\\' ORDER BY updated DESC", params![like])?,
    };
    Ok(json!({"items": items}))
}

fn commits(rep: &Rep, low: &str, start: Instant) -> R<Vec<Value>> {
    let repo = rep.open()?;
    let mut w = repo.revwalk()?;
    w.push_glob("refs/heads/*")?;
    w.set_sorting(git2::Sort::TIME)?;
    let mut v = vec![];
    for o in w {
        let o = o?;
        let c = repo.find_commit(o)?;
        if git::lossy(c.message_bytes()).to_lowercase().contains(low) || (low.len() >= 4 && o.to_string().starts_with(low)) {
            let mut j = git::commit_json(&c);
            j["repo"] = rep.name.clone().into();
            v.push(j);
        }
        if v.len() >= 50 || start.elapsed() > Duration::from_secs(8) {
            break;
        }
    }
    Ok(v)
}

fn code(rep: &Rep, low: &str, start: Instant) -> R<Vec<Value>> {
    let repo = rep.open()?;
    let Some(tip) = git::branch_tip(&repo, &rep.default) else { return Ok(vec![]) };
    let odb = repo.odb()?;
    let mut v = vec![];
    git::walk_files(&repo.find_commit(tip)?.tree()?, |p, e| {
        let name_hit = p.to_lowercase().contains(low);
        let mut hits = vec![];
        if odb.read_header(e.id()).is_ok_and(|h| h.0 < 1_000_000) {
            if let Ok(b) = repo.find_blob(e.id()) {
                if !git::is_binary(b.content()) {
                    let t = git::lossy(b.content());
                    if t.to_lowercase().contains(low) {
                        for (n, l) in t.lines().enumerate().filter(|l| l.1.to_lowercase().contains(low)).take(4) {
                            hits.push(json!({"n": n + 1, "s": l.chars().take(300).collect::<String>()}));
                        }
                    }
                }
            }
        }
        if name_hit || !hits.is_empty() {
            v.push(json!({"repo": rep.name, "ref": rep.default, "path": p, "hits": hits}));
        }
        v.len() < 60 && start.elapsed() < Duration::from_secs(8)
    })?;
    Ok(v)
}
