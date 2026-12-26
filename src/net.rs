//! Internet access, used only when asked for: addresses, the HTTPS client, and saved sign-ins.
use crate::{api::App, http::*};
use serde_json::{json, Value};
use std::time::Duration;

/// HTTPS using the certificates Windows trusts, so it also works behind antivirus software and
/// company networks that inspect traffic.
pub fn agent(secs: u64, https_only: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(https_only)
        .timeout_global(Some(Duration::from_secs(secs)))
        .http_status_as_error(false)
        .user_agent("LocalHub")
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// (scheme, host and port, path), without any user name or password.
pub fn split(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let (auth, path) = rest.split_once('/').unwrap_or((rest, ""));
    Some((scheme, auth.rsplit('@').next().unwrap_or(auth), path))
}

pub fn host(url: &str) -> String {
    split(&transport(url)).map(|x| x.1.to_lowercase()).unwrap_or_default()
}

/// An address that's safe to show: any password in it is left out.
pub fn shown(url: &str) -> String {
    match split(url) {
        Some((s, h, p)) if s.starts_with("http") => format!("{s}://{h}/{p}"),
        _ => url.to_string(),
    }
}

/// SSH addresses become HTTPS, which is what LocalHub speaks.
pub fn transport(url: &str) -> String {
    if let Some(r) = url.strip_prefix("ssh://") {
        let (auth, path) = r.split_once('/').unwrap_or((r, ""));
        let h = auth.rsplit('@').next().unwrap_or(auth);
        return format!("https://{}/{path}", h.split(':').next().unwrap_or(h));
    }
    if !url.contains("://") {
        if let Some((h, path)) = url.split_once(':') {
            // user@host:path, but not C:\folder
            if h.contains('@') {
                return format!("https://{}/{}", h.rsplit('@').next().unwrap_or(h), path.trim_start_matches('/'));
            }
        }
    }
    url.to_string()
}

/// What someone typed or pasted, as an address to clone from.
pub fn parse(input: &str) -> R<String> {
    let t = input.trim().trim_matches('"').trim_end_matches('/');
    if t.is_empty() || t.contains(|c: char| c.is_control()) {
        return fail(400, "Please enter an address, such as https://github.com/owner/project");
    }
    if std::path::Path::new(t).is_absolute() {
        return if std::path::Path::new(t).is_dir() { Ok(t.into()) } else { fail(400, "That folder doesn't exist") };
    }
    let mut u = transport(t);
    if !u.contains("://") {
        let segs: Vec<&str> = u.split('/').collect();
        u = match segs.as_slice() {
            [o, r] if !o.contains('.') && !o.is_empty() && !r.is_empty() => format!("https://github.com/{o}/{r}"),
            [h, _, ..] if h.contains('.') => format!("https://{u}"),
            _ => return fail(400, "That doesn't look like a git address"),
        };
    }
    let authority = u.split_once("://").map(|x| x.1.split('/').next().unwrap_or("")).unwrap_or("");
    if authority.contains('@') {
        return fail(400, "Leave the user name and password out of the address. LocalHub asks for them if they're needed.");
    }
    let Some((scheme, h, path)) = split(&u) else { return fail(400, "That doesn't look like a git address") };
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    if !matches!(scheme, "https" | "http") || h.is_empty() || path.is_empty() || u.contains(char::is_whitespace) {
        return fail(400, "Use an address that starts with https://");
    }
    // A link copied from a page inside the project works too.
    let path = if h.eq_ignore_ascii_case("github.com") { path.split('/').take(2).collect::<Vec<_>>().join("/") } else { path.into() };
    Ok(format!("{scheme}://{h}/{path}"))
}

/// The same project has the same key however its address is written.
pub fn key(url: &str) -> String {
    let t = transport(url);
    let k = split(&t).map(|(_, h, p)| format!("{h}/{p}")).unwrap_or(t.clone());
    k.trim_end_matches('/').trim_end_matches(".git").to_lowercase()
}

pub fn is_loopback(host: &str) -> bool {
    matches!(host.split(':').next().unwrap_or(""), "127.0.0.1" | "localhost")
}

/* ---------- sign-ins ---------- */

fn accounts(app: &App) -> Vec<Value> {
    serde_json::from_str(&app.db.setting("accounts")).unwrap_or_default()
}

/// Never includes the tokens themselves.
pub fn list(app: &App) -> Value {
    json!({"accounts": accounts(app), "git": store::read_git("github.com").is_some()})
}

/// User name and token for a host, if there's a saved sign-in.
pub fn sign_in(app: &App, host: &str) -> Option<(String, String)> {
    let a = accounts(app).into_iter().find(|a| s(a, "host") == host)?;
    if a["source"] == "git" {
        return store::read_git(host);
    }
    Some((s(&a, "user").into(), store::read(app, host)?))
}

pub fn add(app: &App, b: &Value) -> R<Value> {
    let h = s(b, "host").to_lowercase();
    let h = if h.is_empty() { "github.com".to_string() } else { h };
    if !h.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c)) {
        return fail(400, "That isn't a valid host name");
    }
    let git = b["source"] == "git";
    let (mut user, token) = if git {
        match store::read_git(&h) {
            Some(x) => x,
            None => return fail(404, format!("Git has no saved sign-in for {h} on this PC")),
        }
    } else {
        (s(b, "user").to_string(), s(b, "token").to_string())
    };
    if token.is_empty() || token.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return fail(400, "Please paste the token");
    }
    if h == "github.com" {
        user = crate::github::who(app, &token)?;
    } else if user.is_empty() {
        return fail(400, "Please enter your user name");
    }
    if !git {
        store::write(app, &h, &user, &token)?;
    }
    let mut v = accounts(app);
    v.retain(|a| s(a, "host") != h);
    v.push(json!({"host": h, "user": user, "source": if git { "git" } else { "localhub" }}));
    app.db.set_setting("accounts", &Value::from(v).to_string())?;
    Ok(json!({"user": user}))
}

