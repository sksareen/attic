//! Terminal presentation helpers: width, truncation, alignment, names, dates, color.

use std::io::IsTerminal;

use attic_store::{HIT_END, HIT_START};

const MS_DAY: i64 = 86_400_000;

/// How to render: whether to color and how wide the terminal is.
#[derive(Clone, Copy, Debug)]
pub struct Ui {
    pub color: bool,
    pub width: usize,
}

impl Ui {
    /// Color only on a TTY with `NO_COLOR` unset; width from COLUMNS, the terminal, or 100.
    pub fn detect() -> Ui {
        let tty = std::io::stdout().is_terminal();
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        Ui {
            color: tty && !no_color,
            width: term_width(),
        }
    }

    #[cfg(test)]
    pub fn plain(width: usize) -> Ui {
        Ui { color: false, width }
    }

    fn paint(&self, code: &str, s: &str) -> String {
        if self.color && !s.is_empty() {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }

    pub fn dim(&self, s: &str) -> String {
        self.paint("2", s)
    }
    pub fn bold(&self, s: &str) -> String {
        self.paint("1", s)
    }
    pub fn accent(&self, s: &str) -> String {
        self.paint("1;36", s)
    }
    pub fn good(&self, s: &str) -> String {
        self.paint("32", s)
    }
    pub fn warn(&self, s: &str) -> String {
        self.paint("33", s)
    }

    /// A subtle colored dot for a source; empty (not even a space) when plain.
    pub fn dot(&self, source: &str) -> String {
        if !self.color {
            return String::new();
        }
        let n = match source {
            "chatgpt" => 72,
            "claude" => 173,
            "gemini" => 105,
            "claude-code" => 180,
            "codex" => 109,
            "cursor" => 67,
            "t3-code" => 139,
            "antigravity" => 175,
            _ => 244,
        };
        format!("\x1b[38;5;{n}m●\x1b[0m ")
    }

    /// Aligned `Label  value` block, labels dim.
    pub fn kv(&self, rows: &[(&str, String)], indent: usize) -> String {
        let kw = rows.iter().map(|(k, _)| width(k)).max().unwrap_or(0);
        let mut out = String::new();
        for (k, v) in rows {
            out.push_str(&format!("{}{}  {v}\n", " ".repeat(indent), self.dim(&pad(k, kw))));
        }
        out
    }

    /// `✓` or `!` status mark.
    pub fn mark(&self, ok: bool) -> String {
        if ok {
            self.good("✓")
        } else {
            self.warn("!")
        }
    }

    /// Render a store snippet (hit markers) flattened and cut to `max` columns.
    /// Matches are accent-colored on a TTY and `**word**` otherwise.
    pub fn snippet(&self, s: &str, max: usize) -> String {
        let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut out = String::new();
        let (mut used, mut in_hit, mut cut) = (0, false, false);
        let open = |out: &mut String| out.push_str(if self.color { "\x1b[1;36m" } else { "**" });
        let close = |out: &mut String| out.push_str(if self.color { "\x1b[0m" } else { "**" });
        for c in flat.chars() {
            match c {
                HIT_START if !in_hit => {
                    in_hit = true;
                    open(&mut out);
                }
                HIT_END if in_hit => {
                    in_hit = false;
                    close(&mut out);
                }
                HIT_START | HIT_END => {}
                _ => {
                    let w = char_width(c);
                    if used + w > max.saturating_sub(1) && width(&flat_plain(&flat)) > max {
                        cut = true;
                        break;
                    }
                    used += w;
                    out.push(c);
                }
            }
        }
        if in_hit {
            close(&mut out);
        }
        if cut {
            out.push('…');
        }
        out
    }
}

fn flat_plain(s: &str) -> String {
    s.chars().filter(|c| *c != HIT_START && *c != HIT_END).collect()
}

fn term_width() -> usize {
    let w = std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.trim().parse::<usize>().ok())
        .filter(|w| *w > 0)
        .or_else(|| {
            terminal_size::terminal_size()
                .map(|(w, _)| w.0 as usize)
                .filter(|w| *w > 0)
        })
        .unwrap_or(100);
    w.max(40)
}

