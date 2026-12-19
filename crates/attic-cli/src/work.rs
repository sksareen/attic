//! `attic work`: what you and your coding agents are working on right now, grouped into
//! projects, each chat marked stopped, working, for review or done.
//!
//! Read-only and computed at read time, so the vault schema does not change. The list comes from
//! the vault (coding-agent chats updated recently). The state of each chat comes from what is on
//! disk now:
//! - the Claude Code chat file (`~/.claude/projects/<dir>/<id>.jsonl`): when it was last written
//!   and what its last record is (a finished answer, or a step cut off);
//! - on macOS, the Claude app's record of the chat, if it has one: its title, whether it is
//!   archived, when you last looked at it, and the app's own one-line summary of the last turn
//!   (`completed`, `review_ready` or `blocked`, with what it needs from you);
//! - flag files other local tools write to `~/.attic/flags/<tool>.json`
//!   (`{"flags":[{"chat":"<chat id>","severity":"high","note":"…"}]}`); a high or critical flag
//!   marks the chat stopped.
//!
//! Projects: the chat's folder names its project (a worktree counts as its repository). A chat in
//! a folder that holds many repositories, or in your home folder, goes to the project its words
//! name most, else to "Other". `~/.attic/work.json` can rename folders, add words for a project,
//! and move one chat by hand (`attic work move <id> <project>`).

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use attic_store::Store;
use serde_json::{json, Map, Value};

const CODING_SOURCES: &[&str] = &["claude-code", "codex", "t3-code", "antigravity", "cursor"];
const WORKING_MS: i64 = 120_000; // written in the last two minutes: still going
const CUT_OFF_MS: i64 = 10 * 60_000; // a step with no answer for ten minutes: stopped
const REVIEW_READY_MS: i64 = 24 * 3_600_000; // the app says it's ready for review: green a day
const COMPLETED_MS: i64 = 6 * 3_600_000; // finished, not opened since: green six hours

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Status {
    Stopped,
    Working,
    Review,
    Done,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Stopped => "stopped",
            Status::Working => "working",
            Status::Review => "review",
            Status::Done => "done",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    pub short_id: String,
    pub source: String,
    pub title: String,
    pub status: Status,
    pub detail: String,
    pub updated: i64,
    pub you_last: i64,
    pub place: &'static str,
    pub folder: Option<String>,
    pub app_id: Option<String>,
    pub open_url: Option<String>,
    pub flag: Option<String>,
    pub project: String,
}

pub struct Options {
    pub since_hours: u64,
    pub hide: Vec<String>,
}

// ─── Settings file (~/.attic/work.json) ─────────────────────────────────────

pub fn settings_path(home: &Path) -> PathBuf {
    home.join("work.json")
}

fn load_settings(home: &Path) -> Map<String, Value> {
    fs::read(settings_path(home))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn save_settings(home: &Path, s: &Map<String, Value>) -> Result<()> {
    let p = settings_path(home);
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&Value::Object(s.clone()))?)?;
    fs::rename(&tmp, &p)?;
    Ok(())
}

fn set_in(home: &Path, section: &str, key: &str, value: Value) -> Result<()> {
    let mut s = load_settings(home);
    let entry = s.entry(section.to_string()).or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    let obj = entry.as_object_mut().unwrap();
    if value.is_null() {
        obj.remove(key);
    } else {
        obj.insert(key.to_string(), value);
    }
    save_settings(home, &s)
}

/// `attic work move <id> <project>`; an empty project puts the chat back where it would go.
pub fn move_chat(store: &Store, home: &Path, id: &str, project: &str) -> Result<String> {
    let ext = external_id(store, id)?;
    let v = if project.trim().is_empty() {
        Value::Null
    } else {
        json!(project.trim())
    };
    set_in(home, "moves", &ext, v)?;
    Ok(ext)
}

/// `attic work seen <id>`: you opened it, so a finished turn stops asking for review.
pub fn mark_seen(store: &Store, home: &Path, id: &str) -> Result<String> {
    let ext = external_id(store, id)?;
    set_in(home, "seen", &ext, json!(now_ms()))?;
    Ok(ext)
}

