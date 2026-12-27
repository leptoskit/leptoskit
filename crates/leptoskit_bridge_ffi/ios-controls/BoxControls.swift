import LeptosKitBridge
import UIKit

/// How the UIKit renderer fits text, padding, and switches into the boxes layout gives them.
extension UIKitControls {
    func boxControls() throws {
        try reusedLabels()
        try paddedText()
        try placeholderColors()
        try fittedSwitch()
        try readableSwitch()
    }

    /// The first and last point row and the first point column that a view draws in, inside its own box.
    private struct Ink: Equatable {
        let top: CGFloat
        let bottom: CGFloat
        let left: CGFloat
    }

    private func ink(_ view: UIView) -> Ink? {
        let scale = 3
        let format = UIGraphicsImageRendererFormat()
        format.scale = CGFloat(scale)
        format.preferredRange = .standard
        let image = UIGraphicsImageRenderer(size: view.bounds.size, format: format).image { context in
            UIColor.white.setFill()
            context.fill(view.bounds)
            view.layer.render(in: context.cgContext)
        }

        guard let bitmap = image.cgImage, let data = bitmap.dataProvider?.data as Data? else { return nil }

        var rows: [Int] = [], columns: [Int] = []

        for row in 0..<bitmap.height {
            for column in 0..<bitmap.width {
                let pixel = row * bitmap.bytesPerRow + column * bitmap.bitsPerPixel / 8

                if data[pixel + 1] < 128 {
                    rows.append(row)
                    columns.append(column)
                }
            }
        }

        guard let top = rows.min(), let bottom = rows.max(), let left = columns.min() else { return nil }

        return Ink(
            top: CGFloat(top) / CGFloat(scale), bottom: CGFloat(bottom + 1) / CGFloat(scale),
            left: CGFloat(left) / CGFloat(scale))
    }

