import LeptosKitBridge
import UIKit

/// What assistive technology finds in a pressable and what activating it does.
extension UIKitControls {
    func pressControls() throws {
        try pressableAccessibility()
        try switchAccessibility()
        try pressableRoles()
    }

    /// Renders one pressable around a label, handing `body` the view, the events it reports and a function
    /// that gives it new properties.
    private func pressing(
        _ props: String,
        _ body: (PressView, () -> [InteractionEvent], (String) throws -> Void) throws -> Void
    ) throws {
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
        window?.rootViewController?.view.addSubview(host)
        let renderer = MobileWidgetRenderer(view: host, devtools: nil)
        defer { renderer.close(); host.removeFromSuperview() }
        var events: [InteractionEvent] = []
        renderer.onEvent = { events.append(InteractionEvent(node: $0, kind: $1, text: $2)) }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        func render(_ mutations: String) throws {
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
        try render("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}},
        {"Create":{"id":2,"kind":"pressable","props":\(props)}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":200,"height":44}},
        {"Create":{"id":3,"kind":"text","props":{"text":"Decoration"}}},
        {"InsertChild":{"parent":2,"child":3,"index":0}},
        {"UpdateLayout":{"id":3,"x":0,"y":0,"width":100,"height":20}}
        """)

        guard let press = host.subviews.first?.subviews.first as? PressView else {
            record(false, "a pressable is created")

            return
        }
        try body(press, { events }, { try render("{\"UpdateProps\":{\"id\":2,\"props\":\($0)}}") })
    }

    private func pressableAccessibility() throws {
        try pressing(#"{"accessibility_label":"Open notes"}"#) { press, events, update in
            record(
                press.isAccessibilityElement && press.accessibilityLabel == "Open notes"
                    && press.accessibilityTraits == .button,
                "VoiceOver finds a pressable as one button named by its label")
            record(
                press.accessibilityActivate() && events().map(\.kind) == [0] && events().first?.node == 2,
                "activating a pressable with VoiceOver presses it once")
            record(
                press.gestureRecognizers?.contains { $0 is UITapGestureRecognizer } == true,
                "a finger still taps the pressable")

            try update(#"{"accessibility_label":"Open notes","enabled":false}"#)
            record(
                press.accessibilityTraits == [.button, .notEnabled] && !press.accessibilityActivate()
                    && events().count == 1,
                "a disabled pressable is dimmed and does nothing")

            try update(#"{"accessibility_label":"Open notes","aria":{"aria_hidden":true}}"#)
            record(
                !press.isAccessibilityElement && press.accessibilityElementsHidden,
                "an app can hide a pressable from assistive technology")

            try update(#"{"accessibility_label":"Open notes"}"#)
            record(
                press.isAccessibilityElement && !press.accessibilityElementsHidden
                    && press.accessibilityTraits == .button,
                "a pressable the app stops hiding is a button again")
        }
    }

    /// VoiceOver reads the toggle trait and a value of 1 or 0 as a switch that is on or off, as it does for
    /// UIKit's own switch. A simulator that has not started its accessibility runtime gives a `UISwitch` no
    /// traits or value, so there it is no reference.
    private func switchAccessibility() throws {
        let native = UISwitch()

        func reads(_ press: PressView, isOn: Bool) -> Bool {
            native.isOn = isOn
            let matches = native.accessibilityTraits.isEmpty
                || (press.accessibilityTraits == native.accessibilityTraits
                    && press.accessibilityValue == native.accessibilityValue)

            return matches && press.accessibilityTraits == [.button, .toggleButton]
                && press.accessibilityValue == (isOn ? "1" : "0")
        }

        try pressing(
            #"{"accessibility_label":"Collect","aria":{"role":"switch","aria_checked":"true"}}"#
        ) { press, events, update in
            record(
                press.isAccessibilityElement && reads(press, isOn: true),
                "a pressable with the switch role reads as a switch that is on: "
                    + "\(press.accessibilityTraits.rawValue) \(press.accessibilityValue ?? "nil"), UISwitch "
                    + "\(native.accessibilityTraits.rawValue) \(native.accessibilityValue ?? "nil")")
            record(
                press.accessibilityActivate() && events().map(\.kind) == [0],
                "activating the switch role presses it")

            try update(#"{"accessibility_label":"Collect","aria":{"role":"switch","aria_checked":"false"}}"#)
            record(reads(press, isOn: false), "a pressable with the switch role reads as a switch that is off")

            try update(#"{"accessibility_label":"Collect","aria":{"role":"button"}}"#)
            record(
                press.accessibilityTraits == .button && press.accessibilityValue == nil,
                "a pressable that is no longer a switch keeps no switch state")
        }
    }

    private func pressableRoles() throws {
        try pressing(#"{"accessibility_label":"Docs","aria":{"role":"link"}}"#) { press, _, update in
            record(press.accessibilityTraits == .link, "a pressable with the link role is a link, not a button")

            try update(#"{"accessibility_label":"Docs","aria":{"role":"tab","aria_selected":true}}"#)
            record(press.accessibilityTraits == [.button, .selected], "a selected tab is a selected button")

            try update(#"{"accessibility_label":"Docs","aria":{"role":"tab","aria_selected":false}}"#)
            record(press.accessibilityTraits == .button, "a tab no longer selected does not stay selected")
        }
    }
}
