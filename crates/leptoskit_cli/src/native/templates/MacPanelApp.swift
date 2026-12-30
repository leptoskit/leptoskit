import AppKit
import LeptosKitBridge

/// The app lives in the menu bar. A click on its item drops its panel down,
/// and a right click opens a menu. The Wasm UI starts with the first click.
@main
@MainActor
final class MacApp: NSObject, NSApplicationDelegate {
    private static let name = Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String ?? "App"
    private static let symbol = "__PANEL_SYMBOL__"
    private static let size = NSSize(width: __PANEL_WIDTH__, height: __PANEL_HEIGHT__)

    private var status: NSStatusItem?
    private var controller: LeptosKitMacViewController?
    private lazy var panel = MacStatusPanel(size: Self.size) { [weak self] in self?.makeController() }

    static func main() {
        let app = NSApplication.shared
        let delegate = MacApp()
        app.setActivationPolicy(.accessory)
        app.delegate = delegate
        app.run()
        withExtendedLifetime(delegate) {}
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        self.status = status
        guard let button = status.button else { return }
        if let image = NSImage(systemSymbolName: Self.symbol, accessibilityDescription: Self.name) {
            button.image = image
        } else {
            button.title = Self.name
        }
        button.toolTip = Self.name
        button.target = self
        button.action = #selector(click)
        // The menu bar answers the press, not the release.
        button.sendAction(on: [.leftMouseDown, .rightMouseDown])
    }

    @objc private func click(_ button: NSStatusBarButton) {
        let event = NSApp.currentEvent
        if event?.type == .rightMouseDown || event?.modifierFlags.contains(.control) == true {
            panel.close()
            showMenu()
            return
        }
        panel.toggle(from: button)
        // The button turns its highlight off as the press ends.
        DispatchQueue.main.async { [weak self] in button.highlight(self?.panel.isOpen == true) }
    }

    /// Attached only while it is open, as an attached menu takes every click.
    private func showMenu() {
        let menu = NSMenu()
        menu.addItem(
            withTitle: "Quit \(Self.name)", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"
        )
        status?.menu = menu
        status?.button?.performClick(nil)
        status?.menu = nil
    }

    private func makeController() -> NSViewController? {
        do {
            guard let url = Bundle.main.url(forResource: "app", withExtension: "wasm") else {
                throw CocoaError(.fileNoSuchFile)
            }
            let controller = try LeptosKitMacViewController(
                wasm: Data(contentsOf: url), register: GeneratedPlugins.register
            )
            self.controller = controller
            return controller
        } catch {
            NativeLog.error(NativeLog.bridge, "cannot open the app", error)
            return nil
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationWillTerminate(_ notification: Notification) { controller?.close() }
}
