//! Everything that touches git objects. All in-process through libgit2: no git.exe needed.
use crate::http::{fail, fail_code, R};
use git2::{build::CheckoutBuilder, *};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};

pub fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

pub fn open(path: &str) -> R<Repository> {
    match Repository::open(path) {
        Ok(r) => Ok(r),
        Err(e) => fail_code(410, "missing", format!("Can't open the repository at {path}: {}", e.message())),
    }
}

/// Branch, tag or (possibly short) commit id to commit.
pub fn resolve<'r>(repo: &'r Repository, name: &str) -> R<Commit<'r>> {
    for prefix in ["refs/heads/", "refs/tags/", "refs/"] {
        if let Ok(r) = repo.find_reference(&format!("{prefix}{name}")) {
            if let Ok(c) = r.peel_to_commit() {
                return Ok(c);
            }
        }
    }
    if name.len() >= 4 && name.len() <= 40 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        if let Ok(c) = repo.find_commit_by_prefix(name) {
            return Ok(c);
        }
    }
    fail_code(404, "no_ref", format!("There's no branch, tag or commit called “{name}”"))
}

pub fn branch_tip(repo: &Repository, name: &str) -> Option<Oid> {
    repo.find_reference(&format!("refs/heads/{name}")).ok()?.peel_to_commit().ok().map(|c| c.id())
}

pub fn head_branch(repo: &Repository) -> String {
    repo.find_reference("HEAD")
        .ok()
        .and_then(|h| h.symbolic_target_bytes().map(lossy))
        .and_then(|t| t.strip_prefix("refs/heads/").map(String::from))
        .unwrap_or_default()
}

pub fn branch_names(repo: &Repository) -> R<Vec<String>> {
    let mut v = vec![];
    for b in repo.branches(Some(BranchType::Local))? {
        v.push(lossy(b?.0.name_bytes()?));
    }
    v.sort();
    Ok(v)
}

pub fn guess_default(repo: &Repository) -> String {
    for n in ["main", "master"] {
        if branch_tip(repo, n).is_some() {
            return n.into();
        }
    }
    let h = head_branch(repo);
    if branch_tip(repo, &h).is_some() {
        return h;
    }
    branch_names(repo).ok().and_then(|b| b.into_iter().next()).unwrap_or(if h.is_empty() { "main".into() } else { h })
}

fn person(sg: &Signature) -> Value {
    json!({"name": lossy(sg.name_bytes()), "email": lossy(sg.email_bytes())})
}

pub fn commit_json(c: &Commit) -> Value {
    let msg = lossy(c.message_bytes());
    let msg = msg.trim();
    let (summary, body) = msg.split_once('\n').unwrap_or((msg, ""));
    let id = c.id().to_string();
    json!({
        "oid": id, "short": &id[..7], "summary": summary.trim(), "body": body.trim(),
        "author": person(&c.author()), "committer": person(&c.committer()),
        "time": c.author().when().seconds(),
        "parents": c.parent_ids().map(|p| p.to_string()).collect::<Vec<_>>(),
    })
}

/// Object at a path inside a commit. `""` is the root tree.
pub fn at(c: &Commit, path: &str) -> Option<(Oid, i32)> {
    if path.is_empty() {
        return Some((c.tree_id(), 0o040000));
    }
    c.tree().ok()?.get_path(Path::new(path)).ok().map(|e| (e.id(), e.filemode()))
}

pub fn tree(repo: &Repository, c: &Commit, path: &str) -> R<Vec<Value>> {
    let Some((oid, _)) = at(c, path) else { return fail(404, format!("“{path}” doesn't exist here")) };
    let Ok(t) = repo.find_tree(oid) else { return fail_code(400, "not_dir", "That's a file, not a folder") };
    let odb = repo.odb()?;
    let mut v: Vec<Value> = t
        .iter()
        .map(|e| {
            let name = lossy(e.name_bytes());
            let kind = match e.filemode() {
                0o040000 => "dir",
                0o160000 => "submodule",
                0o120000 => "link",
                _ => "file",
            };
            let size = if kind == "file" { odb.read_header(e.id()).map(|h| h.0).unwrap_or(0) } else { 0 };
            let p = if path.is_empty() { name.clone() } else { format!("{path}/{name}") };
            json!({"name": name, "path": p, "type": kind, "size": size})
        })
        .collect();
    v.sort_by_key(|e| (e["type"] != "dir", e["name"].as_str().unwrap_or("").to_lowercase()));
    Ok(v)
}

