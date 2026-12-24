import CLeptosKitBridge
import Foundation
import LeptosKitBridge
#if os(macOS)
import AppKit
typealias DevtoolsView = NSView
typealias DevtoolsColor = NSColor
typealias DevtoolsFont = NSFont
typealias DevtoolsScrollView = NSScrollView
#else
import UIKit
typealias DevtoolsView = UIView
typealias DevtoolsColor = UIColor
typealias DevtoolsFont = UIFont
typealias DevtoolsScrollView = UIScrollView
#endif

/// A node the DevTools hub asked to highlight, as the runtime places it.
struct DevtoolsHighlight: Equatable {
    /// The highlighted node.
    let node: Int
    /// The drawn view the outline goes in: the node's own, or the nearest
    /// ancestor's when the node is a layout-only container with no view.
    let anchor: Int
    /// The node's frame in the coordinates `anchor` lays its children out
    /// in; unused when `anchor` is `node`, whose own bounds are the outline.
    let frame: CGRect
}

/// An element a review outlines, with a few words about it, as the runtime
/// places it.
struct DevtoolsOutline: Decodable {
    /// What an outline means, which gives it its color.
    enum Tone: String, Decodable {
        case look, added, removed, changed

        var color: DevtoolsColor {
            switch self {
            case .look: DevtoolsColor(red: 0xc2 / 255.0, green: 0x41 / 255.0, blue: 0x0c / 255.0, alpha: 1)
            case .added: DevtoolsColor(red: 0x15 / 255.0, green: 0x80 / 255.0, blue: 0x3d / 255.0, alpha: 1)
            case .removed: DevtoolsColor(red: 0xb9 / 255.0, green: 0x1c / 255.0, blue: 0x1c / 255.0, alpha: 1)
            case .changed: DevtoolsColor(red: 0x1d / 255.0, green: 0x4e / 255.0, blue: 0xd8 / 255.0, alpha: 1)
            }
        }
    }

    let node: Int
    let anchor: Int
    let left: Double
    let top: Double
    let width: Double
    let height: Double
    let label: String
    let tone: Tone

    /// Where it goes, as for the highlight.
    var place: DevtoolsHighlight {
        DevtoolsHighlight(node: node, anchor: anchor, frame: CGRect(x: left, y: top, width: width, height: height))
    }
}

/// A button of a panel.
struct DevtoolsGuideButton: Decodable, Equatable {
    /// The name the runtime knows it by.
    let id: String
    let label: String
    /// Whether it is the choice that is on, or the button to press next.
    let strong: Bool

    private enum CodingKeys: CodingKey { case id, label, strong }

    init(from decoder: any Decoder) throws {
        let button = try decoder.container(keyedBy: CodingKeys.self)
        id = try button.decode(String.self, forKey: .id)
        label = try button.decode(String.self, forKey: .label)
        strong = try button.decodeIfPresent(Bool.self, forKey: .strong) ?? false
    }
}

/// What the hub has to say to whoever holds the phone, for a panel over the app.
struct DevtoolsGuide: Decodable, Equatable {
    let caption: String
    let title: String
    let text: String
    let choices: [DevtoolsGuideButton]
    /// What an empty field shows, when there is something to write.
    let field: String?
    let buttons: [DevtoolsGuideButton]

    private enum CodingKeys: CodingKey { case caption, title, text, choices, field, buttons }

    /// Every part can be left out.
    init(from decoder: any Decoder) throws {
        let panel = try decoder.container(keyedBy: CodingKeys.self)
        caption = try panel.decodeIfPresent(String.self, forKey: .caption) ?? ""
        title = try panel.decodeIfPresent(String.self, forKey: .title) ?? ""
        text = try panel.decodeIfPresent(String.self, forKey: .text) ?? ""
        choices = try panel.decodeIfPresent([DevtoolsGuideButton].self, forKey: .choices) ?? []
        field = try panel.decodeIfPresent(String.self, forKey: .field)
        buttons = try panel.decodeIfPresent([DevtoolsGuideButton].self, forKey: .buttons) ?? []
    }
}

