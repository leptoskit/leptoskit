@testable import LeptosKitMacControllers
import AppKit
import Foundation
import Testing

@Suite(.serialized)
@MainActor
struct MacControlTests {
    private func transaction(_ changes: String) throws -> Transaction {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let json = "{\"version\":1,\"root\":1,\"mutations\":[\(changes)]}"
        return try decoder.decode(Transaction.self, from: Data(json.utf8))
    }

    /// The app may show something else after each letter, without ever giving the field a value.
    @Test func aFieldWithoutAValueKeepsWhatThePersonTyped() throws {
        let host = NSView()
        let renderer = MacWidgetRenderer(view: host, devtools: nil)
        try renderer.render(transaction("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"Create":{"id":2,"kind":"text_input","props":{}}},
        {"Create":{"id":3,"kind":"password_input","props":{}}},
        {"Create":{"id":4,"kind":"text_area","props":{}}},
        {"InsertChild":{"parent":1,"child":2}},
        {"InsertChild":{"parent":1,"child":3}},
        {"InsertChild":{"parent":1,"child":4}}
        """))
        let field = try #require(renderer.widgets[2] as? NSTextField)
        let password = try #require(renderer.widgets[3] as? NSTextField)
        let area = try #require(renderer.widgets[4] as? MacTextArea)
        func shown(with props: String) throws -> [String] {
            let updates = [2, 3, 4].map { "{\"UpdateProps\":{\"id\":\($0),\"props\":\(props)}}" }
            try renderer.render(transaction(updates.joined(separator: ",")))

            return [field.stringValue, password.stringValue, area.text.string]
        }

        field.stringValue = "hi"
        password.stringValue = "hi"
        area.text.string = "hi"
        #expect(try shown(with: "{\"placeholder\":\"Name\"}") == ["hi", "hi", "hi"])
        #expect(try shown(with: "{\"value\":\"Ada\"}") == ["Ada", "Ada", "Ada"])
        // The app takes its value away, so the fields start empty.
        #expect(try shown(with: "{}") == ["", "", ""])
        renderer.close()
    }

    @Test func selectionProposalsRestoreAndAcceptSynchronousGuestState() throws {
        let host = NSView()
        let renderer = MacWidgetRenderer(view: host, devtools: nil)
        try renderer.render(transaction("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"Create":{"id":2,"kind":"switch","props":{}}},
        {"Create":{"id":3,"kind":"checkbox","props":{}}},
        {"Create":{"id":4,"kind":"radio","props":{"checked":true}}},
        {"InsertChild":{"parent":1,"child":2}},
        {"InsertChild":{"parent":1,"child":3}},
        {"InsertChild":{"parent":1,"child":4}}
        """))
        let toggle = try #require(renderer.widgets[2] as? NSSwitch)
        let check = try #require(renderer.widgets[3] as? NSButton)
        let radio = try #require(renderer.widgets[4] as? NSButton)
        var events: [String] = []
        renderer.onEvent = { id, kind, payload in events.append("\(id):\(kind):\(payload)") }

        toggle.performClick(nil)
        #expect(events.last == "2:6:{\"checked\":true}")
        #expect(toggle.state == .off)
        check.performClick(nil)
        #expect(events.last == "3:6:{\"checked\":true}")
        #expect(check.state == .off)
        radio.performClick(nil)
        #expect(events.last == "4:6:{\"checked\":true}")
        #expect(radio.state == .on)
        var error: Error?
        renderer.onEvent = { id, _, payload in
            do {
                try renderer.render(transaction("{\"UpdateProps\":{\"id\":\(id),\"props\":\(payload)}}"))
            } catch let caught { error = caught }
        }
        toggle.performClick(nil)
        #expect(toggle.state == .on)
        toggle.performClick(nil)
        #expect(toggle.state == .off)
        check.performClick(nil)
        #expect(check.state == .on)
        check.performClick(nil)
        #expect(check.state == .off)
        #expect(error == nil)

        // Half ticked, a box still proposes the opposite of its own state.
        for checked in [true, false] {
            let mixed = "{\"checked\":\(checked),\"extra\":{\"indeterminate\":{\"Bool\":true}}}"
            try renderer.render(transaction("{\"UpdateProps\":{\"id\":3,\"props\":\(mixed)}}"))
            #expect(check.state == .mixed)
            check.performClick(nil)
            #expect(check.state == (checked ? .off : .on))
            #expect(!check.allowsMixedState)
        }
        #expect(error == nil)
        renderer.close()
        toggle.performClick(nil)
        #expect(error == nil)
    }