    /// Renders mutations into a fresh host, handing `body` the host and a function that renders more.
    private func rendering(_ body: (UIView, (String) throws -> Void) throws -> Void) throws {
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
        window?.rootViewController?.view.addSubview(host)
        let renderer = MobileWidgetRenderer(view: host, devtools: nil)
        defer { renderer.close(); host.removeFromSuperview() }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase

        try body(host) { mutations in
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
    }

    private static let page = """
    {"Create":{"id":1,"kind":"view","props":{}}},
    {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}}
    """

    private func place(_ id: Int, _ kind: String, _ props: String, width: CGFloat, height: CGFloat) -> String {
        """
        {"Create":{"id":\(id),"kind":"\(kind)","props":\(props)}},
        {"InsertChild":{"parent":1,"child":\(id),"index":0}},
        {"UpdateLayout":{"id":\(id),"x":0,"y":0,"width":\(width),"height":\(height)}}
        """
    }

    /// A label reused from text with a line height, or changed from it, draws plain text as a new one does.
    private func reusedLabels() throws {
        let titled = #"{"text":"Welcome","font_size":24,"line_height":{"fixed":33},"color":255}"#
        let plain = #"{"text":"STEP 1 OF 2","font_size":12,"font_weight":"semibold","color":255}"#

        try rendering { host, render in
            try render(Self.page)
            try render(place(2, "text", plain, width: 90, height: 15))
            guard let page = host.subviews.first, let fresh = page.subviews.first as? MobileLabel,
                  let expected = ink(fresh) else {
                record(false, "a plain label draws its text")

                return
            }

            try render(#"{"UpdateProps":{"id":2,"props":\#(titled)}}"#)
            try render(#"{"UpdateProps":{"id":2,"props":\#(plain)}}"#)
            record(ink(fresh) == expected, "a label keeps no line height once its text has none")

            try render(#"{"UpdateProps":{"id":2,"props":\#(titled)}}"#)
            try render(#"{"RemoveChild":{"parent":1,"child":2}},{"Delete":{"id":2}}"#)
            try render(place(3, "text", plain, width: 90, height: 15))
            guard let reused = page.subviews.first as? MobileLabel else {
                record(false, "a label is reused")

                return
            }
            record(reused === fresh, "a deleted label is reused")
            record(ink(reused) == expected, "a reused label draws plain text whole: \(expected)")
        }
    }

    /// Text, placeholders, and typed values start at the padding the app sets on the element itself.
    private func paddedText() throws {
        let insets = #""content_insets":{"top":6,"right":10,"bottom":2,"left":20}"#

        try rendering { host, render in
            try render(Self.page)
            try render(place(2, "text", #"{"text":"HI","color":255}"#, width: 60, height: 17))
            let plain = host.subviews.first?.subviews.first.flatMap(ink)
            try render(place(3, "text", #"{"text":"HI","color":255,\#(insets)}"#, width: 90, height: 25))
            let padded = host.subviews.first?.subviews.first.flatMap(ink)

            if let plain, let padded {
                record(
                    padded.left == plain.left + 20 && padded.top == plain.top + 6,
                    "a label draws inside its padding: \(plain) then \(padded)")
            } else { record(false, "both labels draw") }

            try render(place(4, "text_input", #"{"value":"HI","color":255,\#(insets)}"#, width: 200, height: 40))
            try render(place(5, "text_area", #"{"value":"HI","color":255,\#(insets)}"#, width: 200, height: 80))
            try render(place(6, "text_area", #"{"value":"HI","color":255}"#, width: 200, height: 80))
            guard let page = host.subviews.first, let field = page.subviews[2] as? UITextField,
                  let area = page.subviews[1] as? MobileTextArea,
                  let bare = page.subviews[0] as? MobileTextArea else {
                record(false, "text fields are created")

                return
            }
            let box = CGRect(x: 20, y: 6, width: 170, height: 32)
            record(
                field.textRect(forBounds: field.bounds) == box && field.editingRect(forBounds: field.bounds) == box
                    && field.placeholderRect(forBounds: field.bounds).minX == 20,
                "a field keeps its text, caret and placeholder inside its padding")
            let start = area.caretRect(for: area.beginningOfDocument)
            record(
                abs(start.minX - 20) <= 1 && abs(start.minY - 6) <= 1,
                "an area's text starts at its padding: \(start)")
            let untouched = UITextView()
            record(
                bare.textContainerInset == untouched.textContainerInset
                    && bare.textContainer.lineFragmentPadding == untouched.textContainer.lineFragmentPadding,
                "an area without padding keeps UIKit's own")
        }
    }

    /// A placeholder is the field's own text color, faded, and the system's without one.
    private func placeholderColors() throws {
        let white = UIColor(red: 1, green: 1, blue: 1, alpha: 0.45)

        try rendering { host, render in
            try render(Self.page)
            try render(place(
                2, "text_input", #"{"placeholder":"Paste","color":4294967295}"#, width: 200, height: 40))
            try render(place(3, "text_input", #"{"placeholder":"Paste"}"#, width: 200, height: 40))
            try render(place(
                4, "text_area", #"{"placeholder":"Paste","color":4294967295}"#, width: 200, height: 80))
            guard let page = host.subviews.first, let area = page.subviews[0] as? MobileTextArea,
                  let plain = page.subviews[1] as? UITextField, let painted = page.subviews[2] as? UITextField else {
                record(false, "fields with placeholders are created")

                return
            }
            let shown = painted.attributedPlaceholder?.attribute(
                .foregroundColor, at: 0, effectiveRange: nil) as? UIColor
            record(shown == white && area.hint.textColor == white, "a placeholder is the text color, faded")
            record(painted.placeholder == "Paste", "a colored placeholder keeps its text")
            record(
                plain.attributedPlaceholder?.attribute(
                    .foregroundColor, at: 0, effectiveRange: nil) as? UIColor == .placeholderText,
                "a field without a text color keeps the system's placeholder color")
        }
    }

    /// A switch fits the box layout reserves for it, whatever size UIKit draws it at.
    private func fittedSwitch() throws {
        try rendering { host, render in
            try render(Self.page)
            try render(place(2, "switch", #"{"accessibility_label":"Wi-Fi","checked":true}"#, width: 40, height: 24))
            guard let widget = host.subviews.first?.subviews.first as? MobileSwitch else {
                record(false, "a switch is created")

                return
            }
            widget.layoutIfNeeded()
            let frame = widget.control.frame
            record(
                widget.bounds.insetBy(dx: -0.01, dy: -0.01).contains(frame) && frame.width > 30,
                "a switch stays inside its box: \(widget.control.bounds.size) drawn as \(frame)")
            record(
                widget.control.accessibilityLabel == "Wi-Fi" && !widget.isAccessibilityElement,
                "the switch itself carries the accessible name")
        }
    }

    /// A switch takes the text color, which is white on a dark screen, as its knob is.
    private func readableSwitch() throws {
        try rendering { host, render in
            try render(Self.page)
            try render(place(2, "switch", #"{"checked":true}"#, width: 40, height: 24))
            try render(place(3, "switch", #"{"checked":false,"color":4294967295}"#, width: 40, height: 24))
            // Each goes in front of the ones before it.
            try render(place(4, "switch", #"{"checked":true,"color":4294967295}"#, width: 40, height: 24))
            let switches = (host.subviews.first?.subviews ?? []).compactMap { ($0 as? MobileSwitch)?.control }

            guard switches.count == 3 else {
                record(false, "three switches are created")

                return
            }
            record(switches[0].thumbTintColor == .black, "a knob stands out from a white track")
            record(
                switches[1].thumbTintColor == nil && switches[2].thumbTintColor == nil,
                "a knob stays as UIKit draws it while the switch is off or its track is not white")
        }
    }
}
