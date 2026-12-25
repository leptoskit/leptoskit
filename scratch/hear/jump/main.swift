import AppKit

let which = ProcessInfo.processInfo.environment["LK_SAY"] ?? "1"

class Press: NSView {
    var onPress: (() -> Void)?
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override var canBecomeKeyView: Bool { true }
    override func accessibilityPerformPress() -> Bool {
        onPress?()
        return true
    }
    override func keyDown(with event: NSEvent) {
        if event.charactersIgnoringModifiers == " " { onPress?() } else { super.keyDown(with: event) }
    }
    override func draw(_ rect: NSRect) {
        NSColor.systemBlue.setFill()
        rect.fill()
    }
}
final class Unlinked: Press {
    override func accessibilityLinkedUIElements() -> [Any]? { nil }
    override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        selector != #selector(NSAccessibilityProtocol.accessibilityLinkedUIElements)
            && super.isAccessibilitySelectorAllowed(selector)
    }
}
final class Page: NSView { override var isFlipped: Bool { true } }

func item(_ label: String, _ role: NSAccessibility.Role, _ y: CGFloat, _ kind: Press.Type = Press.self) -> Press {
    let view = kind.init(frame: NSRect(x: 20, y: y, width: 300, height: 30))
    view.setAccessibilityElement(true)
    view.setAccessibilityRole(role)
    view.setAccessibilityLabel(label)
    return view
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let window = NSWindow(contentRect: NSRect(x: 200, y: 200, width: 400, height: 300), styleMask: [.titled, .closable], backing: .buffered, defer: false)
window.title = "probe \(which)"
let content = Page(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
window.contentView = content

let link = item("Go there", which == "3" ? .button : .link, 60, which == "5" ? Unlinked.self : Press.self)
if which == "7" { link.setAccessibilityURL(URL(string: "https://example.com/room")) }
if which == "9" { link.setAccessibilityRole(.button); link.setAccessibilityRoleDescription("link") }
let first = item("First", .button, 20)
let old = Page(frame: content.bounds)
old.addSubview(first)
old.addSubview(link)
content.addSubview(old)

func change(removing: Bool = true) {
    let page = Page(frame: content.bounds)
    let heading = item("Room 12", NSAccessibility.Role(rawValue: "AXHeading"), 60)
    heading.setAccessibilityValue(1)
    page.addSubview(item("Back", .button, 20))
    page.addSubview(heading)
    page.addSubview(item("Bill", .button, 100))
    if removing { old.removeFromSuperview() } else { page.frame.origin.y = 120 }
    content.addSubview(page)
    window.recalculateKeyViewLoop()
    window.makeFirstResponder(heading)
}
link.onPress = {
    print("pressed")
    switch which {
    case "2": link.setAccessibilityLabel("Go there again")
    case "4": DispatchQueue.main.async { change() }
    case "6": change(removing: false)
    case "8": DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { change() }
    default: change()
    }
}
window.makeKeyAndOrderFront(nil)
window.recalculateKeyViewLoop()
window.makeFirstResponder(first)
app.activate(ignoringOtherApps: true)
app.run()
