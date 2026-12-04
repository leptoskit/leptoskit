@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// A control whose app draws its own focus indicator gets no AppKit focus ring, and a field the app
/// paints keeps none of AppKit's own chrome inside the painted frame.
@Suite(.serialized)
@MainActor
struct MacFocusTests {
    private struct Event { let node: Int; let kind: UInt32 }

    private static let focusEvent: UInt32 = 3
    private static let blurEvent: UInt32 = 4

    /// A painted field that draws its own focus shows neither a bezel, a fill, nor a focus ring.
    @Test func paintedFieldThatDrawsItsFocusHasNoRingOrInnerBox() throws {
        let (_, field) = try render(props: #"{"background":0,"extra":{"focus_ring":{"Str":"drawn"}}}"#)

        #expect(!field.isBezeled)
        #expect(!field.isBordered)
        #expect(!field.drawsBackground)
        #expect(field.focusRingType == .none)
    }

    /// A painted field without a drawn indicator loses its inner box but keeps the system ring, so
    /// keyboard focus never goes unseen.
    @Test func paintedFieldWithoutDrawnFocusKeepsTheSystemRing() throws {
        let (_, field) = try render(props: #"{"background":0}"#)

        #expect(!field.isBezeled)
        #expect(!field.drawsBackground)
        #expect(field.focusRingType != .none)
    }

    /// A plain field keeps AppKit's own look.
    @Test func plainFieldKeepsItsBezelAndRing() throws {
        let (_, field) = try render(props: "{}")

        #expect(field.isBezeled)
        #expect(field.drawsBackground)
        #expect(field.focusRingType != .none)
    }

    /// Focus is reported when the field gains it, not at the first keystroke, and only once.
    @Test func fieldReportsFocusWhenItGainsItAndBlurWhenEditingEnds() throws {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 240), styleMask: [.titled],
            backing: .buffered, defer: true)
        let view = NSView()
        window.contentView = view
        let renderer = MacWidgetRenderer(view: view)
        var events: [Event] = []
        renderer.onEvent = { node, kind, _ in events.append(Event(node: node, kind: kind)) }
        try renderer.render(decode(transaction(props: #"{"extra":{"focus_ring":{"Str":"drawn"}}}"#)))
        let field = try #require(view.subviews.first?.subviews.first as? NSTextField)

        #expect(window.makeFirstResponder(field))
        renderer.controlTextDidBeginEditing(
            Notification(name: NSControl.textDidBeginEditingNotification, object: field))
        #expect(events.map(\.kind) == [Self.focusEvent])
        #expect(events.first?.node == 2)

        renderer.controlTextDidEndEditing(
            Notification(name: NSControl.textDidEndEditingNotification, object: field))
        #expect(events.map(\.kind) == [Self.focusEvent, Self.blurEvent])
    }

    /// A button that draws its own focus gets no AppKit focus ring.
    @Test func buttonThatDrawsItsFocusHasNoRing() throws {
        let view = NSView()
        let renderer = MacWidgetRenderer(view: view)
        try renderer.render(decode("""
        {"version":1,"root":1,"mutations":[
          {"Create":{"id":1,"kind":"View","props":{}}},
          {"Create":{"id":2,"kind":"Button","props":{"text":"Save","background":0,
            "extra":{"focus_ring":{"Str":"drawn"}}}}},
          {"Create":{"id":3,"kind":"Button","props":{"text":"Cancel"}}},
          {"InsertChild":{"parent":1,"child":2}},
          {"InsertChild":{"parent":1,"child":3}}
        ]}
        """))
        let root = try #require(view.subviews.first)
        let drawn = try #require(root.subviews.first as? NSButton)
        let plain = try #require(root.subviews.last as? NSButton)

        #expect(drawn.focusRingType == .none)
        #expect(!drawn.isBordered)
        #expect(plain.focusRingType != .none)
        #expect(plain.isBordered)
    }

    private func render(props: String) throws -> (MacWidgetRenderer, NSTextField) {
        let view = NSView()
        let renderer = MacWidgetRenderer(view: view)
        try renderer.render(decode(transaction(props: props)))
        let field = try #require(view.subviews.first?.subviews.first as? NSTextField)

        return (renderer, field)
    }

    private func transaction(props: String) -> String {
        """
        {"version":1,"root":1,"mutations":[
          {"Create":{"id":1,"kind":"View","props":{}}},
          {"Create":{"id":2,"kind":"TextInput","props":\(props)}},
          {"InsertChild":{"parent":1,"child":2}},
          {"UpdateLayout":{"id":2,"x":0,"y":0,"width":200,"height":28}}
        ]}
        """
    }

    private func decode(_ source: String) throws -> Transaction {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase

        return try decoder.decode(Transaction.self, from: Data(source.utf8))
    }
}