    @Test func aSelectChoosesNothingByItself() throws {
        let renderer = MacWidgetRenderer(view: NSView(), devtools: nil)
        let options = """
        [{"value":"no","label":"Norway","group":"Europe"},{"value":"ng","label":"Nigeria","group":"Africa"},
        {"value":"ng2","label":"Nigeria","group":"Africa"},
        {"value":"aq","label":"Antarctica","group":"Africa","disabled":true}]
        """
        func props(_ value: String) -> String {
            "{\(value)\"placeholder\":\"Pick one\",\"select_options\":\(options)}"
        }
        try renderer.render(transaction("{\"Create\":{\"id\":1,\"kind\":\"select\",\"props\":\(props(""))}}"))
        let select = try #require(renderer.widgets[1] as? NSPopUpButton)
        var events: [String] = []
        renderer.onEvent = { _, _, payload in events.append(payload) }

        #expect(select.titleOfSelectedItem == "Pick one")
        #expect(select.itemTitles == ["Pick one", "Europe", "Norway", "Africa", "Nigeria", "Nigeria", "Antarctica"])
        #expect(select.item(at: 0)?.isHidden == true)
        #expect(select.item(at: 2)?.isEnabled == true)
        #expect(select.item(at: 6)?.isEnabled == false)

        select.selectItem(at: 4)
        select.sendAction(select.action, to: select.target)
        #expect(events == ["ng"])
        #expect(select.titleOfSelectedItem == "Pick one", "the app has not taken it yet")

        try renderer.render(transaction(
            "{\"UpdateProps\":{\"id\":1,\"props\":\(props("\"value\":\"ng2\","))}}"))
        #expect(select.indexOfSelectedItem == 4)
        #expect(select.numberOfItems == 6)
        renderer.close()
    }

    @Test func sliderAndProgressApplyGuestValues() throws {
        let host = NSView()
        let renderer = MacWidgetRenderer(view: host, devtools: nil)
        try renderer.render(transaction("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"Create":{"id":2,"kind":"slider","props":{"slider":{"min":10,"max":20,"value":12,"step":2}}}},
        {"Create":{"id":3,"kind":"linear_progress_indicator","props":{"progress":{"determinate":0.75}}}},
        {"Create":{"id":4,"kind":"activity_indicator","props":{"running":false}}}
        """))
        let slider = try #require(renderer.widgets[2] as? NSSlider)
        let progress = try #require(renderer.widgets[3] as? NSProgressIndicator)
        let activity = try #require(renderer.widgets[4] as? NSProgressIndicator)
        #expect(slider.doubleValue == 12 && slider.minValue == 10 && slider.maxValue == 20)
        #expect(progress.doubleValue == 0.75 && !progress.isIndeterminate)

        #expect(activity.style == .spinning)
        var payloads: [String] = []
        renderer.onEvent = { _, kind, text in
            #expect(kind == 7)
            payloads.append(text)
        }
        slider.doubleValue = 15.7
        slider.sendAction(slider.action, to: slider.target)
        #expect(payloads == ["{\"value\":16.0}"])
        #expect(slider.doubleValue == 12)
        #expect(slider.accessibilityPerformIncrement())
        #expect(payloads.last == "{\"value\":14.0}")
        #expect(slider.accessibilityPerformDecrement())
        #expect(payloads.last == "{\"value\":10.0}")
        try renderer.render(transaction("""
        {"UpdateProps":{"id":2,"props":{"enabled":false}}},
        {"UpdateProps":{"id":3,"props":{"progress":"indeterminate"}}}
        """))
        slider.sendAction(slider.action, to: slider.target)
        #expect(payloads.count == 3 && !slider.isEnabled)
        #expect(progress.isIndeterminate)
    }
}
