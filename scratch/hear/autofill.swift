// Scratch only: does AppKit's password autofill end an app whose field goes away right after it got the keyboard?
import AppKit

final class Guarded: NSSecureTextField {
    override var previousValidKeyView: NSView? { window == nil ? nil : super.previousValidKeyView }
}

let words = CommandLine.arguments
let app = NSApplication.shared
app.setActivationPolicy(words.contains("background") ? .prohibited : .regular)
setvbuf(stdout, nil, _IONBF, 0)

final class Delegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        if !words.contains("background") { NSApplication.shared.activate(ignoringOtherApps: true) }
        Task { @MainActor in
            try await Task.sleep(for: .seconds(1))
            var window: NSWindow? = NSWindow(
                contentRect: NSRect(x: 200, y: 200, width: 400, height: 300), styleMask: [.titled],
                backing: .buffered, defer: false)
            window!.isReleasedWhenClosed = false
            let page = NSView(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
            let field: NSTextField = words.contains("guarded") ? Guarded() : words.contains("plain")
                ? NSTextField() : NSSecureTextField()
            if words.contains("plain") { field.contentType = .username }
            field.frame = NSRect(x: 20, y: 20, width: 200, height: 24)
            page.addSubview(field)
            window!.contentView!.addSubview(page)
            window!.makeKeyAndOrderFront(nil)
            window!.makeFirstResponder(field)
            if words.contains("wait") { try await Task.sleep(for: .seconds(1)) }
            if words.contains("removed") { page.removeFromSuperview() }
            if words.contains("alone") { field.removeFromSuperview() }
            if words.contains("closed") { window!.close(); window = nil }
            try await Task.sleep(for: .seconds(2))
            print("alive", field.window != nil)
            NSApplication.shared.terminate(nil)
        }
    }
}
let delegate = Delegate()
app.delegate = delegate
app.run()
