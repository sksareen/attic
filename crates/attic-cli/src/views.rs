//! Human-facing renderings of each command's output.

use std::path::{Path, PathBuf};

use attic_core::{Conversation, Role};
use attic_import::Detected;
use attic_store::{Hit, SecretReport, VaultStats};
use serde_json::Value;

use crate::fmt::human_bytes;
use crate::ui::*;

fn title_or(t: &str) -> &str {
    if t.trim().is_empty() {
        "(untitled)"
    } else {
        t
    }
}

pub fn print_recent(ui: &Ui, hits: &[Hit]) {
    println!();
    if hits.is_empty() {
        println!("  The vault is empty. Try `attic import` to add your chats.");
        println!();
        return;
    }
    println!(
        "  {}  {}",
        ui.bold("Recent conversations"),
        ui.dim(&hits.len().to_string())
    );
    println!();
    let dates: Vec<String> = hits.iter().map(|h| local_date(h.updated_at)).collect();
    let names: Vec<String> = hits.iter().map(|h| source_name(h.source.as_str())).collect();
    let dw = dates.iter().map(|d| width(d)).max().unwrap_or(0);
    let nw = names.iter().map(|n| width(n)).max().unwrap_or(0);
    let iw = hits.iter().map(|h| width(&h.short_id)).max().unwrap_or(0);
    let dot_w = if ui.color { 2 } else { 0 };
    let fixed = 2 + dw + 2 + dot_w + nw + 2 + 2 + iw;
    let avail = ui.width.saturating_sub(fixed).max(12);
    let titles: Vec<String> = hits.iter().map(|h| truncate(title_or(&h.title), avail)).collect();
    let tw = titles.iter().map(|t| width(t)).max().unwrap_or(0);
    for (i, h) in hits.iter().enumerate() {
        println!(
            "  {}  {}{}  {}  {}",
            ui.dim(&pad(&dates[i], dw)),
            ui.dot(h.source.as_str()),
            pad(&names[i], nw),
            pad(&titles[i], tw),
            ui.dim(&h.short_id),
        );
    }
    println!();
}

pub fn print_search(ui: &Ui, query: &str, hits: &[Hit], ms: f64) {
    println!();
    let took = ui.dim(&format!("· {ms:.0} ms"));
    if hits.is_empty() {
        println!("  {} {took}", ui.bold(&format!("No results for \"{query}\"")));
        println!();
        println!(
            "  {}",
            ui.dim("Tip: try fewer words, ~word for meaning search, or from:claude to filter.")
        );
        println!();
        return;
    }
    println!(
        "  {} {took}",
        ui.bold(&format!(
            "{} for \"{query}\"",
            count(hits.len(), "result", "results")
        ))
    );
    println!();
    let nw = hits.len().to_string().len();
    let indent = " ".repeat(2 + nw + 2);
    for (i, h) in hits.iter().enumerate() {
        println!(
            "  {}  {}",
            ui.dim(&rpad(&(i + 1).to_string(), nw)),
            ui.bold(&truncate(title_or(&h.title), ui.width.saturating_sub(4 + nw)))
        );
        println!(
            "{indent}{}{}",
            ui.dot(h.source.as_str()),
            ui.dim(&format!(
                "{} · {} · {}",
                source_name(h.source.as_str()),
                local_date(h.updated_at),
                h.short_id
            ))
        );
        println!(
            "{indent}{}",
            ui.snippet(&h.snippet, ui.width.saturating_sub(indent.len()))
        );
        println!();
    }
}

pub fn print_conversation(ui: &Ui, id: &str, c: &Conversation) {
    let w = ui.width.min(100);
    println!();
    println!("{}", ui.bold(title_or(&c.title)));
    let mut meta = vec![source_name(c.source.as_str())];
    if let Some(m) = &c.model {
        meta.push(m.clone());
    }
    let (started, updated) = (local_date(c.created_at), local_date(c.updated_at));
    if started == updated {
        meta.push(started);
    } else {
        meta.push(format!("started {started}, updated {updated}"));
    }
    meta.push(id.to_string());
    println!("{}{}", ui.dot(c.source.as_str()), ui.dim(&meta.join(" · ")));
    for m in &c.messages {
        println!();
        let label = match m.role {
            Role::User => ui.accent("You"),
            Role::Assistant => ui.good("Assistant"),
            other => ui.dim(other.as_str()),
        };
        println!("{label}");
        for line in wrap_text(&m.text, w.saturating_sub(2)) {
            if line.is_empty() {
                println!();
            } else {
                println!("  {line}");
            }
        }
    }
    println!();
}

