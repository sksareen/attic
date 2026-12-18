//! Builds the small, made-up vault used for the README demo.
//! `cargo run -p attic-store --example demo_vault -- /tmp/attic-demo/vault.db`
//! Every key below is fake.

use attic_core::{Conversation, Message, Role, SourceKind};
use attic_store::Store;

const DAY: i64 = 86_400_000;

fn main() {
    let path = std::env::args().nth(1).expect("usage: demo_vault <vault.db>");
    let mut s = Store::open(&path).expect("open vault");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    use SourceKind::*;
    let convs: &[(SourceKind, i64, &str, &[&str])] = &[
        (Claude, 2, "Choosing SQLite journal mode for a desktop app", &[
            "Should I turn on WAL for the sqlite database in my Tauri app?",
            "Yes. WAL lets readers keep reading while one writer commits, and checkpoints run in the background. Set PRAGMA journal_mode = WAL once and PRAGMA synchronous = NORMAL.",
        ]),
        (Chatgpt, 4, "Postgres query suddenly slow after deploy", &[
            "My dashboard query went from 40 ms to 3 s after yesterday's deploy. Same data.",
            "Run EXPLAIN ANALYZE. A dropped index or a stale planner estimate is the usual cause; ANALYZE the table and check the new migration for a missing index on orders.customer_id.",
        ]),
        (ClaudeCode, 1, "Fix flaky sync test on CI", &[
            "test watch_imports_new_files fails one run in ten on macOS",
            "FSEvents batches events, so the test raced the debounce. I added a 2 s quiet period and a temp dir per test.",
        ]),
        (Codex, 6, "Speed up Rust incremental builds", &[
            "cargo build takes 40 s after every small change",
            "Split the crate, use the mold linker on Linux, and set debug = 1 in the dev profile.",
        ]),
        (Gemini, 9, "Explain React useEffect cleanup", &[
            "Why does my websocket connect twice in dev?",
            "StrictMode mounts, unmounts and mounts again. Return a cleanup that closes the socket.",
        ]),
        (Chatgpt, 12, "Deploy script returns 401 from OpenAI", &[
            "My deploy script fails with 401. I set OPENAI_API_KEY=sk-proj-Fq3kZ8mW2xR7tY1uP0aL5nB9cV4dS6hJ1Xa9f in the env file, what's wrong?",
            "The key may be revoked or from another project. Never paste keys in chats: rotate this one now.",
        ]),
        (Claude, 15, "Terraform: S3 bucket permissions", &[
            "Here is my provider block with access_key = \"AKIAQ3EXAMPLE7DEMOQZ\", why is the bucket policy denied?",
            "The key belongs to a user without s3:PutBucketPolicy. Also move credentials to a profile instead of the .tf file.",
        ]),
        (ClaudeCode, 20, "GitHub Actions release workflow", &[
            "push the tag with GITHUB_TOKEN=ghp_R8kD2mQ9wX4vL7tN1pZ6yB3cF5hJ0sA2gE8u",
            "I created the release. Your token was in the command; consider revoking it.",
        ]),
        (Codex, 31, "Make the release workflow publish binaries", &[
            "use ghp_R8kD2mQ9wX4vL7tN1pZ6yB3cF5hJ0sA2gE8u to upload the assets",
            "Uploaded four tarballs to the v0.3.0 release.",
        ]),
        (Gemini, 40, "Rate limiting an API with Redis", &[
            "token bucket vs sliding window for a public API?",
            "Sliding window log is exact but costs memory; a token bucket in Redis with a Lua script is the common choice.",
        ]),
        (Chatgpt, 55, "Why is my Next.js app slow on first load", &[
            "Lighthouse says 6 s time to interactive",
            "Ship less JavaScript: lazy load the chart library, and check the bundle analyzer for moment.js.",
        ]),
        (Claude, 70, "Naming a local-first notes app", &[
            "need a short name for an offline notes app",
            "Attic, Burrow, Larder, Keep.",
        ]),
    ];
    for (i, (src, ago, title, texts)) in convs.iter().enumerate() {
        let t = now - ago * DAY - (i as i64) * 3_600_000;
        let c = Conversation {
            source: *src,
            external_id: format!("demo-{i}"),
            title: title.to_string(),
            model: None,
            created_at: t,
            updated_at: t,
            messages: texts
                .iter()
                .enumerate()
                .map(|(j, x)| {
                    let mut m = Message::new(if j % 2 == 0 { Role::User } else { Role::Assistant }, *x);
                    m.created_at = Some(t + j as i64 * 60_000);
                    m
                })
                .collect(),
        };
        s.ingest(&c).expect("ingest");
    }
    println!("demo vault: {} conversations", convs.len());
}
