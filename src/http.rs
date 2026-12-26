//! Minimal request/response types shared by the native window and the optional HTTP server.
use serde_json::{json, Value};
use std::collections::HashMap;

pub struct Req {
    pub method: String,
    pub path: Vec<String>,
    pub q: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub struct Resp {
    pub status: u16,
    pub ctype: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug)]
pub struct Fail {
    pub status: u16,
    pub msg: String,
    pub code: &'static str,
}

pub type R<T> = Result<T, Fail>;

impl<E: std::error::Error> From<E> for Fail {
    fn from(e: E) -> Self {
        Fail { status: 500, msg: e.to_string(), code: "error" }
    }
}

pub fn fail<T>(status: u16, msg: impl Into<String>) -> R<T> {
    Err(Fail { status, msg: msg.into(), code: "error" })
}

pub fn fail_code<T>(status: u16, code: &'static str, msg: impl Into<String>) -> R<T> {
    Err(Fail { status, msg: msg.into(), code })
}

pub fn decode(s: &str, plus: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if plus && b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Req {
    pub fn new(method: &str, url: &str, body: Vec<u8>) -> Req {
        let (p, q) = url.split_once('?').unwrap_or((url, ""));
        Req {
            method: method.to_uppercase(),
            path: p.split('/').filter(|s| !s.is_empty()).map(|s| decode(s, false)).collect(),
            q: q.split('&')
                .filter(|s| !s.is_empty())
                .map(|kv| {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    (decode(k, true), decode(v, true))
                })
                .collect(),
            body,
        }
    }
    pub fn query(&self, k: &str) -> &str {
        self.q.get(k).map(|s| s.as_str()).unwrap_or("")
    }
    pub fn num(&self, k: &str, default: usize) -> usize {
        self.query(k).parse().unwrap_or(default)
    }
    pub fn json(&self) -> R<Value> {
        if self.body.is_empty() {
            return Ok(json!({}));
        }
        match serde_json::from_slice(&self.body) {
            Ok(v) => Ok(v),
            Err(e) => fail(400, format!("Invalid request: {e}")),
        }
    }
}

/// Read a trimmed string field, or "" when missing.
pub fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}

impl Resp {
    pub fn new(status: u16, ctype: &str, body: impl Into<Vec<u8>>) -> Resp {
        Resp { status, ctype: ctype.into(), body: body.into(), headers: vec![] }
    }
    pub fn json(v: Value) -> Resp {
        Resp::new(200, "application/json", v.to_string())
    }
    pub fn header(mut self, k: &str, v: impl Into<String>) -> Resp {
        self.headers.push((k.into(), v.into()));
        self
    }
    pub fn attachment(self, name: &str) -> Resp {
        let ascii: String = name.chars().map(|c| if c.is_ascii_graphic() && !"\"\\/;".contains(c) { c } else { '_' }).collect();
        self.header("Content-Disposition", format!("attachment; filename=\"{ascii}\""))
    }
}

impl From<Fail> for Resp {
    fn from(f: Fail) -> Resp {
        let mut r = Resp::json(json!({"error": f.msg, "code": f.code}));
        r.status = f.status;
        r
    }
}
