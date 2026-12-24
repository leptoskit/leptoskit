import UIKit

/// Exercises a popover that leaves the keyboard with its field, as the suggestions under one do: it lies on
/// the page, where VoiceOver finds both, and keeps to the room beside the field.
extension UIKitControls {
    func suggestionControls() async throws {
        guard let page = window?.rootViewController else {
            record(false, "suggestion controls need the window's controller")

            return
        }
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
        page.view.addSubview(host)
        let scene = SuggestionScene(host)
        defer { scene.renderer.close(); host.removeFromSuperview() }
        try scene.render("""
        {"Create":{"id":1,"kind":"scroll_view","props":{}}},
        {"Create":{"id":2,"kind":"view","props":{}}},
        {"Create":{"id":3,"kind":"text_input","props":{"id":"city"}}},
        {"Create":{"id":4,"kind":"popover","props":{"overlay":{"open":false,"anchor":"city"}}}},
        {"Create":{"id":5,"kind":"pressable","props":{"accessibility_label":"Bergen"}}},
        {"Create":{"id":6,"kind":"button","props":{"text":"Next"}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":2,"child":3,"index":0}},
        {"InsertChild":{"parent":2,"child":4,"index":1}},
        {"InsertChild":{"parent":2,"child":6,"index":2}},
        {"InsertChild":{"parent":4,"child":5,"index":0}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":320,"height":2000}},
        {"UpdateLayout":{"id":3,"x":16,"y":200,"width":200,"height":44}},
        {"UpdateLayout":{"id":4,"x":16,"y":248,"width":200,"height":96}},
        {"UpdateLayout":{"id":5,"x":0,"y":0,"width":200,"height":48}},
        {"UpdateLayout":{"id":6,"x":16,"y":260,"width":200,"height":44}}
        """)

        guard let scroll = host.subviews.first as? UIScrollView, let form = scroll.subviews.first,
              let field = form.subviews.first as? UITextField, let list = form.subviews[1] as? MobileOverlayView
        else {
            record(false, "suggestion controls create a field and its list")

            return
        }
        // Keeps the on-screen keyboard, whose height differs between simulators, out of the measurements.
        field.inputView = UIView()
        try scene.open(true)
        record(list.isShown && page.presentedViewController == nil, "a list under a field is not presented")
        record(await until { field.isFirstResponder }, "its field has the keyboard")
        try placeControls(page, scene, scroll, field, list)
        pressControls(scene, field, list, next: form.subviews[2])
        try scene.open(false)
        record(!list.isShown && list.panel.superview == nil, "closing the list takes it off the page")
        record(scroll.accessibilityElements == nil, "and leaves VoiceOver its own order")
        record(field.isFirstResponder, "and leaves the keyboard with the field")
        try scene.open(true)
        try scene.render(#"{"RemoveChild":{"parent":2,"child":4}},{"Delete":{"id":4}}"#)
        record(list.panel.superview == nil, "a list that leaves the tree leaves the page")
    }

    private func placeControls(
        _ page: UIViewController, _ scene: SuggestionScene, _ scroll: UIScrollView, _ field: UITextField,
        _ list: MobileOverlayView
    ) throws {
        func place(_ view: UIView) -> CGRect { view.convert(view.bounds, to: page.view) }
        func isNear(_ one: CGFloat, _ other: CGFloat) -> Bool { abs(one - other) < 0.5 }
        func isBelow() -> Bool { isNear(place(list.panel).minY, place(field).maxY + 4) }

        record(isBelow() && isNear(place(list.panel).minX, place(field).minX), "the list starts under its field")
        record(list.panel.bounds.size == CGSize(width: 200, height: 96), "and is as large as its layout")

        try scene.render(#"{"UpdateLayout":{"id":4,"x":16,"y":248,"width":200,"height":144}}"#)
        record(list.panel.bounds.height == 144, "a list that gets longer while it is open shows all of it")

        scroll.setContentOffset(CGPoint(x: 0, y: 40), animated: false)
        record(isBelow(), "it follows its field when the page scrolls")
        scroll.setContentOffset(CGPoint(x: 0, y: 1000), animated: false)
        record(list.panel.isHidden, "and is out of sight while its field is")
        scroll.setContentOffset(.zero, animated: false)
        record(!list.panel.isHidden && isBelow(), "until it comes back")

        orderControls(scroll, field, list)
        let room = MobileOverlayPanel.room(in: scroll, of: page.view)
        try scene.render(#"{"UpdateLayout":{"id":4,"x":16,"y":248,"width":200,"height":3000}}"#)
        record(
            isBelow() && isNear(place(list.panel).maxY, room.maxY),
            "a list longer than the screen ends where the room does")
        let low = Int(room.maxY) - 60
        try scene.render("""
        {"UpdateLayout":{"id":3,"x":16,"y":\(low),"width":200,"height":44}},
        {"UpdateLayout":{"id":4,"x":16,"y":248,"width":200,"height":96}}
        """)
        record(isNear(place(list.panel).maxY, place(field).minY - 4), "a field near the bottom has its list above")
        orderControls(scroll, field, list)
    }

    private func orderControls(_ scroll: UIScrollView, _ field: UITextField, _ list: MobileOverlayView) {
        guard let next = field.superview?.subviews.last else { return }
        // The scroll view has its own indicators after what the app put in it.
        let found = (scroll.accessibilityElements ?? []).compactMap { $0 as? UIView }
        record(list.panel.superview === scroll, "the list scrolls with the page")
        record(
            found.prefix(3).map(ObjectIdentifier.init) == [field, list.panel, next].map(ObjectIdentifier.init),
            "VoiceOver finds it between its field and what follows")
        record(found.filter { $0 === list.panel }.count == 1, "and only there")
        record((scroll as? MobileScrollView)?.list === list.panel, "a finger finds it before what it covers")
    }

    private func pressControls(
        _ scene: SuggestionScene, _ field: UITextField, _ list: MobileOverlayView, next: UIView
    ) {
        let option = list.content.subviews.first as? PressView
        scene.events = []
        record(option?.accessibilityActivate() == true, "a suggestion can be pressed")
        record(scene.events.map(\.node) == [5], "and the app hears of it")
        record(
            !list.outside.isOutside(field) && !list.outside.isOutside(option) && list.outside.isOutside(next),
            "a press on the field or on a suggestion is not one outside")
        scene.events = []
        list.outside.onTouch?()
        record(scene.events.map(\.kind) == [MobileWidgetRenderer.dismiss], "a press outside asks to close the list")
        scene.events = []
        _ = list.panel.accessibilityPerformEscape()
        record(scene.events.map(\.kind) == [MobileWidgetRenderer.dismiss], "and so does the VoiceOver escape gesture")
        record(list.isShown, "the app decides")
    }
}

/// A renderer with a field and its list.
@MainActor
private final class SuggestionScene {
    let renderer: MobileWidgetRenderer
    var events: [InteractionEvent] = []

    init(_ host: UIView) {
        renderer = MobileWidgetRenderer(view: host, devtools: nil)
        renderer.onEvent = { [weak self] in self?.events.append(InteractionEvent(node: $0, kind: $1, text: $2)) }
    }

    func open(_ isOpen: Bool) throws {
        try render("""
        {"UpdateProps":{"id":4,"props":{"overlay":{"open":\(isOpen),"anchor":"city","initial_focus":"city"}}}}
        """)
    }

    func render(_ mutations: String) throws {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
        try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
    }
}
