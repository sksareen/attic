use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use attic_core::{Conversation, Role, Source, SourceKind};
use attic_import::{chatgpt, claude, claude_code, codex, detect, gemini, open};
use attic_store::Store;
use serde_json::Value;

fn fx(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel)
}

fn collect(src: &mut dyn Source) -> Vec<Conversation> {
    src.conversations()
        .map(|c| c.expect("conversation parses"))
        .collect()
}

fn roles(c: &Conversation) -> Vec<Role> {
    c.messages.iter().map(|m| m.role).collect()
}

fn texts(c: &Conversation) -> Vec<&str> {
    c.messages.iter().map(|m| m.text.as_str()).collect()
}

fn zip_of(dir: &Path, name: &str, entries: &[(&str, Vec<u8>)]) -> PathBuf {
    let p = dir.join(name);
    let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (n, bytes) in entries {
        z.start_file(*n, opts).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap();
    p
}

#[test]
fn chatgpt_visible_branch_only() {
    let mut s = chatgpt::ChatgptExport::open(&fx("chatgpt")).unwrap();
    let cs = collect(&mut s);
    assert_eq!(cs.len(), 2, "empty system-only chat is skipped");
    let a = &cs[0];
    assert_eq!(a.source, SourceKind::Chatgpt);
    assert_eq!(a.external_id, "gpt-0001");
    assert_eq!(a.title, "Rust lifetimes");
    assert_eq!(a.model.as_deref(), Some("gpt-4o"));
    assert_eq!(a.created_at, 1_700_000_000_500);
    assert_eq!(a.updated_at, 1_700_000_300_250);
    assert_eq!(
        roles(a),
        [
            Role::User,
            Role::Assistant,
            Role::User,
            Role::Assistant,
            Role::Tool,
            Role::Assistant
        ]
    );
    assert_eq!(a.messages[0].text, "What is a lifetime in Rust?");
    assert_eq!(a.messages[0].created_at, Some(1_700_000_001_250));
    assert_eq!(
        a.messages[1].text,
        "A lifetime names how long a reference stays valid."
    );
    assert!(a.messages[3].text.starts_with("fn longest"));
    assert_eq!(a.messages[4].text, "compiled ok");
    assert!(!texts(a)
        .iter()
        .any(|t| t.contains("ABANDONED") || t.contains("internal memory")));

    let b = &cs[1];
    assert_eq!(b.external_id, "gpt-0002");
    assert_eq!(
        b.title, "What is in this picture?",
        "untitled falls back to first user text"
    );
    assert_eq!(texts(b), ["What is in this picture?", "A cat on a keyboard."]);
    assert_eq!(roles(b), [Role::User, Role::Assistant]);
    assert_eq!(b.model.as_deref(), Some("gpt-4o"));
}

#[test]
fn chatgpt_split_files_and_fallback_leaf() {
    let cs = collect(&mut chatgpt::ChatgptExport::open(&fx("chatgpt_split")).unwrap());
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0].external_id, "gpt-s-0001");
    assert_eq!(cs[1].external_id, "gpt-s-0002");
    assert_eq!(
        texts(&cs[1]),
        [
            "Second export part, no current_node",
            "Fallback to the last child works."
        ]
    );
}

#[test]
fn claude_blocks_and_flat_text() {
    let cs = collect(&mut claude::ClaudeExport::open(&fx("claude")).unwrap());
    assert_eq!(cs.len(), 2, "chat with no messages is skipped");
    let a = &cs[0];
    assert_eq!(a.external_id, "c1c1c1c1-0000-4000-8000-000000000001");
    assert_eq!(a.title, "Tokio vs async-std");
    assert_eq!(a.created_at, 1_709_632_800_123);
    assert_eq!(a.updated_at, 1_709_633_100_000);
    assert_eq!(roles(a), [Role::User, Role::Assistant]);
    assert_eq!(
        a.messages[1].text,
        "Tokio has the larger ecosystem.\nasync-std mirrors the std API."
    );
    assert_eq!(a.messages[1].created_at, Some(1_709_632_830_500));
    let b = &cs[1];
    assert!(b.messages[1].text.starts_with("Crates resolve slow"));
    assert!(b.title.starts_with("Write me a haiku about a very long"));
    assert!(b.title.chars().count() <= 80);
    assert!(b.title.ends_with('\u{2026}'));
}

