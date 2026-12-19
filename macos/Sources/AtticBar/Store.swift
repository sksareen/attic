import AppKit
import Foundation

// ─── JSON shapes of the `attic … --json` commands ───────────────────────────

struct SourceCount: Decodable, Hashable {
    var source: String
    var conversations: Int
}

struct Stats: Decodable {
    var conversations: Int
    var messages: Int
    var embedded: Int
    var db_bytes: Int64
    var by_source: [SourceCount]
}

struct RecentChat: Decodable, Hashable, Identifiable {
    var id: String
    var source: String
    var title: String
    var date: String
}

struct SearchHit: Decodable, Hashable, Identifiable {
    var id: String
    var source: String
    var title: String
    var date: String
    var snippet: String
    var match: String
}

struct SearchResponse: Decodable {
    var count: Int
    var hits: [SearchHit]
    var ms: Double
}

struct SecretChat: Decodable, Hashable {
    var short_id: String
    var source: String
    var title: String
}

struct Secret: Decodable, Hashable, Identifiable {
    var fingerprint: String
    var kind: String
    var hint: String
    var times: Int
    var chats: [SecretChat]
    var id: String { fingerprint }
}

struct SecretsResponse: Decodable {
    var secrets: [Secret]
}

/// `attic work --json`: what you and your agents are working on.
struct WorkCounts: Decodable, Hashable {
    var stopped: Int
    var working: Int
    var review: Int
    var done: Int
}

enum WorkStatus: String, Decodable {
    case stopped, working, review, done
    var label: String {
        switch self {
        case .stopped: return "Needs you"
        case .working: return "Working"
        case .review: return "For review"
        case .done: return "Done"
        }
    }
}

struct WorkItem: Decodable, Hashable, Identifiable {
    var id: String
    var short_id: String
    var source: String
    var title: String
    var status: WorkStatus
    var detail: String
    var age_seconds: Int
    var place: String
    var open_url: String?
    var flag: String?
}

struct WorkProject: Decodable, Hashable, Identifiable {
    var name: String
    var counts: WorkCounts
    var items: [WorkItem]
    var id: String { name }
}

struct WorkBoard: Decodable {
    var now_on: String?
    var counts: WorkCounts
    var projects: [WorkProject]
}

/// One line of `~/.attic/sync.log` (JSON Lines, written by `attic sync`).
struct LogLine: Decodable, Hashable, Identifiable {
    var ts: Int64
    var input: String?
    var source: String?
    var path_or_id: String?
    var title: String?
    var conversations: Int?
    var messages: Int?
    var error: String?
    var id: String { "\(ts)|\(path_or_id ?? "")|\(messages ?? 0)" }
    var date: Date { Date(timeIntervalSince1970: TimeInterval(ts) / 1000) }
}

// ─── Running the CLI ────────────────────────────────────────────────────────

enum AtticCLI {
    /// `defaults write dev.attic.menubar atticPath /path/to/attic` wins; then
    /// the usual install locations.
    static var path: String? {
        if let p = UserDefaults.standard.string(forKey: "atticPath"),
           FileManager.default.isExecutableFile(atPath: p) { return p }
        let home = NSHomeDirectory()
        let candidates = [
            "\(home)/.cargo/bin/attic", "\(home)/.local/bin/attic",
            "/opt/homebrew/bin/attic", "/usr/local/bin/attic",
        ]
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }

    static var home: URL {
        if let h = ProcessInfo.processInfo.environment["ATTIC_HOME"], !h.isEmpty {
            return URL(fileURLWithPath: h)
        }
        return URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".attic")
    }

    enum Failure: Error, LocalizedError {
        case notInstalled
        case failed(String)
        var errorDescription: String? {
            switch self {
            case .notInstalled: return "attic isn't installed. Run the installer from the README."
            case .failed(let s): return s
            }
        }
    }

    /// Run `attic <args>` off the main thread and return stdout.
    static func run(_ args: [String]) async throws -> Data {
        guard let bin = path else { throw Failure.notInstalled }
        return try await withCheckedThrowingContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: bin)
                p.arguments = args
                let out = Pipe(), err = Pipe()
                p.standardOutput = out
                p.standardError = err
                do { try p.run() } catch { cont.resume(throwing: error); return }
                let data = out.fileHandleForReading.readDataToEndOfFile()
                let errData = err.fileHandleForReading.readDataToEndOfFile()
                p.waitUntilExit()
                if p.terminationStatus == 0 {
                    cont.resume(returning: data)
                } else {
                    let msg = String(data: errData, encoding: .utf8)?
                        .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    cont.resume(throwing: Failure.failed(msg.isEmpty ? "attic \(args.first ?? "") failed" : msg))
                }
            }
        }
    }

    static func json<T: Decodable>(_ type: T.Type, _ args: [String]) async throws -> T {
        try JSONDecoder().decode(T.self, from: try await run(args + ["--json"]))
    }
}

