#![cfg_attr(windows, windows_subsystem = "windows")]
//! LocalHub: a local GitHub-style desktop app for git repositories.
mod actions;
mod api;
mod backup;
mod bulk;
mod db;
mod git;
mod github;
mod http;
mod jobs;
mod md;
mod net;
mod remote;
mod server;
mod shell;
mod social;
mod stats;
mod update;
#[cfg(windows)]
mod window;

use http::*;
use std::path::{Path, PathBuf};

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
        Ok(a) => a.shared(),
        Err(e) => {
            alert(&format!("LocalHub couldn't open its data folder ({}):\n\n{}", data_dir().display(), e.msg));
            std::process::exit(1);
        }
    };
    // The installer passes on the folder chosen there.
    if let Some(i) = args.iter().position(|a| a == "--set-repos-dir") {
        std::process::exit(match args.get(i + 1).map(|d| app.set_repos_dir(d)) {
            Some(Ok(())) => {
                #[cfg(windows)]
                shell::at_start(&app);
                0
            }
            _ => 1,
        });
    }
    // A folder to show: `--open C:\code\app`, or just the folder.
    let folder = args.iter().position(|a| a == "--open").and_then(|i| args.get(i + 1)).or(args.get(1).filter(|a| !a.starts_with("--"))).cloned();
    #[cfg(windows)]
    if args.iter().any(|a| a == "--uninstall") {
        // Takes back what lives outside the program's folder: the menu and saved sign-ins.
        if shell::claim(&app).is_none() {
            std::process::exit(2);
        }
        let _ = shell::enable(false);
        net::remove_all(&app);
        std::process::exit(0);
    }
    #[cfg(windows)]
    if native {
        // After an update, the version this one replaces may still be closing.
        let tries = if std::env::var_os("LOCALHUB_RESTARTED").is_some() { 100 } else { 1 };
        let mut one = None;
        for i in 0..tries {
            one = shell::claim(&app);
            if one.is_some() || i + 1 == tries {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        match one {
            Some(x) => x.listen(app.clone()),
            None => return shell::hand_over(&app, folder.as_deref()),
        }
        shell::at_start(&app);
    }
    remember_repos_dir(&app.db.setting("repos_dir"));
    update::start(app.clone());
    actions::start(app.clone());
    backup::schedule(app.clone());
    let page = folder.as_deref().map(shell::hash).unwrap_or_default();
    #[cfg(windows)]
    if native {
        if let Err(e) = window::run(app.clone(), &page) {
            // No WebView2 on this PC: same app, in the default browser.
            alert(&format!("Microsoft's WebView2 component isn't available, so LocalHub will open in your browser instead.\n\nClose this message to continue. When you're done, choose Quit LocalHub in Settings.\n\n({e})"));
            let r = server::run(app.clone(), 0, |u| {
                let _ = shell_open(&format!("{u}{page}"));
                let u = u.to_string();
                *app.on_open.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(move |p| drop(shell_open(&format!("{u}{p}")))));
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
            let _ = shell_open(&format!("{u}{page}"));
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
        shell::set("Software\\LocalHub", "ReposDir", _dir);
    }
}

pub fn pick_folder() -> Option<String> {
    #[cfg(windows)]
    return rfd::FileDialog::new().set_title("Choose a folder").pick_folder().map(|p| p.to_string_lossy().into_owned());
    #[cfg(not(windows))]
    None
}

pub fn pick_backup() -> Option<String> {
    #[cfg(windows)]
    return rfd::FileDialog::new().set_title("Choose a backup").add_filter("LocalHub backup", &["zip"]).pick_file().map(|p| p.to_string_lossy().into_owned());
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
