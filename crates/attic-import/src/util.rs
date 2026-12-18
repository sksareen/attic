//! Shared plumbing: reading from a zip / folder / single file, timestamp
//! parsing, title truncation, and format detection.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use attic_core::{SourceError, SourceKind};
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use walkdir::WalkDir;

use crate::Detected;

const MAX_DEPTH: usize = 8;

pub(crate) fn perr(msg: impl Into<String>) -> SourceError {
    SourceError::Parse(msg.into())
}

pub(crate) fn is_zip(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

pub(crate) fn base_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Names (with `/` separators, relative to `path`) of every file inside a zip,
/// a folder, or just the file's own name.
pub(crate) fn list_names(path: &Path) -> Result<Vec<String>, SourceError> {
    if is_zip(path) {
        let mut z = zip::ZipArchive::new(File::open(path)?)
            .map_err(|e| perr(format!("{}: not a readable zip archive ({e})", path.display())))?;
        let mut v = Vec::new();
        for i in 0..z.len() {
            let f = z
                .by_index_raw(i)
                .map_err(|e| perr(format!("{}: {e}", path.display())))?;
            if f.is_file() {
                v.push(
                    f.name()
                        .map_err(|e| perr(format!("{}: {e}", path.display())))?
                        .into_owned(),
                );
            }
        }
        v.sort();
        Ok(v)
    } else if path.is_dir() {
        let mut v = Vec::new();
        for e in WalkDir::new(path).max_depth(MAX_DEPTH).follow_links(false) {
            let e = e.map_err(|e| perr(format!("{}: {e}", path.display())))?;
            if e.file_type().is_file() {
                if let Ok(rel) = e.path().strip_prefix(path) {
                    v.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        v.sort();
        Ok(v)
    } else if path.is_file() {
        Ok(vec![
            base_name(&path.to_string_lossy().replace('\\', "/")).to_string()
        ])
    } else {
        Err(perr(format!("{}: no such file or folder", path.display())))
    }
}

/// Read one named entry (as returned by [`list_names`]).
pub(crate) fn read_entry(path: &Path, name: &str) -> Result<Vec<u8>, SourceError> {
    let mut buf = Vec::new();
    if is_zip(path) {
        let mut z = zip::ZipArchive::new(File::open(path)?)
            .map_err(|e| perr(format!("{}: not a readable zip archive ({e})", path.display())))?;
        let mut f = z
            .by_name(name)
            .map_err(|e| perr(format!("{}: entry {name}: {e}", path.display())))?;
        f.read_to_end(&mut buf)?;
    } else if path.is_dir() {
        File::open(path.join(name))?.read_to_end(&mut buf)?;
    } else {
        File::open(path)?.read_to_end(&mut buf)?;
    }
    Ok(buf)
}

pub(crate) fn parse_json(bytes: &[u8], what: &str) -> Result<Value, SourceError> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    serde_json::from_slice(bytes).map_err(|e| perr(format!("{what}: invalid JSON ({e})")))
}

/// Read and parse every entry whose base name satisfies `pred`, in name order.
pub(crate) fn read_json_entries(
    path: &Path,
    pred: &dyn Fn(&str) -> bool,
) -> Result<Vec<(String, Value)>, SourceError> {
    let mut out = Vec::new();
    for n in list_names(path)? {
        if pred(base_name(&n)) {
            let label = format!("{} ({n})", path.display());
            out.push((n.clone(), parse_json(&read_entry(path, &n)?, &label)?));
        }
    }
    Ok(out)
}

pub(crate) fn is_conversations_json(base: &str) -> bool {
    let b = base.to_ascii_lowercase();
    b.starts_with("conversations") && b.ends_with(".json")
}

pub(crate) fn is_gemini_activity_path(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    let b = base_name(&l);
    (b == "myactivity.json" || b == "myactivity.html") && (l.contains("gemini") || l.contains("bard"))
}

/// ISO-8601 / RFC 3339 to Unix milliseconds.
pub(crate) fn parse_iso(s: &str) -> Option<i64> {
    let s = s.trim();
    let dt = OffsetDateTime::parse(s, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{s}Z"), &Rfc3339))
        .ok()?;
    Some((dt.unix_timestamp_nanos() / 1_000_000) as i64)
}

pub(crate) fn iso_field(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_str).and_then(parse_iso)
}

pub(crate) fn secs_to_ms(secs: f64) -> i64 {
    (secs * 1000.0).round() as i64
}

pub(crate) fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// First line of `s`, collapsed whitespace, at most `max` characters.
pub(crate) fn truncate_title(s: &str, max: usize) -> String {
    // Titles often come from text that was HTML-escaped, sometimes twice (`&amp;amp;#39;`).
    let mut s = s.to_string();
    for _ in 0..3 {
        let d = decode_entities(&s);
        if d == s {
            break;
        }
        s = d;
    }
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        let mut t: String = flat.chars().take(max.saturating_sub(1)).collect();
        t.push('\u{2026}');
        t
    }
}

pub(crate) fn walk_files(root: &Path, ext: &str) -> Vec<PathBuf> {
    if root.is_file() {
        return vec![root.to_path_buf()];
    }
    let mut v: Vec<PathBuf> = WalkDir::new(root)
        .max_depth(MAX_DEPTH)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)))
        .map(|e| e.into_path())
        .collect();
    v.sort();
    v
}