/// What the runtime says to draw besides the highlight.
struct DevtoolsDrawing: Decodable {
    /// What a review outlines, the most important first.
    var outlines: [DevtoolsOutline] = []
    /// What a review says. Only a phone asks for it.
    var panel: DevtoolsGuide?

    /// Reads the runtime's answer, which is empty with nothing to draw.
    static func read() -> DevtoolsDrawing {
        NativeBuffer(taking: lk_devtools_overlay()).withUnsafeBytes { bytes in
            let drawing = bytes.isEmpty ? nil : try? JSONDecoder().decode(DevtoolsDrawing.self, from: Data(bytes))

            return drawing ?? DevtoolsDrawing()
        }
    }
}

/// The runtime's DevTools calls, apart so tests can stand in for a hub. The
/// runtime answers them on any thread.
struct DevtoolsLink {
    var highlight: () -> DevtoolsHighlight?
    var drawing: () -> DevtoolsDrawing = { DevtoolsDrawing() }
    /// Says that a button of the panel was pressed, and what its field had in it.
    var press: (String, String) -> Void = { _, _ in }
    var picking: () -> Bool
    /// Picks what a tap at a point in a drawn view's child coordinates lands
    /// on; false when the hub is not picking, so the tap is the app's.
    var pick: (Int, CGPoint) -> Bool

    /// The process's link while it reports to the hub `leptoskit dev` runs,
    /// and nil otherwise: without DevTools, renderers add no overlay at all.
    static func live() -> DevtoolsLink? {
        guard lk_devtools_active() == 1 else { return nil }

        return DevtoolsLink(
            highlight: {
                var frame = lk_devtools_frame()

                guard lk_devtools_highlight(&frame) == 1 else { return nil }

                return DevtoolsHighlight(
                    node: frame.node, anchor: frame.anchor,
                    frame: CGRect(
                        x: CGFloat(frame.anchor_x), y: CGFloat(frame.anchor_y),
                        width: CGFloat(frame.width), height: CGFloat(frame.height)))
            },
            drawing: DevtoolsDrawing.read,
            press: { button, written in
                let (name, text) = (Array(button.utf8), Array(written.utf8))
                _ = lk_devtools_press(name, name.count, text, text.count)
            },
            picking: { lk_devtools_picking() == 1 },
            pick: { view, point in lk_devtools_pick(view, Float(point.x), Float(point.y)) == 1 })
    }
}

/// One outline of a review, with its words on the top edge.
@MainActor
final class DevtoolsMark {
    let box = DevtoolsView()
    /// The words' background.
    let plate = DevtoolsView()
    #if os(macOS)
    let words = NSTextField(labelWithString: "")
    #else
    let words = UILabel()
    #endif

    init(in overlay: DevtoolsView, below highlight: DevtoolsView) {
        words.font = DevtoolsFont.systemFont(ofSize: 11, weight: .semibold)
        words.textColor = .white
        words.lineBreakMode = .byTruncatingTail
        plate.addSubview(words)

        for view in [box, plate] {
            #if os(macOS)
            view.wantsLayer = true
            overlay.addSubview(view, positioned: .below, relativeTo: highlight)
            #else
            view.isUserInteractionEnabled = false
            overlay.insertSubview(view, belowSubview: highlight)
            #endif
        }
    }

    func remove() {
        box.removeFromSuperview()
        plate.removeFromSuperview()
    }

    /// Hides the outline while its element isn't on the screen.
    func hide() {
        box.isHidden = true
        plate.isHidden = true
    }

