# Attic

[![CI](https://github.com/sksareen/attic/actions/workflows/ci.yml/badge.svg)](https://github.com/sksareen/attic/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/sksareen/attic)](https://github.com/sksareen/attic/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Every AI chat you've ever had, searchable in one place, on your machine.**

Attic pulls your conversations out of ChatGPT, Claude, Gemini, Claude Code, Codex,
T3 Code and Antigravity into one local SQLite vault. Search it by keyword or by
meaning, read any chat in your terminal, and let your own agents query it over MCP.
Nothing leaves your computer.

![attic searching chats and listing leaked keys](docs/demo/demo.gif)

```sh
curl -fsSL https://raw.githubusercontent.com/sksareen/attic/main/install.sh | sh
attic import          # finds Claude Code and Codex history on its own
attic search "sqlite wal"
```

## Why

You've solved the same bug three times, in three different chat apps, and can't
find any of them. Your best prompts and decisions are scattered across browser tabs
and dot-folders. Attic puts them in one place you own, and keeps it current.

## What it does

- **One vault for all your chats.** Imports ChatGPT, Claude and Gemini exports, and
  reads Claude Code, Codex, T3 Code and Antigravity history straight from disk.
  Re-importing is safe: messages are deduped.
- **Search by keyword or by meaning.** Full-text search (SQLite FTS5) in a few
  milliseconds, plus `~word` queries that use a small local embedding model
  (34 MB, runs on your CPU). `from:claude since:2026-01-01 ~flaky tests` works.
- **Find the keys you leaked.** `attic secrets` lists every API key and token you
  ever pasted into a chat, grouped by key, with the chats it appeared in, so you
  know what to rotate. Attic never stores the keys: they are redacted before
  anything is written, and the report only shows a hint like `sk-proj-…Xa9f`.
- **Stays current.** `attic sync` watches your agent folders and Downloads for new
  exports, and a small browser extension sends the chat you have open on ChatGPT,
  Claude or Gemini to the daemon on `127.0.0.1`.
- **Memory for your agents.** `attic mcp` is a read-only MCP server, so Claude
  Code, Claude Desktop or Cursor can search what you discussed before.

## Install

**macOS (Apple silicon) and Linux**

```sh
curl -fsSL https://raw.githubusercontent.com/sksareen/attic/main/install.sh | sh
```

Linux builds need glibc 2.38 or newer (Ubuntu 24.04, Debian 13, Fedora 39). It
downloads the release for your platform, checks its SHA-256, and puts `attic`
in `~/.local/bin` (change with `ATTIC_INSTALL_DIR`).

**From source** (stable Rust)

```sh
cargo install --git https://github.com/sksareen/attic attic-cli
```

## Use it

```sh
attic import                        # Claude Code, Codex, T3 Code, Antigravity history
attic import ~/Downloads/chatgpt-export.zip ~/Downloads/claude-export.zip
attic model pull                    # optional: search by meaning (34 MB, once)

attic search "postgres slow after deploy"
attic search "~my app feels slow" from:chatgpt
attic recent --from code
attic show cl_be170b7d2f            # or --md for clean Markdown
attic secrets                       # keys you pasted into chats
attic stats
```

Every command takes `--json` for scripting.

### Keep it current

```sh
attic sync            # leave running: watches agent folders and ~/Downloads
attic sync pair       # only needed to pair another browser later
```

Load the extension from [`extension/`](extension/README.md) in Chrome, Brave, Edge
or Firefox. The first time `attic sync` runs, the extension pairs itself when you
open it: nothing to copy and paste.

### Give your agents a memory

Claude Code:

```sh
claude mcp add attic -- attic mcp
```

Claude Desktop or Cursor (`mcpServers` in their config):

```json
{ "attic": { "command": "attic", "args": ["mcp"] } }
```

Tools: `search_chats`, `get_conversation`, `list_recent`, `vault_stats`.

## Where your exports come from

| Source | How |
|---|---|
| ChatGPT | Settings → Data controls → Export data. Import the zip. |
| Claude | Settings → Privacy → Export data. Import the zip. |
| Gemini | Google Takeout → My Activity → Gemini Apps. Import the zip. |
| Claude Code | `~/.claude/projects`, found automatically |
| Codex | `~/.codex/sessions`, found automatically |
| T3 Code | `~/.t3/userdata/statev2.sqlite`, found automatically |
| Antigravity | `~/.gemini/antigravity/conversations`, found automatically |

## Privacy

- Attic makes no network calls, except `attic model pull`, which you run yourself.
- API keys, tokens, private keys and other secrets are redacted before anything is
  written to disk or indexed.
- The vault is one SQLite file at `~/.attic/vault.db` (change with `ATTIC_HOME`).
  Delete it and Attic forgets everything.
- The browser extension talks only to `127.0.0.1` and reads only the chat you have open.

## How it's built

Rust, SQLite (FTS5 plus brute-force cosine over int8 `bge-small-en-v1.5`
embeddings via fastembed), and a plain-JS MV3 extension. A benchmark
(`attic-bench`) gates every PR on search quality, speed, dedupe and zero leaked
secrets. See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/](docs/).

## Status

Early. The vault format may change before 1.0, with migrations. Keep your original
exports. What changed in each release is in [CHANGELOG.md](CHANGELOG.md).

## Contributing and security

Bug reports and pull requests are welcome: start with
[CONTRIBUTING.md](CONTRIBUTING.md). Please report security problems privately, as
described in [SECURITY.md](SECURITY.md).

## License

MIT. See [LICENSE](LICENSE).