pub fn print_stats(ui: &Ui, s: &VaultStats, bytes: u64, local_model: bool) {
    println!();
    println!(
        "  {}",
        ui.bold(&format!(
            "{} · {} · {}",
            count(s.conversations as usize, "conversation", "conversations"),
            count(s.messages as usize, "message", "messages"),
            human_bytes(bytes)
        ))
    );
    println!();
    let names: Vec<String> = s.by_source.iter().map(|(k, _)| source_name(k)).collect();
    let nw = names.iter().map(|n| width(n)).max().unwrap_or(0);
    let top = s.by_source.iter().map(|(_, n)| *n).max().unwrap_or(0);
    let cw = top.to_string().len();
    for ((k, n), name) in s.by_source.iter().zip(&names) {
        println!(
            "  {}{}  {}  {}",
            ui.dot(k),
            pad(name, nw),
            rpad(&n.to_string(), cw),
            ui.dim(&bar(*n, top, 20))
        );
    }
    println!();
    if local_model {
        println!(
            "  {}  {}",
            ui.dim("Meaning search"),
            format_args!("{} conversations ready", s.embedded)
        );
    } else {
        println!(
            "  {}  off · `attic model pull` turns it on (34 MB, runs locally)",
            ui.dim("Meaning search")
        );
    }
    println!();
}

pub fn print_import(ui: &Ui, notes: &[String], targets: &[PathBuf], results: &[Value]) {
    println!();
    for n in notes {
        println!("  {}", ui.dim(n));
    }
    let name = |r: &Value| {
        r.get("source")
            .and_then(Value::as_str)
            .map(kind_name)
            .unwrap_or_default()
    };
    let kw = results.iter().map(|r| width(&name(r))).max().unwrap_or(0);
    let fw = targets.iter().map(|p| width(&file_name(p))).max().unwrap_or(0);
    let (mut convs, mut msgs, mut seen, mut red) = (0, 0, 0, (0, 0));
    let num = |r: &Value, k: &str| r[k].as_u64().unwrap_or(0) as usize;
    for (r, p) in results.iter().zip(targets) {
        if let Some(e) = r.get("error").and_then(Value::as_str) {
            println!("  {} {}  {e}", ui.warn("✗"), p.display());
            continue;
        }
        let (c, m) = (num(r, "conversations_added"), num(r, "messages_added"));
        let s = num(r, "messages_already_in_vault");
        let x = (num(r, "keys_redacted"), num(r, "tokens_hidden"));
        (convs, msgs, seen) = (convs + c, msgs + m, seen + s);
        red = (red.0 + x.0, red.1 + x.1);
        println!(
            "  {} {}  {}  {}{}",
            ui.good("✓"),
            pad(&name(r), kw),
            ui.dim(&pad(&file_name(p), fw)),
            import_summary(c, m),
            import_note(ui, s, x)
        );
    }
    if results.len() > 1 {
        println!();
        println!(
            "  {}  {}{}",
            ui.bold("Total"),
            import_summary(convs, msgs),
            import_note(ui, seen, red)
        );
    }
    println!();
}

fn import_summary(c: usize, m: usize) -> String {
    if c == 0 && m == 0 {
        return "nothing new".to_string();
    }
    format!(
        "{}, {}",
        count(c, "new conversation", "new conversations"),
        count(m, "new message", "new messages")
    )
}

