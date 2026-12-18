use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use attic_core::{Conversation, Message, Role, SourceKind};
use attic_store::Store;
use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_attic");

fn conv(source: SourceKind, ext: &str, title: &str, texts: &[&str]) -> Conversation {
    Conversation {
        source,
        external_id: ext.into(),
        title: title.into(),
        model: Some("test-model".into()),
        created_at: 1_793_491_200_000,
        updated_at: 1_793_577_600_000,
        messages: texts
            .iter()
            .enumerate()
            .map(|(i, t)| Message::new(if i % 2 == 0 { Role::User } else { Role::Assistant }, *t))
            .collect(),
    }
}

/// Temp ATTIC_HOME with a small vault. Returns (dir, id of the sqlite conversation).
fn vault() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path().join("vault.db")).unwrap();
    let a = conv(
        SourceKind::Claude,
        "a",
        "Choosing SQLite journal mode",
        &[
            "Should I use WAL for my sqlite database?",
            "Yes, WAL allows concurrent readers while writing.",
        ],
    );
    let b = conv(
        SourceKind::Chatgpt,
        "b",
        "Banana bread",
        &["Recipe for banana bread please", "Mash the bananas first."],
    );
    let c = conv(
        SourceKind::ClaudeCode,
        "c",
        "Fix flaky test",
        &["The sqlite test is flaky", "Use a temp dir per test."],
    );
    let id = a.short_id();
    for x in [&a, &b, &c] {
        s.ingest(x).unwrap();
    }
    (dir, id)
}

fn run(home: &tempfile::TempDir, args: &[&str]) -> (String, String, bool) {
    let out = Command::new(BIN)
        .args(args)
        .env("ATTIC_HOME", home.path())
        .output()
        .unwrap();
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
        out.status.success(),
    )
}

#[test]
fn search_output_is_plain_when_piped() {
    let (home, id) = vault();
    let (out, _, ok) = run(&home, &["search", "sqlite", "wal"]);
    assert!(ok);
    assert!(out.contains(&id), "{out}");
    assert!(out.contains("Choosing SQLite journal mode"));
    assert!(!out.contains("**"), "piped matches are plain text: {out}");
    assert!(!out.contains("score"), "{out}");
    assert!(!out.contains('\u{2}') && !out.contains('\x1b'));
    assert!(out.contains(" for \"sqlite wal\" · "), "{out}");
}

