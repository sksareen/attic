//! Shared formatting: dates, snippets, transcripts.

use attic_core::{Conversation, Role};
use attic_store::{HIT_END, HIT_START};

/// Unix ms -> (year, month, day, hour, minute, second) in UTC.
fn civil(ms: i64) -> (i64, i64, i64, i64, i64, i64) {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, rem / 3600, rem % 3600 / 60, rem % 60)
}

pub fn date(ms: i64) -> String {
    let (y, m, d, ..) = civil(ms);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn iso(ms: i64) -> String {
    let (y, m, d, h, mi, s) = civil(ms);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

#[derive(Clone, Copy)]
pub enum Marks {
    /// ANSI bold yellow, for a terminal.
    Ansi,
    /// `[word]`, for pipes.
    Brackets,
    /// `**word**`, for Markdown consumers and agents.
    Bold,
}

/// Replace the store's snippet markers and flatten whitespace.
pub fn snippet(s: &str, marks: Marks) -> String {
    let (open, close) = match marks {
        Marks::Ansi => ("\x1b[1;33m", "\x1b[0m"),
        Marks::Brackets => ("[", "]"),
        Marks::Bold => ("**", "**"),
    };
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.replace(HIT_START, open).replace(HIT_END, close)
}

fn role_label(r: Role) -> &'static str {
    match r {
        Role::User => "you",
        other => other.as_str(),
    }
}

pub fn markdown(id: &str, c: &Conversation) -> String {
    let mut out = format!(
        "# {}\n\n",
        if c.title.is_empty() {
            "(untitled)"
        } else {
            &c.title
        }
    );
    let mut meta = vec![c.source.as_str().to_string()];
    if let Some(m) = &c.model {
        meta.push(m.clone());
    }
    meta.push(date(c.created_at));
    meta.push(format!("`{id}`"));
    out.push_str(&format!("*{}*\n", meta.join(" · ")));
    for m in &c.messages {
        out.push_str(&format!(
            "\n**{}**\n\n{}\n",
            role_label(m.role),
            m.text.trim_end()
        ));
    }
    out
}

pub fn conversation_json(id: &str, c: &Conversation) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "source": c.source.as_str(),
        "title": c.title,
        "model": c.model,
        "created_at": iso(c.created_at),
        "updated_at": iso(c.updated_at),
        "messages": c.messages.iter().map(|m| serde_json::json!({
            "role": m.role.as_str(),
            "text": m.text,
            "created_at": m.created_at.map(iso),
        })).collect::<Vec<_>>(),
    })
}

pub fn human_bytes(n: u64) -> String {
    const U: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(date(1_793_491_200_000), "2026-11-01");
    }

    #[test]
    fn snippets() {
        let s = format!("a {HIT_START}b{HIT_END}\n c");
        assert_eq!(snippet(&s, Marks::Brackets), "a [b] c");
        assert_eq!(snippet(&s, Marks::Bold), "a **b** c");
    }
}