/// Columns a char occupies: 0 for combining marks and joiners, 2 for wide CJK and emoji.
pub fn char_width(c: char) -> usize {
    let u = c as u32;
    match u {
        0x200B..=0x200F | 0xFE00..=0xFE0F | 0x0300..=0x036F | 0x20D0..=0x20FF => 0,
        0..=0x1F | 0x7F => 0,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

pub fn width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// Cut `s` to at most `max` columns, ending in `…` when anything was removed.
pub fn truncate(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = char_width(c);
        if used + w > max.saturating_sub(1) {
            break;
        }
        used += w;
        out.push(c);
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// Left-align `s` in `w` columns (never shortens).
pub fn pad(s: &str, w: usize) -> String {
    let n = width(s);
    format!("{s}{}", " ".repeat(w.saturating_sub(n)))
}

/// Right-align `s` in `w` columns.
pub fn rpad(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(width(s))))
}

/// `1 thing` / `2 things`.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Friendly name for a source slug as stored (`claude-code` -> `Claude Code`).
pub fn source_name(slug: &str) -> String {
    match slug {
        "chatgpt" => "ChatGPT",
        "claude" => "Claude",
        "gemini" => "Gemini",
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "cursor" => "Cursor",
        "t3-code" => "T3 Code",
        "antigravity" => "Antigravity",
        other => return other.to_string(),
    }
    .to_string()
}

/// What an importer read: exports are files, agents leave history folders.
pub fn kind_name(slug: &str) -> String {
    match slug {
        "chatgpt" | "claude" | "gemini" => format!("{} export", source_name(slug)),
        other => format!("{} history", source_name(other)),
    }
}

/// Replace a leading home directory with `~`.
pub fn tilde(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&format!("{h}/")) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

/// Last path component, or the whole path when there is none.
pub fn file_name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

fn civil_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// "today 14:02", "yesterday", "3 days ago", "Mar 5", or "Mar 5, 2024". Pure: callers pass
/// times already shifted to local time (see [`local_date`]).
pub fn friendly_date(ms: i64, now_ms: i64) -> String {
    let day = ms.div_euclid(MS_DAY);
    let ago = now_ms.div_euclid(MS_DAY) - day;
    let secs = ms.div_euclid(1000).rem_euclid(86_400);
    match ago {
        0 => format!("today {:02}:{:02}", secs / 3600, secs % 3600 / 60),
        1 => "yesterday".to_string(),
        2..=6 => format!("{ago} days ago"),
        _ => {
            let (y, m, d) = civil_days(day);
            let (ny, ..) = civil_days(now_ms.div_euclid(MS_DAY));
            let md = format!("{} {d}", MONTHS[(m - 1) as usize]);
            if y == ny {
                md
            } else {
                format!("{md}, {y}")
            }
        }
    }
}

/// The local time zone's offset from UTC at `ms`, in ms (0 if it can't be read).
pub fn local_offset_ms(ms: i64) -> i64 {
    use chrono::{Local, Offset, TimeZone};
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| i64::from(t.offset().fix().local_minus_utc()) * 1000)
        .unwrap_or(0)
}

/// [`friendly_date`] in the user's local time zone.
pub fn local_date(ms: i64) -> String {
    let now = now_ms();
    friendly_date(ms + local_offset_ms(ms), now + local_offset_ms(now))
}

