#![cfg_attr(windows, windows_subsystem = "windows")]
//! LocalHub: a local GitHub-style desktop app for git repositories.
mod api;
mod db;
mod git;
mod http;
mod md;
mod server;
mod social;
mod stats;
mod update;
#[cfg(windows)]
mod window;

use http::*;
use std::{path::{Path, PathBuf}, sync::Arc};

fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LOCALHUB_DATA") {
        return d.into();
    }
    let base = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) } else { None };
    base.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))).unwrap_or(".".into()).join("LocalHub")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let serve = args.iter().position(|a| a == "--serve").map(|i| args.get(i + 1).and_then(|p| p.parse().ok()).unwrap_or(0u16));
    let native = cfg!(windows) && serve.is_none();
    let app = match api::App::new(data_dir(), native) {
        Ok(a) => Arc::new(a),
        Err(e) => {
            alert(&format!("LocalHub couldn't open its data folder ({}):\n\n{}", data_dir().display(), e.msg));
            std::process::exit(1);
        }
    };
    // The installer passes on the folder chosen there.
    if let Some(i) = args.iter().position(|a| a == "--set-repos-dir") {
        std::process::exit(match args.get(i + 1).map(|d| app.set_repos_dir(d)) {
            Some(Ok(())) => 0,
            _ => 1,
        });
    }
    remember_repos_dir(&app.db.setting("repos_dir"));
    update::start(app.clone());
    #[cfg(windows)]
    if native {
        if let Err(e) = window::run(app.clone()) {
            // No WebView2 on this PC: same app, in the default browser.
            alert(&format!("Microsoft's WebView2 component isn't available, so LocalHub will open in your browser instead.\n\nClose this message to continue. When you're done, choose Quit LocalHub in Settings.\n\n({e})"));
            let r = server::run(app, 0, |u| {
                let _ = shell_open(u);
            });
            if let Err(e) = r {
                alert(&e.msg);
            }
        }
        return;
    }
    if let Err(e) = server::run(app, serve.unwrap_or(7878), |u| {
        // A windowed program has no console to print the address to.
        if cfg!(windows) && !args.iter().any(|a| a == "--no-open") {
            let _ = shell_open(u);
        }
    }) {
        alert(&e.msg);
        std::process::exit(1);
    }
}

#[cfg(windows)]
pub fn alert(m: &str) {
    eprintln!("{m}");
    rfd::MessageDialog::new().set_title("LocalHub").set_description(m).set_level(rfd::MessageLevel::Warning).show();
}
#[cfg(not(windows))]
pub fn alert(m: &str) {
    eprintln!("{m}");
}

/// Lets the installer offer the current folder again when it's run to repair or upgrade.
pub fn remember_repos_dir(_dir: &str) {
    #[cfg(windows)]
    {
        #[link(name = "advapi32")]
        extern "system" {
            fn RegSetKeyValueW(key: isize, sub: *const u16, name: *const u16, kind: u32, data: *const u16, len: u32) -> i32;
        }
        let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (sub, name, data) = (w("Software\\LocalHub"), w("ReposDir"), w(_dir));
        // HKEY_CURRENT_USER, REG_SZ
        unsafe { RegSetKeyValueW(0x8000_0001u32 as i32 as isize, sub.as_ptr(), name.as_ptr(), 1, data.as_ptr(), data.len() as u32 * 2) };
    }
}

pub fn pick_folder() -> Option<String> {
    #[cfg(windows)]
    return rfd::FileDialog::new().set_title("Choose a folder").pick_folder().map(|p| p.to_string_lossy().into_owned());
    #[cfg(not(windows))]
    None
}

pub fn save_dialog(_name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    return rfd::FileDialog::new().set_file_name(_name).save_file();
    #[cfg(not(windows))]
    None
}

/// Links that leave LocalHub open in the normal browser, and only when clicked.
pub fn open_external(url: &str) -> R<()> {
    if !["http://", "https://", "mailto:"].iter().any(|p| url.starts_with(p)) {
        return fail(400, "That link can't be opened");
    }
    shell_open(url)
}

#[cfg(windows)]
fn shell_open(what: &str) -> R<()> {
    use std::{ffi::c_void, ptr::null};
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(h: *const c_void, op: *const u16, file: *const u16, args: *const u16, dir: *const u16, show: i32) -> isize;
    }
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (op, f) = (w("open"), w(what));
    // Success is any value above 32.
    if unsafe { ShellExecuteW(null(), op.as_ptr(), f.as_ptr(), null(), null(), 1) } <= 32 {
        return fail(500, "Windows couldn't open that");
    }
    Ok(())
}
#[cfg(not(windows))]
fn shell_open(what: &str) -> R<()> {
    std::process::Command::new("xdg-open").arg(what).spawn()?;
    Ok(())
}

pub fn open_folder(path: &Path, what: &str) -> R<()> {
    if !path.is_dir() {
        return fail(404, "That folder doesn't exist any more");
    }
    #[cfg(windows)]
    {
        use std::{os::windows::process::CommandExt, process::Command};
        // The path is only ever the working directory, never part of a command line.
        let run = |args: &[&str], hidden: bool| {
            Command::new("cmd").args(args).current_dir(path).creation_flags(if hidden { 0x0800_0000 } else { 0x10 }).spawn()
        };
        match what {
            "terminal" => run(&["/k"], false).map(|_| ())?,
            "editor" => {
                let ok = run(&["/c", "code", "."], true)?.wait()?.success();
                if !ok {
                    return fail(404, "Visual Studio Code doesn't seem to be installed (the “code” command wasn't found)");
                }
            }
            _ => shell_open(&path.to_string_lossy())?,
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let _ = what;
        shell_open(&path.to_string_lossy())
    }
}
