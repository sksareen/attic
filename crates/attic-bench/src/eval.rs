//! Ingest a corpus into an on-disk vault, then measure it.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::{Context, Result};
use attic_store::{HashEmbedder, Query, Store};
use serde::{Deserialize, Serialize};

use crate::corpus::{generate, Corpus, QueryKind};
use crate::rng::Rng;

pub const QUICK_CONVERSATIONS: usize = 5_000;
pub const FULL_CONVERSATIONS: usize = 100_000;
pub const DEFAULT_SEED: u64 = 42;
const KW_QUERIES: usize = 200;
const HYB_QUERIES: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub mode: String,
    pub conversations: usize,
    pub messages: usize,
    pub seed: u64,
    /// Percent of generated messages present in the vault after ingest.
    pub fidelity: f64,
    /// Messages added when the whole corpus is ingested a second time.
    pub dupes: usize,
    pub kw_p50_ms: f64,
    pub kw_p95_ms: f64,
    pub hyb_p50_ms: f64,
    pub hyb_p95_ms: f64,
    pub ndcg10_kw: f64,
    pub ndcg10_hyb: f64,
    pub recall10_kw: f64,
    pub recall10_hyb: f64,
    /// Planted secrets still present in messages, titles or the FTS index.
    pub secrets_leaked: usize,
    /// DB file bytes (after WAL checkpoint) / raw generated text bytes.
    pub db_ratio: f64,
    pub ingest_s: f64,
}

impl Metrics {
    /// The single summary line printed by every run.
    pub fn line(&self) -> String {
        format!(
            "{}-eval fidelity={:.2}% dupes={} kw_p50_ms={:.2} kw_p95_ms={:.2} hyb_p95_ms={:.2} \
             ndcg10_kw={:.4} ndcg10_hyb={:.4} recall10_kw={:.4} recall10_hyb={:.4} \
             secrets_leaked={} db_ratio={:.3} ingest_s={:.1}",
            self.mode,
            self.fidelity,
            self.dupes,
            self.kw_p50_ms,
            self.kw_p95_ms,
            self.hyb_p95_ms,
            self.ndcg10_kw,
            self.ndcg10_hyb,
            self.recall10_kw,
            self.recall10_hyb,
            self.secrets_leaked,
            self.db_ratio,
            self.ingest_s
        )
    }
}

/// Binary-relevance nDCG@k for one ranked list.
pub fn ndcg_at_k(ranked: &[String], relevant: &HashSet<String>, k: usize) -> f64 {
    if relevant.is_empty() {
        return 0.0;
    }
    let dcg: f64 = ranked
        .iter()
        .take(k)
        .enumerate()
        .filter(|(_, id)| relevant.contains(*id))
        .map(|(i, _)| 1.0 / ((i + 2) as f64).log2())
        .sum();
    let ideal: f64 = (0..relevant.len().min(k))
        .map(|i| 1.0 / ((i + 2) as f64).log2())
        .sum();
    dcg / ideal
}

/// Fraction of relevant items found in the top `k`.
pub fn recall_at_k(ranked: &[String], relevant: &HashSet<String>, k: usize) -> f64 {
    if relevant.is_empty() {
        return 0.0;
    }
    let found = ranked.iter().take(k).filter(|id| relevant.contains(*id)).count();
    found as f64 / relevant.len() as f64
}

pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1;
    sorted[idx]
}

/// A temp directory removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Result<TempDir> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "attic-bench-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p)?;
        Ok(TempDir(p))
    }
    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Words (4+ letters) of a random message: the query-word source.
fn sample_queries(corpus: &Corpus, n: usize, seed: u64) -> Vec<String> {
    let mut rng = Rng::new(seed);
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let c = rng.pick(&corpus.conversations);
        let m = rng.pick(&c.messages);
        let words: Vec<&str> = m
            .text
            .split(|ch: char| !ch.is_ascii_alphabetic())
            .filter(|w| w.len() >= 4)
            .collect();
        if words.len() < 3 {
            continue;
        }
        let take = rng.range(2, 3);
        let start = rng.below(words.len() - take + 1);
        out.push(words[start..start + take].join(" ").to_lowercase());
    }
    out
}

fn tokens_leaked(text: &str, secrets: &HashSet<&str>, found: &mut HashSet<String>) {
    for tok in text.split_whitespace() {
        let t = tok.trim_matches(|c: char| ".,;:!?()[]\"'`".contains(c));
        if let Some(s) = secrets.get(t) {
            found.insert((*s).to_string());
        }
    }
}

/// How many planted secrets appear in messages.text, conversations.title or
/// the conv_fts index (title and body columns).
pub fn count_leaks(store: &Store, secrets: &[String]) -> Result<usize> {
    let set: HashSet<&str> = secrets.iter().map(|s| s.as_str()).collect();
    let mut found = HashSet::new();
    let conn = store.connection();
    for sql in [
        "SELECT text FROM messages",
        "SELECT title FROM conversations",
        "SELECT title || ' ' || body FROM conv_fts",
    ] {
        let mut st = conn.prepare(sql)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let t: String = r.get(0)?;
            tokens_leaked(&t, &set, &mut found);
        }
    }
    Ok(found.len())
}

