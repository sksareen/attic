# Live sync contract

`attic sync` is a foreground daemon (later wrapped by a launchd/systemd unit and the app).
It keeps the vault current from three inputs and owns the vault's only writer while it runs.

## Inputs
1. **Coding-agent folders.** Everything in `attic_import::default_agent_dirs()` (Claude Code
   `~/.claude/projects`, Codex `~/.codex/sessions`). On start: one full pass (dedupe makes it
   idempotent). Then watch recursively; on a change to a `.jsonl` file, wait until it has been
   quiet for 2 s and re-import that one file.
2. **Downloads export watcher.** Watch `~/Downloads` (override with `--downloads DIR`, disable with
   `--no-downloads`), not recursive. A new or changed `.zip` or `.json` is imported only when
   `attic_import::detect` recognises it as ChatGPT, Claude or Gemini, and only once its size has
   been stable for 2 s. Other files are ignored silently. Each file is imported at most once per
   (path, size, mtime), recorded in the vault's `meta` table under `sync.seen:<path>`.
3. **Localhost endpoint for the browser extension.** HTTP/1.1 on `127.0.0.1:47823` only (never
   0.0.0.0; `--port` to change).

All three feed one channel; one thread owns the `Store` and ingests. Redaction and dedupe happen
in `Store::ingest`, as for `attic import`.

## Endpoint
- `GET /v1/health` -> `200 {"ok":true,"version":"0.1.0"}`. No auth (lets the extension show
  "attic is not running" vs "token wrong").
- `POST /v1/conversations` with header `Authorization: Bearer <token>` and a JSON body that is an
  `attic_core::Conversation`:
  ```json
  {"source":"chatgpt","external_id":"<the site's conversation id>","title":"…","model":null,
   "created_at":1765900000000,"updated_at":1765900500000,
   "messages":[{"role":"user","text":"…","created_at":null}]}
  ```
  `source` must be `chatgpt`, `claude` or `gemini`. The extension always sends the whole visible
  conversation; dedupe keeps only new messages. Reply `200 {"conversations":n,"messages":m}`
  (the IngestStats added).
- Errors: `401` missing or wrong token, `403` Origin not `chrome-extension://…` or
  `moz-extension://…`, `413` body over 20 MB, `400` bad JSON (message says which field),
  `404` other paths. CORS: answer `OPTIONS` preflight for extension origins only.
- The token is 32 random bytes hex in `$ATTIC_HOME/sync-token` (mode 0600), created on first run.
  `attic sync token` prints it for pasting into the extension's options page.

## Sync log
Each ingest appends one JSON line to `$ATTIC_HOME/sync.log`:
`{"ts":…,"input":"agent|downloads|extension","source":"claude-code","path_or_id":"…","conversations":0,"messages":3}`.
`attic sync log [-n N] [--follow]` prints it in the prototype's style (`hh:mm  +3 msgs  claude-code  title`).

## Privacy
No outbound requests. The endpoint is loopback-only and token-gated. The extension reads only the
conversation the user has open on chatgpt.com, claude.ai and gemini.google.com, and talks only
to `127.0.0.1`.
