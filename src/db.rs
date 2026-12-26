//! SQLite storage for everything that is not git data: issues, pull requests, wiki, releases, boards…
use crate::http::{fail, R};
use rusqlite::{types::ValueRef, Connection, ToSql};
use serde_json::{Map, Value};
use std::{path::Path, sync::Mutex};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS repos(
  id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, path TEXT NOT NULL, description TEXT NOT NULL DEFAULT '',
  topics TEXT NOT NULL DEFAULT '', starred INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0,
  archived INTEGER NOT NULL DEFAULT 0, linked INTEGER NOT NULL DEFAULT 0, fork_of TEXT, default_branch TEXT NOT NULL DEFAULT '',
  last_tip TEXT NOT NULL DEFAULT '', next_number INTEGER NOT NULL DEFAULT 1, created INTEGER NOT NULL, updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS issues(
  id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE, number INTEGER NOT NULL,
  kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '', state TEXT NOT NULL DEFAULT 'open', author TEXT NOT NULL,
  created INTEGER NOT NULL, updated INTEGER NOT NULL, closed INTEGER, milestone INTEGER REFERENCES milestones(id) ON DELETE SET NULL,
  pinned INTEGER NOT NULL DEFAULT 0, draft INTEGER NOT NULL DEFAULT 0, base TEXT, head TEXT, base_oid TEXT, head_oid TEXT, merge_oid TEXT,
  UNIQUE(repo, number));
CREATE TABLE IF NOT EXISTS labels(id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE,
  name TEXT NOT NULL COLLATE NOCASE, color TEXT NOT NULL, description TEXT NOT NULL DEFAULT '', UNIQUE(repo, name));
CREATE TABLE IF NOT EXISTS issue_labels(issue INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  label INTEGER NOT NULL REFERENCES labels(id) ON DELETE CASCADE, PRIMARY KEY(issue, label));
CREATE TABLE IF NOT EXISTS milestones(id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE,
  title TEXT NOT NULL, description TEXT NOT NULL DEFAULT '', due TEXT NOT NULL DEFAULT '', state TEXT NOT NULL DEFAULT 'open', created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS comments(id INTEGER PRIMARY KEY, issue INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, body TEXT NOT NULL, author TEXT NOT NULL, created INTEGER NOT NULL, updated INTEGER NOT NULL,
  path TEXT, line INTEGER, side TEXT);
CREATE TABLE IF NOT EXISTS releases(id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE,
  tag TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL, prerelease INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL, UNIQUE(repo, tag));
CREATE TABLE IF NOT EXISTS assets(id INTEGER PRIMARY KEY, release INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
  name TEXT NOT NULL, size INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS wiki(id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE,
  title TEXT NOT NULL COLLATE NOCASE, UNIQUE(repo, title));
CREATE TABLE IF NOT EXISTS wiki_revs(id INTEGER PRIMARY KEY, page INTEGER NOT NULL REFERENCES wiki(id) ON DELETE CASCADE,
  body TEXT NOT NULL, author TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS columns(id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE,
  name TEXT NOT NULL, pos INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS cards(id INTEGER PRIMARY KEY, col INTEGER NOT NULL REFERENCES columns(id) ON DELETE CASCADE,
  pos INTEGER NOT NULL, note TEXT NOT NULL DEFAULT '', issue INTEGER REFERENCES issues(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS activity(id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, text TEXT NOT NULL, link TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS actions(id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE,
  name TEXT NOT NULL, script TEXT NOT NULL, shell TEXT NOT NULL, place TEXT NOT NULL, on_commit INTEGER NOT NULL DEFAULT 0,
  on_pull INTEGER NOT NULL DEFAULT 0, on_release INTEGER NOT NULL DEFAULT 0, branches TEXT NOT NULL DEFAULT '', artifacts TEXT NOT NULL DEFAULT '',
  timeout INTEGER NOT NULL DEFAULT 30, enabled INTEGER NOT NULL DEFAULT 1, created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS runs(id INTEGER PRIMARY KEY, repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE,
  action INTEGER NOT NULL REFERENCES actions(id) ON DELETE CASCADE, number INTEGER NOT NULL, oid TEXT NOT NULL, branch TEXT NOT NULL,
  event TEXT NOT NULL, state TEXT NOT NULL, exit INTEGER, release INTEGER, created INTEGER NOT NULL, started INTEGER, finished INTEGER);
CREATE TABLE IF NOT EXISTS action_tips(repo INTEGER NOT NULL REFERENCES repos(id) ON DELETE CASCADE, branch TEXT NOT NULL, oid TEXT NOT NULL, PRIMARY KEY(repo, branch));
CREATE INDEX IF NOT EXISTS i_runs ON runs(repo, state);
CREATE INDEX IF NOT EXISTS i_issues ON issues(repo, kind, state);
CREATE INDEX IF NOT EXISTS i_comments ON comments(issue);
CREATE INDEX IF NOT EXISTS i_activity ON activity(created);
";

pub struct Db(Mutex<Connection>);

fn cell(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => i.into(),
        ValueRef::Real(f) => f.into(),
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into_owned().into(),
    }
}

impl Db {
    pub fn open(path: &Path) -> R<Db> {
        let c = Connection::open(path)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;")?;
        c.execute_batch(SCHEMA)?;
        c.execute_batch("PRAGMA user_version=1;")?;
        Ok(Db(Mutex::new(c)))
    }
    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn rows(&self, sql: &str, p: &[&dyn ToSql]) -> R<Vec<Value>> {
        let c = self.conn();
        let mut st = c.prepare_cached(sql)?;
        let names: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
        let mut rows = st.query(p)?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let mut m = Map::new();
            for (i, n) in names.iter().enumerate() {
                m.insert(n.clone(), cell(r.get_ref(i)?));
            }
            out.push(Value::Object(m));
        }
        Ok(out)
    }
    pub fn maybe(&self, sql: &str, p: &[&dyn ToSql]) -> R<Option<Value>> {
        Ok(self.rows(sql, p)?.into_iter().next())
    }
    pub fn one(&self, sql: &str, p: &[&dyn ToSql], what: &str) -> R<Value> {
        match self.maybe(sql, p)? {
            Some(v) => Ok(v),
            None => fail(404, format!("{what} not found")),
        }
    }
    pub fn count(&self, sql: &str, p: &[&dyn ToSql]) -> R<i64> {
        Ok(self.conn().query_row(sql, p, |r| r.get::<_, Option<i64>>(0))?.unwrap_or(0))
    }
    pub fn exec(&self, sql: &str, p: &[&dyn ToSql]) -> R<usize> {
        Ok(self.conn().execute(sql, p)?)
    }
    /// Run an INSERT and return the new row id.
    pub fn insert(&self, sql: &str, p: &[&dyn ToSql]) -> R<i64> {
        let c = self.conn();
        c.execute(sql, p)?;
        Ok(c.last_insert_rowid())
    }
    /// All of it or none of it. `f` must use the connection it's given, not this struct.
    pub fn transaction<T>(&self, f: impl FnOnce(&Connection) -> R<T>) -> R<T> {
        let mut c = self.conn();
        let t = c.transaction()?;
        let v = f(&t)?;
        t.commit()?;
        Ok(v)
    }
    /// Hand out the next issue / pull request number for a repository.
    pub fn next_number(&self, repo: i64) -> R<i64> {
        Ok(self.conn().query_row(
            "UPDATE repos SET next_number=next_number+1 WHERE id=?1 RETURNING next_number-1",
            [repo],
            |r| r.get(0),
        )?)
    }
    pub fn setting(&self, k: &str) -> String {
        self.conn().query_row("SELECT value FROM settings WHERE key=?1", [k], |r| r.get(0)).unwrap_or_default()
    }
    pub fn set_setting(&self, k: &str, v: &str) -> R<()> {
        self.exec("INSERT INTO settings VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2", &[&k, &v])?;
        Ok(())
    }
}
