// Scratch only: what keeps a right click of our tests from the recognizer for the menu on macOS 26?
import AppKit

final class Menu: NSObject, NSGestureRecognizerDelegate {
    var fired = [String]()
    @objc func menu(_ recognizer: NSClickGestureRecognizer) {
        fired.append("mask \(recognizer.buttonMask) state \(recognizer.state.rawValue)")
    }

    func gestureRecognizer(_ recognizer: NSGestureRecognizer, shouldAttemptToRecognizeWith event: NSEvent) -> Bool {
        guard let click = recognizer as? NSClickGestureRecognizer, click.buttonMask == 1 else { return true }
        return event.modifierFlags.contains(.control)
    }
}

struct Setting {
    var name = "plain", key = false, pretend = false, content = false, posted = false, responder = false
}

/// Says that it has the keyboard, as in a test process that isn't the active application.
final class Pretending: NSWindow {
    override var isKeyWindow: Bool { true }
}

/// What a view gets without a recognizer.
final class Plain: NSView {
    var got = [String]()
    override func rightMouseDown(with event: NSEvent) { got.append("rightMouseDown"); super.rightMouseDown(with: event) }
    override func rightMouseUp(with event: NSEvent) { got.append("rightMouseUp"); super.rightMouseUp(with: event) }
    override func menu(for event: NSEvent) -> NSMenu? { got.append("menu(for:)"); return nil }
}

@MainActor
func attempt(_ set: Setting) async throws {
    let frame = NSRect(x: 200, y: 200, width: 400, height: 300)
    let window = set.pretend
        ? Pretending(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: false)
        : NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    if set.posted { window.level = .screenSaver }
    let content = NSView(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
    window.contentView = content
    let view = Plain(frame: NSRect(x: 0, y: 0, width: 200, height: 200))
    content.addSubview(view)
    let menu = Menu()
    if !set.responder {
        let click = NSClickGestureRecognizer(target: menu, action: #selector(Menu.menu(_:)))
        click.buttonMask = 2
        (set.content ? content : view).addGestureRecognizer(click)
    }
    window.orderFront(nil)
    if set.key { window.makeKey() }
    if set.posted { try await Task.sleep(for: .seconds(1)) }

    if set.posted {
        let spot = window.convertPoint(toScreen: NSPoint(x: 100, y: 100))
        let place = CGPoint(x: spot.x, y: NSScreen.screens[0].frame.maxY - spot.y)
        for type in [CGEventType.mouseMoved, .rightMouseDown, .rightMouseUp] {
            CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: place, mouseButton: .right)?
                .post(tap: .cghidEventTap)
            try await Task.sleep(for: .milliseconds(80))
        }
    } else {
        for type in [NSEvent.EventType.rightMouseDown, .rightMouseUp] {
            window.sendEvent(NSEvent.mouseEvent(
                with: type, location: NSPoint(x: 100, y: 100), modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, eventNumber: 0, clickCount: 1, pressure: type == .rightMouseDown ? 1 : 0)!)
        }
    }
    let atOnce = menu.fired
    try await Task.sleep(for: .milliseconds(500))
    print(set.name, "| active", NSApplication.shared.isActive, "key", window.isKeyWindow, "| at once:", atOnce,
          "| later:", menu.fired, "| view:", view.got)
    window.close()
}

final class Delegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        Task { @MainActor in
            print(ProcessInfo.processInfo.operatingSystemVersionString)
            let sets = [
                Setting(),
                Setting(name: "key", key: true),
                Setting(name: "says it is key", pretend: true),
                Setting(name: "on the content", content: true),
                Setting(name: "key, on the content", key: true, content: true),
                Setting(name: "no recognizer", responder: true),
                Setting(name: "no recognizer, key", key: true, responder: true),
            ]
            for set in sets { try await attempt(set) }
            print("real, not active:")
            for var set in sets where !set.pretend { set.posted = true; try await attempt(set) }
            NSApplication.shared.activate(ignoringOtherApps: true)
            try await Task.sleep(for: .seconds(1))
            print("active:")
            for set in sets { try await attempt(set) }
            print("real, active:")
            for var set in sets where !set.pretend { set.posted = true; try await attempt(set) }
            NSApplication.shared.terminate(nil)
        }
    }
}
setvbuf(stdout, nil, _IONBF, 0)
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = Delegate()
app.delegate = delegate
app.run()
