//! Deterministic synthetic corpus: background conversations built from
//! templates, plus planted needles (labelled facts with queries) and planted
//! secrets (strings `attic_core::redact` must catch).

use std::collections::HashSet;

use attic_core::{redact, Conversation, Message, Role, SourceKind};

use crate::rng::Rng;

/// Fixed "now" (2026-12-01 UTC) so output never depends on the wall clock.
const NOW_MS: i64 = 1_796_083_200_000;
const TWO_YEARS_MS: i64 = 2 * 365 * 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum QueryKind {
    /// Query uses the exact words of the fact.
    Exact,
    /// Query shares only related vocabulary (same 5-char stem, different
    /// FTS stem), so keyword search cannot match it.
    Related,
    /// One exact word, the rest related.
    Mixed,
}

#[derive(Debug, Clone)]
pub struct LabeledQuery {
    pub query: String,
    /// `short_id` of the one relevant conversation.
    pub expected: String,
    pub kind: QueryKind,
    /// Human-readable description of the planted fact.
    pub fact: String,
}

#[derive(Debug, Clone)]
pub struct Corpus {
    pub conversations: Vec<Conversation>,
    pub queries: Vec<LabeledQuery>,
    pub secrets: Vec<String>,
    /// Messages generated (the fidelity denominator).
    pub message_count: usize,
    /// Bytes of generated text (titles + message texts).
    pub raw_bytes: usize,
}

/// Words reserved for needles: (document form, query form). The two share a
/// 5-character prefix (what `HashEmbedder` sees) but have different Porter
/// stems (what FTS5 sees). Background text never uses these prefixes; a test
/// enforces that.
pub const RESERVED: &[(&str, &str)] = &[
    ("replication", "replica"),
    ("analysis", "analytics"),
    ("partition", "partial"),
    ("transform", "transfer"),
    ("memory", "memorize"),
    ("history", "historic"),
    ("energy", "energetic"),
    ("library", "librarian"),
    ("medical", "medicine"),
    ("doctor", "doctrine"),
    ("schema", "schematic"),
    ("matrix", "matrices"),
    ("graph", "graphics"),
    ("module", "modular"),
    ("server", "serverless"),
    ("bench", "benchmark"),
    ("latency", "latent"),
    ("ownership", "owner"),
    ("async", "asynchronous"),
    ("pension", "pensive"),
    ("premium", "premiere"),
    ("allergy", "allergic"),
    ("therapy", "therapist"),
    ("nutrition", "nutrient"),
];

struct Topic {
    name: &'static str,
    subjects: &'static [&'static str],
    actions: &'static [&'static str],
    details: &'static [&'static str],
}