/// For every entry in a folder, the most recent commit that changed it.
pub fn last_commits(repo: &Repository, tip: &Commit, path: &str) -> R<Value> {
    let entries = |c: &Commit| -> HashMap<Vec<u8>, Oid> {
        at(c, path)
            .and_then(|(o, _)| repo.find_tree(o).ok())
            .map(|t| t.iter().map(|e| (e.name_bytes().to_vec(), e.id())).collect())
            .unwrap_or_default()
    };
    let mut want = entries(tip);
    let mut out = serde_json::Map::new();
    let mut walk = repo.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    walk.push(tip.id())?;
    let start = Instant::now();
    for oid in walk {
        if want.is_empty() || start.elapsed() > Duration::from_secs(4) {
            break;
        }
        let c = repo.find_commit(oid?)?;
        let here = at(&c, path).map(|x| x.0);
        let parents: Vec<Commit> = c.parents().collect();
        if here.is_none() || parents.iter().any(|p| at(p, path).map(|x| x.0) == here) {
            continue;
        }
        let mine = entries(&c);
        let theirs: Vec<_> = parents.iter().map(&entries).collect();
        let done: Vec<Vec<u8>> = want
            .iter()
            .filter(|(n, o)| mine.get(*n) == Some(o) && theirs.iter().all(|t| t.get(*n) != Some(o)))
            .map(|(n, _)| n.clone())
            .collect();
        for n in done {
            want.remove(&n);
            out.insert(lossy(&n), commit_json(&c));
        }
    }
    Ok(out.into())
}

pub fn commits(repo: &Repository, tip: &Commit, path: &str, author: &str, skip: usize, limit: usize) -> R<Value> {
    let mut walk = repo.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    walk.push(tip.id())?;
    let (mut seen, mut list, mut more) = (0, vec![], false);
    let author = author.to_lowercase();
    for oid in walk {
        let c = repo.find_commit(oid?)?;
        if !path.is_empty() {
            let here = at(&c, path);
            let changed = if c.parent_count() == 0 { here.is_some() } else { c.parents().all(|p| at(&p, path) != here) };
            if !changed {
                continue;
            }
        }
        if !author.is_empty() {
            let a = c.author();
            if !lossy(a.name_bytes()).to_lowercase().contains(&author) && !lossy(a.email_bytes()).to_lowercase().contains(&author) {
                continue;
            }
        }
        seen += 1;
        if seen <= skip {
            continue;
        }
        if list.len() == limit {
            more = true;
            break;
        }
        list.push(commit_json(&c));
    }
    Ok(json!({"commits": list, "more": more}))
}

pub fn count_commits(repo: &Repository, tip: Oid) -> R<usize> {
    let mut w = repo.revwalk()?;
    w.push(tip)?;
    Ok(w.count())
}

/// Commits reachable from `head` but not `base`, newest first.
pub fn between(repo: &Repository, base: Option<Oid>, head: Oid, limit: usize) -> R<Vec<Value>> {
    let mut w = repo.revwalk()?;
    w.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    w.push(head)?;
    if let Some(b) = base {
        w.hide(b)?;
    }
    let mut v = vec![];
    for o in w.take(limit) {
        v.push(commit_json(&repo.find_commit(o?)?));
    }
    Ok(v)
}

pub fn diff_opts() -> DiffOptions {
    let mut o = DiffOptions::new();
    o.context_lines(3).include_typechange(true);
    o
}

pub fn diff_trees(repo: &Repository, a: Option<&Tree>, b: Option<&Tree>, only: &str, ignore_ws: bool) -> R<Value> {
    let mut o = diff_opts();
    o.ignore_whitespace(ignore_ws);
    if !only.is_empty() {
        o.pathspec(only)?.disable_pathspec_match(true);
    }
    diff_json(repo.diff_tree_to_tree(a, b, Some(&mut o))?, !only.is_empty())
}