fn kind_of_conversation_array(v: &Value) -> Option<SourceKind> {
    let first = v.as_array()?.first()?;
    if first.get("mapping").is_some() {
        Some(SourceKind::Chatgpt)
    } else if first.get("chat_messages").is_some() {
        Some(SourceKind::Claude)
    } else {
        None
    }
}

fn looks_like_gemini_array(v: &Value) -> bool {
    v.as_array().and_then(|a| a.first()).is_some_and(|f| {
        f.get("time").is_some()
            && (f.get("safeHtmlItem").is_some()
                || f.get("header")
                    .and_then(Value::as_str)
                    .is_some_and(|h| h.contains("Gemini") || h.contains("Bard")))
    })
}

/// Sniff JSONL lines: Codex envelopes vs Claude Code records.
fn sniff_jsonl(path: &Path) -> Option<SourceKind> {
    use std::io::{BufRead, BufReader};
    let f = File::open(path).ok()?;
    for line in BufReader::new(f).lines().take(30).map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        if v.get("payload").is_some()
            && matches!(
                ty,
                "session_meta" | "response_item" | "event_msg" | "turn_context"
            )
        {
            return Some(SourceKind::Codex);
        }
        if v.get("sessionId").is_some()
            || (v.get("message").is_some_and(Value::is_object) && matches!(ty, "user" | "assistant"))
            || ty == "summary"
        {
            return Some(SourceKind::ClaudeCode);
        }
        // Older Codex rollouts: bare {"type":"message","role":...} records.
        if ty == "message" && v.get("role").is_some() {
            return Some(SourceKind::Codex);
        }
    }
    None
}

fn expected() -> String {
    "expected a ChatGPT export (conversations.json with \"mapping\"), a Claude export \
     (conversations.json with \"chat_messages\" plus users.json), a Gemini Takeout \
     (My Activity/Gemini Apps/MyActivity.json), or a Claude Code / Codex JSONL history folder"
        .to_string()
}