pub fn remove(app: &App, host: &str) -> R<Value> {
    let (gone, keep): (Vec<_>, Vec<_>) = accounts(app).into_iter().partition(|a| s(a, "host") == host);
    // Git's own sign-in isn't ours to delete.
    if gone.iter().any(|a| a["source"] != "git") {
        store::delete(app, host)?;
    }
    app.db.set_setting("accounts", &Value::from(keep).to_string())?;
    Ok(json!({"ok": true}))
}

#[cfg(windows)]
pub fn remove_all(app: &App) {
    for a in accounts(app) {
        let _ = remove(app, s(&a, "host"));
    }
}

/// Tokens live in Windows Credential Manager, encrypted for this Windows account.
#[cfg(windows)]
mod store {
    use super::*;
    use std::ffi::c_void;

    #[repr(C)]
    struct Credential {
        flags: u32,
        kind: u32,
        target: *const u16,
        comment: *const u16,
        written: [u32; 2],
        size: u32,
        blob: *const u8,
        persist: u32,
        attr_count: u32,
        attrs: *const c_void,
        alias: *const u16,
        user: *const u16,
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn CredReadW(target: *const u16, kind: u32, flags: u32, out: *mut *mut Credential) -> i32;
        fn CredWriteW(c: *const Credential, flags: u32) -> i32;
        fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
        fn CredFree(p: *const c_void);
    }
    const GENERIC: u32 = 1;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn ours(host: &str) -> Vec<u16> {
        wide(&format!("LocalHub:{host}"))
    }

