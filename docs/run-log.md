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

## Phase 2: Core (importers, CLI, MCP), 2026-12-17

| Worker | Model | Tokens | Tool calls | Wall time |
|---|---|---|---|---|
| Importers (ChatGPT, Claude, Gemini, Claude Code, Codex) | Sonnet | 124,495 | 14 | 4m33s |
| Surface (`attic` CLI + MCP server) | Sonnet | 114,528 | 16 | 4m42s |
| **Workers total** | | **239,023** | 30 | ran in parallel |

Phase wall time about 8 minutes (01:28 to 01:37 UTC), including integration. Lead (Opus) tokens not measured.
Running total for workers: 448,665 tokens.

Gate after integration: PASS, numbers unchanged from baseline
(`kw_p95_ms=8.05 hyb_p95_ms=12.52 ndcg10_hyb=0.9913 secrets_leaked=0`). 63 tests across the workspace.

End to end check: imported all five fixture formats into a fresh vault (9 conversations, 24 messages),
re-import added nothing, `search`, `show`, `doctor` worked, and an MCP stdio `search_chats` call
returned the expected hit.

### Handed to later swarms
- Importers are built from documented and remembered formats; check against real exports (Bench: add real, scrubbed samples).
- Message dedupe hash collapses identical messages that have no timestamp (Spine).
- ChatGPT, Claude and Gemini exports are parsed whole in memory; stream large files (Importers).
- `recent` uses an empty-text search; add a store API (Spine). Any command creates `~/.attic` (Surface).

## Phase 3: Live sync, 2026-12-17

| Worker | Model | Tokens | Tool calls | Wall time |
|---|---|---|---|---|
| Sync daemon (`attic-sync`, `attic sync`) | Sonnet | 115,282 | 17 | 4m53s |
| Browser extension (MV3, ChatGPT/Claude/Gemini) | Sonnet | 100,765 | 11 | 3m21s |
| **Workers total** | | **216,047** | 28 | ran in parallel |

Phase wall time about 9 minutes (03:40 to 03:49 UTC), including the contract doc and integration. Lead (Opus) tokens not measured.
Running total for workers: 664,712 tokens.

Gate: PASS, unchanged. 67 Rust tests and 13 extension tests pass.

End to end check: ran `attic sync` against a temp home. The extension's own adapters and sender, driven
from Node with jsdom over the three site fixtures, posted to the daemon (all 200). Dropping two Claude
Code session files into the watched folder imported them within the 2 s quiet period. `attic sync log`
showed all five.

### Handed to later swarms
- Site selectors are from memory, not captured markup: verify on a real browser and save real fixtures (Bench).
- No initial scan of Downloads: a zip downloaded while the daemon was off is missed (Sync).
- macOS: Downloads is behind Files and Folders permission, so the daemon may see no events without an error (Sync, App).
- Extension has no icons; Firefox needs host permissions granted by hand (Launch).
- Sync log shows the file name, not the title, for agent sessions (Surface).

## Phase 4: T3 Code and Antigravity sources, 2026-12-17 (PR 4)

| Worker | Model | Tokens | Tool calls | Wall time |
|---|---|---|---|---|
| T3 Code importer | Sonnet | 106,838 | 14 | 2m00s |
| Antigravity importer | Sonnet | 98,280 | 8 | 1m35s |
| **Workers total** | | **205,118** | 22 | ran in parallel |

About 5 minutes wall (03:57 to 04:02 UTC). Built from structure dumps taken on Vas's Mac (text redacted).
78 tests, gate PASS unchanged (corpus sources pinned so new kinds don't move the baseline).

## Phase 5: CLI output restyle, 2026-12-17 (PR 5)

| Worker | Model | Tokens | Tool calls | Wall time |
|---|---|---|---|---|
| CLI output | Sonnet | 112,573 | 13 | 2m56s |

About 8 minutes wall including the lead's local-time fix. Asked for by Vas while trying the CLI on the Mac.
85 tests pass. Running total for workers: 982,403 tokens.

### Phase 5 follow-ups from Vas's Mac (lead only, no workers)
Four rounds of real-machine findings fixed on PR 5 in about 15 minutes: Antigravity replies (field 20.1),
message order after re-import, opaque Antigravity model ids, wrapper-only and HTML-escaped titles, and
redaction false positives (467 to 0 real ones on Vas's Claude Code history: paths, URLs, tool and chat
ids, CamelCase folder names). 91 tests, gate PASS, 0 secrets leaked.

## Phase 6: Local embeddings, 2026-12-17 (PR 6)

| Worker | Model | Tokens | Tool calls | Wall time |
|---|---|---|---|---|
| Lead only, no workers (small, sequential job) | Opus | not measured | ~45 | ~25m |

Ran in a cloud environment that allows Hugging Face. Wall time 03:48 to about 04:13 UTC, including a
three-way model bake-off (~6 minutes of CPU). Worker token total unchanged: 982,403.

Replaced the hash stand-in with bge-small-en-v1.5 (int8 ONNX, 34 MB) behind the `Embedder` trait,
added `attic model pull` / `attic model status`, and a 40-query paraphrase check (`attic-bench semantic`):
nDCG@10 hybrid 0.657 with the model vs 0.010 with the stand-in. Gate PASS unchanged (the gate keeps the
stand-in so CI needs no download; the new `semantic` CI job pulls the model and requires >= 0.6).
See docs/embeddings.md.

### Handed to later swarms
- Only the first 512 tokens of a conversation are embedded; chunk long ones (Search).
- First `attic model pull` on a big vault embeds ~40 conversations/s on 4 CPU cores; show progress (Surface).
- Semantic-only hits have an empty snippet; pick the best-matching message (Search).
- English-only model (Search).
