//! Merge gate: compare a fresh run with the committed baseline.

use crate::eval::Metrics;

/// Bands. Latency: +50% plus 2 ms absolute slack; quality: -0.02 absolute;
/// size: +10%.
pub const LATENCY_REL: f64 = 0.50;
pub const LATENCY_SLACK_MS: f64 = 2.0;
pub const QUALITY_DROP: f64 = 0.02;
pub const RATIO_REL: f64 = 0.10;

#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub metric: &'static str,
    pub baseline: f64,
    pub current: f64,
    /// The boundary the metric had to stay within.
    pub limit: f64,
    pub detail: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "FAIL {}: {} (baseline {:.4}, now {:.4}, limit {:.4})",
            self.metric, self.detail, self.baseline, self.current, self.limit
        )
    }
}

/// Every failed check. Empty means the gate passes.
pub fn compare(base: &Metrics, cur: &Metrics) -> Vec<Failure> {
    let mut out = Vec::new();

    if cur.fidelity < 100.0 {
        out.push(Failure {
            metric: "fidelity",
            baseline: base.fidelity,
            current: cur.fidelity,
            limit: 100.0,
            detail: format!("must be 100%, short by {:.3} points", 100.0 - cur.fidelity),
        });
    }
    if cur.dupes != 0 {
        out.push(Failure {
            metric: "dupes",
            baseline: base.dupes as f64,
            current: cur.dupes as f64,
            limit: 0.0,
            detail: format!("{} duplicate messages on re-ingest, must be 0", cur.dupes),
        });
    }
    if cur.secrets_leaked != 0 {
        out.push(Failure {
            metric: "secrets_leaked",
            baseline: base.secrets_leaked as f64,
            current: cur.secrets_leaked as f64,
            limit: 0.0,
            detail: format!("{} planted secrets leaked, must be 0", cur.secrets_leaked),
        });
    }

    let quality = [
        ("ndcg10_kw", base.ndcg10_kw, cur.ndcg10_kw),
        ("ndcg10_hyb", base.ndcg10_hyb, cur.ndcg10_hyb),
        ("recall10_kw", base.recall10_kw, cur.recall10_kw),
        ("recall10_hyb", base.recall10_hyb, cur.recall10_hyb),
    ];
    for (metric, b, c) in quality {
        let limit = b - QUALITY_DROP;
        // Small epsilon: values are rounded to 4 decimals.
        if c < limit - 1e-9 {
            out.push(Failure {
                metric,
                baseline: b,
                current: c,
                limit,
                detail: format!("dropped {:.4}, max allowed drop {QUALITY_DROP}", b - c),
            });
        }
    }

    let latency = [
        ("kw_p50_ms", base.kw_p50_ms, cur.kw_p50_ms),
        ("kw_p95_ms", base.kw_p95_ms, cur.kw_p95_ms),
        ("hyb_p95_ms", base.hyb_p95_ms, cur.hyb_p95_ms),
    ];
    for (metric, b, c) in latency {
        let limit = b * (1.0 + LATENCY_REL) + LATENCY_SLACK_MS;
        if c > limit {
            out.push(Failure {
                metric,
                baseline: b,
                current: c,
                limit,
                detail: format!(
                    "{:.2} ms is {:.2} ms over the limit (+{:.0}% vs baseline)",
                    c,
                    c - limit,
                    (c / b.max(1e-9) - 1.0) * 100.0
                ),
            });
        }
    }

    let limit = base.db_ratio * (1.0 + RATIO_REL);
    if cur.db_ratio > limit {
        out.push(Failure {
            metric: "db_ratio",
            baseline: base.db_ratio,
            current: cur.db_ratio,
            limit,
            detail: format!(
                "database grew {:.1}% relative to raw text, max +{:.0}%",
                (cur.db_ratio / base.db_ratio - 1.0) * 100.0,
                RATIO_REL * 100.0
            ),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn sample() -> Metrics {
        Metrics {
            mode: "quick".into(),
            conversations: 5000,
            messages: 35000,
            seed: 42,
            fidelity: 100.0,
            dupes: 0,
            kw_p50_ms: 1.0,
            kw_p95_ms: 4.0,
            hyb_p50_ms: 10.0,
            hyb_p95_ms: 20.0,
            ndcg10_kw: 0.5,
            ndcg10_hyb: 0.8,
            recall10_kw: 0.55,
            recall10_hyb: 0.9,
            secrets_leaked: 0,
            db_ratio: 2.0,
            ingest_s: 10.0,
        }
    }

    fn names(f: &[Failure]) -> Vec<&'static str> {
        f.iter().map(|f| f.metric).collect()
    }

    #[test]
    fn clean_run_passes() {
        let b = sample();
        assert!(compare(&b, &b).is_empty());
        // Inside every band: -0.02 quality, +50% + slack latency, +10% size.
        let mut c = sample();
        c.ndcg10_hyb -= 0.0199;
        c.kw_p95_ms = 4.0 * 1.5 + 2.0;
        c.hyb_p95_ms = 20.0 * 1.5 + 1.9;
        c.db_ratio = 2.0 * 1.099;
        assert!(compare(&b, &c).is_empty(), "{:?}", compare(&b, &c));
    }

    #[test]
    fn fabricated_regressions_fail() {
        let b = sample();

        let mut c = sample();
        c.ndcg10_hyb = 0.7;
        assert_eq!(names(&compare(&b, &c)), ["ndcg10_hyb"]);

        let mut c = sample();
        c.fidelity = 99.99;
        c.dupes = 3;
        c.secrets_leaked = 1;
        assert_eq!(names(&compare(&b, &c)), ["fidelity", "dupes", "secrets_leaked"]);

        let mut c = sample();
        c.hyb_p95_ms = 20.0 * 1.5 + 2.5;
        let f = compare(&b, &c);
        assert_eq!(names(&f), ["hyb_p95_ms"]);
        assert!(f[0].to_string().contains("hyb_p95_ms"));

        let mut c = sample();
        c.db_ratio = 2.0 * 1.2;
        assert_eq!(names(&compare(&b, &c)), ["db_ratio"]);

        let mut c = sample();
        c.recall10_kw = 0.3;
        c.kw_p50_ms = 9.0;
        assert_eq!(names(&compare(&b, &c)), ["recall10_kw", "kw_p50_ms"]);
    }

    #[test]
    fn improvements_never_fail() {
        let b = sample();
        let mut c = sample();
        c.ndcg10_kw = 0.9;
        c.kw_p95_ms = 0.1;
        c.db_ratio = 1.0;
        assert!(compare(&b, &c).is_empty());
    }

    /// Prove the gate has teeth end to end: run a real small bench, then
    /// compare it against a baseline that is better than anything achievable
    /// (a "worse comparison" without touching the store).
    #[test]
    fn real_run_fails_against_an_impossible_baseline() {
        let cur = crate::eval::run("test", 400, 3).unwrap();
        assert!(compare(&cur, &cur).is_empty());
        let mut impossible = cur.clone();
        impossible.ndcg10_hyb = 1.0 + 0.5;
        impossible.recall10_hyb = 1.5;
        impossible.db_ratio = cur.db_ratio / 2.0;
        let f = compare(&impossible, &cur);
        let n = names(&f);
        assert!(n.contains(&"ndcg10_hyb"), "{n:?}");
        assert!(n.contains(&"recall10_hyb"), "{n:?}");
        assert!(n.contains(&"db_ratio"), "{n:?}");
    }
}
