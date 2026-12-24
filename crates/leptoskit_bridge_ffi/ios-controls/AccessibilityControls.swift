import LeptosKitBridge
import UIKit

/// What VoiceOver finds of the roles and states an app declares on plain views, text and pressables.
extension UIKitControls {
    func accessibilityControls() throws {
        try namedViews()
        try declaredStates()
        try reusedText()
        try images()
        try nativeControls()
        try chosenOption()
        try namedFields()
        try languages()
        try tables()
    }

    /// Renders one view around another, handing `body` both and a function that gives the outer one new
    /// properties.
    private func containing(
        _ inner: String, _ kind: String, _ props: String,
        _ body: (UIView, UIView, (String) throws -> Void) throws -> Void
    ) throws {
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
        {"Create":{"id":1,"kind":"\(kind)","props":\(props)}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}},
        {"Create":{"id":2,"kind":"\(inner)","props":{"text":"Inside","accessibility_label":"Inside"}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"UpdateLayout":{"id":2,"x":0,"y":0,"width":200,"height":44}}
        """)

        guard let outer = host.subviews.first, let child = outer.subviews.first else {
            record(false, "a view and its child are created")

            return
        }
        try body(outer, child) { try render("{\"UpdateProps\":{\"id\":1,\"props\":\($0)}}") }
    }

    /// A sortable column has a button in its header, and the last cell has one too.
    private func tables() throws {
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
        window?.rootViewController?.view.addSubview(host)
        let renderer = MobileWidgetRenderer(view: host, devtools: nil)
        defer { renderer.close(); host.removeFromSuperview() }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let parts: [(id: Int, parent: Int?, kind: String, props: String)] = [
            (1, nil, "view", #"{"aria":{"role":"table"}}"#),
            (2, 1, "view", #"{"aria":{"role":"row"}}"#),
            (3, 2, "text", #"{"text":"Name","aria":{"role":"columnheader"}}"#),
            (4, 2, "view", #"{"accessibility_label":"Moons","aria":{"role":"columnheader"}}"#),
            (5, 4, "pressable", #"{"accessibility_label":"Moons"}"#),
            (6, 1, "view", "{}"),
            (7, 6, "view", #"{"aria":{"role":"row","aria_extra":{"aria-rowindex":"8"}}}"#),
            (8, 7, "view", #"{"aria":{"role":"cell"}}"#),
            (9, 8, "text", #"{"text":"Mars"}"#),
            (10, 7, "view", #"{"aria":{"role":"cell"}}"#),
            (11, 10, "pressable", #"{"accessibility_label":"Show 2 moons"}"#)
        ]
        let mutations = parts.map { part in
            let create = "{\"Create\":{\"id\":\(part.id),\"kind\":\"\(part.kind)\",\"props\":\(part.props)}}"
            let insert = part.parent.map { ",{\"InsertChild\":{\"parent\":\($0),\"child\":\(part.id),\"index\":99}}" }

            return create + (insert ?? "")
        }
        let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations.joined(separator: ","))]}"
        try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))

        guard let table = host.subviews.first as? ContainerView,
              let mars = table.accessibilityDataTableCellElement(forRow: 7, column: 0) as? ContainerView,
              let moons = table.accessibilityDataTableCellElement(forRow: 7, column: 1) as? ContainerView
        else {
            record(false, "a table finds its cells by row and column")

            return
        }
        record(
            table.accessibilityContainerType == .dataTable && table.accessibilityRowCount() == 2
                && table.accessibilityColumnCount() == 2,
            "a table counts its rows and columns")
        record(
            mars.isAccessibilityElement && mars.accessibilityLabel == "Mars",
            "a cell is one stop for the text in it")
        record(
            !moons.isAccessibilityElement && moons.accessibilityColumnRange() == NSRange(location: 1, length: 1),
            "one with a button leaves the stop to that")
        let headers = [0, 1].map { table.accessibilityHeaderElements(forColumn: $0)?.first as? UIView }
        record(headers.map { $0?.spokenWords } == ["Name", "Moons"], "each column has its header")
        let asked = (mars.superview as? ContainerView)?.accessibilityHeaderElements(forColumn: 1)?.first
        record(asked is PressView, "VoiceOver, which asks a cell's row, is told the button in the header")
    }

    private func namedFields() throws {
        try containing("text", "color_picker", ##"{"accessibility_label":"Colour","value":"#2563eb"}"##) { well, _, _ in
            record(well.accessibilityLabel == "Colour", "a color well has the app's name")
        }
        try containing("text", "text_area", #"{"placeholder":"Anything else?"}"#) { view, _, update in
            let area = view as? MobileTextArea
            record(area?.accessibilityValue == "Anything else?", "an empty text area is read with its placeholder")
            record(area?.hint.isAccessibilityElement == false, "which is not found by itself")
            try update(#"{"placeholder":"Anything else?","value":"No"}"#)
            record(area?.accessibilityValue != "Anything else?", "and not read once there is text")
        }
    }

    private func chosenOption() throws {
        let options = """
        [{"value":"no","label":"Norway","group":"Europe"},{"value":"dk","label":"Denmark","group":"Europe"},
        {"value":"ng","label":"Nigeria","group":"Africa","disabled":true},{"value":"mars","label":"Mars"}]
        """
        func props(_ others: String) -> String {
            "{\"accessibility_label\":\"Country\",\"placeholder\":\"Pick one\",\(others)\"select_options\":\(options)}"
        }
        try containing("text", "select", props("")) { view, _, update in
            guard let select = view as? MobileSelectButton else {
                record(false, "a Select is a button with a menu")

                return
            }
            record(select.accessibilityValue == "Pick one", "a Select says its placeholder beside its name")
            let groups = select.menu?.children ?? []
            record(groups.map(\.title) == ["Europe", "Africa", "Mars"], "its menu names the groups of its options")
            let nigeria = (groups[1] as? UIMenu)?.children.first as? UIAction
            record(nigeria?.attributes == .disabled, "an option can be off")
            try update(props("\"value\":\"dk\",\"aria\":{\"aria_description\":\"Where you live\"},"))
            record(select.accessibilityValue == "Denmark", "a Select says the chosen option, also with a hint")
        }
    }

    private func languages() throws {
        try containing("text", "view", #"{"extra":{"lang":{"Str":"ar"}}}"#) { view, text, update in
            record(text.accessibilityLanguage == "ar", "what an element holds is in its language")
            try update(#"{"extra":{"lang":{"Str":"fa"}}}"#)
            record(
                view.accessibilityLanguage == "fa" && text.accessibilityLanguage == "fa",
                "and follows when the language changes")
            try update("{}")
            record(text.accessibilityLanguage == nil, "without one, VoiceOver uses its own language")
        }
    }

    private func namedViews() throws {
        try containing("text", "view", #"{"accessibility_label":"Settings"}"#) { view, text, update in
            record(
                !view.isAccessibilityElement && text.isAccessibilityElement
                    && view.accessibilityContainerType == .semanticGroup,
                "a named view is a group whose text VoiceOver still finds")

            try update(#"{"accessibility_label":"Delete?","aria":{"role":"alertdialog","aria_modal":true}}"#)
            record(
                !view.isAccessibilityElement && view.accessibilityViewIsModal,
                "a named dialog keeps VoiceOver inside and shows its contents")

            try update(#"{"accessibility_label":"4 of 5 stars","aria":{"role":"img"}}"#)
            record(
                view.isAccessibilityElement && view.accessibilityTraits == .image && !view.accessibilityViewIsModal,
                "a named image is one element, whatever draws it")

            try update(#"{"accessibility_label":"Files","aria":{"role":"list"}}"#)
            record(
                !view.isAccessibilityElement && view.accessibilityContainerType == .list
                    && view.accessibilityTraits.isEmpty,
                "a list says where it starts and ends, and is no longer an image")

            try update("{}")
            record(
                !view.isAccessibilityElement && view.accessibilityContainerType == .none,
                "a view the app says nothing about is only layout")
        }
        try containing("view", "view", #"{"accessibility_label":"Online"}"#) { view, child, _ in
            record(child.isAccessibilityElement, "a named view that holds nothing is an element")
            record(!view.isAccessibilityElement, "and the named view around it is not")
        }
        let landmark = #"{"accessibility_label":"Notifications","aria":{"role":"region"}}"#
        try containing("text", "view", landmark) { region, text, _ in
            record(region.accessibilityContainerType == .landmark, "a named region is a landmark")
            text.isHidden = true
            record(
                !region.isAccessibilityElement && region.accessibilityContainerType == .none,
                "an empty one is not in the way of what it lies over")
        }
    }

    private func declaredStates() throws {
        try containing("view", "pressable", #"{"accessibility_label":"More","aria":{"aria_expanded":false}}"#
        ) { press, _, update in
            if #available(iOS 18.0, *) {
                record(press.accessibilityExpandedStatus == .collapsed, "a closed menu button is collapsed")
                try update(#"{"accessibility_label":"More","aria":{"aria_expanded":true}}"#)
                record(press.accessibilityExpandedStatus == .expanded, "an open menu button is expanded")
                try update(#"{"accessibility_label":"More"}"#)
                record(press.accessibilityExpandedStatus == .unsupported, "a plain button is neither")
            }
            try update(#"{"accessibility_label":"Bold","aria":{"aria_pressed":"true"}}"#)
            record(
                press.accessibilityTraits == [.button, .toggleButton] && press.accessibilityValue == "1",
                "a pressed toggle button is on")
            try update(#"{"accessibility_label":"Agree","aria":{"role":"checkbox","aria_checked":"false"}}"#)
            record(
                press.accessibilityTraits == [.button, .toggleButton] && press.accessibilityValue == "0",
                "a custom checkbox is off")
            try update(#"{"accessibility_label":"All","aria":{"role":"checkbox","aria_checked":"mixed"}}"#)
            record(press.accessibilityValue == "2", "a custom checkbox is half ticked")
            try update(#"{"accessibility_label":"Large","aria":{"role":"radio","aria_checked":"true"}}"#)
            record(
                press.accessibilityTraits == [.button, .selected] && press.accessibilityValue == nil,
                "the checked radio button is the selected one")
            try update(#"{"accessibility_label":"Home","aria":{"role":"link","aria_current":"page"}}"#)
            record(press.accessibilityTraits == [.link, .selected], "the link to the current page is selected")
        }
    }

    private func reusedText() throws {
        try containing("view", "text", #"{"text":"Title","aria":{"role":"heading"}}"#) { text, _, update in
            record(text.accessibilityTraits == [.staticText, .header], "text with the heading role is a heading")
            try update(#"{"text":"Body","aria":{"aria_hidden":true}}"#)
            record(!text.isAccessibilityElement && text.accessibilityElementsHidden, "hidden text is not found")
            try update(#"{"text":"Body"}"#)
            record(
                text.isAccessibilityElement && !text.accessibilityElementsHidden
                    && text.accessibilityTraits == .staticText,
                "text the app says nothing about is text again")
        }
    }

    private func images() throws {
        try containing("view", "image", #"{"accessibility_label":"A cat asleep"}"#) { image, _, update in
            record(
                image.isAccessibilityElement && image.accessibilityTraits == .image,
                "an image with a description is found as an image")
            try update("{}")
            record(!image.isAccessibilityElement, "an image without one is decoration")
            try update(#"{"accessibility_label":"A cat asleep","aria":{"aria_hidden":true}}"#)
            record(!image.isAccessibilityElement, "and so is a hidden one")
        }
    }

    /// UIKit describes its own controls only once something like VoiceOver is on, so what an app adds must
    /// not replace what they say later.
    private func nativeControls() throws {
        try containing("view", "text_input", #"{"aria":{"aria_description":"As on your card"}}"#) { field, _, update in
            record(
                field.accessibilityHint == "As on your card"
                    && field.accessibilityTraits == UITextField().accessibilityTraits,
                "a described text field is still what UIKit says it is")
            try update(#"{"aria":{"role":"searchbox"}}"#)
            record(
                field.accessibilityTraits == UITextField().accessibilityTraits.union(.searchField),
                "a search field is one too")
            try update("{}")
            record(
                field.accessibilityTraits == UITextField().accessibilityTraits && field.accessibilityHint == nil,
                "and a plain field again")
        }
        try containing("view", "switch", #"{"checked":true,"aria":{"role":"switch"}}"#) { box, _, _ in
            let control = (box as? MobileSwitch)?.control
            record(
                control?.accessibilityValue == UISwitch(on: true).accessibilityValue,
                "a switch keeps saying whether it is on")
        }
        try containing("view", "slider", #"{"slider":{"min":0,"max":100,"value":40}}"#) { slider, _, update in
            record(slider.accessibilityValue == "40", "a slider says a whole number as one")
            try update(#"{"slider":{"min":0,"max":100,"value":40},"aria":{"aria_value_text":"Quiet"}}"#)
            record(slider.accessibilityValue == "Quiet", "or the app's own words")
        }
    }
}

private extension UISwitch {
    convenience init(on isOn: Bool) {
        self.init()
        self.isOn = isOn
    }
}
