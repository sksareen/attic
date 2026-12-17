//! Search-by-meaning check: hand-written conversations and paraphrased
//! queries that share no content words, planted among synthetic background
//! conversations. Keyword search cannot find them; a real embedding model
//! should. The hash stand-in is reported alongside as the floor.

use std::collections::HashSet;
use std::time::Instant;

use anyhow::Result;
use attic_core::{Conversation, Message, Role, SourceKind};
use attic_store::{Embedder, Query, Store};
use serde::Serialize;

use crate::corpus::generate;
use crate::eval::{ingest_all, ndcg_at_k, recall_at_k, TempDir};

/// (conversation title, user message, assistant reply, paraphrased query).
/// Queries avoid every content word of their conversation (checked by a test).
pub const CASES: &[(&str, &str, &str, &str)] = &[
    (
        "Sourdough came out flat",
        "My sourdough loaf barely rose and the crumb is dense.",
        "Your starter is probably weak. Feed it twice a day until it doubles within six hours.",
        "bread dough not rising in the oven",
    ),
    (
        "Toddler won't sleep",
        "Our two year old keeps waking up at 3am screaming.",
        "Night waking at that age is common. Keep a consistent bedtime routine and avoid screens before bed.",
        "kid wakes up crying in the dark",
    ),
    (
        "Kubernetes pod crash loop",
        "My pod is stuck in CrashLoopBackOff after the deploy.",
        "Check the container logs from the previous run and the liveness probe settings.",
        "service keeps rebooting on the cluster",
    ),
    (
        "Quitting my job",
        "I'm thinking about resigning to start a company.",
        "Save twelve months of runway first and test the idea on weekends.",
        "leaving employment to found a business",
    ),
    (
        "Knee pain when running",
        "My knee hurts after jogging more than five kilometers.",
        "That pattern often points to IT band tightness. Foam roll and cut mileage for a week.",
        "joint aches after a long run",
    ),
    (
        "Tax deduction for home office",
        "Can I deduct part of my rent since I work from home?",
        "If the room is used exclusively for business you can claim a proportional share.",
        "write off apartment costs as a remote worker",
    ),
    (
        "Rust borrow checker fight",
        "The compiler says I cannot borrow self as mutable more than once.",
        "Split the struct into separate fields or scope the first reference so it ends earlier.",
        "ownership error about aliasing in my program",
    ),
    (
        "Planning Kyoto trip",
        "What temples should we see in Kyoto in April?",
        "Fushimi Inari early in the morning, then Kiyomizu-dera; cherry blossoms peak early April.",
        "shrines worth visiting in japan during spring",
    ),
    (
        "Cat throwing up",
        "My cat vomits right after eating every day.",
        "Eating too fast is a common cause. Try a slow feeder bowl, and see a vet if it continues.",
        "pet keeps puking its food",
    ),
    (
        "Negotiating salary offer",
        "They offered 140k, should I ask for more?",
        "Counter with a specific number backed by market data and mention competing interviews.",
        "getting a higher pay package from a recruiter",
    ),
    (
        "Basement smells musty",
        "There's a damp mildew odor downstairs after rain.",
        "Run a dehumidifier, check the gutters, and look for water seeping through the foundation.",
        "wet moldy scent in the cellar",
    ),
    (
        "Postgres query slow",
        "A SELECT with a join takes 20 seconds on a large table.",
        "Run EXPLAIN ANALYZE; you are likely missing an index on the join column.",
        "database lookup is sluggish, need faster reads",
    ),
    (
        "Learning guitar chords",
        "My fingers hurt pressing the strings for a barre F.",
        "Calluses take a few weeks. Practice in short sessions and press close to the fret.",
        "digits sore while rehearsing on an instrument",
    ),
    (
        "Wedding speech ideas",
        "I'm the best man and need a toast that isn't cringe.",
        "Open with a short story about the groom, thank the hosts, and keep it under three minutes.",
        "what to say when giving remarks at my friend's marriage",
    ),
    (
        "React state not updating",
        "I call setCount but the component shows the old value.",
        "State updates are asynchronous; use the functional form or read it in an effect.",
        "frontend tally displays outdated number after click",
    ),
    (
        "Car battery dead",
        "The engine won't turn over and the dashboard lights are dim.",
        "Jump start it, then have the alternator tested; the battery may be over five years old.",
        "vehicle fails to ignite in the morning",
    ),
    (
        "Anxiety before presentations",
        "My heart races and my hands shake before I speak to the team.",
        "Slow breathing for two minutes and rehearsing the opening line help a lot.",
        "nervous about public talks at work",
    ),
    (
        "Composting in an apartment",
        "Can I compost food scraps without a yard?",
        "A small worm bin under the sink works and does not smell if you balance greens and browns.",
        "recycle kitchen waste indoors",
    ),
    (
        "Git merge conflict",
        "I get conflict markers after pulling main into my branch.",
        "Edit the files to keep the right lines, stage them, then commit to finish.",
        "resolving clashes when combining code histories",
    ),
    (
        "Houseplant leaves yellow",
        "My monstera has yellowing leaves and soggy soil.",
        "That is overwatering. Let the top few centimeters dry out between waterings.",
        "indoor greenery turning pale from too much moisture",
    ),
    (
        "Bitcoin tax reporting",
        "Do I owe anything when I swap one crypto for another?",
        "Yes, each swap is a taxable disposal at fair market value in most countries.",
        "capital gains on trading digital coins",
    ),
    (
        "Dog pulls on leash",
        "Walking my labrador is exhausting because he drags me.",
        "Stop moving whenever the line goes tight and reward him for staying by your side.",
        "puppy tugs constantly during walks",
    ),
    (
        "Docker image too big",
        "Our container image is 2GB and takes forever to push.",
        "Use a multi-stage build and a slim base, and clean the package cache in the same layer.",
        "shrink the size of an artifact for deployment",
    ),
    (
        "Insomnia after coffee",
        "I can't fall asleep if I have an espresso after lunch.",
        "Caffeine has a half-life of about five hours; stop by noon.",
        "trouble dozing off because of stimulating beverages",
    ),
    (
        "Moving to Berlin",
        "How do I register my address after relocating to Germany?",
        "Book an Anmeldung appointment at the Bürgeramt within two weeks of moving in.",
        "paperwork for a new residence abroad in europe",
    ),
    (
        "Python package conflict",
        "pip says numpy version conflicts with pandas.",
        "Create a fresh virtual environment and pin compatible versions in requirements.",
        "library dependency clash in my project",
    ),
    (
        "Baby food introduction",
        "When can my infant start eating solids?",
        "Around six months, starting with iron-rich purees, one new item every few days.",
        "feeding a newborn their first meals",
    ),
    (
        "Mortgage refinance",
        "Rates dropped a point, is it worth refinancing our home loan?",
        "Compare closing costs against monthly savings to find the break-even month.",
        "lowering interest on the house payment",
    ),
    (
        "Bike chain slipping",
        "My bicycle chain skips gears when I pedal hard.",
        "The derailleur likely needs indexing, or the chain is stretched and worn.",
        "cycling drivetrain jumps under load",
    ),
    (
        "Burnout at work",
        "I feel exhausted and cynical about my job every Monday.",
        "Talk to your manager about workload and protect real time off.",
        "emotionally drained by my career",
    ),
    (
        "SSL certificate expired",
        "Browsers show a security warning on our website today.",
        "The TLS cert lapsed; renew it with certbot and set up automatic renewal.",
        "https site warns visitors it is unsafe",
    ),
    (
        "Learning Spanish fast",
        "What's the quickest way to become conversational in Spanish?",
        "Daily conversation practice with a tutor beats apps; aim for thirty minutes.",
        "speak a foreign language fluently soon",
    ),
    (
        "Roof leaking",
        "Water drips from the ceiling in the attic when it storms.",
        "Look for cracked shingles or failed flashing around the chimney.",
        "rain coming through the top of the house",
    ),
    (
        "Interview system design",
        "How should I approach designing a URL shortener in an interview?",
        "Clarify scale, then cover hashing, storage, caching and redirects.",
        "prep for an architecture whiteboard question",
    ),
    (
        "Grief after losing dad",
        "My father passed last month and I can't focus.",
        "Grief comes in waves. Be gentle with yourself and consider a support group.",
        "coping with a parent's death",
    ),
    (
        "Excel VLOOKUP returns N/A",
        "My lookup formula fails even though the value exists.",
        "Trailing spaces or numbers stored as text are the usual culprits; try TRIM.",
        "spreadsheet function cannot find matching cell",
    ),
    (
        "Running out of phone storage",
        "My iPhone says storage is almost full.",
        "Offload unused apps and move photos to cloud backup.",
        "mobile device has no space left",
    ),
    (
        "Sunburn relief",
        "I got badly burned at the beach yesterday.",
        "Cool compresses, aloe, ibuprofen and lots of water; avoid more sun.",
        "skin red and painful from too much sun exposure",
    ),
    (
        "Memory leak in Node",
        "Our server's RAM grows until it gets OOM killed.",
        "Take heap snapshots a few minutes apart and compare retained objects.",
        "backend process footprint keeps climbing over time",
    ),
    (
        "Choosing a laptop for college",
        "Which notebook is best for a computer science student?",
        "Get 16GB of RAM, a good keyboard and long battery life; any modern CPU is fine.",
        "buying a machine for university studies",
    ),
];

