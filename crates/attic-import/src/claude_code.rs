//! Claude Code history: a folder like `~/.claude/projects` holding
//! `<project-dir>/<session-uuid>.jsonl` (or a single `.jsonl`).
//!
//! Handled: one conversation per session file; `external_id` = `sessionId`
//! (file stem if absent); `model` = the session's `cwd`; title = the
//! `summary` line if any, else the first user text; text blocks kept, tool
//! calls become a one-line `[tool: <name>]` marker.
//! Skipped: `isMeta` and `isSidechain` (sub-agent) lines, `tool_result`
//! blocks (and user lines made only of them), thinking blocks, file-history
//! and other non-message line types, sessions with no text. Malformed lines
//! are skipped and counted, see [`ClaudeCodeHistory::malformed_lines`].

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use attic_core::{Conversation, Message, Role, Source, SourceError, SourceKind};
use serde_json::Value;

use crate::util::{iso_field, perr, str_field, walk_files};

pub struct ClaudeCodeHistory {
    files: Vec<PathBuf>,
    malformed: usize,
}

impl ClaudeCodeHistory {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        if !path.exists() {
            return Err(perr(format!("{}: no such file or folder", path.display())));
        }
        let files = walk_files(path, "jsonl");
        if files.is_empty() {
            return Err(perr(format!(
                "{}: expected a Claude Code projects folder containing <project>/<session>.jsonl files",
                path.display()
            )));
        }
        Ok(ClaudeCodeHistory { files, malformed: 0 })
    }

    /// Lines skipped as unparseable so far (grows as `conversations()` is consumed).
    pub fn malformed_lines(&self) -> usize {
        self.malformed
    }
}

impl Source for ClaudeCodeHistory {
    fn kind(&self) -> SourceKind {
        SourceKind::ClaudeCode
    }
    fn conversations(&mut self) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        let ClaudeCodeHistory { files, malformed } = self;
        Box::new(files.iter().filter_map(move |f| match parse_file(f, malformed) {
            Ok(Some(c)) => Some(Ok(c)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }))
    }
}

/// Text of one content value, or `None` if it carries nothing to keep.
fn content_text(content: &Value, role: Role) -> Option<String> {
    match content {
        Value::String(s) => Some(s.clone()),
        Value::Array(blocks) => {
            let mut parts = Vec::new();
            for b in blocks {
                match str_field(b, "type") {
                    Some("text") => {
                        if let Some(t) = str_field(b, "text") {
                            parts.push(t.to_string());
                        }
                    }
                    Some("tool_use") if role == Role::Assistant => {
                        parts.push(format!("[tool: {}]", str_field(b, "name").unwrap_or("unknown")));
                    }
                    _ => {}
                }
            }
            Some(parts.join("\n"))
        }
        _ => None,
    }
}

fn parse_file(path: &Path, malformed: &mut usize) -> Result<Option<Conversation>, SourceError> {
    let reader = BufReader::new(File::open(path)?);
    let mut session_id: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut summary: Option<String> = None;
    let mut messages: Vec<Message> = Vec::new();

    for line in reader.split(b'\n') {
        let line = line?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            *malformed += 1;
            continue;
        };
        if !v.is_object() {
            *malformed += 1;
            continue;
        }
        if session_id.is_none() {
            session_id = str_field(&v, "sessionId").map(str::to_string);
        }
        if cwd.is_none() {
            cwd = str_field(&v, "cwd").map(str::to_string);
        }
        let ty = str_field(&v, "type").unwrap_or("");
        if ty == "summary" {
            if summary.is_none() {
                summary = str_field(&v, "summary")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            continue;
        }
        let role = match ty {
            "user" => Role::User,
            "assistant" => Role::Assistant,
            _ => continue,
        };
        if v.get("isMeta").and_then(Value::as_bool) == Some(true)
            || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let Some(content) = v.pointer("/message/content") else {
            continue;
        };
        let Some(text) = content_text(content, role) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        messages.push(Message {
            role,
            text,
            created_at: iso_field(&v, "timestamp"),
        });
    }
    if messages.is_empty() {
        return Ok(None);
    }
    let external_id = session_id.unwrap_or_else(|| {
        path.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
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
    let title = summary.unwrap_or_else(|| {
        crate::util::title_from_user_text(
            messages
                .iter()
                .filter(|m| m.role == Role::User)
                .map(|m| m.text.as_str()),
            80,
        )
        .or_else(|| {
            messages
                .iter()
                .find(|m| m.role == Role::Assistant && !m.text.trim().is_empty())
                .map(|m| crate::util::truncate_title(m.text.lines().next().unwrap_or(""), 80))
        })
        .unwrap_or_else(|| "Untitled".into())
    });
    Ok(Some(Conversation {
        source: SourceKind::ClaudeCode,
        external_id,
        title,
        model: cwd,
        created_at: created,
        updated_at: updated.max(created),
        messages,
    }))
}
