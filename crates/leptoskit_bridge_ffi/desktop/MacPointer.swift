import AppKit
import LeptosKitBridge

/// Tooltips, hovering and secondary clicks on the widgets that ask for them.
///
/// Every tracking area costs a report per crossing, so a widget has one only
/// while its properties ask.
@MainActor
final class MacPointer: NSObject {
    static let hover: UInt32 = 13
    static let contextMenu: UInt32 = 15
    static let primaryButton = 1 << 0
    private static let secondaryButton = 1 << 1
    private static let nodeKey = "lk.node"

    /// Reports an event of a node: its kind and payload.
    var onEvent: ((Int, UInt32, String) -> Void)?
    /// The node a widget shows.
    private let node: (NSView) -> Int?
    private var areas: [Int: NSTrackingArea] = [:]
    private var clicks: [Int: [NSClickGestureRecognizer]] = [:]

    init(node: @escaping (NSView) -> Int?) {
        self.node = node
    }

    /// Matches the widget's tooltip, tracking area and recognizer to its properties.
    func apply(_ props: WidgetProps, to widget: NSView, _ id: Int) {
        if widget.toolTip != props.tooltip { widget.toolTip = props.tooltip }

        if props.tracksHover == nil {
            if let area = areas.removeValue(forKey: id) { widget.removeTrackingArea(area) }
        } else if areas[id] == nil {
            // `inVisibleRect` follows the widget's size and scrolling, so the rectangle here is never used.
            let area = NSTrackingArea(
                rect: .zero, options: [.mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect],
                owner: self, userInfo: [Self.nodeKey: id])
            widget.addTrackingArea(area)
            areas[id] = area
        }

        if props.tracksContextMenu != true {
            stopMenu(id, widget)
        } else if clicks[id] == nil {
            // AppKit reports a Control-click as a click of the primary button, so it needs its own recognizer.
            clicks[id] = [Self.secondaryButton, Self.primaryButton].map { button in
                let click = NSClickGestureRecognizer(target: self, action: #selector(secondaryClicked(_:)))
                click.buttonMask = button
                click.delegate = self
                widget.addGestureRecognizer(click)

                return click
            }
        }
    }

    /// Lets go of a widget the guest deleted, which may stay on screen while it animates out.
    func forget(_ id: Int, _ widget: NSView?) {
        if let area = areas.removeValue(forKey: id) { widget?.removeTrackingArea(area) }

        stopMenu(id, widget)
    }

    func removeAll() {
        areas.removeAll()
        clicks.removeAll()
    }

    private func stopMenu(_ id: Int, _ widget: NSView?) {
        for click in clicks.removeValue(forKey: id) ?? [] { widget?.removeGestureRecognizer(click) }
    }

    /// Whether a secondary click on this view asks it or a widget around it for a menu.
    private func opensMenu(_ view: NSView) -> Bool {
        sequence(first: view, next: \.superview).contains { view in
            node(view).map { clicks[$0] != nil } ?? false
        }
    }

    @objc(mouseEntered:) func mouseEntered(with event: NSEvent) { hovered(event, true) }

    @objc(mouseExited:) func mouseExited(with event: NSEvent) { hovered(event, false) }

    private func hovered(_ event: NSEvent, _ entered: Bool) {
        guard let id = event.trackingArea?.userInfo?[Self.nodeKey] as? Int else { return }
        onEvent?(id, Self.hover, "{\"entered\":\(entered)}")
    }

    @objc private func secondaryClicked(_ click: NSClickGestureRecognizer) {
        guard let widget = click.view, let id = node(widget),
              let content = widget.window?.contentView
        else { return }
        let point = click.location(in: content)
        // The guest counts from the top left corner of the window's content.
        let top = content.isFlipped ? point.y : content.bounds.height - point.y
        onEvent?(id, Self.contextMenu, "{\"x\":\(point.x),\"y\":\(top)}")
    }
}

extension MacPointer: NSGestureRecognizerDelegate {
    /// Gives a Control-click to the menu it opens, and not to a pressable's own recognizer as well.
    func gestureRecognizer(
        _ recognizer: NSGestureRecognizer, shouldAttemptToRecognizeWith event: NSEvent
    ) -> Bool {
        guard let click = recognizer as? NSClickGestureRecognizer, let view = click.view,
              click.buttonMask == Self.primaryButton
        else { return true }
        let control = event.modifierFlags.contains(.control)

        return click.target === self ? control : !(control && opensMenu(view))
    }
}