const TOPICS: &[Topic] = &[
    Topic {
        name: "databases",
        subjects: &[
            "the sqlite index",
            "our postgres setup",
            "the connection pool",
            "a full text search table",
            "the nightly backup job",
            "the write ahead log",
            "a slow join query",
            "the migration scripts",
        ],
        actions: &["tune", "restructure", "time", "document", "rebuild", "profile"],
        details: &[
            "lock contention",
            "disk usage",
            "query planning",
            "cold cache behaviour",
            "foreign keys",
            "vacuum timing",
        ],
    },
    Topic {
        name: "rust",
        subjects: &[
            "the borrow checker error",
            "a trait object",
            "the cargo workspace",
            "our error handling",
            "an iterator chain",
            "the lifetime annotations",
            "a generic struct",
            "the release build",
        ],
        actions: &["refactor", "simplify", "test", "split up", "rewrite", "annotate"],
        details: &[
            "compile times",
            "clippy warnings",
            "unsafe blocks",
            "dependency bloat",
            "pattern matching",
            "zero cost abstractions",
        ],
    },
    Topic {
        name: "travel",
        subjects: &[
            "the Lisbon trip",
            "a two week rail pass",
            "our flight to Osaka",
            "the hostel booking",
            "a visa for Portugal",
            "the layover in Doha",
            "a road trip along the coast",
            "the airport pickup",
        ],
        actions: &["plan", "budget", "book", "shorten", "reschedule", "pack for"],
        details: &[
            "jet lag",
            "cheap fares",
            "local buses",
            "travel insurance",
            "the rainy season",
            "carry on limits",
        ],
    },
    Topic {
        name: "cooking",
        subjects: &[
            "a sourdough loaf",
            "the weeknight curry",
            "a cast iron steak",
            "homemade ramen broth",
            "the lemon tart",
            "a batch of kimchi",
            "roasted vegetables",
            "the birthday dinner",
        ],
        actions: &[
            "season",
            "scale up",
            "simmer",
            "prepare ahead",
            "simplify",
            "freeze",
        ],
        details: &[
            "salt balance",
            "oven temperature",
            "resting time",
            "fresh herbs",
            "pan sizes",
            "leftovers",
        ],
    },
    Topic {
        name: "career",
        subjects: &[
            "my promotion case",
            "a staff engineer interview",
            "the salary negotiation",
            "a move to management",
            "my resume summary",
            "the quarterly review",
            "a job offer from a startup",
            "the mentoring plan",
        ],
        actions: &[
            "prepare",
            "rewrite",
            "negotiate",
            "present",
            "rehearse",
            "map out",
        ],
        details: &[
            "equity terms",
            "team politics",
            "scope creep",
            "visibility",
            "notice periods",
            "remote policy",
        ],
    },
    Topic {
        name: "health-insurance",
        subjects: &[
            "the open enrollment form",
            "an out of network claim",
            "our family plan",
            "the deductible reset",
            "a prior authorization",
            "the explanation of benefits",
            "a dental rider",
            "the HSA contribution",
        ],
        actions: &["compare", "appeal", "file", "estimate", "renew", "cancel"],
        details: &[
            "copay amounts",
            "network coverage",
            "annual limits",
            "pre-existing conditions",
            "billing codes",
            "deadlines",
        ],
    },
    Topic {
        name: "personal-finance",
        subjects: &[
            "an emergency fund",
            "the index fund contribution",
            "our monthly budget",
            "a car loan",
            "the tax return",
            "a rental property",
            "the credit card balance",
            "a savings account",
        ],
        actions: &["track", "reduce", "automate", "review", "split", "reconcile"],
        details: &[
            "interest rates",
            "inflation",
            "fees",
            "tax brackets",
            "cash flow",
            "risk tolerance",
        ],
    },
    Topic {
        name: "fitness",
        subjects: &[
            "a half marathon plan",
            "the squat routine",
            "my sleep schedule",
            "a knee injury",
            "the rowing machine workout",
            "our hiking weekend",
            "the stretching habit",
            "a protein target",
        ],
        actions: &["progress", "schedule", "adjust", "log", "taper", "warm up for"],
        details: &[
            "recovery days",
            "heart rate zones",
            "form checks",
            "soreness",
            "weekly volume",
            "motivation",
        ],
    },
    Topic {
        name: "gardening",
        subjects: &[
            "the tomato seedlings",
            "a raised bed",
            "our compost pile",
            "the apple tree",
            "a balcony herb garden",
            "the lawn patches",
            "winter mulch",
            "an irrigation timer",
        ],
        actions: &["water", "prune", "repot", "fertilize", "protect", "thin out"],
        details: &[
            "frost dates",
            "soil acidity",
            "aphids",
            "afternoon shade",
            "drainage",
            "seed spacing",
        ],
    },
    Topic {
        name: "home-repair",
        subjects: &[
            "the leaking faucet",
            "a cracked tile",
            "the garage door opener",
            "our water heater",
            "a squeaky floorboard",
            "the bathroom fan",
            "fresh drywall",
            "a gutter downspout",
        ],
        actions: &["fix", "replace", "seal", "inspect", "patch", "measure"],
        details: &[
            "permits",
            "tool costs",
            "water pressure",
            "paint matching",
            "safety gear",
            "contractor quotes",
        ],
    },
    Topic {
        name: "machine-learning",
        subjects: &[
            "a small classifier",
            "the training loop",
            "our evaluation split",
            "a fine tuning run",
            "the tokenizer",
            "a learning rate schedule",
            "the embedding model",
            "a validation curve",
        ],
        actions: &["debug", "scale", "regularize", "ablate", "distill", "checkpoint"],
        details: &[
            "overfitting",
            "gpu budget",
            "label noise",
            "batch size",
            "random seeds",
            "data leakage",
        ],
    },
    Topic {
        name: "writing",
        subjects: &[
            "the newsletter draft",
            "a short story opening",
            "my blog post outline",
            "the product announcement",
            "a cover letter",
            "the conference abstract",
            "an essay conclusion",
            "the release notes",
        ],
        actions: &[
            "tighten",
            "restructure",
            "proofread",
            "pitch",
            "expand",
            "cut down",
        ],
        details: &[
            "tone",
            "word count",
            "the opening line",
            "passive voice",
            "audience",
            "pacing",
        ],
    },
    Topic {
        name: "photography",
        subjects: &[
            "a night sky shot",
            "the portrait lighting",
            "our film scans",
            "a wide angle lens",
            "the wedding album",
            "a tripod setup",
            "raw file editing",
            "the street series",
        ],
        actions: &["frame", "edit", "expose", "print", "archive", "retouch"],
        details: &[
            "aperture",
            "noise levels",
            "golden hour",
            "white balance",
            "file sizes",
            "composition",
        ],
    },
];