pub fn diff_json(mut diff: Diff, full: bool) -> R<Value> {
    diff.find_similar(Some(DiffFindOptions::new().renames(true)))?;
    let stats = diff.stats()?;
    let (mut files, mut shown) = (vec![], 0usize);
    let n = diff.deltas().len();
    for i in 0..n.min(1000) {
        let patch = Patch::from_diff(&diff, i)?;
        let Some(d) = diff.get_delta(i) else { continue };
        let p = |f: DiffFile| f.path_bytes().map(lossy).unwrap_or_default();
        let status = match d.status() {
            Delta::Added | Delta::Untracked => "added",
            Delta::Deleted => "deleted",
            Delta::Renamed => "renamed",
            _ => "modified",
        };
        let mut f = json!({"path": p(d.new_file()), "old_path": p(d.old_file()), "status": status, "adds": 0, "dels": 0,
            "binary": true, "hunks": [],
            "mode_changed": status == "modified" && d.old_file().mode() != d.new_file().mode()});
        if let Some(p) = patch {
            let (_, a, r) = p.line_stats()?;
            f["adds"] = a.into();
            f["dels"] = r.into();
            f["binary"] = d.flags().contains(DiffFlags::BINARY).into();
            shown += a + r;
            if !full && (a + r > 1200 || shown > 12000) {
                f["large"] = true.into();
            } else {
                let mut hunks = vec![];
                for h in 0..p.num_hunks() {
                    let (hunk, count) = p.hunk(h)?;
                    let mut lines = vec![];
                    for l in 0..count {
                        let line = p.line_in_hunk(h, l)?;
                        let o = line.origin();
                        if !matches!(o, '+' | '-' | ' ') {
                            lines.push(json!({"t": "\\", "s": "No newline at end of file"}));
                            continue;
                        }
                        let text = lossy(line.content());
                        lines.push(json!({"t": o.to_string(), "o": line.old_lineno(), "n": line.new_lineno(),
                            "s": text.trim_end_matches(['\n', '\r'])}));
                    }
                    hunks.push(json!({"head": lossy(hunk.header()).trim_end(), "lines": lines}));
                }
                f["hunks"] = hunks.into();
            }
        }
        files.push(f);
    }
    Ok(json!({"files": files, "adds": stats.insertions(), "dels": stats.deletions(), "total": n}))
}

pub fn compare(repo: &Repository, base: &Commit, head: &Commit, only: &str, ws: bool) -> R<Value> {
    let mb = repo.merge_base(base.id(), head.id()).ok();
    let mb_tree = mb.and_then(|o| repo.find_commit(o).ok()).and_then(|c| c.tree().ok());
    let (ahead, behind) = repo.graph_ahead_behind(head.id(), base.id())?;
    Ok(json!({
        "merge_base": mb.map(|o| o.to_string()), "ahead": ahead, "behind": behind,
        "base_oid": base.id().to_string(), "head_oid": head.id().to_string(),
        "commits": between(repo, Some(base.id()), head.id(), 250)?,
        "diff": diff_trees(repo, mb_tree.as_ref(), Some(&head.tree()?), only, ws)?,
    }))
}

/// Paths that would conflict when merging `head` into `base`.
pub fn conflicts(repo: &Repository, base: &Commit, head: &Commit) -> R<Vec<String>> {
    conflict_paths(&repo.merge_commits(base, head, None)?)
}

fn conflict_paths(ix: &Index) -> R<Vec<String>> {
    let mut v = vec![];
    if ix.has_conflicts() {
        for c in ix.conflicts()? {
            let c = c?;
            if let Some(e) = c.our.or(c.their).or(c.ancestor) {
                v.push(lossy(&e.path));
            }
        }
        v.sort();
        v.dedup();
    }
    Ok(v)
}

/// Move a branch to a new commit. When that branch is what's checked out in the user's folder,
/// update the folder first with a SAFE checkout: files with unsaved work make this fail instead
/// of being overwritten.
pub fn advance(repo: &Repository, branch: &str, old: Option<Oid>, new: Oid, why: &str) -> R<()> {
    let refname = format!("refs/heads/{branch}");
    if !Reference::is_valid_name(&refname) {
        return fail(400, format!("“{branch}” isn't a valid branch name"));
    }
    if branch_tip(repo, branch) != old {
        return fail(409, "The branch changed in the meantime. Reload and try again.");
    }
    if !repo.is_bare() && head_branch(repo) == branch {
        if repo.state() != RepositoryState::Clean {
            return fail(409, "A merge or rebase is in progress in this repository's folder. Finish it first.");
        }
        let commit = repo.find_commit(new)?;
        if let Err(e) = repo.checkout_tree(commit.as_object(), Some(CheckoutBuilder::new().safe())) {
            if e.code() == ErrorCode::Conflict {
                return fail_code(409, "dirty", format!(
                    "“{branch}” is checked out in your folder with uncommitted changes to the same files. Commit them from the Changes tab first, then try again."));
            }
            return Err(e.into());
        }
    } else if other_worktree_has(repo, branch) {
        return fail(409, format!("“{branch}” is checked out in another worktree"));
    }
    match old {
        Some(o) => repo.reference_matching(&refname, new, true, o, why)?,
        None => repo.reference(&refname, new, false, why)?,
    };
    Ok(())
}

