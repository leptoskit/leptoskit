@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// Where the Tab key goes in an app whose views come and go while its window is open.
@Suite(.serialized)
@MainActor
struct MacTabKeyTests {
    private let window: NSWindow
    private let renderer: MacWidgetRenderer

    init() {
        _ = NSApplication.shared
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 300), styleMask: [.titled], backing: .buffered,
            defer: false)
        window.isReleasedWhenClosed = false
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 300))
        window.contentView = host
        renderer = MacWidgetRenderer(view: host)
    }

    /// The nodes Tab visits, one press after another.
    private func tab(_ presses: Int, back: Bool = false, in place: NSWindow? = nil) -> [Int?] {
        let window = place ?? window
        PressView.keyboardNavigation = { true }

        return (0 ..< presses).map { _ in
            // What AppKit does with the key: the text with focus hears it first.
            switch (window.firstResponder as? NSTextView, back) {
            case (let text?, false): text.insertTab(nil)
            case (let text?, true): text.insertBacktab(nil)
            case (nil, false): window.selectNextKeyView(nil)
            case (nil, true): window.selectPreviousKeyView(nil)
            }
            let editor = window.firstResponder as? NSTextView
            let focused = editor?.isFieldEditor == true ? editor?.delegate as? NSView : window.firstResponder as? NSView
            guard let view = focused else { return nil }

            return renderer.widgets.first { $0.value === view || ($0.value as? MacTextArea)?.text === view }?.key
        }
    }

    @Test func tabVisitsWhatThePageShowsNow() throws {
        defer { window.close() }
        // The window is on screen before the app draws its first page into it.
        window.orderFront(nil)
        #expect(tab(1) == [nil])
        try render("""
        {"Create":{"id":1,"kind":"scroll_view","props":{}}},
        {"Create":{"id":2,"kind":"text_input","props":{}}},
        {"Create":{"id":3,"kind":"pressable","props":{}}},
        {"Create":{"id":4,"kind":"pressable","props":{}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":1,"child":3,"index":1}},
        {"InsertChild":{"parent":1,"child":4,"index":2}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":300,"height":300}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":300,"height":40}},
        {"UpdateLayout":{"id":3,"x":0,"y":100,"width":300,"height":40}},
        {"UpdateLayout":{"id":4,"x":0,"y":200,"width":300,"height":40}}
        """, root: 1)
        #expect(tab(4) == [2, 3, 4, 2])

        // A control that comes later has its place between the others, and one that leaves has none.
        try render("""
        {"Create":{"id":5,"kind":"text_input","props":{}}},
        {"InsertChild":{"parent":1,"child":5,"index":1}},
        {"UpdateLayout":{"id":5,"x":0,"y":50,"width":300,"height":40}}
        """)
        #expect(tab(4) == [5, 3, 4, 2])
        #expect(tab(4, back: true) == [4, 3, 5, 2])
        try render("""
        {"RemoveChild":{"parent":1,"child":3}},{"Delete":{"id":3}}
        """)
        #expect(tab(3) == [5, 4, 2])
    }

    @Test func tabStaysInADialogAndVisitsWhatItShowsNow() throws {
        defer { window.close() }
        window.orderFront(nil)
        try render("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"Create":{"id":2,"kind":"text_input","props":{}}},
        {"Create":{"id":3,"kind":"modal","props":{"overlay":{"open":true}}}},
        {"Create":{"id":4,"kind":"view","props":{}}},
        {"Create":{"id":5,"kind":"text_input","props":{}}},
        {"Create":{"id":6,"kind":"pressable","props":{}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":1,"child":3,"index":1}},
        {"InsertChild":{"parent":3,"child":4,"index":0}},
        {"InsertChild":{"parent":4,"child":5,"index":0}},
        {"InsertChild":{"parent":4,"child":6,"index":1}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":300,"height":300}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":300,"height":40}},
        {"UpdateLayout":{"id":3,"x":0,"y":0,"width":300,"height":300}},
        {"UpdateLayout":{"id":4,"x":50,"y":50,"width":200,"height":200}},
        {"UpdateLayout":{"id":5,"x":0,"y":0,"width":200,"height":40}},
        {"UpdateLayout":{"id":6,"x":0,"y":50,"width":200,"height":40}}
        """, root: 1)
        let sheet = try #require((renderer.widgets[3] as? MacOverlayView)?.presentedWindow)
        sheet.makeFirstResponder(nil)
        #expect(tab(3, in: sheet) == [5, 6, 5])

        try render("""
        {"Create":{"id":7,"kind":"text_input","props":{}}},
        {"InsertChild":{"parent":4,"child":7,"index":2}},
        {"UpdateLayout":{"id":7,"x":0,"y":100,"width":200,"height":40}}
        """)
        #expect(tab(3, in: sheet) == [6, 7, 5])
    }

    @Test func tabLeavesATextArea() throws {
        defer { window.close() }
        try render("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"Create":{"id":2,"kind":"text_input","props":{}}},
        {"Create":{"id":3,"kind":"text_area","props":{"value":"One line"}}},
        {"Create":{"id":4,"kind":"text_input","props":{}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":1,"child":3,"index":1}},
        {"InsertChild":{"parent":1,"child":4,"index":2}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":300,"height":300}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":300,"height":40}},
        {"UpdateLayout":{"id":3,"x":0,"y":50,"width":300,"height":100}},
        {"UpdateLayout":{"id":4,"x":0,"y":200,"width":300,"height":40}}
        """, root: 1)
        // This time the page is there before its window is on screen, which then focuses the first field.
        window.orderFront(nil)
        window.makeFirstResponder(nil)
        #expect(tab(3) == [2, 3, 4])
        #expect(tab(2, back: true) == [3, 2])
        #expect((renderer.widgets[3] as? MacTextArea)?.text.string == "One line")
    }

    /// A page someone came to asks for focus on its heading, so VoiceOver goes there and Tab goes on from it.
    @Test func tabGoesOnFromTheHeadingOfANewPage() throws {
        defer { window.close() }
        window.orderFront(nil)
        try render("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"Create":{"id":2,"kind":"text_input","props":{}}},
        {"Create":{"id":3,"kind":"text","props":{"text":"Room 12","focus_request":7}}},
        {"Create":{"id":4,"kind":"text_input","props":{}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":1,"child":3,"index":1}},
        {"InsertChild":{"parent":1,"child":4,"index":2}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":300,"height":300}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":300,"height":40}},
        {"UpdateLayout":{"id":3,"x":0,"y":50,"width":300,"height":40}},
        {"UpdateLayout":{"id":4,"x":0,"y":100,"width":300,"height":40}}
        """, root: 1)
        let heading = try #require(renderer.widgets[3])
        #expect(window.firstResponder === heading)
        #expect(tab(3) == [4, 2, 4], "a text has the keyboard only once")
        #expect(!heading.acceptsFirstResponder)
    }

    private func render(_ mutations: String, root: Int? = nil) throws {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let place = root.map { "\"root\":\($0)," } ?? ""
        let json = "{\"version\":1,\(place)\"mutations\":[\(mutations)]}"
        try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
    }
}
