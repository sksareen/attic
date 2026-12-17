use attic_core::SourceKind;

/// Which sources a query is limited to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceFilter {
    Any,
    One(SourceKind),
    /// `from:code`: every coding agent.
    CodingAgents,
}

/// A parsed search query. Syntax: free words, plus `from:<source>`,
/// `since:YYYY-MM-DD` and a leading `~` on any word (or `~semantic`) to
/// search by meaning.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub text: String,
    pub from: SourceFilter,
    /// Unix milliseconds.
    pub since: Option<i64>,
    pub semantic: bool,
    pub limit: usize,
}

impl Query {
    pub fn new(text: impl Into<String>) -> Self {
        Query {
            text: text.into(),
            from: SourceFilter::Any,
            since: None,
            semantic: false,
            limit: 20,
        }
    }

    pub fn parse(input: &str) -> Query {
        let mut q = Query::new("");
        let mut words = Vec::new();
        for tok in input.split_whitespace() {
            if let Some(v) = tok.strip_prefix("from:") {
                q.from = match v {
                    "code" | "agents" => SourceFilter::CodingAgents,
                    "gpt" => SourceFilter::One(SourceKind::Chatgpt),
                    _ => SourceKind::parse(v)
                        .map(SourceFilter::One)
                        .unwrap_or(SourceFilter::Any),
                };
            } else if let Some(v) = tok.strip_prefix("since:") {
                q.since = parse_date(v);
            } else if tok == "~semantic" || tok == "~" {
                q.semantic = true;
            } else if let Some(w) = tok.strip_prefix('~') {
                q.semantic = true;
                words.push(w.to_string());
            } else {
                words.push(tok.to_string());
            }
        }
        q.text = words.join(" ");
        q
    }

    pub(crate) fn allows(&self, source: SourceKind) -> bool {
        match self.from {
            SourceFilter::Any => true,
            SourceFilter::One(k) => k == source,
            SourceFilter::CodingAgents => source.is_coding_agent(),
        }
    }

    /// The text as an FTS5 MATCH expression: each word quoted (so user
    /// punctuation can't break the syntax), with a prefix star on the last.
    pub(crate) fn fts_expr(&self) -> Option<String> {
        let words: Vec<String> = self
            .text
            .split_whitespace()
            .map(|w| {
                w.chars()
                    .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                    .collect::<String>()
            })
            .filter(|w| !w.is_empty())
            .map(|w| format!("\"{}\"", w.replace('"', "")))
            .collect();
        if words.is_empty() {
            return None;
        }
        let n = words.len();
        Some(
            words
                .into_iter()
                .enumerate()
                .map(|(i, w)| if i + 1 == n { format!("{w}*") } else { w })
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

/// `YYYY-MM-DD` → Unix ms at UTC midnight. Civil-from-days, no chrono needed.
fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let d: i64 = it.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86_400_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tokens() {
        let q = Query::parse("sqlite wal from:claude since:2026-11-01");
        assert_eq!(q.text, "sqlite wal");
        assert_eq!(q.from, SourceFilter::One(SourceKind::Claude));
        assert_eq!(q.since, Some(1_793_491_200_000));
        assert!(!q.semantic);
    }

    #[test]
    fn semantic_and_code() {
        let q = Query::parse("~database decision from:code");
        assert!(q.semantic);
        assert_eq!(q.text, "database decision");
        assert_eq!(q.from, SourceFilter::CodingAgents);
    }

    #[test]
    fn fts_expr_is_safe() {
        let q = Query::parse("\"drop\" table; OR NEAR(x)");
        let e = q.fts_expr().unwrap();
        assert_eq!(e, "\"drop\" \"table\" \"OR\" \"NEARx\"*");
        assert_eq!(Query::parse("  ").fts_expr(), None);
    }

    #[test]
    fn epoch_date() {
        assert_eq!(parse_date("1970-01-01"), Some(0));
        assert_eq!(parse_date("2026-13-01"), None);
    }
}
