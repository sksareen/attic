use attic_core::{Conversation, FixtureSource, Message, Role, SourceKind};
use attic_store::{HashEmbedder, MatchKind, Query, Store};

fn conv(source: SourceKind, id: &str, title: &str, msgs: &[(&str, &str)], t: i64) -> Conversation {
    Conversation {
        source,
        external_id: id.into(),
        title: title.into(),
        model: None,
        created_at: t,
        updated_at: t,
        messages: msgs
            .iter()
            .map(|(r, x)| Message::new(if *r == "u" { Role::User } else { Role::Assistant }, *x))
            .collect(),
    }
}

fn sample() -> Vec<Conversation> {
    vec![
        conv(
            SourceKind::Claude,
            "a",
            "Move the side project off Postgres onto SQLite?",
            &[
                ("u", "Is Postgres overkill for one user?"),
                ("a", "SQLite with WAL and FTS5 is the better fit."),
            ],
            3,
        ),
        conv(
            SourceKind::Chatgpt,
            "b",
            "SQLite FTS5 ranking with bm25",
            &[
                ("u", "How do I weight titles?"),
                ("a", "Use bm25 column weights."),
            ],
            2,
        ),
        conv(
            SourceKind::Gemini,
            "c",
            "Lisbon visa checklist",
            &[
                ("u", "Portugal digital nomad visa?"),
                ("a", "Proof of remote income and insurance."),
            ],
            1,
        ),
        conv(
            SourceKind::ClaudeCode,
            "d",
            "Redact API keys before inserting",
            &[
                ("u", "store this: sk-proj-abcdefghijklmnopqrstuvwxyz123456"),
                ("a", "Added redact.rs, database writes are safe now."),
            ],
            4,
        ),
    ]
}

#[test]
fn fake_source_end_to_end() {
    let mut s = Store::open_in_memory().unwrap();
    let mut src = FixtureSource::new(SourceKind::Fixture, sample());
    let st = s.ingest_source(&mut src).unwrap();
    assert_eq!(st.conversations_new, 4);
    assert_eq!(st.messages_added, 8);
    assert_eq!(st.secrets_redacted, 1);
    let hits = s.search(&Query::parse("sqlite")).unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits[0].snippet.contains('\u{2}'));
}

#[test]
fn reimport_adds_nothing() {
    let mut s = Store::open_in_memory().unwrap();
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    let mut again = IngestTotals::default();
    for c in sample() {
        let st = s.ingest(&c).unwrap();
        again.0 += st.messages_added;
        again.1 += st.conversations_new;
    }
    assert_eq!(again, IngestTotals(0, 0));
    assert_eq!(s.stats().unwrap().messages, 8);
}

#[derive(Debug, Default, PartialEq)]
struct IngestTotals(usize, usize);

#[test]
fn live_sync_appends_new_messages_only() {
    let mut s = Store::open_in_memory().unwrap();
    let mut c = sample().remove(0);
    s.ingest(&c).unwrap();
    c.messages
        .push(Message::new(Role::User, "Decided: migrate this weekend."));
    c.updated_at = 10;
    let st = s.ingest(&c).unwrap();
    assert_eq!(st.messages_added, 1);
    let got = s.get(&c.short_id()).unwrap().unwrap();
    assert_eq!(got.conversation.messages.len(), 3);
    assert_eq!(got.conversation.updated_at, 10);
    assert!(!s.search(&Query::parse("weekend")).unwrap().is_empty());
}

#[test]
fn secrets_never_reach_disk() {
    let mut s = Store::open_in_memory().unwrap();
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    let n: i64 = s
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE text LIKE '%sk-proj-%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
    assert!(s.search(&Query::parse("abcdefghijklmnop")).unwrap().is_empty());
}

#[test]
fn source_and_date_filters() {
    let mut s = Store::open_in_memory().unwrap();
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    let h = s.search(&Query::parse("sqlite from:chatgpt")).unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].source, SourceKind::Chatgpt);
    let h = s.search(&Query::parse("database from:code")).unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].source, SourceKind::ClaudeCode);
    let mut q = Query::parse("sqlite");
    q.since = Some(3);
    assert_eq!(s.search(&q).unwrap().len(), 1);
}

#[test]
fn title_outranks_body() {
    let mut s = Store::open_in_memory().unwrap();
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    let h = s.search(&Query::parse("bm25")).unwrap();
    assert_eq!(h[0].title, "SQLite FTS5 ranking with bm25");
}

