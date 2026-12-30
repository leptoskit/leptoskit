import AppKit

/// A panel that drops down from an item in the menu bar and holds any view
/// controller, such as `LeptosKitMacViewController`.
///
/// It takes the keyboard without bringing the app forward, so what the person
/// was doing stays in front. A click outside it, Escape, Command-W, another
/// app or another Space puts it away, and with Reduce Motion it fades instead
/// of sliding. Its content is made the first time it opens and is kept, so
/// later openings are immediate. `discard` lets go of it.
@MainActor
final class MacStatusPanel {
    /// The most the content gets. A screen too short for it gets a shorter panel.
    let size: NSSize
    /// Called with `true` as the panel opens and `false` as it starts to go away.
    var onOpenChange: ((Bool) -> Void)?
    private(set) var isOpen = false
    /// The window, once the panel has been opened.
    private(set) var window: NSPanel?

    private let makeContent: () -> NSViewController?
    private var content: NSViewController?
    private var sheet: NSView?
    private weak var button: NSStatusBarButton?
    private var monitors: [Any] = []
    private var observers: [NSObjectProtocol] = []

    /// From the menu bar to the panel's top edge.
    private static let gap: CGFloat = 6
    /// The least room between the panel and the screen's edge.
    private static let margin: CGFloat = 8
    private static let radius: CGFloat = 16
    private static let slideDown: TimeInterval = 0.24
    private static let goAway: TimeInterval = 0.14

    init(size: NSSize, content: @escaping () -> NSViewController?) {
        self.size = size
        makeContent = content
    }

    /// Opens the panel under `button`, or puts it away.
    func toggle(from button: NSStatusBarButton) {
        if isOpen { close() } else { open(from: button) }
    }

    /// Opens the panel under `button`. Does nothing when there is no content.
    func open(from button: NSStatusBarButton) {
        guard !isOpen, let window = window ?? makeWindow() else { return }
        self.button = button
        let item = button.window?.convertToScreen(button.convert(button.bounds, to: nil))
        let screen = item.flatMap { item in NSScreen.screens.first { $0.frame.intersects(item) } } ?? NSScreen.main
        let frame = Self.frame(size: size, under: item, in: screen?.visibleFrame ?? .zero)
        sheet?.frame = NSRect(x: 0, y: 0, width: frame.width, height: max(0, frame.height - Self.gap))
        isOpen = true
        onOpenChange?(true)

        // Rolled up against the menu bar, it unrolls to its full height. The
        // content hangs from the lower edge, so it slides out from under the
        // bar instead of being uncovered in place.
        let still = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        if !window.isVisible {
            window.alphaValue = 0
            window.setFrame(still ? frame : Self.rolledUp(frame), display: true)
        }
        window.makeKeyAndOrderFront(nil)
        button.highlight(true)
        NSAnimationContext.runAnimationGroup { context in
            context.duration = still ? Self.goAway : Self.slideDown
            context.timingFunction = CAMediaTimingFunction(controlPoints: 0.2, 0.9, 0.3, 1)
            window.animator().alphaValue = 1
            window.animator().setFrame(frame, display: true)
        } completionHandler: {
            MainActor.assumeIsolated { window.invalidateShadow() }
        }
        watch()
    }

    func close() {
        guard isOpen, let window else { return }
        isOpen = false
        unwatch()
        button?.highlight(false)
        onOpenChange?(false)
        let still = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        NSAnimationContext.runAnimationGroup { context in
            context.duration = Self.goAway
            context.timingFunction = CAMediaTimingFunction(name: .easeIn)
            window.animator().alphaValue = 0
            if !still { window.animator().setFrame(Self.rolledUp(window.frame), display: true) }
        } completionHandler: { [weak self] in
            MainActor.assumeIsolated {
                // It may have been opened again meanwhile.
                if self?.isOpen != true { window.orderOut(nil) }
            }
        }
    }

    /// Puts the panel away at once and lets go of its content. The next
    /// opening makes it again.
    func discard() {
        if isOpen {
            isOpen = false
            unwatch()
            button?.highlight(false)
            onOpenChange?(false)
        }
        window?.orderOut(nil)
        window?.contentView = nil
        window = nil
        sheet = nil
        content = nil
    }

    /// Where the panel goes: centred under `item`, inside `room` with a margin
    /// at the sides, and no taller than fits. Without an item it takes the
    /// upper right corner.
    static func frame(size: NSSize, under item: NSRect?, in room: NSRect) -> NSRect {
        let top = item?.minY ?? room.maxY
        // The gap is part of the window, so the panel slides out from the bar.
        let height = max(0, min(size.height + gap, top - room.minY - margin))
        let wanted = item.map { $0.midX - size.width / 2 } ?? room.maxX
        let left = max(room.minX + margin, min(wanted, room.maxX - size.width - margin))
        return NSRect(x: left.rounded(), y: top - height, width: size.width, height: height)
    }