/// A vault short id (`cc_…`) or the chat's own id, as its external id.
fn external_id(store: &Store, id: &str) -> Result<String> {
    let c = store.connection();
    let found: Option<String> = c
        .query_row(
            "SELECT external_id FROM conversations WHERE short_id = ?1 OR external_id = ?1 LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .ok();
    found.ok_or_else(|| anyhow!("no chat with id {id}"))
}

// ─── Building the board ──────────────────────────────────────────────────────

struct Row {
    short_id: String,
    source: String,
    external: String,
    title: String,
    folder: Option<String>,
    updated: i64,
}

pub fn board(store: &Store, home: &Path, opts: &Options) -> Result<Vec<Item>> {
    let now = now_ms();
    let settings = load_settings(home);
    let since = now - (opts.since_hours as i64) * 3_600_000;
    let rows = recent_rows(store, since)?;
    let records = app_records();
    let files = chat_files(&rows);
    let flags = load_flags(home);
    let seen = settings
        .get("seen")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let user_home = std::env::var("HOME").unwrap_or_default();

    let mut items = Vec::new();
    for row in rows {
        let rec = records.get(&row.external);
        if rec
            .map(|r| r.get("isArchived").and_then(Value::as_bool) == Some(true))
            .unwrap_or(false)
        {
            continue;
        }
        let folder = rec
            .and_then(|r| r.get("cwd").and_then(Value::as_str).map(String::from))
            .or_else(|| row.folder.clone());
        if let Some(f) = &folder {
            if is_scratch(f) || opts.hide.iter().any(|h| !h.is_empty() && f.contains(h.as_str())) {
                continue;
            }
        }
        let file = files.get(&row.external);
        let mtime = file
            .and_then(|f| fs::metadata(f).ok())
            .and_then(|m| m.modified().ok())
            .map(sys_ms);
        let tail = file.map(|f| read_tail(f)).unwrap_or_default();
        let updated = mtime.unwrap_or(row.updated).max(row.updated.min(now));

        // Title: the app's name for it, else your first words.
        let app_title = rec
            .and_then(|r| r.get("title").and_then(Value::as_str))
            .filter(|t| !t.is_empty() && !t.starts_with("Local session") && !t.starts_with('<'));
        let mut title = match app_title {
            Some(t) => t.to_string(),
            None => your_words(&row.title)
                .or_else(|| first_user_words(store, &row.short_id))
                .unwrap_or_else(|| row.title.clone()),
        };
        title = one_line(&title, 80);
        if title.is_empty() {
            continue;
        }

        // What the app says about the last turn, if it still describes the last answer.
        let summary = rec.and_then(|r| r.get("postTurnSummary")).filter(|s| {
            let of = s.get("summarizes_uuid").and_then(Value::as_str);
            let last = rec
                .and_then(|r| r.get("lastAssistantUuid"))
                .and_then(Value::as_str);
            of.is_none() || last.is_none() || of == last
        });
        let cat = summary
            .and_then(|s| s.get("status_category"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let summary_detail = summary
            .and_then(|s| s.get("status_detail"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let needs = summary
            .and_then(|s| s.get("needs_action"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let interrupted = rec
            .and_then(|r| r.get("interruptedAwaitingPerson"))
            .map(|v| !v.is_null())
            .unwrap_or(false);
        let turn_end = rec
            .and_then(|r| r.get("lastTurnEdgeAt"))
            .and_then(Value::as_i64)
            .unwrap_or(updated);
        let you_last = rec
            .and_then(|r| r.get("latestUserFrameAt").and_then(Value::as_i64))
            .or(tail.you_at)
            .unwrap_or(0);
        let looked = rec
            .and_then(|r| r.get("lastFocusedAt").and_then(Value::as_i64))
            .unwrap_or(0)
            .max(seen.get(&row.external).and_then(Value::as_i64).unwrap_or(0))
            .max(you_last);
        let flag = flags.get(&row.external).cloned();

        let age = now - updated;
        let (status, detail) = if age < WORKING_MS && !tail.ended_turn {
            let step = tail
                .last_tool
                .as_deref()
                .map(|t| format!("Working: {t}"))
                .unwrap_or_else(|| "Working".into());
            (Status::Working, step)
        } else if let Some(f) = &flag {
            (Status::Stopped, f.clone())
        } else if (cat == "blocked" || !needs.is_empty() || interrupted) && age < REVIEW_READY_MS {
            let d = if !needs.is_empty() {
                needs
            } else if !summary_detail.is_empty() {
                summary_detail
            } else {
                "Waiting on you"
            };
            (Status::Stopped, format!("Needs you: {d}"))
        } else if age < WORKING_MS {
            (Status::Working, "Working".into())
        } else if !tail.ended_turn
            && tail.last_tool.is_some()
            && age > CUT_OFF_MS
            && age < REVIEW_READY_MS
            && rec.is_none()
        {
            (
                Status::Stopped,
                format!("Stopped mid-step: {}", tail.last_tool.clone().unwrap_or_default()),
            )
        } else {
            let finished = if rec.is_some() { turn_end } else { updated };
            let window = if cat == "review_ready" {
                REVIEW_READY_MS
            } else {
                COMPLETED_MS
            };
            let unseen = finished > looked + 1000;
            let d = if !summary_detail.is_empty() {
                summary_detail.to_string()
            } else {
                tail.last_text.clone().unwrap_or_default()
            };
            if unseen && now - finished < window {
                (Status::Review, d)
            } else {
                (Status::Done, d)
            }
        };

        let place = match row.source.as_str() {
            "claude-code" if rec.is_some() => "Claude app",
            "claude-code" => "Terminal",
            "codex" => "Codex",
            "t3-code" => "T3 Code",
            "antigravity" => "Antigravity",
            "cursor" => "Cursor",
            _ => "Other",
        };
        let app_id = rec
            .and_then(|r| r.get("sessionId"))
            .and_then(Value::as_str)
            .map(String::from);
        let open_url = app_id
            .as_ref()
            .map(|a| format!("claude://code/continue?session={a}"));
        items.push(Item {
            id: row.external.clone(),
            short_id: row.short_id,
            source: row.source,
            title,
            status,
            detail: one_line(&detail, 120),
            updated,
            you_last,
            place,
            folder,
            app_id,
            open_url,
            flag,
            project: String::new(),
        });
    }
    assign_projects(&mut items, &settings, &user_home);
    Ok(items)
}

fn recent_rows(store: &Store, since: i64) -> Result<Vec<Row>> {
    let c = store.connection();
    let marks = CODING_SOURCES.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT short_id, source, external_id, title, model, updated_at FROM conversations \
         WHERE updated_at >= ? AND source IN ({marks}) ORDER BY updated_at DESC LIMIT 400"
    );
    let mut st = c.prepare(&sql)?;
    let mut params: Vec<&dyn rusqlite::ToSql> = vec![&since];
    for s in CODING_SOURCES {
        params.push(s);
    }
    let rows = st
        .query_map(params.as_slice(), |r| {
            let model: Option<String> = r.get(4)?;
            Ok(Row {
                short_id: r.get(0)?,
                source: r.get(1)?,
                external: r.get(2)?,
                title: r.get(3)?,
                folder: model.filter(|m| m.starts_with('/')),
                updated: r.get(5)?,
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

fn first_user_words(store: &Store, short_id: &str) -> Option<String> {
    let c = store.connection();
    let mut st = c
        .prepare(
            "SELECT m.text FROM messages m JOIN conversations c ON c.id = m.conversation_id \
             WHERE c.short_id = ? AND m.role = 'user' ORDER BY m.seq LIMIT 8",
        )
        .ok()?;
    let texts: Vec<String> = st
        .query_map([short_id], |r| r.get(0))
        .ok()?
        .filter_map(|r| r.ok())
        .collect();
    texts.iter().find_map(|t| your_words(t))
}

fn is_scratch(folder: &str) -> bool {
    folder.starts_with("/private/tmp/")
        || folder.starts_with("/tmp/")
        || folder.starts_with("/private/var/folders/")
        || folder.starts_with("/var/folders/")
        || folder.contains("/scratchpad")
}

// ─── The Claude app's records (macOS) ────────────────────────────────────────

fn app_records() -> HashMap<String, Value> {
    let mut out = HashMap::new();
    let Ok(home) = std::env::var("HOME") else {
        return out;
    };
    let root = Path::new(&home).join("Library/Application Support/Claude/claude-code-sessions");
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if !(name.starts_with("local_") && name.ends_with(".json")) {
                continue;
            }
            let Ok(b) = fs::read(&p) else { continue };
            let Ok(v) = serde_json::from_slice::<Value>(&b) else {
                continue;
            };
            if let Some(cli) = v.get("cliSessionId").and_then(Value::as_str) {
                // Two records for one chat: keep the one active last.
                let newer = out.get(cli).map(|o: &Value| act(&v) >= act(o)).unwrap_or(true);
                if newer {
                    out.insert(cli.to_string(), v);
                }
            }
        }
    }
    out
}

fn act(v: &Value) -> i64 {
    v.get("lastActivityAt").and_then(Value::as_i64).unwrap_or(0)
}

// ─── Claude Code chat files ──────────────────────────────────────────────────

fn chat_files(rows: &[Row]) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let Ok(home) = std::env::var("HOME") else {
        return out;
    };
    let base = std::env::var("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| Path::new(&home).join(".claude"))
        .join("projects");
    let wanted: std::collections::HashSet<&str> = rows
        .iter()
        .filter(|r| r.source == "claude-code")
        .map(|r| r.external.as_str())
        .collect();
    let Ok(dirs) = fs::read_dir(&base) else { return out };
    for d in dirs.flatten() {
        let Ok(files) = fs::read_dir(d.path()) else {
            continue;
        };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                if wanted.contains(stem) {
                    out.insert(stem.to_string(), p);
                }
            }
        }
    }
    out
}

#[derive(Default)]
struct Tail {
    /// The last record is an answer with no step after it.
    ended_turn: bool,
    last_tool: Option<String>,
    last_text: Option<String>,
    you_at: Option<i64>,
}

/// The last ~256 KB of a chat file, read backwards to its last real record.
fn read_tail(path: &Path) -> Tail {
    let mut t = Tail::default();
    let Ok(mut f) = fs::File::open(path) else { return t };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(256 * 1024);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return t;
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return t;
    }
    let text = String::from_utf8_lossy(&buf);
    let mut decided = false;
    for line in text.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        if kind != "assistant" && kind != "user" {
            continue;
        }
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true)
            || v.get("isMeta").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let content = v.pointer("/message/content");
        let blocks: Vec<Value> = match content {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::String(s)) => vec![json!({"type": "text", "text": s})],
            _ => vec![],
        };
        if kind == "assistant" {
            let tool = blocks
                .iter()
                .rev()
                .find(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"));
            let text = blocks.iter().rev().find_map(|b| {
                (b.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| b.get("text").and_then(Value::as_str))
                    .flatten()
            });
            if !decided {
                decided = true;
                t.ended_turn = tool.is_none() && text.is_some();
                if let Some(tool) = tool {
                    t.last_tool = tool.get("name").and_then(Value::as_str).map(step_name);
                }
            }
            if t.last_tool.is_none() {
                if let Some(tool) = tool {
                    t.last_tool = tool.get("name").and_then(Value::as_str).map(step_name);
                }
            }
            if t.last_text.is_none() {
                if let Some(x) = text {
                    let line = x.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
                    if !line.is_empty() {
                        t.last_text = Some(line.trim_start_matches('#').trim().to_string());
                    }
                }
            }
        } else {
            let is_result = blocks
                .iter()
                .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"));
            if !decided {
                decided = true;
                t.ended_turn = false; // your message or a step's result, and no answer yet
            }
            if !is_result && t.you_at.is_none() {
                t.you_at = v.get("timestamp").and_then(Value::as_str).and_then(parse_iso_ms);
            }
        }
        if decided && t.last_text.is_some() && t.you_at.is_some() && t.last_tool.is_some() {
            break;
        }
    }
    t
}

fn step_name(tool: &str) -> String {
    if tool.starts_with("mcp__") {
        tool.rsplit("__").next().unwrap_or(tool).to_string()
    } else {
        tool.to_string()
    }
}

// ─── Flags from other tools (~/.attic/flags/*.json) ──────────────────────────

fn load_flags(home: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(rd) = fs::read_dir(home.join("flags")) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let tool = p.file_stem().and_then(|s| s.to_str()).unwrap_or("flag");
        let tool = capitalize(tool);
        let Ok(b) = fs::read(&p) else { continue };
        let Ok(v) = serde_json::from_slice::<Value>(&b) else {
            continue;
        };
        for f in v.get("flags").and_then(Value::as_array).into_iter().flatten() {
            let sev = f
                .get("severity")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            if sev != "high" && sev != "critical" {
                continue;
            }
            let Some(chat) = f.get("chat").and_then(Value::as_str) else {
                continue;
            };
            let note = f.get("note").and_then(Value::as_str).unwrap_or("flagged");
            out.entry(chat.to_string())
                .or_insert_with(|| format!("{tool}: {note}"));
        }
    }
    out
}

// ─── Projects ────────────────────────────────────────────────────────────────

/// The repository a folder belongs to: a worktree counts as its repository.
fn repo_folder(folder: &str) -> &str {
    for marker in ["/.claude/worktrees/", "/.worktrees/", "/worktrees/"] {
        if let Some(i) = folder.find(marker) {
            return &folder[..i];
        }
    }
    folder.trim_end_matches('/')
}

/// A folder that holds many repositories (or your home folder) says nothing about the project.
fn is_umbrella(folder: &str, user_home: &str) -> bool {
    if folder == user_home || folder == "/" {
        return true;
    }
    let Ok(rd) = fs::read_dir(folder) else {
        return false;
    };
    let repos = rd
        .flatten()
        .filter(|e| e.path().is_dir() && e.path().join(".git").exists())
        .take(3)
        .count();
    repos >= 3
}

fn assign_projects(items: &mut [Item], settings: &Map<String, Value>, user_home: &str) {
    let names = settings
        .get("names")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let words_cfg = settings
        .get("words")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let moves = settings
        .get("moves")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let name_of = |base: &str| -> String {
        names
            .get(base)
            .or_else(|| names.get(&base.to_lowercase()))
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| capitalize(base))
    };

    // First pass: projects named by their folders, and the words that point at each.
    let mut umbrella: HashMap<String, bool> = HashMap::new();
    let mut words: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for it in items.iter_mut() {
        let Some(f) = it.folder.clone() else { continue };
        let repo = repo_folder(&f).to_string();
        let um = *umbrella
            .entry(repo.clone())
            .or_insert_with(|| is_umbrella(&repo, user_home));
        if um {
            continue;
        }
        let base = Path::new(&repo)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if base.is_empty() {
            continue;
        }
        let name = name_of(&base);
        let w = words.entry(name.clone()).or_default();
        for x in [base.to_lowercase(), name.to_lowercase()] {
            if x.len() >= 3 && !w.contains(&x) {
                w.push(x);
            }
        }
        it.project = name;
    }
    for (name, extra) in &words_cfg {
        let w = words.entry(name.clone()).or_default();
        for x in extra.as_array().into_iter().flatten().filter_map(Value::as_str) {
            let x = x.to_lowercase();
            if !w.contains(&x) {
                w.push(x);
            }
        }
    }

    // Second pass: chats in an umbrella folder go where their words point.
    for it in items.iter_mut() {
        if it.project.is_empty() {
            let text = format!(" {} {} ", it.title, it.detail).to_lowercase();
            let mut best: Option<(&String, usize)> = None;
            for (name, ws) in &words {
                let n: usize = ws.iter().map(|w| count_word(&text, w)).sum();
                if n > 0 && best.map(|(_, b)| n > b).unwrap_or(true) {
                    best = Some((name, n));
                }
            }
            it.project = best.map(|(n, _)| n.clone()).unwrap_or_else(|| "Other".into());
        }
        if let Some(m) = moves.get(&it.id).and_then(Value::as_str) {
            it.project = m.to_string();
        }
    }
}

/// How often `word` appears in `text` as a whole word (both already lower case).
fn count_word(text: &str, word: &str) -> usize {
    let mut n = 0;
    let mut from = 0;
    while let Some(i) = text[from..].find(word) {
        let at = from + i;
        let before = text[..at]
            .chars()
            .last()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after = text[at + word.len()..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        if before && after {
            n += 1;
        }
        from = at + word.len();
    }
    n
}

// ─── Output ──────────────────────────────────────────────────────────────────

pub struct Group {
    pub name: String,
    pub items: Vec<Item>,
}

impl Group {
    fn count(&self, s: Status) -> usize {
        self.items.iter().filter(|i| i.status == s).count()
    }
}

/// Projects in the order they need you: stopped first, then for review, then working.
pub fn groups(mut items: Vec<Item>) -> Vec<Group> {
    items.sort_by(|a, b| a.status.cmp(&b.status).then(b.updated.cmp(&a.updated)));
    let mut by: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for it in items {
        by.entry(it.project.clone()).or_default().push(it);
    }
    let mut gs: Vec<Group> = by
        .into_iter()
        .map(|(name, items)| Group { name, items })
        .collect();
    gs.sort_by(|a, b| {
        let key = |g: &Group| {
            (
                std::cmp::Reverse(g.count(Status::Stopped)),
                std::cmp::Reverse(g.count(Status::Review)),
                std::cmp::Reverse(g.count(Status::Working)),
                g.name == "Other",
                std::cmp::Reverse(g.items.iter().map(|i| i.updated).max().unwrap_or(0)),
            )
        };
        key(a).cmp(&key(b))
    });
    gs
}

/// The project you touched last: where your latest message went.
pub fn now_on(items: &[Item]) -> Option<String> {
    items
        .iter()
        .filter(|i| i.you_last > 0)
        .max_by_key(|i| i.you_last)
        .map(|i| i.project.clone())
}

pub fn to_json(gs: &[Group], now_on: Option<String>) -> Value {
    let now = now_ms();
    let count = |s: Status| gs.iter().map(|g| g.count(s)).sum::<usize>();
    json!({
        "now_on": now_on,
        "counts": {"stopped": count(Status::Stopped), "working": count(Status::Working), "review": count(Status::Review), "done": count(Status::Done)},
        "projects": gs.iter().map(|g| json!({
            "name": g.name,
            "counts": {"stopped": g.count(Status::Stopped), "working": g.count(Status::Working), "review": g.count(Status::Review), "done": g.count(Status::Done)},
            "items": g.items.iter().map(|i| json!({
                "id": i.id,
                "short_id": i.short_id,
                "source": i.source,
                "title": i.title,
                "status": i.status.as_str(),
                "detail": i.detail,
                "updated": crate::fmt::iso(i.updated),
                "age_seconds": (now - i.updated).max(0) / 1000,
                "place": i.place,
                "folder": i.folder,
                "app_id": i.app_id,
                "open_url": i.open_url,
                "flag": i.flag,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

pub fn print(gs: &[Group], now_on: Option<String>, color: bool) {
    let dot = |s: Status| -> String {
        let (code, ch) = match s {
            Status::Stopped => ("31", "●"),
            Status::Working => ("33", "●"),
            Status::Review => ("32", "●"),
            Status::Done => ("2", "·"),
        };
        if color {
            format!("\x1b[{code}m{ch}\x1b[0m")
        } else {
            ch.to_string()
        }
    };
    let dim = |t: &str| {
        if color {
            format!("\x1b[2m{t}\x1b[0m")
        } else {
            t.to_string()
        }
    };
    let now = now_ms();
    if let Some(p) = now_on {
        println!("You're on {p}\n");
    }
    if gs.is_empty() {
        println!("Nothing in the last while.");
    }
    for g in gs {
        let done = g.count(Status::Done);
        println!(
            "{}",
            if color {
                format!("\x1b[1m{}\x1b[0m", g.name)
            } else {
                g.name.clone()
            }
        );
        for i in g.items.iter().filter(|i| i.status != Status::Done) {
            println!(
                "  {} {}  {}",
                dot(i.status),
                i.title,
                dim(&format!("{} · {}", ago(now - i.updated), i.place))
            );
            if !i.detail.is_empty() {
                println!("    {}", dim(&i.detail));
            }
        }
        if done > 0 {
            println!("  {}", dim(&format!("{done} done")));
        }
        println!();
    }
}

fn ago(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

// ─── Small helpers ───────────────────────────────────────────────────────────

fn now_ms() -> i64 {
    sys_ms(SystemTime::now())
}

fn sys_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn parse_iso_ms(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis())
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn one_line(s: &str, max: usize) -> String {
    let t: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > max {
        let cut: String = t.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        t
    }
}

/// What you typed, out of what an agent stored: a wrapped message (a project thread's wake, a
/// relay) is unwrapped to the person's words; reminders and command noise are dropped.
pub fn your_words(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty()
        || t.starts_with("<system-reminder>")
        || t.starts_with("<local-command")
        || t.starts_with("<command-")
        || t.starts_with("Caveat:")
        || t.starts_with("[Request interrupted")
        || t.starts_with("This session is being continued")
    {
        return None;
    }
    if t.starts_with("<wake")
        || t.starts_with("<coordinator-relay")
        || t.starts_with("<relay")
        || t.starts_with("The note below")
        || t.starts_with("A message from")
    {
        let cited = between_tags(t, true);
        let msgs = if cited.is_empty() {
            between_tags(t, false)
        } else {
            cited
        };
        return msgs
            .into_iter()
            .next()
            .map(|m| unescape(&m))
            .filter(|m| !m.is_empty());
    }
    let stripped = drop_attachments(&strip_tags(t));
    let s = unescape(stripped.trim());
    (!s.is_empty()).then_some(s)
}

/// Text inside `<message …>` / `<cited …>` elements; with `user_only`, only those whose
/// author is "user".
fn between_tags(t: &str, user_only: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(i) = rest.find('<') {
        let after = &rest[i + 1..];
        let tag = if after.starts_with("message") {
            "message"
        } else if after.starts_with("cited") {
            "cited"
        } else {
            ""
        };
        if tag.is_empty() {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let open = &after[..gt];
        let body_start = &after[gt + 1..];
        let close = format!("</{tag}>");
        let Some(end) = body_start.find(&close) else { break };
        if !user_only || open.contains("author=\"user\"") {
            let body = body_start[..end].trim();
            if !body.is_empty() {
                out.push(body.to_string());
            }
        }
        rest = &body_start[end + close.len()..];
    }
    out
}

/// Pasted files (`@"/path/…"`, `@/path`) and `[Image #1]` markers say nothing about the chat.
fn drop_attachments(t: &str) -> String {
    t.split_whitespace()
        .filter(|w| {
            !(w.starts_with("@\"")
                || w.starts_with("@/")
                || w.starts_with("@~")
                || w.starts_with("[Image")
                || w.starts_with('#') && w.ends_with(']'))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn strip_tags(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut depth = false;
    for c in t.chars() {
        match c {
            '<' => depth = true,
            '>' if depth => depth = false,
            _ if !depth => out.push(c),
            _ => {}
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_a_relay_to_the_persons_words() {
        let raw = r#"<relay from="x"><cited author="user" name="V">fix the export button</cited><note>n</note></relay>"#;
        assert_eq!(your_words(raw).as_deref(), Some("fix the export button"));
    }

    #[test]
    fn worktrees_count_as_their_repository() {
        assert_eq!(repo_folder("/a/point/.claude/worktrees/x-1"), "/a/point");
        assert_eq!(repo_folder("/a/point/"), "/a/point");
    }

    #[test]
    fn drops_pasted_files_from_titles() {
        assert_eq!(
            your_words("@\"/Users/x/a.png\" fix the menu").as_deref(),
            Some("fix the menu")
        );
        assert_eq!(
            your_words("This session is being continued from a previous conversation"),
            None
        );
    }

    #[test]
    fn counts_whole_words_only() {
        assert_eq!(count_word(" point and pointer, point. ", "point"), 2);
        assert_eq!(count_word(" jba signups ", "jba"), 1);
    }

    #[test]
    fn groups_put_stopped_projects_first() {
        let mk = |p: &str, s: Status| Item {
            id: format!("{p}{s:?}"),
            short_id: String::new(),
            source: "claude-code".into(),
            title: "t".into(),
            status: s,
            detail: String::new(),
            updated: 1,
            you_last: 0,
            place: "Terminal",
            folder: None,
            app_id: None,
            open_url: None,
            flag: None,
            project: p.into(),
        };
        let gs = groups(vec![
            mk("A", Status::Working),
            mk("B", Status::Stopped),
            mk("C", Status::Review),
        ]);
        let names: Vec<_> = gs.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["B", "C", "A"]);
    }
}
