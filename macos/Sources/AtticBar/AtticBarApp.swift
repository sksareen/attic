import Combine
import ServiceManagement
import SwiftUI

// Same shape as the Shakti menu bar app: an NSStatusItem (not MenuBarExtra)
// so a left click opens the panel and a right click opens a quick menu.

@main
struct AtticBarApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate

    var body: some Scene {
        Settings { EmptyView() }
    }
}

/// What the menu bar shows next to the icon.
enum BarLabel: String, CaseIterable, Identifiable {
    case iconOnly, needsYou, savedToday, total
    static let key = "barLabel"
    var id: String { rawValue }

    var title: String {
        switch self {
        case .iconOnly: return "Icon only"
        case .needsYou: return "Chats that need you"
        case .savedToday: return "Chats saved today"
        case .total: return "All chats"
        }
    }

    static var current: BarLabel {
        BarLabel(rawValue: UserDefaults.standard.string(forKey: key) ?? "") ?? .needsYou
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let store = AtticStore()
    private var item: NSStatusItem!
    private let popover = NSPopover()
    private var bag = Set<AnyCancellable>()

    func applicationDidFinishLaunching(_ note: Notification) {
        NSApp.setActivationPolicy(.accessory)
        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = item.button {
            button.target = self
            button.action = #selector(clicked(_:))
            button.sendAction(on: [.leftMouseUp, .rightMouseUp])
            button.imagePosition = .imageLeading
        }

        let host = NSHostingController(rootView: PanelView()
            .environmentObject(store)
            .environmentObject(store.daemon))
        host.sizingOptions = .preferredContentSize
        popover.contentViewController = host
        popover.behavior = .transient
        popover.animates = false

        let changes: [AnyPublisher<Void, Never>] = [
            store.objectWillChange.map { _ in () }.eraseToAnyPublisher(),
            store.daemon.objectWillChange.map { _ in () }.eraseToAnyPublisher(),
            NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification).map { _ in () }.eraseToAnyPublisher(),
        ]
        Publishers.MergeMany(changes)
            .debounce(for: .milliseconds(50), scheduler: RunLoop.main)
            .sink { [weak self] in self?.refreshLabel() }
            .store(in: &bag)
        refreshLabel()
    }

    func applicationWillTerminate(_ note: Notification) {
        store.daemon.stopOnQuit()
    }

    @objc private func clicked(_ sender: NSStatusBarButton) {
        let e = NSApp.currentEvent
        if e?.type == .rightMouseUp || e?.modifierFlags.contains(.control) == true {
            showMenu()
        } else if popover.isShown {
            popover.performClose(nil)
        } else {
            Task { await store.refresh() }
            popover.show(relativeTo: sender.bounds, of: sender, preferredEdge: .minY)
            popover.contentViewController?.view.window?.makeKey()
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    private func showMenu() {
        let menu = NSMenu()
        let header = NSMenuItem(title: "Show in menu bar", action: nil, keyEquivalent: "")
        header.isEnabled = false
        menu.addItem(header)
        for l in BarLabel.allCases {
            let mi = NSMenuItem(title: l.title, action: #selector(pickLabel(_:)), keyEquivalent: "")
            mi.target = self
            mi.representedObject = l.rawValue
            mi.state = BarLabel.current == l ? .on : .off
            mi.indentationLevel = 1
            menu.addItem(mi)
        }
        menu.addItem(.separator())
        let running = store.daemon.isRunning
        let sync = NSMenuItem(title: running ? "Pause sync" : "Start sync", action: #selector(toggleSync), keyEquivalent: "")
        sync.target = self
        if case .running(ours: false) = store.daemon.state {
            sync.title = "Sync is running in Terminal"
            sync.isEnabled = false
        }
        menu.addItem(sync)
        let imp = NSMenuItem(title: store.importing ? "Importing…" : "Import now", action: #selector(importNow), keyEquivalent: "")
        imp.target = self
        imp.isEnabled = !store.importing
        menu.addItem(imp)
        let folder = NSMenuItem(title: "Open vault folder", action: #selector(openFolder), keyEquivalent: "")
        folder.target = self
        menu.addItem(folder)
        menu.addItem(.separator())
        menu.addItem(NSMenuItem(title: "Quit Attic", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"))
        // Show the menu for this click only, then hand left clicks back to the panel.
        item.menu = menu
        item.button?.performClick(nil)
        item.menu = nil
    }

    @objc private func pickLabel(_ sender: NSMenuItem) {
        if let raw = sender.representedObject as? String {
            UserDefaults.standard.set(raw, forKey: BarLabel.key)
        }
        refreshLabel()
    }

    @objc private func toggleSync() {
        Task {
            if store.daemon.isRunning {
                UserDefaults.standard.set(false, forKey: "keepSync")
                await store.daemon.stop()
            } else {
                UserDefaults.standard.set(true, forKey: "keepSync")
                await store.daemon.start()
            }
        }
    }

    @objc private func importNow() { Task { await store.importNow() } }
    @objc private func openFolder() { store.openVaultFolder() }

    private func refreshLabel() {
        guard let button = item?.button else { return }
        let needsYou = store.work?.counts.stopped ?? 0
        let symbol: String
        switch store.daemon.state {
        case .missing: symbol = "archivebox"
        case .stopped: symbol = "archivebox"
        case .running: symbol = needsYou > 0 ? "archivebox.circle.fill" : "archivebox.fill"
        }
        let img = NSImage(systemSymbolName: symbol, accessibilityDescription: "Attic")
        img?.isTemplate = true
        button.image = img

        var text = ""
        switch BarLabel.current {
        case .iconOnly: break
        case .needsYou: if needsYou > 0 { text = "\(needsYou)" }
        case .savedToday: text = "\(store.savedToday)"
        case .total: if let n = store.stats?.conversations { text = Fmt.count(n, "", "").trimmingCharacters(in: .whitespaces) }
        }
        button.font = NSFont.monospacedDigitSystemFont(ofSize: NSFont.menuBarFont(ofSize: 0).pointSize, weight: .regular)
        button.title = text.isEmpty ? "" : " " + text
        button.appearsDisabled = !store.daemon.isRunning
        button.toolTip = store.daemon.isRunning
            ? "Attic · left-click for the panel, right-click for options"
            : "Attic · sync is off · right-click to start it"
    }
}

enum Theme {
    static let accent = Color(red: 0.80, green: 0.47, blue: 0.24)   // warm attic wood
    static let ok = Color(red: 0.20, green: 0.66, blue: 0.45)
    static let warn = Color(red: 0.95, green: 0.50, blue: 0.16)
    static let stop = Color(red: 0.89, green: 0.24, blue: 0.24)
    static let card = Color.primary.opacity(0.045)

    static func color(_ s: WorkStatus) -> Color {
        switch s {
        case .stopped: return stop
        case .working: return Color(red: 0.88, green: 0.70, blue: 0.10)
        case .review: return ok
        case .done: return .secondary
        }
    }
}

enum LoginItem {
    static var isEnabled: Bool { SMAppService.mainApp.status == .enabled }
    static func set(_ on: Bool) {
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
        } catch {
            NSLog("Attic: login item change failed: \(error)")
        }
    }
}
