//! Issues, pull requests, labels, milestones, releases, wiki and project boards.
use crate::{
    actions,
    api::{enc, make_tag, now, App, Rep},
    git,
    http::*,
    md,
};
use git2::Repository;
use rusqlite::params;
use serde_json::{json, Value};

pub const LABELS: &[(&str, &str, &str)] = &[
    ("bug", "#F6B8B8", "Something isn't working"),
    ("documentation", "#B9D4F0", "Improvements or additions to documentation"),
    ("duplicate", "#E2DAD3", "This already exists"),
    ("enhancement", "#BFE3D0", "New feature or request"),
    ("good first issue", "#D9CCF5", "A nice place to start"),
    ("help wanted", "#FBD9A5", "Extra attention is needed"),
    ("question", "#F3C9E4", "Further information is needed"),
    ("wontfix", "#EDE3DA", "This won't be worked on"),
];

fn text<'a>(b: &'a Value, k: &str, what: &str) -> R<&'a str> {
    match s(b, k) {
        "" => fail(400, format!("Please fill in the {what}")),
        t => Ok(t),
    }
}

fn id(x: &str) -> R<i64> {
    x.parse().or_else(|_| fail(404, "Not found"))
}

pub fn route(app: &App, req: &Req, rep: &Rep, m: &str, p: &[&str]) -> R<Option<Resp>> {
    let db = &app.db;
    let v = match (m, p) {
        ("GET", ["issues"]) => list(app, rep.id, req.query("kind"), req.query("q"))?,
        ("POST", ["issues"]) => create_issue(app, rep, &req.json()?)?,
        ("GET", ["issues", n]) => {
            let i = get(app, rep, n)?;
            issue_json(app, rep, i)?
        }
        ("PATCH", ["issues", n]) => {
            let i = get(app, rep, n)?;
            patch_issue(app, rep, &i, &req.json()?)?
        }
        ("DELETE", ["issues", n]) => {
            db.exec("DELETE FROM issues WHERE id=?1", params![num(&get(app, rep, n)?["id"])])?;
            json!({"ok": true})
        }
        ("POST", ["issues", n, "comments"]) => {
            let (i, b) = (get(app, rep, n)?, req.json()?);
            let body = text(&b, "body", "comment")?;
            let t = now();
            let c = db.insert(
                "INSERT INTO comments(issue,kind,body,author,created,updated,path,line,side) VALUES(?1,?2,?3,?4,?5,?5,?6,?7,?8)",
                params![num(&i["id"]), if b["path"].is_string() { "review" } else { "comment" }, body, app.me(), t, b["path"].as_str(), b["line"].as_i64(), b["side"].as_str()])?;
            db.exec("UPDATE issues SET updated=?2 WHERE id=?1", params![num(&i["id"]), t])?;
            mentions(app, rep, num(&i["number"]), body)?;
            app.log(rep.id, "comment", &format!("commented on #{n} {}", s(&i, "title")), &rep.link(&format!("/{}/{n}", page(&i))))?;
            json!({"id": c})
        }
        ("PATCH", ["comments", c]) => {
            let b = req.json()?;
            let body = text(&b, "body", "comment")?;
            db.exec("UPDATE comments SET body=?3, updated=?4 WHERE id=?1 AND kind<>'event' AND issue IN (SELECT id FROM issues WHERE repo=?2)", params![id(c)?, rep.id, body, now()])?;
            json!({"ok": true})
        }
        ("DELETE", ["comments", c]) => {
            db.exec("DELETE FROM comments WHERE id=?1 AND kind<>'event' AND issue IN (SELECT id FROM issues WHERE repo=?2)", params![id(c)?, rep.id])?;
            json!({"ok": true})
        }
        ("POST", ["pulls"]) => create_pull(app, rep, &req.json()?)?,
        ("GET", ["pulls", n, "changes"]) => pull_changes(app, rep, n, req)?,
        ("POST", ["pulls", n, "merge"]) => merge(app, rep, n, &req.json()?)?,

        ("GET", ["labels"]) => db.rows(
            "SELECT l.*, (SELECT COUNT(*) FROM issue_labels x JOIN issues i ON i.id=x.issue WHERE x.label=l.id AND i.state='open') open FROM labels l WHERE repo=?1 ORDER BY name", params![rep.id])?.into(),
        ("POST", ["labels"]) | ("PATCH", ["labels", _]) => {
            let b = req.json()?;
            let (name, color) = (text(&b, "name", "name")?, s(&b, "color"));
            if color.len() != 7 || !color.starts_with('#') || !color[1..].bytes().all(|c| c.is_ascii_hexdigit()) {
                return fail(400, "Colors look like #F6B8B8");
            }
            let lid = p.get(1).map(|x| id(x)).transpose()?.unwrap_or(0);
            if db.count("SELECT COUNT(*) FROM labels WHERE repo=?1 AND name=?2 AND id<>?3", params![rep.id, name, lid])? > 0 {
                return fail(409, format!("There's already a label called “{name}”"));
            }
            if lid > 0 {
                db.exec("UPDATE labels SET name=?3,color=?4,description=?5 WHERE id=?1 AND repo=?2", params![lid, rep.id, name, color, s(&b, "description")])?;
            } else {
                db.exec("INSERT INTO labels(repo,name,color,description) VALUES(?1,?2,?3,?4)", params![rep.id, name, color, s(&b, "description")])?;
            }
            json!({"ok": true})
        }
        ("DELETE", ["labels", l]) => {
            db.exec("DELETE FROM labels WHERE id=?1 AND repo=?2", params![id(l)?, rep.id])?;
            json!({"ok": true})
        }

        ("GET", ["milestones"]) => db.rows(
            "SELECT m.*, (SELECT COUNT(*) FROM issues WHERE milestone=m.id AND state='open') open, (SELECT COUNT(*) FROM issues WHERE milestone=m.id AND state<>'open') closed
             FROM milestones m WHERE repo=?1 ORDER BY state DESC, due='' , due, id", params![rep.id])?.into(),
        ("POST", ["milestones"]) => {
            let b = req.json()?;
            json!({"id": db.insert("INSERT INTO milestones(repo,title,description,due,created) VALUES(?1,?2,?3,?4,?5)",
                params![rep.id, text(&b, "title", "title")?, s(&b, "description"), s(&b, "due"), now()])?})
        }
        ("PATCH", ["milestones", i]) => {
            let (b, i) = (req.json()?, id(i)?);
            if b["title"].is_string() {
                db.exec("UPDATE milestones SET title=?3,description=?4,due=?5 WHERE id=?1 AND repo=?2", params![i, rep.id, text(&b, "title", "title")?, s(&b, "description"), s(&b, "due")])?;
            }
            if matches!(s(&b, "state"), "open" | "closed") {
                db.exec("UPDATE milestones SET state=?3 WHERE id=?1 AND repo=?2", params![i, rep.id, s(&b, "state")])?;
            }
            json!({"ok": true})
        }
        ("DELETE", ["milestones", i]) => {
            db.exec("DELETE FROM milestones WHERE id=?1 AND repo=?2", params![id(i)?, rep.id])?;
            json!({"ok": true})
        }

        ("GET", ["releases"]) => {
            let repo = rep.open()?;
            let mut v = db.rows("SELECT * FROM releases WHERE repo=?1 ORDER BY created DESC, id DESC", params![rep.id])?;
            for r in &mut v {
                r["html"] = md::render(s(r, "body"), true).into();
                r["assets"] = db.rows("SELECT id,name,size FROM assets WHERE release=?1 ORDER BY name", params![num(&r["id"])])?.into();
                r["commit"] = git::resolve(&repo, &format!("tags/{}", s(r, "tag"))).ok().map(|c| git::commit_json(&c)).into();
            }
            v.into()
        }
        ("POST", ["releases"]) | ("PATCH", ["releases", _]) => {
            let b = req.json()?;
            if let Some(i) = p.get(1) {
                db.exec("UPDATE releases SET title=?3,body=?4,prerelease=?5 WHERE id=?1 AND repo=?2", params![id(i)?, rep.id, text(&b, "title", "title")?, s(&b, "body"), b["prerelease"] == true])?;
                json!({"id": id(i)?})
            } else {
                let tag = text(&b, "tag", "tag")?;
                let repo = rep.open()?;
                if db.count("SELECT COUNT(*) FROM releases WHERE repo=?1 AND tag=?2", params![rep.id, tag])? > 0 {
                    return fail(409, format!("There's already a release for “{tag}”"));
                }
                if repo.find_reference(&format!("refs/tags/{tag}")).is_err() {
                    make_tag(app, &repo, tag, if s(&b, "target").is_empty() { &rep.default } else { s(&b, "target") }, "")?;
                }
                let title = if s(&b, "title").is_empty() { tag } else { s(&b, "title") };
                let i = db.insert("INSERT INTO releases(repo,tag,title,body,prerelease,created) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![rep.id, tag, title, s(&b, "body"), b["prerelease"] == true, now()])?;
                app.log(rep.id, "release", &format!("released {title}"), &rep.link("/releases"))?;
                actions::released(app, rep, i, tag)?;
                json!({"id": i})
            }
        }
        ("DELETE", ["releases", i]) => {
            for a in db.rows("SELECT a.id FROM assets a JOIN releases r ON r.id=a.release WHERE r.id=?1 AND r.repo=?2", params![id(i)?, rep.id])? {
                let _ = std::fs::remove_file(app.data.join("files").join(format!("asset-{}", a["id"])));
            }
            db.exec("DELETE FROM releases WHERE id=?1 AND repo=?2", params![id(i)?, rep.id])?;
            json!({"ok": true})
        }
        ("POST", ["releases", i, "assets"]) => {
            let r = db.one("SELECT id FROM releases WHERE id=?1 AND repo=?2", params![id(i)?, rep.id], "Release")?;
            let a = db.insert("INSERT INTO assets(release,name,size) VALUES(?1,?2,?3)", params![num(&r["id"]), req.query("name"), req.body.len() as i64])?;
            if let Err(e) = std::fs::write(app.data.join("files").join(format!("asset-{a}")), &req.body) {
                db.exec("DELETE FROM assets WHERE id=?1", params![a])?;
                return Err(e.into());
            }
            json!({"id": a})
        }
        (_, ["assets", i]) if m == "GET" || m == "DELETE" => {
            let a = db.one("SELECT a.* FROM assets a JOIN releases r ON r.id=a.release WHERE a.id=?1 AND r.repo=?2", params![id(i)?, rep.id], "File")?;
            let f = app.data.join("files").join(format!("asset-{}", a["id"]));
            if m == "GET" {
                return Ok(Some(Resp::new(200, "application/octet-stream", std::fs::read(f)?).attachment(s(&a, "name"))));
            }
            db.exec("DELETE FROM assets WHERE id=?1", params![num(&a["id"])])?;
            let _ = std::fs::remove_file(f);
            json!({"ok": true})
        }

        ("GET", ["wiki"]) => db.rows(
            "SELECT w.title, (SELECT MAX(created) FROM wiki_revs WHERE page=w.id) updated FROM wiki w WHERE repo=?1 ORDER BY title<>'Home', title", params![rep.id])?.into(),
        ("GET", ["wiki", t]) => {
            let w = db.one("SELECT * FROM wiki WHERE repo=?1 AND title=?2", params![rep.id, t], "Page")?;
            let revs = db.rows("SELECT * FROM wiki_revs WHERE page=?1 ORDER BY id DESC", params![num(&w["id"])])?;
            let want = req.query("rev");
            let Some(r) = revs.iter().find(|r| want.is_empty() || r["id"].to_string() == want) else { return fail(404, "Revision not found") };
            json!({"title": w["title"], "body": r["body"], "html": md::render(s(r, "body"), false), "rev": r["id"], "latest": revs[0]["id"],
                "revs": revs.iter().map(|r| json!({"id": r["id"], "author": r["author"], "note": r["note"], "created": r["created"]})).collect::<Vec<_>>()})
        }
        ("PUT", ["wiki", t]) => {
            let b = req.json()?;
            let title = text(&b, "title", "title")?;
            if title.contains(['/', '\\', '#', '?', '%']) {
                return fail(400, "Page titles can't contain / \\ # ? or %");
            }
            let clash = |old: i64| db.count("SELECT COUNT(*) FROM wiki WHERE repo=?1 AND title=?2 AND id<>?3", params![rep.id, title, old]);
            let old = db.maybe("SELECT id FROM wiki WHERE repo=?1 AND title=?2", params![rep.id, t])?;
            let pid = old.as_ref().filter(|_| b["create"] != true).map(|o| num(&o["id"])).unwrap_or(0);
            if clash(pid)? > 0 {
                return fail(409, format!("There's already a page called “{title}”"));
            }
            let pid = if pid > 0 {
                db.exec("UPDATE wiki SET title=?2 WHERE id=?1", params![pid, title])?;
                pid
            } else {
                db.insert("INSERT INTO wiki(repo,title) VALUES(?1,?2)", params![rep.id, title])?
            };
            db.exec("INSERT INTO wiki_revs(page,body,author,note,created) VALUES(?1,?2,?3,?4,?5)", params![pid, b["body"].as_str().unwrap_or(""), app.me(), s(&b, "note"), now()])?;
            app.log(rep.id, "wiki", &format!("edited the wiki page {title}"), &rep.link(&format!("/wiki/{}", enc(title))))?;
            json!({"title": title})
        }
        ("DELETE", ["wiki", t]) => {
            db.exec("DELETE FROM wiki WHERE repo=?1 AND title=?2", params![rep.id, t])?;
            json!({"ok": true})
        }

        ("GET", ["board"]) => {
            let mut cols = db.rows("SELECT id,name FROM columns WHERE repo=?1 ORDER BY pos,id", params![rep.id])?;
            for c in &mut cols {
                let mut cards = db.rows(
                    "SELECT c.id,c.note,i.id issue_id,i.number,i.title,i.kind,i.state,i.draft FROM cards c LEFT JOIN issues i ON i.id=c.issue WHERE c.col=?1 ORDER BY c.pos,c.id", params![num(&c["id"])])?;
                for k in &mut cards {
                    if k["issue_id"].is_i64() {
                        k["labels"] = labels_of(app, num(&k["issue_id"]))?;
                    }
                }
                c["cards"] = cards.into();
            }
            cols.into()
        }
        ("POST", ["board", "columns"]) => {
            let b = req.json()?;
            json!({"id": db.insert("INSERT INTO columns(repo,name,pos) VALUES(?1,?2,(SELECT COALESCE(MAX(pos),0)+1 FROM columns WHERE repo=?1))", params![rep.id, text(&b, "name", "name")?])?})
        }
        ("PATCH", ["board", "columns", c]) => {
            db.exec("UPDATE columns SET name=?3 WHERE id=?1 AND repo=?2", params![id(c)?, rep.id, text(&req.json()?, "name", "name")?])?;
            json!({"ok": true})
        }
        ("DELETE", ["board", "columns", c]) => {
            db.exec("DELETE FROM columns WHERE id=?1 AND repo=?2", params![id(c)?, rep.id])?;
            json!({"ok": true})
        }
        ("POST", ["board", "cards"]) => {
            let b = req.json()?;
            let col = db.one("SELECT id FROM columns WHERE id=?1 AND repo=?2", params![b["col"].as_i64(), rep.id], "Column")?;
            let issue = match b["number"].as_i64() {
                Some(n) => {
                    let i = num(&get(app, rep, &n.to_string())?["id"]);
                    if db.count("SELECT COUNT(*) FROM cards WHERE issue=?1", params![i])? > 0 {
                        return fail(409, format!("#{n} is already on the board"));
                    }
                    Some(i)
                }
                None => {
                    text(&b, "note", "note")?;
                    None
                }
            };
            json!({"id": db.insert("INSERT INTO cards(col,pos,note,issue) VALUES(?1,(SELECT COALESCE(MAX(pos),0)+1 FROM cards WHERE col=?1),?2,?3)",
                params![num(&col["id"]), s(&b, "note"), issue])?})
        }
        ("PATCH", ["board", "cards", c]) => {
            let (b, c) = (req.json()?, id(c)?);
            db.one("SELECT c.id FROM cards c JOIN columns k ON k.id=c.col WHERE c.id=?1 AND k.repo=?2", params![c, rep.id], "Card")?;
            if b["note"].is_string() {
                db.exec("UPDATE cards SET note=?2 WHERE id=?1", params![c, text(&b, "note", "note")?])?;
            }
            if let Some(col) = b["col"].as_i64() {
                db.one("SELECT id FROM columns WHERE id=?1 AND repo=?2", params![col, rep.id], "Column")?;
                let mut order: Vec<i64> = db.rows("SELECT id FROM cards WHERE col=?1 AND id<>?2 ORDER BY pos,id", params![col, c])?.iter().map(|x| num(&x["id"])).collect();
                order.insert((b["index"].as_i64().unwrap_or(0).max(0) as usize).min(order.len()), c);
                for (i, k) in order.iter().enumerate() {
                    db.exec("UPDATE cards SET col=?2,pos=?3 WHERE id=?1", params![k, col, i as i64])?;
                }
            }
            json!({"ok": true})
        }
        ("DELETE", ["board", "cards", c]) => {
            db.exec("DELETE FROM cards WHERE id=?1 AND col IN (SELECT id FROM columns WHERE repo=?2)", params![id(c)?, rep.id])?;
            json!({"ok": true})
        }
        _ => return Ok(None),
    };
    Ok(Some(Resp::json(v)))
}

pub fn num(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn page(i: &Value) -> &'static str {
    if i["kind"] == "pull" { "pulls" } else { "issues" }
}

fn get(app: &App, rep: &Rep, n: &str) -> R<Value> {
    app.db.one("SELECT * FROM issues WHERE repo=?1 AND number=?2", params![rep.id, id(n)?], "Issue")
}

fn labels_of(app: &App, issue: i64) -> R<Value> {
    Ok(app.db.rows("SELECT l.id,l.name,l.color FROM labels l JOIN issue_labels x ON x.label=l.id WHERE x.issue=?1 ORDER BY l.name", params![issue])?.into())
}

const LIST: &str = "SELECT i.id,i.number,i.kind,i.title,i.state,i.author,i.created,i.updated,i.closed,i.pinned,i.draft,i.base,i.head,i.milestone,m.title milestone_title,
  (SELECT COUNT(*) FROM comments c WHERE c.issue=i.id AND c.kind<>'event') comments, r.name repo_name
  FROM issues i JOIN repos r ON r.id=i.repo LEFT JOIN milestones m ON m.id=i.milestone";

fn list(app: &App, repo: i64, kind: &str, q: &str) -> R<Value> {
    let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let mut v = app.db.rows(
        &format!("{LIST} WHERE i.repo=?1 AND (?2='' OR i.kind=?2) AND (?3='%%' OR i.title LIKE ?3 ESCAPE '\\' OR i.body LIKE ?3 ESCAPE '\\'
          OR EXISTS(SELECT 1 FROM comments c WHERE c.issue=i.id AND c.kind<>'event' AND c.body LIKE ?3 ESCAPE '\\')) ORDER BY i.pinned DESC, i.number DESC"),
        params![repo, kind, like])?;
    for i in &mut v {
        i["labels"] = labels_of(app, num(&i["id"]))?;
    }
    Ok(v.into())
}

pub fn all_issues(app: &App, kind: &str) -> R<Value> {
    let mut v = app.db.rows(&format!("{LIST} WHERE i.kind=?1 ORDER BY i.updated DESC LIMIT 1000"), params![kind])?;
    for i in &mut v {
        i["labels"] = labels_of(app, num(&i["id"]))?;
    }
    Ok(v.into())
}

fn event(app: &App, issue: i64, text: &str) -> R<()> {
    app.db.exec("INSERT INTO comments(issue,kind,body,author,created,updated) VALUES(?1,'event',?2,?3,?4,?4)", params![issue, text, app.me(), now()])?;
    Ok(())
}

/// `#12` references in some text.
fn refs(t: &str) -> Vec<i64> {
    let b = t.as_bytes();
    let mut v = vec![];
    for (i, _) in t.match_indices('#') {
        if i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'&' || b[i - 1] == b'/') {
            continue;
        }
        let n: String = t[i + 1..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = n.parse() {
            if !v.contains(&n) {
                v.push(n);
            }
        }
    }
    v
}

/// "fixes #12", "closes: #3", "resolved #4".
pub fn closing(t: &str) -> Vec<i64> {
    let l = t.to_lowercase();
    let mut v = vec![];
    for (i, _) in l.match_indices('#') {
        let before = l[..i].trim_end().trim_end_matches(':');
        let word = before.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
        if before.len() < i && matches!(word, "close" | "closes" | "closed" | "fix" | "fixes" | "fixed" | "resolve" | "resolves" | "resolved") {
            v.extend(refs(&l[i..]).first());
        }
    }
    v
}

fn mentions(app: &App, rep: &Rep, from: i64, text: &str) -> R<()> {
    for n in refs(text) {
        if n == from {
            continue;
        }
        if let Some(i) = app.db.maybe("SELECT id FROM issues WHERE repo=?1 AND number=?2", params![rep.id, n])? {
            let e = format!("mentioned this in #{from}");
            if app.db.count("SELECT COUNT(*) FROM comments WHERE issue=?1 AND kind='event' AND body=?2", params![num(&i["id"]), e])? == 0 {
                event(app, num(&i["id"]), &e)?;
            }
        }
    }
    Ok(())
}

fn insert(app: &App, rep: &Rep, kind: &str, b: &Value) -> R<(i64, i64)> {
    let title = text(b, "title", "title")?;
    let n = app.db.next_number(rep.id)?;
    let t = now();
    let i = app.db.insert(
        "INSERT INTO issues(repo,number,kind,title,body,author,created,updated,draft) VALUES(?1,?2,?3,?4,?5,?6,?7,?7,?8)",
        params![rep.id, n, kind, title, s(b, "body"), app.me(), t, b["draft"] == true])?;
    set_meta(app, rep, i, b)?;
    mentions(app, rep, n, s(b, "body"))?;
    Ok((i, n))
}

fn set_meta(app: &App, rep: &Rep, i: i64, b: &Value) -> R<()> {
    if let Some(l) = b["labels"].as_array() {
        app.db.exec("DELETE FROM issue_labels WHERE issue=?1", params![i])?;
        for l in l {
            app.db.exec("INSERT OR IGNORE INTO issue_labels SELECT ?1, id FROM labels WHERE id=?2 AND repo=?3", params![i, l.as_i64(), rep.id])?;
        }
    }
    if let Some(ms) = b.get("milestone") {
        app.db.exec("UPDATE issues SET milestone=(SELECT id FROM milestones WHERE id=?2 AND repo=?3) WHERE id=?1", params![i, ms.as_i64(), rep.id])?;
    }
    Ok(())
}

fn create_issue(app: &App, rep: &Rep, b: &Value) -> R<Value> {
    let (_, n) = insert(app, rep, "issue", b)?;
    app.log(rep.id, "issue", &format!("opened issue #{n} {}", s(b, "title")), &rep.link(&format!("/issues/{n}")))?;
    Ok(json!({"number": n}))
}

fn close(app: &App, rep: &Rep, i: &Value, how: &str) -> R<()> {
    let (id, n) = (num(&i["id"]), &i["number"]);
    app.db.exec("UPDATE issues SET state='closed', closed=?2, updated=?2 WHERE id=?1", params![id, now()])?;
    event(app, id, how)?;
    let what = if i["kind"] == "pull" { "pull request" } else { "issue" };
    app.log(rep.id, "close", &format!("closed {what} #{n} {}", s(i, "title")), &rep.link(&format!("/{}/{n}", page(i))))
}

fn patch_issue(app: &App, rep: &Rep, i: &Value, b: &Value) -> R<Value> {
    let id = num(&i["id"]);
    let db = &app.db;
    if b["title"].is_string() {
        let t = text(b, "title", "title")?;
        if t != s(i, "title") {
            db.exec("UPDATE issues SET title=?2 WHERE id=?1", params![id, t])?;
            event(app, id, &format!("changed the title from “{}” to “{t}”", s(i, "title")))?;
        }
    }
    if let Some(x) = b["body"].as_str() {
        db.exec("UPDATE issues SET body=?2 WHERE id=?1", params![id, x])?;
        mentions(app, rep, num(&i["number"]), x)?;
    }
    set_meta(app, rep, id, b)?;
    if let Some(x) = b["pinned"].as_bool() {
        db.exec("UPDATE issues SET pinned=?2 WHERE id=?1", params![id, x])?;
    }
    if let Some(x) = b["draft"].as_bool() {
        db.exec("UPDATE issues SET draft=?2 WHERE id=?1", params![id, x])?;
        event(app, id, if x { "turned this into a draft" } else { "marked this ready for review" })?;
    }
    match (s(b, "state"), s(i, "state")) {
        ("closed", "open") => {
            if i["kind"] == "pull" {
                // Remember what the diff looked like, even if the branches go away later.
                if let Ok(repo) = rep.open() {
                    snapshot(app, &repo, i)?;
                }
            }
            close(app, rep, i, "closed this")?
        }
        ("open", "closed") => {
            if i["kind"] == "pull" {
                let repo = rep.open()?;
                if git::branch_tip(&repo, s(i, "head")).is_none() || git::branch_tip(&repo, s(i, "base")).is_none() {
                    return fail(409, "One of its branches was deleted, so this can't be reopened");
                }
            }
            db.exec("UPDATE issues SET state='open', closed=NULL WHERE id=?1", params![id])?;
            event(app, id, "reopened this")?;
            app.log(rep.id, "reopen", &format!("reopened #{} {}", i["number"], s(i, "title")), &rep.link(&format!("/{}/{}", page(i), i["number"])))?;
        }
        _ => {}
    }
    db.exec("UPDATE issues SET updated=?2 WHERE id=?1", params![id, now()])?;
    Ok(json!({"ok": true}))
}

fn issue_json(app: &App, rep: &Rep, mut i: Value) -> R<Value> {
    let id = num(&i["id"]);
    i["html"] = md::render(s(&i, "body"), true).into();
    i["labels"] = labels_of(app, id)?;
    i["milestone_title"] = app.db.maybe("SELECT title FROM milestones WHERE id=?1", params![num(&i["milestone"])])?.map(|m| m["title"].clone()).into();
    let mut c = app.db.rows("SELECT * FROM comments WHERE issue=?1 ORDER BY id", params![id])?;
    for x in &mut c {
        if x["kind"] != "event" {
            x["html"] = md::render(s(x, "body"), true).into();
        }
    }
    i["timeline"] = c.into();
    if i["kind"] == "pull" && i["state"] == "open" {
        let repo = rep.open()?;
        let (b, h) = (git::branch_tip(&repo, s(&i, "base")), git::branch_tip(&repo, s(&i, "head")));
        i["merge"] = match (b, h) {
            (Some(b), Some(h)) => {
                let (bc, hc) = (repo.find_commit(b)?, repo.find_commit(h)?);
                let (ahead, behind) = repo.graph_ahead_behind(h, b)?;
                json!({"ok": true, "ahead": ahead, "behind": behind, "conflicts": git::conflicts(&repo, &bc, &hc)?})
            }
            (None, _) => json!({"ok": false, "gone": i["base"]}),
            _ => json!({"ok": false, "gone": i["head"]}),
        };
    } else if i["kind"] == "pull" {
        i["head_exists"] = rep.open().is_ok_and(|r| git::branch_tip(&r, s(&i, "head")).is_some()).into();
    }
    Ok(i)
}

fn create_pull(app: &App, rep: &Rep, b: &Value) -> R<Value> {
    text(b, "title", "title")?;
    let (base, head) = (text(b, "base", "base branch")?, text(b, "head", "compare branch")?);
    let repo = rep.open()?;
    let (Some(bo), Some(ho)) = (git::branch_tip(&repo, base), git::branch_tip(&repo, head)) else {
        return fail(404, "Both sides of a pull request need to be branches");
    };
    if repo.graph_ahead_behind(ho, bo)?.0 == 0 {
        return fail(400, format!("“{head}” has nothing that isn't already in “{base}”"));
    }
    if let Some(x) = app.db.maybe("SELECT number FROM issues WHERE repo=?1 AND kind='pull' AND state='open' AND base=?2 AND head=?3", params![rep.id, base, head])? {
        return fail(409, format!("Pull request #{} is already open for these branches", x["number"]));
    }
    let (i, n) = insert(app, rep, "pull", b)?;
    app.db.exec("UPDATE issues SET base=?2, head=?3 WHERE id=?1", params![i, base, head])?;
    app.log(rep.id, "pull", &format!("opened pull request #{n} {}", s(b, "title")), &rep.link(&format!("/pulls/{n}")))?;
    Ok(json!({"number": n}))
}

/// Record the commits a pull request covers and keep them alive with a ref, like GitHub does.
fn snapshot(app: &App, repo: &Repository, i: &Value) -> R<()> {
    if let (Some(b), Some(h)) = (git::branch_tip(repo, s(i, "base")), git::branch_tip(repo, s(i, "head"))) {
        app.db.exec("UPDATE issues SET base_oid=?2, head_oid=?3 WHERE id=?1", params![num(&i["id"]), b.to_string(), h.to_string()])?;
        repo.reference(&format!("refs/pull/{}/head", i["number"]), h, true, "pull request")?;
    }
    Ok(())
}

fn pull_changes(app: &App, rep: &Rep, n: &str, req: &Req) -> R<Value> {
    let i = get(app, rep, n)?;
    let repo = rep.open()?;
    let (b, h) = if i["state"] == "open" { ("base", "head") } else { ("base_oid", "head_oid") };
    if s(&i, b).is_empty() || s(&i, h).is_empty() {
        return fail(404, "The commits of this pull request are no longer available");
    }
    let (b, h) = (git::resolve(&repo, s(&i, b))?, git::resolve(&repo, s(&i, h))?);
    git::compare(&repo, &b, &h, req.query("path"), req.query("ws") == "1")
}

fn merge(app: &App, rep: &Rep, n: &str, b: &Value) -> R<Value> {
    let i = get(app, rep, n)?;
    if i["kind"] != "pull" || i["state"] != "open" {
        return fail(409, "This pull request isn't open");
    }
    if i["draft"] == 1 {
        return fail(409, "This is still a draft. Mark it ready for review first.");
    }
    let _g = app.git_lock.lock().unwrap_or_else(|e| e.into_inner());
    let repo = rep.open()?;
    let Some(h) = git::branch_tip(&repo, s(&i, "head")) else { return fail(409, "The branch was deleted") };
    let how = match s(b, "method") {
        x @ ("squash" | "rebase") => x,
        _ => "merge",
    };
    let msg = match s(b, "message") {
        "" => format!("Merge pull request #{n} from {}\n\n{}", s(&i, "head"), s(&i, "title")),
        m => m.to_string(),
    };
    snapshot(app, &repo, &i)?;
    let oid = git::merge(&repo, &app.sig()?, s(&i, "base"), h, how, &msg)?;
    merged(app, rep, &i, &oid.to_string())?;
    Ok(json!({"oid": oid.to_string()}))
}

fn merged(app: &App, rep: &Rep, i: &Value, oid: &str) -> R<()> {
    let id = num(&i["id"]);
    app.db.exec("UPDATE issues SET state='merged', closed=?2, updated=?2, merge_oid=?3 WHERE id=?1", params![id, now(), oid])?;
    event(app, id, &format!("merged this into {} as {}", s(i, "base"), &oid[..7]))?;
    app.log(rep.id, "merge", &format!("merged pull request #{} {}", i["number"], s(i, "title")), &rep.link(&format!("/pulls/{}", i["number"])))?;
    if s(i, "base") == rep.default {
        close_all(app, rep, &closing(&format!("{}\n{}", s(i, "title"), s(i, "body"))), &format!("closed this with #{}", i["number"]))?;
    }
    Ok(())
}

fn close_all(app: &App, rep: &Rep, list: &[i64], how: &str) -> R<()> {
    for n in list {
        if let Some(i) = app.db.maybe("SELECT * FROM issues WHERE repo=?1 AND number=?2 AND kind='issue' AND state='open'", params![rep.id, n])? {
            close(app, rep, &i, how)?;
        }
    }
    Ok(())
}

/// Catch up with commits made anywhere: here, in an editor, or with git on the command line.
pub fn sync(app: &App, rep: &Rep, repo: &Repository) -> R<()> {
    // Pull requests whose branch was merged by hand.
    for i in app.db.rows("SELECT * FROM issues WHERE repo=?1 AND kind='pull' AND state='open'", params![rep.id])? {
        if let (Some(b), Some(h)) = (git::branch_tip(repo, s(&i, "base")), git::branch_tip(repo, s(&i, "head"))) {
            if b == h || repo.graph_descendant_of(b, h)? {
                // The last recorded tip lets the diff be shown from before the merge.
                let before = git2::Oid::from_str(s(&i, "base_oid")).ok().filter(|o| *o != b && repo.find_commit(*o).is_ok());
                let base = before.or_else(|| repo.find_commit(b).ok().filter(|c| c.parent_count() > 1).and_then(|c| c.parent_id(0).ok())).unwrap_or(b);
                app.db.exec("UPDATE issues SET base_oid=?2, head_oid=?3 WHERE id=?1", params![num(&i["id"]), base.to_string(), h.to_string()])?;
                merged(app, rep, &i, &b.to_string())?;
            } else if s(&i, "head_oid") != h.to_string() || s(&i, "base_oid") != b.to_string() {
                snapshot(app, repo, &i)?;
            }
        }
    }
    let Some(tip) = git::branch_tip(repo, &rep.default) else { return Ok(()) };
    let last = s(&rep.row, "last_tip");
    if last == tip.to_string() {
        return Ok(());
    }
    app.db.exec("UPDATE repos SET last_tip=?2 WHERE id=?1", params![rep.id, tip.to_string()])?;
    let old = git2::Oid::from_str(last).ok().filter(|o| !last.is_empty() && repo.find_commit(*o).is_ok());
    if last.is_empty() || old.is_none() {
        return app.touch(rep.id);
    }
    let new = git::between(repo, old, tip, 500)?;
    if new.is_empty() {
        return Ok(());
    }
    let first = s(&new[0], "summary").to_string();
    let (txt, link) = if new.len() == 1 {
        (format!("committed “{first}” to {}", rep.default), rep.link(&format!("/commit/{tip}")))
    } else {
        (format!("added {} commits to {}, latest “{first}”", new.len(), rep.default), rep.link(&format!("/commits/{}", enc(&rep.default))))
    };
    app.log(rep.id, "push", &txt, &link)?;
    for c in &new {
        let list = closing(&format!("{}\n{}", s(c, "summary"), s(c, "body")));
        close_all(app, rep, &list, &format!("closed this in {}", s(c, "short")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keywords() {
        assert_eq!(closing("Fixes #12 and closes: #3, see #9, prefix #4"), vec![12, 3]);
        assert_eq!(refs("a#1 #2 (#3) &#39; x/#5 #2"), vec![2, 3]);
        assert_eq!(closing("héllo fixes #7"), vec![7]);
    }
}