// ─── The sync daemon ────────────────────────────────────────────────────────

/// The app keeps `attic sync` running so nobody needs a Terminal window open.
/// If a daemon is already up (started in Terminal), the app leaves it alone.
@MainActor
final class SyncDaemon: ObservableObject {
    enum State: Equatable { case running(ours: Bool), stopped, missing }

    @Published private(set) var state: State = .stopped
    private var child: Process?
    static let port = 47823

    var isRunning: Bool { if case .running = state { return true } else { return false } }

    static func healthy() async -> Bool {
        var req = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/v1/health")!)
        req.timeoutInterval = 1.5
        guard let (_, resp) = try? await URLSession.shared.data(for: req) else { return false }
        return (resp as? HTTPURLResponse)?.statusCode == 200
    }

    func check() async {
        if AtticCLI.path == nil { state = .missing; return }
        let ours = child?.isRunning == true
        state = await Self.healthy() ? .running(ours: ours) : (ours ? .running(ours: true) : .stopped)
    }

    func start() async {
        await check()
        guard state == .stopped, let bin = AtticCLI.path else { return }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: bin)
        p.arguments = ["sync"]
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        p.terminationHandler = { [weak self] _ in
            Task { @MainActor in self?.child = nil; await self?.check() }
        }
        do {
            try p.run()
            child = p
        } catch {
            NSLog("Attic: could not start attic sync: \(error)")
        }
        // Give it a moment to bind the port.
        for _ in 0..<20 {
            if await Self.healthy() { break }
            try? await Task.sleep(nanoseconds: 150_000_000)
        }
        await check()
    }

    /// Stops only a daemon this app started.
    func stop() async {
        child?.terminate()
        child = nil
        try? await Task.sleep(nanoseconds: 300_000_000)
        await check()
    }

    func stopOnQuit() { child?.terminate() }
}

// ─── Everything the panel shows ─────────────────────────────────────────────

@MainActor
final class AtticStore: ObservableObject {
    @Published var stats: Stats?
    @Published var recent: [RecentChat] = []
    @Published var secrets: [Secret] = []
    @Published var log: [LogLine] = []
    @Published var work: WorkBoard?
    @Published var error: String?
    @Published var refreshing = false
    @Published var importing = false
    @Published var lastRefresh: Date?

    @Published var query = ""
    @Published var results: SearchResponse?
    @Published var searching = false
    private var searchTask: Task<Void, Never>?

    let daemon = SyncDaemon()
    private var timer: Timer?

    init() {
        Task {
            if UserDefaults.standard.object(forKey: "keepSync") as? Bool ?? true { await daemon.start() }
            await refresh()
        }
        timer = Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { [weak self] _ in
            Task { await self?.refresh() }
        }
    }

    /// Chats saved by sync today (distinct chats with new messages).
    var savedToday: Int {
        let start = Calendar.current.startOfDay(for: Date())
        let ids = log.filter { $0.date >= start && ($0.messages ?? 0) > 0 && $0.error == nil }
            .map { $0.path_or_id ?? $0.title ?? "" }
        return Set(ids).count
    }