fn other_worktree_has(repo: &Repository, branch: &str) -> bool {
    let Ok(list) = std::fs::read_dir(repo.commondir().join("worktrees")) else { return false };
    let want = format!("ref: refs/heads/{branch}");
    let own = repo.path().join("HEAD");
    list.flatten()
        .map(|e| e.path().join("HEAD"))
        .chain((!repo.is_bare() && repo.is_worktree()).then(|| repo.commondir().join("HEAD")))
        .filter(|p| *p != own)
        .any(|p| std::fs::read_to_string(p).is_ok_and(|s| s.trim() == want))
}

pub enum Change {
    Put { path: String, data: Vec<u8> },
    Delete { path: String },
    Move { from: String, to: String },
}

pub fn check_path(p: &str) -> R<()> {
    let bad = p.is_empty()
        || p.len() > 1000
        || p.contains(['\\', '\0', ':', '*', '?', '"', '<', '>', '|', '\n', '\r'])
        || p.split('/').any(|s| s.is_empty() || s == "." || s == ".." || s.eq_ignore_ascii_case(".git") || s.ends_with(['.', ' ']));
    if bad {
        return fail(400, format!("“{p}” isn't a valid file path"));
    }
    Ok(())
}

pub fn commit_changes(repo: &Repository, sig: &Signature, from: &str, to: &str, message: &str, changes: Vec<Change>) -> R<Oid> {
    let parent = match branch_tip(repo, from) {
        Some(o) => Some(repo.find_commit(o)?),
        None if repo.is_empty()? || branch_names(repo)?.is_empty() => None,
        None => return fail(404, format!("There's no branch called “{from}”")),
    };
    let mut ix = Index::new()?;
    if let Some(p) = &parent {
        ix.read_tree(&p.tree()?)?;
    }
    for ch in changes {
        match ch {
            Change::Put { path, data } => {
                check_path(&path)?;
                let old = ix.get_path(Path::new(&path), 0);
                let mode = old.map(|e| e.mode).filter(|m| *m == 0o100755).unwrap_or(0o100644);
                ix.add(&entry(&path, repo.blob(&data)?, mode))?;
            }
            Change::Delete { path } => {
                let dir = format!("{path}/");
                let hits: Vec<Vec<u8>> =
                    ix.iter().map(|e| e.path).filter(|p| *p == path.as_bytes() || p.starts_with(dir.as_bytes())).collect();
                if hits.is_empty() {
                    return fail(404, format!("“{path}” doesn't exist"));
                }
                for h in hits {
                    ix.remove(Path::new(&lossy(&h)), 0)?;
                }
            }
            Change::Move { from, to } => {
                check_path(&to)?;
                if ix.get_path(Path::new(&to), 0).is_some() {
                    return fail(409, format!("“{to}” already exists"));
                }
                let Some(e) = ix.get_path(Path::new(&from), 0) else { return fail(404, format!("“{from}” doesn't exist")) };
                ix.remove(Path::new(&from), 0)?;
                ix.add(&entry(&to, e.id, e.mode))?;
            }
        }
    }
    let tree = repo.find_tree(ix.write_tree_to(repo)?)?;
    if parent.as_ref().is_some_and(|p| p.tree_id() == tree.id()) {
        return fail(400, "Nothing changed, so there's nothing to commit");
    }
    let parents: Vec<&Commit> = parent.iter().collect();
    if to != from && branch_tip(repo, to).is_some() {
        return fail(409, format!("A branch called “{to}” already exists"));
    }
    let oid = repo.commit(None, sig, sig, message, &tree, &parents)?;
    let old = if to == from { parent.as_ref().map(|p| p.id()) } else { None };
    advance(repo, to, old, oid, &format!("commit: {message}"))?;
    Ok(oid)
}

