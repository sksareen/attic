use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use attic_core::model::message_hash;
use attic_core::{redact, Conversation, Message, Role, Source, SourceError, SourceKind};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::embed::{cosine, from_blob, to_blob, Embedder};
use crate::query::Query;
use crate::schema::MIGRATIONS;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("source: {0}")]
    Source(#[from] SourceError),
    #[error("vault schema v{found} is newer than this build (v{supported}); upgrade attic")]
    TooNew { found: i64, supported: i64 },
}

/// What one ingest did. `messages_seen - messages_added` is how many were
/// already in the vault (dedupe).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct IngestStats {
    pub conversations_seen: usize,
    pub conversations_new: usize,
    pub messages_seen: usize,
    pub messages_added: usize,
    pub secrets_redacted: usize,
    /// Distinct real key shapes (OpenAI, GitHub, AWS…) newly redacted, per conversation.
    pub keys_redacted: usize,
    /// Random-looking tokens redacted (distinct per conversation).
    pub tokens_hidden: usize,
}

impl IngestStats {
    fn add(&mut self, o: &IngestStats) {
        self.conversations_seen += o.conversations_seen;
        self.conversations_new += o.conversations_new;
        self.messages_seen += o.messages_seen;
        self.messages_added += o.messages_added;
        self.secrets_redacted += o.secrets_redacted;
        self.keys_redacted += o.keys_redacted;
        self.tokens_hidden += o.tokens_hidden;
    }
}

