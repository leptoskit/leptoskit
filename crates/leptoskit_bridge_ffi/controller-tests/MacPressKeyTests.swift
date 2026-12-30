@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// Reaching and pressing a pressable without the mouse.
@Suite(.serialized)
@MainActor
struct MacPressKeyTests {
    private static let press: UInt32 = 0
    private static let focus: UInt32 = 3
    private static let blur: UInt32 = 4

    @MainActor
    private final class Scene {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled],
            backing: .buffered, defer: true)
        let renderer: MacWidgetRenderer
        var events: [UInt32] = []

        init(_ props: String = "{}", keyboardNavigation: Bool = true) throws {
            _ = NSApplication.shared
            PressView.keyboardNavigation = { keyboardNavigation }
            let host = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
            window.contentView = host
            renderer = MacWidgetRenderer(view: host)
            renderer.onEvent = { [weak self] _, kind, _ in self?.events.append(kind) }
            try render("""
            {"Create":{"id":1,"kind":"pressable","props":\(props)}},
            {"UpdateLayout":{"id":1,"x":0,"y":0,"width":200,"height":40}}
            """)
        }

        func update(_ props: String) throws {
            try render("{\"UpdateProps\":{\"id\":1,\"props\":\(props)}}")
        }

        func view() throws -> PressView { try #require(renderer.widgets[1] as? PressView) }

        func type(_ key: String, _ flags: NSEvent.ModifierFlags = [], held: Bool = false) throws {
            let event = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: key,
                charactersIgnoringModifiers: key, isARepeat: held, keyCode: 0)
            try view().keyDown(with: #require(event))
        }

        private func render(_ mutations: String) throws {
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
    }

    @Test func keyboardReachesAndPressesIt() throws {
        let scene = try Scene()
        let view = try scene.view()
        #expect(view.canBecomeKeyView)
        #expect(scene.window.makeFirstResponder(view))
        #expect(scene.events == [Self.focus])

        try scene.type(" ")
        try scene.type("\r")
        #expect(scene.events == [Self.focus, Self.press, Self.press])

        #expect(scene.window.makeFirstResponder(nil))
        #expect(scene.events.last == Self.blur)
    }

    @Test func heldKeysAndShortcutsDoNotPressIt() throws {
        let scene = try Scene()
        try scene.type(" ", held: true)
        try scene.type("\r", [.command])
        try scene.type("a")
        #expect(scene.events.isEmpty)
    }

    @Test func keyboardPassesItByWithoutKeyboardNavigation() throws {
        let view = try Scene(keyboardNavigation: false).view()
        #expect(!view.acceptsFirstResponder)
        #expect(!view.canBecomeKeyView)
    }

    @Test func disablingItGivesTheKeyboardBack() throws {
        let scene = try Scene()
        let view = try scene.view()
        #expect(scene.window.makeFirstResponder(view))

        try scene.update(#"{"enabled":false}"#)
        #expect(scene.window.firstResponder !== view)
        #expect(!view.acceptsFirstResponder)
        try scene.type(" ")
        #expect(!scene.events.contains(Self.press))
    }

    @Test func itsRingFollowsWhoDrawsTheFocus() throws {
        #expect(try Scene().view().focusRingType != .none)
        #expect(try Scene(#"{"extra":{"focus_ring":{"Str":"drawn"}}}"#).view().focusRingType == .none)
    }
}
