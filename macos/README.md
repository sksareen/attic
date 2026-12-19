# Attic menu bar app (macOS)

A small SwiftUI menu bar app for Attic, built like the Shakti menu bar app.

- **Menu bar:** an archive box. Filled while sync runs; a badge style when a coding-agent chat is waiting on you. Right-click to choose what it shows next to the icon (chats that need you, chats saved today, all chats, or nothing), pause or start sync, import now, or quit.
- **Panel (left-click):**
  - Header: "Keeping your chats" / "2 chats need you" / "Sync is paused", with chat count and how many were saved today.
  - Search every chat as you type (`~word` searches by meaning). Click a result to open it as Markdown.
  - **Work** (`attic work`): what you and your agents are on, by project. Needs you, working, and a folded "For review" list. Click to jump back into the chat (Claude app, Terminal, T3 Code…).
  - **Keys pasted into your chats** (`attic secrets`), only when there are some.
  - Recent chats, what's in your vault by source, and the last sync activity.
  - Footer: Import now, settings (keep sync running, menu bar label, open at login, open vault folder), Quit.
- **Runs sync for you:** if `attic sync` isn't already running, the app starts it and keeps it running, so you don't need a Terminal window. If you started it in Terminal, the app leaves it alone.

Nothing leaves your Mac: the app only runs the `attic` CLI and reads `~/.attic/sync.log`.

## Build

Needs macOS 13+, Xcode command line tools, and `attic` installed (`~/.cargo/bin`, `~/.local/bin` or Homebrew).

```bash
./macos/build.sh        # builds ~/Applications/Attic.app and opens it
```

If `attic` lives elsewhere: `defaults write dev.attic.menubar atticPath /path/to/attic`.