#[test]
fn search_filters_and_json() {
    let (home, id) = vault();
    let (out, _, ok) = run(&home, &["search", "sqlite", "from:claude", "--json"]);
    assert!(ok);
    let v: Value = serde_json::from_str(&out).unwrap();
    let hits = v["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["id"], id);
    assert_eq!(hits[0]["source"], "claude");
    assert!(hits[0]["date"].as_str().unwrap().starts_with("2026-11-02"));
    assert!(hits[0]["snippet"].as_str().unwrap().contains("**"));
    assert!(v["ms"].is_number());
}

#[test]
fn semantic_query_runs() {
    let (home, _) = vault();
    let (out, _, ok) = run(&home, &["search", "~sqlite", "--json"]);
    assert!(ok);
    assert!(!serde_json::from_str::<Value>(&out).unwrap()["hits"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn show_markdown_and_json() {
    let (home, id) = vault();
    let (plain, _, ok) = run(&home, &["show", &id]);
    assert!(ok);
    assert!(
        plain.contains("Choosing SQLite journal mode") && plain.contains("\nYou\n  Should I use WAL"),
        "{plain}"
    );
    assert!(!plain.contains("**you**") && !plain.contains('\x1b'), "{plain}");
    let (md, _, ok) = run(&home, &["show", &id, "--md"]);
    assert!(ok);
    assert!(md.starts_with("# Choosing SQLite journal mode\n"), "{md}");
    assert!(md.contains("**you**\n\nShould I use WAL"));
    assert!(md.contains("**assistant**\n\nYes, WAL"));

    let (js, _, ok) = run(&home, &["show", &id, "--json"]);
    assert!(ok);
    let v: Value = serde_json::from_str(&js).unwrap();
    assert_eq!(v["id"], id);
    assert_eq!(v["messages"].as_array().unwrap().len(), 2);
    assert_eq!(v["messages"][1]["role"], "assistant");

    let (_, err, ok) = run(&home, &["show", "zz_nope"]);
    assert!(!ok);
    assert!(err.contains("no conversation"));
}

#[test]
fn recent_stats_doctor() {
    let (home, _) = vault();
    let (out, _, _) = run(&home, &["recent", "--from", "code"]);
    assert!(out.contains("Fix flaky test") && !out.contains("Banana"), "{out}");

    let (out, _, _) = run(&home, &["stats", "--json"]);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["conversations"], 3);
    assert_eq!(v["messages"], 6);
    assert!(v["db_bytes"].as_u64().unwrap() > 0);

    let (out, _, ok) = run(&home, &["doctor"]);
    assert!(ok);
    assert!(out.contains("stand-in") && out.contains("no outbound requests") && out.contains("Schema"));
    let (out, _, _) = run(&home, &["doctor", "--json"]);
    assert!(serde_json::from_str::<Value>(&out).unwrap()["schema_version"].is_number());
}

#[test]
fn import_missing_path_fails_cleanly() {
    let (home, _) = vault();
    let (_, err, ok) = run(&home, &["import", "/definitely/not/here"]);
    assert!(!ok);
    assert!(!err.contains("panicked"));
}

struct Mcp {
    child: std::process::Child,
    out: BufReader<std::process::ChildStdout>,
}

impl Mcp {
    fn send(&mut self, v: Value) {
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
    }
    fn call(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(self.out.read_line(&mut line).unwrap() > 0, "server closed stdout");
            let v: Value = serde_json::from_str(&line).expect("stdout must be pure JSON-RPC");
            if v["id"] == json!(id) {
                return v;
            }
        }
    }
}

#[test]
fn mcp_handshake_list_and_search() {
    let (home, id) = vault();
    let mut child = Command::new(BIN)
        .arg("mcp")
        .env("ATTIC_HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    let mut m = Mcp { child, out };

    let init = m.call(
        1,
        "initialize",
        json!({"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "attic");
    m.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let tools = m.call(2, "tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for n in ["search_chats", "get_conversation", "list_recent", "vault_stats"] {
        assert!(names.contains(&n), "{names:?}");
    }

    let r = m.call(
        3,
        "tools/call",
        json!({"name": "search_chats", "arguments": {"query": "sqlite wal", "limit": 5}}),
    );
    assert_ne!(r["result"]["isError"], json!(true), "{r}");
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    let hits: Value = serde_json::from_str(text).unwrap();
    assert_eq!(hits[0]["id"], id);
    assert_eq!(hits[0]["source"], "claude");
    assert!(hits[0]["snippet"].as_str().unwrap().contains("**"));

    let r = m.call(
        4,
        "tools/call",
        json!({"name": "get_conversation", "arguments": {"id": id, "max_chars": 40}}),
    );
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("truncated"), "{text}");

    let r = m.call(
        5,
        "tools/call",
        json!({"name": "get_conversation", "arguments": {"id": "nope"}}),
    );
    assert_eq!(r["result"]["isError"], json!(true));

    let r = m.call(
        6,
        "tools/call",
        json!({"name": "search_chats", "arguments": {"query": "x", "since": "yesterday"}}),
    );
    assert_eq!(r["result"]["isError"], json!(true));

    let r = m.call(7, "tools/call", json!({"name": "vault_stats", "arguments": {}}));
    let s: Value = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(s["conversations"], 3);

    let r = m.call(
        8,
        "tools/call",
        json!({"name": "list_recent", "arguments": {"source": "chatgpt"}}),
    );
    let l: Value = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(l.as_array().unwrap().len(), 1);

    drop(m.child.stdin.take());
    let _ = m.child.wait();
}

#[test]
fn secrets_lists_keys_to_rotate_without_the_keys() {
    let (home, _) = vault();
    let (out, _, ok) = run(&home, &["secrets"]);
    assert!(ok && out.contains("No API keys"), "{out}");

    let mut s = Store::open(home.path().join("vault.db")).unwrap();
    let key = "sk-proj-abcdefghijklmnopqrstuvwxyz12Xa9f";
    s.ingest(&conv(
        SourceKind::Chatgpt,
        "k",
        "Deploy script fails",
        &[&format!("my key is {key}, why 401?"), "Rotate that key now."],
    ))
    .unwrap();
    drop(s);

    let (out, _, ok) = run(&home, &["secrets"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("OpenAI API key") && out.contains("sk-proj-…Xa9f"),
        "{out}"
    );
    assert!(out.contains("Deploy script fails") && !out.contains(key), "{out}");

    let (out, _, _) = run(&home, &["secrets", "--json"]);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["secrets"][0]["kind"], "OpenAI API key");
    assert_eq!(v["secrets"][0]["chats"][0]["title"], "Deploy script fails");
    assert!(!out.contains(key));
}
