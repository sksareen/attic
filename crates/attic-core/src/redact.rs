//! Secret redaction. Runs on every message before it is written, so a pasted
//! API key never reaches the database or the search index.

use once_cell::sync::Lazy;
use regex::Regex;

pub const PLACEHOLDER: &str = "[REDACTED]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redaction {
    pub text: String,
    pub count: usize,
}

static RULES: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        // OpenAI / Anthropic style keys
        r"\bsk-(?:ant-|proj-)?[A-Za-z0-9_\-]{20,}",
        // GitHub tokens
        r"\bgh[pousr]_[A-Za-z0-9]{30,}",
        r"\bgithub_pat_[A-Za-z0-9_]{40,}",
        // AWS access key ids
        r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b",
        // Google API keys
        r"\bAIza[0-9A-Za-z_\-]{35}",
        // Slack tokens
        r"\bxox[abposr]-[A-Za-z0-9\-]{10,}",
        // Stripe live keys
        r"\b[rs]k_live_[A-Za-z0-9]{20,}",
        // Private key blocks
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----",
        // JWTs
        r"\beyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}",
    ]
    .iter()
    .map(|r| Regex::new(r).expect("valid redaction regex"))
    .collect()
});

static LONG_TOKEN: Lazy<Regex> = Lazy::new(|| Regex::new(r"[A-Za-z0-9_\-+/=]{32,}").unwrap());

