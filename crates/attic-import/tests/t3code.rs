//! T3 Code importer tests, on a `statev2.sqlite` built with the real v2 table shapes.

use std::fs;
use std::path::Path;

use attic_core::{Conversation, Role, SourceKind};
use attic_import::{detect, open, reimport_target};
use attic_store::Store;
use rusqlite::{params, Connection};
use serde_json::json;

const SCHEMA: &str = "
CREATE TABLE orchestration_v2_projection_threads (
  thread_id TEXT PRIMARY KEY, project_id TEXT NOT NULL, title TEXT NOT NULL,
  default_provider TEXT NOT NULL, runtime_mode TEXT NOT NULL, interaction_mode TEXT NOT NULL,
  active_provider_thread_id TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
  archived_at TEXT, deleted_at TEXT, payload_json TEXT NOT NULL,
  provider_instance_id TEXT, fork_run_ids_json TEXT);
CREATE TABLE orchestration_v2_projection_messages (
  message_id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, run_id TEXT, node_id TEXT,
  role TEXT NOT NULL, streaming INTEGER NOT NULL, created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL, payload_json TEXT NOT NULL, search_text TEXT);
";

fn thread(c: &Connection, id: &str, title: &str, model: &str, created: &str) {
    let payload =
        json!({"id": id, "title": title, "modelSelection": {"instanceId": "claudeAgent", "model": model}});
    c.execute(
        "INSERT INTO orchestration_v2_projection_threads VALUES (?1,'p',?2,'claudeAgent','full-access','default',NULL,?3,?3,NULL,NULL,?4,'claudeAgent',NULL)",
        params![id, title, created, payload.to_string()],
    )
    .unwrap();
}

fn msg(c: &Connection, id: &str, thread: &str, role: &str, streaming: i64, ts: &str, text: Option<&str>) {
    let mut p =
        json!({"id": id, "role": role, "streaming": streaming != 0, "createdAt": ts, "attachments": []});
    if let Some(t) = text {
        p["text"] = json!(t);
    }
    c.execute(
        "INSERT INTO orchestration_v2_projection_messages VALUES (?1,?2,NULL,NULL,?3,?4,?5,?5,?6,NULL)",
        params![id, thread, role, streaming, ts, p.to_string()],
    )
    .unwrap();
}

fn populate(c: &Connection) {
    thread(
        c,
        "t-1",
        "Fix the parser",
        "claude-opus-5-5",
        "2026-12-17T03:42:33.626Z",
    );
    thread(c, "t-2", "Second chat", "gpt-5", "2026-12-17T04:00:00.000Z");
    msg(
        c,
        "m1",
        "t-1",
        "user",
        0,
        "2026-12-17T03:42:33.629Z",
        Some("please fix it"),
    );
    msg(
        c,
        "m2",
        "t-1",
        "assistant",
        0,
        "2026-12-17T03:42:40.000Z",
        Some("done"),
    );
    msg(
        c,
        "m3",
        "t-1",
        "assistant",
        1,
        "2026-12-17T03:42:41.000Z",
        Some("partial..."),
    );
    msg(
        c,
        "m4",
        "t-1",
        "system",
        0,
        "2026-12-17T03:42:42.000Z",
        Some("plumbing"),
    );
    msg(
        c,
        "m5",
        "t-2",
        "user",
        0,
        "2026-12-17T04:00:01.000Z",
        Some("hello"),
    );
    msg(c, "m6", "t-2", "assistant", 0, "2026-12-17T04:00:02.000Z", None);
    msg(
        c,
        "m7",
        "t-2",
        "assistant",
        0,
        "2026-12-17T04:00:03.000Z",
        Some("hi there"),
    );
}

fn db(dir: &Path) -> Connection {
    let c = Connection::open(dir.join("statev2.sqlite")).unwrap();
    c.execute_batch(SCHEMA).unwrap();
    c
}

fn all(path: &Path) -> Vec<Conversation> {
    let mut src = open(path).unwrap();
    assert_eq!(src.kind(), SourceKind::T3Code);
    src.conversations().map(|c| c.unwrap()).collect()
}

fn check(cs: &[Conversation]) {
    assert_eq!(cs.len(), 2);
    let a = cs.iter().find(|c| c.external_id == "t-1").unwrap();
    assert_eq!(a.title, "Fix the parser");
    assert_eq!(a.model.as_deref(), Some("claudeAgent \u{b7} claude-opus-5-5"));
    assert_eq!(a.messages.len(), 2, "streaming and system rows skipped");
    assert_eq!(a.messages[0].role, Role::User);
    assert_eq!(a.messages[1].text, "done");
    assert_eq!(a.messages[0].created_at, Some(1_797_478_953_629));
    assert_eq!(a.created_at, 1_797_478_953_626);
    let b = cs.iter().find(|c| c.external_id == "t-2").unwrap();
    assert_eq!(b.title, "Second chat");
    let t: Vec<_> = b.messages.iter().map(|m| (m.role, m.text.as_str())).collect();
    assert_eq!(t, [(Role::User, "hello"), (Role::Assistant, "hi there")]);
}