fn entry(path: &str, id: Oid, mode: u32) -> IndexEntry {
    let t = IndexTime::new(0, 0);
    IndexEntry { ctime: t, mtime: t, dev: 0, ino: 0, mode, uid: 0, gid: 0, file_size: 0, id, flags: 0, flags_extended: 0, path: path.into() }
}

/// Merge `head` into the tip of branch `base`. Everything is computed in memory first, so a
/// conflict never leaves the repository half-merged.
pub fn merge(repo: &Repository, sig: &Signature, base: &str, head: Oid, how: &str, message: &str) -> R<Oid> {
    let Some(tip) = branch_tip(repo, base) else { return fail(404, format!("There's no branch called “{base}”")) };
    let (b, h) = (repo.find_commit(tip)?, repo.find_commit(head)?);
    if repo.graph_ahead_behind(head, tip)?.0 == 0 {
        return fail(400, "There's nothing to merge");
    }
    let clash = |p: Vec<String>| fail_code(409, "conflict", format!("Merge conflict in {}", p.join(", ")));
    let new = if how == "rebase" {
        let (up, br) = (repo.find_annotated_commit(tip)?, repo.find_annotated_commit(head)?);
        let mut rb = repo.rebase(Some(&br), Some(&up), None, Some(RebaseOptions::new().inmemory(true)))?;
        let mut last = tip;
        while let Some(op) = rb.next() {
            op?;
            let ix = rb.inmemory_index()?;
            if ix.has_conflicts() {
                return clash(conflict_paths(&ix)?);
            }
            match rb.commit(None, sig, None) {
                Ok(o) => last = o,
                Err(e) if e.code() == ErrorCode::Applied => {}
                Err(e) => return Err(e.into()),
            }
        }
        last
    } else {
        let mut ix = repo.merge_commits(&b, &h, None)?;
        if ix.has_conflicts() {
            return clash(conflict_paths(&ix)?);
        }
        let t = repo.find_tree(ix.write_tree_to(repo)?)?;
        let parents: Vec<&Commit> = if how == "squash" { vec![&b] } else { vec![&b, &h] };
        repo.commit(None, sig, sig, message, &t, &parents)?
    };
    advance(repo, base, Some(tip), new, &format!("merge ({how})"))?;
    Ok(new)
}

fn need_worktree(repo: &Repository) -> R<()> {
    if repo.is_bare() {
        return fail(400, "This is a bare repository, so it has no working folder");
    }
    Ok(())
}

pub fn status(repo: &Repository) -> R<Value> {
    need_worktree(repo)?;
    let mut o = StatusOptions::new();
    o.include_untracked(true).recurse_untracked_dirs(true).exclude_submodules(true);
    let list = repo.statuses(Some(&mut o))?;
    let files: Vec<Value> = list
        .iter()
        .take(2000)
        .map(|e| {
            let s = e.status();
            let k = if s.is_conflicted() {
                "conflict"
            } else if s.is_wt_deleted() || s.is_index_deleted() {
                "deleted"
            } else if s.is_wt_new() || s.is_index_new() {
                "added"
            } else {
                "modified"
            };
            json!({"path": lossy(e.path_bytes()), "status": k})
        })
        .collect();
    Ok(json!({"files": files, "total": list.len(), "branch": head_branch(repo), "clean": repo.state() == RepositoryState::Clean}))
}

pub fn worktree_diff(repo: &Repository, path: &str) -> R<Value> {
    need_worktree(repo)?;
    let head = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let mut o = diff_opts();
    o.include_untracked(true).recurse_untracked_dirs(true).show_untracked_content(true);
    o.pathspec(path)?.disable_pathspec_match(true);
    diff_json(repo.diff_tree_to_workdir_with_index(head.as_ref(), Some(&mut o))?, false)
}

