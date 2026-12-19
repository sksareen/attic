import AppKit
import SwiftUI

// Layout follows the Shakti panel: pinned header, a search field, a scrolling
// middle capped to fit the screen, pinned footer. Spacing on an 8pt grid.

struct PanelView: View {
    @EnvironmentObject var store: AtticStore
    @State private var contentHeight: CGFloat = 120

    var body: some View {
        VStack(spacing: 0) {
            HeaderView()
                .padding(.horizontal, 16)
                .padding(.top, 16)
                .padding(.bottom, 12)
            SearchField()
                .padding(.horizontal, 16)
                .padding(.bottom, 12)
            Divider()
            ScrollView(.vertical, showsIndicators: true) {
                content
                    .padding(16)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(
                        GeometryReader { g in
                            Color.clear.preference(key: ContentHeightKey.self, value: g.size.height)
                        }
                    )
            }
            .frame(height: min(max(contentHeight, 40), maxScrollHeight))
            .onPreferenceChange(ContentHeightKey.self) { contentHeight = $0 }
            Divider()
            FooterView()
                .padding(.horizontal, 16)
                .padding(.vertical, 8)
        }
        .frame(width: 380)
        .background(Color(nsColor: .windowBackgroundColor))
        .tint(Theme.accent)
    }

    private var maxScrollHeight: CGFloat {
        let screen = NSScreen.main?.visibleFrame.height ?? 800
        return max(160, min(440, screen - 260))
    }

    @ViewBuilder private var content: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let err = store.error {
                ErrorBanner(message: err)
            }
            if !store.query.trimmingCharacters(in: .whitespaces).isEmpty {
                SearchResults()
            } else if store.stats == nil && store.error == nil {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Opening your vault…").font(.system(size: 13)).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, minHeight: 96)
            } else {
                if let w = store.work, w.counts.stopped + w.counts.working + w.counts.review > 0 {
                    WorkSection(board: w)
                }
                if !store.secrets.isEmpty { SecretsCard(secrets: store.secrets) }
                RecentSection(chats: store.recent)
                if let s = store.stats { SourcesCard(stats: s) }
                SyncActivity(lines: Array(store.log.suffix(5).reversed()))
            }
        }
    }
}

private struct ContentHeightKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

// ─── Header ─────────────────────────────────────────────────────────────────

struct HeaderView: View {
    @EnvironmentObject var store: AtticStore
    @EnvironmentObject var daemon: SyncDaemon

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            ZStack {
                Circle().fill(tone.opacity(0.14)).frame(width: 32, height: 32)
                Image(systemName: daemon.state == .missing ? "archivebox" : "archivebox.fill")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(tone)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(headline).font(.system(size: 14, weight: .semibold))
                Text(subline).font(.system(size: 11)).foregroundStyle(.secondary)
            }
            Spacer(minLength: 8)
            if daemon.state == .stopped {
                Button("Start sync") {
                    UserDefaults.standard.set(true, forKey: "keepSync")
                    Task { await daemon.start(); await store.refresh() }
                }
                .controlSize(.small)
            }
            Button {
                Task { await store.refresh() }
            } label: {
                if store.refreshing {
                    ProgressView().controlSize(.small).frame(width: 16, height: 16)
                } else {
                    Image(systemName: "arrow.clockwise")
                        .font(.system(size: 13, weight: .medium))
                        .frame(width: 16, height: 16)
                }
            }
            .buttonStyle(.borderless)
            .foregroundStyle(.secondary)
            .help("Refresh")
            .disabled(store.refreshing)
        }
    }

    private var tone: Color {
        switch daemon.state {
        case .running: return (store.work?.counts.stopped ?? 0) > 0 ? Theme.stop : Theme.ok
        case .stopped: return Theme.warn
        case .missing: return .secondary
        }
    }

    private var headline: String {
        switch daemon.state {
        case .missing: return "Attic isn't installed"
        case .stopped: return "Sync is paused"
        case .running:
            let n = store.work?.counts.stopped ?? 0
            if n > 0 { return n == 1 ? "1 chat needs you" : "\(n) chats need you" }
            return "Keeping your chats"
        }
    }

    private var subline: String {
        if daemon.state == .missing { return "Install it, then reopen this panel" }
        guard let s = store.stats else { return "Your AI chats, on this Mac" }
        var parts = [Fmt.count(s.conversations, "chat", "chats")]
        let today = store.savedToday
        if today > 0 { parts.append("\(today) saved today") }
        if case .running(ours: false) = daemon.state { parts.append("sync running in Terminal") }
        return parts.joined(separator: " · ")
    }
}

