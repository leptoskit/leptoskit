import UIKit

/// Exercises the production renderer through wire transactions and real UIKit controls.
/// Touch and navigation gestures still need separate end-to-end simulator journeys.
extension UIKitControls {
    func updateContractReports() throws {
        let cases: [(String?, String)] = [
            ("verified", "Host requirements checked."),
            ("incomplete", "Plugin availability not fully checked."),
            ("legacy", "Legacy compatibility checks only."),
            (nil, "Compatibility not reported.")
        ]
        for (wire, message) in cases {
            var object: [String: Any] = ["status": "staged", "version": "1.2.3", "build": 7]
            object["contract"] = wire
            let bytes = try JSONSerialization.data(withJSONObject: object)
            let report = try JSONDecoder().decode(NativeSyncReport.self, from: bytes)
            record(report.contract?.rawValue == wire, "update contract decodes \(wire ?? "absent")")
            record(report.message.contains(message), "update control explains \(wire ?? "absent")")
        }

        let future = Data(#"{"status":"current","version":"1","build":1,"contract":"future"}"#.utf8)
        do {
            _ = try JSONDecoder().decode(NativeSyncReport.self, from: future)
            record(false, "unknown update contract must fail decoding")
        } catch is DecodingError {
            record(true, "unknown update contract is not silently verified")
        }
    }

    func interactionControls() throws {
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
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}}
        """)
        let kinds = ["switch", "checkbox", "radio", "slider", "linear_progress_indicator",
                     "activity_indicator", "text_input", "password_input", "button"]

        for (index, kind) in kinds.enumerated() {
            let id = index + 2
            try render("""
            {"Create":{"id":\(id),"kind":"\(kind)","props":{"accessibility_label":"\(kind)"}}},
            {"InsertChild":{"parent":1,"child":\(id),"index":\(index)}},
            {"UpdateLayout":{"id":\(id),"x":0,"y":\(index * 50),"width":200,"height":44}}
            """)
        }

        let root = host.subviews[0]

        guard let toggle = (root.subviews[0] as? MobileSwitch)?.control,
              let checkbox = root.subviews[1] as? UIButton,
              let radio = root.subviews[2] as? UIButton,
              let slider = root.subviews[3] as? UISlider,
              let progress = root.subviews[4] as? LinearProgressView,
              let activity = root.subviews[5] as? UIActivityIndicatorView,
              let field = root.subviews[6] as? UITextField,
              let password = root.subviews[7] as? UITextField,
              let button = root.subviews[8] as? UIButton else {
            record(false, "all generated iOS controls create native views")

            return
        }
        let controls = InteractionWidgets(toggle: toggle, checkbox: checkbox, radio: radio,
            slider: slider, progress: progress, activity: activity, field: field, password: password, button: button)
        try selectionControls(renderer, controls, render: render)
        try valueControls(renderer, controls, render: render)
        try keyboardControls(renderer, host: host, controls: controls, render: render)
        try keyboardViewportControls()
        try lateAnswerControls()
        try numberFieldControls()
    }

    private func numberFieldControls() throws {
        for (props, keyboard, meaning) in [
            ("{}", UIKeyboardType.numbersAndPunctuation, "a number field asks for digits and a minus sign"),
            (#"{"keyboard":"number"}"#, .numberPad, "and for the keyboard the app chose, when it did")
        ] {
            let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
            let renderer = MobileWidgetRenderer(view: host, devtools: nil)
            defer { renderer.close() }
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase
            let json = """
            {"version":1,"root":1,"mutations":[{"Create":{"id":1,"kind":"number_input","props":\(props)}}]}
            """
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
            record((host.subviews.first as? UITextField)?.keyboardType == keyboard, meaning)
        }
    }

    private func keyboardViewportControls() throws {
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
        {"Create":{"id":2,"kind":"text_input","props":{}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"UpdateLayout":{"id":2,"x":16,"y":520,"width":288,"height":44}}
        """)
        guard let scroll = host.subviews.first as? UIScrollView,
              let field = scroll.subviews.first(where: { $0 is UITextField }) as? UITextField else {
            record(false, "keyboard viewport fixture creates a scroll view and editor")

            return
        }

        record(scroll.shouldGroupAccessibilityChildren, "VoiceOver goes through a scrolled page in one go")
        record(field.becomeFirstResponder(), "the lower editor receives focus")
        host.frame.size.height = 320
        try render("""
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":320}}
        """)
        record(scroll.bounds.contains(field.convert(field.bounds, to: scroll)),
            "a shrinking viewport reveals the focused editor")
        scroll.contentOffset = .zero
        try render("")
        record(scroll.contentOffset == .zero, "an unrelated render preserves manual scroll while editing")
    }

    /// A guest on its own thread answers after the person has typed on.
    private func lateAnswerControls() throws {
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
        window?.rootViewController?.view.addSubview(host)
        let renderer = MobileWidgetRenderer(view: host, devtools: nil)
        defer { renderer.close(); host.removeFromSuperview() }
        renderer.answersLater = true
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        func render(_ mutations: String) throws {
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
        func answer(_ props: String) throws { try render("{\"UpdateProps\":{\"id\":1,\"props\":\(props)}}") }
        try render("""
        {"Create":{"id":1,"kind":"text_input","props":{"value":""}}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":44}}
        """)
        guard let field = host.subviews.first as? UITextField, field.becomeFirstResponder() else {
            record(false, "the late answer fixture creates a focused text field")

            return
        }
        func cursor() -> Int? {
            field.selectedTextRange.map { field.offset(from: field.beginningOfDocument, to: $0.end) }
        }
        func shows(_ text: String, _ offset: Int) -> Bool { field.text == text && cursor() == offset }

        field.insertText("h")
        field.insertText("e")
        // The answer to the first letter arrives after the second was typed.
        try answer("{\"value\":\"h\"}")
        record(shows("he", 2), "a letter typed before the answer stays")
        try answer("{\"value\":\"he\"}")
        renderer.settleEdits()
        record(shows("he", 2), "an accepted edit leaves the text and the cursor alone")

        field.insertText("y")
        try answer("{\"value\":\"H E Y\"}")
        renderer.settleEdits()
        record(shows("H E Y", 5), "a rewritten edit shows the guest's text with the cursor at its end")

        if let middle = field.position(from: field.beginningOfDocument, offset: 3) {
            field.selectedTextRange = field.textRange(from: middle, to: middle)
        }
        field.insertText("x")
        record(shows("H Ex Y", 4), "a letter lands where the cursor is")
        renderer.settleEdits()
        record(shows("H E Y", 3), "a refused letter goes, and the cursor goes back")

        // An accent of its own, and then one in its letter: the same text to Swift, and not as long.
        try answer("{\"value\":\"cafe\\u0301\"}")

        if let beforeE = field.position(from: field.beginningOfDocument, offset: 3) {
            field.selectedTextRange = field.textRange(from: beforeE, to: beforeE)
        }
        try answer("{\"value\":\"1 caf\\u00e9\"}")
        record(shows("1 caf\u{E9}", 3), "the cursor counts an accent as the text has it")

        try answer("{\"value\":\"\"}")
        try answer("{}")
        field.insertText("mine")
        renderer.settleEdits()
        record(shows("mine", 4), "a field without a value keeps what was typed")
        try answer("{\"placeholder\":\"Name\"}")
        record(shows("mine", 4), "it also keeps it when something else about the field changes")
        try answer("{\"value\":\"Ada\"}")
        renderer.settleEdits()
        try answer("{}")
        record(shows("", 0), "a field whose value is taken away starts empty")
    }

    private func selectionControls(
        _ renderer: MobileWidgetRenderer, _ controls: InteractionWidgets, render: @escaping (String) throws -> Void
    ) throws {
        let toggle = controls.toggle, checkbox = controls.checkbox, radio = controls.radio
        var events: [InteractionEvent] = []
        renderer.onEvent = { events.append(InteractionEvent(node: $0, kind: $1, text: $2)) }
        toggle.isOn = true
        toggle.sendActions(for: .valueChanged)
        record(events.last?.kind == 6 && events.last?.text == "{\"checked\":true}", "switch proposes toggle JSON")
        record(!toggle.isOn, "unaccepted switch proposal restores committed state")
        try render("""
        {"UpdateProps":{"id":2,"props":{"checked":true}}}
        """)
        toggle.isOn = false
        toggle.sendActions(for: .valueChanged)
        record(events.last?.text == "{\"checked\":false}" && toggle.isOn, "switch proposes both directions")
        checkbox.sendActions(for: .touchUpInside)
        record(events.last?.node == 3 && events.last?.text == "{\"checked\":true}", "checkbox selects")
        try render("""
        {"UpdateProps":{"id":3,"props":{"checked":true}}},
        {"UpdateProps":{"id":4,"props":{"checked":true}}}
        """)
        checkbox.sendActions(for: .touchUpInside)
        record(events.last?.text == "{\"checked\":false}", "checkbox unselects")
        radio.sendActions(for: .touchUpInside)
        record(events.last?.node == 4 && events.last?.text == "{\"checked\":true}",
            "selected radio never proposes false")
        record(radio.accessibilityTraits.contains(.selected) && radio.accessibilityValue == nil,
            "radio exposes selection to VoiceOver")
        record(isClearInTheCorner(radio), "a chosen radio button has no box behind its circle")
        var failure: Error?
        renderer.onEvent = { id, _, payload in
            do {
                try render("{\"UpdateProps\":{\"id\":\(id),\"props\":\(payload)}}")
            } catch { failure = error }
        }
        toggle.isOn = false
        toggle.sendActions(for: .valueChanged)
        record(!toggle.isOn && failure == nil, "accepted switch proposal retains synchronous guest state")
        checkbox.sendActions(for: .touchUpInside)
        record(!checkbox.isSelected && failure == nil, "accepted checkbox proposal retains synchronous guest state")
    }

    /// Whether nothing is drawn in the corner of the button's picture, which a circle leaves free.
    private func isClearInTheCorner(_ button: UIButton) -> Bool {
        button.layoutIfNeeded()
        guard let picture = button.imageView, picture.bounds.width > 1 else { return false }
        let corner = picture.convert(picture.bounds, to: button).origin
        var pixel = [UInt8](repeating: 0, count: 4)
        return pixel.withUnsafeMutableBytes { bytes in
            guard let context = CGContext(
                data: bytes.baseAddress, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return false }
            context.translateBy(x: -corner.x, y: -corner.y)
            button.layer.render(in: context)
            return bytes[3] == 0
        }
    }

    private func valueControls(
        _ renderer: MobileWidgetRenderer, _ controls: InteractionWidgets, render: @escaping (String) throws -> Void
    ) throws {
        let slider = controls.slider, toggle = controls.toggle, activity = controls.activity
        let progress = controls.progress, button = controls.button
        var events: [InteractionEvent] = []
        renderer.onEvent = { events.append(InteractionEvent(node: $0, kind: $1, text: $2)) }
        try render("""
        {"UpdateProps":{"id":5,"props":{"slider":{"min":10,"max":20,"value":12,"step":2}}}}
        """)
        slider.value = 0.57
        slider.sendActions(for: .valueChanged)
        record(events.last?.kind == 7 && events.last?.text == "{\"value\":16.0}", "slider emits snapped range value")
        record(abs(slider.value - 0.2) < 0.001, "unaccepted slider restores committed coordinate")
        slider.accessibilityIncrement()
        record(events.last?.text == "{\"value\":14.0}", "VoiceOver increments by the configured step")
        slider.accessibilityDecrement()
        record(events.last?.text == "{\"value\":10.0}", "VoiceOver decrements by the configured step")
        let before = events.count
        try render("""
        {"UpdateProps":{"id":2,"props":{"checked":false,"enabled":false}}},
        {"UpdateProps":{"id":6,"props":{"progress":{"determinate":0.75}}}},
        {"UpdateProps":{"id":7,"props":{"running":false}}}
        """)
        toggle.sendActions(for: .valueChanged)
        record(events.count == before && !toggle.isEnabled, "disabled controls and prop updates emit no proposals")
        record(progress.accessibilityValue == "75%" && !activity.isAnimating, "progress and activity apply state")
        try render("""
        {"UpdateProps":{"id":6,"props":{"progress":"indeterminate"}}},
        {"UpdateProps":{"id":7,"props":{"running":true}}}
        """)
        record(progress.accessibilityValue == "Loading" && activity.isAnimating, "indicators can restart")
        button.sendActions(for: .touchUpInside)
        record(events.contains { $0.node == 10 && $0.kind == 0 }, "toggle-style buttons retain press events")
    }

    private func keyboardControls(
        _ renderer: MobileWidgetRenderer, host: UIView, controls: InteractionWidgets,
        render: @escaping (String) throws -> Void
    ) throws {
        let field = controls.field, password = controls.password, button = controls.button
        var events: [InteractionEvent] = []
        renderer.onEvent = { events.append(InteractionEvent(node: $0, kind: $1, text: $2)) }
        record(password.isSecureTextEntry, "password remains masked")
        field.text = "hello"
        field.sendActions(for: .editingChanged)
        record(events.last?.kind == 1 && events.last?.text == "hello", "text input emits edits")
        record(field.becomeFirstResponder(), "text field receives focus")
        record(!renderer.acceptsDismissal(from: field) && renderer.acceptsDismissal(from: button),
            "outside tap filter preserves text selection and accepts button taps")
        record(host.gestureRecognizers?.first?.cancelsTouchesInView == false,
            "keyboard dismissal does not cancel control touches")
        renderer.dismissKeyboard()
        record(!field.isFirstResponder && events.last?.kind == 4, "outside dismissal ends editing and emits blur")
        _ = field.becomeFirstResponder()
        _ = renderer.textFieldShouldReturn(field)
        record(!field.isFirstResponder && events.last?.kind == 2 && events.last?.text == "hello",
            "return dismisses and submits the current input")
        try render("""
        {"UpdateProps":{"id":9,"props":{"focused":true}}}
        """)
        record(password.isFirstResponder, "guest can focus the next field after submit")
        renderer.dismissKeyboard()
        try render("""
        {"UpdateProps":{"id":9,"props":{"focused":true,"value":"changed"}}}
        """)
        record(!password.isFirstResponder, "dismissed field does not reclaim focus on an unrelated render")
        try render("""
        {"UpdateProps":{"id":9,"props":{"focused":false}}}
        """)
        try render("""
        {"UpdateProps":{"id":9,"props":{"focused":true}}}
        """)
        record(password.isFirstResponder, "a new guest focus request still takes effect")
        let count = events.count
        renderer.close()
        button.sendActions(for: .touchUpInside)
        record(events.count == count && host.gestureRecognizers?.isEmpty == true,
            "closed renderer releases dismissal and suppresses stale events")
    }
}

struct InteractionEvent {
    let node: Int
    let kind: UInt32
    let text: String
}

private struct InteractionWidgets {
    let toggle: UISwitch
    let checkbox: UIButton
    let radio: UIButton
    let slider: UISlider
    let progress: LinearProgressView
    let activity: UIActivityIndicatorView
    let field: UITextField
    let password: UITextField
    let button: UIButton
}
