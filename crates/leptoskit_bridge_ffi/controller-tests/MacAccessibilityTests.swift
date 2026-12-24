@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// What VoiceOver finds of the roles and states an app declares on plain views, text and pressables.
@Suite(.serialized)
@MainActor
struct MacAccessibilityTests {
    @MainActor
    private final class Scene {
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        let renderer: MacWidgetRenderer

        init(mutations: String) throws {
            _ = NSApplication.shared
            renderer = MacWidgetRenderer(view: host)
            try render(mutations)
        }

        convenience init(_ kind: String, _ props: String) throws {
            try self.init(mutations: """
            {"Create":{"id":1,"kind":"\(kind)","props":\(props)}},
            {"Create":{"id":2,"kind":"text","props":{"text":"Inside"}}},
            {"InsertChild":{"parent":1,"child":2,"index":0}},
            {"UpdateLayout":{"id":1,"x":0,"y":0,"width":200,"height":40}}
            """)
        }

        convenience init(control kind: String) throws {
            try self.init(mutations: """
            {"Create":{"id":1,"kind":"\(kind)","props":{"accessibility_label":"Name"}}},
            {"UpdateLayout":{"id":1,"x":0,"y":0,"width":200,"height":40}}
            """)
        }

        func update(_ props: String) throws {
            try render("{\"UpdateProps\":{\"id\":1,\"props\":\(props)}}")
        }