// ─── Search ─────────────────────────────────────────────────────────────────

struct SearchField: View {
    @EnvironmentObject var store: AtticStore
    @State private var text = ""
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").font(.system(size: 12)).foregroundStyle(.secondary)
            TextField("Search every chat  (try ~idea for meaning)", text: $text)
                .textFieldStyle(.plain)
                .font(.system(size: 13))
                .focused($focused)
                .onChange(of: text) { store.search($0) }
                .onSubmit { store.search(text) }
            if store.searching {
                ProgressView().controlSize(.small)
            } else if !text.isEmpty {
                Button { text = "" } label: {
                    Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                }
                .buttonStyle(.borderless)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Theme.card))
        .onAppear { focused = true }
    }
}

struct SearchResults: View {
    @EnvironmentObject var store: AtticStore

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let r = store.results {
                SectionLabel(title: r.count == 1 ? "1 match" : "\(r.count) matches", icon: "magnifyingglass")
                if r.hits.isEmpty {
                    Text("Nothing found. Try fewer words, or ~word to search by meaning.")
                        .font(.system(size: 12)).foregroundStyle(.secondary)
                }
                ForEach(r.hits) { h in
                    ChatRow(source: h.source, title: h.title, detail: Fmt.plain(h.snippet),
                            trailing: Fmt.when(h.date)) { store.open(id: h.id) }
                }
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Searching…").font(.system(size: 12)).foregroundStyle(.secondary)
                }
            }
        }
    }
}

// ─── Work: what you and your agents are doing ───────────────────────────────

struct WorkSection: View {
    @EnvironmentObject var store: AtticStore
    let board: WorkBoard
    @AppStorage(Folds.key) private var folds = ""

    private var open: [(String, WorkItem)] {
        board.projects.flatMap { p in p.items.map { (p.name, $0) } }
    }

    /// "For review" starts folded; opening it is remembered.
    private var showReview: Bool { Folds.isFolded(folds, "section:review-open") }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            FoldHeader(title: "Work", icon: "hammer", id: "section:work") {
                if let now = board.now_on {
                    Text("You're on \(now)").font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            if !Folds.isFolded(folds, "section:work") {
            HStack(spacing: 6) {
                CountChip(n: board.counts.stopped, label: "need you", color: Theme.stop)
                CountChip(n: board.counts.working, label: "working", color: Theme.color(.working))
                CountChip(n: board.counts.review, label: "for review", color: Theme.ok)
            }
            VStack(spacing: 10) {
                ForEach(byApp(open.filter { $0.1.status == .stopped || $0.1.status == .working }), id: \.0) { app, rows in
                    AppGroup(app: app, rows: rows)
                }
            }
            let review = open.filter { $0.1.status == .review }
            if !review.isEmpty {
                Button {
                    withAnimation(.easeOut(duration: 0.15)) { folds = Folds.toggled(folds, "section:review-open") }
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "chevron.right")
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(.secondary)
                            .rotationEffect(.degrees(showReview ? 90 : 0))
                        Text("For review").font(.system(size: 12, weight: .semibold))
                        Text("\(review.count)")
                            .font(.system(size: 11, weight: .medium)).monospacedDigit()
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 6).padding(.vertical, 1)
                            .background(Capsule().fill(Color.primary.opacity(0.07)))
                        Spacer(minLength: 0)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                if showReview {
                    VStack(spacing: 10) {
                        ForEach(byApp(Array(review.prefix(20))), id: \.0) { app, rows in
                            AppGroup(app: app, rows: rows, scope: "review")
                        }
                    }
                }
            }
            }
        }
    }
}