    private static func rolledUp(_ frame: NSRect) -> NSRect {
        let height = frame.height / 3
        return NSRect(x: frame.minX, y: frame.maxY - height, width: frame.width, height: height)
    }

    private func makeWindow() -> NSPanel? {
        guard let content = content ?? makeContent() else { return nil }
        self.content = content
        let whole = NSRect(x: 0, y: 0, width: size.width, height: size.height + Self.gap)
        let window = MacDropPanel(
            contentRect: whole, styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered, defer: true
        )
        window.title = Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String ?? "Panel"
        window.level = .popUpMenu
        window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle, .transient]
        window.isOpaque = false
        window.backgroundColor = .clear
        window.hasShadow = true
        window.hidesOnDeactivate = false
        window.isReleasedWhenClosed = false
        window.animationBehavior = .none
        window.onDismiss = { [weak self] in self?.close() }

        let sheet = NSView(frame: NSRect(origin: .zero, size: size))
        sheet.wantsLayer = true
        sheet.layer?.cornerRadius = Self.radius
        sheet.layer?.cornerCurve = .continuous
        sheet.layer?.masksToBounds = true
        let material = NSVisualEffectView()
        material.material = .popover
        material.blendingMode = .behindWindow
        material.state = .active
        material.maskImage = Self.mask(radius: Self.radius)
        // The app's own root decides what covers the material.
        content.view.wantsLayer = true
        content.view.layer?.backgroundColor = .clear
        for view in [material, content.view] {
            view.frame = sheet.bounds
            view.autoresizingMask = [.width, .height]
            sheet.addSubview(view)
        }
        // The sheet keeps its size and its place above the window's lower edge
        // while the window unrolls.
        sheet.autoresizingMask = [.width, .maxYMargin]
        let root = NSView(frame: whole)
        root.addSubview(sheet)
        window.contentView = root
        self.sheet = sheet
        self.window = window
        return window
    }

    /// A stretchable rounded box, which cuts the material and the shadow.
    private static func mask(radius: CGFloat) -> NSImage {
        let side = radius * 2 + 1
        let image = NSImage(size: NSSize(width: side, height: side), flipped: false) { box in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: box, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }

    /// A click on the item itself is left to the item, which puts the panel away.
    private func watch() {
        unwatch()
        let clicks: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown, .otherMouseDown]
        let elsewhere = NSEvent.addGlobalMonitorForEvents(matching: clicks) { [weak self] _ in
            MainActor.assumeIsolated { self?.close() }
        }
        let here = NSEvent.addLocalMonitorForEvents(matching: clicks) { [weak self] event in
            MainActor.assumeIsolated {
                guard let self, let window = event.window else { return }
                // A sheet or a popover the content opened belongs to the panel.
                let ours = sequence(first: window) { $0.sheetParent ?? $0.parent }.contains { $0 === self.window }
                if !ours, window !== self.button?.window { self.close() }
            }
            return event
        }
        monitors = [elsewhere, here].compactMap { $0 }

        let workspace = NSWorkspace.shared.notificationCenter
        observers = [
            workspace.addObserver(
                forName: NSWorkspace.activeSpaceDidChangeNotification, object: nil, queue: .main
            ) { [weak self] _ in MainActor.assumeIsolated { self?.close() } },
            workspace.addObserver(
                forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main
            ) { [weak self] notification in
                // System prompts such as Touch ID are apps too, but not ones in the Dock.
                let app = notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
                guard app?.activationPolicy == .regular else { return }
                MainActor.assumeIsolated { self?.close() }
            }
        ]
    }

    private func unwatch() {
        monitors.forEach(NSEvent.removeMonitor)
        monitors = []
        observers.forEach(NSWorkspace.shared.notificationCenter.removeObserver)
        observers = []
    }
}

/// A borderless panel that can still be typed in.
@MainActor
private final class MacDropPanel: NSPanel {
    var onDismiss: (() -> Void)?
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    /// Escape gets here only when nothing in the panel wanted it.
    override func cancelOperation(_ sender: Any?) { onDismiss?() }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == Self.escape { onDismiss?() } else { super.keyDown(with: event) }
    }

    /// The usual editing keys. A menu normally carries them, and an app that
    /// lives in the menu bar has none.
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if super.performKeyEquivalent(with: event) { return true }
        guard event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command else { return false }
        switch event.charactersIgnoringModifiers {
        case "x": return NSApp.sendAction(#selector(NSText.cut(_:)), to: nil, from: self)
        case "c": return NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: self)
        case "v": return NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: self)
        case "a": return NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: self)
        case "w":
            onDismiss?()
            return true
        default: return false
        }
    }

    private static let escape: UInt16 = 53
}