#[test]
fn empty_query_lists_recent() {
    let mut s = Store::open_in_memory().unwrap();
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    let h = s.search(&Query::parse("")).unwrap();
    assert_eq!(h.len(), 4);
    assert_eq!(h[0].source, SourceKind::ClaudeCode);
}

#[test]
fn hybrid_search_finds_by_vocabulary_overlap() {
    let mut s = Store::open_in_memory()
        .unwrap()
        .with_embedder(Box::new(HashEmbedder::default()));
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    let h = s.search(&Query::parse("~postgres database")).unwrap();
    assert!(!h.is_empty());
    assert_eq!(h[0].title, "Move the side project off Postgres onto SQLite?");
    assert!(h.iter().any(|x| x.kind != MatchKind::Keyword));
}

#[test]
fn embed_missing_backfills() {
    let mut s = Store::open_in_memory().unwrap();
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    let mut s = s.with_embedder(Box::new(HashEmbedder::default()));
    assert_eq!(s.embed_missing().unwrap(), 4);
    assert_eq!(s.embed_missing().unwrap(), 0);
    assert_eq!(s.stats().unwrap().embedded, 4);
}

#[test]
fn renamed_conversation_is_reindexed() {
    let mut s = Store::open_in_memory().unwrap();
    let mut c = sample().remove(2);
    s.ingest(&c).unwrap();
    c.title = "Portugal residency paperwork".into();
    s.ingest(&c).unwrap();
    assert_eq!(s.search(&Query::parse("residency")).unwrap().len(), 1);
    assert!(s.search(&Query::parse("checklist")).unwrap().is_empty());
}

#[test]
fn reopen_keeps_data_and_schema() {
    let dir = std::env::temp_dir().join(format!("attic-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("vault.db");
    {
        let mut s = Store::open(&path).unwrap();
        s.ingest(&sample()[0]).unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), 2);
    assert_eq!(s.stats().unwrap().conversations, 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn messages_found_later_are_shown_in_time_order() {
    let mut s = Store::open_in_memory().unwrap();
    let m = |role, text: &str, t| Message {
        role,
        text: text.into(),
        created_at: Some(t),
    };
    let mut c = Conversation {
        source: SourceKind::Antigravity,
        external_id: "late".into(),
        title: "t".into(),
        model: None,
        created_at: 1,
        updated_at: 4,
        messages: vec![m(Role::User, "q1", 1), m(Role::User, "q2", 3)],
    };
    s.ingest(&c).unwrap();
    // A second pass finds the replies.
    c.messages = vec![
        m(Role::User, "q1", 1),
        m(Role::Assistant, "a1", 2),
        m(Role::User, "q2", 3),
        m(Role::Assistant, "a2", 4),
    ];
    s.ingest(&c).unwrap();
    let got = s.get(&c.short_id()).unwrap().unwrap().conversation;
    let texts: Vec<_> = got.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["q1", "a1", "q2", "a2"]);
}

#[test]
fn secrets_report_groups_by_key_and_holds_no_secret() {
    let mut s = Store::open_in_memory().unwrap();
    let key = "sk-proj-abcdefghijklmnopqrstuvwxyz123456";
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    // The same key pasted again in another chat, plus a GitHub token.
    let mut c = sample().remove(0);
    c.external_id = "other".into();
    c.title = "Deploy script".into();
    c.messages[0].text = format!("why does {key} fail? also ghp_abcdefghijklmnopqrstuvwxyz0123456789AB");
    s.ingest(&c).unwrap();

    let rep = s.secrets().unwrap();
    assert_eq!(rep.len(), 2, "{rep:#?}");
    let openai = &rep[0];
    assert_eq!(openai.kind, "OpenAI API key");
    assert_eq!(openai.hint, "sk-proj-…3456");
    assert_eq!(openai.chats.len(), 2);
    assert_eq!(rep[1].kind, "GitHub token");
    let json = serde_json::to_string(&rep).unwrap();
    assert!(!json.contains("abcdefghijklmnop"), "{json}");

    // Re-importing records nothing twice.
    s.ingest(&c).unwrap();
    assert_eq!(s.secrets().unwrap()[0].times, 2);
}

#[test]
fn reimport_fills_secrets_for_messages_stored_earlier() {
    let mut s = Store::open_in_memory().unwrap();
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    // Simulate a vault from before sightings were recorded.
    s.connection()
        .execute("DELETE FROM secret_sightings", [])
        .unwrap();
    assert!(s.secrets().unwrap().is_empty());
    for c in sample() {
        s.ingest(&c).unwrap();
    }
    assert_eq!(s.secrets().unwrap().len(), 1);
}