/// Group (project, item) pairs by the app the chat lives in: the app with
/// the most chats waiting on you first, then the most recently active.
func byApp(_ rows: [(String, WorkItem)]) -> [(String, [(String, WorkItem)])] {
    let groups = Dictionary(grouping: rows) { $0.1.place.isEmpty ? "Other" : $0.1.place }
    return groups.map { ($0.key, $0.value.sorted { a, b in
        a.1.status == b.1.status ? a.1.age_seconds < b.1.age_seconds : a.1.status == .stopped
    }) }
    .sorted { a, b in
        let sa = a.1.filter { $0.1.status == .stopped }.count, sb = b.1.filter { $0.1.status == .stopped }.count
        if sa != sb { return sa > sb }
        return (a.1.first?.1.age_seconds ?? .max) < (b.1.first?.1.age_seconds ?? .max)
    }
}

/// One app's chats in their own card, headed by the app's real icon and name.
struct AppGroup: View {
    @EnvironmentObject var store: AtticStore
    let app: String
    let rows: [(String, WorkItem)]
    var scope = "active"
    @AppStorage(Folds.key) private var folds = ""

    private var foldID: String { "app:\(scope):\(app)" }
    private var folded: Bool { Folds.isFolded(folds, foldID) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.easeOut(duration: 0.15)) { folds = Folds.toggled(folds, foldID) }
            } label: {
            HStack(spacing: 8) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 8, weight: .bold))
                    .rotationEffect(.degrees(folded ? 0 : 90))
                    .foregroundStyle(.secondary)
                AppLogo(app: app, size: 20)
                Text(app).font(.system(size: 13, weight: .semibold))
                Spacer(minLength: 0)
                let waiting = rows.filter { $0.1.status == .stopped }.count
                if waiting > 0 {
                    Text("\(waiting) need you")
                        .font(.system(size: 11, weight: .medium)).monospacedDigit()
                        .foregroundStyle(Theme.stop)
                        .padding(.horizontal, 7).padding(.vertical, 2)
                        .background(Capsule().fill(Theme.stop.opacity(0.12)))
                }
                Text("\(rows.count)")
                    .font(.system(size: 11, weight: .medium)).monospacedDigit()
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 7).padding(.vertical, 2)
                    .background(Capsule().fill(Color.primary.opacity(0.07)))
            }
            .padding(.horizontal, 12).padding(.vertical, 10)
            .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(folded ? "Show \(app) chats" : "Hide \(app) chats")
            if !folded {
                Divider().opacity(0.6)
                ForEach(Array(rows.enumerated()), id: \.element.1.id) { i, row in
                    if i > 0 { Divider().padding(.leading, 30).opacity(0.5) }
                    WorkRow(project: row.0, item: row.1) { store.openWork(row.1) }
                }
            }
        }
        .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Theme.card))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous)
            .strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
    }
}

/// The app's own icon from /Applications, else a symbol.
struct AppLogo: View {
    let app: String
    let size: CGFloat

    var body: some View {
        if let img = AppLogo.icon(for: app) {
            Image(nsImage: img).resizable().interpolation(.high).frame(width: size, height: size)
        } else {
            Image(systemName: app == "Terminal" ? "terminal" : "app.dashed")
                .font(.system(size: size * 0.7))
                .frame(width: size, height: size)
                .foregroundStyle(.secondary)
        }
    }

    private static var cache: [String: NSImage] = [:]
    private static let bundleIDs: [String: [String]] = [
        "Claude app": ["com.anthropic.claudefordesktop"],
        "Terminal": ["com.apple.Terminal"],
        "T3 Code": ["com.t3tools.t3code", "chat.t3.code"],
        "Antigravity": ["com.google.antigravity"],
        "Cursor": ["com.todesktop.230313mzl4w4u92"],
        "iTerm": ["com.googlecode.iterm2"],
        "Ghostty": ["com.mitchellh.ghostty"],
        "VS Code": ["com.microsoft.VSCode"],
    ]
    private static let appNames: [String: [String]] = [
        "Claude app": ["Claude"],
        "T3 Code": ["T3 Code", "T3Code"],
        "VS Code": ["Visual Studio Code"],
    ]

