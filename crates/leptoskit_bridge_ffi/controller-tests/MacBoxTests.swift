@testable import LeptosKitMacControllers
import AppKit
import Foundation
import Testing

/// How the AppKit renderer fits text into the fields layout gives it.
@Suite(.serialized)
@MainActor
struct MacBoxTests {
    /// Where the ink of a captured view starts and ends, in points inside the view.
    private struct Ink {
        /// The margin `TextPaint.capture` leaves around the view.
        private static let margin = 8
        let left: Int
        let top: Int
        let bottom: Int

        init?(_ paint: TextPaint) {
            let inked = paint.rows.enumerated().filter { $0.element.contains { $0 < 200 } }

            guard let first = inked.first?.offset, let last = inked.last?.offset else { return nil }

            top = first - Self.margin
            bottom = last - Self.margin
            left = inked.compactMap { row in row.element.firstIndex { $0 < 200 } }.min()! / 4 - Self.margin
        }
    }

    private func widget(_ kind: String, _ props: String, width: CGFloat, height: CGFloat) throws -> NSView {
        let view = NSView()
        let renderer = MacWidgetRenderer(view: view)
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        try renderer.render(decoder.decode(Transaction.self, from: Data("""
        {"version":1,"root":1,"mutations":[
          {"Create":{"id":1,"kind":"\(kind)","props":\(props)}},
          {"UpdateLayout":{"id":1,"x":0,"y":0,"width":\(width),"height":\(height)}}
        ]}
        """.utf8)))

        return try #require(view.subviews.first)
    }

    /// A tall field centers its value and its placeholder, and puts the field editor on the same line.
    @Test(arguments: ["TextInput", "PasswordInput"])
    func tallFieldsCenterTheirText(kind: String) throws {
        for content in [#""value":"HHH""#, #""placeholder":"HHH""#] {
            let props = "{\(content),\"color\":255,\"border_width\":1}"
            let field = try #require(widget(kind, props, width: 200, height: 44) as? NSTextField)
            field.layer?.borderWidth = 0
            let ink = try #require(Ink(TextPaint.capture(field, name: "\(kind)-\(content.prefix(6).dropFirst())")))
            let above = ink.top
            let below = 43 - ink.bottom
            #expect(abs(above - below) <= 4)
        }

        let field = try #require(widget(
            kind, "{\"value\":\"HHH\",\"border_width\":1}", width: 200, height: 44) as? NSTextField)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 240, height: 80), styleMask: .titled, backing: .buffered,
            defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView?.addSubview(field)
        #expect(window.makeFirstResponder(field))
        let editor = try #require(field.currentEditor())
        let edited = editor.convert(editor.bounds, to: field)
        let drawn = try #require(field.cell).drawingRect(forBounds: field.bounds)
        #expect(abs(edited.minY - drawn.minY) <= 1)
        #expect(abs(edited.minX - drawn.minX) <= 1)
    }

    /// macOS opens its password menu under `frame.minY` as the parent view counts, so a password field
    /// fills a place of its own whose y counts upwards, wherever layout or a move puts it.
    @Test func passwordFieldsFillAPlaceThatIsNotFlipped() throws {
        let view = NSView()
        let renderer = MacWidgetRenderer(view: view)
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        func render(_ mutations: String) throws {
            try renderer.render(decoder.decode(
                Transaction.self, from: Data(#"{"version":1,"root":1,"mutations":[\#(mutations)]}"#.utf8)))
        }

        try render(#"""
        {"Create":{"id":1,"kind":"View","props":{}}},
        {"Create":{"id":2,"kind":"PasswordInput","props":{"value":"secret","border_width":1}}},
        {"Create":{"id":3,"kind":"Text","props":{"text":"Forgot it?"}}},
        {"UpdateLayout":{"id":2,"x":12,"y":30,"width":200,"height":44}},
        {"InsertChild":{"parent":1,"child":2}},
        {"InsertChild":{"parent":1,"child":3}}
        """#)
        let root = try #require(view.subviews.first)
        let field = try #require(root.subviews.first?.subviews.first as? NSSecureTextField)
        let place = try #require(field.superview)
        #expect(root.isFlipped)
        #expect(!place.isFlipped)
        #expect(place.frame == NSRect(x: 12, y: 30, width: 200, height: 44))
        #expect(field.frame == place.bounds)

        try render(#"{"UpdateLayout":{"id":2,"x":12,"y":60,"width":160,"height":50}}"#)
        #expect(place.frame == NSRect(x: 12, y: 60, width: 160, height: 50))
        #expect(field.frame == place.bounds)

        // Moved after the text, it keeps the frame it was laid out in.
        try render(#"""
        {"RemoveChild":{"parent":1,"child":2}},
        {"InsertChild":{"parent":1,"child":2}}
        """#)
        #expect(root.subviews.count == 2)
        #expect(root.subviews.last === field.superview)
        #expect(field.superview?.frame == NSRect(x: 12, y: 60, width: 160, height: 50))
        #expect(field.frame.origin == .zero)

        try render(#"{"RemoveChild":{"parent":1,"child":2}},{"Delete":{"id":2}}"#)
        #expect(root.subviews.count == 1)
        #expect(field.superview == nil)
    }

    /// A native bezelled field at its own height keeps AppKit's own placement.
    @Test func bezelledFieldsKeepTheirPlace() throws {
        let native = NSTextField(string: "Hg")
        native.font = .systemFont(ofSize: 14)
        native.sizeToFit()
        let height = native.frame.height
        let field = try #require(
            widget("TextInput", #"{"value":"Hg"}"#, width: 120, height: height) as? NSTextField)
        #expect(field.isBezeled)
        native.frame = field.frame
        let ours = try #require(field.cell).drawingRect(forBounds: field.bounds)
        let theirs = try #require(native.cell).drawingRect(forBounds: native.bounds)
        #expect(ours.minX == theirs.minX)
        #expect(abs(ours.minY - theirs.minY) <= 1)
    }
}
