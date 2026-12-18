//! Loopback HTTP endpoint for the browser extension.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use attic_core::{Conversation, SourceKind};
use serde_json::json;
use tiny_http::{Header, Method, Request, Response, Server};

use crate::{Job, Shutdown, MAX_BODY};

type Resp = Response<std::io::Cursor<Vec<u8>>>;

pub(crate) fn serve(
    server: Server,
    port: u16,
    token: String,
    home: PathBuf,
    jobs: Sender<Job>,
    shutdown: Shutdown,
) {
    let server = std::sync::Arc::new(server);
    while !shutdown.is_triggered() {
        match server.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(req)) => {
                let token = token.clone();
                let jobs = jobs.clone();
                let home = home.clone();
                std::thread::spawn(move || handle(req, port, &token, &home, &jobs));
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

fn json_resp(code: u16, v: serde_json::Value) -> Resp {
    Response::from_string(v.to_string())
        .with_status_code(code)
        .with_header(header("Content-Type", "application/json"))
}

fn err(code: u16, msg: &str) -> Resp {
    json_resp(code, json!({"error": msg}))
}

fn get_header(req: &Request, name: &'static str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_string())
}

fn is_extension_origin(o: &str) -> bool {
    o.starts_with("chrome-extension://") || o.starts_with("moz-extension://")
}

fn eq_const(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn handle(mut req: Request, port: u16, token: &str, home: &Path, jobs: &Sender<Job>) {
    let origin = get_header(&req, "Origin");
    let mut resp = route(&mut req, port, token, home, jobs, origin.as_deref());
    if let Some(o) = origin.as_deref().filter(|o| is_extension_origin(o)) {
        resp.add_header(header("Access-Control-Allow-Origin", o));
        resp.add_header(header("Vary", "Origin"));
    }
    let _ = req.respond(resp);
}

fn route(
    req: &mut Request,
    port: u16,
    token: &str,
    home: &Path,
    jobs: &Sender<Job>,
    origin: Option<&str>,
) -> Resp {
    // Guard against DNS rebinding: only our own loopback names.
    if let Some(h) = get_header(req, "Host") {
        if h != format!("127.0.0.1:{port}") && h != format!("localhost:{port}") {
            return err(403, "bad Host header");
        }
    }
    if let Some(o) = origin {
        if !is_extension_origin(o) {
            return err(403, "Origin not allowed");
        }
    }
    let path = req.url().split('?').next().unwrap_or("").to_string();
    let method = req.method().clone();
    match (&method, path.as_str()) {
        (Method::Options, "/v1/health" | "/v1/conversations" | "/v1/pair") => {
            if origin.is_none() {
                return err(403, "Origin not allowed");
            }
            Response::from_string("")
                .with_status_code(204)
                .with_header(header("Access-Control-Allow-Methods", "GET, POST, OPTIONS"))
                .with_header(header(
                    "Access-Control-Allow-Headers",
                    "Authorization, Content-Type",
                ))
                .with_header(header("Access-Control-Max-Age", "600"))
        }
        (Method::Get, "/v1/health") => {
            json_resp(200, json!({"ok": true, "version": env!("CARGO_PKG_VERSION")}))
        }
        (Method::Post, "/v1/conversations") => post_conversation(req, token, jobs),
        (Method::Post, "/v1/pair") => pair(home, token, origin),
        (_, "/v1/health" | "/v1/conversations" | "/v1/pair") => err(405, "method not allowed"),
        _ => err(404, "not found"),
    }
}

/// Hand the token to a browser extension while pairing is open.
///
/// Only a browser extension can send a `chrome-extension://` or
/// `moz-extension://` Origin (web pages cannot set it), and pairing is open
/// only on the daemon's first run or for a few minutes after `attic sync
/// pair`. The first successful pair closes it again.
fn pair(home: &Path, token: &str, origin: Option<&str>) -> Resp {
    if !origin.is_some_and(is_extension_origin) {
        return err(403, "pairing is only for the Attic browser extension");
    }
    if !crate::pairing_open(home) {
        return err(
            403,
            "pairing is closed: run `attic sync pair`, then open the extension again",
        );
    }
    crate::close_pairing(home);
    eprintln!("  Paired with your browser extension.");
    json_resp(200, json!({"token": token}))
}

fn post_conversation(req: &mut Request, token: &str, jobs: &Sender<Job>) -> Resp {
    let given = get_header(req, "Authorization")
        .and_then(|v| v.strip_prefix("Bearer ").map(|t| t.trim().to_string()));
    match given {
        Some(t) if eq_const(t.as_bytes(), token.as_bytes()) => {}
        _ => return err(401, "missing or wrong token"),
    }
    let declared = req.body_length();
    if declared.is_some_and(|n| n > MAX_BODY) {
        // Drain (bounded) so the client sees our reply rather than a reset.
        let _ = std::io::copy(&mut req.as_reader().take(256 << 20), &mut std::io::sink());
        return err(413, "body over 20 MB");
    }
    let mut body = Vec::new();
    if req
        .as_reader()
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut body)
        .is_err()
    {
        return err(400, "could not read body");
    }
    if body.len() > MAX_BODY {
        return err(413, "body over 20 MB");
    }
    let conv: Conversation = match serde_json::from_slice(&body) {
        Ok(c) => c,
        Err(e) => return err(400, &format!("bad JSON: {e}")),
    };
    if !matches!(
        conv.source,
        SourceKind::Chatgpt | SourceKind::Claude | SourceKind::Gemini
    ) {
        return err(400, "source must be chatgpt, claude or gemini");
    }
    if conv.external_id.trim().is_empty() {
        return err(400, "external_id must not be empty");
    }
    let (tx, rx) = mpsc::channel();
    if jobs.send(Job::Extension(Box::new(conv), tx)).is_err() {
        return err(503, "shutting down");
    }
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(Ok(s)) => json_resp(
            200,
            json!({"conversations": s.conversations_new, "messages": s.messages_added}),
        ),
        Ok(Err(e)) => err(500, &e),
        Err(_) => err(503, "vault busy or shutting down"),
    }
}