    func refresh() async {
        if refreshing { return }
        refreshing = true
        defer { refreshing = false; lastRefresh = Date() }
        await daemon.check()
        log = Self.readLog(limit: 200)
        do {
            async let s = AtticCLI.json(Stats.self, ["stats"])
            async let r = AtticCLI.json([RecentChat].self, ["recent", "--limit", "6"])
            async let k = AtticCLI.json(SecretsResponse.self, ["secrets"])
            async let w = AtticCLI.json(WorkBoard.self, ["work"])
            stats = try await s
            recent = try await r
            secrets = (try? await k)?.secrets ?? []
            work = try? await w // older attic builds have no `work`
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }

    func importNow() async {
        importing = true
        defer { importing = false }
        do {
            _ = try await AtticCLI.run(["import", "--json"])
        } catch {
            self.error = error.localizedDescription
        }
        await refresh()
    }

    func search(_ text: String) {
        query = text
        searchTask?.cancel()
        let q = text.trimmingCharacters(in: .whitespaces)
        if q.isEmpty { results = nil; searching = false; return }
        searchTask = Task {
            try? await Task.sleep(nanoseconds: 250_000_000)
            if Task.isCancelled { return }
            searching = true
            defer { searching = false }
            let r = try? await AtticCLI.json(SearchResponse.self, ["search", q, "--limit", "20"])
            if !Task.isCancelled { results = r }
        }
    }

    /// Render a chat to Markdown and open it in the default Markdown app.
    func open(id: String) {
        Task {
            guard let md = try? await AtticCLI.run(["show", id, "--md"]) else { return }
            let dir = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
                .appendingPathComponent("Attic", isDirectory: true)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let file = dir.appendingPathComponent("\(id).md")
            try? md.write(to: file)
            NSWorkspace.shared.open(file)
        }
    }

    /// Jump to the chat where it lives (Claude app, Terminal, …), else show it.
    func openWork(_ item: WorkItem) {
        let opened = item.open_url.flatMap(URL.init(string:)).map { NSWorkspace.shared.open($0) } ?? false
        if !opened { open(id: item.short_id) }
        // Looking at a finished turn takes it off "For review".
        guard item.status == .review else { return }
        Task {
            _ = try? await AtticCLI.run(["work", "seen", item.id])
            await refresh()
        }
    }

    func openVaultFolder() { NSWorkspace.shared.open(AtticCLI.home) }

    static func readLog(limit: Int) -> [LogLine] {
        let url = AtticCLI.home.appendingPathComponent("sync.log")
        guard let h = try? FileHandle(forReadingFrom: url) else { return [] }
        defer { try? h.close() }
        // Only the tail matters; read the last 256 KB at most.
        let size = (try? h.seekToEnd()) ?? 0
        let from = size > 262_144 ? size - 262_144 : 0
        try? h.seek(toOffset: from)
        guard let data = try? h.readToEnd(), let text = String(data: data, encoding: .utf8) else { return [] }
        let dec = JSONDecoder()
        let lines = text.split(separator: "\n").suffix(limit)
        return lines.compactMap { try? dec.decode(LogLine.self, from: Data($0.utf8)) }
    }
}

// ─── Formatting ─────────────────────────────────────────────────────────────

enum Fmt {
    static func source(_ slug: String) -> String {
        switch slug {
        case "chatgpt": return "ChatGPT"
        case "claude": return "Claude"
        case "gemini": return "Gemini"
        case "claude-code": return "Claude Code"
        case "codex": return "Codex"
        case "cursor": return "Cursor"
        case "t3-code": return "T3 Code"
        case "antigravity": return "Antigravity"
        default: return slug
        }
    }

    static func count(_ n: Int, _ one: String, _ many: String) -> String {
        let f = NumberFormatter()
        f.numberStyle = .decimal
        return "\(f.string(from: NSNumber(value: n)) ?? "\(n)") \(n == 1 ? one : many)"
    }

    static func bytes(_ b: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: b, countStyle: .file)
    }

    static func ago(_ d: Date) -> String {
        let s = Int(Date().timeIntervalSince(d))
        if s < 45 { return "just now" }
        if s < 3600 { return "\(max(1, s / 60))m ago" }
        if s < 86400 { return "\(s / 3600)h ago" }
        return "\(s / 86400)d ago"
    }

    private static let iso: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f
    }()

    /// "2025-01-10T09:01:00Z" -> "3d ago" or "Jan 10".
    static func when(_ s: String) -> String {
        guard let d = iso.date(from: s) else { return "" }
        if Date().timeIntervalSince(d) < 7 * 86400 { return ago(d) }
        let f = DateFormatter()
        f.setLocalizedDateFormatFromTemplate(Calendar.current.isDate(d, equalTo: Date(), toGranularity: .year) ? "MMM d" : "MMM d yyyy")
        return f.string(from: d)
    }

    /// Seconds since -> "now", "5m", "3h", "2d".
    static func age(_ s: Int) -> String {
        switch s {
        case ..<60: return "now"
        case ..<3600: return "\(s / 60)m"
        case ..<86400: return "\(s / 3600)h"
        default: return "\(s / 86400)d"
        }
    }

    static func time(_ d: Date) -> String {
        let f = DateFormatter()
        f.timeStyle = .short
        return f.string(from: d)
    }

    /// Search snippets mark matches with **…**; the panel shows plain text.
    static func plain(_ s: String) -> String { s.replacingOccurrences(of: "**", with: "") }
}