    static func icon(for app: String) -> NSImage? {
        if let hit = cache[app] { return hit }
        let ws = NSWorkspace.shared
        var url: URL?
        for id in bundleIDs[app] ?? [] {
            if let u = ws.urlForApplication(withBundleIdentifier: id) { url = u; break }
        }
        if url == nil {
            let fm = FileManager.default
            let dirs = ["/Applications", "/System/Applications", "/System/Applications/Utilities",
                        "\(NSHomeDirectory())/Applications"]
            outer: for name in (appNames[app] ?? []) + [app] {
                for d in dirs where fm.fileExists(atPath: "\(d)/\(name).app") {
                    url = URL(fileURLWithPath: "\(d)/\(name).app"); break outer
                }
            }
        }
        guard let u = url else { return nil }
        let img = ws.icon(forFile: u.path)
        cache[app] = img
        return img
    }
}

struct CountChip: View {
    let n: Int
    let label: String
    let color: Color

    var body: some View {
        HStack(spacing: 4) {
            Circle().fill(n > 0 ? color : Color.secondary.opacity(0.4)).frame(width: 6, height: 6)
            Text("\(n) \(label)").font(.system(size: 11, weight: .medium)).monospacedDigit()
        }
        .foregroundStyle(n > 0 ? .primary : .secondary)
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(Capsule().fill(Theme.card))
    }
}

struct WorkRow: View {
    let project: String
    let item: WorkItem
    let action: () -> Void
    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 10) {
                Circle().fill(Theme.color(item.status)).frame(width: 8, height: 8).padding(.top, 5)
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.title).font(.system(size: 13, weight: .medium)).lineLimit(1)
                    Text([project, Fmt.age(item.age_seconds)].joined(separator: " · "))
                        .font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1)
                    if let flag = item.flag {
                        Label(flag, systemImage: "exclamationmark.shield")
                            .font(.system(size: 11)).foregroundStyle(Theme.stop).lineLimit(2)
                    } else if !item.detail.isEmpty, item.status != .done {
                        Text(item.detail).font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(2)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "arrow.up.forward").font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(.secondary).opacity(hover ? 1 : 0)
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .background(hover ? Color.primary.opacity(0.05) : (item.status == .stopped ? Theme.stop.opacity(0.06) : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
        .help(item.status == .stopped ? "Waiting on you · open it in \(item.place)" : "Open in \(item.place)")
    }
}

// ─── Leaked keys ────────────────────────────────────────────────────────────

struct SecretsCard: View {
    let secrets: [Secret]
    @AppStorage(Folds.key) private var folds = ""
    private var expanded: Bool { Folds.isFolded(folds, "section:keys-open") }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button {
                withAnimation(.easeOut(duration: 0.15)) { folds = Folds.toggled(folds, "section:keys-open") }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "key.fill").font(.system(size: 12)).foregroundStyle(Theme.warn)
                    Text(secrets.count == 1 ? "1 key pasted into your chats" : "\(secrets.count) keys pasted into your chats")
                        .font(.system(size: 12, weight: .semibold))
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .bold)).foregroundStyle(.secondary)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if expanded {
                ForEach(secrets.prefix(10)) { s in
                    HStack(spacing: 8) {
                        Text(s.kind).font(.system(size: 12, weight: .medium))
                        Text(s.hint).font(.system(size: 11, design: .monospaced)).foregroundStyle(.secondary)
                        Spacer(minLength: 0)
                        Text(Fmt.count(s.chats.count, "chat", "chats")).font(.system(size: 11)).foregroundStyle(.secondary)
                    }
                }
                Text("Rotate these. Attic never stored the keys, only a hint. Details: attic secrets")
                    .font(.system(size: 11)).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Theme.warn.opacity(0.08)))
    }
}

// ─── Recent chats ───────────────────────────────────────────────────────────

struct RecentSection: View {
    @EnvironmentObject var store: AtticStore
    let chats: [RecentChat]
    @AppStorage(Folds.key) private var folds = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            FoldHeader(title: "Recent", icon: "clock", id: "section:recent")
            if !Folds.isFolded(folds, "section:recent") {
                if chats.isEmpty {
                    Text("No chats yet. Use Import now (right-click the icon) or chat in your browser with the Attic extension.")
                        .font(.system(size: 12)).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(chats) { c in
                    ChatRow(source: c.source, title: c.title, detail: nil, trailing: Fmt.when(c.date)) {
                        store.open(id: c.id)
                    }
                }
            }
        }
    }
}