#[test]
fn imports_file_and_folder_and_detects() {
    let tmp = tempfile::tempdir().unwrap();
    populate(&db(tmp.path()));
    let file = tmp.path().join("statev2.sqlite");
    check(&all(&file));
    check(&all(tmp.path()));
    assert_eq!(detect(&file).unwrap().kind, SourceKind::T3Code);
    assert_eq!(detect(tmp.path()).unwrap().kind, SourceKind::T3Code);
}

#[test]
fn wal_only_data_is_read_and_original_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let c = db(tmp.path());
    c.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(())).unwrap();
    c.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    populate(&c);
    let wal = tmp.path().join("statev2.sqlite-wal");
    assert!(fs::metadata(&wal).unwrap().len() > 0, "data sits in the wal");
    let main_before = fs::read(tmp.path().join("statev2.sqlite")).unwrap();
    let wal_len = fs::metadata(&wal).unwrap().len();
    check(&all(&tmp.path().join("statev2.sqlite")));
    assert_eq!(fs::read(tmp.path().join("statev2.sqlite")).unwrap(), main_before);
    assert_eq!(fs::metadata(&wal).unwrap().len(), wal_len);
    drop(c);
}

#[test]
fn reimport_adds_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    populate(&db(tmp.path()));
    let mut store = Store::open_in_memory().unwrap();
    let p = tmp.path().join("statev2.sqlite");
    let first = store.ingest_source(&mut *open(&p).unwrap()).unwrap();
    assert_eq!((first.conversations_new, first.messages_added), (2, 4));
    let second = store.ingest_source(&mut *open(&p).unwrap()).unwrap();
    assert_eq!((second.conversations_new, second.messages_added), (0, 0));
}

#[test]
fn v1_fallback_and_deleted_threads() {
    let tmp = tempfile::tempdir().unwrap();
    let c = Connection::open(tmp.path().join("statev2.sqlite")).unwrap();
    c.execute_batch(
        "CREATE TABLE projection_threads (thread_id TEXT PRIMARY KEY, project_id TEXT NOT NULL, title TEXT NOT NULL,
           branch TEXT, worktree_path TEXT, latest_turn_id TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
           deleted_at TEXT, model_selection_json TEXT);
         CREATE TABLE projection_thread_messages (message_id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, turn_id TEXT,
           role TEXT NOT NULL, text TEXT NOT NULL, is_streaming INTEGER NOT NULL, created_at TEXT NOT NULL,
           updated_at TEXT NOT NULL);
         INSERT INTO projection_threads VALUES ('o1','p','Old thread',NULL,NULL,NULL,'2026-01-01T00:00:00Z','2026-01-01T00:01:00Z',NULL,'{\"provider\":\"codex\",\"model\":\"gpt-5\"}');
         INSERT INTO projection_threads VALUES ('o2','p','Gone',NULL,NULL,NULL,'2026-01-01T00:00:00Z','2026-01-01T00:01:00Z','2026-02-01T00:00:00Z',NULL);
         INSERT INTO projection_thread_messages VALUES ('a','o1',NULL,'user','q',0,'2026-01-01T00:00:10Z','2026-01-01T00:00:10Z');
         INSERT INTO projection_thread_messages VALUES ('b','o1',NULL,'assistant','a',0,'2026-01-01T00:00:20Z','2026-01-01T00:00:20Z');
         INSERT INTO projection_thread_messages VALUES ('c','o2',NULL,'user','x',0,'2026-01-01T00:00:10Z','2026-01-01T00:00:10Z');",
    )
    .unwrap();
    let cs = all(tmp.path());
    assert_eq!(cs.len(), 1);
    assert_eq!(cs[0].title, "Old thread");
    assert_eq!(cs[0].model.as_deref(), Some("codex \u{b7} gpt-5"));
    assert_eq!(cs[0].messages.len(), 2);
}

#[test]
fn reimport_target_and_non_t3_sqlite() {
    let d = Path::new("/h/.t3/userdata");
    for n in ["statev2.sqlite", "statev2.sqlite-wal", "statev2.sqlite-shm"] {
        assert_eq!(reimport_target(&d.join(n)), Some(d.join("statev2.sqlite")));
    }
    assert_eq!(reimport_target(&d.join("other.sqlite")), None);

    let tmp = tempfile::tempdir().unwrap();
    let c = Connection::open(tmp.path().join("statev2.sqlite")).unwrap();
    c.execute_batch("CREATE TABLE unrelated (x)").unwrap();
    drop(c);
    assert!(detect(tmp.path()).is_err());
}
