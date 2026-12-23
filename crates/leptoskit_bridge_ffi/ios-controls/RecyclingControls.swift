import LeptosKitBridge
import UIKit

/// What a view kept for reuse brings to the next element that gets it.
extension UIKitControls {
    func recyclingControls() throws {
        LayerMotion.reduceMotionOverride = false
        defer { LayerMotion.reduceMotionOverride = nil }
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
        func create(_ id: Int, _ kind: String, _ props: String, index: Int) -> String {
            """
            {"Create":{"id":\(id),"kind":"\(kind)","props":\(props)}},
            {"InsertChild":{"parent":1,"child":\(id),"index":\(index)}},
            {"UpdateLayout":{"id":\(id),"x":0,"y":0,"width":200,"height":44}}
            """
        }
        // As `animate-pulse` arrives.
        let pulse = """
        {"text":"Loading","animation":{"keyframes":{"frames":[{"offset":0.5,"opacity":0.5}],\
        "duration_ms":2000,"iterations":"infinite","easing":"linear"}}}
        """
        try render("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}},
        \(create(2, "view", pulse, index: 0)), \(create(3, "text", pulse, index: 1))
        """)
        let pulsing = host.subviews.first?.subviews ?? []
        record(
            pulsing.count == 2 && pulsing.allSatisfy { $0.layer.animationKeys()?.isEmpty == false },
            "a view and a label pulse while something loads")

        try render("""
        {"RemoveChild":{"parent":1,"child":2}}, {"Delete":{"id":2}},
        {"RemoveChild":{"parent":1,"child":3}}, {"Delete":{"id":3}}
        """)
        let label = #"{"text":"Save"}"#
        try render(create(4, "view", "{}", index: 0) + "," + create(5, "text", label, index: 1))
        let next = host.subviews.first?.subviews ?? []
        record(
            next.count == 2 && zip(next, pulsing).allSatisfy { $0 === $1 },
            "the next elements get the views that were kept")
        record(
            next.allSatisfy { $0.layer.animationKeys() == nil },
            "a view leaves its animations behind when the next element gets it")
    }
}