struct ChatRow: View {
    let source: String
    let title: String
    let detail: String?
    let trailing: String
    let action: () -> Void
    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 10) {
                SourceBadge(source: source)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title.isEmpty ? "Untitled" : title).font(.system(size: 13)).lineLimit(1)
                    if let d = detail, !d.isEmpty {
                        Text(d).font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(2)
                    }
                }
                Spacer(minLength: 4)
                Text(trailing).font(.system(size: 11)).foregroundStyle(.secondary).monospacedDigit()
            }
            .padding(.horizontal, 8).padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(hover ? Color.primary.opacity(0.06) : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
        .help("Open in your Markdown viewer")
    }
}

struct SourceBadge: View {
    let source: String

    var body: some View {
        Text(initials)
            .font(.system(size: 9, weight: .bold))
            .foregroundStyle(.white)
            .frame(width: 20, height: 20)
            .background(RoundedRectangle(cornerRadius: 5, style: .continuous).fill(color))
            .help(Fmt.source(source))
    }

    private var initials: String {
        switch source {
        case "chatgpt": return "GPT"
        case "claude": return "C"
        case "claude-code": return "CC"
        case "gemini": return "G"
        case "codex": return "CX"
        case "cursor": return "CU"
        case "t3-code": return "T3"
        case "antigravity": return "AG"
        default: return String(source.prefix(2)).uppercased()
        }
    }

    private var color: Color {
        switch source {
        case "chatgpt", "codex": return Color(red: 0.06, green: 0.64, blue: 0.50)
        case "claude", "claude-code": return Color(red: 0.85, green: 0.47, blue: 0.34)
        case "gemini", "antigravity": return Color(red: 0.26, green: 0.52, blue: 0.96)
        default: return Color.gray
        }
    }
}

// ─── Sources and sync activity ──────────────────────────────────────────────

struct SourcesCard: View {
    let stats: Stats
    @AppStorage(Folds.key) private var folds = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            FoldHeader(title: "In your vault", icon: "archivebox", id: "section:vault") {
                Text(Fmt.count(stats.conversations, "chat", "chats")).font(.system(size: 11)).foregroundStyle(.secondary)
            }
            if !Folds.isFolded(folds, "section:vault") {
            let cols = [GridItem(.flexible(), alignment: .leading), GridItem(.flexible(), alignment: .leading)]
            LazyVGrid(columns: cols, alignment: .leading, spacing: 6) {
                ForEach(stats.by_source.sorted { $0.conversations > $1.conversations }, id: \.source) { s in
                    HStack(spacing: 6) {
                        SourceBadge(source: s.source).scaleEffect(0.8)
                        Text(Fmt.source(s.source)).font(.system(size: 12))
                        Spacer(minLength: 2)
                        Text("\(s.conversations)").font(.system(size: 12, weight: .medium)).monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                }
            }
            Text("\(Fmt.count(stats.messages, "message", "messages")) · \(Fmt.bytes(stats.db_bytes)) · searchable by meaning: \(stats.embedded == stats.conversations ? "all" : "\(stats.embedded)")")
                .font(.system(size: 11)).foregroundStyle(.secondary)
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Theme.card))
    }
}

struct SyncActivity: View {
    let lines: [LogLine]
    @AppStorage(Folds.key) private var folds = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            FoldHeader(title: "Sync activity", icon: "arrow.triangle.2.circlepath", id: "section:sync")
            if !Folds.isFolded(folds, "section:sync") {
            if lines.isEmpty {
                Text("Nothing synced yet.").font(.system(size: 12)).foregroundStyle(.secondary)
            }
            ForEach(lines) { l in
                HStack(spacing: 8) {
                    Text(Fmt.time(l.date)).font(.system(size: 11)).monospacedDigit().foregroundStyle(.secondary)
                        .frame(width: 58, alignment: .leading)
                    if let e = l.error {
                        Text(e).font(.system(size: 11)).foregroundStyle(Theme.warn).lineLimit(1)
                    } else {
                        Text("+\(l.messages ?? 0)").font(.system(size: 11, weight: .medium)).monospacedDigit()
                            .frame(width: 34, alignment: .leading)
                        Text(Fmt.source(l.source ?? "")).font(.system(size: 11)).foregroundStyle(.secondary)
                        Text(l.title ?? l.path_or_id ?? "").font(.system(size: 11)).lineLimit(1)
                    }
                    Spacer(minLength: 0)
                }
            }
            }
        }
    }
}