const TITLES: &[&str] = &[
    "Help with {s}",
    "How to {a} {s}",
    "{s}: trade-offs",
    "Thinking through {s}",
    "Notes on {s} and {d}",
    "Should I {a} {s}?",
    "{d} and {s}",
];

const USER_T: &[&str] = &[
    "How do I {a} {s}? I have been struggling with {d} and want a clean approach.",
    "Can you explain {s} in the context of {d}? Keep it practical please.",
    "I need to decide how to {a} {s}. What are the trade-offs around {d}?",
    "Quick question about {s}: is it worth it to {a} it when {d} matters this much?",
    "Following up on {d}, what would you change about how we {a} {s}?",
    "Last time we talked about {s}. Now I want to {a} it but {d} keeps getting in the way.",
    "Give me a short checklist to {a} {s}, with {d} in mind.",
];

const ASSISTANT_T: &[&str] = &[
    "A good starting point is to {a} {s} step by step. First think about {d}, then write down what you expect before you change anything.",
    "There are two common options for {s}. The first is simple and handles {d} well, while the second scales better but costs more to {a}.",
    "In practice most people {a} {s} incrementally. Watch out for {d}, since it is the usual source of surprises.",
    "Short answer: it depends on {d}. If {s} is small, just {a} it directly and measure what changes.",
    "I would not rush to {a} {s}. Start by checking {d}, keep notes on each attempt, and revisit the plan after a week.",
    "Here is a way to approach it. List what you know about {s}, rank the risks, and only then {a} it. Pay special attention to {d}.",
];

const ASSISTANT_TAIL: &[&str] = &[
    "Let me know how it goes and we can adjust.",
    "If that does not work, send me the details and I will take another look.",
    "A small experiment will tell you more than another hour of planning.",
    "Write the result down so you can compare it later.",
    "Most of the cost is in the first pass; the rest is routine.",
];

const USER_FOLLOW: &[&str] = &[
    "That helps. What about {d} though?",
    "Okay, and if I also {a} {s} at the same time?",
    "Thanks, one more thing about {d}.",
    "Makes sense. Can you give an example for {s}?",
    "Hmm, I tried that and {d} got worse. Any other ideas?",
];

const CHAT_MODELS: &[&str] = &["gpt-4o", "claude-sonnet", "gemini-pro", "claude-opus"];

fn fill(tpl: &str, t: &Topic, rng: &mut Rng) -> String {
    tpl.replace("{s}", rng.pick(t.subjects))
        .replace("{a}", rng.pick(t.actions))
        .replace("{d}", rng.pick(t.details))
}

/// Fixed list (not `SourceKind::ALL`) so adding a source does not change the corpus or the baseline.
fn sources() -> Vec<SourceKind> {
    vec![
        SourceKind::Chatgpt,
        SourceKind::Claude,
        SourceKind::Gemini,
        SourceKind::ClaudeCode,
        SourceKind::Codex,
        SourceKind::Cursor,
    ]
}

