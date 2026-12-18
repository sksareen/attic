use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Where a conversation came from. Stored as the string from [`SourceKind::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    Chatgpt,
    Claude,
    Gemini,
    ClaudeCode,
    Codex,
    Cursor,
    /// T3 Code (`~/.t3/userdata/statev2.sqlite`).
    T3Code,
    /// Google Antigravity (`~/.gemini/antigravity/conversations/`).
    Antigravity,
    /// Synthetic data used by tests and the bench.
    Fixture,
}

impl SourceKind {
    pub const ALL: [SourceKind; 9] = [
        SourceKind::Chatgpt,
        SourceKind::Claude,
        SourceKind::Gemini,
        SourceKind::ClaudeCode,
        SourceKind::Codex,
        SourceKind::Cursor,
        SourceKind::T3Code,
        SourceKind::Antigravity,
        SourceKind::Fixture,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Chatgpt => "chatgpt",
            SourceKind::Claude => "claude",
            SourceKind::Gemini => "gemini",
            SourceKind::ClaudeCode => "claude-code",
            SourceKind::Codex => "codex",
            SourceKind::Cursor => "cursor",
            SourceKind::T3Code => "t3-code",
            SourceKind::Antigravity => "antigravity",
            SourceKind::Fixture => "fixture",
        }
    }

    pub fn parse(s: &str) -> Option<SourceKind> {
        SourceKind::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Coding agents, as opposed to chat apps. Used by the `from:code` filter.
    pub fn is_coding_agent(self) -> bool {
        matches!(
            self,
            SourceKind::ClaudeCode
                | SourceKind::Codex
                | SourceKind::Cursor
                | SourceKind::T3Code
                | SourceKind::Antigravity
        )
    }

    /// Two-letter prefix for human-friendly conversation ids, e.g. `cl_2f9c`.
    pub fn id_prefix(self) -> &'static str {
        match self {
            SourceKind::Chatgpt => "gp",
            SourceKind::Claude => "cl",
            SourceKind::Gemini => "gm",
            SourceKind::ClaudeCode => "cc",
            SourceKind::Codex => "cx",
            SourceKind::Cursor => "cu",
            SourceKind::T3Code => "t3",
            SourceKind::Antigravity => "ag",
            SourceKind::Fixture => "fx",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
    Tool,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::System => "system",
            Role::Tool => "tool",
        }
    }
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "user" => Some(Role::User),
            "assistant" => Some(Role::Assistant),
            "system" => Some(Role::System),
            "tool" => Some(Role::Tool),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub text: String,
    /// Unix milliseconds. `None` when the source has no per-message time.
    pub created_at: Option<i64>,
}

impl Message {
    pub fn new(role: Role, text: impl Into<String>) -> Self {
        Message {
            role,
            text: text.into(),
            created_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    pub source: SourceKind,
    /// The id the source itself uses (ChatGPT conversation id, JSONL session id...).
    pub external_id: String,
    pub title: String,
    /// Model name or, for coding agents, the project path.
    pub model: Option<String>,
    /// Unix milliseconds.
    pub created_at: i64,
    pub updated_at: i64,
    pub messages: Vec<Message>,
}

impl Conversation {
    /// Stable, short, human-friendly id, e.g. `cl_2f9c1a07b3`.
    pub fn short_id(&self) -> String {
        self.short_id_with_len(10)
    }

    /// Same id with `hex_len` hash characters. The store uses a longer one in
    /// the rare case the 10-character id collides.
    pub fn short_id_with_len(&self, hex_len: usize) -> String {
        let h = sha256_hex(&format!("{}\u{0}{}", self.source.as_str(), self.external_id));
        format!("{}_{}", self.source.id_prefix(), &h[..hex_len.min(64)])
    }
}

/// Content hash of one message within its conversation. Same conversation, same
/// position-independent text and role → same hash, so a message seen twice
/// (export + live sync) is stored once.
pub fn message_hash(source: SourceKind, external_id: &str, msg: &Message) -> String {
    sha256_hex(&format!(
        "{}\u{0}{}\u{0}{}\u{0}{}\u{0}{}",
        source.as_str(),
        external_id,
        msg.role.as_str(),
        msg.created_at.map(|t| t.to_string()).unwrap_or_default(),
        msg.text
    ))
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_kind_round_trips() {
        for k in SourceKind::ALL {
            assert_eq!(SourceKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(SourceKind::parse("nope"), None);
    }

    #[test]
    fn short_id_is_stable_and_prefixed() {
        let c = Conversation {
            source: SourceKind::Claude,
            external_id: "abc".into(),
            title: "t".into(),
            model: None,
            created_at: 0,
            updated_at: 0,
            messages: vec![],
        };
        let id = c.short_id();
        assert!(id.starts_with("cl_"));
        assert_eq!(id.len(), 13);
        assert_eq!(id, c.short_id());
    }

    #[test]
    fn message_hash_depends_on_role_and_text() {
        let a = Message::new(Role::User, "hi");
        let b = Message::new(Role::Assistant, "hi");
        let c = Message::new(Role::User, "hi!");
        let h = |m| message_hash(SourceKind::Chatgpt, "x", m);
        assert_ne!(h(&a), h(&b));
        assert_ne!(h(&a), h(&c));
        assert_eq!(h(&a), h(&Message::new(Role::User, "hi")));
    }
}