/// One key that was pasted into chats, and where. Holds no secret: `hint` is
/// a readable prefix and the last 4 characters (`sk-proj-…Xa9f`).
#[derive(Debug, Clone, Serialize)]
pub struct SecretReport {
    pub fingerprint: String,
    pub kind: String,
    pub hint: String,
    /// False for random-looking tokens that match no known key shape.
    pub known_kind: bool,
    /// How many times it appeared (messages and titles).
    pub times: usize,
    pub first_seen: Option<i64>,
    pub last_seen: Option<i64>,
    pub chats: Vec<SecretChat>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SecretChat {
    pub short_id: String,
    pub source: SourceKind,
    pub title: String,
    pub updated_at: i64,
    /// Message positions (`-1` is the title).
    pub messages: Vec<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchKind {
    Keyword,
    Semantic,
    Both,
}

/// One search result. `snippet` marks the matched words with `\u{2}` … `\u{3}`
/// so any front end can style them.
#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub short_id: String,
    pub source: SourceKind,
    pub title: String,
    pub updated_at: i64,
    pub snippet: String,
    pub score: f64,
    pub kind: MatchKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct StoredConversation {
    pub short_id: String,
    pub conversation: Conversation,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct VaultStats {
    pub conversations: i64,
    pub messages: i64,
    pub by_source: Vec<(String, i64)>,
    pub embedded: i64,
}

pub const HIT_START: char = '\u{2}';
pub const HIT_END: char = '\u{3}';

/// The first `max` characters of `text` on one line, cut at a word, with `…` if cut.
fn opening(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    let cut = cut.rsplit_once(' ').map(|(a, _)| a).unwrap_or(&cut);
    format!("{cut}…")
}

pub struct Store {
    conn: Connection,
    embedder: Option<Box<dyn Embedder>>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Store, StoreError> {
        Store::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Store, StoreError> {
        Store::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Store, StoreError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;",
        )?;
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let supported = MIGRATIONS.len() as i64;
        if v > supported {
            return Err(StoreError::TooNew { found: v, supported });
        }
        for (i, m) in MIGRATIONS.iter().enumerate().skip(v as usize) {
            conn.execute_batch(&format!("BEGIN; {m}; PRAGMA user_version = {}; COMMIT;", i + 1))?;
        }
        Ok(Store { conn, embedder: None })
    }

    /// Enable search by meaning. Conversations ingested from now on are
    /// embedded; call [`Store::embed_missing`] for older ones.
    pub fn with_embedder(mut self, e: Box<dyn Embedder>) -> Store {
        self.embedder = Some(e);
        self
    }

    /// Name of the embedder used for search by meaning, if any.
    pub fn embedder_name(&self) -> Option<&str> {
        self.embedder.as_deref().map(|e| e.name())
    }

    /// Small key/value settings kept in the vault (`meta` table).
    pub fn meta_get(&self, key: &str) -> Result<Option<String>, StoreError> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn meta_set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64, StoreError> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// Ingest everything a source can see. Safe to run repeatedly.
    pub fn ingest_source(&mut self, src: &mut dyn Source) -> Result<IngestStats, StoreError> {
        let mut total = IngestStats::default();
        let items: Vec<_> = src.conversations().collect();
        for c in items {
            let s = self.ingest(&c?)?;
            total.add(&s);
        }
        Ok(total)
    }

    /// Ingest one conversation: redact, dedupe by message hash, reindex.
    pub fn ingest(&mut self, conv: &Conversation) -> Result<IngestStats, StoreError> {
        let mut stats = IngestStats {
            conversations_seen: 1,
            ..Default::default()
        };
        let tx = self.conn.transaction()?;

        let title = redact(&conv.title);
        stats.secrets_redacted += title.count;
        // Distinct secrets newly redacted from messages: fingerprint -> real key shape.
        let mut fresh: HashMap<String, bool> = HashMap::new();
        let mut sightings: Vec<(i64, attic_core::redact::Found, Option<i64>)> = Vec::new();

        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT id, title FROM conversations WHERE source = ?1 AND external_id = ?2",
                params![conv.source.as_str(), conv.external_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let title_changed = existing.as_ref().is_some_and(|(_, t)| *t != title.text);
        let conv_id = match existing.map(|(id, _)| id) {
            Some(id) => {
                tx.execute(
                    "UPDATE conversations SET title = ?1, model = COALESCE(?2, model),
                        updated_at = MAX(updated_at, ?3) WHERE id = ?4",
                    params![title.text, conv.model, conv.updated_at, id],
                )?;
                id
            }
            None => {
                stats.conversations_new = 1;
                // Retry with a longer id on the (rare) collision with another conversation.
                let mut id_len = 10;
                loop {
                    let sid = conv.short_id_with_len(id_len);
                    let taken: bool = tx
                        .query_row("SELECT 1 FROM conversations WHERE short_id = ?1", [&sid], |_| {
                            Ok(true)
                        })
                        .optional()?
                        .unwrap_or(false);
                    if !taken || id_len >= 64 {
                        tx.execute(
                            "INSERT INTO conversations (short_id, source, external_id, title, model, created_at, updated_at)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![
                                sid,
                                conv.source.as_str(),
                                conv.external_id,
                                title.text,
                                conv.model,
                                conv.created_at,
                                conv.updated_at
                            ],
                        )?;
                        break;
                    }
                    id_len += 6;
                }
                tx.last_insert_rowid()
            }
        };

        let mut seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), -1) + 1 FROM messages WHERE conversation_id = ?1",
            [conv_id],
            |r| r.get(0),
        )?;
        {
            let mut ins = tx.prepare_cached(
                "INSERT OR IGNORE INTO messages (conversation_id, seq, role, text, created_at, hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for m in &conv.messages {
                stats.messages_seen += 1;
                // Hash the original text so redaction rules changing later
                // doesn't make old messages look new.
                let hash = message_hash(conv.source, &conv.external_id, m);
                let r = redact(&m.text);
                let n = ins.execute(params![conv_id, seq, m.role.as_str(), r.text, m.created_at, hash])?;
                if n > 0 {
                    stats.messages_added += 1;
                    stats.secrets_redacted += r.count;
                    fresh.extend(r.found.iter().map(|f| (f.fingerprint.clone(), f.is_known_kind())));
                    sightings.extend(r.found.into_iter().map(|f| (seq, f, m.created_at)));
                    seq += 1;
                } else if !r.found.is_empty() {
                    // Already stored (and already redacted). Record where its secrets were,
                    // so re-importing an old export fills in `attic secrets`.
                    let at: Option<i64> = tx
                        .query_row("SELECT seq FROM messages WHERE hash = ?1", [&hash], |row| {
                            row.get(0)
                        })
                        .optional()?;
                    if let Some(at) = at {
                        sightings.extend(r.found.into_iter().map(|f| (at, f, m.created_at)));
                    }
                }
            }
        }

        // Titles are usually made from the first message, often cut short, so their
        // secrets repeat (or truncate) the message's. Count a title's only when no
        // message had any.
        if sightings.is_empty() {
            for f in &title.found {
                fresh.insert(f.fingerprint.clone(), f.is_known_kind());
                sightings.push((-1, f.clone(), Some(conv.updated_at)));
            }
        }
        stats.keys_redacted = fresh.values().filter(|k| **k).count();
        stats.tokens_hidden = fresh.len() - stats.keys_redacted;
        {
            let mut ins = tx.prepare_cached(
                "INSERT OR IGNORE INTO secret_sightings (conversation_id, seq, kind, fingerprint, hint, seen_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (at, f, when) in &sightings {
                ins.execute(params![conv_id, at, f.kind, f.fingerprint, f.hint, when])?;
            }
        }

        if stats.messages_added > 0 || stats.conversations_new > 0 || title_changed {
            let body = body_text(&tx, conv_id)?;
            tx.execute("DELETE FROM conv_fts WHERE rowid = ?1", [conv_id])?;
            tx.execute(
                "INSERT INTO conv_fts (rowid, title, body) VALUES (?1, ?2, ?3)",
                params![conv_id, title.text, body],
            )?;
            if let Some(e) = &self.embedder {
                let v = e.embed(&format!("{}\n{}", title.text, body));
                tx.execute(
                    "INSERT OR REPLACE INTO embeddings (conversation_id, model, dim, vector) VALUES (?1, ?2, ?3, ?4)",
                    params![conv_id, e.name(), e.dim() as i64, to_blob(&v)],
                )?;
            }
        }
        tx.commit()?;
        Ok(stats)
    }