const STOP: &[&str] = &[
    "about", "after", "again", "from", "have", "into", "more", "much", "need", "only", "over", "that",
    "than", "them", "then", "they", "this", "what", "when", "with", "your", "keeps", "every", "first",
    "there",
];

/// Lower-cased content words (4+ letters, not stopwords).
pub fn content_words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_lowercase())
        .filter(|w| w.len() >= 4 && !STOP.contains(&w.as_str()))
        .collect()
}

pub fn conversations() -> Vec<Conversation> {
    CASES
        .iter()
        .enumerate()
        .map(|(i, (title, user, assistant, _))| {
            let t = 1_790_000_000_000 + i as i64 * 3_600_000;
            Conversation {
                source: SourceKind::Fixture,
                external_id: format!("semantic-{i:02}"),
                title: title.to_string(),
                model: None,
                created_at: t,
                updated_at: t + 60_000,
                messages: vec![
                    Message {
                        role: Role::User,
                        text: user.to_string(),
                        created_at: Some(t),
                    },
                    Message {
                        role: Role::Assistant,
                        text: assistant.to_string(),
                        created_at: Some(t + 60_000),
                    },
                ],
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct SemanticResult {
    pub embedder: String,
    pub background: usize,
    pub queries: usize,
    pub ndcg10_kw: f64,
    pub ndcg10_hyb: f64,
    pub recall10_hyb: f64,
    pub embed_s: f64,
    pub hyb_p50_ms: f64,
}

impl SemanticResult {
    pub fn line(&self) -> String {
        format!(
            "semantic embedder={} background={} queries={} ndcg10_kw={:.4} ndcg10_hyb={:.4} recall10_hyb={:.4} embed_s={:.1} hyb_p50_ms={:.2}",
            self.embedder,
            self.background,
            self.queries,
            self.ndcg10_kw,
            self.ndcg10_hyb,
            self.recall10_hyb,
            self.embed_s,
            self.hyb_p50_ms
        )
    }
}

/// Plant [`CASES`] among `background` synthetic conversations and measure
/// keyword and hybrid retrieval with `embedder`.
pub fn run(embedder: Box<dyn Embedder>, background: usize, seed: u64) -> Result<SemanticResult> {
    let name = embedder.name().to_string();
    let dir = TempDir::new("semantic")?;
    let mut store = Store::open(dir.path().join("vault.db"))?;
    let mut corpus = generate(background.max(30), seed);
    corpus.conversations.extend(conversations());
    ingest_all(&mut store, &corpus)?;
    let mut store = store.with_embedder(embedder);
    let t = Instant::now();
    store.embed_missing()?;
    let embed_s = t.elapsed().as_secs_f64();

    let expected: Vec<String> = {
        let mut st = store
            .connection()
            .prepare("SELECT short_id FROM conversations WHERE external_id = ?1")?;
        (0..CASES.len())
            .map(|i| st.query_row([format!("semantic-{i:02}")], |r| r.get(0)))
            .collect::<Result<_, _>>()?
    };
    let (mut nk, mut nh, mut rh) = (0.0, 0.0, 0.0);
    let mut ms = Vec::new();
    for ((_, _, _, q), exp) in CASES.iter().zip(&expected) {
        let rel: HashSet<String> = [exp.clone()].into();
        let mut kw = Query::new(q.to_string());
        kw.limit = 10;
        let mut hy = kw.clone();
        hy.semantic = true;
        let ids = |hits: Vec<attic_store::Hit>| hits.into_iter().map(|h| h.short_id).collect::<Vec<_>>();
        let k = ids(store.search(&kw)?);
        let t = Instant::now();
        let h = ids(store.search(&hy)?);
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
        nk += ndcg_at_k(&k, &rel, 10);
        nh += ndcg_at_k(&h, &rel, 10);
        rh += recall_at_k(&h, &rel, 10);
    }
    ms.sort_by(|a, b| a.total_cmp(b));
    let n = CASES.len() as f64;
    let r4 = |x: f64| (x * 1e4).round() / 1e4;
    Ok(SemanticResult {
        embedder: name,
        background: background.max(30),
        queries: CASES.len(),
        ndcg10_kw: r4(nk / n),
        ndcg10_hyb: r4(nh / n),
        recall10_hyb: r4(rh / n),
        embed_s: (embed_s * 10.0).round() / 10.0,
        hyb_p50_ms: (crate::eval::percentile(&ms, 0.5) * 100.0).round() / 100.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use attic_store::HashEmbedder;

    #[test]
    fn queries_share_no_content_word_prefix_with_their_conversation() {
        for (title, user, assistant, q) in CASES {
            let doc: HashSet<String> = content_words(&format!("{title} {user} {assistant}"))
                .into_iter()
                .map(|w| w.chars().take(5).collect())
                .collect();
            for w in content_words(q) {
                let p: String = w.chars().take(5).collect();
                assert!(!doc.contains(&p), "query {q:?} shares {w:?} with {title:?}");
            }
        }
    }

    #[test]
    fn hash_embedder_runs_and_keyword_mostly_misses() {
        let r = run(Box::new(HashEmbedder::default()), 200, 7).unwrap();
        assert_eq!(r.queries, CASES.len());
        assert!(r.ndcg10_kw < 0.2, "{}", r.line());
    }
}
