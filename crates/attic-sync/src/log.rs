//! `$ATTIC_HOME/sync.log`: one JSON object per line.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

pub fn log_path(home: &Path) -> PathBuf {
    home.join("sync.log")
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn append(home: &Path, v: &Value) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path(home))
    {
        let _ = writeln!(f, "{v}");
    }
}

pub(crate) fn ingest_line(
    home: &Path,
    input: &str,
    source: &str,
    path_or_id: &str,
    title: &str,
    conversations: usize,
    messages: usize,
) {
    append(
        home,
        &json!({"ts": now_ms(), "input": input, "source": source, "path_or_id": path_or_id,
                "title": title, "conversations": conversations, "messages": messages}),
    );
}

pub(crate) fn error_line(home: &Path, input: &str, path_or_id: &str, err: &str) {
    eprintln!("attic sync: {input} {path_or_id}: {err}");
    append(
        home,
        &json!({"ts": now_ms(), "input": input, "path_or_id": path_or_id, "error": err}),
    );
}

/// The last `n` lines of the log, parsed (unparseable lines are skipped).
pub fn read_tail(home: &Path, n: usize) -> Vec<Value> {
    let text = std::fs::read_to_string(log_path(home)).unwrap_or_default();
    let all: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let skip = all.len().saturating_sub(n);
    all.into_iter().skip(skip).collect()
}
