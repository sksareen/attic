//! T3 Code (pingdotgg/t3code) history: the `statev2.sqlite` database in
//! `~/.t3/userdata`, or that folder.
//!
//! The database is in WAL mode and T3 Code may be running, so we never open
//! the user's file. `statev2.sqlite` and its `-wal` / `-shm` files are copied
//! into a temp dir and the copy is opened (and dropped again before `open`
//! returns). Nothing is written to the original.
//!
//! Handled (schema v2): one conversation per row of
//! `orchestration_v2_projection_threads`; `external_id` = `thread_id`; title =
//! `payload_json.title` (column, then first user message, as fallbacks);
//! `model` = the model from
//! `payload_json.modelSelection.model` (just the model if the provider is
//! unknown). Messages come from `orchestration_v2_projection_messages`
//! (`payload_json.text`, ordered by `created_at` then `message_id`); times are
//! the ISO-8601 `createdAt` converted to Unix milliseconds.
//! Schema v1 (`projection_threads` / `projection_thread_messages`) is read as
//! a fallback for threads the v2 tables do not contain (older installs that
//! never migrated, or only partly), with the same rules (`text`, `is_streaming`,
//! `model_selection_json`).
//!
//! Skipped: soft-deleted threads (`deleted_at` set), threads without
//! importable messages, rows still `streaming`, roles other than user and
//! assistant (system, tool, and other plumbing), and rows with no text
//! (attachment-only, empty). Tool calls, plans and other turn items live in
//! other tables and are not imported. Consecutive assistant text items stay
//! separate messages, as T3 Code stores them.
//!
//! TODO(dedupe): threads on provider `claudeAgent` may also exist under
//! `~/.claude/projects`. The join key is the provider's native session id,
//! embedded in `orchestration_v2_projection_runs.provider_thread_id`,
//! `..._provider_threads.provider_thread_id` and `active_provider_thread_id`
//! as `provider-thread:provider:claudeAgent:native-thread:<id>` (percent-
//! encoded; `pending:run:...` until the provider reports its real id).
//! It is not read here; no cross-source dedupe is done yet.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use attic_core::{Conversation, Message, Role, Source, SourceError, SourceKind};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::util::{parse_iso, perr};

pub const DB_NAME: &str = "statev2.sqlite";

pub struct T3CodeHistory {
    conversations: Vec<Conversation>,
}

/// `path` as the database file: the file itself, or `<dir>/statev2.sqlite`.
pub(crate) fn db_path(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        let p = path.join(DB_NAME);
        return p.is_file().then_some(p);
    }
    (path.is_file() && path.file_name().is_some_and(|n| n == DB_NAME)).then(|| path.to_path_buf())
}

/// Cheap, read-only check used by `detect`: SQLite header plus a T3 Code table.
/// Uses `immutable=1` so no lock or `-shm` file is touched on the original.
pub(crate) fn looks_like_t3(db: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    if std::fs::File::open(db)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_err()
        || &head != b"SQLite format 3\0"
    {
        return false;
    }
    let uri = format!(
        "file:{}?immutable=1",
        db.display().to_string().replace('?', "%3f")
    );
    let Ok(conn) =
        Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)
    else {
        return false;
    };
    if has_table(&conn, "orchestration_v2_projection_messages")
        || has_table(&conn, "projection_thread_messages")
    {
        return true;
    }
    // Brand new database whose schema is still only in the WAL.
    let wal = db.with_file_name(format!("{DB_NAME}-wal"));
    std::fs::metadata(wal).is_ok_and(|m| m.len() > 0)
}

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |_| Ok(()),
    )
    .is_ok()
}

fn sql_err(db: &Path, e: rusqlite::Error) -> SourceError {
    perr(format!("{}: {e}", db.display()))
}

impl T3CodeHistory {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        if !path.exists() {
            return Err(perr(format!("{}: no such file or folder", path.display())));
        }
        let db = db_path(path).ok_or_else(|| {
            perr(format!(
                "{}: expected T3 Code's {DB_NAME} or the ~/.t3/userdata folder containing it",
                path.display()
            ))
        })?;
        let tmp = tempfile::tempdir()?;
        let copy = tmp.path().join(DB_NAME);
        std::fs::copy(&db, &copy)?;
        for suffix in ["-wal", "-shm"] {
            let src = db.with_file_name(format!("{DB_NAME}{suffix}"));
            if src.is_file() {
                // May vanish between the check and the copy (checkpoint): ignore.
                let _ = std::fs::copy(&src, tmp.path().join(format!("{DB_NAME}{suffix}")));
            }
        }
        // Read-write on the private copy so SQLite can recover the WAL.
        let conn = Connection::open_with_flags(
            &copy,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| sql_err(&db, e))?;
        let conversations = read_all(&conn).map_err(|e| sql_err(&db, e))?;
        if conversations.is_empty()
            && !has_table(&conn, "orchestration_v2_projection_messages")
            && !has_table(&conn, "projection_thread_messages")
        {
            return Err(perr(format!(
                "{}: not a T3 Code database (no message tables)",
                db.display()
            )));
        }
        Ok(T3CodeHistory { conversations })
    }
}

impl Source for T3CodeHistory {
    fn kind(&self) -> SourceKind {
        SourceKind::T3Code
    }
    fn conversations(&mut self) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        Box::new(self.conversations.drain(..).map(Ok))
    }
}

