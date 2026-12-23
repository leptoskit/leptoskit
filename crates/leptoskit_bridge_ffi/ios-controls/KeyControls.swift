import LeptosKitBridge
import UIKit

/// What a hardware keyboard does: the app hears a key before the view with focus acts on it.
/// Keys that UIKit delivers still need a simulator journey; these call what its presses end in.
extension UIKitControls {
    func keyControls() async throws {
        guard let page = window?.rootViewController else {
            record(false, "key controls need the window's controller")

            return
        }
        let animated = UIView.areAnimationsEnabled
        let hadKeyboard = PressView.hasKeyboard
        UIView.setAnimationsEnabled(false)
        PressView.hasKeyboard = { true }
        defer {
            UIView.setAnimationsEnabled(animated)
            PressView.hasKeyboard = hadKeyboard
        }
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
        page.view.addSubview(host)
        let keys = KeyScene(host)
        defer { keys.renderer.close(); host.removeFromSuperview() }
        try keys.render("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"Create":{"id":2,"kind":"text_input","props":{"id":"field"}}},
        {"Create":{"id":3,"kind":"pressable","props":{"id":"menu"}}},
        {"Create":{"id":4,"kind":"popover","props":{"overlay":{"open":false,"anchor":"menu"}}}},
        {"Create":{"id":5,"kind":"pressable","props":{"id":"first","aria":{"role":"menuitem"}}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":1,"child":3,"index":1}},
        {"InsertChild":{"parent":1,"child":4,"index":2}},
        {"InsertChild":{"parent":4,"child":5,"index":0}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":200,"height":44}},
        {"UpdateLayout":{"id":3,"x":0,"y":60,"width":200,"height":44}},
        {"UpdateLayout":{"id":4,"x":0,"y":104,"width":160,"height":44}},
        {"UpdateLayout":{"id":5,"x":0,"y":0,"width":160,"height":44}}
        """)
        let root = host.subviews[0]

        guard let field = root.subviews[0] as? UITextField, let press = root.subviews[1] as? PressView,
              let popover = root.subviews[2] as? MobileOverlayView else {
            record(false, "key controls create a field, a pressable and a popover")

            return
        }
        try await focusKeys(keys, field, press)
        try await overlayKeys(keys, popover)
        try await returnKeys(keys, field, press, popover)
        try await listKeys(keys, field, popover)
    }

    private func returnKeys(
        _ keys: KeyScene, _ field: UITextField, _ press: PressView, _ popover: MobileOverlayView
    ) async throws {
        let menu = """
        {"UpdateProps":{"id":4,"props":{"overlay":{"open":true,"anchor":"menu","initial_focus":"first"}}}}
        """
        let closed = #"{"UpdateProps":{"id":4,"props":{"overlay":{"open":false}}}}"#

        for (opener, name) in [(press, "pressable"), (field, "field")] as [(UIView, String)] {
            _ = await until { popover.controller.presentingViewController == nil }
            _ = opener.becomeFirstResponder()
            try keys.render(menu)
            _ = await until { popover.content.subviews.first?.isFirstResponder == true }
            record(!opener.isFirstResponder, "a menu takes the keyboard from the \(name)")
            try keys.render(closed)
            _ = await until { popover.controller.presentingViewController == nil }
            record(opener.isFirstResponder, "and gives it back to the \(name) when it closes")
        }
        _ = field.resignFirstResponder()
        try keys.render(menu)
        _ = await until { popover.content.subviews.first?.isFirstResponder == true }
        try keys.render(closed)
        record(press.isFirstResponder, "a menu opened by touch gives the keyboard to its button")
    }

    private func focusKeys(_ keys: KeyScene, _ field: UITextField, _ press: PressView) async throws {
        record(!keys.renderer.handleKey("Escape"), "a key the app has no use for is left to UIKit")
        record(keys.presses == ["1 Escape false"], "a key goes to the root when nothing has focus")
        keys.presses = []
        _ = field.becomeFirstResponder()
        _ = keys.renderer.handleKey("a")
        _ = keys.renderer.handleKey("k", .command)
        keys.takes = "ArrowDown"
        record(keys.renderer.handleKey("ArrowDown"), "a key the app takes ends there")
        record(
            keys.presses == ["2 a true", "2 k false", "2 ArrowDown false"],
            "keys go to the field with focus, and only its letters are typing")

        keys.events = []
        try keys.render(#"{"UpdateProps":{"id":3,"props":{"id":"menu","focus_request":1}}}"#)
        record(press.isFirstResponder && !field.isFirstResponder, "the app moves the keyboard to a pressable")
        record(keys.events.isEmpty, "focus the app moves waits until its transaction is applied")
        _ = await until { keys.events.count == 2 }
        record(keys.events.map { [$0.node, Int($0.kind)] } == [[2, 4], [3, 3]], "then the app hears of it")
        keys.events = []
        record(keys.renderer.handleKey("Enter"), "Return presses the pressable with focus")
        record(keys.events.map { [$0.node, Int($0.kind)] } == [[3, 0]], "once")
        record(press.layer.sublayers?.contains { $0.borderWidth > 0 } == true, "a ring shows where the keyboard is")
        PressView.hasKeyboard = { false }
        _ = press.resignFirstResponder()
        record(!press.becomeFirstResponder(), "without a hardware keyboard a pressable takes no focus")
        PressView.hasKeyboard = { true }
    }

    private func overlayKeys(_ keys: KeyScene, _ popover: MobileOverlayView) async throws {
        try keys.render("""
        {"UpdateProps":{"id":4,"props":{"overlay":{"open":true,"anchor":"menu","initial_focus":"first"}}}}
        """)
        let item = popover.content.subviews.first
        // UIKit gives it the keyboard once the popover is in a window, on a later turn of the run loop.
        record(await until { item?.isFirstResponder == true }, "a menu's first item has the keyboard")
        keys.presses = []
        record(keys.renderer.handleKey("ArrowDown", in: popover), "the menu hears the arrow keys")
        record(keys.presses == ["5 ArrowDown false"], "at the item with focus")
        keys.events = []
        keys.takes = "Escape"
        record(keys.renderer.handleKey("Escape", in: popover), "Escape the app takes ends there")
        keys.takes = nil
        record(!keys.renderer.handleKey("Escape", in: popover), "Escape it leaves goes on to the overlay")
        popover.controller.perform(NSSelectorFromString("dismissRequested"))
        record(keys.events.map(\.kind) == [MobileWidgetRenderer.dismiss], "which asks to close")
        try keys.render(#"{"UpdateProps":{"id":4,"props":{"overlay":{"open":false}}}}"#)
    }

    /// A list of suggestions opens under a field that goes on being typed in.
    private func listKeys(_ keys: KeyScene, _ field: UITextField, _ popover: MobileOverlayView) async throws {
        _ = await until { popover.controller.presentingViewController == nil }
        _ = field.becomeFirstResponder()
        field.text = "Ber"
        keys.events = []
        try keys.render("""
        {"UpdateProps":{"id":4,"props":{"overlay":{"open":true,"anchor":"field","initial_focus":"field"}}}}
        """)
        record(await until { popover.content.window != nil }, "the list opens")
        // UIKit moves focus on a later turn of the run loop, if it does.
        try await Task.sleep(for: .milliseconds(300))
        record(field.isFirstResponder, "the field keeps the keyboard while its list is open")
        record(keys.events.isEmpty, "and hears of no change of focus")
        field.insertText("l")
        record(field.text == "Berl", "and is typed in")
        keys.presses = []
        _ = keys.renderer.handleKey("ArrowDown")
        record(keys.presses == ["2 ArrowDown false"], "the arrow keys reach the field")
        try keys.render(#"{"UpdateProps":{"id":4,"props":{"overlay":{"open":false}}}}"#)
    }
}

/// A renderer whose app takes one key.
@MainActor
private final class KeyScene {
    let renderer: MobileWidgetRenderer
    var presses: [String] = []
    var events: [InteractionEvent] = []
    var takes: String?

    init(_ host: UIView) {
        renderer = MobileWidgetRenderer(view: host, devtools: nil)
        renderer.onEvent = { [weak self] in self?.events.append(InteractionEvent(node: $0, kind: $1, text: $2)) }
        renderer.onKey = { [weak self] node, press, typing in
            let json = try? JSONSerialization.jsonObject(with: Data(press.utf8)) as? [String: Any]
            let key = json?["key"] as? String ?? ""
            self?.presses.append("\(node) \(key) \(typing)")

            return key == self?.takes
        }
    }

    func render(_ mutations: String) throws {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
        try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
    }
}
