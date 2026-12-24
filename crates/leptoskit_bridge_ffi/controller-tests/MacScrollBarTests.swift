@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// Scroll bars that take room from the content, as they do on a Mac with a mouse.
@Suite(.serialized)
@MainActor
struct MacScrollBarTests {
    @MainActor
    private final class Scene {
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        let renderer: MacWidgetRenderer

        init() throws {
            _ = NSApplication.shared
            renderer = MacWidgetRenderer(view: host)
            try render("""
            {"Create":{"id":1,"kind":"scroll_view","props":{}}},
            {"UpdateLayout":{"id":1,"x":0,"y":0,"width":200,"height":100}},
            {"Create":{"id":2,"kind":"view","props":{}}},
            {"InsertChild":{"parent":1,"child":2,"index":0}}
            """)
            try scroll().scrollerStyle = .legacy
        }

        func scroll() throws -> MacScrollView { try #require(renderer.widgets[1] as? MacScrollView) }

        func showContent(width: CGFloat, height: CGFloat) throws {
            try render("{\"UpdateLayout\":{\"id\":2,\"x\":0,\"y\":0,\"width\":\(width),\"height\":\(height)}}")
        }

        private func render(_ mutations: String) throws {
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
    }

    @Test func onlyTheBarThatIsNeededShows() throws {
        let scene = try Scene()
        let scroll = try scene.scroll()
        let bar = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)

        // The layout has left the bar's width free.
        try scene.showContent(width: 200 - bar, height: 400)
        #expect(scroll.verticalScroller?.isHidden == false)
        #expect(scroll.horizontalScroller?.isHidden == true)
        #expect(scroll.contentSize == CGSize(width: 200 - bar, height: 100))
        #expect(scroll.documentView?.frame.size == CGSize(width: 200 - bar, height: 400))

        try scene.showContent(width: 200, height: 60)
        #expect(scroll.verticalScroller?.isHidden == true)
        #expect(scroll.horizontalScroller?.isHidden == true)
        #expect(scroll.documentView?.frame.size == CGSize(width: 200, height: 100))

        try scene.showContent(width: 500, height: 400)
        #expect(scroll.verticalScroller?.isHidden == false)
        #expect(scroll.horizontalScroller?.isHidden == false)
        #expect(scroll.documentView?.frame.size == CGSize(width: 500, height: 400))
    }

    @Test func theKeyboardPassesOverTheBars() throws {
        let scene = try Scene()
        let scroll = try scene.scroll()
        try scene.showContent(width: 500, height: 400)

        for bar in [scroll.verticalScroller, scroll.horizontalScroller, MacTextArea().verticalScroller] {
            let bar = try #require(bar)
            #expect(!bar.acceptsFirstResponder)
            #expect(!bar.canBecomeKeyView)
        }
    }
}