fn read_all(conn: &Connection) -> rusqlite::Result<Vec<Conversation>> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    if has_table(conn, "orchestration_v2_projection_threads")
        && has_table(conn, "orchestration_v2_projection_messages")
    {
        read_v2(conn, &mut out, &mut seen)?;
    }
    if has_table(conn, "projection_threads") && has_table(conn, "projection_thread_messages") {
        read_v1(conn, &mut out, &seen)?;
    }
    Ok(out)
}

fn read_v2(
    conn: &Connection,
    out: &mut Vec<Conversation>,
    seen: &mut HashSet<String>,
) -> rusqlite::Result<()> {
    let mut threads = conn.prepare(
        "SELECT thread_id, title, default_provider, created_at, updated_at, payload_json
         FROM orchestration_v2_projection_threads WHERE deleted_at IS NULL
         ORDER BY created_at, thread_id",
    )?;
    let mut msgs = conn.prepare(
        "SELECT role, streaming, created_at, payload_json
         FROM orchestration_v2_projection_messages WHERE thread_id = ?1
         ORDER BY created_at, message_id",
    )?;
    let rows: Vec<(String, String, String, String, String, String)> = threads
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })?
        .collect::<Result<_, _>>()?;
    for (id, col_title, provider, created, updated, payload) in rows {
        seen.insert(id.clone());
        let p: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
        let mut messages = Vec::new();
        let mut it = msgs.query([&id])?;
        while let Some(r) = it.next()? {
            let role: String = r.get(0)?;
            let streaming: i64 = r.get(1)?;
            let col_ts: String = r.get(2)?;
            let pj: String = r.get(3)?;
            let m: Value = serde_json::from_str(&pj).unwrap_or(Value::Null);
            let ts = m
                .get("createdAt")
                .and_then(Value::as_str)
                .and_then(parse_iso)
                .or_else(|| parse_iso(&col_ts));
            if let Some(msg) = make_message(&role, streaming != 0, m.get("text").and_then(Value::as_str), ts)
            {
                messages.push(msg);
            }
        }
        let title = p.get("title").and_then(Value::as_str).unwrap_or(&col_title);
        let model = p.pointer("/modelSelection/model").and_then(Value::as_str);
        if let Some(c) = build(&id, title, &provider, model, &created, &updated, messages) {
            out.push(c);
        }
    }
    Ok(())
}

fn read_v1(conn: &Connection, out: &mut Vec<Conversation>, seen: &HashSet<String>) -> rusqlite::Result<()> {
    let mut threads = conn.prepare(
        "SELECT thread_id, title, created_at, updated_at, model_selection_json
         FROM projection_threads WHERE deleted_at IS NULL ORDER BY created_at, thread_id",
    )?;
    let mut msgs = conn.prepare(
        "SELECT role, is_streaming, created_at, text
         FROM projection_thread_messages WHERE thread_id = ?1 ORDER BY created_at, message_id",
    )?;
    let rows: Vec<(String, String, String, String, Option<String>)> = threads
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<_, _>>()?;
    for (id, title, created, updated, sel) in rows {
        if seen.contains(&id) {
            continue;
        }
        let mut messages = Vec::new();
        let mut it = msgs.query([&id])?;
        while let Some(r) = it.next()? {
            let role: String = r.get(0)?;
            let streaming: i64 = r.get(1)?;
            let ts: String = r.get(2)?;
            let text: Option<String> = r.get(3)?;
            if let Some(m) = make_message(&role, streaming != 0, text.as_deref(), parse_iso(&ts)) {
                messages.push(m);
            }
        }
        let sel: Value = sel
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let provider = sel
            .get("provider")
            .or_else(|| sel.get("instanceId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let model = sel.get("model").and_then(Value::as_str);
        if let Some(c) = build(&id, &title, provider, model, &created, &updated, messages) {
            out.push(c);
        }
    }
    Ok(())
}

fn make_message(role: &str, streaming: bool, text: Option<&str>, ts: Option<i64>) -> Option<Message> {
    let role = match role {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return None,
    };
    let text = text?;
    if streaming || text.trim().is_empty() {
        return None;
    }
    let mut m = Message::new(role, text);
    m.created_at = ts;
    Some(m)
}

fn build(
    id: &str,
    title: &str,
    provider: &str,
    model: Option<&str>,
    created: &str,
    updated: &str,
    messages: Vec<Message>,
) -> Option<Conversation> {
    if messages.is_empty() {
        return None;
    }
    let first_ts = messages.iter().filter_map(|m| m.created_at).min().unwrap_or(0);
    let last_ts = messages
        .iter()
        .filter_map(|m| m.created_at)
        .max()
        .unwrap_or(first_ts);
    let title = if title.trim().is_empty() {
        crate::util::title_from_user_text(
            messages
                .iter()
                .filter(|m| m.role == Role::User)
                .map(|m| m.text.as_str()),
            80,
        )
        .unwrap_or_default()
    } else {
        title.trim().to_string()
    };
    // The model alone; the provider id ("claudeAgent") is noise to a reader.
    let model = model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or_else(|| Some(provider.trim().to_string()).filter(|p| !p.is_empty()));
    Some(Conversation {
        source: SourceKind::T3Code,
        external_id: id.to_string(),
        title,
        model,
        created_at: parse_iso(created).unwrap_or(first_ts),
        updated_at: parse_iso(updated).unwrap_or(last_ts),
        messages,
    })
}
