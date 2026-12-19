use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use attic_store::Store;
use attic_sync::{Shutdown, SyncConfig};
use serde_json::{json, Value};

const EXT: &str = "chrome-extension://abcdefghijklmnop";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../attic-import/tests/fixtures")
}

struct Daemon {
    sd: Shutdown,
    port: u16,
    join: Option<JoinHandle<()>>,
    token: String,
}

impl Daemon {
    fn start(home: &Path, downloads: Option<&Path>, agents: &[&Path]) -> Daemon {
        let cfg = SyncConfig {
            home: home.to_path_buf(),
            downloads: downloads.map(|p| p.to_path_buf()),
            agent_dirs: agents
                .iter()
                .map(|p| attic_import::Detected {
                    kind: attic_core::SourceKind::ClaudeCode,
                    path: p.to_path_buf(),
                })
                .collect(),
            port: 0,
        };
        let sd = Shutdown::new();
        let sd2 = sd.clone();
        let join = std::thread::spawn(move || attic_sync::run(cfg, sd2).unwrap());
        let port = sd
            .wait_for_port(Duration::from_secs(10))
            .expect("daemon did not start");
        let token = attic_sync::load_or_create_token(home).unwrap();
        Daemon {
            sd,
            port,
            join: Some(join),
            token,
        }
    }
    fn stop(mut self) {
        self.sd.trigger();
        self.join.take().unwrap().join().unwrap();
    }
    /// (status, body)
    fn http(&self, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n",
            self.port,
            body.len()
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).unwrap();
        // The server may reply and close before reading everything; ignore write errors.
        let _ = s.write_all(body);
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        let text = String::from_utf8_lossy(&out).into_owned();
        let code = text
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        (code, body)
    }
    fn post(&self, origin: Option<&str>, token: Option<&str>, body: &[u8]) -> (u16, String) {
        let mut h = vec![];
        if let Some(o) = origin {
            h.push(("Origin", o.to_string()));
        }
        if let Some(t) = token {
            h.push(("Authorization", format!("Bearer {t}")));
        }
        self.http("POST", "/v1/conversations", &h, body)
    }
}

fn conv(n_messages: usize) -> Value {
    let msgs: Vec<Value> = (0..n_messages)
        .map(|i| json!({"role": if i % 2 == 0 {"user"} else {"assistant"}, "text": format!("message number {i}"), "created_at": null}))
        .collect();
    json!({"source":"chatgpt","external_id":"c-1","title":"Hello","model":null,
           "created_at":1765900000000i64,"updated_at":1765900500000i64,"messages":msgs})
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn vault_messages(home: &Path) -> usize {
    Store::open(home.join("vault.db"))
        .unwrap()
        .stats()
        .unwrap()
        .messages as usize
}

fn log_lines(home: &Path) -> usize {
    attic_sync::read_tail(home, usize::MAX).len()
}

#[test]
fn endpoint_auth_origin_and_dedupe() {
    let home = tempfile::tempdir().unwrap();
    let d = Daemon::start(home.path(), None, &[]);

    let (code, body) = d.http("GET", "/v1/health", &[], b"");
    assert_eq!(code, 200);
    assert!(body.contains("\"ok\":true"));

    let c2 = serde_json::to_vec(&conv(2)).unwrap();
    assert_eq!(d.post(Some(EXT), None, &c2).0, 401);
    assert_eq!(d.post(Some(EXT), Some("wrong"), &c2).0, 401);
    assert_eq!(d.post(Some("https://evil.example"), Some(&d.token), &c2).0, 403);

    let (code, body) = d.post(Some(EXT), Some(&d.token), &c2);
    assert_eq!(code, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v, json!({"conversations": 1, "messages": 2}));

    let c3 = serde_json::to_vec(&conv(3)).unwrap();
    let (code, body) = d.post(Some(EXT), Some(&d.token), &c3);
    assert_eq!(code, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v, json!({"conversations": 0, "messages": 1}));

    // Preflight: extension origins only.
    let (code, _) = d.http("OPTIONS", "/v1/conversations", &[("Origin", EXT.into())], b"");
    assert_eq!(code, 204);
    let (code, _) = d.http(
        "OPTIONS",
        "/v1/conversations",
        &[("Origin", "https://evil.example".into())],
        b"",
    );
    assert_eq!(code, 403);
    assert_eq!(d.http("GET", "/nope", &[], b"").0, 404);

    assert!(log_lines(home.path()) >= 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let m = std::fs::metadata(attic_sync::token_path(home.path())).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
    }
    d.stop();
    assert_eq!(vault_messages(home.path()), 3);
}

#[test]
fn endpoint_limits_and_bad_input() {
    let home = tempfile::tempdir().unwrap();
    let d = Daemon::start(home.path(), None, &[]);
    let t = d.token.clone();

    let big = vec![b' '; attic_sync::MAX_BODY + 1024];
    assert_eq!(d.post(Some(EXT), Some(&t), &big).0, 413);

    let (code, body) = d.post(Some(EXT), Some(&t), b"{not json");
    assert_eq!(code, 400, "{body}");
    let (code, body) = d.post(Some(EXT), Some(&t), br#"{"source":"chatgpt"}"#);
    assert_eq!(code, 400);
    assert!(
        body.contains("external_id") || body.contains("missing field"),
        "{body}"
    );

    let mut c = conv(1);
    c["source"] = json!("claude-code");
    assert_eq!(
        d.post(Some(EXT), Some(&t), &serde_json::to_vec(&c).unwrap()).0,
        400
    );
    c["source"] = json!("nonsense");
    assert_eq!(
        d.post(Some(EXT), Some(&t), &serde_json::to_vec(&c).unwrap()).0,
        400
    );
    d.stop();
}

#[test]
fn agent_folder_import_and_append() {
    let home = tempfile::tempdir().unwrap();
    let agents = tempfile::tempdir().unwrap();
    let d = Daemon::start(home.path(), None, &[agents.path()]);

    let proj = agents.path().join("-home-sam-proj-attic");
    std::fs::create_dir_all(&proj).unwrap();
    let src = fixtures().join("claude_code/-home-sam-proj-attic/5f0a1c2e-1111-4222-8333-444455556666.jsonl");
    let dst = proj.join("session.jsonl");
    std::fs::copy(&src, &dst).unwrap();
    wait_until("agent import", || vault_messages(home.path()) > 0);
    let before = vault_messages(home.path());

    let mut f = std::fs::OpenOptions::new().append(true).open(&dst).unwrap();
    writeln!(
        f,
        r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"A brand new reply."}}]}},"timestamp":"2025-01-10T09:02:00.000Z","sessionId":"5f0a1c2e-1111-4222-8333-444455556666","cwd":"/home/sam/proj/attic","uuid":"a9"}}"#
    )
    .unwrap();
    drop(f);
    wait_until("appended message", || vault_messages(home.path()) == before + 1);
    d.stop();
}