        func view() throws -> NSView { try #require(renderer.widgets[1]) }

        private func render(_ mutations: String) throws {
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
    }

    /// A table of two columns, whose second row starts with a header of its own.
    private func planets() throws -> (scene: Scene, cells: [String: NSView]) {
        var mutations = [String]()
        var ids = [String: Int]()

        func add(_ id: Int, _ role: String, in parent: Int?, _ text: String = "") {
            mutations.append("""
            {"Create":{"id":\(id),"kind":"\(text.isEmpty ? "view" : "text")",\
            "props":{"text":"\(text)","aria":{"role":"\(role)"}}}}
            """)

            if let parent { mutations.append("{\"InsertChild\":{\"parent\":\(parent),\"child\":\(id),\"index\":99}}") }

            if !text.isEmpty { ids[text] = id }
        }
        add(1, "table", in: nil)
        add(2, "row", in: 1)
        add(3, "columnheader", in: 2, "Planet")
        add(4, "columnheader", in: 2, "Moons")
        add(5, "row", in: 1)
        add(6, "rowheader", in: 5, "Mars")
        add(7, "cell", in: 5, "2")
        let scene = try Scene(mutations: mutations.joined(separator: ","))

        return (scene, ids.compactMapValues { scene.renderer.widgets[$0] })
    }

    @Test func aTableSaysWhereItsCellsAre() throws {
        let (scene, cells) = try planets()
        let table = try scene.view()
        let (header, mars, moons) = try (
            #require(cells["Moons"]), #require(cells["Mars"]), #require(cells["2"]))
        #expect(table.accessibilityRole() == .table)
        #expect(table.accessibilityRows()?.count == 2)
        #expect(table.accessibilityColumnCount() == 2)
        #expect(table.accessibilityCell(forColumn: 1, row: 1) as? NSView === moons)
        #expect(table.accessibilityColumnHeaderUIElements()?.count == 2)

        #expect(moons.accessibilityRowIndexRange() == NSRange(location: 1, length: 1))
        #expect(moons.accessibilityColumnIndexRange() == NSRange(location: 1, length: 1))
        #expect(moons.accessibilityColumnHeaderUIElements() as? [NSView] == [header])
        #expect(moons.accessibilityRowHeaderUIElements() as? [NSView] == [mars])
        #expect(header.accessibilityColumnHeaderUIElements()?.isEmpty == true, "it would be said twice")
    }

    /// VoiceOver says a header before each cell of its column.
    @Test func aHeaderWithAControlIsSaidInWords() throws {
        let scene = try Scene(mutations: """
        {"Create":{"id":1,"kind":"view","props":{"aria":{"role":"table"}}}},
        {"Create":{"id":2,"kind":"view","props":{"aria":{"role":"row"}}}},
        {"Create":{"id":3,"kind":"view","props":{"aria":{"role":"columnheader"}}}},
        {"Create":{"id":4,"kind":"pressable","props":{"accessibility_label":"Moons"}}},
        {"Create":{"id":5,"kind":"view","props":{"aria":{"role":"row"}}}},
        {"Create":{"id":6,"kind":"text","props":{"text":"2","aria":{"role":"cell"}}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":2,"child":3,"index":0}},
        {"InsertChild":{"parent":3,"child":4,"index":0}},
        {"InsertChild":{"parent":1,"child":5,"index":1}},
        {"InsertChild":{"parent":5,"child":6,"index":0}}
        """)
        let cell = try #require(scene.renderer.widgets[6])
        let headers = try #require(cell.accessibilityColumnHeaderUIElements() as? [NSAccessibilityElement])
        #expect(headers.map { $0.accessibilityValue() as? String } == ["Moons"])
        #expect(headers.first?.accessibilityRole() == .staticText)
        let table = try scene.view()
        let header = try #require(scene.renderer.widgets[3])
        #expect(table.accessibilityColumnHeaderUIElements() as? [NSView] == [header])
    }

    /// VoiceOver would say how far along the slider is: "25%" for 3 of 1 to 9.
    @Test func aSliderSaysItsNumber() throws {
        let days = #""slider":{"min":1,"max":9,"step":1,"value":3}"#
        let scene = try Scene("slider", "{\(days)}")
        let slider = try scene.view()
        #expect(slider.accessibilityValueDescription() == "3")
        try scene.update("{\(days),\"aria\":{\"aria_value_text\":\"3 days\"}}")
        #expect(slider.accessibilityValueDescription() == "3 days")
        #expect((slider.accessibilityValue() as Any? as? NSNumber)?.doubleValue == 3)
    }

    @Test func onlyATableOffersRows() throws {
        let (scene, cells) = try planets()
        let table = try scene.view()
        let rows = #selector(NSView.accessibilityRows), place = #selector(NSView.accessibilityRowIndexRange)
        #expect(table.isAccessibilitySelectorAllowed(rows) && !table.isAccessibilitySelectorAllowed(place))
        let cell = try #require(cells["2"])
        #expect(cell.isAccessibilitySelectorAllowed(place) && !cell.isAccessibilitySelectorAllowed(rows))

        let plain = try Scene("view", #"{"accessibility_label":"Settings"}"#).view()
        #expect(!plain.isAccessibilitySelectorAllowed(rows))
    }

    @Test func aHintIsReadByItsNameOrItsWords() throws {
        let scene = try Scene("view", #"{"aria":{"role":"tooltip"}}"#)
        let view = try scene.view()
        #expect(view.spokenWords == "Inside")

        try scene.update(#"{"accessibility_label":"Saves a copy first","aria":{"role":"tooltip"}}"#)
        #expect(view.spokenWords == "Saves a copy first")

        // The renderer is told of each view and text that something around it hides.
        let hidden = try Scene(mutations: #"""
        {"Create":{"id":1,"kind":"view","props":{"accessibility_label":"Hint","aria":{"aria_hidden":true}}}},
        {"Create":{"id":2,"kind":"text","props":{"text":"Inside","aria":{"aria_hidden":true}}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}}
        """#)
        #expect(try hidden.view().spokenWords.isEmpty)
    }

    @Test func namedViewsAreGroupsUnlessTheirRoleReadsAsOneThing() throws {
        let scene = try Scene("view", #"{"accessibility_label":"Settings"}"#)
        let view = try scene.view()
        #expect(view.isAccessibilityElement())
        #expect(view.accessibilityRole() == .group)
        #expect(view.accessibilityChildren()?.isEmpty == false)

        try scene.update(#"{"accessibility_label":"4 of 5 stars","aria":{"role":"img"}}"#)
        #expect(view.accessibilityRole() == .image)
        #expect(view.accessibilityChildren()?.isEmpty == true)

        try scene.update(#"{"accessibility_label":"Delete?","aria":{"role":"alertdialog","aria_modal":true}}"#)
        #expect(view.accessibilityChildren()?.isEmpty == false)
        #expect(view.isAccessibilityModal())

        try scene.update("{}")
        #expect(!view.isAccessibilityElement())
        #expect(!view.isAccessibilityModal())
    }

    @Test func closedAndOpenControlsSaySo() throws {
        let scene = try Scene("pressable", #"{"accessibility_label":"More","aria":{"aria_expanded":true}}"#)
        let press = try scene.view()
        #expect(press.isAccessibilityExpanded())
        try scene.update(#"{"accessibility_label":"More","aria":{"aria_expanded":false,"aria_required":true}}"#)
        #expect(!press.isAccessibilityExpanded())
        #expect(press.isAccessibilityRequired())
        try scene.update(#"{"accessibility_label":"More"}"#)
        #expect(!press.isAccessibilityRequired())
    }

    @Test func tabsAndTogglesReportWhatAppKitReports() throws {
        let scene = try Scene("pressable", """
        {"accessibility_label":"Files","aria":{"role":"tab","aria_selected":true}}
        """)
        let press = try scene.view()
        #expect(press.accessibilityRole() == .radioButton)
        #expect(press.accessibilitySubrole()?.rawValue == "AXTabButton")
        #expect(Self.value(press) == 1)

        let native = NSButton(title: "Bold", target: nil, action: nil)
        native.setButtonType(.pushOnPushOff)
        native.state = .on
        try scene.update(#"{"accessibility_label":"Bold","aria":{"aria_pressed":"true"}}"#)
        #expect(press.accessibilityRole() == native.cell?.accessibilityRole())
        #expect(press.accessibilitySubrole() == native.cell?.accessibilitySubrole())
        #expect(Self.value(press) == 1)

        try scene.update(#"{"accessibility_label":"Home","aria":{"role":"link","aria_current":"page"}}"#)
        #expect(press.accessibilityRole() == .link)
        #expect(press.isAccessibilitySelected())
        #expect(Self.value(press) == nil)
    }

    /// Most of AppKit's controls leave what they are to their cell, and say of themselves that they are unknown.
    @Test(arguments: [
        "button", "text_input", "password_input", "number_input", "select", "radio", "checkbox", "switch", "slider",
        "color_picker", "image"
    ])
    func aDescribedControlIsStillWhatItIs(_ kind: String) throws {
        let scene = try Scene(control: kind)
        let view = try scene.view()
        let cell: any NSAccessibilityProtocol = (view as? NSControl)?.cell ?? view
        let (role, subrole) = (cell.accessibilityRole(), cell.accessibilitySubrole())
        #expect(role != .unknown)

        try scene.update(#"{"accessibility_label":"Name","aria":{"aria_description":"Help"}}"#)
        #expect(view.accessibilityRole() == role)
        #expect(view.accessibilitySubrole() == subrole)
        #expect(view.accessibilityHelp() == "Help")
    }

    /// What VoiceOver walks through where the view is.
    @Test(arguments: [
        "button", "text_input", "password_input", "text_area", "select", "radio", "checkbox", "switch", "slider",
        "color_picker", "image", "vector", "linear_progress_indicator"
    ])
    func aHiddenControlLeavesNothingBehind(_ kind: String) throws {
        let scene = try Scene(control: kind)
        let view = try scene.view()
        #expect(NSAccessibility.unignoredChildren(from: [view]).count == 1)

        try scene.update(#"{"aria":{"aria_hidden":true}}"#)
        #expect(NSAccessibility.unignoredChildren(from: [view]).isEmpty)

        try scene.update(#"{"accessibility_label":"Name"}"#)
        #expect(NSAccessibility.unignoredChildren(from: [view]).count == 1)
    }

    @Test func aTextAreaIsKnownByItsName() throws {
        let scene = try Scene(control: "text_area")
        try scene.update("""
        {"accessibility_label":"Notes","placeholder":"Anything else?","aria":{"aria_required":true}}
        """)
        let area = try #require(scene.view() as? MacTextArea)
        #expect(area.text.accessibilityLabel() == "Notes")
        #expect(area.text.accessibilityPlaceholderValue() == "Anything else?")
        #expect(area.text.accessibilityRole() == .textArea)
        #expect(area.text.isAccessibilityRequired())
        #expect(area.accessibilityLabel() == nil, "it would be said twice")
    }

    /// `Tabs` makes buttons, and the tab bar of an app makes pressables.
    @Test func aTabListKnowsItsTabs() throws {
        let scene = try Scene(mutations: #"""
        {"Create":{"id":1,"kind":"view","props":{"accessibility_label":"Pages","aria":{"role":"tablist"}}}},
        {"Create":{"id":2,"kind":"view","props":{}}},
        {"Create":{"id":3,"kind":"pressable","props":{"accessibility_label":"Read","aria":{"role":"tab"}}}},
        {"Create":{"id":4,"kind":"button","props":{"text":"Press","aria":{"role":"tab"}}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":2,"child":3,"index":0}},
        {"InsertChild":{"parent":1,"child":4,"index":1}}
        """#)
        let list = try scene.view(), selector = #selector(NSView.accessibilityTabs)
        #expect(list.isAccessibilitySelectorAllowed(selector))
        let tabs = try #require(list.accessibilityTabs() as? [NSObject])
        #expect(tabs.first is PressView)
        #expect(tabs.last is NSButtonCell)
        #expect(tabs == NSAccessibility.unignoredChildren(from: list.accessibilityChildren() ?? []) as? [NSObject])

        try scene.update(#"{"accessibility_label":"Pages"}"#)
        #expect(!list.isAccessibilitySelectorAllowed(selector))
    }

    @Test func textCanBeAHeadingOrHidden() throws {
        let scene = try Scene("text", #"{"text":"Title","aria":{"role":"heading","aria_level":2}}"#)
        let text = try scene.view()
        #expect(text.accessibilityRole()?.rawValue == "AXHeading")
        #expect(text.accessibilityLabel() == "Title")
        #expect(Self.value(text) == 2)

        try scene.update(#"{"text":"Title","aria":{"aria_hidden":true}}"#)
        #expect(!text.isAccessibilityElement())

        try scene.update(#"{"text":"Title"}"#)
        #expect(text.isAccessibilityElement())
        #expect(text.accessibilityRole() == .staticText)
        #expect(text.accessibilityValue() as? String == "Title")
    }

    /// The value as the number it is: Swift declares every view's value as optional, but some as text.
    private static func value(_ view: NSView) -> Int? {
        (view.perform(NSSelectorFromString("accessibilityValue"))?.takeUnretainedValue() as? NSNumber)?.intValue
    }
}
