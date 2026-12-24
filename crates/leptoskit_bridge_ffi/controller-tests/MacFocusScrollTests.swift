@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// What a page does when the keyboard reaches a control that is out of sight.
@Suite(.serialized)
@MainActor
struct MacFocusScrollTests {
    /// A page with a field at its top, a control far below, and a page of its own at the end with one more.
    /// Bars that float leave it all of its size, and bars that stay take some, which the system can change
    /// at any time.
    @Test(
        arguments: ["button", "text_input", "text_area", "checkbox", "slider"], [NSScroller.Style.overlay, .legacy])
    func aPageScrollsToTheControlWithFocus(_ kind: String, _ bars: NSScroller.Style) throws {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 300), styleMask: [.titled], backing: .buffered,
            defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 300))
        window.contentView = host
        let renderer = MacWidgetRenderer(view: host)
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let json = """
        {"version":1,"root":1,"mutations":[
        {"Create":{"id":1,"kind":"scroll_view","props":{}}},
        {"Create":{"id":2,"kind":"text_input","props":{"accessibility_label":"Top"}}},
        {"Create":{"id":3,"kind":"\(kind)","props":{"accessibility_label":"Below"}}},
        {"Create":{"id":4,"kind":"scroll_view","props":{}}},
        {"Create":{"id":5,"kind":"\(kind)","props":{"accessibility_label":"Inside"}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":1,"child":3,"index":1}},
        {"InsertChild":{"parent":1,"child":4,"index":2}},
        {"InsertChild":{"parent":4,"child":5,"index":0}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":300,"height":300}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":300,"height":40}},
        {"UpdateLayout":{"id":3,"x":0,"y":1000,"width":300,"height":40}},
        {"UpdateLayout":{"id":4,"x":0,"y":1500,"width":300,"height":100}},
        {"UpdateLayout":{"id":5,"x":0,"y":400,"width":300,"height":40}}]}
        """
        try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        let page = try #require(renderer.widgets[1] as? NSScrollView)
        let inner = try #require(renderer.widgets[4] as? NSScrollView)

        for scroll in [page, inner] {
            scroll.scrollerStyle = bars
            scroll.tile()
        }
        let (height, innerHeight) = (page.contentView.bounds.height, inner.contentView.bounds.height)
        #expect((height == 300) == (bars == .overlay))

        func top(of scroll: NSScrollView, afterFocusOn id: Int) throws -> CGFloat {
            let widget = try #require(renderer.widgets[id])
            #expect(window.makeFirstResponder((widget as? MacTextArea)?.text ?? widget))

            return scroll.contentView.bounds.minY
        }

        let offsets = try [
            top(of: page, afterFocusOn: 2), top(of: page, afterFocusOn: 3), top(of: inner, afterFocusOn: 5),
            page.contentView.bounds.minY, top(of: page, afterFocusOn: 2)
        ]
        // The control ends 1040 from the top, and there is room for its focus ring. The page inside starts at
        // 1500 and shows its own end, where the page around it ends too.
        #expect(offsets == [0, 1044 - height, 440 - innerHeight, min(1504 + innerHeight, 1600) - height, 0])
    }
}
