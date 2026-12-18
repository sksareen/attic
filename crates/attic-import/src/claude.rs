//! Claude.ai data export: a zip (or folder, or bare file) holding
//! `conversations.json`, plus `users.json` / `projects.json` which are ignored.
//!
//! Handled: `chat_messages[].content[]` text blocks joined with newlines,
//! falling back to the flat `text` field; `human` -> user, `assistant` ->
//! assistant; untitled chats are named after the first user message.
//! Skipped: non-text content blocks (tool use, thinking), attachments,
//! messages with no text, chats with no messages.

use std::path::Path;

use attic_core::{Conversation, Message, Role, Source, SourceError, SourceKind};
use serde_json::Value;

use crate::util::{is_conversations_json, iso_field, perr, read_json_entries, str_field, truncate_title};

pub struct ClaudeExport {
    items: Vec<Result<Conversation, SourceError>>,
}

impl ClaudeExport {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let files = read_json_entries(path, &is_conversations_json)?;
        if files.is_empty() {
            return Err(perr(format!(
                "{}: expected conversations.json in the Claude export",
                path.display()
            )));
        }
        let mut items = Vec::new();
        for (name, v) in files {
            let arr = v.as_array().ok_or_else(|| {
                perr(format!(
                    "{} ({name}): expected a JSON array of conversations",
                    path.display()
                ))
            })?;
            for (i, c) in arr.iter().enumerate() {
                match parse_conversation(c) {
                    Ok(Some(c)) => items.push(Ok(c)),
                    Ok(None) => {}
                    Err(e) => items.push(Err(perr(format!("{name}[{i}]: {e}")))),
                }
            }
        }
        Ok(ClaudeExport { items })
    }
}

impl Source for ClaudeExport {
    fn kind(&self) -> SourceKind {
        SourceKind::Claude
    }
    fn conversations(&mut self) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        Box::new(std::mem::take(&mut self.items).into_iter())
    }
}

fn message_text(m: &Value) -> String {
    if let Some(blocks) = m.get("content").and_then(Value::as_array) {
        let t: Vec<&str> = blocks
            .iter()
            .filter(|b| str_field(b, "type").is_none_or(|t| t == "text"))
            .filter_map(|b| str_field(b, "text"))
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !t.is_empty() {
            return t.join("\n");
        }
    }
    str_field(m, "text").unwrap_or("").to_string()
}

fn parse_conversation(c: &Value) -> Result<Option<Conversation>, String> {
    let id = str_field(c, "uuid").ok_or("missing field \"uuid\"")?.to_string();
    let raw = c
        .get("chat_messages")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("conversation {id}: missing field \"chat_messages\""))?;
    let mut messages = Vec::new();
    for m in raw {
        let role = match str_field(m, "sender") {
            Some("human") | Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => continue,
        };
        let text = message_text(m);
        if text.trim().is_empty() {
            continue;
        }
        messages.push(Message {
            role,
            text,
            created_at: iso_field(m, "created_at"),
        });
    }
    if messages.is_empty() {
        return Ok(None);
    }
    let created = iso_field(c, "created_at")
        .or_else(|| messages.iter().find_map(|m| m.created_at))
        .unwrap_or(0);
    let updated = iso_field(c, "updated_at")
        .or_else(|| messages.iter().rev().find_map(|m| m.created_at))
        .unwrap_or(created);
    let title = match str_field(c, "name").map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => t.to_string(),
        None => messages
            .iter()
            .find(|m| m.role == Role::User)
            .map(|m| truncate_title(&m.text, 80))
            .unwrap_or_else(|| "Untitled".into()),
    };
    Ok(Some(Conversation {
        source: SourceKind::Claude,
        external_id: id,
        title,
        model: None,
        created_at: created,
        updated_at: updated.max(created),
        messages,
    }))
}