    /// Draws `outline` around `rect`. Its words sit on the top edge, at the end
    /// where there is mostly no text, or inside it at the top of the screen.
    /// They can be wider than a small element, but stay on the screen.
    func show(_ outline: DevtoolsOutline, around rect: CGRect, in screen: CGRect) {
        let color = outline.tone.color
        box.frame = rect.insetBy(dx: -3, dy: -3)
        box.isHidden = false
        Self.paint(box, fill: color.withAlphaComponent(0x14 / 255.0), border: color, radius: 6)

        #if os(macOS)
        words.stringValue = outline.label
        #else
        words.text = outline.label
        #endif
        let size = words.intrinsicContentSize
        let width = min(size.width + 14, screen.width - 8)
        let above = rect.minY - 13
        plate.frame = CGRect(
            x: max(4, min(rect.maxX - 3 - width, screen.width - 4 - width)),
            y: above < 0 ? rect.minY : above,
            width: width, height: size.height + 4)
        plate.isHidden = outline.label.isEmpty
        words.frame = CGRect(x: 7, y: 2, width: width - 14, height: size.height)
        Self.paint(plate, fill: color, border: nil, radius: 5)
    }

    private static func paint(
        _ view: DevtoolsView, fill: DevtoolsColor, border: DevtoolsColor?, radius: CGFloat
    ) {
        #if os(macOS)
        guard let layer = view.layer else { return }
        #else
        let layer = view.layer
        #endif
        layer.backgroundColor = fill.cgColor
        layer.borderColor = border?.cgColor
        layer.borderWidth = border == nil ? 0 : 2
        layer.cornerRadius = radius
    }
}

/// Lies over everything a renderer draws: it outlines the node the hub
/// highlights and the elements a review points out, as the web agent does, and
/// while the hub picks a node it takes the next tap or click instead of the
/// app. Otherwise no event reaches it.
///
/// The highlight changes on the runtime's reporting thread, so the overlay
/// reads it ten times a second, the rate the runtime reports layout at,
/// rather than having that thread call into the main thread. What the hub says
/// in a panel comes along, and goes to `onGuide`.
@MainActor
final class DevtoolsOverlay: DevtoolsView {
    static let color = (red: 0xe5 / 255.0, green: 0.0, blue: 1.0)
    private let link: DevtoolsLink
    private let widget: (Int) -> DevtoolsView?
    private let node: (DevtoolsView) -> Int?
    /// The outline, 2 points outside the node's frame with a translucent fill.
    let outline = DevtoolsView()
    /// What a review outlines, in the order the runtime lists it.
    private(set) var marks: [DevtoolsMark] = []
    var onGuide: ((DevtoolsGuide?) -> Void)?
    private var timer: Timer?
    /// Set while finding the view under a tap, so the search looks past this overlay.
    private var searching = false

    /// `widget` finds a rendered node's view and `node` a view's node.
    init(link: DevtoolsLink, widget: @escaping (Int) -> DevtoolsView?, node: @escaping (DevtoolsView) -> Int?) {
        self.link = link
        self.widget = widget
        self.node = node
        super.init(frame: .zero)
        let (red, green, blue) = Self.color

        #if os(macOS)
        autoresizingMask = [.width, .height]
        setAccessibilityElement(false)

        outline.wantsLayer = true
        outline.layer?.borderWidth = 2
        outline.layer?.borderColor = NSColor(srgbRed: red, green: green, blue: blue, alpha: 1).cgColor
        outline.layer?.backgroundColor = NSColor(srgbRed: red, green: green, blue: blue, alpha: 0x22 / 255.0).cgColor
        #else
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        backgroundColor = .clear
        accessibilityElementsHidden = true

        outline.isUserInteractionEnabled = false
        outline.layer.borderWidth = 2
        outline.layer.borderColor = UIColor(red: red, green: green, blue: blue, alpha: 1).cgColor
        outline.backgroundColor = UIColor(red: red, green: green, blue: blue, alpha: 0x22 / 255.0)
        #endif
        outline.isHidden = true
        addSubview(outline)
    }

    required init?(coder: NSCoder) { nil }

    #if os(macOS)
    override var isFlipped: Bool { true }
    #endif