/// Commit just the chosen files from the working folder (like `git commit --only`).
pub fn worktree_commit(repo: &Repository, sig: &Signature, message: &str, paths: &[String]) -> R<Oid> {
    need_worktree(repo)?;
    if repo.state() != RepositoryState::Clean {
        return fail(409, "A merge or rebase is in progress in this folder. Finish it with git first.");
    }
    let mut ix = repo.index()?;
    if ix.has_conflicts() {
        return fail(409, "There are unresolved conflicts in this folder");
    }
    let branch = head_branch(repo);
    if branch.is_empty() {
        return fail(409, "The folder isn't on a branch (detached HEAD). Switch to a branch first.");
    }
    let root = repo.workdir().unwrap().to_path_buf();
    let parent = branch_tip(repo, &branch).map(|o| repo.find_commit(o)).transpose()?;
    let mut tree = Index::new()?;
    if let Some(p) = &parent {
        tree.read_tree(&p.tree()?)?;
    }
    for p in paths {
        let rel = Path::new(p);
        if let Ok(AttrValue::String(f)) = repo.get_attr(rel, "filter", AttrCheckFlags::default()).map(AttrValue::from_string) {
            if f == "lfs" {
                return fail(400, format!("“{p}” uses Git LFS. Please commit it with git itself."));
            }
        }
        if std::fs::symlink_metadata(root.join(rel)).is_ok_and(|m| !m.is_dir()) {
            ix.add_path(rel)?;
            let Some(e) = ix.get_path(rel, 0) else { return fail(500, format!("Couldn't add “{p}”")) };
            tree.add(&e)?;
        } else {
            let _ = ix.remove(rel, 0);
            if tree.get_path(rel, 0).is_some() {
                tree.remove(rel, 0)?;
            }
        }
    }
    let t = repo.find_tree(tree.write_tree_to(repo)?)?;
    if parent.as_ref().is_some_and(|p| p.tree_id() == t.id()) {
        return fail(400, "Those files have no changes to commit");
    }
    let parents: Vec<&Commit> = parent.iter().collect();
    let oid = repo.commit(Some("HEAD"), sig, sig, message, &t, &parents)?;
    ix.write()?;
    Ok(oid)
}

pub fn switch(repo: &Repository, branch: &str) -> R<()> {
    need_worktree(repo)?;
    if repo.state() != RepositoryState::Clean {
        return fail(409, "A merge or rebase is in progress in this folder. Finish it first.");
    }
    let Some(o) = branch_tip(repo, branch) else { return fail(404, format!("There's no branch called “{branch}”")) };
    if other_worktree_has(repo, branch) {
        return fail(409, format!("“{branch}” is checked out in another worktree"));
    }
    let c = repo.find_commit(o)?;
    if let Err(e) = repo.checkout_tree(c.as_object(), Some(CheckoutBuilder::new().safe())) {
        if e.code() == ErrorCode::Conflict {
            return fail_code(409, "dirty", "You have uncommitted changes that switching would overwrite. Commit them first.");
        }
        return Err(e.into());
    }
    repo.set_head(&format!("refs/heads/{branch}"))?;
    Ok(())
}

pub fn blame(repo: &Repository, c: &Commit, path: &str) -> R<Vec<Value>> {
    let mut o = BlameOptions::new();
    o.newest_commit(c.id());
    let b = repo.blame_file(Path::new(path), Some(&mut o))?;
    let mut cache: HashMap<Oid, Value> = HashMap::new();
    let mut out = vec![];
    for h in b.iter() {
        let id = h.final_commit_id();
        let cj = cache.entry(id).or_insert_with(|| repo.find_commit(id).map(|c| commit_json(&c)).unwrap_or(Value::Null)).clone();
        out.push(json!({"start": h.final_start_line(), "lines": h.lines_in_hunk(), "commit": cj}));
    }
    Ok(out)
}

/// Visit every blob below a tree. Return false from `f` to stop.
pub fn walk_files(t: &Tree, mut f: impl FnMut(&str, &TreeEntry) -> bool) -> R<()> {
    let r = t.walk(TreeWalkMode::PreOrder, |dir, e| {
        if e.kind() == Some(ObjectType::Blob) {
            let p = format!("{}{}", dir, lossy(e.name_bytes()));
            if !f(&p, e) {
                return TreeWalkResult::Abort;
            }
        }
        TreeWalkResult::Ok
    });
    match r {
        Err(e) if e.code() == ErrorCode::User => Ok(()),
        r => Ok(r?),
    }
}

pub fn is_binary(b: &[u8]) -> bool {
    b.iter().take(8000).any(|c| *c == 0)
}