#[test]
fn gemini_entries_become_one_turn_conversations() {
    let cs = collect(&mut gemini::GeminiTakeout::open(&fx("gemini")).unwrap());
    assert_eq!(cs.len(), 2, "feedback entry skipped");
    let a = &cs[0];
    assert_eq!(a.title, "How do I reverse a list in Python?");
    assert_eq!(a.created_at, 1_717_243_200_123);
    assert_eq!(roles(a), [Role::User, Role::Assistant]);
    assert_eq!(a.messages[0].text, "How do I reverse a list in Python?");
    assert_eq!(
        a.messages[1].text,
        "Use list.reverse() or slicing:\n\nxs[::-1] && xs.copy()\n\n- Fast <O(n)>\n- It's \"simple\""
    );
    assert_eq!(a.external_id.len(), 32);
    let b = &cs[1];
    assert_eq!(b.messages[0].text, "What is 2+2?");
    assert_eq!(b.messages[1].text, "4\n\nDone now");
    assert_ne!(a.external_id, b.external_id);
}

#[test]
fn gemini_html_only_is_a_clear_error() {
    let err = gemini::GeminiTakeout::open(&fx("gemini_html"))
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("JSON"), "{err}");
    assert!(err.contains("Takeout"), "{err}");
    // detect still routes it to Gemini so the user gets that message from open().
    assert_eq!(detect(&fx("gemini_html")).unwrap().kind, SourceKind::Gemini);
    assert!(open(&fx("gemini_html"))
        .err()
        .unwrap()
        .to_string()
        .contains("JSON"));
}

#[test]
fn claude_code_sessions() {
    let mut h = claude_code::ClaudeCodeHistory::open(&fx("claude_code")).unwrap();
    let cs = collect(&mut h);
    assert_eq!(h.malformed_lines(), 1);
    assert_eq!(cs.len(), 2);
    let a = cs.iter().find(|c| c.external_id.starts_with("5f0a")).unwrap();
    assert_eq!(a.title, "Fix FTS5 trigger bug");
    assert_eq!(a.model.as_deref(), Some("/home/sam/proj/attic"));
    assert_eq!(
        texts(a),
        [
            "Why does the FTS5 trigger fire twice?",
            "Let me look at the schema.\n[tool: Read]",
            "The trigger is declared twice.",
            "Thanks, please fix it."
        ]
    );
    assert_eq!(
        roles(a),
        [Role::User, Role::Assistant, Role::Assistant, Role::User]
    );
    assert_eq!(a.created_at, 1_736_499_605_000);
    assert_eq!(a.updated_at, 1_736_499_660_000);
    let b = cs.iter().find(|c| c.external_id.starts_with("7a7a")).unwrap();
    assert_eq!(b.messages.len(), 2);
    assert!(b.title.starts_with("Add a --json flag"));
    assert!(b.title.chars().count() <= 80);
}

#[test]
fn codex_skips_injected_context() {
    let mut h = codex::CodexHistory::open(&fx("codex")).unwrap();
    let cs = collect(&mut h);
    assert_eq!(h.malformed_lines(), 0);
    assert_eq!(cs.len(), 1);
    let c = &cs[0];
    assert_eq!(c.external_id, "abc123-session");
    assert_eq!(c.model.as_deref(), Some("/home/sam/proj/attic"));
    assert_eq!(c.title, "Rename the store module to vault");
    assert_eq!(roles(c), [Role::User, Role::Assistant]);
    assert_eq!(c.messages[0].created_at, Some(1_748_772_005_000));
    assert_eq!(c.messages[1].text, "Renamed the module and fixed the imports.");
}

#[test]
fn detect_folders_and_files() {
    let k = |p: &str| detect(&fx(p)).unwrap().kind;
    assert_eq!(k("chatgpt"), SourceKind::Chatgpt);
    assert_eq!(k("chatgpt_split"), SourceKind::Chatgpt);
    assert_eq!(k("claude"), SourceKind::Claude);
    assert_eq!(k("gemini"), SourceKind::Gemini);
    assert_eq!(k("claude_code"), SourceKind::ClaudeCode);
    assert_eq!(k("codex"), SourceKind::Codex);
    assert_eq!(k("chatgpt/conversations.json"), SourceKind::Chatgpt);
    assert_eq!(k("claude/conversations.json"), SourceKind::Claude);
    assert_eq!(
        k("gemini/Takeout/My Activity/Gemini Apps/MyActivity.json"),
        SourceKind::Gemini
    );
    assert_eq!(
        k("codex/2025/06/01/rollout-2025-06-01T10-00-00-abc123.jsonl"),
        SourceKind::Codex
    );
}

#[test]
fn detect_errors_say_what_was_expected() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("notes.txt"), "hello").unwrap();
    let e = detect(tmp.path()).unwrap_err().to_string();
    assert!(e.contains("expected") && e.contains("conversations.json"), "{e}");
    let e = detect(&tmp.path().join("nope")).unwrap_err().to_string();
    assert!(e.contains("no such file"), "{e}");
    fs::write(tmp.path().join("x.json"), "{\"a\":1}").unwrap();
    let e = detect(&tmp.path().join("x.json")).unwrap_err().to_string();
    assert!(e.contains("not recognised") && e.contains("expected"), "{e}");
    fs::write(tmp.path().join("bad.json"), "not json").unwrap();
    assert!(detect(&tmp.path().join("bad.json"))
        .unwrap_err()
        .to_string()
        .contains("invalid JSON"));
}

