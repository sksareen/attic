//! Google Antigravity agent conversations (best effort; the format is
//! undocumented). A folder like `~/.gemini/antigravity/conversations` holds
//! one SQLite file per conversation, `<uuid>.db` (WAL mode), whose `steps`
//! table stores plain protobuf in `step_payload`.
//!
//! Handled: step type 14 = user message, 15 = assistant message, both with the
//! text at field path 19.2; timestamp at 5.1 as `{1: secs, 2: nanos}`;
//! `external_id` = the file's uuid; title = first user message (80 chars).
//! `model` is taken from 5.9.7 when it looks like a model name (low confidence).
//! Skipped: every other step type (tool calls such as 132, planner and
//! checkpoint steps), steps whose payload does not decode, and the older
//! `<uuid>.pb` files, which are encrypted: opening one is a clear error.
//!
//! The database is never opened in place: the `.db`, `-wal` and `-shm` are
//! copied to a temp dir first, so a running Antigravity is not disturbed.

use std::path::{Path, PathBuf};

use attic_core::{Conversation, Message, Role, Source, SourceError, SourceKind};

use crate::proto;
use crate::util::{looks_like_uuid_stem, perr, truncate_title};

pub struct AntigravityConversation {
    files: Vec<PathBuf>,
}

fn is_db(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("db"))
        && p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(looks_like_uuid_stem)
}

fn uuid_dbs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_db(p))
        .collect();
    v.sort();
    v
}

/// Used by `detect`: is this an Antigravity conversation file or folder?
pub(crate) fn looks_like(path: &Path) -> bool {
    if path.is_file() {
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(looks_like_uuid_stem)
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("db") || e.eq_ignore_ascii_case("pb"))
    } else {
        path.is_dir() && !uuid_dbs(path).is_empty()
    }
}

impl AntigravityConversation {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        if path.is_file() {
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pb")) {
                return Err(perr(format!(
                    "{}: older Antigravity conversations (.pb) are encrypted and not supported",
                    path.display()
                )));
            }
            return Ok(Self {
                files: vec![path.to_path_buf()],
            });
        }
        let files = uuid_dbs(path);
        if files.is_empty() {
            return Err(perr(format!(
                "{}: expected an Antigravity conversations folder containing <uuid>.db files",
                path.display()
            )));
        }
        Ok(Self { files })
    }
}

impl Source for AntigravityConversation {
    fn kind(&self) -> SourceKind {
        SourceKind::Antigravity
    }
    fn conversations(&mut self) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        Box::new(self.files.iter().filter_map(|f| match parse_db(f) {
            Ok(Some(c)) => Some(Ok(c)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }))
    }
}

fn ts_ms(payload: &[u8]) -> Option<i64> {
    let secs = i64::try_from(proto::get_varint(payload, &[5, 1, 1])?).ok()?;
    let nanos = proto::get_varint(payload, &[5, 1, 2]).unwrap_or(0) as i64;
    secs.checked_mul(1000)?.checked_add(nanos / 1_000_000)
}

/// Only names from known model families: field 5.9.7 also holds opaque ids
/// (seen on a real Mac: a 23-char random token), which mean nothing to a reader.
fn looks_like_model(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    [
        "gemini", "claude", "gpt", "o1", "o3", "o4", "llama", "gemma", "mistral", "deepseek", "qwen",
    ]
    .iter()
    .any(|f| l.starts_with(f) || l.contains(&format!("/{f}")))
        && (3..=64).contains(&s.len())
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
}

fn copy_to_temp(db: &Path) -> Result<(tempfile::TempDir, PathBuf), SourceError> {
    let dir = tempfile::tempdir()?;
    let name = db.file_name().ok_or_else(|| perr("no file name"))?;
    let dst = dir.path().join(name);
    std::fs::copy(db, &dst)?;
    for suffix in ["-wal", "-shm"] {
        let mut src = db.as_os_str().to_owned();
        src.push(suffix);
        let src = PathBuf::from(src);
        if src.is_file() {
            let mut d = dst.as_os_str().to_owned();
            d.push(suffix);
            std::fs::copy(&src, PathBuf::from(d))?;
        }
    }
    Ok((dir, dst))
}

fn parse_db(path: &Path) -> Result<Option<Conversation>, SourceError> {
    let external_id = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (_guard, copy) = copy_to_temp(path)?;
    let bad = |e: rusqlite::Error| {
        perr(format!(
            "{}: not a readable Antigravity database ({e})",
            path.display()
        ))
    };
    let db = rusqlite::Connection::open(&copy).map_err(bad)?;
    let mut stmt = db
        .prepare("SELECT step_type, step_payload FROM steps WHERE step_type IN (14, 15) ORDER BY idx")
        .map_err(bad)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)))
        .map_err(bad)?;

    let mut messages = Vec::new();
    let mut model: Option<String> = None;
    for row in rows {
        let Ok((ty, Some(payload))) = row else { continue };
        // User turns (14) carry text at 19.2. Model turns (15) carry the reply at 20.1, with a
        // copy at 20.8; 20.3 looks like thinking or a summary and 20.7 a tool call, both skipped.
        let text = if ty == 14 {
            proto::get_str(&payload, &[19, 2])
        } else {
            proto::get_str(&payload, &[20, 1])
                .filter(|t| !t.trim().is_empty())
                .or_else(|| proto::get_str(&payload, &[20, 8]))
        };
        let Some(text) = text else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let role = if ty == 14 { Role::User } else { Role::Assistant };
        if role == Role::Assistant && model.is_none() {
            model = proto::get_str(&payload, &[5, 9, 7])
                .filter(|m| looks_like_model(m))
                .map(str::to_string);
        }
        messages.push(Message {
            role,
            text: text.to_string(),
            created_at: ts_ms(&payload),
        });
    }
    if messages.is_empty() {
        return Ok(None);
    }
    let mtime = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let created = messages.iter().find_map(|m| m.created_at).unwrap_or(mtime);
    let updated = messages
        .iter()
        .rev()
        .find_map(|m| m.created_at)
        .unwrap_or(created);
    let title = messages
        .iter()
        .find(|m| m.role == Role::User)
        .map(|m| truncate_title(&m.text, 80))
        .unwrap_or_else(|| "Untitled".into());
    Ok(Some(Conversation {
        source: SourceKind::Antigravity,
        external_id,
        title,
        model,
        created_at: created,
        updated_at: updated.max(created),
        messages,
    }))
}