fn ids(hits: Vec<attic_store::Hit>) -> Vec<String> {
    hits.into_iter().map(|h| h.short_id).collect()
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn r4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

/// Per-kind and overall retrieval scores, for reports and tests.
pub struct Retrieval {
    pub ndcg_kw: f64,
    pub ndcg_hyb: f64,
    pub recall_kw: f64,
    pub recall_hyb: f64,
    /// `(kind, ndcg_kw, ndcg_hyb)` per query kind.
    pub by_kind: Vec<(QueryKind, f64, f64)>,
}

pub fn evaluate_retrieval(store: &Store, corpus: &Corpus) -> Result<Retrieval> {
    let (mut nk, mut nh, mut rk, mut rh) = (0.0, 0.0, 0.0, 0.0);
    let mut per: Vec<(QueryKind, f64, f64, usize)> = Vec::new();
    for q in &corpus.queries {
        let rel: HashSet<String> = [q.expected.clone()].into();
        let mut kw = Query::new(q.query.clone());
        kw.limit = 10;
        let mut hy = kw.clone();
        hy.semantic = true;
        let kw_ids = ids(store.search(&kw)?);
        let hy_ids = ids(store.search(&hy)?);
        let (a, b) = (ndcg_at_k(&kw_ids, &rel, 10), ndcg_at_k(&hy_ids, &rel, 10));
        nk += a;
        nh += b;
        rk += recall_at_k(&kw_ids, &rel, 10);
        rh += recall_at_k(&hy_ids, &rel, 10);
        match per.iter_mut().find(|p| p.0 == q.kind) {
            Some(p) => {
                p.1 += a;
                p.2 += b;
                p.3 += 1;
            }
            None => per.push((q.kind, a, b, 1)),
        }
    }
    let n = corpus.queries.len().max(1) as f64;
    Ok(Retrieval {
        ndcg_kw: nk / n,
        ndcg_hyb: nh / n,
        recall_kw: rk / n,
        recall_hyb: rh / n,
        by_kind: per
            .into_iter()
            .map(|(k, a, b, c)| (k, a / c as f64, b / c as f64))
            .collect(),
    })
}

/// Ingest the whole corpus one conversation at a time. Returns messages added.
pub fn ingest_all(store: &mut Store, corpus: &Corpus) -> Result<usize> {
    let mut added = 0;
    for c in &corpus.conversations {
        added += store.ingest(c).context("ingest")?.messages_added;
    }
    Ok(added)
}

pub fn run(mode: &str, conversations: usize, seed: u64) -> Result<Metrics> {
    let corpus = generate(conversations, seed);
    let dir = TempDir::new(mode)?;
    let db = dir.path().join("vault.db");
    let mut store = Store::open(&db)?.with_embedder(Box::new(HashEmbedder::default()));

    let t = Instant::now();
    ingest_all(&mut store, &corpus)?;
    let ingest_s = t.elapsed().as_secs_f64();

    let stored = store.stats()?.messages as f64;
    let fidelity = stored / corpus.message_count as f64 * 100.0;

    store
        .connection()
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    let db_bytes = std::fs::metadata(&db)?.len() as f64;
    let db_ratio = db_bytes / corpus.raw_bytes as f64;

    let secrets_leaked = count_leaks(&store, &corpus.secrets)?;

    // Latency: a few warm-up queries, then timed ones.
    let kw_texts = sample_queries(&corpus, KW_QUERIES, seed ^ 0xA11CE);
    let hy_texts = sample_queries(&corpus, HYB_QUERIES, seed ^ 0xB0B);
    for text in kw_texts.iter().take(5) {
        store.search(&Query::new(text.clone()))?;
    }
    let mut kw_ms = Vec::new();
    for text in &kw_texts {
        let mut q = Query::new(text.clone());
        q.limit = 10;
        let t = Instant::now();
        store.search(&q)?;
        kw_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let mut hy_ms = Vec::new();
    for text in &hy_texts {
        let mut q = Query::new(text.clone());
        q.limit = 10;
        q.semantic = true;
        let t = Instant::now();
        store.search(&q)?;
        hy_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    kw_ms.sort_by(|a, b| a.total_cmp(b));
    hy_ms.sort_by(|a, b| a.total_cmp(b));

    let ret = evaluate_retrieval(&store, &corpus)?;

    let dupes = ingest_all(&mut store, &corpus)?;

    Ok(Metrics {
        mode: mode.to_string(),
        conversations,
        messages: corpus.message_count,
        seed,
        fidelity: r3(fidelity),
        dupes,
        kw_p50_ms: r3(percentile(&kw_ms, 0.50)),
        kw_p95_ms: r3(percentile(&kw_ms, 0.95)),
        hyb_p50_ms: r3(percentile(&hy_ms, 0.50)),
        hyb_p95_ms: r3(percentile(&hy_ms, 0.95)),
        ndcg10_kw: r4(ret.ndcg_kw),
        ndcg10_hyb: r4(ret.ndcg_hyb),
        recall10_kw: r4(ret.recall_kw),
        recall10_hyb: r4(ret.recall_hyb),
        secrets_leaked,
        db_ratio: r3(db_ratio),
        ingest_s: r3(ingest_s),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }
    fn list(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn ndcg_perfect_and_miss() {
        assert_eq!(ndcg_at_k(&list(&["a", "b"]), &rel(&["a"]), 10), 1.0);
        assert_eq!(ndcg_at_k(&list(&["b", "c"]), &rel(&["a"]), 10), 0.0);
        assert_eq!(ndcg_at_k(&[], &rel(&["a"]), 10), 0.0);
    }

    #[test]
    fn ndcg_rank_discount() {
        // rank 2 -> 1/log2(3)
        let v = ndcg_at_k(&list(&["x", "a"]), &rel(&["a"]), 10);
        assert!((v - 1.0 / 3f64.log2()).abs() < 1e-12);
        // outside the cutoff
        assert_eq!(ndcg_at_k(&list(&["x", "y", "a"]), &rel(&["a"]), 2), 0.0);
    }

    #[test]
    fn ndcg_multiple_relevant() {
        // relevant at ranks 1 and 3; ideal is ranks 1 and 2.
        let dcg = 1.0 + 1.0 / 4f64.log2();
        let ideal = 1.0 + 1.0 / 3f64.log2();
        let v = ndcg_at_k(&list(&["a", "x", "b"]), &rel(&["a", "b"]), 10);
        assert!((v - dcg / ideal).abs() < 1e-12);
        assert_eq!(ndcg_at_k(&list(&["b", "a"]), &rel(&["a", "b"]), 10), 1.0);
    }

    #[test]
    fn recall_and_percentile() {
        assert_eq!(recall_at_k(&list(&["a", "x"]), &rel(&["a", "b"]), 10), 0.5);
        assert_eq!(recall_at_k(&list(&["a", "b", "x"]), &rel(&["b"]), 2), 1.0);
        let v: Vec<f64> = (1..=100).map(|x| x as f64).collect();
        assert_eq!(percentile(&v, 0.50), 50.0);
        assert_eq!(percentile(&v, 0.95), 95.0);
        assert_eq!(percentile(&[], 0.5), 0.0);
    }

    fn small_vault() -> (Corpus, Store) {
        let corpus = generate(600, 11);
        let mut store = Store::open_in_memory()
            .unwrap()
            .with_embedder(Box::new(HashEmbedder::default()));
        ingest_all(&mut store, &corpus).unwrap();
        (corpus, store)
    }

    #[test]
    fn exact_needles_are_retrievable_by_keyword() {
        let (corpus, store) = small_vault();
        let exact: Vec<_> = corpus
            .queries
            .iter()
            .filter(|q| q.kind == QueryKind::Exact)
            .collect();
        assert!(exact.len() >= 40);
        for q in exact {
            let mut query = Query::new(q.query.clone());
            query.limit = 10;
            let got = ids(store.search(&query).unwrap());
            assert!(
                got.contains(&q.expected),
                "{:?} not found for {:?}",
                q.expected,
                q.query
            );
        }
    }

    #[test]
    fn related_needles_are_invisible_to_keyword_but_found_by_hybrid() {
        let (corpus, store) = small_vault();
        let r = evaluate_retrieval(&store, &corpus).unwrap();
        let related = r.by_kind.iter().find(|k| k.0 == QueryKind::Related).unwrap();
        assert!(related.1 < 0.05, "keyword should not match: {}", related.1);
        assert!(related.2 > 0.5, "hybrid should find them: {}", related.2);
        assert!(r.ndcg_hyb > r.ndcg_kw);
    }

    #[test]
    fn planted_secrets_do_not_leak_through_the_store() {
        let (corpus, store) = small_vault();
        assert_eq!(count_leaks(&store, &corpus.secrets).unwrap(), 0);
    }

    #[test]
    fn leak_scan_detects_a_leak() {
        // Guard against the scan being vacuous: insert one raw secret.
        let (corpus, store) = small_vault();
        let s = &corpus.secrets[0];
        store
            .connection()
            .execute(
                "UPDATE messages SET text = ?1 WHERE id = 1",
                [format!("oops {s} pasted")],
            )
            .unwrap();
        assert_eq!(count_leaks(&store, &corpus.secrets).unwrap(), 1);
    }

    #[test]
    fn run_small_end_to_end() {
        let m = run("test", 400, 3).unwrap();
        assert_eq!(m.fidelity, 100.0);
        assert_eq!(m.dupes, 0);
        assert_eq!(m.secrets_leaked, 0);
        assert!(m.db_ratio > 0.5);
    }
}
