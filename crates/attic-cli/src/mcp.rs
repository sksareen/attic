//! Read-only MCP server over stdio. stdout carries the protocol; logs go to stderr.

use std::sync::Mutex;

use attic_core::SourceKind;
use attic_store::{Query, Store};
use rmcp::{
    handler::server::{tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock},
    schemars, tool, tool_handler, tool_router, ServerHandler, ServiceExt,
};
use serde::Deserialize;
use serde_json::json;

use crate::fmt::{self, Marks};

pub struct AtticServer {
    store: Mutex<Store>,
    #[allow(dead_code)] // read by the generated tool_handler
    tool_router: ToolRouter<Self>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SearchArgs {
    /// Words to look for. Plain words are matched as keywords (prefix match on the last word).
    pub query: String,
    /// Limit to one source: chatgpt, claude, gemini, claude-code, codex, cursor; or `code` for all coding agents.
    pub from: Option<String>,
    /// Only conversations updated on or after this date, YYYY-MM-DD.
    pub since: Option<String>,
    /// Also search by meaning (uses the local model if `attic model pull` has been run).
    pub semantic: Option<bool>,
    /// Maximum hits, default 10, at most 50.
    pub limit: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GetArgs {
    /// Conversation id as returned by search_chats or list_recent, e.g. `cl_2f9c1a07b3`.
    pub id: String,
    /// "markdown" (default) or "json".
    pub format: Option<String>,
    /// Truncate the transcript after this many characters (default 20000).
    pub max_chars: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RecentArgs {
    /// Limit to one source (same values as search_chats `from`).
    pub source: Option<String>,
    /// Maximum conversations, default 10, at most 50.
    pub limit: Option<u32>,
}

fn ok(text: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn err(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

fn valid_source(s: &str) -> bool {
    matches!(s, "code" | "agents" | "gpt") || SourceKind::parse(s).is_some()
}

fn valid_date(s: &str) -> bool {
    let p: Vec<&str> = s.split('-').collect();
    p.len() == 3
        && p[0].len() == 4
        && p[1].len() == 2
        && p[2].len() == 2
        && matches!(p[1].parse::<u32>(), Ok(1..=12))
        && matches!(p[2].parse::<u32>(), Ok(1..=31))
        && p[0].parse::<u32>().is_ok()
}

fn truncate_chars(s: &str, max: usize) -> (&str, bool) {
    match s.char_indices().nth(max) {
        Some((i, _)) => (&s[..i], true),
        None => (s, false),
    }
}

#[tool_router]
impl AtticServer {
    pub fn new(store: Store) -> Self {
        AtticServer {
            store: Mutex::new(store),
            tool_router: Self::tool_router(),
        }
    }

    fn store(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[tool(
        description = "Search the user's past AI conversations (ChatGPT, Claude, Gemini, Claude Code, Codex) stored locally in their Attic vault. Use this when the user refers to something they discussed before, asks 'what did I decide about X', or when earlier context (a past decision, snippet, or explanation) would help. Returns ranked hits with id, source, title, date, a snippet (matches in **bold**) and score. Follow up with get_conversation to read a full transcript. Read-only; nothing leaves the machine.",
        annotations(read_only_hint = true)
    )]
    fn search_chats(&self, Parameters(a): Parameters<SearchArgs>) -> CallToolResult {
        let mut text = a.query.clone();
        if let Some(f) = a.from.as_deref().filter(|f| !f.is_empty()) {
            if !valid_source(f) {
                return err(format!(
                    "unknown source '{f}'; use one of chatgpt, claude, gemini, claude-code, codex, cursor, code"
                ));
            }
            text.push_str(&format!(" from:{f}"));
        }
        if let Some(s) = a.since.as_deref().filter(|s| !s.is_empty()) {
            if !valid_date(s) {
                return err(format!("invalid since '{s}'; expected YYYY-MM-DD"));
            }
            text.push_str(&format!(" since:{s}"));
        }
        let mut q = Query::parse(&text);
        q.semantic |= a.semantic.unwrap_or(false);
        q.limit = a.limit.unwrap_or(10).clamp(1, 50) as usize;
        match self.store().search(&q) {
            Ok(hits) => {
                let v: Vec<_> = hits
                    .iter()
                    .map(|h| {
                        json!({
                            "id": h.short_id,
                            "source": h.source.as_str(),
                            "title": h.title,
                            "date": fmt::iso(h.updated_at),
                            "snippet": fmt::snippet(&h.snippet, Marks::Bold),
                            "score": h.score,
                        })
                    })
                    .collect();
                ok(serde_json::to_string_pretty(&v).unwrap_or_default())
            }
            Err(e) => err(format!("search failed: {e}")),
        }
    }

    #[tool(
        description = "Fetch one full conversation from the user's Attic vault by id (from search_chats or list_recent). Returns a Markdown transcript by default, or JSON with format=\"json\". Long transcripts are truncated at max_chars (default 20000) with a note.",
        annotations(read_only_hint = true)
    )]
    fn get_conversation(&self, Parameters(a): Parameters<GetArgs>) -> CallToolResult {
        let fmt_name = a.format.as_deref().unwrap_or("markdown");
        if !matches!(fmt_name, "markdown" | "json") {
            return err("format must be \"markdown\" or \"json\"");
        }
        let max = a.max_chars.unwrap_or(20_000).max(1);
        let got = self.store().get(a.id.trim());
        let sc = match got {
            Ok(Some(sc)) => sc,
            Ok(None) => return err(format!("no conversation with id '{}'", a.id)),
            Err(e) => return err(format!("lookup failed: {e}")),
        };
        let full = if fmt_name == "json" {
            serde_json::to_string_pretty(&fmt::conversation_json(&sc.short_id, &sc.conversation))
                .unwrap_or_default()
        } else {
            fmt::markdown(&sc.short_id, &sc.conversation)
        };
        let (cut, truncated) = truncate_chars(&full, max);
        let mut out = cut.to_string();
        if truncated {
            out.push_str(&format!(
                "\n\n[truncated: showing {max} of {} characters; pass a larger max_chars for more]",
                full.chars().count()
            ));
        }
        ok(out)
    }

    #[tool(
        description = "List the user's most recently updated conversations in their Attic vault, optionally for one source. Use this to see what they have been working on lately. Returns id, source, title and date for each.",
        annotations(read_only_hint = true)
    )]
    fn list_recent(&self, Parameters(a): Parameters<RecentArgs>) -> CallToolResult {
        let mut text = String::new();
        if let Some(s) = a.source.as_deref().filter(|s| !s.is_empty()) {
            if !valid_source(s) {
                return err(format!("unknown source '{s}'"));
            }
            text = format!("from:{s}");
        }
        let mut q = Query::parse(&text);
        q.limit = a.limit.unwrap_or(10).clamp(1, 50) as usize;
        match self.store().search(&q) {
            Ok(hits) => {
                let v: Vec<_> = hits
                    .iter()
                    .map(|h| {
                        json!({
                            "id": h.short_id,
                            "source": h.source.as_str(),
                            "title": h.title,
                            "date": fmt::iso(h.updated_at),
                        })
                    })
                    .collect();
                ok(serde_json::to_string_pretty(&v).unwrap_or_default())
            }
            Err(e) => err(format!("list failed: {e}")),
        }
    }

    #[tool(
        description = "Counts for the user's Attic vault: conversations and messages per source, and how many are embedded for semantic search. Use it to check what history is available before searching.",
        annotations(read_only_hint = true)
    )]
    fn vault_stats(&self) -> CallToolResult {
        match self.store().stats() {
            Ok(s) => ok(serde_json::to_string_pretty(&crate::stats_json(&s, None)).unwrap_or_default()),
            Err(e) => err(format!("stats failed: {e}")),
        }
    }
}

#[tool_handler(
    name = "attic",
    instructions = "Attic is the user's local vault of past AI conversations. Use search_chats to find earlier discussions, then get_conversation to read one. Everything is read-only and stays on the user's machine."
)]
impl ServerHandler for AtticServer {}

pub fn run(store: Store) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async {
        eprintln!("attic mcp: serving over stdio (read-only)");
        let svc = AtticServer::new(store).serve(rmcp::transport::stdio()).await?;
        svc.waiting().await?;
        Ok(())
    })
}
