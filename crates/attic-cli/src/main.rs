//! `attic`: search, read and serve your local AI chat history.

mod fmt;
mod mcp;
mod sync;

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use attic_store::{HashEmbedder, Query, Store, VaultStats};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use fmt::Marks;

#[derive(Parser)]
#[command(
    name = "attic",
    version,
    about = "A local vault for your AI chat history. Nothing leaves this machine."
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Import exports or agent history folders (no path: your coding-agent history)
    Import {
        paths: Vec<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Search the vault. Syntax: words, from:<source>, since:YYYY-MM-DD, ~word for meaning
    Search {
        #[arg(required = true)]
        query: Vec<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Print one conversation
    Show {
        id: String,
        /// Clean Markdown
        #[arg(long, conflicts_with = "json")]
        md: bool,
        #[arg(long)]
        json: bool,
    },
    /// Most recently updated conversations
    Recent {
        /// Only this source (chatgpt, claude, gemini, claude-code, codex, code)
        #[arg(long)]
        from: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Counts by source, messages, embeddings, size on disk
    Stats {
        #[arg(long)]
        json: bool,
    },
    /// Check the vault and the machine
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Run the read-only MCP server on stdio
    Mcp,
    /// Keep the vault current: watch agent folders and Downloads, serve the browser extension
    Sync(sync::SyncArgs),
}

fn home_dir() -> Result<PathBuf> {
    let dir = match std::env::var_os("ATTIC_HOME") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => {
            PathBuf::from(std::env::var_os("HOME").ok_or_else(|| anyhow!("HOME is not set; set ATTIC_HOME"))?)
                .join(".attic")
        }
    };
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

fn vault_path() -> Result<PathBuf> {
    Ok(home_dir()?.join("vault.db"))
}

fn open_store() -> Result<(Store, PathBuf)> {
    let p = vault_path()?;
    let s = Store::open(&p)
        .with_context(|| format!("opening vault {}", p.display()))?
        .with_embedder(Box::new(HashEmbedder::default()));
    Ok((s, p))
}

fn db_bytes(p: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suf| {
            let mut s = p.as_os_str().to_owned();
            s.push(suf);
            std::fs::metadata(s).ok()
        })
        .map(|m| m.len())
        .sum()
}

pub fn stats_json(s: &VaultStats, bytes: Option<u64>) -> Value {
    let mut v = json!({
        "conversations": s.conversations,
        "messages": s.messages,
        "embedded": s.embedded,
        "by_source": s.by_source.iter().map(|(k, n)| json!({"source": k, "conversations": n})).collect::<Vec<_>>(),
    });
    if let Some(b) = bytes {
        v["db_bytes"] = json!(b);
    }
    v
}

fn print_json(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn main() {
    if let Err(e) = run() {
        eprintln!("attic: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Import { paths, json } => import(paths, json),
        Cmd::Search { query, limit, json } => search(&query.join(" "), limit, json),
        Cmd::Show { id, md: _, json } => show(&id, json),
        Cmd::Recent { from, limit, json } => recent(from, limit, json),
        Cmd::Stats { json } => stats(json),
        Cmd::Doctor { json } => doctor(json),
        Cmd::Sync(a) => sync::run(a, home_dir()?),
        Cmd::Mcp => {
            let (store, _) = open_store()?;
            mcp::run(store)
        }
    }
}

fn import(paths: Vec<PathBuf>, json: bool) -> Result<()> {
    let (mut store, _) = open_store()?;
    let mut targets: Vec<PathBuf> = paths;
    let mut notes = Vec::new();
    if targets.is_empty() {
        let found = attic_import::default_agent_dirs();
        if found.is_empty() {
            notes.push(
                "no coding-agent history found (looked for ~/.claude/projects and ~/.codex/sessions)"
                    .to_string(),
            );
        }
        for d in found {
            notes.push(format!(
                "found {} history at {}",
                d.kind.as_str(),
                d.path.display()
            ));
            targets.push(d.path);
        }
    }
    let mut results = Vec::new();
    let mut failed = 0;
    for p in &targets {
        let r = attic_import::open(p)
            .map_err(|e| anyhow!("{e}"))
            .and_then(|mut src| {
                let kind = src.kind();
                store
                    .ingest_source(src.as_mut())
                    .map(|s| (kind, s))
                    .map_err(|e| anyhow!("{e}"))
            });
        match r {
            Ok((kind, s)) => results.push(json!({
                "path": p.display().to_string(),
                "source": kind.as_str(),
                "conversations_added": s.conversations_new,
                "messages_added": s.messages_added,
                "messages_already_in_vault": s.messages_seen - s.messages_added,
                "secrets_redacted": s.secrets_redacted,
            })),
            Err(e) => {
                failed += 1;
                results.push(json!({"path": p.display().to_string(), "error": e.to_string()}));
            }
        }
    }
    store.embed_missing().map_err(|e| anyhow!("{e}"))?;
    if json {
        print_json(&json!({"notes": notes, "results": results}));
    } else {
        for n in &notes {
            println!("{n}");
        }
        for r in &results {
            let path = r["path"].as_str().unwrap_or("");
            if let Some(e) = r.get("error") {
                println!("{path}: failed: {}", e.as_str().unwrap_or(""));
            } else {
                println!(
                    "{path} ({}): +{} conversations, +{} messages, {} already in vault, {} secrets redacted",
                    r["source"].as_str().unwrap_or(""),
                    r["conversations_added"],
                    r["messages_added"],
                    r["messages_already_in_vault"],
                    r["secrets_redacted"],
                );
            }
        }
    }
    if failed > 0 {
        bail!("{failed} of {} paths could not be imported", targets.len());
    }
    Ok(())
}

fn search(text: &str, limit: usize, json: bool) -> Result<()> {
    let (mut store, _) = open_store()?;
    let mut q = Query::parse(text);
    q.limit = limit.max(1);
    if q.semantic {
        store.embed_missing().map_err(|e| anyhow!("{e}"))?;
    }
    let (hits, took) = store.timed(|s| s.search(&q));
    let hits = hits.map_err(|e| anyhow!("{e}"))?;
    let ms = took.as_secs_f64() * 1000.0;
    if json {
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
                    "match": h.kind,
                })
            })
            .collect();
        print_json(&json!({"hits": v, "count": hits.len(), "ms": ms}));
        return Ok(());
    }
    let marks = if std::io::stdout().is_terminal() {
        Marks::Ansi
    } else {
        Marks::Brackets
    };
    for h in &hits {
        println!(
            "{}  {}  {}  {:.2}",
            h.source.as_str(),
            fmt::date(h.updated_at),
            h.short_id,
            h.score
        );
        println!(
            "  {}",
            if h.title.is_empty() {
                "(untitled)"
            } else {
                &h.title
            }
        );
        println!("  {}\n", fmt::snippet(&h.snippet, marks));
    }
    println!("{} hits · {:.0} ms", hits.len(), ms);
    Ok(())
}