pub(crate) fn detect(path: &Path) -> Result<Detected, SourceError> {
    let found = |kind| {
        Ok(Detected {
            kind,
            path: path.to_path_buf(),
        })
    };
    if !path.exists() {
        return Err(perr(format!("{}: no such file or folder", path.display())));
    }
    if crate::antigravity::looks_like(path) {
        return found(SourceKind::Antigravity);
    }
    if let Some(db) = crate::t3code::db_path(path) {
        if crate::t3code::looks_like_t3(&db) {
            return found(SourceKind::T3Code);
        }
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();

    // A lone file.
    if path.is_file() && !is_zip(path) {
        if lower.ends_with(".jsonl") {
            return match sniff_jsonl(path) {
                Some(k) => found(k),
                None => Err(perr(format!(
                    "{}: JSONL lines are neither Claude Code nor Codex records; {}",
                    path.display(),
                    expected()
                ))),
            };
        }
        if lower.ends_with(".html") && is_gemini_activity_path(&lower) {
            return found(SourceKind::Gemini);
        }
        if lower.ends_with(".json") {
            let v = parse_json(&std::fs::read(path)?, &path.display().to_string())?;
            if let Some(k) = kind_of_conversation_array(&v) {
                return found(k);
            }
            if looks_like_gemini_array(&v) {
                return found(SourceKind::Gemini);
            }
            return Err(perr(format!(
                "{}: JSON file not recognised; {}",
                path.display(),
                expected()
            )));
        }
        return Err(perr(format!(
            "{}: unsupported file type; {}",
            path.display(),
            expected()
        )));
    }

    // Zip or folder: look at the file names.
    let names = list_names(path)?;
    if let Some(n) = names.iter().find(|n| is_conversations_json(base_name(n))) {
        let has_users = names
            .iter()
            .any(|n| base_name(n).eq_ignore_ascii_case("users.json"));
        let v = parse_json(&read_entry(path, n)?, &format!("{} ({n})", path.display()))?;
        if let Some(k) = kind_of_conversation_array(&v) {
            return found(k);
        }
        // Empty conversation list: fall back on the sibling files.
        return found(if has_users {
            SourceKind::Claude
        } else {
            SourceKind::Chatgpt
        });
    }
    if names.iter().any(|n| is_gemini_activity_path(n)) {
        return found(SourceKind::Gemini);
    }
    if !is_zip(path) {
        for p in walk_files(path, "jsonl").iter().take(20) {
            if let Some(k) = sniff_jsonl(p) {
                return found(k);
            }
        }
    }
    Err(perr(format!(
        "{}: nothing importable found ({} files); {}",
        path.display(),
        names.len(),
        expected()
    )))
}

/// `8-4-4-4-12` hex stem, as used for Antigravity conversation files.
pub(crate) fn looks_like_uuid_stem(file_name: &str) -> bool {
    let stem = file_name.split('.').next().unwrap_or("");
    let parts: Vec<&str> = stem.split('-').collect();
    parts.len() == 5
        && parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Text with leading XML-ish wrapper blocks removed (`<command-message>…</command-message>`,
/// `<system-reminder>…`, a lone `<tag>`), for deriving titles from agent prompts.
pub(crate) fn strip_wrappers(s: &str) -> &str {
    let mut t = s.trim_start();
    for _ in 0..32 {
        let Some(rest) = t.strip_prefix('<') else { break };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == ':')
            .collect();
        if name.is_empty() || !rest[name.len()..].starts_with(['>', ' ', '/', '\n']) {
            break;
        }
        let close = format!("</{name}>");
        t = match t.find(&close) {
            Some(i) => &t[i + close.len()..],
            None => match t.find('>') {
                Some(i) => &t[i + 1..],
                None => break,
            },
        }
        .trim_start();
    }
    t
}

/// A title from the first user message that still has text once wrappers are stripped.
/// If every message is only wrappers, falls back to the first message's text with the
/// tags removed (so `<command-name>/init</command-name>` gives "/init").
pub(crate) fn title_from_user_text<'a>(
    texts: impl IntoIterator<Item = &'a str>,
    max: usize,
) -> Option<String> {
    let texts: Vec<&str> = texts.into_iter().collect();
    let candidates: Vec<&str> = texts
        .iter()
        .map(|t| strip_wrappers(t))
        .filter(|t| !t.trim().is_empty())
        .collect();
    // Apps that drive an agent (`claude -p`) often send their system prompt as the first
    // user message. Prefer what the person actually asked.
    candidates
        .iter()
        .find(|t| !looks_like_system_prompt(t))
        .map(|t| truncate_title(t, max))
        .or_else(|| {
            // One message with the instructions first and the question last: use the
            // last paragraph when it is short enough to be the question.
            candidates.first().map(|t| {
                let last = t.trim_end().rsplit("\n\n").next().unwrap_or(t).trim();
                if last.len() < t.trim().len() && last.len() <= 300 && !last.is_empty() {
                    truncate_title(last, max)
                } else {
                    truncate_title(t, max)
                }
            })
        })
        .or_else(|| {
            texts
                .iter()
                .map(|t| strip_tags(t))
                .find(|t| !t.trim().is_empty())
                .map(|t| truncate_title(&t, max))
        })
}

/// A long instruction block like "You are answering inside …", not a question.
fn looks_like_system_prompt(t: &str) -> bool {
    let t = t.trim_start();
    let lower: String = t.chars().take(40).collect::<String>().to_lowercase();
    t.len() > 200
        && [
            "you are ",
            "you're ",
            "# system",
            "system:",
            "your role",
            "act as ",
        ]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// Text with every `<tag …>` and `</tag>` marker removed, keeping what is between them.
pub(crate) fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let is_tag = after
            .trim_start_matches('/')
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic());
        match (is_tag, after.find('>')) {
            (true, Some(j)) => {
                out.push(' ');
                rest = &after[j + 1..];
            }
            _ => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Decode HTML entities (`&amp;`, `&#39;`, `&#x27;`, …).
pub(crate) fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest.find(';').filter(|&e| e <= 10).and_then(|e| {
            let ent = &rest[1..e];
            let ch = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => ent.strip_prefix('#').and_then(|n| {
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(code)
                }),
            };
            ch.map(|c| (c, e + 1))
        });
        match decoded {
            Some((c, used)) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod wrapper_tests {
    use super::*;

    #[test]
    fn titles_decode_entities() {
        assert_eq!(truncate_title("it&amp;amp;#39;s &lt;ok&gt;", 80), "it's <ok>");
    }

    #[test]
    fn system_prompt_first_messages_are_skipped_for_titles() {
        let sys = format!(
            "You are answering inside Point, a desktop helper. {}",
            "Be brief. ".repeat(30)
        );
        assert_eq!(
            title_from_user_text([sys.as_str(), "how do I set up my Brother printer"], 80).as_deref(),
            Some("how do I set up my Brother printer")
        );
        // Only a system prompt: still use it rather than nothing.
        assert!(title_from_user_text([sys.as_str()], 80)
            .unwrap()
            .starts_with("You are answering"));
        // Instructions and question in one message: the question.
        let both = format!("{sys}\n\nWhy won't my printer connect to wifi?");
        assert_eq!(
            title_from_user_text([both.as_str()], 80).as_deref(),
            Some("Why won't my printer connect to wifi?")
        );
        // A short "you are" question is a question.
        assert_eq!(
            title_from_user_text(["you are right, now fix the test", "x"], 80).as_deref(),
            Some("you are right, now fix the test")
        );
    }

    #[test]
    fn wrapper_only_titles_fall_back_to_inner_text() {
        assert_eq!(
            title_from_user_text(
                ["<command-message>init is running</command-message> <command-name>/init</command-name>"],
                80
            )
            .as_deref(),
            Some("init is running /init")
        );
        assert_eq!(strip_tags("a < b <i>c</i>"), "a < b  c ");
    }

    #[test]
    fn strips_leading_wrappers() {
        assert_eq!(
            strip_wrappers(
                "<command-message>init</command-message>\n<command-name>/init</command-name> do it"
            ),
            "do it"
        );
        assert_eq!(
            strip_wrappers("<system-reminder>x</system-reminder>Fix the bug"),
            "Fix the bug"
        );
        assert_eq!(strip_wrappers("<br> hi"), "hi");
        assert_eq!(strip_wrappers("a < b and <c>"), "a < b and <c>");
        assert_eq!(strip_wrappers("<3 you"), "<3 you");
        assert_eq!(
            title_from_user_text(["<x>only</x>", "real title"], 80).as_deref(),
            Some("real title")
        );
    }
}
