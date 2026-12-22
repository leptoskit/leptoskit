@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// Tooltips, hovering and context menus, driven by the events AppKit gives a window.
@Suite(.serialized)
@MainActor
struct MacPointerTests {
    private struct Event: Equatable { let node: Int; let kind: UInt32; let text: String }

    /// Entering or leaving one tracking area. The window server makes the real ones.
    private final class Crossing: NSEvent {
        var area: NSTrackingArea?
        override var trackingArea: NSTrackingArea? { area }
    }

    /// Covers a widget so that clicks reach it while the test runner is not the active application.
    private final class FirstMouse: NSView {
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    }

    @MainActor
    private final class Scene {
        let window: NSWindow
        let renderer: MacWidgetRenderer
        var events: [Event] = []

        init(_ mutations: String) throws {
            _ = NSApplication.shared
            window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled],
                backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            let view = NSView()
            window.contentView = view
            renderer = MacWidgetRenderer(view: view)
            renderer.onEvent = { [weak self] in self?.events.append(Event(node: $0, kind: $1, text: $2)) }
            try render(mutations)
            // AppKit gives primary clicks only to a window on screen.
            window.alphaValue = 0
            window.orderFront(nil)
            // With Keyboard Navigation on, opening the window focuses the first button.
            events = []
        }

        deinit {
            MainActor.assumeIsolated { window.close() }
        }

        func render(_ mutations: String) throws {
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
            window.contentView?.layoutSubtreeIfNeeded()
        }