    fn get(target: &[u16]) -> Option<(String, String)> {
        let mut p: *mut Credential = std::ptr::null_mut();
        // SAFETY: on success Windows hands over a valid record, freed below after copying it.
        unsafe {
            if CredReadW(target.as_ptr(), GENERIC, 0, &mut p) == 0 || p.is_null() {
                return None;
            }
            let c = &*p;
            let mut n = 0;
            while !c.user.is_null() && *c.user.add(n) != 0 {
                n += 1;
            }
            let user = if n == 0 { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(c.user, n)) };
            let b = if c.size == 0 { &[][..] } else { std::slice::from_raw_parts(c.blob, c.size as usize) };
            let secret = String::from_utf16_lossy(&b.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).collect::<Vec<_>>());
            CredFree(p.cast());
            (!secret.is_empty()).then_some((user, secret))
        }
    }

    pub fn read(_: &App, host: &str) -> Option<String> {
        get(&ours(host)).map(|x| x.1)
    }
    /// The sign-in saved by Git for Windows.
    pub fn read_git(host: &str) -> Option<(String, String)> {
        get(&wide(&format!("git:https://{host}")))
    }
    pub fn write(_: &App, host: &str, user: &str, token: &str) -> R<()> {
        let (t, u) = (ours(host), wide(user));
        let blob: Vec<u8> = token.encode_utf16().flat_map(|x| x.to_le_bytes()).collect();
        let null = std::ptr::null();
        let c = Credential {
            flags: 0, kind: GENERIC, target: t.as_ptr(), comment: null, written: [0; 2], size: blob.len() as u32, blob: blob.as_ptr(),
            persist: 2, attr_count: 0, attrs: std::ptr::null(), alias: null, user: u.as_ptr(),
        };
        // SAFETY: every pointer refers to a buffer that outlives the call.
        if unsafe { CredWriteW(&c, 0) } == 0 {
            return fail(500, "Windows couldn't save the sign-in");
        }
        Ok(())
    }
    pub fn delete(_: &App, host: &str) -> R<()> {
        // SAFETY: the name is a valid, terminated string. A record that's already gone is fine.
        unsafe { CredDeleteW(ours(host).as_ptr(), GENERIC, 0) };
        Ok(())
    }
}

/// Elsewhere (development builds): a file only this user can read.
#[cfg(not(windows))]
mod store {
    use super::*;
    use std::{io::Write, os::unix::fs::OpenOptionsExt};

    fn load(app: &App) -> Value {
        std::fs::read(app.data.join("credentials.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}))
    }
    fn save(app: &App, v: Value) -> R<()> {
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(app.data.join("credentials.json"))?;
        Ok(f.write_all(v.to_string().as_bytes())?)
    }
    pub fn read(app: &App, host: &str) -> Option<String> {
        load(app)[host].as_str().map(String::from)
    }
    pub fn read_git(_: &str) -> Option<(String, String)> {
        None
    }
    pub fn write(app: &App, host: &str, _: &str, token: &str) -> R<()> {
        let mut v = load(app);
        v[host] = token.into();
        save(app, v)
    }
    pub fn delete(app: &App, host: &str) -> R<()> {
        let mut v = load(app);
        v.as_object_mut().map(|o| o.remove(host));
        save(app, v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        let ok = |a: &str, b: &str| assert_eq!(parse(a).unwrap(), b, "{a}");
        ok("owner/repo", "https://github.com/owner/repo");
        ok("github.com/owner/repo/", "https://github.com/owner/repo");
        ok("https://github.com/owner/repo/tree/main/src?x=1", "https://github.com/owner/repo");
        ok("git@github.com:owner/repo.git", "https://github.com/owner/repo.git");
        ok("ssh://git@host.org:22/a/b.git", "https://host.org/a/b.git");
        ok("https://gitlab.com/group/sub/repo.git", "https://gitlab.com/group/sub/repo.git");
        for bad in ["", "repo", "https://user:secret@github.com/a/b", "file:///etc", "ext::sh -c x/y", "https://github.com", "ftp://a.b/c"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(key("git@GitHub.com:Owner/Repo.git"), key("https://github.com/owner/repo"));
        assert_eq!(shown("https://me:secret@github.com/a/b"), "https://github.com/a/b");
        assert_eq!(host("https://me:x@github.com/a"), "github.com");
        assert_eq!(transport("C:\\code\\x"), "C:\\code\\x");
    }
}
