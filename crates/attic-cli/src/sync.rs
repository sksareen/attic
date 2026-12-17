//! `attic sync`: run the live-sync daemon, print its token, tail its log.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use attic_sync::{Shutdown, SyncConfig, DEFAULT_PORT};
use clap::{Args, Subcommand};
use serde_json::Value;

#[derive(Args)]
pub struct SyncArgs {
    #[command(subcommand)]
    sub: Option<SyncSub>,
    /// Loopback port for the browser-extension endpoint
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,
    /// Watch this folder for export zips (default: ~/Downloads)
    #[arg(long, conflicts_with = "no_downloads")]
    downloads: Option<PathBuf>,
    /// Do not watch Downloads
    #[arg(long)]
    no_downloads: bool,
}

#[derive(Subcommand)]
enum SyncSub {
    /// Print the endpoint token (paste it into the extension's options page)
    Token,
    /// Show the sync log
    Log {
        #[arg(short = 'n', default_value_t = 20)]
        n: usize,
        /// Keep printing new lines
        #[arg(long)]
        follow: bool,
    },
}

pub fn run(args: SyncArgs, home: PathBuf) -> Result<()> {
    match args.sub {
        Some(SyncSub::Token) => {
            println!("{}", attic_sync::load_or_create_token(&home)?);
            Ok(())
        }
        Some(SyncSub::Log { n, follow }) => log(&home, n, follow),
        None => daemon(args.port, args.downloads, args.no_downloads, home),
    }
}

fn daemon(port: u16, downloads: Option<PathBuf>, no_downloads: bool, home: PathBuf) -> Result<()> {
    let downloads = if no_downloads {
        None
    } else {
        downloads.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")))
    };
    let agent_dirs = attic_import::default_agent_dirs();
    println!("attic sync");
    if agent_dirs.is_empty() {
        println!("  agents     none found (~/.claude/projects, ~/.codex/sessions)");
    }
    for d in &agent_dirs {
        println!("  agents     {} ({})", d.path.display(), d.kind.as_str());
    }
    match &downloads {
        Some(d) if d.is_dir() => println!("  downloads  {}", d.display()),
        Some(d) => println!("  downloads  {} (missing, not watched)", d.display()),
        None => println!("  downloads  off"),
    }
    println!("  endpoint   http://127.0.0.1:{port}");
    println!("  token      {}", attic_sync::token_path(&home).display());
    println!("  log        {}", attic_sync::log_path(&home).display());
    println!("Ctrl-C to stop.");

    let cfg = SyncConfig {
        home,
        downloads,
        agent_dirs,
        port,
    };
    let shutdown = Shutdown::new();
    let sd = shutdown.clone();
    let worker = std::thread::spawn(move || attic_sync::run(cfg, sd));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let w = &worker;
    rt.block_on(async {
        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                _ = tokio::time::sleep(Duration::from_millis(200)) => {
                    if w.is_finished() { break; }
                }
            }
        }
    });
    shutdown.trigger();
    worker
        .join()
        .map_err(|_| anyhow!("sync thread panicked"))?
        .map_err(|e| anyhow!("{e}"))?;
    println!("stopped.");
    Ok(())
}

fn render(v: &Value) -> String {
    let ts = v["ts"].as_i64().unwrap_or(0);
    let secs = ts / 1000;
    let hhmm = format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60);
    let src = v["source"].as_str().unwrap_or("");
    let what = v["title"]
        .as_str()
        .or_else(|| v["path_or_id"].as_str())
        .unwrap_or("");
    if let Some(e) = v["error"].as_str() {
        return format!("{hhmm}  error  {what}: {e}");
    }
    let n = v["messages"].as_u64().unwrap_or(0);
    format!("{hhmm}  +{n} msgs  {src}  {what}")
}

fn log(home: &std::path::Path, n: usize, follow: bool) -> Result<()> {
    let path = attic_sync::log_path(home);
    if !follow && !path.exists() {
        bail!("no sync log yet at {}", path.display());
    }
    let mut total_seen = 0usize;
    let mut first = true;
    loop {
        let all = attic_sync::read_tail(home, usize::MAX);
        if first {
            for v in all.iter().skip(all.len().saturating_sub(n)) {
                println!("{}", render(v));
            }
        } else {
            for v in all.iter().skip(total_seen) {
                println!("{}", render(v));
            }
        }
        first = false;
        total_seen = all.len();
        if !follow {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
