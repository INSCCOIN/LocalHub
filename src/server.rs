//! `localhub --serve` and the fallback for PCs without WebView2: the same app on a loopback-only
//! HTTP server. A random token, kept in a strict cookie, stops other programs' web pages using it.
use crate::{api::App, http::*};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    time::Duration,
};

const MAX_HEAD: u64 = 64 * 1024;
const MAX_BODY: u64 = 1 << 30;

pub fn run(app: Arc<App>, port: u16, open: impl FnOnce(&str)) -> R<()> {
    let mut srv = TcpListener::bind(("127.0.0.1", port));
    if std::env::var_os("LOCALHUB_RESTARTED").is_some() {
        // The version this one replaces may still be closing.
        for _ in 0..50 {
            if srv.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            srv = TcpListener::bind(("127.0.0.1", port));
        }
    }
    let srv = match srv {
        Ok(s) => s,
        Err(e) => return fail(500, format!("Couldn't start on port {port}: {e}")),
    };
    let port = srv.local_addr().map(|a| a.port()).unwrap_or(port);
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).map_err(|e| Fail { status: 500, msg: e.to_string(), code: "error" })?;
    let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let url = format!("http://127.0.0.1:{port}/?token={token}");
    println!("LocalHub is at {url}");
    open(&url);
    let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let shared = Arc::new((app, token, hosts));
    for c in srv.incoming() {
        let Ok(c) = c else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let shared = shared.clone();
        // One thread and one request per connection, so no request ever waits behind an idle one.
        std::thread::spawn(move || {
            let _ = serve(c, &shared.0, &shared.1, &shared.2);
        });
    }
    Ok(())
}

struct Request {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn head(&self, n: &str) -> &str {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(n)).map(|h| h.1.as_str()).unwrap_or("")
    }
}

fn read_head(c: &mut impl BufRead) -> Option<Request> {
    let mut c = c.take(MAX_HEAD);
    let mut line = || {
        let mut l = String::new();
        c.read_line(&mut l).ok()?;
        l.ends_with('\n').then(|| l.trim_end().to_string())
    };
    let first = line()?;
    let mut p = first.split(' ');
    let (method, url) = (p.next()?.to_string(), p.next()?.to_string());
    let mut headers = vec![];
    loop {
        let l = line()?;
        if l.is_empty() {
            return Some(Request { method, url, headers });
        }
        let (k, v) = l.split_once(':')?;
        headers.push((k.to_string(), v.trim().to_string()));
    }
}

fn serve(c: TcpStream, app: &App, token: &str, hosts: &[String]) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(60)))?;
    c.set_nodelay(true)?;
    let mut rd = BufReader::new(c);
    let Some(rq) = read_head(&mut rd) else { return Ok(()) };
    let r = answer(app, &rq, &mut rd, token, hosts);
    let mut out = format!("HTTP/1.1 {} -\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n", r.status, r.ctype, r.body.len());
    for (k, v) in &r.headers {
        // A line break in a value would start a new header.
        if !v.contains(['\r', '\n']) {
            out += &format!("{k}: {v}\r\n");
        }
    }
    out += "\r\n";
    let c = rd.get_mut();
    c.write_all(out.as_bytes())?;
    if rq.method != "HEAD" {
        c.write_all(&r.body)?;
    }
    c.flush()
}

fn answer(app: &App, rq: &Request, rd: &mut impl Read, token: &str, hosts: &[String]) -> Resp {
    let head = |n: &str| rq.head(n);
    if !hosts.iter().any(|h| h == head("host")) {
        return Resp::new(403, "text/plain", "Forbidden");
    }
    let origin = head("origin");
    if !origin.is_empty() && !hosts.iter().any(|h| origin == format!("http://{h}")) {
        return Resp::new(403, "text/plain", "Forbidden");
    }
    let name = format!("localhub{}", hosts[0].rsplit(':').next().unwrap_or(""));
    if rq.url == format!("/?token={token}") {
        return Resp::new(303, "text/plain", "").header("Location", "/").header("Set-Cookie", format!("{name}={token}; HttpOnly; SameSite=Strict; Path=/"));
    }
    if !head("cookie").split(';').any(|c| c.trim() == format!("{name}={token}")) {
        return Resp::new(403, "text/plain", "Open LocalHub using the link it printed when it started.");
    }
    if !head("transfer-encoding").is_empty() {
        return Resp::new(411, "text/plain", "Content-Length is required");
    }
    let n = match head("content-length") {
        "" => 0,
        n => match n.parse::<u64>() {
            Ok(n) if n <= MAX_BODY => n,
            _ => return Resp::new(413, "text/plain", "That's too large"),
        },
    };
    let mut body = vec![];
    if rd.take(n).read_to_end(&mut body).is_err() || body.len() as u64 != n {
        return Resp::new(400, "text/plain", "Bad request");
    }
    app.handle(Req::new(&rq.method, &rq.url, body))
}