fn show(id: &str, json: bool) -> Result<()> {
    let (store, _) = open_store()?;
    let sc = store.get(id.trim()).map_err(|e| anyhow!("{e}"))?.ok_or_else(|| {
        anyhow!("no conversation with id '{id}' (find ids with `attic search` or `attic recent`)")
    })?;
    if json {
        print_json(&fmt::conversation_json(&sc.short_id, &sc.conversation));
    } else {
        // Markdown is the readable form for both --md and the default.
        print!("{}", fmt::markdown(&sc.short_id, &sc.conversation));
    }
    Ok(())
}

fn recent(from: Option<String>, limit: usize, json: bool) -> Result<()> {
    let (store, _) = open_store()?;
    let mut q = Query::parse(&from.map(|f| format!("from:{f}")).unwrap_or_default());
    q.limit = limit.max(1);
    let hits = store.search(&q).map_err(|e| anyhow!("{e}"))?;
    if json {
        let v: Vec<_> = hits
            .iter()
            .map(|h| json!({"id": h.short_id, "source": h.source.as_str(), "title": h.title, "date": fmt::iso(h.updated_at)}))
            .collect();
        print_json(&Value::Array(v));
    } else {
        for h in &hits {
            println!(
                "{}  {}  {}  {}",
                fmt::date(h.updated_at),
                h.source.as_str(),
                h.short_id,
                h.title
            );
        }
        if hits.is_empty() {
            println!("vault is empty; try `attic import`");
        }
    }
    Ok(())
}

fn stats(json: bool) -> Result<()> {
    let (store, path) = open_store()?;
    let s = store.stats().map_err(|e| anyhow!("{e}"))?;
    let bytes = db_bytes(&path);
    if json {
        print_json(&stats_json(&s, Some(bytes)));
    } else {
        println!("conversations  {}", s.conversations);
        for (k, n) in &s.by_source {
            println!("  {k:<12} {n}");
        }
        println!("messages       {}", s.messages);
        println!("embedded       {}", s.embedded);
        println!("db size        {}", fmt::human_bytes(bytes));
    }
    Ok(())
}

fn doctor(json: bool) -> Result<()> {
    let (store, path) = open_store()?;
    let s = store.stats().map_err(|e| anyhow!("{e}"))?;
    let schema = store.schema_version().map_err(|e| anyhow!("{e}"))?;
    let bytes = db_bytes(&path);
    let dirs = attic_import::default_agent_dirs();
    let embedder = "hash-embedder (stand-in until a local model ships; matches shared words, not meaning)";
    if json {
        print_json(&json!({
            "vault": path.display().to_string(),
            "db_bytes": bytes,
            "schema_version": schema,
            "conversations": s.conversations,
            "messages": s.messages,
            "embedded": s.embedded,
            "embedder": embedder,
            "network": "attic makes no outbound requests",
            "agent_dirs": dirs.iter().map(|d| json!({"source": d.kind.as_str(), "path": d.path.display().to_string()})).collect::<Vec<_>>(),
        }));
    } else {
        println!("vault      {} ({})", path.display(), fmt::human_bytes(bytes));
        println!("schema     v{schema}");
        println!(
            "contents   {} conversations, {} messages, {} embedded",
            s.conversations, s.messages, s.embedded
        );
        println!("embedder   {embedder}");
        println!("network    attic makes no outbound requests");
        if dirs.is_empty() {
            println!("agents     no Claude Code or Codex history found on this machine");
        }
        for d in &dirs {
            println!("agents     {}: {}", d.kind.as_str(), d.path.display());
        }
    }
    Ok(())
}
