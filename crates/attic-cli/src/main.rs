//! `attic`: search, read and serve your local AI chat history.

mod fmt;
mod mcp;
mod sync;
mod ui;
mod views;
mod work;

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use attic_embed::BGE_SMALL;
use attic_store::{Query, Store, VaultStats};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use fmt::Marks;
use ui::Ui;
use views::*;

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
        /// Print clean Markdown instead of the terminal view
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
    /// What you and your coding agents are working on now, grouped into projects:
    /// stopped (needs you), working, for review, done
    Work {
        #[command(subcommand)]
        action: Option<WorkCmd>,
        /// How far back to look, in hours
        #[arg(long, default_value_t = 48)]
        hours: u64,
        /// Leave out chats whose folder contains this (repeatable)
        #[arg(long)]
        hide: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Keys and tokens you pasted into AI chats, so you know what to rotate
    Secrets {
        /// Also list random-looking tokens that match no known key shape
        #[arg(long)]
        all: bool,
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
    /// The local model behind search by meaning
    #[command(subcommand)]
    Model(ModelCmd),
}

#[derive(Subcommand)]
enum WorkCmd {
    /// Put a chat in another project (an empty name puts it back)
    Move { id: String, project: String },
    /// Mark a chat as looked at, so a finished turn stops asking for review
    Seen { id: String },
}

#[derive(Subcommand)]
enum ModelCmd {
    /// Download the model (34 MB, once, from Hugging Face) and embed the vault.
    /// The only command in attic that uses the network.
    Pull,
    /// Show whether the model is installed and how much of the vault is embedded
    Status {
        #[arg(long)]
        json: bool,
    },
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
        .with_embedder(attic_embed::best_available(&home_dir()?));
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
        Cmd::Show { id, md, json } => show(&id, md, json),
        Cmd::Recent { from, limit, json } => recent(from, limit, json),
        Cmd::Work {
            action,
            hours,
            hide,
            json,
        } => work_cmd(action, hours, hide, json),
        Cmd::Secrets { all, json } => secrets(all, json),
        Cmd::Stats { json } => stats(json),
        Cmd::Doctor { json } => doctor(json),
        Cmd::Sync(a) => sync::run(a, home_dir()?),
        Cmd::Model(ModelCmd::Pull) => model_pull(),
        Cmd::Model(ModelCmd::Status { json }) => model_status(json),
        Cmd::Mcp => {
            let (store, _) = open_store()?;
            mcp::run(store)
        }
    }
}

fn model_pull() -> Result<()> {
    let home = home_dir()?;
    let spec = &BGE_SMALL;
    println!(
        "downloading {} ({}) from huggingface.co/{} @ {}",
        spec.name,
        fmt::human_bytes(spec.total_bytes()),
        spec.repo,
        &spec.revision[..10]
    );
    let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
    let mut last = 0u64;
    spec.pull(&home, |file, done, total| {
        let pct = done * 100 / total.max(1);
        if tty && (pct != last || done == total) {
            eprint!("\r  {file:<24} {pct:>3}%");
            if done == total {
                eprintln!();
            }
        }
        last = pct;
    })
    .map_err(|e| anyhow!("{e}"))?;
    println!("verified checksums; installed in {}", spec.dir(&home).display());
    let (mut store, _) = open_store()?;
    let pending = store.stats().map_err(|e| anyhow!("{e}"))?.conversations;
    if pending > 0 {
        println!("embedding the vault for search by meaning (runs on this machine)...");
    }
    let t = std::time::Instant::now();
    let n = store.embed_missing().map_err(|e| anyhow!("{e}"))?;
    println!("embedded {n} conversations in {:.1}s", t.elapsed().as_secs_f64());
    Ok(())
}

fn model_status(json: bool) -> Result<()> {
    let home = home_dir()?;
    let spec = &BGE_SMALL;
    let installed = spec.is_installed(&home);
    let (store, _) = open_store()?;
    let total = store.stats().map_err(|e| anyhow!("{e}"))?.conversations;
    let embedded: i64 = store.connection().query_row(
        "SELECT COUNT(*) FROM embeddings WHERE model = ?1",
        [spec.name],
        |r| r.get(0),
    )?;
    if json {
        print_json(&json!({
            "model": spec.name,
            "installed": installed,
            "path": spec.dir(&home).display().to_string(),
            "conversations": total,
            "embedded": embedded,
        }));
    } else if installed {
        println!(
            "model      {} (installed in {})",
            spec.name,
            spec.dir(&home).display()
        );
        println!("embedded   {embedded} of {total} conversations");
    } else {
        println!("model      not installed; search by meaning uses a word-overlap stand-in");
        println!(
            "           run `attic model pull` ({} download)",
            fmt::human_bytes(spec.total_bytes())
        );
    }
    Ok(())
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
                "keys_redacted": s.keys_redacted,
                "tokens_hidden": s.tokens_hidden,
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
        print_import(&Ui::detect(), &notes, &targets, &results);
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
    print_search(&Ui::detect(), text, &hits, ms);
    Ok(())
}

