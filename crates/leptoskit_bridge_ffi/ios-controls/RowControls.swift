import LeptosKitBridge
import UIKit

/// What VoiceOver finds of a row that says itself in one sentence, and where a list stays when it gets shorter.
extension UIKitControls {
    func rowControls() throws {
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
        window?.rootViewController?.view.addSubview(host)
        let renderer = MobileWidgetRenderer(view: host, devtools: nil)
        defer { renderer.close(); host.removeFromSuperview() }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        func render(_ mutations: String) throws {
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
        try render("""
        {"Create":{"id":1,"kind":"scroll_view","props":{}}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}},
        {"Create":{"id":2,"kind":"view","props":{"accessibility_label":"Groceries, £394 left"}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":320,"height":2000}},
        {"Create":{"id":3,"kind":"view","props":{}}},
        {"InsertChild":{"parent":2,"child":3,"index":0}},
        {"UpdateLayout":{"id":3,"x":0,"y":0,"width":320,"height":44}},
        {"Create":{"id":4,"kind":"text","props":{"text":"£394","aria":{"aria_hidden":true}}}},
        {"InsertChild":{"parent":3,"child":4,"index":0}},
        {"UpdateLayout":{"id":4,"x":0,"y":0,"width":100,"height":20}}
        """)

        guard let scroll = host.subviews.first as? UIScrollView, let row = scroll.subviews.first(where: {
            $0.accessibilityLabel == "Groceries, £394 left"
        }) else {
            record(false, "a row in a list is created")

            return
        }
        record(row.isAccessibilityElement, "VoiceOver reads a row whose parts are hidden by its label")

        try render(#"{"UpdateProps":{"id":4,"props":{"text":"£394"}}}"#)
        record(!row.isAccessibilityElement, "a labelled group with a part to read is opened up")

        try render(#"{"UpdateProps":{"id":4,"props":{"text":"£394","aria":{"aria_hidden":true}}}}"#)
        record(row.isAccessibilityElement, "it is read as one again once its parts are hidden")

        try render(#"{"UpdateProps":{"id":2,"props":{"accessibility_label":"Row","aria":{"role":"listitem"}}}}"#)
        record(row.isAccessibilityElement, "so is one with the role of a list item")

        try render(#"{"UpdateProps":{"id":2,"props":{"accessibility_label":"Row","aria":{"aria_hidden":true}}}}"#)
        record(!row.isAccessibilityElement, "a row the app hides is not read")

        scroll.contentOffset = CGPoint(x: 0, y: 1300)
        try render(#"{"UpdateLayout":{"id":2,"x":0,"y":0,"width":320,"height":800}}"#)
        record(
            scroll.contentOffset.y <= 800 + scroll.adjustedContentInset.bottom - 640,
            "a list that gets shorter shows its end, not the empty space below it")
    }
}
