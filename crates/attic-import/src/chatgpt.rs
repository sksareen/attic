//! ChatGPT data export: a zip (or folder, or bare file) holding
//! `conversations.json` / `conversations-NNN.json`.
//!
//! Handled: the visible branch only (walk `current_node` up through `parent`;
//! edited or regenerated branches are abandoned), user/assistant text,
//! multimodal text parts, code / execution output / browsing quotes as `tool`
//! messages, model from `metadata.model_slug`.
//! Skipped: system messages, `is_visually_hidden_from_conversation`, empty
//! text, reasoning ("thoughts") blocks, image/audio pointers, empty chats.

use std::collections::HashSet;
use std::path::Path;

use attic_core::{Conversation, Message, Role, Source, SourceError, SourceKind};
use serde_json::Value;

use crate::util::{is_conversations_json, perr, read_json_entries, secs_to_ms, str_field};

pub struct ChatgptExport {
    items: Vec<Result<Conversation, SourceError>>,
}

impl ChatgptExport {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let files = read_json_entries(path, &is_conversations_json)?;
        if files.is_empty() {
            return Err(perr(format!(
                "{}: expected conversations.json (or conversations-000.json ...) in the ChatGPT export",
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
        Ok(ChatgptExport { items })
    }
}

impl Source for ChatgptExport {
    fn kind(&self) -> SourceKind {
        SourceKind::Chatgpt
    }
    fn conversations(&mut self) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        Box::new(std::mem::take(&mut self.items).into_iter())
    }
}

fn f64_field(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64)
}

fn visible_path(c: &Value) -> Vec<&Value> {
    let Some(mapping) = c.get("mapping").and_then(Value::as_object) else {
        return vec![];
    };
    // Start node: current_node, else follow the last child from a root.
    let mut cur: Option<String> = str_field(c, "current_node")
        .filter(|id| mapping.contains_key(*id))
        .map(str::to_string);
    if cur.is_none() {
        let root = mapping.iter().find(|(_, n)| {
            n.get("parent")
                .and_then(Value::as_str)
                .is_none_or(|p| !mapping.contains_key(p))
        });
        let mut id = root.map(|(k, _)| k.clone());
        let mut seen = HashSet::new();
        while let Some(i) = id {
            if !seen.insert(i.clone()) {
                break;
            }
            cur = Some(i.clone());
            id = mapping[&i]
                .get("children")
                .and_then(Value::as_array)
                .and_then(|a| a.last())
                .and_then(Value::as_str)
                .filter(|c| mapping.contains_key(*c))
                .map(str::to_string);
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    while let Some(id) = cur {
        if !seen.insert(id.clone()) {
            break;
        }
        let Some(node) = mapping.get(&id) else { break };
        out.push(node);
        cur = node.get("parent").and_then(Value::as_str).map(str::to_string);
    }
    out.reverse();
    out
}

fn content_text(content: &Value) -> String {
    let ctype = str_field(content, "content_type").unwrap_or("text");
    if matches!(ctype, "thoughts" | "reasoning_recap" | "user_editable_context") {
        return String::new();
    }
    let mut pieces: Vec<String> = Vec::new();
    if let Some(parts) = content.get("parts").and_then(Value::as_array) {
        for p in parts {
            match p {
                Value::String(s) => pieces.push(s.clone()),
                Value::Object(_) => {
                    if let Some(t) = str_field(p, "text") {
                        pieces.push(t.to_string());
                    }
                }
                _ => {}
            }
        }
    } else if let Some(t) = str_field(content, "text") {
        pieces.push(t.to_string());
    } else if let Some(r) = str_field(content, "result") {
        pieces.push(r.to_string());
    }
    pieces.retain(|s| !s.trim().is_empty());
    pieces.join("\n")
}

fn parse_conversation(c: &Value) -> Result<Option<Conversation>, String> {
    let id = str_field(c, "id")
        .or_else(|| str_field(c, "conversation_id"))
        .ok_or("missing field \"id\" (or \"conversation_id\")")?
        .to_string();
    if c.get("mapping").is_none() {
        return Err(format!("conversation {id}: missing field \"mapping\""));
    }
    let mut messages = Vec::new();
    let mut model: Option<String> = None;
    for node in visible_path(c) {
        let Some(m) = node.get("message").filter(|m| m.is_object()) else {
            continue;
        };
        let role = match m.pointer("/author/role").and_then(Value::as_str) {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            Some("tool") => Role::Tool,
            _ => continue,
        };
        if m.pointer("/metadata/is_visually_hidden_from_conversation")
            .and_then(Value::as_bool)
            == Some(true)
        {
            continue;
        }
        let Some(content) = m.get("content") else { continue };
        let text = content_text(content);
        if text.trim().is_empty() {
            continue;
        }
        if model.is_none() && role == Role::Assistant {
            model = m
                .pointer("/metadata/model_slug")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        messages.push(Message {
            role,
            text,
            created_at: f64_field(m, "create_time").map(secs_to_ms),
        });
    }
    if messages.is_empty() {
        return Ok(None);
    }
    let first_ts = messages.iter().find_map(|m| m.created_at);
    let last_ts = messages.iter().rev().find_map(|m| m.created_at);
    let created = f64_field(c, "create_time")
        .map(secs_to_ms)
        .or(first_ts)
        .unwrap_or(0);
    let updated = f64_field(c, "update_time")
        .map(secs_to_ms)
        .or(last_ts)
        .unwrap_or(created);
    let title = match str_field(c, "title").map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => t.to_string(),
        None => messages
            .iter()
            .find(|m| m.role == Role::User)
            .map(|m| crate::util::truncate_title(&m.text, 80))
            .unwrap_or_else(|| "Untitled".into()),
    };
    Ok(Some(Conversation {
        source: SourceKind::Chatgpt,
        external_id: id,
        title,
        model,
        created_at: created,
        updated_at: updated.max(created),
        messages,
    }))
}