#[test]
fn zips_are_detected_and_imported() {
    let tmp = tempfile::tempdir().unwrap();
    let rd = |p: &str| fs::read(fx(p)).unwrap();

    let gpt = zip_of(
        tmp.path(),
        "chatgpt.zip",
        &[
            ("conversations.json", rd("chatgpt/conversations.json")),
            ("user.json", b"{}".to_vec()),
            ("chat.html", b"<html></html>".to_vec()),
        ],
    );
    assert_eq!(detect(&gpt).unwrap().kind, SourceKind::Chatgpt);
    assert_eq!(collect(&mut *open(&gpt).unwrap()).len(), 2);

    let cl = zip_of(
        tmp.path(),
        "claude.zip",
        &[
            ("conversations.json", rd("claude/conversations.json")),
            ("users.json", rd("claude/users.json")),
            ("projects.json", rd("claude/projects.json")),
        ],
    );
    assert_eq!(detect(&cl).unwrap().kind, SourceKind::Claude);
    let cs = collect(&mut *open(&cl).unwrap());
    assert_eq!(cs.iter().map(|c| c.messages.len()).sum::<usize>(), 4);

    let gm = zip_of(
        tmp.path(),
        "takeout.zip",
        &[(
            "Takeout/My Activity/Gemini Apps/MyActivity.json",
            rd("gemini/Takeout/My Activity/Gemini Apps/MyActivity.json"),
        )],
    );
    assert_eq!(detect(&gm).unwrap().kind, SourceKind::Gemini);
    assert_eq!(collect(&mut *open(&gm).unwrap()).len(), 2);

    let old = zip_of(
        tmp.path(),
        "bard.zip",
        &[(
            "Takeout/My Activity/Bard/MyActivity.json",
            rd("gemini/Takeout/My Activity/Gemini Apps/MyActivity.json"),
        )],
    );
    assert_eq!(detect(&old).unwrap().kind, SourceKind::Gemini);

    let split = zip_of(
        tmp.path(),
        "split.zip",
        &[
            (
                "export/conversations-000.json",
                rd("chatgpt_split/conversations-000.json"),
            ),
            (
                "export/conversations-001.json",
                rd("chatgpt_split/conversations-001.json"),
            ),
        ],
    );
    assert_eq!(collect(&mut *open(&split).unwrap()).len(), 2);

    let html = zip_of(
        tmp.path(),
        "html.zip",
        &[(
            "Takeout/My Activity/Gemini Apps/MyActivity.html",
            b"<html/>".to_vec(),
        )],
    );
    assert!(open(&html).err().unwrap().to_string().contains("JSON"));

    let junk = zip_of(tmp.path(), "junk.zip", &[("readme.txt", b"hi".to_vec())]);
    assert!(detect(&junk).unwrap_err().to_string().contains("expected"));
    let notzip = tmp.path().join("fake.zip");
    fs::write(&notzip, "nope").unwrap();
    assert!(detect(&notzip).unwrap_err().to_string().contains("zip"));
}

#[test]
fn manifest_matches_and_reimport_adds_nothing() {
    let manifest: Value = serde_json::from_slice(&fs::read(fx("expected.json")).unwrap()).unwrap();
    for (path, exp) in manifest.as_object().unwrap() {
        let mut src = open(&fx(path)).unwrap();
        let cs = collect(&mut *src);
        assert_eq!(exp["source"].as_str().unwrap(), src.kind().as_str(), "{path}");
        assert_eq!(
            exp["conversations"].as_u64().unwrap() as usize,
            cs.len(),
            "{path}"
        );
        let n: usize = cs.iter().map(|c| c.messages.len()).sum();
        assert_eq!(exp["messages"].as_u64().unwrap() as usize, n, "{path}");

        let mut store = Store::open_in_memory().unwrap();
        let first = store.ingest_source(&mut *open(&fx(path)).unwrap()).unwrap();
        assert_eq!(first.messages_added, n, "{path}: every message stored once");
        assert_eq!(first.conversations_new, cs.len(), "{path}");
        let second = store.ingest_source(&mut *open(&fx(path)).unwrap()).unwrap();
        assert_eq!(second.messages_added, 0, "{path}: reimport adds nothing");
        assert_eq!(second.conversations_new, 0, "{path}");
        assert_eq!(second.messages_seen, n, "{path}");
    }
}
