//! Rolling updates from this project's GitHub release.
//!
//! The release workflow compiles in where updates live and which build this is. A build made any
//! other way has neither, and never touches the network.
use crate::{api::App, http::*};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

const BASE: &str = match option_env!("LOCALHUB_UPDATE_BASE") {
    Some(b) => b,
    None => "",
};
const BUILD: &str = match option_env!("LOCALHUB_BUILD") {
    Some(b) => b,
    None => "0",
};
const MAX_SIZE: u64 = 200_000_000;

/// phase: idle, checking, downloading, current, ready, error
static STATE: Mutex<(&str, Value)> = Mutex::new(("idle", Value::Null));
/// Held while checking and while swapping files, so only one happens at a time.
static WORK: Mutex<()> = Mutex::new(());

fn set(phase: &'static str, info: Value) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = (phase, info);
}

pub fn build() -> u64 {
    BUILD.parse().unwrap_or(0)
}

pub fn status() -> Value {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    json!({"enabled": !BASE.is_empty(), "build": build(), "phase": s.0, "info": s.1})
}

fn paths() -> R<(PathBuf, PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?;
    Ok((exe.with_extension("update"), exe.with_extension("old"), exe))
}

/// Remove what the last update left behind, then keep looking for the next one.
pub fn start(app: Arc<App>) {
    std::thread::spawn(move || {
        if let Ok((new, old, _)) = paths() {
            let _ = std::fs::remove_file(new);
            // The previous process may need a moment to let go of its file.
            for _ in 0..20 {
                if !old.exists() || std::fs::remove_file(&old).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        if BASE.is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_secs(3));
        loop {
            if app.db.setting("auto_update") != "0" {
                check();
            }
            std::thread::sleep(Duration::from_secs(4 * 3600));
        }
    });
}

/// Look for a newer build and download it. Safe to call at any time.
pub fn check() {
    let Ok(_g) = WORK.try_lock() else { return };
    if BASE.is_empty() || status()["phase"] == "ready" {
        return;
    }
    set("checking", Value::Null);
    match fetch() {
        Ok(Some(info)) => set("ready", info),
        Ok(None) => set("current", json!({"checked": crate::api::now()})),
        Err(e) => set("error", json!({"error": e.msg})),
    }
}

fn get(url: &str, limit: u64, secs: u64) -> R<Vec<u8>> {
    let mut r = crate::net::agent(secs, BASE.starts_with("https://")).get(url).call()?;
    if !r.status().is_success() {
        return fail(502, format!("GitHub answered {}", r.status().as_u16()));
    }
    Ok(r.body_mut().with_config().limit(limit).read_to_vec()?)
}

fn hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn fetch() -> R<Option<Value>> {
    let info: Value = serde_json::from_slice(&get(&format!("{BASE}/latest.json"), 200_000, 30)?)?;
    if info["build"].as_u64().unwrap_or(0) <= build() {
        return Ok(None);
    }
    let file = s(&info, "file");
    if file.is_empty() || !file.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return fail(500, "The update information is damaged");
    }
    set("downloading", info.clone());
    let data = get(&format!("{BASE}/{file}"), MAX_SIZE, 900)?;
    if hex(&data) != s(&info, "sha256").to_lowercase() {
        return fail(500, "The download didn't match its checksum, so it was discarded");
    }
    let (new, _, _) = paths()?;
    if let Err(e) = std::fs::write(&new, &data) {
        return fail(500, format!("Can't write to {}: {e}", new.parent().unwrap_or(Path::new("")).display()));
    }
    Ok(Some(info))
}

/// Put a downloaded update in place. Windows allows renaming a running program, not replacing it.
fn swap() -> R<bool> {
    let _g = WORK.lock().unwrap_or_else(|e| e.into_inner());
    let st = status();
    if st["phase"] != "ready" {
        return Ok(false);
    }
    let (new, old, exe) = paths()?;
    // It has been sitting on disk since it was downloaded, so look again.
    if hex(&std::fs::read(&new)?) != s(&st["info"], "sha256").to_lowercase() {
        set("idle", Value::Null);
        return fail(500, "The downloaded update was changed on disk, so it wasn't installed");
    }
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old)?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        std::fs::rename(&old, &exe)?;
        return Err(e.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755));
    }
    set("idle", Value::Null);
    Ok(true)
}

/// Install now and start the new version.
pub fn restart() -> R<()> {
    let (_, _, exe) = paths()?;
    if !swap()? {
        return fail(409, "There's no update ready to install");
    }
    std::process::Command::new(exe).args(std::env::args_os().skip(1)).env("LOCALHUB_RESTARTED", "1").spawn()?;
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(300));
        crate::actions::stop();
        crate::jobs::stop_all();
        std::process::exit(0);
    });
    Ok(())
}

/// Closing the window with an update waiting: next launch is the new version.
#[cfg(windows)]
pub fn on_exit() {
    let _ = swap();
}
