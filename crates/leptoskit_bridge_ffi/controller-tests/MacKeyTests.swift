@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// Key presses the app hears before the view with focus does.
@Suite(.serialized)
@MainActor
struct MacKeyTests {
    private struct Press: Equatable {
        let node: Int
        let key: String
        var modifiers: Set<String> = []
    }

    @MainActor
    private final class Scene {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled],
            backing: .buffered, defer: false)
        let renderer: MacWidgetRenderer
        var presses: [Press] = []
        var events: [(node: Int, kind: UInt32)] = []
        /// The key the app has a use for.
        var takes: String?

        /// A field, and a button with a menu of two items hanging from it.
        init() throws {
            _ = NSApplication.shared
            PressView.keyboardNavigation = { false }
            window.isReleasedWhenClosed = false
            let host = NSView(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
            window.contentView = host
            renderer = MacWidgetRenderer(view: host)
            renderer.onEvent = { [weak self] node, kind, _ in self?.events.append((node, kind)) }
            renderer.onKey = { [weak self] node, press in
                guard let self, let json = try? JSONSerialization.jsonObject(with: Data(press.utf8)),
                      let press = json as? [String: Any], let key = press["key"] as? String else { return false }
                let held = Set(press.filter { ($0.value as? Bool) == true }.keys)
                presses.append(Press(node: node, key: key, modifiers: held))

                return key == takes
            }
            try render("""
            {"Create":{"id":1,"kind":"view","props":{}}},
            {"Create":{"id":2,"kind":"text_input","props":{"id":"field"}}},
            {"Create":{"id":3,"kind":"pressable","props":{"id":"button"}}},
            {"Create":{"id":4,"kind":"popover","props":{"overlay":{"open":false}}}},
            {"Create":{"id":5,"kind":"pressable","props":{"id":"first","aria":{"role":"menuitem"}}}},
            {"Create":{"id":6,"kind":"pressable","props":{"aria":{"role":"menuitem"}}}},
            {"InsertChild":{"parent":1,"child":2,"index":0}},
            {"InsertChild":{"parent":1,"child":3,"index":1}},
            {"InsertChild":{"parent":1,"child":4,"index":2}},
            {"InsertChild":{"parent":4,"child":5,"index":0}},
            {"InsertChild":{"parent":4,"child":6,"index":1}},
            {"UpdateLayout":{"id":1,"x":0,"y":0,"width":400,"height":300}},
            {"UpdateLayout":{"id":2,"x":0,"y":0,"width":200,"height":28}},
            {"UpdateLayout":{"id":3,"x":0,"y":40,"width":100,"height":28}},
            {"UpdateLayout":{"id":4,"x":0,"y":70,"width":160,"height":80}},
            {"UpdateLayout":{"id":5,"x":0,"y":0,"width":160,"height":40}},
            {"UpdateLayout":{"id":6,"x":0,"y":40,"width":160,"height":40}}
            """)
        }

        func render(_ mutations: String) throws {
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }

        /// Presses a key as the window server reports it, and returns whether the app took it.
        func type(
            _ typed: String, _ flags: NSEvent.ModifierFlags = [], plain: String? = nil, code: UInt16 = 0,
            in window: NSWindow? = nil
        ) throws -> Bool {
            let event = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                windowNumber: (window ?? self.window).windowNumber, context: nil, characters: typed,
                charactersIgnoringModifiers: plain ?? typed, isARepeat: false, keyCode: code)

            return try renderer.handleKeyDown(#require(event))
        }

        func widget(_ id: Int) throws -> NSView { try #require(renderer.widgets[id]) }
    }

    private static let down = "\u{F701}"
    private static let downCode: UInt16 = 125
    private static let escapeCode: UInt16 = 53

    @Test func aFieldKeepsOnlyTheKeysTheAppLeaves() throws {
        let scene = try Scene()
        #expect(try !scene.type("\u{1b}", code: Self.escapeCode))
        #expect(scene.presses == [Press(node: 1, key: "Escape")])

        scene.presses = []
        #expect(try scene.window.makeFirstResponder(scene.widget(2)))
        #expect(try !scene.type("a"))
        scene.takes = "ArrowDown"
        #expect(try scene.type(Self.down, [.function, .numericPad], code: Self.downCode))
        #expect(scene.presses == [Press(node: 2, key: "a"), Press(node: 2, key: "ArrowDown")])
    }

    @Test func keysHaveTheNamesABrowserGivesThem() throws {
        let scene = try Scene()
        _ = try scene.type("\u{B}", [.control], plain: "k")
        _ = try scene.type("K", [.command, .shift])
        _ = try scene.type("€", [.option], plain: "2")
        _ = try scene.type("\u{F708}", [.function], code: 96)
        // An accent that waits for its letter types nothing yet, and Clear on the keypad has no name.
        _ = try scene.type("", [.option], plain: "e")
        _ = try scene.type("\u{F739}", code: 71)
        #expect(scene.presses == [
            Press(node: 1, key: "k", modifiers: ["ctrl"]),
            Press(node: 1, key: "K", modifiers: ["meta", "shift"]),
            Press(node: 1, key: "€", modifiers: ["alt"]),
            Press(node: 1, key: "F5")
        ])
    }

    @Test func anInputMethodKeepsTheKeysItComposesWith() throws {
        let scene = try Scene()
        #expect(try scene.window.makeFirstResponder(scene.widget(2)))
        let editor = try #require(scene.window.firstResponder as? NSTextView)
        editor.setMarkedText("に", selectedRange: NSRange(location: 1, length: 0), replacementRange: NSRange())
        scene.takes = "ArrowDown"
        #expect(try !scene.type(Self.down, code: Self.downCode))
        #expect(scene.presses.isEmpty)
    }

    /// The arrow keys walk through a menu with Keyboard Navigation off, as through one of the system's.
    @Test func aMenuHasTheKeysOfItsPopover() throws {
        let scene = try Scene()
        #expect(try !scene.widget(3).acceptsFirstResponder)
        scene.window.orderFrontRegardless()
        defer { scene.window.close() }
        try scene.render("""
        {"UpdateProps":{"id":4,"props":{"overlay":{"open":true,"anchor":"button","initial_focus":"first"}}}}
        """)
        let popover = try #require((scene.widget(4) as? MacOverlayView)?.presentedWindow)
        #expect(try popover.firstResponder === scene.widget(5))

        scene.takes = "ArrowDown"
        #expect(try scene.type(Self.down, code: Self.downCode, in: popover))
        #expect(scene.presses == [Press(node: 5, key: "ArrowDown")])

        try scene.render(#"{"UpdateProps":{"id":6,"props":{"aria":{"role":"menuitem"},"focus_request":7}}}"#)
        #expect(try popover.firstResponder === scene.widget(6))

        // With nothing focused in the window behind, its keys belong to what is open.
        scene.presses = []
        #expect(scene.window.makeFirstResponder(nil))
        _ = try scene.type("\u{1b}", code: Self.escapeCode)
        #expect(scene.presses == [Press(node: 4, key: "Escape")])

        try scene.render(#"{"UpdateProps":{"id":4,"props":{"overlay":{"open":false}}}}"#)
    }

    @Test func aClosedMenuGivesTheKeyboardBack() throws {
        let scene = try Scene()
        scene.window.makeKeyAndOrderFront(nil)
        defer { scene.window.close() }
        PressView.keyboardNavigation = { true }
        let menu = """
        {"UpdateProps":{"id":4,"props":{"overlay":{"open":true,"anchor":"button","initial_focus":"first"}}}}
        """
        let closed = #"{"UpdateProps":{"id":4,"props":{"overlay":{"open":false}}}}"#
        #expect(try scene.window.makeFirstResponder(scene.widget(3)))
        try scene.render(menu)
        #expect(try (scene.widget(4) as? MacOverlayView)?.presentedWindow?.firstResponder === scene.widget(5))
        try scene.render(closed)
        #expect(try scene.window.firstResponder === scene.widget(3))

        // A click opens it without moving focus to its button, which gets the keyboard all the same.
        #expect(scene.window.makeFirstResponder(nil))
        try scene.render(menu)
        try scene.render(closed)
        #expect(try scene.window.firstResponder === scene.widget(3))

        // A field gets its caret back too.
        #expect(try scene.window.makeFirstResponder(scene.widget(2)))
        let editor = try #require(scene.window.firstResponder as? NSTextView)
        editor.insertText("Ber", replacementRange: NSRange(location: 0, length: 0))
        editor.setSelectedRange(NSRange(location: 1, length: 0))
        try scene.render(menu)
        try scene.render(closed)
        let field = try #require(scene.widget(2) as? NSTextField)
        #expect(field.currentEditor()?.selectedRange == NSRange(location: 1, length: 0))
    }

    @Test func focusingAFieldAgainKeepsItsCaret() throws {
        let scene = try Scene()
        #expect(try scene.window.makeFirstResponder(scene.widget(2)))
        let editor = try #require(scene.window.firstResponder as? NSTextView)
        editor.insertText("Berlin", replacementRange: NSRange(location: 0, length: 0))
        try scene.render(#"{"UpdateProps":{"id":2,"props":{"id":"field","focus_request":7}}}"#)
        #expect(scene.window.firstResponder === editor)
        #expect(editor.selectedRange() == NSRange(location: 6, length: 0))
    }

    /// A field that groups the digits of a number keeps its caret at the digit being typed.
    @Test func theCaretStaysAtTheTextBeingTyped() throws {
        let scene = try Scene()
        #expect(try scene.window.makeFirstResponder(scene.widget(2)))
        let editor = try #require(scene.window.firstResponder as? NSTextView)

        for (old, caret, new, expected) in [
            ("1234", 4, "1,234", 5), ("12345", 3, "12,345", 4), ("abc", 1, "ABC", 1), ("abcdef", 5, "ab", 2),
            ("cafe\u{301}", 3, "1 caf\u{E9}", 3)
        ] {
            try scene.render("{\"UpdateProps\":{\"id\":2,\"props\":{\"id\":\"field\",\"value\":\"\(old)\"}}}")
            editor.setSelectedRange(NSRange(location: caret, length: 0))
            try scene.render("{\"UpdateProps\":{\"id\":2,\"props\":{\"id\":\"field\",\"value\":\"\(new)\"}}}")
            #expect(scene.window.firstResponder === editor)
            #expect(editor.string == new)
            #expect(editor.selectedRange() == NSRange(location: expected, length: 0), "\(old) to \(new)")
        }
    }

    /// So does a text area, whose text view has the keyboard itself.
    @Test func theCaretOfAnAreaStaysAtTheTextBeingTyped() throws {
        let scene = try Scene()
        try scene.render("""
        {"Create":{"id":7,"kind":"text_area","props":{"id":"area"}}},
        {"InsertChild":{"parent":1,"child":7,"index":3}},
        {"UpdateLayout":{"id":7,"x":0,"y":160,"width":200,"height":80}}
        """)
        let text = try #require(scene.widget(7) as? MacTextArea).text
        #expect(scene.window.makeFirstResponder(text))

        for (old, caret, new, expected) in [
            ("1234", 4, "1,234", 5), ("12345", 3, "12,345", 4), ("abc", 1, "ABC", 1), ("abcdef", 5, "ab", 2)
        ] {
            try scene.render("{\"UpdateProps\":{\"id\":7,\"props\":{\"id\":\"area\",\"value\":\"\(old)\"}}}")
            text.setSelectedRange(NSRange(location: caret, length: 0))
            try scene.render("{\"UpdateProps\":{\"id\":7,\"props\":{\"id\":\"area\",\"value\":\"\(new)\"}}}")
            #expect(scene.window.firstResponder === text)
            #expect(text.string == new)
            #expect(text.selectedRange() == NSRange(location: expected, length: 0), "\(old) to \(new)")
        }
    }

    /// A list of suggestions opens under a field that goes on being typed in.
    @Test func aListLeavesTheKeyboardInItsField() throws {
        let scene = try Scene()
        scene.window.makeKeyAndOrderFront(nil)
        defer { scene.window.close() }
        #expect(try scene.window.makeFirstResponder(scene.widget(2)))
        let editor = try #require(scene.window.firstResponder as? NSTextView)
        editor.insertText("Ber", replacementRange: NSRange(location: 0, length: 0))
        scene.events = []
        // With Keyboard Navigation on, AppKit would give the keyboard to the first item.
        PressView.keyboardNavigation = { true }
        try scene.render("""
        {"UpdateProps":{"id":4,"props":{"overlay":{"open":true,"anchor":"field","initial_focus":"field"}}}}
        """)
        let overlay = try #require(scene.widget(4) as? MacOverlayView)
        #expect(overlay.isShown)
        #expect(overlay.presentedWindow?.isKeyWindow != true)
        #expect(try !scene.widget(5).acceptsFirstResponder)
        #expect(scene.window.firstResponder === editor)
        #expect(editor.selectedRange() == NSRange(location: 3, length: 0))
        #expect(scene.events.isEmpty)

        scene.takes = "ArrowDown"
        #expect(try scene.type(Self.down, code: Self.downCode))
        #expect(scene.presses == [Press(node: 2, key: "ArrowDown")])

        try scene.render(#"{"UpdateProps":{"id":4,"props":{"overlay":{"open":false}}}}"#)
        #expect(scene.window.firstResponder === editor)
    }

    @Test func keysOfAnotherWindowAreNotTheApps() throws {
        let scene = try Scene()
        let other = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 100, height: 100), styleMask: [.titled],
            backing: .buffered, defer: false)
        other.isReleasedWhenClosed = false
        scene.takes = "a"
        #expect(try !scene.type("a", in: other))
        #expect(scene.presses.isEmpty)
    }

    /// The app hears of focus it moves itself, once the transaction that moves it is applied, so it can
    /// draw its own indicator.
    @Test func focusTheAppMovesIsReported() async throws {
        let scene = try Scene()
        try scene.render(#"{"UpdateProps":{"id":2,"props":{"focus_request":7}}}"#)
        #expect(scene.events.isEmpty)
        for _ in 0..<10 where scene.events.isEmpty { await Task.yield() }
        #expect(scene.events.map(\.node) == [2])
        #expect(scene.events.map(\.kind) == [3])
    }
}