/// `(keys, tokens)`: real key shapes, and random-looking tokens.
fn import_note(ui: &Ui, seen: usize, (keys, tokens): (usize, usize)) -> String {
    let mut parts = Vec::new();
    if seen > 0 {
        parts.push(format!("{seen} already saved"));
    }
    if keys > 0 {
        parts.push(format!(
            "{} redacted, see `attic secrets`",
            count(keys, "key", "keys")
        ));
    }
    if tokens > 0 {
        parts.push(count(tokens, "random token hidden", "random tokens hidden"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("  {}", ui.dim(&format!("({})", parts.join(", "))))
    }
}

pub fn print_secrets(ui: &Ui, rep: &[SecretReport], all: bool, conversations: i64) {
    println!();
    let keys: Vec<&SecretReport> = rep.iter().filter(|r| r.known_kind).collect();
    let random: Vec<&SecretReport> = rep.iter().filter(|r| !r.known_kind).collect();
    let chats = |list: &[&SecretReport]| {
        list.iter()
            .flat_map(|r| r.chats.iter().map(|c| c.short_id.as_str()))
            .collect::<std::collections::HashSet<_>>()
            .len()
    };
    if conversations == 0 {
        println!("  The vault is empty. Try `attic import` first.");
        println!();
        return;
    }
    if keys.is_empty() {
        println!(
            "  {} {}",
            ui.good("✓"),
            ui.bold("No API keys or tokens found in your chats.")
        );
    } else {
        println!(
            "  {} {}",
            ui.bold(&format!(
                "{} pasted into {}",
                count(keys.len(), "key", "keys"),
                count(chats(&keys), "chat", "chats")
            )),
            ui.dim("· rotate these")
        );
        println!();
        print_secret_groups(ui, &keys, true);
    }
    if !random.is_empty() {
        if all {
            println!();
            println!(
                "  {} {}",
                ui.bold(&format!(
                    "{} in {}",
                    count(random.len(), "random-looking token", "random-looking tokens"),
                    count(chats(&random), "chat", "chats")
                )),
                ui.dim("· usually ids or hashes; rotate any you recognize as a password or key")
            );
            println!();
            print_secret_groups(ui, &random, false);
        } else {
            if keys.is_empty() {
                println!();
            }
            println!(
                "  {}",
                ui.dim(&format!(
                    "Also hid {} (usually ids, not keys). See them with --all.",
                    count(random.len(), "random-looking token", "random-looking tokens")
                ))
            );
        }
    }
    if keys.is_empty() {
        println!(
            "  {}",
            ui.dim("Chats imported by older versions are checked when you run `attic import` again.")
        );
    } else {
        println!(
            "  {}",
            ui.dim("Attic stored none of these, only [REDACTED]. Open a chat with `attic show <id>`.")
        );
    }
    println!();
}

fn print_secret_groups(ui: &Ui, list: &[&SecretReport], loud: bool) {
    let kw = list.iter().map(|r| width(&r.kind)).max().unwrap_or(0);
    let hw = list.iter().map(|r| width(&r.hint)).max().unwrap_or(0);
    let cw = list
        .iter()
        .map(|r| width(&count(r.chats.len(), "chat", "chats")))
        .max()
        .unwrap_or(0);
    for (i, r) in list.iter().enumerate() {
        if i > 0 {
            println!();
        }
        let last = r.last_seen.map(local_date).unwrap_or_default();
        let kind = pad(&r.kind, kw);
        println!(
            "  {}  {}  {}  {}",
            if loud { ui.warn(&kind) } else { kind },
            pad(&r.hint, hw),
            pad(&count(r.chats.len(), "chat", "chats"), cw),
            ui.dim(&format!("last seen {last}")),
        );
        const MAX: usize = 3;
        let names: Vec<String> = r.chats.iter().map(|c| source_name(c.source.as_str())).collect();
        let nw = names.iter().take(MAX).map(|n| width(n)).max().unwrap_or(0);
        let iw = r
            .chats
            .iter()
            .take(MAX)
            .map(|c| width(&c.short_id))
            .max()
            .unwrap_or(0);
        let dot_w = if ui.color { 2 } else { 0 };
        let avail = ui.width.saturating_sub(4 + dot_w + nw + 2 + 2 + iw).max(12);
        let titles: Vec<String> = r
            .chats
            .iter()
            .take(MAX)
            .map(|c| truncate(title_or(&c.title), avail.min(56)))
            .collect();
        let tw = titles.iter().map(|t| width(t)).max().unwrap_or(0);
        for ((c, name), title) in r.chats.iter().zip(&names).zip(&titles) {
            println!(
                "    {}{}  {}  {}",
                ui.dot(c.source.as_str()),
                pad(name, nw),
                pad(title, tw),
                ui.dim(&c.short_id),
            );
        }
        if r.chats.len() > MAX {
            println!("    {}", ui.dim(&format!("and {} more", r.chats.len() - MAX)));
        }
    }
    println!();
}

pub fn print_doctor(
    ui: &Ui,
    path: &Path,
    bytes: u64,
    schema: impl std::fmt::Display,
    s: &VaultStats,
    dirs: &[Detected],
    (embedder, local): (&str, bool),
) {
    let mut rows: Vec<(&str, String)> = vec![
        ("Vault", format!("{} ({})", tilde(path), human_bytes(bytes))),
        ("Schema", format!("v{schema}")),
        (
            "Contents",
            format!(
                "{} · {} · {} embedded",
                count(s.conversations as usize, "conversation", "conversations"),
                count(s.messages as usize, "message", "messages"),
                s.embedded
            ),
        ),
        ("Embedder", format!("{embedder} {}", ui.mark(local))),
        (
            "Network",
            format!(
                "attic makes no outbound requests, except `attic model pull` when you run it {}",
                ui.mark(true)
            ),
        ),
    ];
    if dirs.is_empty() {
        rows.push((
            "Agents",
            "no Claude Code or Codex history found on this machine".to_string(),
        ));
    }
    for d in dirs {
        rows.push((
            "Agents",
            format!("{}: {}", source_name(d.kind.as_str()), tilde(&d.path)),
        ));
    }
    println!();
    print!("{}", ui.kv(&rows, 2));
    println!();
}
