//! Gemini Apps activity from Google Takeout
//! (`Takeout/My Activity/Gemini Apps/MyActivity.json`, older exports use a
//! `Bard` folder). Also accepts the zip, the extracted folder, or the JSON.
//!
//! Handled: every activity entry titled "Prompted <text>" becomes a
//! one-turn conversation (user prompt + assistant reply from `safeHtmlItem`
//! with tags stripped and entities decoded). `external_id` is a hash of
//! `time` + `title`.
//! Skipped: entries that are not prompts and have no reply (feedback, "Used
//! an Assistant feature"...), attachments/images, `subtitles`.
//! `MyActivity.html` is not parsed: re-export from Takeout as JSON.

use std::collections::HashSet;
use std::path::Path;

use attic_core::model::sha256_hex;
use attic_core::{Conversation, Message, Role, Source, SourceError, SourceKind};
use serde_json::Value;

use crate::util::{
    base_name, is_gemini_activity_path, iso_field, list_names, parse_json, perr, read_entry, str_field,
    truncate_title,
};

pub struct GeminiTakeout {
    items: Vec<Result<Conversation, SourceError>>,
}

impl GeminiTakeout {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let names = list_names(path)?;
        let is_json = |n: &str| n.to_ascii_lowercase().ends_with(".json");
        // Prefer a Gemini/Bard MyActivity.json; a bare .json file given directly is taken as is.
        let mut jsons: Vec<&String> = names
            .iter()
            .filter(|n| is_gemini_activity_path(n) && is_json(n))
            .collect();
        if jsons.is_empty() && path.is_file() && is_json(&names[0]) {
            jsons = names.iter().collect();
        }
        if jsons.is_empty() {
            let has_html = names
                .iter()
                .any(|n| is_gemini_activity_path(n) || base_name(n).eq_ignore_ascii_case("MyActivity.html"));
            return Err(perr(if has_html {
                format!(
                    "{}: found MyActivity.html only; Attic reads the JSON format. Re-export from \
                     Google Takeout (My Activity > Gemini Apps) and choose JSON as the activity format",
                    path.display()
                )
            } else {
                format!(
                    "{}: expected Takeout/My Activity/Gemini Apps/MyActivity.json",
                    path.display()
                )
            }));
        }
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        for n in jsons {
            let label = format!("{} ({n})", path.display());
            let v = parse_json(&read_entry(path, n)?, &label)?;
            let arr = v
                .as_array()
                .ok_or_else(|| perr(format!("{label}: expected a JSON array of activity entries")))?;
            for (i, e) in arr.iter().enumerate() {
                match parse_entry(e) {
                    Ok(Some(c)) => {
                        if seen.insert(c.external_id.clone()) {
                            items.push(Ok(c));
                        }
                    }
                    Ok(None) => {}
                    Err(m) => items.push(Err(perr(format!("{label}[{i}]: {m}")))),
                }
            }
        }
        Ok(GeminiTakeout { items })
    }
}

impl Source for GeminiTakeout {
    fn kind(&self) -> SourceKind {
        SourceKind::Gemini
    }
    fn conversations(&mut self) -> Box<dyn Iterator<Item = Result<Conversation, SourceError>> + '_> {
        Box::new(std::mem::take(&mut self.items).into_iter())
    }
}

fn parse_entry(e: &Value) -> Result<Option<Conversation>, String> {
    let title_raw = str_field(e, "title").ok_or("missing field \"title\"")?;
    let time_raw = str_field(e, "time").ok_or("missing field \"time\"")?;
    let ts = iso_field(e, "time").ok_or_else(|| format!("unparseable time {time_raw:?}"))?;

    let reply_html: Vec<&str> = e
        .get("safeHtmlItem")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|i| str_field(i, "html")).collect())
        .unwrap_or_default();
    let reply = reply_html
        .iter()
        .map(|h| html_to_text(h))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");

    let prompt = match title_raw.strip_prefix("Prompted") {
        Some(rest) => rest.trim().to_string(),
        None if !reply.is_empty() => title_raw.trim().to_string(),
        None => return Ok(None),
    };
    if prompt.is_empty() && reply.is_empty() {
        return Ok(None);
    }
    let mut messages = Vec::new();
    if !prompt.is_empty() {
        messages.push(Message {
            role: Role::User,
            text: prompt.clone(),
            created_at: Some(ts),
        });
    }
    if !reply.is_empty() {
        messages.push(Message {
            role: Role::Assistant,
            text: reply,
            created_at: Some(ts),
        });
    }
    let external_id = sha256_hex(&format!("{time_raw}\u{0}{title_raw}"))[..32].to_string();
    let title = if prompt.is_empty() {
        "Untitled".to_string()
    } else {
        truncate_title(&prompt, 80)
    };
    Ok(Some(Conversation {
        source: SourceKind::Gemini,
        external_id,
        title,
        model: None,
        created_at: ts,
        updated_at: ts,
        messages,
    }))
}

/// Minimal HTML to text: block-level tags become line breaks, list items get
/// a dash, everything else is dropped, then entities are decoded.
pub(crate) fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c != '<' {
            out.push(c);
            continue;
        }
        let Some(end) = html[i..].find('>') else {
            out.push(c);
            continue;
        };
        let tag = html[i + 1..i + end].trim().to_ascii_lowercase();
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let closing = tag.starts_with('/');
        match (name.as_str(), closing) {
            ("br", _) => out.push('\n'),
            ("li", false) => out.push_str("\n- "),
            (
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "ul" | "ol" | "table" | "tr"
                | "blockquote",
                _,
            ) => out.push('\n'),
            _ => {}
        }
        // Skip to the end of the tag.
        while let Some(&(j, _)) = chars.peek() {
            chars.next();
            if j == i + end {
                break;
            }
        }
    }
    let decoded = decode_entities(&out);
    // Collapse runs of blank lines and trim each line's trailing space.
    let mut lines: Vec<&str> = Vec::new();
    let mut blank = false;
    for l in decoded.lines() {
        let l = l.trim_end();
        if l.trim().is_empty() {
            blank = true;
            continue;
        }
        if blank && !lines.is_empty() {
            lines.push("");
        }
        blank = false;
        lines.push(l);
    }
    lines.join("\n").trim().to_string()
}

fn decode_entities(s: &str) -> String {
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