fn chatgpt_zip(path: &Path) {
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    z.start_file("conversations.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    z.write_all(&std::fs::read(fixtures().join("chatgpt/conversations.json")).unwrap())
        .unwrap();
    z.finish().unwrap();
}

#[test]
fn downloads_import_once_and_ignore_others() {
    let home = tempfile::tempdir().unwrap();
    let dl = tempfile::tempdir().unwrap();
    let d = Daemon::start(home.path(), Some(dl.path()), &[]);

    std::fs::write(dl.path().join("notes.json"), br#"{"hello":"world"}"#).unwrap();
    std::fs::write(dl.path().join("readme.txt"), b"hi").unwrap();
    let zip_path = dl.path().join("export.zip");
    chatgpt_zip(&zip_path);
    // The log line is written just after the ingest commits, so wait for both.
    wait_until("downloads import", || {
        vault_messages(home.path()) > 0 && log_lines(home.path()) > 0
    });
    let n = vault_messages(home.path());
    assert_eq!(log_lines(home.path()), 1);
    let mtime = std::fs::metadata(&zip_path).unwrap().modified().unwrap();
    d.stop();

    // Restart and re-notify with identical size and mtime: not imported again.
    let d = Daemon::start(home.path(), Some(dl.path()), &[]);
    let f = std::fs::OpenOptions::new().write(true).open(&zip_path).unwrap();
    f.set_modified(mtime).unwrap();
    drop(f);
    std::thread::sleep(Duration::from_millis(3500));
    assert_eq!(log_lines(home.path()), 1);
    d.stop();
    assert_eq!(vault_messages(home.path()), n);
    let store = Store::open(home.path().join("vault.db")).unwrap();
    let key = format!("sync.seen:{}", zip_path.display());
    assert!(store.meta_get(&key).unwrap().is_some());
}

#[test]
fn pairing_first_run_then_closed_until_reopened() {
    let home = tempfile::tempdir().unwrap();
    let d = Daemon::start(home.path(), None, &[]);
    let pair = |origin: Option<&str>| {
        let h: Vec<(&str, String)> = origin.map(|o| ("Origin", o.to_string())).into_iter().collect();
        d.http("POST", "/v1/pair", &h, b"")
    };

    // Web pages and non-browser callers without an extension Origin are refused.
    assert_eq!(pair(None).0, 403);
    assert_eq!(pair(Some("https://evil.example")).0, 403);
    // Preflight is allowed for extensions.
    assert_eq!(
        d.http("OPTIONS", "/v1/pair", &[("Origin", EXT.into())], b"").0,
        204
    );

    // First run: open. The extension gets the token once.
    let (code, body) = pair(Some(EXT));
    assert_eq!(code, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["token"], d.token);

    // Closed after one pair.
    assert_eq!(pair(Some(EXT)).0, 403);

    // `attic sync pair` reopens it.
    attic_sync::open_pairing(home.path()).unwrap();
    assert_eq!(pair(Some(EXT)).0, 200);
    d.stop();

    // A later daemon start does not reopen it.
    let d = Daemon::start(home.path(), None, &[]);
    let (code, _) = d.http("POST", "/v1/pair", &[("Origin", EXT.into())], b"");
    assert_eq!(code, 403);
    d.stop();
}