fn show(id: &str, md: bool, json: bool) -> Result<()> {
    let (store, _) = open_store()?;
    let sc = store.get(id.trim()).map_err(|e| anyhow!("{e}"))?.ok_or_else(|| {
        anyhow!("no conversation with id '{id}' (find ids with `attic search` or `attic recent`)")
    })?;
    if json {
        print_json(&fmt::conversation_json(&sc.short_id, &sc.conversation));
    } else if md {
        print!("{}", fmt::markdown(&sc.short_id, &sc.conversation));
    } else {
        print_conversation(&Ui::detect(), &sc.short_id, &sc.conversation);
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
        print_recent(&Ui::detect(), &hits);
    }
    Ok(())
}

fn work_cmd(action: Option<WorkCmd>, hours: u64, hide: Vec<String>, json: bool) -> Result<()> {
    let (store, _) = open_store()?;
    let home = home_dir()?;
    match action {
        Some(WorkCmd::Move { id, project }) => {
            let ext = work::move_chat(&store, &home, &id, &project)?;
            if json {
                print_json(&json!({"moved": ext, "project": project}))
            } else {
                println!("moved {ext} to {project}")
            }
            Ok(())
        }
        Some(WorkCmd::Seen { id }) => {
            let ext = work::mark_seen(&store, &home, &id)?;
            if json {
                print_json(&json!({"seen": ext}))
            }
            Ok(())
        }
        None => {
            let items = work::board(
                &store,
                &home,
                &work::Options {
                    since_hours: hours.max(1),
                    hide,
                },
            )?;
            let on = work::now_on(&items);
            let gs = work::groups(items);
            if json {
                print_json(&work::to_json(&gs, on));
            } else {
                work::print(&gs, on, std::io::IsTerminal::is_terminal(&std::io::stdout()));
            }
            Ok(())
        }
    }
}

fn secrets(all: bool, json: bool) -> Result<()> {
    let (store, _) = open_store()?;
    let rep = store.secrets().map_err(|e| anyhow!("{e}"))?;
    let conversations = store.stats().map_err(|e| anyhow!("{e}"))?.conversations;
    if json {
        let keys: Vec<_> = rep.iter().filter(|r| all || r.known_kind).collect();
        print_json(&json!({
            "secrets": keys,
            "random_tokens_hidden": if all { 0 } else { rep.len() - keys.len() },
            "note": "attic never stores the secrets themselves; hint shows a prefix and the last 4 characters",
        }));
    } else {
        print_secrets(&Ui::detect(), &rep, all, conversations);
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
        print_stats(
            &Ui::detect(),
            &s,
            bytes,
            store.embedder_name() == Some(BGE_SMALL.name),
        );
    }
    Ok(())
}

fn doctor(json: bool) -> Result<()> {
    let (store, path) = open_store()?;
    let s = store.stats().map_err(|e| anyhow!("{e}"))?;
    let schema = store.schema_version().map_err(|e| anyhow!("{e}"))?;
    let bytes = db_bytes(&path);
    let dirs = attic_import::default_agent_dirs();
    let embedder = if store.embedder_name() == Some(BGE_SMALL.name) {
        format!("{} (local model, runs on this machine)", BGE_SMALL.name)
    } else {
        "hash stand-in (matches shared words, not meaning); run `attic model pull`".to_string()
    };
    if json {
        print_json(&json!({
            "vault": path.display().to_string(),
            "db_bytes": bytes,
            "schema_version": schema,
            "conversations": s.conversations,
            "messages": s.messages,
            "embedded": s.embedded,
            "embedder": embedder,
            "network": "attic makes no outbound requests, except `attic model pull` when you run it",
            "agent_dirs": dirs.iter().map(|d| json!({"source": d.kind.as_str(), "path": d.path.display().to_string()})).collect::<Vec<_>>(),
        }));
    } else {
        let local = store.embedder_name() == Some(BGE_SMALL.name);
        print_doctor(&Ui::detect(), &path, bytes, schema, &s, &dirs, (&embedder, local));
    }
    Ok(())
}
