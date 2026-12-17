//! Codex CLI history: a folder like `~/.codex/sessions` holding
//! `YYYY/MM/DD/rollout-*.jsonl` (or a single rollout file).
//!
//! Handled: `session_meta` (id, cwd), `response_item` messages with role
//! user/assistant (`input_text` / `output_text` content), one conversation per
//! file; `external_id` = session id (file stem if absent); `model` = cwd;
//! title = first user message. Older bare-record rollouts
//! (`{"type":"message","role":...}`) are accepted too.
//! Skipped: injected context (`<environment_context>`, `<user_instructions>`,
//! AGENTS.md instruction blocks), developer/system roles, function calls and
//! outputs, reasoning, `event_msg` / `turn_context` lines (they duplicate
//! the response items). Malformed lines are counted, see
//! [`CodexHistory::malformed_lines`].

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use attic_core::{Conversation, Message, Role, Source, SourceError, SourceKind};
use serde_json::Value;

use crate::util::{iso_field, perr, str_field, truncate_title, walk_files};

pub struct CodexHistory {
    files: Vec<PathBuf>,
    malformed: usize,
}

impl CodexHistory {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        if !path.exists() {
            return Err(perr(format!("{}: no such file or folder", path.display())));
        }
        let files = walk_files(path, "jsonl");
        if files.is_empty() {
            return Err(perr(format!(
                "{}: expected a Codex sessions folder containing YYYY/MM/DD/rollout-*.jsonl files",
                path.display()
            )));
        }
        Ok(CodexHistory { files, malformed: 0 })
    }

    /// Lines skipped as unparseable so far (grows as `conversations()` is consumed).
    pub fn malformed_lines(&self) -> usize {
        self.malformed
    }
}

impl Source for CodexHistory {
    fn kind(&self) -> SourceKind {
        SourceKind::Codex
    }
    fn conversations(&mut self) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        let CodexHistory { files, malformed } = self;
        Box::new(files.iter().filter_map(move |f| match parse_file(f, malformed) {
            Ok(Some(c)) => Some(Ok(c)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }))
    }
}

fn is_injected(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("<environment_context>")
        || t.starts_with("<user_instructions>")
        || t.starts_with("<INSTRUCTIONS>")
        || t.starts_with("# AGENTS.md instructions")
}

fn parse_file(path: &Path, malformed: &mut usize) -> Result<Option<Conversation>, SourceError> {
    let reader = BufReader::new(File::open(path)?);
    let mut id: Option<String> = None;
    let mut cwd: Option<String> = None;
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
        let ty = str_field(&v, "type").unwrap_or("");
        let payload = v.get("payload").unwrap_or(&v);
        match ty {
            "session_meta" => {
                if id.is_none() {
                    id = str_field(payload, "id").map(str::to_string);
                }
                if cwd.is_none() {
                    cwd = str_field(payload, "cwd").map(str::to_string);
                }
                continue;
            }
            // Older format: first line is {"id", "timestamp", "instructions"}.
            "" if v.get("id").is_some() => {
                if id.is_none() {
                    id = str_field(&v, "id").map(str::to_string);
                }
                continue;
            }
            "response_item" | "message" => {}
            _ => continue,
        }
        if str_field(payload, "type") != Some("message") {
            continue;
        }
        let role = match str_field(payload, "role") {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => continue,
        };
        let Some(blocks) = payload.get("content").and_then(Value::as_array) else {
            continue;
        };
        let parts: Vec<&str> = blocks
            .iter()
            .filter(|b| matches!(str_field(b, "type"), Some("input_text" | "output_text" | "text")))
            .filter_map(|b| str_field(b, "text"))
            .collect();
        let text = parts.join("\n");
        if text.trim().is_empty() {
            continue;
        }
        if role == Role::User && parts.iter().all(|p| is_injected(p)) {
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
    let external_id = id.unwrap_or_else(|| {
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
    let title = messages
        .iter()
        .find(|m| m.role == Role::User)
        .map(|m| truncate_title(&m.text, 80))
        .unwrap_or_else(|| "Untitled".into());
    Ok(Some(Conversation {
        source: SourceKind::Codex,
        external_id,
        title,
        model: cwd,
        created_at: created,
        updated_at: updated.max(created),
        messages,
    }))
}
