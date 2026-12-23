@testable import LeptosKitMacControllers
import AppKit
import Foundation
import Testing

@Suite(.serialized)
@MainActor
struct MacAppearanceTests {
    /// The controller passes light or dark to the guest when it lays out, so a
    /// switch must ask for a layout even when the size stays the same.
    @Test func appearanceChangesAskForALayout() {
        let view = FlippedView(frame: NSRect(x: 0, y: 0, width: 320, height: 480))
        view.appearance = NSAppearance(named: .aqua)
        view.layoutSubtreeIfNeeded()
        #expect(!view.needsLayout)

        view.appearance = NSAppearance(named: .darkAqua)
        #expect(view.needsLayout)
    }

    /// The app's own choice reaches its native controls. The window's view goes on saying what the Mac shows,
    /// which the guest needs to know once the app follows the Mac again.
    @Test func controlsTakeTheLookTheAppChose() throws {
        let view = FlippedView(frame: NSRect(x: 0, y: 0, width: 320, height: 480))
        view.appearance = NSAppearance(named: .darkAqua)
        let renderer = MacWidgetRenderer(view: view)
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        func render(_ mutations: String) throws {
            try renderer.render(decoder.decode(
                Transaction.self, from: Data(#"{"version":1,"root":1,"mutations":[\#(mutations)]}"#.utf8)))
        }

        try render(#"""
        {"Create":{"id":1,"kind":"View","props":{"appearance":"light"}}},
        {"Create":{"id":2,"kind":"Slider","props":{}}},
        {"InsertChild":{"parent":1,"child":2}}
        """#)
        let slider = try #require(view.subviews.first?.subviews.first as? NSSlider)
        #expect(slider.effectiveAppearance.name == .aqua)
        #expect(view.effectiveAppearance.name == .darkAqua)

        // A build that does not say keeps the last choice.
        try render(#"{"UpdateProps":{"id":1,"props":{}}}"#)
        #expect(slider.effectiveAppearance.name == .aqua)
        try render(#"{"UpdateProps":{"id":1,"props":{"appearance":"system"}}}"#)
        #expect(slider.effectiveAppearance.name == .darkAqua)
    }
}