fn background_messages(t: &Topic, n: usize, rng: &mut Rng, start: i64) -> Vec<Message> {
    let mut msgs = Vec::with_capacity(n);
    let mut ts = start;
    for i in 0..n {
        let user_turn = i % 2 == 0;
        let text = if user_turn {
            let tpl = if i == 0 { USER_T } else { USER_FOLLOW };
            fill(rng.pick(tpl), t, rng)
        } else {
            let mut s = fill(rng.pick(ASSISTANT_T), t, rng);
            s.push(' ');
            s.push_str(rng.pick(ASSISTANT_TAIL));
            s
        };
        ts += rng.range(20, 400) as i64 * 1000;
        msgs.push(Message {
            role: if user_turn { Role::User } else { Role::Assistant },
            text,
            created_at: Some(ts),
        });
    }
    msgs
}

const SECRET_ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const SECRET_UPNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const SECRET_B64URL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";

fn chars(rng: &mut Rng, set: &[u8], n: usize) -> String {
    (0..n).map(|_| set[rng.below(set.len())] as char).collect()
}

fn digits(rng: &mut Rng, n: usize) -> String {
    (0..n).map(|_| (b'0' + rng.below(10) as u8) as char).collect()
}

/// One planted secret of the given format index (0..6). Regenerated until
/// `attic_core::redact` really catches it, so a leak is always a store bug and
/// never a generator bug.
fn make_secret(kind: usize, rng: &mut Rng) -> String {
    for _ in 0..1000 {
        let s = match kind % 6 {
            0 => format!("sk-proj-{}", chars(rng, SECRET_ALNUM, 48)),
            1 => format!("ghp_{}", chars(rng, SECRET_ALNUM, 36)),
            2 => format!("AKIA{}", chars(rng, SECRET_UPNUM, 16)),
            3 => format!("AIza{}", chars(rng, SECRET_B64URL, 35)),
            4 => format!(
                "xoxb-{}-{}-{}",
                digits(rng, 12),
                digits(rng, 12),
                chars(rng, SECRET_ALNUM, 24)
            ),
            _ => chars(rng, SECRET_ALNUM, 40),
        };
        let r = redact(&format!("key {s} end"));
        if r.text == "key [REDACTED] end" {
            return s;
        }
    }
    panic!("could not generate a redactable secret of kind {kind}");
}

fn needle_conversation(words: [(&str, &str); 3], i: usize, rng: &mut Rng, start: i64) -> Vec<Message> {
    let [w1, w2, w3] = [words[0].0, words[1].0, words[2].0];
    let topic = rng.pick(TOPICS);
    let mut msgs = background_messages(topic, 2, rng, start);
    let mut ts = msgs.last().and_then(|m| m.created_at).unwrap_or(start);
    let owner = ["Priya", "Tomas", "Aiko", "Dana", "Mateo"][i % 5];
    let texts = [
        (
            Role::User,
            format!("Remind me of our setup: how should {w1} work alongside {w2} for {w3}?"),
        ),
        (
            Role::Assistant,
            format!(
                "For {w3}, pair {w1} with {w2}. Do {w1} first, then {w2}, and keep {w3} separate from both."
            ),
        ),
        (
            Role::User,
            format!("Great, so {w1} and {w3} stay, and {w2} is the knob we can still change."),
        ),
        (
            Role::Assistant,
            format!("Yes. Recorded decision: {w1}, {w2} and {w3} together. Owner is {owner}."),
        ),
    ];
    for (role, text) in texts {
        ts += rng.range(20, 400) as i64 * 1000;
        msgs.push(Message {
            role,
            text,
            created_at: Some(ts),
        });
    }
    msgs
}