    /// Embed conversations that have no vector from the current embedder.
    /// Returns how many were embedded.
    pub fn embed_missing(&mut self) -> Result<usize, StoreError> {
        let Some(e) = &self.embedder else {
            return Ok(0);
        };
        let ids: Vec<(i64, String, String)> = {
            let mut st = self.conn.prepare(
                "SELECT c.id, f.title, f.body FROM conversations c JOIN conv_fts f ON f.rowid = c.id
                 LEFT JOIN embeddings e ON e.conversation_id = c.id AND e.model = ?1
                 WHERE e.conversation_id IS NULL",
            )?;
            let rows = st.query_map([e.name()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        // One transaction per batch, so a long backfill keeps its progress
        // if it is interrupted.
        for chunk in ids.chunks(64) {
            let texts: Vec<String> = chunk.iter().map(|(_, t, b)| format!("{t}\n{b}")).collect();
            let vecs = e.embed_batch(&texts);
            let tx = self.conn.transaction()?;
            for ((id, _, _), v) in chunk.iter().zip(&vecs) {
                tx.execute(
                    "INSERT OR REPLACE INTO embeddings (conversation_id, model, dim, vector) VALUES (?1, ?2, ?3, ?4)",
                    params![id, e.name(), e.dim() as i64, to_blob(v)],
                )?;
            }
            tx.commit()?;
        }
        Ok(ids.len())
    }

    pub fn search(&self, q: &Query) -> Result<Vec<Hit>, StoreError> {
        let keyword = self.keyword_search(q)?;
        if !q.semantic || self.embedder.is_none() {
            return Ok(keyword);
        }
        let semantic = self.semantic_search(q)?;
        Ok(fuse(keyword, semantic, q.limit))
    }

    fn keyword_search(&self, q: &Query) -> Result<Vec<Hit>, StoreError> {
        let Some(expr) = q.fts_expr() else {
            return self.recent(q);
        };
        let mut st = self.conn.prepare_cached(
            "SELECT c.short_id, c.source, c.title, c.updated_at,
                    snippet(conv_fts, -1, char(2), char(3), '…', 16),
                    bm25(conv_fts, 10.0, 1.0)
             FROM conv_fts JOIN conversations c ON c.id = conv_fts.rowid
             WHERE conv_fts MATCH ?1 AND (?2 IS NULL OR c.updated_at >= ?2)
             ORDER BY bm25(conv_fts, 10.0, 1.0)
             LIMIT ?3",
        )?;
        // Over-fetch so the source filter (applied in Rust) still fills the page.
        let fetch = (q.limit * 8).max(64) as i64;
        let rows = st.query_map(params![expr, q.since, fetch], |r| {
            let src: String = r.get(1)?;
            Ok(Hit {
                short_id: r.get(0)?,
                source: SourceKind::parse(&src).unwrap_or(SourceKind::Fixture),
                title: r.get(2)?,
                updated_at: r.get(3)?,
                snippet: r.get(4)?,
                score: -r.get::<_, f64>(5)?,
                kind: MatchKind::Keyword,
            })
        })?;
        let mut out = Vec::new();
        for h in rows {
            let h = h?;
            if q.allows(h.source) {
                out.push(h);
                if out.len() == q.limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn recent(&self, q: &Query) -> Result<Vec<Hit>, StoreError> {
        let mut st = self.conn.prepare_cached(
            "SELECT short_id, source, title, updated_at FROM conversations
             WHERE (?1 IS NULL OR updated_at >= ?1) ORDER BY updated_at DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![q.since, (q.limit * 8).max(64) as i64], |r| {
            let src: String = r.get(1)?;
            Ok(Hit {
                short_id: r.get(0)?,
                source: SourceKind::parse(&src).unwrap_or(SourceKind::Fixture),
                title: r.get(2)?,
                updated_at: r.get(3)?,
                snippet: String::new(),
                score: 0.0,
                kind: MatchKind::Keyword,
            })
        })?;
        let mut out = Vec::new();
        for h in rows {
            let h = h?;
            if q.allows(h.source) && out.len() < q.limit {
                out.push(h);
            }
        }
        Ok(out)
    }

    /// Brute-force cosine over stored vectors. Fine to ~100k conversations;
    /// sqlite-vec replaces it if the bench says so.
    fn semantic_search(&self, q: &Query) -> Result<Vec<Hit>, StoreError> {
        let Some(e) = &self.embedder else {
            return Ok(vec![]);
        };
        if q.text.trim().is_empty() {
            return Ok(vec![]);
        }
        let qv = e.embed_query(&q.text);
        let mut st = self.conn.prepare_cached(
            "SELECT c.short_id, c.source, c.title, c.updated_at, e.vector
             FROM embeddings e JOIN conversations c ON c.id = e.conversation_id
             WHERE e.model = ?1 AND (?2 IS NULL OR c.updated_at >= ?2)",
        )?;
        let rows = st.query_map(params![e.name(), q.since], |r| {
            let src: String = r.get(1)?;
            let blob: Vec<u8> = r.get(4)?;
            Ok((
                r.get::<_, String>(0)?,
                src,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                blob,
            ))
        })?;
        let mut scored = Vec::new();
        for row in rows {
            let (short_id, src, title, updated_at, blob) = row?;
            let source = SourceKind::parse(&src).unwrap_or(SourceKind::Fixture);
            if !q.allows(source) {
                continue;
            }
            let s = cosine(&qv, &from_blob(&blob)) as f64;
            scored.push(Hit {
                short_id,
                source,
                title,
                updated_at,
                snippet: String::new(),
                score: s,
                kind: MatchKind::Semantic,
            });
        }
        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        scored.truncate(q.limit);
        // No words matched, so there is nothing to highlight: show how the chat opens.
        let mut first = self.conn.prepare_cached(
            "SELECT m.text FROM messages m JOIN conversations c ON c.id = m.conversation_id
             WHERE c.short_id = ?1 ORDER BY m.seq LIMIT 1",
        )?;
        for h in &mut scored {
            let text: Option<String> = first.query_row([&h.short_id], |r| r.get(0)).optional()?;
            h.snippet = opening(&text.unwrap_or_default(), 160);
        }
        Ok(scored)
    }

    pub fn get(&self, short_id: &str) -> Result<Option<StoredConversation>, StoreError> {
        let head = self
            .conn
            .query_row(
                "SELECT id, source, external_id, title, model, created_at, updated_at
                 FROM conversations WHERE short_id = ?1",
                [short_id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, src, external_id, title, model, created_at, updated_at)) = head else {
            return Ok(None);
        };
        let mut st = self.conn.prepare_cached(
            "SELECT role, text, created_at FROM messages WHERE conversation_id = ?1 ORDER BY seq",
        )?;
        let mut messages = st
            .query_map([id], |r| {
                let role: String = r.get(0)?;
                Ok(Message {
                    role: Role::parse(&role).unwrap_or(Role::User),
                    text: r.get(1)?,
                    created_at: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        // Messages are stored in arrival order, so a later import that fills gaps (replies
        // found on a second pass) lands at the end. When every message has a time, show them
        // by time; the sort is stable, so arrival order breaks ties.
        if messages.iter().all(|m| m.created_at.is_some()) {
            messages.sort_by_key(|m| m.created_at);
        }
        Ok(Some(StoredConversation {
            short_id: short_id.to_string(),
            conversation: Conversation {
                source: SourceKind::parse(&src).unwrap_or(SourceKind::Fixture),
                external_id,
                title,
                model,
                created_at,
                updated_at,
                messages,
            },
        }))
    }

    /// Every secret redacted on import, grouped by key (fingerprint), most widely
    /// pasted first. Holds no secret values: see [`SecretReport`].
    pub fn secrets(&self) -> Result<Vec<SecretReport>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT s.fingerprint, s.kind, s.hint, s.seq, s.seen_at,
                    c.short_id, c.source, c.title, c.updated_at
             FROM secret_sightings s JOIN conversations c ON c.id = s.conversation_id
             ORDER BY s.fingerprint, c.updated_at DESC, s.seq",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, i64>(8)?,
            ))
        })?;
        let mut out: Vec<SecretReport> = Vec::new();
        for row in rows {
            let (fp, kind, hint, seq, seen_at, short_id, src, title, updated_at) = row?;
            if out.last().map(|r| r.fingerprint != fp).unwrap_or(true) {
                out.push(SecretReport {
                    known_kind: kind != attic_core::redact::KIND_RANDOM,
                    fingerprint: fp,
                    kind,
                    hint,
                    times: 0,
                    first_seen: None,
                    last_seen: None,
                    chats: Vec::new(),
                });
            }
            let r = out.last_mut().expect("pushed above");
            r.times += 1;
            let when = seen_at.unwrap_or(updated_at);
            r.first_seen = Some(r.first_seen.map_or(when, |t| t.min(when)));
            r.last_seen = Some(r.last_seen.map_or(when, |t| t.max(when)));
            match r.chats.iter_mut().find(|c| c.short_id == short_id) {
                Some(c) => c.messages.push(seq),
                None => r.chats.push(SecretChat {
                    short_id,
                    source: SourceKind::parse(&src).unwrap_or(SourceKind::Fixture),
                    title,
                    updated_at,
                    messages: vec![seq],
                }),
            }
        }
        out.sort_by(|a, b| {
            b.known_kind
                .cmp(&a.known_kind)
                .then(b.chats.len().cmp(&a.chats.len()))
                .then(b.last_seen.cmp(&a.last_seen))
        });
        Ok(out)
    }

    pub fn stats(&self) -> Result<VaultStats, StoreError> {
        let conversations = self
            .conn
            .query_row("SELECT COUNT(*) FROM conversations", [], |r| r.get(0))?;
        let messages = self
            .conn
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
        let embedded = self
            .conn
            .query_row("SELECT COUNT(*) FROM embeddings", [], |r| r.get(0))?;
        let mut st = self
            .conn
            .prepare("SELECT source, COUNT(*) FROM conversations GROUP BY source ORDER BY 2 DESC")?;
        let by_source = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(VaultStats {
            conversations,
            messages,
            by_source,
            embedded,
        })
    }

    /// Time a closure. Used by the bench; kept here so it measures the same
    /// connection settings the product uses.
    pub fn timed<T>(&self, f: impl FnOnce(&Store) -> T) -> (T, std::time::Duration) {
        let t = Instant::now();
        let out = f(self);
        (out, t.elapsed())
    }

    /// Raw access for the bench's leak scan. Not for product code.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}

fn body_text(conn: &Connection, conv_id: i64) -> Result<String, rusqlite::Error> {
    let mut st = conn.prepare_cached("SELECT text FROM messages WHERE conversation_id = ?1 ORDER BY seq")?;
    let parts = st
        .query_map([conv_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(parts.join("\n"))
}

/// Reciprocal rank fusion of keyword and semantic lists (k = 60).
fn fuse(keyword: Vec<Hit>, semantic: Vec<Hit>, limit: usize) -> Vec<Hit> {
    const K: f64 = 60.0;
    let mut by_id: HashMap<String, Hit> = HashMap::new();
    let mut score: HashMap<String, f64> = HashMap::new();
    for (rank, h) in keyword.into_iter().enumerate() {
        *score.entry(h.short_id.clone()).or_default() += 1.0 / (K + rank as f64 + 1.0);
        by_id.insert(h.short_id.clone(), h);
    }
    for (rank, h) in semantic.into_iter().enumerate() {
        *score.entry(h.short_id.clone()).or_default() += 1.0 / (K + rank as f64 + 1.0);
        by_id
            .entry(h.short_id.clone())
            .and_modify(|k| k.kind = MatchKind::Both)
            .or_insert(h);
    }
    let mut out: Vec<Hit> = by_id
        .into_values()
        .map(|mut h| {
            h.score = score[&h.short_id];
            h
        })
        .collect();
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    out.truncate(limit);
    out
}
