# Changelog

All notable changes to Attic. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Attic uses
[semantic versioning](https://semver.org/) (pre-1.0: minor versions may change the
vault format, always with a migration).

## [Unreleased]

## [0.1.1] - not tagged yet

### Added
- The browser extension pairs itself with `attic sync` the first time it opens:
  nothing to copy and paste. `attic sync pair` reopens pairing for 10 minutes.
- Linux release builds on Ubuntu 24.04 (glibc 2.38 or newer).

## [0.1.0] - 2026-12-17

First public release.

### Added
- Local SQLite vault with keyword search (FTS5) and search by meaning (`~word`)
  using a 34 MB on-device embedding model (`attic model pull`).
- Importers for ChatGPT, Claude and Gemini exports, and for Claude Code, Codex,
  T3 Code and Antigravity history on disk. Re-imports are deduped.
- Secrets are redacted before anything is written. `attic secrets` lists the keys
  you pasted into chats so you know what to rotate.
- `attic sync` daemon and an MV3 browser extension that keep the vault current.
- `attic mcp`, a read-only MCP server for Claude Code, Claude Desktop and Cursor.
- `attic-bench` merge gate on search quality, speed, dedupe and leaked secrets.
- One-line installer with SHA-256 checks.

[Unreleased]: https://github.com/sksareen/attic/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/sksareen/attic/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/sksareen/attic/releases/tag/v0.1.0
