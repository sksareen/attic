# Attic browser extension

Sends the chat you have open on ChatGPT, Claude or Gemini to your local Attic vault through the `attic sync` daemon on `127.0.0.1:47823`. Nothing goes anywhere else. Manifest V3, plain JS, no build step.

## Load it unpacked

**Chrome / Edge / Brave:** open `chrome://extensions`, turn on Developer mode, choose Load unpacked, pick this `extension/` folder. (Chrome may warn that `background.scripts` is ignored. That key is for Firefox and is harmless.)

**Firefox (121+):** open `about:debugging#/runtime/this-firefox`, choose Load Temporary Add-on, pick `extension/manifest.json`. Temporary add-ons vanish on restart. Firefox treats MV3 host permissions as optional, so open the add-on's Permissions tab (`about:addons`) and allow "Access your data for chatgpt.com, claude.ai, gemini.google.com and 127.0.0.1", or nothing will sync.

## Pair it

1. Run `attic sync` in a terminal and leave it running.
2. Open the extension's popup. On the daemon's first run it pairs itself: it asks the daemon for its token over `POST /v1/pair`, which only answers browser extensions (web pages can't send a `chrome-extension://` or `moz-extension://` Origin) and closes after one pair.
3. Pairing another browser later: run `attic sync pair` (open for 10 minutes), then open the popup there.

Manual fallback: `attic sync token`, then paste it under Settings and token.

The popup then shows running, not running, or token wrong, how many chats synced today, per-site toggles and "Sync this chat now".

## What it reads

Only the DOM of the conversation you have open on the three sites: its id (from the URL), the title, and each message's role and text, with code blocks and lists turned into Markdown. It sends the whole visible conversation about 3 seconds after the page stops changing (and not while a reply is streaming); the daemon dedupes. It does not call the sites' private APIs, read cookies, or read other tabs. If the daemon is down, up to 50 chats (newest version per chat, about 4 MB) wait in `storage.local` and retry every minute.

## Permissions

- `host_permissions` for `https://chatgpt.com/*`, `https://claude.ai/*`, `https://gemini.google.com/*`: lets the content scripts read the open chat. Nothing else is matched.
- `http://127.0.0.1/*`: lets the service worker call the daemon (Chrome match patterns ignore the port). The host is hardcoded; only the port can be changed in Settings.
- `storage`: keeps the token, per-site toggles, retry queue and counters in `storage.local`.
- `alarms`: wakes the service worker every minute to retry queued chats.

There is no `tabs`, `cookies`, `activeTab` or `scripting` permission.

## Layout and selectors

`src/adapters/{chatgpt,claude,gemini}.js` each have one `SELECTORS` object at the top. When a site changes, fix that object. `src/convert.js` does DOM to Markdown, `src/queue.js` sends and retries (no browser globals, so it is unit tested), `src/background.js` is the worker.

## Tests

`npm install && npm test` (Node 22, jsdom). Fixtures in `test/fixtures/` are hand-written imitations of current markup, not captures; check them against the live sites occasionally.
