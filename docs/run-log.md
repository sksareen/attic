# Build run log

Tracks agent tokens and wall time per phase, so we have real numbers on what a swarm build costs.

Worker numbers come from the agent runtime when each worker finishes. The lead session's own
tokens are not visible from inside the session, so they are listed as "not measured".

## Phase 1: Foundations (Spine + Bench)

Started 2026-12-17 00:04 UTC, gate green at about 00:20 UTC (about 16 minutes wall time,
including waiting for the GitHub repo to exist).

| Swarm / role | Model | Work | Tokens | Tool calls | Wall time |
| --- | --- | --- | --- | --- | --- |
| Spine architect (lead) | Opus 5.5 | Data model, Source trait, redaction, SQLite schema, FTS5 + hybrid search, query syntax, 2 fixes from the bench review | not measured | about 15 | whole phase |
| Bench worker | Sonnet 5.5 | attic-bench crate: synthetic corpus, needles and labelled queries, planted secrets, quick/full eval, merge gate, baseline | 136,505 | 19 | 8 min 15 s |
| CI and docs worker | Haiku 5.5 | GitHub Actions (fmt, clippy, tests on Linux and macOS, merge gate), LICENSE, README, CONTRIBUTING | 73,137 | 5 | 25 s |
| **Workers total** | | | **209,642** | **24** | |

Compared with the Subtext foundations (255,200 worker tokens, 13 minutes): about 18% fewer
worker tokens, because Spine wrote the core crates directly and the CI job went to Haiku.

Output: 3 crates, 43 tests passing, clippy clean with `-D warnings`, merge gate passing.

Gate 1 baseline (seed 42, 5,000 synthetic conversations, `HashEmbedder` stand-in):
`quick-eval fidelity=100.00% dupes=0 kw_p50_ms=2.83 kw_p95_ms=7.74 hyb_p95_ms=13.28 ndcg10_kw=0.5000 ndcg10_hyb=0.9913 recall10_hyb=1.0000 secrets_leaked=0 db_ratio=5.918`

Full run (100,000 conversations): kw p50 17 ms, kw p95 55 ms, hybrid p95 212 ms, fidelity 100%,
no dupes, no leaks. Keyword p95 sits just over the 50 ms launch target and hybrid is brute
force, so both are Search swarm work.

Note: the hybrid vs keyword gap is built into the synthetic labels (related queries share word
prefixes but not stems). It guards against regressions; it is not a quality claim. Real
embedding models need a harder, natural query set.

### Found by the bench review and fixed in this phase
- `short_id` was 6 hex characters and could collide at scale: now 10, with a longer id on collision.
- Renaming a conversation without new messages left the old title in search: now reindexed.

### Handed to later swarms
- Keyword search ANDs every word; add an OR fallback (Search).
- Hybrid reads every vector per query; move to sqlite-vec (Search).
- The vault is about 5.9x raw text; make the FTS table external-content (Spine).
- Redaction misses keys glued to other text such as `key=sk-…`; add cases to Red Team.