/// Shannon entropy in bits per character.
fn entropy(s: &str) -> f64 {
    let mut counts = [0usize; 256];
    for b in s.bytes() {
        counts[b as usize] += 1;
    }
    let n = s.len() as f64;
    counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

/// A long token that looks random: mixed classes and high entropy. Plain
/// hex hashes (git SHAs, sha256) are left alone because they are common in
/// coding conversations and not secrets.
fn looks_like_secret(tok: &str) -> bool {
    // File paths and URLs (`/Users/me/Projects/MyApp2/src/…`) are long, mixed-case and
    // high-entropy as a whole but are not secrets. Judge each `/`-separated segment
    // instead: a base64 secret still has a long random run between its slashes.
    if tok.contains('/') {
        return tok
            .split('/')
            .any(|seg| seg.len() >= 24 && looks_like_secret(seg));
    }
    // Ids from chat tools and agent logs (`cmsg_01F5…`, `toolu_01…`, `session_…`) are long
    // and random but not secrets. Real keys with known shapes are caught by RULES first.
    const ID_PREFIXES: [&str; 14] = [
        "cmsg_",
        "session_",
        "msg_",
        "toolu_",
        "srvtoolu_",
        "req_",
        "run_",
        "thread_",
        "file_",
        "evt_",
        "call_",
        "chatcmpl-",
        "resp_",
        "conv_",
    ];
    if ID_PREFIXES.iter().any(|p| tok.starts_with(p)) {
        return false;
    }
    // Dash- or underscore-joined words (`-Users-me-Projects-MyApp2`, uuids) are names, not
    // keys: a secret has at least one long random run.
    if tok.split(['-', '_']).all(|piece| piece.len() < 16) {
        return false;
    }
    if tok.chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    if tok
        .chars()
        .all(|c| c.is_ascii_alphabetic() || c == '_' || c == '-')
    {
        return false;
    }
    let has_upper = tok.chars().any(|c| c.is_ascii_uppercase());
    let has_lower = tok.chars().any(|c| c.is_ascii_lowercase());
    let has_digit = tok.chars().any(|c| c.is_ascii_digit());
    has_upper && has_lower && has_digit && entropy(tok) >= 4.2 && switches_class_often(tok)
}

/// Random tokens switch between upper, lower and digit every couple of characters;
/// CamelCase names (`SubtextOverlayPrototype2`) switch rarely.
fn switches_class_often(tok: &str) -> bool {
    let class = |c: char| {
        if c.is_ascii_uppercase() {
            0
        } else if c.is_ascii_lowercase() {
            1
        } else if c.is_ascii_digit() {
            2
        } else {
            3
        }
    };
    let cs: Vec<u8> = tok.chars().map(class).collect();
    let switches = cs.windows(2).filter(|w| w[0] != w[1]).count();
    switches * 100 >= cs.len() * 35
}

pub fn redact(input: &str) -> Redaction {
    let mut text = input.to_string();
    let mut count = 0;
    for re in RULES.iter() {
        let n = re.find_iter(&text).count();
        if n > 0 {
            count += n;
            text = re.replace_all(&text, PLACEHOLDER).into_owned();
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in LONG_TOKEN.find_iter(&text) {
        let tok = m.as_str();
        if !looks_like_secret(tok) {
            continue;
        }
        out.push_str(&text[last..m.start()]);
        if tok.contains('/') {
            // In a path or URL, hide only the random segment(s): keep the host and the
            // readable parts (`docs.google.com/document/d/[REDACTED]/edit`).
            let segs: Vec<&str> = tok
                .split('/')
                .map(|seg| {
                    if seg.len() >= 24 && looks_like_secret(seg) {
                        PLACEHOLDER
                    } else {
                        seg
                    }
                })
                .collect();
            // Several random segments means the slashes are part of the secret (base64),
            // not a path: one placeholder reads better than `[REDACTED]/[REDACTED]/…`.
            if segs.iter().filter(|s| **s == PLACEHOLDER).count() > 1 {
                out.push_str(PLACEHOLDER);
            } else {
                out.push_str(&segs.join("/"));
            }
            count += 1;
        } else {
            out.push_str(PLACEHOLDER);
            count += 1;
        }
        last = m.end();
    }
    out.push_str(&text[last..]);
    Redaction { text: out, count }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_known_prefixes() {
        let cases = [
            "key sk-proj-abcdefghijklmnopqrstuvwxyz123456 done",
            "token ghp_abcdefghijklmnopqrstuvwxyz0123456789AB here",
            "aws AKIAIOSFODNN7EXAMPLE end",
            "google AIzaSyA1234567890abcdefghijklmnopqrstuv x",
        ];
        for c in cases {
            let r = redact(c);
            assert_eq!(r.count, 1, "{c} -> {}", r.text);
            assert!(r.text.contains(PLACEHOLDER));
        }
    }

    #[test]
    fn keeps_ordinary_text_and_hashes() {
        let s =
            "commit 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08 fixed the FTS5 trigger";
        let r = redact(s);
        assert_eq!(r.count, 0);
        assert_eq!(r.text, s);
        let prose = "Use bm25() with column weights so title matches rank higher.";
        assert_eq!(redact(prose).count, 0);
    }

    #[test]
    fn catches_high_entropy_tokens() {
        let r = redact("password is Zq8Lm3Xv9Tr2Kp7Wn4Bc6Hd1Fg5Js0Ya here");
        assert_eq!(r.count, 1, "{}", r.text);
    }

    #[test]
    fn redacts_private_key_block() {
        let s = "-----BEGIN RSA PRIVATE KEY-----\nMIIEow\n-----END RSA PRIVATE KEY-----";
        assert_eq!(redact(s).text, PLACEHOLDER);
    }

    #[test]
    fn paths_are_not_secrets() {
        for p in [
            "see file:///Users/vas/Projects/SubtextOverlay2/src-tauri/src/AudioCaptureBridge.rs here",
            "/home/sam/proj/attic/crates/attic-import/tests/fixtures/ClaudeCode7/Session.jsonl",
            "https://github.com/sksareen/attic/blob/main/crates/attic-store/src/Store2Engine.rs",
        ] {
            let r = redact(p);
            assert_eq!(r.count, 0, "{p} -> {}", r.text);
        }
        for t in [
            "link file:///Users/savarsareen/.claude/projects/-Users-savarsareen-Projects-Subtext2/1f0e2d3c-4b5a-6978-8a9b-0c1d2e3f4a5b.jsonl",
            "<cited id=\"cmsg_01F5UvXjNGnVcm5t1QApWrjvDZNGExNqXAojAFCWbXsxui\">",
            "session_012dQkKTEZvzTaHcQgVMUPYZ and toolu_01AbCdEfGhIjKlMnOpQrStUv",
        ] {
            let r = redact(t);
            assert_eq!(r.count, 0, "{t} -> {}", r.text);
        }
        let r = redact("key: MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA/uR3kP9xQ2mL7vT4sW8yZ1nB6cD0fG5hJ3kL9mN2pQ4rS7tU/aB3xY9zK2mP4qR7sT1vW3yZ5bN8cD0fGhJkLmNp end");
        assert_eq!(r.text, "key: [REDACTED] end");
        // A base64 secret with slashes in it is still caught.
        let r = redact("secret Zm9vYmFyQmF6UXV4MTIzNDU2Nzg5MEFCQ0RFRg/9xK2mP4qR7sT1vW3yZ5bN8cD0fG== end");
        assert_eq!(r.count, 1, "{}", r.text);
    }

    #[test]
    fn urls_keep_host_and_readable_path() {
        let r =
            redact("open https://docs.google.com/document/d/1AbCdEfGh2IjKlMnO3pQrStU4vWxYz5aBcD/edit now");
        assert_eq!(
            r.text,
            "open https://docs.google.com/document/d/[REDACTED]/edit now"
        );
        assert_eq!(r.count, 1);
        for t in [
            "~/.claude/projects/-Users-savarsareen-Projects-oss/1f0e2d3c-4b5a-6978-8a9b-0c1d2e3f4a5b.jsonl",
            "cat ~/.codex/sessions/2026/12/17/rollout-2026-12-17T01-02-03-1f0e2d3c-4b5a-6978-8a9b-0c1d2e3f4a5b.jsonl",
            "~/.claude/projects/-Users-savarsareen-Documents-GitHub-SubtextOverlayPrototype2/memory/MEMORY.md",
        ] {
            let r = redact(t);
            assert_eq!(r.count, 0, "{t} -> {}", r.text);
        }
    }
}