const LANGS: &[(&str, &str, &str)] = &[
    ("Rust", "#E8B196", "rs"), ("C", "#B9B5C9", "c h"), ("C++", "#F2A9C4", "cpp cc cxx hpp hh hxx ino"), ("C#", "#A9D3A5", "cs"),
    ("Python", "#9DBFE3", "py pyw pyi"), ("JavaScript", "#F5DE8D", "js mjs cjs jsx"), ("TypeScript", "#8FB6E0", "ts tsx mts cts"),
    ("HTML", "#F2B09A", "html htm"), ("CSS", "#B9A5DC", "css"), ("SCSS", "#E5A5C0", "scss sass less"), ("Go", "#97D8E3", "go"),
    ("Java", "#E0B27F", "java"), ("Kotlin", "#CDB1F2", "kt kts"), ("Swift", "#F7B596", "swift"), ("Ruby", "#DB9A9A", "rb"),
    ("PHP", "#AFB4DB", "php"), ("Shell", "#BFE3A8", "sh bash zsh"), ("PowerShell", "#93B3D9", "ps1 psm1"), ("Batchfile", "#CFE0A0", "bat cmd"),
    ("Lua", "#9F9FDB", "lua"), ("Dart", "#96DAD5", "dart"), ("Vue", "#A3DDBF", "vue"), ("Svelte", "#F7AF99", "svelte"),
    ("SQL", "#EBCB9A", "sql"), ("R", "#A5C3E8", "r"), ("Haskell", "#BDB0D9", "hs"), ("Scala", "#E3A0A0", "scala"),
    ("Zig", "#F5CB8B", "zig"), ("GLSL", "#A6BFD6", "glsl vert frag hlsl wgsl"), ("GDScript", "#A0C4CF", "gd"), ("Assembly", "#D3C5A0", "asm s"),
    ("Elixir", "#C3A9D1", "ex exs"), ("Visual Basic", "#B3B3E6", "vb"), ("F#", "#D6B3E3", "fs fsx"), ("Perl", "#A9CFE0", "pl pm"), ("Nix", "#B3C6F2", "nix"),
];

pub fn languages(repo: &Repository, c: &Commit) -> R<Value> {
    let odb = repo.odb()?;
    let mut sizes: HashMap<usize, usize> = HashMap::new();
    walk_files(&c.tree()?, |p, e| {
        if p.split('/').any(|d| matches!(d, "node_modules" | "vendor" | "third_party" | "dist" | "target")) || p.ends_with(".min.js") || p.ends_with(".min.css") {
            return true;
        }
        let ext = p.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map(|x| x.1.to_lowercase()).unwrap_or_default();
        if let Some(i) = LANGS.iter().position(|l| l.2.split(' ').any(|x| x == ext)) {
            *sizes.entry(i).or_default() += odb.read_header(e.id()).map(|h| h.0).unwrap_or(0);
        }
        true
    })?;
    let total: usize = sizes.values().sum::<usize>().max(1);
    let mut v: Vec<_> = sizes.into_iter().filter(|x| x.1 > 0).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1));
    Ok(v.iter().map(|(i, n)| json!({"name": LANGS[*i].0, "color": LANGS[*i].1, "pct": *n as f64 * 100.0 / total as f64})).collect())
}

/// Copy a repository locally with every branch and tag.
pub fn fork(src: &str, dst: &Path) -> R<Repository> {
    let mut fo = FetchOptions::new();
    fo.download_tags(AutotagOption::All);
    let repo = build::RepoBuilder::new().fetch_options(fo).clone(src, dst)?;
    let mut names = vec![];
    for b in repo.branches(Some(BranchType::Remote))? {
        names.push(lossy(b?.0.name_bytes()?));
    }
    for n in names {
        let short = n.strip_prefix("origin/").unwrap_or(&n).to_string();
        if short != "HEAD" && branch_tip(&repo, &short).is_none() {
            let c = repo.find_reference(&format!("refs/remotes/{n}"))?.peel_to_commit()?;
            repo.branch(&short, &c, false)?;
        }
    }
    repo.remote_rename("origin", "upstream")?;
    Ok(repo)
}

pub fn commit_times(repo: &Repository, since: i64, seen: &mut HashSet<Oid>) -> R<Vec<i64>> {
    let mut w = repo.revwalk()?;
    w.set_sorting(Sort::TIME)?;
    w.push_glob("refs/heads/*")?;
    let mut v = vec![];
    for o in w {
        let c = repo.find_commit(o?)?;
        if c.time().seconds() < since {
            break;
        }
        if seen.insert(c.id()) {
            v.push(c.author().when().seconds());
        }
    }
    Ok(v)
}
