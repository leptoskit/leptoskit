import UIKit

/// Exercises `Modal` and `Popover` through wire transactions and real UIKit presentations.
/// A swipe on a sheet and a press outside a popover still need simulator touch journeys; these call
/// the delegate methods UIKit calls for them.
extension UIKitControls {
    func overlayControls() async throws {
        guard let page = window?.rootViewController else {
            record(false, "overlay controls need the window's controller")

            return
        }
        // Without animation a presentation is in place when the call returns.
        let animated = UIView.areAnimationsEnabled
        UIView.setAnimationsEnabled(false)
        defer { UIView.setAnimationsEnabled(animated) }
        let host = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 640))
        page.view.addSubview(host)
        let renderer = MobileWidgetRenderer(view: host, devtools: nil)
        defer { renderer.close(); host.removeFromSuperview() }
        var dismissed: [Int] = []
        renderer.onEvent = { node, kind, _ in
            if kind == MobileWidgetRenderer.dismiss { dismissed.append(node) }
        }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        func render(_ mutations: String) throws {
            let json = "{\"version\":1,\"root\":1,\"mutations\":[\(mutations)]}"
            try renderer.render(decoder.decode(Transaction.self, from: Data(json.utf8)))
        }
        try render("""
        {"Create":{"id":1,"kind":"view","props":{}}},
        {"Create":{"id":2,"kind":"button","props":{"id":"menu"}}},
        {"Create":{"id":3,"kind":"modal","props":{"background":255,"overlay":{"open":false}}}},
        {"Create":{"id":4,"kind":"view","props":{}}},
        {"Create":{"id":5,"kind":"popover","props":{
          "overlay":{"open":false,"anchor":"menu","placement":"above"}}}},
        {"Create":{"id":6,"kind":"text","props":{"text":"After"}}},
        {"InsertChild":{"parent":1,"child":2,"index":0}},
        {"InsertChild":{"parent":1,"child":3,"index":1}},
        {"InsertChild":{"parent":1,"child":5,"index":2}},
        {"InsertChild":{"parent":1,"child":6,"index":3}},
        {"InsertChild":{"parent":3,"child":4,"index":0}},
        {"UpdateLayout":{"id":1,"x":0,"y":0,"width":320,"height":640}},
        {"UpdateLayout":{"id":2,"x":0,"y":300,"width":80,"height":40}},
        {"UpdateLayout":{"id":3,"x":0,"y":0,"width":320,"height":640}},
        {"UpdateLayout":{"id":4,"x":32,"y":256,"width":256,"height":128}},
        {"UpdateLayout":{"id":5,"x":0,"y":200,"width":160,"height":96}}
        """)
        let root = host.subviews[0]

        guard root.subviews.count == 4, let sheet = root.subviews[1] as? MobileOverlayView,
              let hanging = root.subviews[2] as? MobileOverlayView, root.subviews[3] is UILabel else {
            record(false, "overlays keep a place in the tree between their siblings")

            return
        }
        record(sheet.isHidden && sheet.subviews.isEmpty, "an overlay's place in the tree shows nothing")
        record(!sheet.isShown && !hanging.isShown, "closed overlays are not presented")
        record(page.presentedViewController == nil, "nothing is presented while every overlay is closed")
        try await sheetControls(page, sheet, render: render) { dismissed }

        for animated in [false, true] {
            UIView.setAnimationsEnabled(animated)
            try await turnControls(page, sheet, hanging, render: render)
        }
        UIView.setAnimationsEnabled(false)
        try await introductionControls(page, sheet, render: render)
        try hintControls(page, hanging, render: render)
        dismissed.removeAll()
        try await popoverControls(page, hanging, anchor: root.subviews[0], render: render) { dismissed }
    }

    private func sheetControls(
        _ page: UIViewController, _ sheet: MobileOverlayView, render: (String) throws -> Void,
        dismissed: () -> [Int]
    ) async throws {
        try render(#"{"UpdateProps":{"id":3,"props":{"background":255,"overlay":{"open":true}}}}"#)
        record(sheet.isShown, "an open modal is presented")
        record(page.presentedViewController === sheet.controller, "the modal's sheet is over the page")
        record(sheet.controller.modalPresentationStyle == .formSheet, "a modal is a form sheet")
        // The modal covers the viewport and centres its panel. The sheet asks for the panel alone.
        record(
            sheet.controller.preferredContentSize == CGSize(width: 256, height: 128),
            "a sheet is sized to what the modal holds")
        record(
            sheet.content.frame == CGRect(x: -32, y: -256, width: 320, height: 640),
            "the modal's content is shifted so its panel fills the sheet")
        record(sheet.content.backgroundColor == .clear, "a modal's backdrop is not drawn in a sheet")

        if let presentation = sheet.controller.presentationController {
            record(
                !sheet.presentationControllerShouldDismiss(presentation),
                "a swipe does not take the sheet down by itself")
            sheet.presentationControllerDidAttemptToDismiss(presentation)
        }
        record(dismissed() == [3], "a swipe on the sheet asks the app to close the modal")
        record(sheet.controller.accessibilityPerformEscape(), "the VoiceOver escape gesture is handled")
        record(dismissed() == [3, 3] && sheet.isShown, "escape asks too, and the app decides")

        try render(#"{"UpdateProps":{"id":3,"props":{"background":255,"overlay":{"open":false}}}}"#)
        await settle { page.presentedViewController == nil }
        record(!sheet.isShown, "closing the modal takes the sheet down")
        record(page.presentedViewController == nil, "the page presents nothing after the modal closes")
    }

    /// VoiceOver starts at the control the app names, and has to hear what the question was.
    private func introductionControls(
        _ page: UIViewController, _ sheet: MobileOverlayView, render: (String) throws -> Void
    ) async throws {
        func question(startsAt target: String) -> String {
            """
            {"UpdateProps":{"id":3,"props":{
              "accessibility_label":"Discard the draft?",
              "aria":{"role":"dialog","aria_description":"This cannot be undone."},
              "overlay":{"open":true,"initial_focus":"\(target)"}}}}
            """
        }
        try render(
            #"{"Create":{"id":7,"kind":"text","props":{"id":"title","text":"Discard the draft?"}}},"#
                + #"{"Create":{"id":8,"kind":"button","props":{"id":"keep","label":"Keep writing"}}},"#
                + #"{"InsertChild":{"parent":4,"child":7,"index":0}},"#
                + #"{"InsertChild":{"parent":4,"child":8,"index":1}},"#
                + question(startsAt: "keep"))
        record(
            sheet.content.accessibilityContainerType == .semanticGroup
                && sheet.content.accessibilityLabel == "Discard the draft?, This cannot be undone.",
            "a dialog that starts at a button says its question first")
        try render(question(startsAt: "title"))
        record(sheet.content.accessibilityContainerType == .none, "one that starts at its title says it once")

        let edge = sheet.controller.view.safeAreaInsets
        sheet.controller.additionalSafeAreaInsets = UIEdgeInsets(top: 0, left: 0, bottom: 0, right: 84)
        sheet.controller.view.layoutIfNeeded()
        sheet.controller.viewDidLayoutSubviews()
        let room = sheet.controller.view.bounds.inset(by: sheet.controller.view.safeAreaInsets)
        record(
            sheet.controller.view.safeAreaInsets.right == edge.right + 84
                && isClose(sheet.controller.holder.frame.midX, max(room.midX, room.minX + 128)),
            "a sheet keeps clear of a camera on one side")
        sheet.controller.additionalSafeAreaInsets = .zero

        try render(
            #"{"UpdateProps":{"id":3,"props":{"overlay":{"open":false}}}},"#
                + #"{"RemoveChild":{"parent":4,"child":7}},{"Delete":{"id":7}},"#
                + #"{"RemoveChild":{"parent":4,"child":8}},{"Delete":{"id":8}}"#)
        await settle { page.presentedViewController == nil }
    }

    /// A hint leaves VoiceOver on its control and the page within reach.
    private func hintControls(
        _ page: UIViewController, _ hint: MobileOverlayView, render: (String) throws -> Void
    ) throws {
        func shown(_ open: Bool) -> String {
            """
            {"UpdateProps":{"id":5,"props":{
              "background":255,"aria":{"role":"tooltip"},
              "overlay":{"open":\(open),"anchor":"menu","placement":"above"}}}}
            """
        }
        try render(shown(true))
        record(hint.panel.isShown && page.presentedViewController == nil, "a hint lies on the page")
        hint.panel.layoutIfNeeded()
        record(hint.panel.backgroundColor == hint.content.backgroundColor, "and is all of its own color")
        try render(shown(false))
        record(!hint.isShown, "until it is closed")
    }

    private func isClose(_ one: CGFloat, _ other: CGFloat) -> Bool { abs(one - other) < 1 }

    /// UIKit shows nothing over a presentation that is leaving the screen, so what opens meanwhile waits.
    private func turnControls(
        _ page: UIViewController, _ sheet: MobileOverlayView, _ hanging: MobileOverlayView,
        render: (String) throws -> Void
    ) async throws {
        func modal(_ open: Bool) -> String {
            "{\"UpdateProps\":{\"id\":3,\"props\":{\"overlay\":{\"open\":\(open)}}}}"
        }
        func menu(_ open: Bool) -> String {
            "{\"UpdateProps\":{\"id\":5,\"props\":{\"overlay\":{\"open\":\(open),\"anchor\":\"menu\"}}}}"
        }
        func shows(_ overlay: MobileOverlayView) -> Bool {
            page.presentedViewController === overlay.controller && overlay.isShown
                && !overlay.controller.isBeingPresented
        }
        let how = UIView.areAnimationsEnabled ? "with animation" : "without animation"
        try render(menu(true))
        await settle { shows(hanging) }
        try render(menu(false) + "," + modal(true))
        await settle { shows(sheet) }
        record(shows(sheet), "a modal opens as the menu that asked for it closes, \(how)")
        try render(modal(false) + "," + menu(true))
        await settle { shows(hanging) }
        record(shows(hanging), "a popover opens as a modal closes, \(how)")
        try render(menu(false))
        try render(menu(true))
        await settle { shows(hanging) }
        record(shows(hanging), "a popover opened again while it closes comes back, \(how)")
        try render(modal(true))
        await settle { sheet.isShown && !sheet.controller.isBeingPresented }
        try render(menu(false))
        await settle { shows(sheet) }
        record(shows(sheet), "a modal stays open when the popover under it closes, \(how)")
        try render(modal(false))
        await settle { page.presentedViewController == nil }
        try render(menu(true))
        try render(menu(false))
        await settle { page.presentedViewController == nil }
        record(page.presentedViewController == nil, "a popover closed while it opens goes away, \(how)")
    }

    private func popoverControls(
        _ page: UIViewController, _ hanging: MobileOverlayView, anchor: UIView,
        render: (String) throws -> Void, dismissed: () -> [Int]
    ) async throws {
        try render("""
        {"UpdateProps":{"id":5,"props":{"overlay":{"open":true,"anchor":"menu","placement":"above"}}}}
        """)
        record(hanging.isShown, "an open popover is presented")
        record(
            hanging.controller.preferredContentSize == CGSize(width: 160, height: 96),
            "a popover is as large as its layout")
        let presentation = hanging.controller.popoverPresentationController
        record(presentation?.sourceView === anchor, "a popover hangs from its anchor")
        record(presentation?.permittedArrowDirections == .down, "a popover above its anchor points down at it")

        if let presentation {
            record(
                !hanging.presentationControllerShouldDismiss(presentation) && dismissed().isEmpty,
                "assistive technology reading the screen does not ask to close a popover")
            hanging.outside.happened = true
            record(
                !hanging.presentationControllerShouldDismiss(presentation),
                "a press outside does not take the popover down by itself")
            _ = hanging.presentationControllerShouldDismiss(presentation)
            record(
                hanging.adaptivePresentationStyle(for: presentation, traitCollection: page.traitCollection)
                    == .none,
                "a popover stays a popover on a phone")
        }
        record(dismissed() == [5], "a press outside asks the app to close the popover, once")

        try render(#"{"RemoveChild":{"parent":1,"child":5}},{"Delete":{"id":5}}"#)
        await settle { page.presentedViewController == nil }
        record(page.presentedViewController == nil, "removing an open popover takes it down")
    }

    /// UIKit can finish showing an overlay and taking it down later, on the main queue, even without animation.
    /// These checks run on that queue, so they give way until `done` holds, for four seconds at most. A run
    /// loop turned inside a check does not let the queue go on.
    private func settle(until done: () -> Bool) async {
        let deadline = ContinuousClock.now + .seconds(4)

        while !done(), ContinuousClock.now < deadline { try? await Task.sleep(for: .milliseconds(10)) }
    }
}