// ─── Shared bits ────────────────────────────────────────────────────────────

/// Which sections and app cards are collapsed, remembered across launches.
/// Stored as one newline-separated string under "collapsed".
enum Folds {
    static let key = "collapsed"
    /// Folded ids for "Collapse all". review/keys use "-open" ids (folded by default).
    static let allSections = ["section:work", "section:recent", "section:vault", "section:sync"]
    static func isFolded(_ raw: String, _ id: String) -> Bool {
        raw.split(separator: "\n").contains(Substring(id))
    }
    static func toggled(_ raw: String, _ id: String) -> String {
        var set = raw.split(separator: "\n").map(String.init)
        if let i = set.firstIndex(of: id) { set.remove(at: i) } else { set.append(id) }
        return set.joined(separator: "\n")
    }
}

/// A section title you can click to fold the section away.
struct FoldHeader<Trailing: View>: View {
    let title: String
    let icon: String
    let id: String
    @ViewBuilder var trailing: () -> Trailing
    @AppStorage(Folds.key) private var folds = ""

    var body: some View {
        Button {
            withAnimation(.easeOut(duration: 0.15)) { folds = Folds.toggled(folds, id) }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 8, weight: .bold))
                    .rotationEffect(.degrees(Folds.isFolded(folds, id) ? 0 : 90))
                    .foregroundStyle(.secondary)
                SectionLabel(title: title, icon: icon)
                Spacer(minLength: 4)
                trailing()
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

extension FoldHeader where Trailing == EmptyView {
    init(title: String, icon: String, id: String) {
        self.init(title: title, icon: icon, id: id, trailing: { EmptyView() })
    }
}

struct SectionLabel: View {
    let title: String
    let icon: String

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: icon).font(.system(size: 10, weight: .semibold))
            Text(title.uppercased()).font(.system(size: 10, weight: .semibold)).tracking(0.6)
        }
        .foregroundStyle(.secondary)
    }
}

struct ErrorBanner: View {
    let message: String

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 12))
                .foregroundStyle(Theme.warn).padding(.top, 1)
            Text(message).font(.system(size: 12)).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Theme.card))
    }
}

struct FooterView: View {
    @EnvironmentObject var store: AtticStore
    @EnvironmentObject var daemon: SyncDaemon
    @AppStorage("keepSync") private var keepSync = true
    @AppStorage(BarLabel.key) private var barLabel = BarLabel.needsYou.rawValue
    @State private var atLogin = LoginItem.isEnabled

    var body: some View {
        HStack(spacing: 16) {
            Label("Local only", systemImage: "lock.fill")
                .help("Attic never sends your chats anywhere")
            Spacer()
            Button {
                Task { await store.importNow() }
            } label: {
                if store.importing { ProgressView().controlSize(.small) } else { Text("Import now") }
            }
            .disabled(store.importing)
            .help("Pull in new Claude Code, Codex and other agent history now")
            Menu {
                Toggle("Keep sync running", isOn: $keepSync)
                Picker("Show in menu bar", selection: $barLabel) {
                    ForEach(BarLabel.allCases) { Text($0.title).tag($0.rawValue) }
                }
                Divider()
                Button("Collapse all sections") {
                    UserDefaults.standard.set(Folds.allSections.joined(separator: "\n"), forKey: Folds.key)
                }
                Button("Expand all sections") {
                    UserDefaults.standard.set("section:review-open\nsection:keys-open", forKey: Folds.key)
                }
                Divider()
                Toggle("Open at login", isOn: $atLogin)
                Button("Open vault folder") { store.openVaultFolder() }
            } label: {
                Image(systemName: "gearshape")
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .help("Settings")
            Button("Quit") { NSApp.terminate(nil) }
        }
        .buttonStyle(.borderless)
        .font(.system(size: 12))
        .foregroundStyle(.secondary)
        .onChange(of: atLogin) { LoginItem.set($0) }
        .onChange(of: keepSync) { on in
            Task { if on { await daemon.start() } else { await daemon.stop() } }
        }
    }
}
