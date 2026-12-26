//! Explorer's right-click menu, and keeping to one window: a second launch hands its folder to
//! the first and exits.
use crate::{
    api::{self, App},
    git,
    http::*,
};
use git2::Repository;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Explorer passes `C:\folder\.`, which survives quoting even for a drive's root.
pub fn clean(arg: &str) -> PathBuf {
    let t = arg.trim_matches('"');
    let t = t.strip_suffix("\\.").or_else(|| t.strip_suffix("/.")).unwrap_or(t);
    let t = if t.ends_with(':') { format!("{t}\\") } else { t.to_string() };
    PathBuf::from(if t.is_empty() { "/".into() } else { t })
}

pub fn hash(arg: &str) -> String {
    format!("#/open?path={}", api::enc(&clean(arg).to_string_lossy()))
}

/// Where in LocalHub a folder belongs. A repository that isn't here yet is added.
pub fn open_path(app: &App, path: &str) -> R<Value> {
    let path = clean(path);
    if !path.is_absolute() || !path.is_dir() {
        return fail(404, "That folder doesn't exist");
    }
    let Ok(repo) = Repository::discover(&path) else { return Ok(json!({"path": path.to_string_lossy()})) };
    let root = repo.workdir().unwrap_or(repo.path()).to_path_buf();
    let name = match api::at_path(app, &root)? {
        Some(n) => n,
        None => s(&api::import(app, &json!({"path": api::tidy(&root)}))?, "name").to_string(),
    };
    let real = |p: &Path| p.canonicalize().unwrap_or(p.to_path_buf());
    let sub = real(&path).strip_prefix(real(&root)).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    // Only a folder that's in the latest commit has a page of its own.
    let branch = git::head_branch(&repo);
    let there = git::resolve(&repo, &branch).ok().is_some_and(|c| !sub.is_empty() && git::at(&c, &sub).is_some());
    Ok(json!({"repo": name, "branch": branch, "sub": if there { sub } else { String::new() }}))
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegSetKeyValueW(key: isize, sub: *const u16, name: *const u16, kind: u32, data: *const u16, len: u32) -> i32;
        fn RegDeleteTreeW(key: isize, sub: *const u16) -> i32;
        fn RegGetValueW(key: isize, sub: *const u16, name: *const u16, flags: u32, kind: *mut u32, data: *mut u16, len: *mut u32) -> i32;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHChangeNotify(event: i32, flags: u32, a: *const c_void, b: *const c_void);
    }
    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(pid: u32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateEventW(attrs: *const c_void, manual: i32, set: i32, name: *const u16) -> *mut c_void;
        fn SetEvent(h: *mut c_void) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    }
    const HKCU: isize = 0x8000_0001u32 as i32 as isize;
    /// Right-clicking a folder, and right-clicking the empty space inside one.
    const KEYS: [(&str, &str); 2] = [("Software\\Classes\\Directory\\shell\\LocalHub", "%1"), ("Software\\Classes\\Directory\\Background\\shell\\LocalHub", "%V")];

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    // SAFETY, for all of these: every string is terminated and outlives the call.
    pub fn set(key: &str, name: &str, value: &str) -> bool {
        let v = wide(value);
        unsafe { RegSetKeyValueW(HKCU, wide(key).as_ptr(), wide(name).as_ptr(), 1, v.as_ptr(), v.len() as u32 * 2) == 0 }
    }
    fn command() -> String {
        let mut b = vec![0u16; 2048];
        let mut n = b.len() as u32 * 2;
        let k = wide(&format!("{}\\command", KEYS[0].0));
        let r = unsafe { RegGetValueW(HKCU, k.as_ptr(), wide("").as_ptr(), 2, std::ptr::null_mut(), b.as_mut_ptr(), &mut n) };
        if r != 0 { String::new() } else { String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]) }
    }
    fn wanted(arg: &str) -> R<String> {
        Ok(format!("\"{}\" --open \"{arg}\\.\"", std::env::current_exe()?.display()))
    }

    pub fn enabled() -> bool {
        wanted(KEYS[0].1).is_ok_and(|w| w == command())
    }
    pub fn enable(on: bool) -> R<()> {
        for (k, arg) in KEYS {
            if on {
                let exe = std::env::current_exe()?;
                if !(set(k, "", "Open in LocalHub") && set(k, "Icon", &format!("\"{}\"", exe.display())) && set(&format!("{k}\\command"), "", &wanted(arg)?)) {
                    return fail(500, "Windows didn't allow changing the right-click menu");
                }
            } else {
                unsafe { RegDeleteTreeW(HKCU, wide(k).as_ptr()) };
            }
        }
        unsafe { SHChangeNotify(0x0800_0000, 0, std::ptr::null(), std::ptr::null()) };
        Ok(())
    }

    /// One per data folder, so a test copy doesn't get in the way of the real one.
    fn event_name(app: &App) -> Vec<u16> {
        let h = app.data.to_string_lossy().to_lowercase().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
        wide(&format!("Local\\LocalHub-{h:x}"))
    }

    pub struct Single(*mut c_void);
    // SAFETY: an event handle may be used from any thread.
    unsafe impl Send for Single {}

    /// `None` when LocalHub is already open.
    pub fn claim(app: &App) -> Option<Single> {
        let name = event_name(app);
        let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        let exists = std::io::Error::last_os_error().raw_os_error() == Some(183);
        if h.is_null() || !exists {
            return Some(Single(h));
        }
        unsafe { CloseHandle(h) };
        None
    }
    pub fn hand_over(app: &App, folder: Option<&str>) {
        let _ = std::fs::write(app.data.join("open.txt"), folder.unwrap_or(""));
        unsafe {
            // Lets the window that's already open come to the front.
            AllowSetForegroundWindow(u32::MAX);
            let h = CreateEventW(std::ptr::null(), 0, 0, event_name(app).as_ptr());
            SetEvent(h);
            CloseHandle(h);
        }
    }
    impl Single {
        /// Wait for later launches. An empty folder means "just come to the front".
        pub fn listen(self, app: std::sync::Arc<App>) {
            std::thread::spawn(move || {
                let me = self;
                while !me.0.is_null() && unsafe { WaitForSingleObject(me.0, u32::MAX) } == 0 {
                    let f = app.data.join("open.txt");
                    let t = std::fs::read_to_string(&f).unwrap_or_default();
                    let _ = std::fs::remove_file(f);
                    if let Some(show) = &*app.on_open.lock().unwrap_or_else(|e| e.into_inner()) {
                        show(if t.is_empty() { String::new() } else { hash(&t) });
                    }
                }
            });
        }
    }
}
#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
pub fn enabled() -> bool {
    false
}
#[cfg(not(windows))]
pub fn enable(_: bool) -> R<()> {
    fail(400, "Only Windows has this menu")
}

/// On by default for the installed copy; a loose .exe only adds itself when asked to in Settings.
#[cfg(windows)]
pub fn at_start(app: &App) {
    let installed = std::env::current_exe().is_ok_and(|e| e.with_file_name("Uninstall.exe").exists());
    let choice = app.db.setting("explorer_menu");
    if (choice == "1" || (choice.is_empty() && installed)) && !enabled() {
        let _ = enable(true);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn folders() {
        let c = |s: &str| super::clean(s).to_string_lossy().into_owned();
        assert_eq!((c("C:\\code\\x\\."), c("C:\\\\."), c("/a/b/.")), ("C:\\code\\x".into(), "C:\\".into(), "/a/b".into()));
        assert_eq!(super::hash("/a b/."), "#/open?path=%2Fa%20b");
    }
}