/// "14:02" in the user's local time zone.
pub fn local_hhmm(ms: i64) -> String {
    let secs = (ms + local_offset_ms(ms)).div_euclid(1000).rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Greedy word wrap to `w` columns; leading indentation is kept as a hanging indent.
pub fn wrap_line(line: &str, w: usize) -> Vec<String> {
    let indent: String = line.chars().take_while(|c| *c == ' ').collect();
    let body = line.trim_start();
    if width(line) <= w || body.is_empty() {
        return vec![line.to_string()];
    }
    let mut out = Vec::new();
    let mut cur = indent.clone();
    let mut has_word = false;
    for word in body.split(' ').filter(|x| !x.is_empty()) {
        if has_word && width(&cur) + 1 + width(word) > w {
            out.push(std::mem::replace(&mut cur, indent.clone()));
            has_word = false;
        }
        if has_word {
            cur.push(' ');
        }
        cur.push_str(word);
        has_word = true;
    }
    out.push(cur);
    out
}

/// Wrap text for a terminal: blank lines and fenced code stay as written.
pub fn wrap_text(text: &str, w: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.trim_end().lines() {
        let t = line.trim_start();
        if t.starts_with("```") {
            fenced = !fenced;
            out.push(line.to_string());
        } else if fenced {
            out.push(line.to_string());
        } else {
            out.extend(wrap_line(line.trim_end(), w));
        }
    }
    out
}

/// Proportional bar of up to `max` cells (at least one for a non-zero count).
pub fn bar(n: i64, top: i64, max: usize) -> String {
    if n <= 0 || top <= 0 {
        return String::new();
    }
    let cells = ((n as f64 / top as f64) * max as f64).ceil() as usize;
    "▇".repeat(cells.clamp(1, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_793_577_600_000 + 14 * 3_600_000 + 2 * 60_000; // 2026-11-02 14:02 UTC

    #[test]
    fn widths_and_truncation() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("日本語"), 6);
        assert_eq!(width("hi 🎉"), 5);
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello world", 6), "hello…");
        assert_eq!(truncate("日本語テキスト", 7), "日本語…");
        assert_eq!(truncate("🎉🎉🎉🎉", 5), "🎉🎉…");
        assert!(width(&truncate("日本語テキスト", 8)) <= 8);
        assert_eq!(pad("日本", 6), "日本  ");
        assert_eq!(rpad("7", 3), "  7");
    }

    #[test]
    fn dates() {
        assert_eq!(friendly_date(NOW - 3_600_000, NOW), "today 13:02");
        assert_eq!(friendly_date(NOW - MS_DAY, NOW), "yesterday");
        assert_eq!(friendly_date(NOW - 3 * MS_DAY, NOW), "3 days ago");
        assert_eq!(friendly_date(NOW - 30 * MS_DAY, NOW), "Oct 3");
        assert_eq!(friendly_date(1_709_600_000_000, NOW), "Mar 5, 2024");
    }

    #[test]
    fn names_and_plurals() {
        assert_eq!(source_name("claude-code"), "Claude Code");
        assert_eq!(source_name("t3-code"), "T3 Code");
        assert_eq!(kind_name("claude"), "Claude export");
        assert_eq!(kind_name("codex"), "Codex history");
        assert_eq!(count(1, "message", "messages"), "1 message");
        assert_eq!(count(2, "message", "messages"), "2 messages");
        assert_eq!(count(0, "secret", "secrets"), "0 secrets");
    }

    #[test]
    fn plain_has_no_escapes() {
        let ui = Ui::plain(80);
        assert_eq!(ui.dim("x"), "x");
        assert_eq!(ui.bold("x"), "x");
        assert_eq!(ui.dot("claude"), "");
        let s = format!("a {HIT_START}b{HIT_END} c");
        assert_eq!(ui.snippet(&s, 80), "a **b** c");
        let color = Ui {
            color: true,
            width: 80,
        };
        assert!(color.dim("x").contains("\x1b["));
        assert!(color.snippet(&s, 80).contains("\x1b[1;36mb"));
    }

    #[test]
    fn snippet_truncates() {
        let ui = Ui::plain(80);
        let s = format!("{HIT_START}alpha{HIT_END} beta gamma delta");
        let out = ui.snippet(&s, 12);
        assert_eq!(out, "**alpha** beta …");
    }

    #[test]
    fn wrapping_keeps_fences() {
        let t = "one two three four five\n```\nlet very_long_code_line = 1;\n```";
        let w = wrap_text(t, 10);
        assert_eq!(w[0], "one two");
        assert!(w.contains(&"let very_long_code_line = 1;".to_string()));
        assert!(w.iter().take(4).all(|l| width(l) <= 10));
    }

    #[test]
    fn bars() {
        assert_eq!(bar(10, 10, 20).chars().count(), 20);
        assert_eq!(bar(1, 100, 20).chars().count(), 1);
        assert_eq!(bar(0, 10, 20), "");
    }
}
