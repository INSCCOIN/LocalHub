//! Work that takes a while (clone, import, backup…): runs on its own thread, reports progress,
//! and can be cancelled.
use crate::{api::App, http::*};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

struct State {
    phase: &'static str,
    text: String,
    pct: Option<f64>,
    items: Vec<Value>,
    error: Option<Fail>,
    result: Value,
}

pub struct Job {
    id: u64,
    title: String,
    cancel: AtomicBool,
    state: Mutex<State>,
}

static JOBS: Mutex<Vec<Arc<Job>>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

fn all() -> MutexGuard<'static, Vec<Arc<Job>>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

impl Job {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn say(&self, text: impl Into<String>) {
        let mut s = self.state();
        s.text = text.into();
        s.pct = None;
    }
    pub fn progress(&self, text: impl Into<String>, done: u64, total: u64) {
        let mut s = self.state();
        s.text = text.into();
        s.pct = (total > 0).then(|| (done as f64 * 100.0 / total as f64).min(100.0));
    }
    /// One line of the result list. `state` is ok, skip or fail.
    pub fn item(&self, name: &str, state: &str, text: impl Into<String>) {
        self.state().items.push(json!({"name": name, "state": state, "text": text.into()}));
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    /// Call between steps, so Cancel takes effect.
    pub fn check(&self) -> R<()> {
        if self.cancelled() { fail_code(409, "cancelled", "Cancelled") } else { Ok(()) }
    }
    fn json(&self) -> Value {
        let s = self.state();
        json!({"id": self.id, "title": self.title, "phase": s.phase, "text": s.text, "pct": s.pct, "items": s.items, "result": s.result,
            "error": s.error.as_ref().map(|e| e.msg.clone()), "code": s.error.as_ref().map(|e| e.code)})
    }
}

pub fn start(app: &App, title: impl Into<String>, f: impl FnOnce(&App, &Job) -> R<Value> + Send + 'static) -> R<Value> {
    let app = app.arc()?;
    let job = Arc::new(Job {
        id: NEXT.fetch_add(1, Relaxed),
        title: title.into(),
        cancel: AtomicBool::new(false),
        state: Mutex::new(State { phase: "running", text: String::new(), pct: None, items: vec![], error: None, result: Value::Null }),
    });
    let mut list = all();
    while list.len() >= 40 {
        let Some(i) = list.iter().position(|j| j.state().phase != "running") else { break };
        list.remove(i);
    }
    list.push(job.clone());
    let id = job.id;
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&app, &job))).unwrap_or_else(|_| fail(500, "Something went wrong inside LocalHub"));
        let mut s = job.state();
        s.pct = None;
        match r {
            Ok(v) => {
                s.phase = "done";
                s.result = v;
            }
            Err(e) => {
                s.phase = if e.code == "cancelled" { "cancelled" } else { "failed" };
                s.error = Some(e);
            }
        }
    });
    Ok(json!({"job": id}))
}

fn find(id: &str) -> R<Arc<Job>> {
    match all().iter().find(|j| j.id.to_string() == id) {
        Some(j) => Ok(j.clone()),
        None => fail(404, "That task isn't in the list any more"),
    }
}

pub fn list() -> Value {
    all().iter().rev().map(|j| j.json()).collect::<Vec<_>>().into()
}

pub fn one(id: &str) -> R<Value> {
    Ok(find(id)?.json())
}

pub fn cancel(id: &str) -> R<Value> {
    find(id)?.cancel.store(true, Relaxed);
    Ok(json!({"ok": true}))
}

/// Closing the program: ask everything to stop, and give it a moment to clean up.
pub fn stop_all() {
    let list = all().clone();
    list.iter().for_each(|j| j.cancel.store(true, Relaxed));
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) && list.iter().any(|j| j.state().phase == "running") {
        std::thread::sleep(Duration::from_millis(50));
    }
}
