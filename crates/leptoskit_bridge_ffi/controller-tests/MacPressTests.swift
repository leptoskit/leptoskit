@testable import LeptosKitMacControllers
import AppKit
import Foundation
import LeptosKitBridge
import Testing

/// What VoiceOver and other assistive technology find of a pressable.
@Suite(.serialized)
@MainActor
struct MacPressTests {
    @MainActor
    private final class Scene {
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        let renderer: MacWidgetRenderer
        var events: [UInt32] = []

        init(_ props: String) throws {
            _ = NSApplication.shared
            renderer = MacWidgetRenderer(view: host)
            renderer.onEvent = { [weak self] _, kind, _ in self?.events.append(kind) }
            try render("""
            {"Create":{"id":1,"kind":"pressable","props":\(props)}},
            {"Create":{"id":2,"kind":"text","props":{"text":"Collect screens"}}},
            {"InsertChild":{"parent":1,"child":2,"index":0}},
            {"UpdateLayout":{"id":1,"x":0,"y":0,"width":200,"height":40}}
            """)
        }

        func update(_ props: String) throws {
            try render("{\"UpdateProps\":{\"id\":1,\"props\":\(props)}}")
        }

        func press() throws -> NSView { try #require(renderer.widgets[1]) }

        private func render(_ mutations: String) throws {
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
    }

    @Test func pressablesAreButtonsNamedByTheirLabel() throws {
        let scene = try Scene(#"{"accessibility_label":"Collect"}"#)
        let press = try scene.press()
        #expect(press.isAccessibilityElement())
        #expect(press.accessibilityLabel() == "Collect")
        #expect(press.accessibilityRole() == .button)
        #expect(press.accessibilitySubrole() == nil)
        #expect(press.accessibilityChildren()?.isEmpty == true)

        #expect(press.accessibilityPerformPress())
        #expect(scene.events == [0])
    }

    /// VoiceOver opens an empty menu over the new page when a link changes it at once.
    @Test func linksFollowOnceVoiceOverIsDoneWithThePress() throws {
        let scene = try Scene(#"{"accessibility_label":"Open room 12","aria":{"role":"link"}}"#)
        let press = try scene.press()
        #expect(press.accessibilityRole() == .link)
        #expect(press.accessibilityPerformPress())
        #expect(press.accessibilityPerformPress())
        #expect(scene.events.isEmpty)

        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.5))
        #expect(scene.events == [0])
    }

    @Test func disabledPressablesStayFoundButCannotBePressed() throws {
        let scene = try Scene(#"{"accessibility_label":"Collect","enabled":false}"#)
        let press = try scene.press()
        #expect(press.isAccessibilityElement())
        #expect(!press.isAccessibilityEnabled())
        #expect(!press.accessibilityPerformPress())
        #expect(scene.events.isEmpty)
    }

    @Test func hiddenPressablesComeBackWhenTheyAreShownAgain() throws {
        let scene = try Scene(#"{"accessibility_label":"Collect","aria":{"aria_hidden":true}}"#)
        let press = try scene.press()
        #expect(!press.isAccessibilityElement())

        try scene.update(#"{"accessibility_label":"Collect"}"#)
        #expect(press.isAccessibilityElement())
        #expect(press.accessibilityRole() == .button)
    }

    @Test(arguments: [true, false])
    func switchesReportWhatNSSwitchReports(_ isOn: Bool) throws {
        let native = NSSwitch()
        native.state = isOn ? .on : .off
        let scene = try Scene("""
        {"accessibility_label":"Collect","aria":{"role":"switch","aria_checked":"\(isOn)"}}
        """)
        let press = try scene.press()
        #expect(press.isAccessibilityElement())
        #expect(press.accessibilityRole() == native.accessibilityRole())
        #expect(press.accessibilitySubrole() == native.accessibilitySubrole())
        #expect(Self.value(press) == (isOn ? 1 : 0))
        #expect(Self.value(press) == Self.value(native))
        #expect(press.accessibilityPerformPress())
        #expect(scene.events == [0])

        // A pressable that stops being a switch is a plain button again.
        try scene.update(#"{"accessibility_label":"Collect"}"#)
        #expect(press.accessibilityRole() == .button)
        #expect(press.accessibilitySubrole() == nil)
        #expect(Self.value(press) == nil)
    }

    /// The value as the number it is: Swift declares every view's value as optional, but some as text.
    private static func value(_ view: NSView) -> Int? {
        (view.perform(NSSelectorFromString("accessibilityValue"))?.takeUnretainedValue() as? NSNumber)?.intValue
    }
}
