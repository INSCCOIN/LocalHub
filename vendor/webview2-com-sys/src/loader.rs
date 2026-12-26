//! LocalHub patch: unpack the embedded WebView2Loader.dll into the user's own
//! LocalAppData folder and load it by absolute path.
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::PathBuf, sync::OnceLock};

#[cfg(target_arch = "x86_64")]
static DLL: &[u8] = include_bytes!("../x64/WebView2Loader.dll");
#[cfg(target_arch = "x86")]
static DLL: &[u8] = include_bytes!("../x86/WebView2Loader.dll");
#[cfg(target_arch = "aarch64")]
static DLL: &[u8] = include_bytes!("../arm64/WebView2Loader.dll");

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

fn load() -> Option<usize> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join("LocalHub").join("runtime");
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join("WebView2Loader.dll");
    // Never load a file that is not byte-for-byte the one we shipped.
    if std::fs::read(&file).map_or(true, |b| b != DLL) {
        std::fs::write(&file, DLL).ok()?;
    }
    let wide: Vec<u16> = file.as_os_str().encode_wide().chain(Some(0)).collect();
    let h = unsafe { LoadLibraryW(wide.as_ptr()) } as usize;
    (h != 0).then_some(h)
}

/// `name` must be NUL-terminated.
pub fn symbol(name: &str) -> *const c_void {
    static MODULE: OnceLock<Option<usize>> = OnceLock::new();
    match MODULE.get_or_init(load) {
        Some(h) => unsafe { GetProcAddress(*h as *mut c_void, name.as_ptr()) },
        None => core::ptr::null(),
    }
}