        /// Clicks at a point measured from the top left of the content, as a guest measures it.
        func click(
            left: CGFloat, top: CGFloat, _ down: NSEvent.EventType, _ up: NSEvent.EventType,
            _ flags: NSEvent.ModifierFlags = []
        ) throws {
            let content = try #require(window.contentView)
            let height = content.bounds.height
            let hit = try #require(content.hitTest(NSPoint(x: left, y: content.isFlipped ? top : height - top)))
            let cover = FirstMouse(frame: hit.bounds)
            hit.addSubview(cover)
            defer { cover.removeFromSuperview() }

            for type in [down, up] {
                let event = try #require(NSEvent.mouseEvent(
                    with: type, location: NSPoint(x: left, y: height - top), modifierFlags: flags,
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                    context: nil, eventNumber: 0, clickCount: 1, pressure: type == down ? 1 : 0))
                window.sendEvent(event)
            }
        }

        func cross(_ id: Int, entered: Bool) throws {
            let area = try #require(renderer.widgets[id]?.trackingAreas.first)
            let event = Crossing()
            event.area = area
            let owner = try #require(area.owner as? NSObject)
            _ = owner.perform(NSSelectorFromString(entered ? "mouseEntered:" : "mouseExited:"), with: event)
        }
    }

    private func scene(_ kind: String, _ props: String) throws -> Scene {
        try Scene("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":400,"height":300}},
        {"Create":{"id":2,"kind":"\(kind)","props":\(props)}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"UpdateLayout":{"id":2,"x":20,"y":40,"width":100,"height":50}}
        """)
    }

    @Test func tooltipsFollowTheirProperty() throws {
        let scene = try scene("view", #"{"tooltip":"Copy the link"}"#)
        #expect(scene.renderer.widgets[2]?.toolTip == "Copy the link")

        try scene.render(#"{"UpdateProps":{"id":2,"props":{"tooltip":"Copied"}}}"#)
        #expect(scene.renderer.widgets[2]?.toolTip == "Copied")

        try scene.render(#"{"UpdateProps":{"id":2,"props":{}}}"#)
        #expect(scene.renderer.widgets[2]?.toolTip == nil)
    }

    @Test func hoveringReportsEnteringAndLeaving() throws {
        let scene = try scene("view", #"{"tracks_hover":"handler"}"#)
        try scene.cross(2, entered: true)
        try scene.cross(2, entered: false)
        #expect(scene.events == [
            Event(node: 2, kind: MacPointer.hover, text: #"{"entered":true}"#),
            Event(node: 2, kind: MacPointer.hover, text: #"{"entered":false}"#)
        ])

        try scene.render(#"{"UpdateProps":{"id":2,"props":{}}}"#)
        #expect(scene.renderer.widgets[2]?.trackingAreas.isEmpty == true)
    }

    /// Scrolling moves a row without resizing it, so AppKit has to keep the area on the part that shows.
    @Test func hoveringStillReportsAfterItsScrollViewScrolls() throws {
        let scene = try Scene("""
        {"Create":{"id":1,"kind":"scroll_view","props":{}}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":400,"height":300}},
        {"Create":{"id":2,"kind":"view","props":{"tracks_hover":"handler"}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":400,"height":900}}
        """)
        let row = try #require(scene.renderer.widgets[2])
        let area = try #require(row.trackingAreas.first)
        #expect(area.options.contains(.inVisibleRect))

        try scene.render(#"{"UpdateProps":{"id":1,"props":{"scroll_offset":{"x":0,"y":200}}}}"#)
        let scroll = try #require(scene.renderer.widgets[1] as? NSScrollView)
        #expect(scroll.contentView.bounds.minY == 200)
        #expect(row.trackingAreas == [area])

        scene.events = []
        try scene.cross(2, entered: true)
        #expect(scene.events == [Event(node: 2, kind: MacPointer.hover, text: #"{"entered":true}"#)])
    }

    @Test(arguments: ["view", "pressable"])
    func rightAndControlClicksAskForTheMenu(_ kind: String) throws {
        let menu = Event(node: 2, kind: MacPointer.contextMenu, text: #"{"x":30.0,"y":60.0}"#)

        let right = try scene(kind, #"{"tracks_context_menu":true,"accessibility_label":"Row"}"#)
        try right.click(left: 30, top: 60, .rightMouseDown, .rightMouseUp)
        #expect(right.events == [menu])

        let control = try scene(kind, #"{"tracks_context_menu":true,"accessibility_label":"Row"}"#)
        try control.click(left: 30, top: 60, .leftMouseDown, .leftMouseUp, .control)
        #expect(control.events == [menu])
    }

    @Test func plainClicksAskForNoMenu() throws {
        let scene = try scene("pressable", #"{"tracks_context_menu":true,"accessibility_label":"Row"}"#)
        try scene.click(left: 30, top: 60, .leftMouseDown, .leftMouseUp)
        #expect(scene.events.contains { $0.kind == 0 })
        #expect(!scene.events.contains { $0.kind == MacPointer.contextMenu })
    }

    /// A row's menu opens from anywhere in the row, and opening it presses nothing.
    @Test func controlClickOnAPressableOpensTheMenuAroundIt() throws {
        let scene = try scene("view", #"{"tracks_context_menu":true}"#)
        try scene.render("""
        {"Create":{"id":3,"kind":"pressable","props":{"accessibility_label":"Open"}}},
        {"InsertChild":{"parent":2,"child":3,"index":0}},
        {"UpdateLayout":{"id":3,"x":0,"y":0,"width":50,"height":50}}
        """)
        try scene.click(left: 30, top: 60, .leftMouseDown, .leftMouseUp, .control)
        #expect(scene.events.map(\.kind) == [MacPointer.contextMenu])
        #expect(scene.events.first?.node == 2)

        scene.events = []
        try scene.click(left: 30, top: 60, .leftMouseDown, .leftMouseUp)
        #expect(scene.events.contains { $0.node == 3 && $0.kind == 0 })
        #expect(!scene.events.contains { $0.kind == MacPointer.contextMenu })
    }

    @Test func widgetsThatDoNotAskReportNoMenu() throws {
        let scene = try scene("view", "{}")
        try scene.click(left: 30, top: 60, .rightMouseDown, .rightMouseUp)
        try scene.click(left: 30, top: 60, .leftMouseDown, .leftMouseUp, .control)
        #expect(scene.events.isEmpty)
    }
}
