use std::path::Path;

use attic_core::{Role, SourceError, SourceKind};
use attic_import::{detect, open};
use attic_store::Store;

const A: &str = "2074179b-e321-4199-aa25-1d5eeee314d6";
const B: &str = "d40902aa-8a41-44ce-ad06-cd65a3fd3250";

fn varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}
fn vf(n: u64, v: u64) -> Vec<u8> {
    let mut o = Vec::new();
    varint(n << 3, &mut o);
    varint(v, &mut o);
    o
}
fn lf(n: u64, b: &[u8]) -> Vec<u8> {
    let mut o = Vec::new();
    varint(n << 3 | 2, &mut o);
    varint(b.len() as u64, &mut o);
    o.extend_from_slice(b);
    o
}
/// Payload laid out like the real dump: 1=type, 5.1={secs,nanos}, 19.2=text.
fn payload(ty: u64, secs: u64, nanos: u64, text: &str, model: Option<&str>) -> Vec<u8> {
    let mut meta = lf(1, &[vf(1, secs), vf(2, nanos)].concat());
    if let Some(m) = model {
        meta.extend(lf(9, &lf(7, m.as_bytes())));
    }
    // As on a real Mac: user text at 19.2; model reply at 20.1 (copy at 20.8, thinking at 20.3).
    let body = if ty == 15 {
        lf(
            20,
            &[
                lf(3, b"thinking, not shown"),
                lf(1, text.as_bytes()),
                lf(8, text.as_bytes()),
            ]
            .concat(),
        )
    } else {
        lf(19, &lf(2, text.as_bytes()))
    };
    [vf(1, ty), vf(4, 3), lf(5, &meta), body].concat()
}

fn make_db(dir: &Path, id: &str, steps: &[(i64, i64, Vec<u8>)]) {
    let db = rusqlite::Connection::open(dir.join(format!("{id}.db"))).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE `steps` (`idx` integer,`step_type` integer NOT NULL DEFAULT 0,`status` integer NOT NULL DEFAULT 0,`has_subtrajectory` numeric NOT NULL DEFAULT false,`metadata` blob,`error_details` blob,`permissions` blob,`task_details` blob,`render_info` blob,`step_payload` blob,`step_format` integer NOT NULL DEFAULT 0,PRIMARY KEY (`idx`));
         CREATE TABLE `trajectory_meta` (`trajectory_id` text,`cascade_id` text,`trajectory_type` integer,`source` integer,PRIMARY KEY (`trajectory_id`));",
    )
    .unwrap();
    for (idx, ty, p) in steps {
        db.execute(
            "INSERT INTO steps (idx, step_type, step_payload) VALUES (?1, ?2, ?3)",
            rusqlite::params![idx, ty, p],
        )
        .unwrap();
    }
    // Leave the connection open without checkpointing: data lives in the -wal.
    std::mem::forget(db);
}

fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    make_db(
        t.path(),
        A,
        &[
            (
                0,
                14,
                payload(14, 1_797_074_242, 426_501_000, "Fix the build", None),
            ),
            (
                1,
                15,
                payload(
                    15,
                    1_797_074_243,
                    489_000_000,
                    "Looking now.",
                    Some("gemini-3-pro"),
                ),
            ),
            (2, 132, payload(132, 1_797_074_250, 0, "tool call text", None)),
            (3, 14, vec![0xff, 0xff, 0xff]),
            (4, 15, payload(15, 1_797_074_260, 5_000_000, "Fixed.", None)),
            (5, 101, payload(101, 1_797_074_261, 0, "checkpoint", None)),
        ],
    );
    std::fs::write(t.path().join(format!("{B}.pb")), [7u8; 64]).unwrap();
    t
}

#[test]
fn imports_user_and_assistant_steps_in_order() {
    let t = fixture();
    let p = t.path().join(format!("{A}.db"));
    assert_eq!(detect(&p).unwrap().kind, SourceKind::Antigravity);
    let mut src = open(&p).unwrap();
    let cs: Vec<_> = src.conversations().map(|c| c.unwrap()).collect();
    assert_eq!(cs.len(), 1);
    let c = &cs[0];
    assert_eq!(c.external_id, A);
    assert_eq!(c.title, "Fix the build");
    assert_eq!(c.model.as_deref(), Some("gemini-3-pro"));
    let got: Vec<_> = c.messages.iter().map(|m| (m.role, m.text.as_str())).collect();
    assert_eq!(
        got,
        [
            (Role::User, "Fix the build"),
            (Role::Assistant, "Looking now."),
            (Role::Assistant, "Fixed.")
        ]
    );
    assert_eq!(c.messages[0].created_at, Some(1_797_074_242_426));
    assert_eq!(c.messages[2].created_at, Some(1_797_074_260_005));
    assert_eq!(c.created_at, 1_797_074_242_426);
    assert_eq!(c.updated_at, 1_797_074_260_005);
}

#[test]
fn folder_skips_pb_and_reimport_adds_nothing() {
    let t = fixture();
    assert_eq!(detect(t.path()).unwrap().kind, SourceKind::Antigravity);
    let mut store = Store::open_in_memory().unwrap();
    let first = store.ingest_source(&mut *open(t.path()).unwrap()).unwrap();
    assert_eq!(first.messages_added, 3);
    let second = store.ingest_source(&mut *open(t.path()).unwrap()).unwrap();
    assert_eq!(second.messages_added, 0);
    assert_eq!(second.conversations_new, 0);
}

#[test]
fn pb_is_a_clear_error() {
    let t = fixture();
    let err = open(&t.path().join(format!("{B}.pb"))).err().unwrap();
    assert!(matches!(err, SourceError::Parse(_)));
    let s = err.to_string();
    assert!(s.contains("encrypted") && s.contains("not supported"), "{s}");
}

#[test]
fn original_files_are_not_modified() {
    let t = fixture();
    let p = t.path().join(format!("{A}.db"));
    let wal = t.path().join(format!("{A}.db-wal"));
    let before = (
        std::fs::read(&p).unwrap(),
        std::fs::read(&wal).unwrap_or_default(),
    );
    let mut src = open(&p).unwrap();
    assert_eq!(src.conversations().count(), 1);
    assert_eq!(
        before,
        (
            std::fs::read(&p).unwrap(),
            std::fs::read(&wal).unwrap_or_default()
        )
    );
}