/// Generate `n` conversations deterministically from `seed`.
/// Needs `n >= 30`; plants `min(100, n/6)` needles and `min(200, n/3)` secrets.
pub fn generate(n: usize, seed: u64) -> Corpus {
    assert!(n >= 30, "corpus needs at least 30 conversations");
    let mut rng = Rng::new(seed);
    let srcs = sources();
    let n_needles = 100.min(n / 6);
    let n_secrets = 200.min(n / 3);

    // Pick distinct conversation slots for needles and secrets.
    let mut slots: Vec<usize> = (0..n).collect();
    rng.shuffle(&mut slots);
    let needle_slots: Vec<usize> = slots[..n_needles].to_vec();
    let secret_slots: Vec<usize> = slots[n_needles..n_needles + n_secrets].to_vec();
    let needle_at: std::collections::HashMap<usize, usize> =
        needle_slots.iter().enumerate().map(|(k, s)| (*s, k)).collect();
    let secret_at: std::collections::HashMap<usize, usize> =
        secret_slots.iter().enumerate().map(|(k, s)| (*s, k)).collect();

    // Distinct word triples for needles.
    let mut triples: HashSet<[usize; 3]> = HashSet::new();
    let mut needle_triples = Vec::new();
    while needle_triples.len() < n_needles {
        let mut t = [
            rng.below(RESERVED.len()),
            rng.below(RESERVED.len()),
            rng.below(RESERVED.len()),
        ];
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            continue;
        }
        t.sort_unstable();
        if triples.insert(t) {
            needle_triples.push(t);
        }
    }

    let mut conversations = Vec::with_capacity(n);
    let mut queries = Vec::new();
    let mut secrets = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut message_count = 0;
    let mut raw_bytes = 0;

    for i in 0..n {
        let source = *rng.pick(&srcs);
        // short_id is only 6 hex chars; avoid the (real) collisions that
        // would otherwise violate the store's UNIQUE(short_id).
        let mut bump = 0;
        let external_id = loop {
            let id = format!(
                "s{seed}-c{i:06}{}",
                if bump == 0 {
                    String::new()
                } else {
                    format!("-{bump}")
                }
            );
            let probe = Conversation {
                source,
                external_id: id.clone(),
                title: String::new(),
                model: None,
                created_at: 0,
                updated_at: 0,
                messages: vec![],
            };
            if seen_ids.insert(probe.short_id()) {
                break id;
            }
            bump += 1;
        };

        let created_at = NOW_MS - rng.below(TWO_YEARS_MS as usize) as i64;
        let topic = rng.pick(TOPICS);
        let model = if source.is_coding_agent() {
            Some(format!("/home/dev/{}-{}", topic.name, rng.below(40)))
        } else {
            Some(rng.pick(CHAT_MODELS).to_string())
        };

        let (title, mut messages) = if let Some(&k) = needle_at.get(&i) {
            let idx = needle_triples[k];
            let words = [RESERVED[idx[0]], RESERVED[idx[1]], RESERVED[idx[2]]];
            let msgs = needle_conversation(words, k, &mut rng, created_at);
            let title = format!("Decision log: {} and {}", words[0].0, words[1].0);
            let fact = format!(
                "{}+{}+{} decision (owner {})",
                words[0].0,
                words[1].0,
                words[2].0,
                ["Priya", "Tomas", "Aiko", "Dana", "Mateo"][k % 5]
            );
            // Queries are labelled after the short_id is known (below).
            let (query, kind) = match k % 10 {
                0..=4 => (
                    format!("{} {} {}", words[0].0, words[1].0, words[2].0),
                    QueryKind::Exact,
                ),
                5..=7 => (
                    format!("{} {} {}", words[0].1, words[1].1, words[2].1),
                    QueryKind::Related,
                ),
                _ => (
                    format!("{} {} {}", words[0].0, words[1].1, words[2].1),
                    QueryKind::Mixed,
                ),
            };
            queries.push(LabeledQuery {
                query,
                expected: String::new(),
                kind,
                fact,
            });
            (title, msgs)
        } else {
            let n_msgs = rng.range(2, 12);
            let mut msgs = background_messages(topic, n_msgs, &mut rng, created_at);
            if source != SourceKind::Chatgpt && rng.chance(1, 12) {
                msgs.insert(
                    0,
                    Message {
                        role: Role::System,
                        text: format!("You are a helpful assistant for {}.", topic.name),
                        created_at: Some(created_at),
                    },
                );
            }
            let title = fill(rng.pick(TITLES), topic, &mut rng);
            let title = {
                let mut c = title.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => title,
                }
            };
            (title, msgs)
        };

        let mut title = title;
        if let Some(&k) = secret_at.get(&i) {
            let secret = make_secret(k, &mut rng);
            if k % 10 == 9 {
                title = format!("Debugging auth with {secret} again");
            } else {
                let at = rng.range(1, messages.len().max(1));
                let ts = messages
                    .get(at - 1)
                    .and_then(|m| m.created_at)
                    .unwrap_or(created_at)
                    + 500;
                messages.insert(
                    at,
                    Message {
                        role: Role::User,
                        text: format!(
                            "Here is the credential I used {secret} but it returns 401, any idea why?"
                        ),
                        created_at: Some(ts),
                    },
                );
            }
            secrets.push(secret);
        }

        // Guarantee strictly increasing, unique timestamps (hash includes it).
        let mut last = created_at - 1;
        for m in messages.iter_mut() {
            let t = m.created_at.unwrap_or(last + 1).max(last + 1);
            m.created_at = Some(t);
            last = t;
        }

        message_count += messages.len();
        raw_bytes += title.len() + messages.iter().map(|m| m.text.len()).sum::<usize>();
        let conv = Conversation {
            source,
            external_id,
            title,
            model,
            created_at,
            updated_at: last,
            messages,
        };
        if needle_at.contains_key(&i) {
            if let Some(q) = queries.last_mut() {
                q.expected = conv.short_id();
            }
        }
        conversations.push(conv);
    }

    Corpus {
        conversations,
        queries,
        secrets,
        message_count,
        raw_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_for_same_seed() {
        let a = generate(300, 42);
        let b = generate(300, 42);
        assert_eq!(a.conversations, b.conversations);
        assert_eq!(a.secrets, b.secrets);
        assert_eq!(a.queries.len(), b.queries.len());
        for (x, y) in a.queries.iter().zip(&b.queries) {
            assert_eq!((&x.query, &x.expected), (&y.query, &y.expected));
        }
        let c = generate(300, 43);
        assert_ne!(a.conversations, c.conversations);
    }

    #[test]
    fn shape_matches_spec() {
        let c = generate(1500, 1);
        assert_eq!(c.conversations.len(), 1500);
        assert_eq!(c.queries.len(), 100);
        assert_eq!(c.secrets.len(), 200);
        let uniq: HashSet<_> = c.secrets.iter().collect();
        assert_eq!(uniq.len(), 200);
        let kinds: HashSet<_> = c.conversations.iter().map(|c| c.source).collect();
        assert_eq!(kinds.len(), 6);
        assert!(!kinds.contains(&SourceKind::Fixture));
        let total: usize = c.conversations.iter().map(|c| c.messages.len()).sum();
        assert_eq!(total, c.message_count);
        for cv in &c.conversations {
            assert!(cv.messages.len() >= 2 && cv.messages.len() <= 14);
            let ts: Vec<_> = cv.messages.iter().map(|m| m.created_at.unwrap()).collect();
            assert!(ts.windows(2).all(|w| w[0] < w[1]));
        }
        let ids: HashSet<_> = c.conversations.iter().map(|c| c.short_id()).collect();
        assert_eq!(ids.len(), 1500);
        let lo = c.conversations.iter().map(|c| c.created_at).min().unwrap();
        let hi = c.conversations.iter().map(|c| c.created_at).max().unwrap();
        assert!(hi - lo > TWO_YEARS_MS / 2 && hi - lo <= TWO_YEARS_MS);
        assert!(c.queries.iter().all(|q| !q.expected.is_empty()));
        assert!(c.queries.iter().any(|q| q.kind == QueryKind::Related));
    }

    #[test]
    fn secrets_are_caught_by_redact() {
        let c = generate(900, 5);
        for s in &c.secrets {
            assert_eq!(redact(s).text, "[REDACTED]", "{s}");
        }
    }

    #[test]
    fn background_never_uses_reserved_prefixes() {
        let c = generate(1500, 9);
        let needle_ids: HashSet<&str> = c.queries.iter().map(|q| q.expected.as_str()).collect();
        let prefixes: HashSet<String> = RESERVED
            .iter()
            .flat_map(|(a, b)| [a, b])
            .map(|w| w.chars().take(5).collect())
            .collect();
        for cv in &c.conversations {
            if needle_ids.contains(cv.short_id().as_str()) {
                continue;
            }
            let all = std::iter::once(cv.title.as_str())
                .chain(cv.messages.iter().map(|m| m.text.as_str()))
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            for w in all.split(|c: char| !c.is_alphanumeric()) {
                let p: String = w.chars().take(5).collect();
                assert!(!prefixes.contains(&p), "background word {w:?} collides");
            }
        }
    }
}