    /// Covers `host` and follows the hub until closed.
    func attach(to host: DevtoolsView) {
        frame = host.bounds
        host.addSubview(self)
        let timer = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    func close() {
        timer?.invalidate()
        timer = nil
        removeFromSuperview()
    }

    /// Moves the outlines over their elements, wherever their views have
    /// scrolled to, and hides those with nothing to outline.
    func refresh() {
        let drawing = link.drawing()
        refreshHighlight()
        refreshMarks(drawing.outlines)
        onGuide?(drawing.panel)
    }

    private func refreshMarks(_ outlines: [DevtoolsOutline]) {
        while marks.count > outlines.count { marks.removeLast().remove() }
        while marks.count < outlines.count { marks.append(DevtoolsMark(in: self, below: outline)) }

        for (mark, shown) in zip(marks, outlines) {
            if let anchor = widget(shown.anchor), let rect = place(shown.place, in: anchor),
                isOnScreen(rect, in: anchor) {
                mark.show(shown, around: rect, in: bounds)
            } else {
                mark.hide()
            }
        }
    }

    /// Whether the scroll views around `anchor` show some of `rect`, so that an
    /// element scrolled away isn't outlined over a header or a tab bar.
    private func isOnScreen(_ rect: CGRect, in anchor: DevtoolsView) -> Bool {
        var around: DevtoolsView? = anchor

        while let view = around, view !== superview {
            if view is DevtoolsScrollView, !convert(view.bounds, from: view).intersects(rect) { return false }

            around = view.superview
        }

        return bounds.intersects(rect)
    }

    private func refreshHighlight() {
        guard let highlight = link.highlight(), let anchor = widget(highlight.anchor),
            let rect = place(highlight, in: anchor)
        else {
            outline.isHidden = true

            return
        }

        outline.frame = rect.insetBy(dx: -2, dy: -2)
        outline.isHidden = false
    }

    private func place(_ highlight: DevtoolsHighlight, in anchor: DevtoolsView) -> CGRect? {
        guard anchor.window != nil, anchor.window === window else { return nil }

        if highlight.anchor == highlight.node { return convert(anchor.bounds, from: anchor) }

        return convert(highlight.frame, from: Self.content(of: anchor))
    }

    /// The view a drawn widget lays its children out in.
    private static func content(of view: DevtoolsView) -> DevtoolsView {
        #if os(macOS)

        return (view as? NSScrollView)?.documentView ?? view
        #else

        return view
        #endif
    }

    /// Picks the node under `point`, in this overlay's coordinates: the
    /// deepest drawn view there tells the runtime where, and the runtime finds
    /// the node, layout-only containers included. Returns whether it did.
    @discardableResult
    func pick(at point: CGPoint) -> Bool {
        guard let host = superview else { return false }
        searching = true

        #if os(macOS)
        // AppKit hit-tests a view with a point in its superview's coordinates.
        let hit = host.hitTest(host.superview.map { $0.convert(point, from: self) } ?? host.convert(point, from: self))
        #else
        let hit = host.hitTest(host.convert(point, from: self), with: nil)
        #endif
        searching = false

        var candidate = hit

        while let view = candidate, view !== host {
            if let id = node(view) {
                let content = Self.content(of: view)
                let found = link.pick(id, content.convert(point, from: self))
                refresh()

                return found
            }

            candidate = view.superview
        }

        return false
    }

    #if os(macOS)
    override func hitTest(_ point: NSPoint) -> NSView? {
        guard !searching, link.picking(), frame.contains(point) else { return nil }

        return self
    }

    /// The developer is usually in the browser when they pick, so the first
    /// click on the window picks rather than only activating it.
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func mouseDown(with event: NSEvent) {
        pick(at: convert(event.locationInWindow, from: nil))
    }
    #else
    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        !searching && link.picking() && super.point(inside: point, with: event)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        guard let touch = touches.first else { return }
        pick(at: touch.location(in: self))
    }
    #endif
}
