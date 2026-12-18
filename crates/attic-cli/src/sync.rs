//! `attic sync`: run the live-sync daemon, print its token, tail its log.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use attic_sync::{Shutdown, SyncConfig, DEFAULT_PORT};
use clap::{Args, Subcommand};
use serde_json::Value;

use crate::ui::{count, pad, source_name, tilde, width, Ui};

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
    /// Let the browser extension pair itself (open for 10 minutes)
    Pair,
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
            let token = attic_sync::load_or_create_token(&home)?;
            let ui = Ui::detect();
            if ui.color {
                println!();
                print!("{}", ui.kv(&[("Token", ui.bold(&token))], 2));
                println!();
                println!(
                    "  {}",
                    ui.dim("Paste it into the browser extension's options page.")
                );
                println!();
            } else {
                // Bare value so `$(attic sync token)` keeps working.
                println!("{token}");
            }
            Ok(())
        }
        Some(SyncSub::Pair) => {
            attic_sync::open_pairing(&home)?;
            let ui = Ui::detect();
            println!();
            println!("  {}", ui.bold("Pairing is open for 10 minutes."));
            println!(
                "  {}",
                ui.dim("With attic sync running, open the Attic extension and it pairs itself.")
            );
            println!();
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
    let ui = Ui::detect();
    let mut rows: Vec<(&str, String)> = Vec::new();
    if agent_dirs.is_empty() {
        rows.push((
            "Agents",
            "none found (~/.claude/projects, ~/.codex/sessions)".into(),
        ));
    }
    for d in &agent_dirs {
        rows.push((
            "Agents",
            format!("{}  {}", source_name(d.kind.as_str()), tilde(&d.path)),
        ));
    }
    rows.push((
        "Downloads",
        match &downloads {
            Some(d) if d.is_dir() => tilde(d),
            Some(d) => format!("{} (missing, not watched)", tilde(d)),
            None => "off".to_string(),
        },
    ));
    rows.push((
        "Endpoint",
        format!("http://127.0.0.1:{port}  (browser extension)"),
    ));
    rows.push(("Token", tilde(&attic_sync::token_path(&home))));
    rows.push(("Log", tilde(&attic_sync::log_path(&home))));
    println!();
    println!(
        "  {}  {}",
        ui.bold("attic sync"),
        ui.dim("keeping your vault current")
    );
    println!();
    print!("{}", ui.kv(&rows, 2));
    println!();
    println!("  {}", ui.dim("Watching for new chats. Press Ctrl-C to stop."));
    if !home.join("sync-paired").exists() {
        println!(
            "  {}",
            ui.dim("Open the Attic browser extension now and it pairs itself.")
        );
    }
    println!();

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
    println!("  Stopped.\n");
    Ok(())
}

fn hhmm(v: &Value) -> String {
    crate::ui::local_hhmm(v["ts"].as_i64().unwrap_or(0))
}

fn render(v: &Value, ui: &Ui, sw: usize) -> String {
    let what = v["title"]
        .as_str()
        .or_else(|| v["path_or_id"].as_str())
        .unwrap_or("");
    if let Some(e) = v["error"].as_str() {
        return format!("  {}  {}  {what}: {e}", ui.dim(&hhmm(v)), ui.warn("error"));
    }
    let n = v["messages"].as_u64().unwrap_or(0) as usize;
    format!(
        "  {}  {}  {}  {what}",
        ui.dim(&hhmm(v)),
        pad(&format!("+{}", count(n, "msg", "msgs")), 8),
        pad(&source_name(v["source"].as_str().unwrap_or("")), sw),
    )
}

fn source_w(rows: &[Value]) -> usize {
    rows.iter()
        .map(|v| width(&source_name(v["source"].as_str().unwrap_or(""))))
        .max()
        .unwrap_or(0)
}

fn log(home: &std::path::Path, n: usize, follow: bool) -> Result<()> {
    let path = attic_sync::log_path(home);
    if !follow && !path.exists() {
        bail!("no sync log yet at {}", path.display());
    }
    let ui = Ui::detect();
    let mut total_seen = 0usize;
    let mut first = true;
    loop {
        let all = attic_sync::read_tail(home, usize::MAX);
        let rows: &[Value] = if first {
            &all[all.len().saturating_sub(n)..]
        } else {
            &all[total_seen.min(all.len())..]
        };
        if first {
            println!();
            if rows.is_empty() {
                println!("  {}", ui.dim("Nothing synced yet."));
            }
        }
        let sw = source_w(rows);
        for v in rows {
            println!("{}", render(v, &ui, sw));
        }
        if first && !follow {
            println!();
        }
        first = false;
        total_seen = all.len();
        if !follow {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
