import AppKit

/// Tells VoiceOver the roles, states and live regions an app declares with ARIA.
///
/// AppKit's own controls describe themselves, and ARIA properties refine them. An app can take properties
/// back, so each view first gets back what it said before the app described it.
@MainActor
enum MacWidgetAccessibility {
    /// What a view says of itself, kept while ARIA properties say otherwise.
    private final class Native {
        let role: NSAccessibility.Role?
        let subrole: NSAccessibility.Subrole?
        let isElement: Bool

        @MainActor
        init(_ widget: NSView) {
            let speaker = MacWidgetAccessibility.speaker(of: widget)
            role = widget is PressView ? .button : widget is FlippedView ? .group : speaker.accessibilityRole()
            subrole = speaker.accessibilitySubrole()
            isElement = widget is PressView || speaker.isAccessibilityElement()
        }
    }

    /// What VoiceOver finds of a widget. Most of AppKit's controls leave that to their cell, and say of
    /// themselves that they are nothing. What is set on such a control still counts for its cell, except for
    /// whether it is found at all.
    private static func speaker(of widget: NSView) -> any NSAccessibilityProtocol {
        widget is TextLabel ? widget : (widget as? NSControl)?.cell ?? widget
    }

    private static let natives = NSMapTable<NSView, Native>.weakToStrongObjects()

    /// The text each live region announced last: only a change is news.
    private static let announced = NSMapTable<NSView, NSString>.weakToStrongObjects()

    static func apply(_ props: WidgetProps, to view: NSView) {
        let widget = view.keyboardTarget
        TableParts.apply(props.aria, to: widget)

        let known = natives.count > 0 ? natives.object(forKey: widget) : nil
        let isNamed = !(props.accessibilityLabel ?? "").isEmpty
        let isNamedView = isNamed && widget is FlippedView

        // Most views are never described.
        guard props.aria != nil || known != nil || isNamedView || widget is PressView else { return }
        let native = known ?? Native(widget)
        restore(native, to: widget, props)

        if props.aria == nil, !isNamedView {
            natives.removeObject(forKey: widget)
        } else if known == nil {
            natives.setObject(native, forKey: widget)
        }

        if let container = widget as? FlippedView {
            let role = props.aria?.role
            container.readsAsOne = isNamed && role.map(WidgetAria.readAsOne.contains) == true
            container.setAccessibilityElement(isNamed || role != nil || props.aria?.ariaDescription != nil)
        }

        guard let aria = props.aria else {
            announced.removeObject(forKey: widget)

            return
        }
        describe(aria, on: widget)
        announce(aria, from: widget)
    }

    private static func restore(_ native: Native, to widget: NSView, _ props: WidgetProps) {
        widget.setAccessibilityRoleDescription(nil)
        widget.setAccessibilityHelp(nil)
        widget.setAccessibilitySelected(false)
        widget.setAccessibilityRequired(false)
        widget.setAccessibilityModal(false)

        // Setting it at all says that the element opens something.
        if widget.isAccessibilityExpanded() { widget.setAccessibilityExpanded(false) }

        if let label = widget as? TextLabel {
            label.aria = props.aria

            return
        }
        setFound(native.isElement, widget)
        widget.setAccessibilityRole(native.role)
        widget.setAccessibilitySubrole(native.subrole)

        // A control answers for its own value and whether it is enabled.
        guard widget is PressView || widget is FlippedView else { return }
        widget.setAccessibilityValue(nil)
        widget.setAccessibilityEnabled(props.enabled ?? true)

        if widget is PressView { widget.setAccessibilityChildren([]) }
    }

    /// Whether VoiceOver finds a widget. The app says itself what becomes of the widgets inside another.
    private static func setFound(_ isFound: Bool, _ widget: NSView) {
        speaker(of: widget).setAccessibilityElement(isFound)

        // The text would come up in the place of the scroll view, and the other way around.
        if widget is MacAreaTextView { widget.enclosingScrollView?.setAccessibilityElement(isFound) }
    }

    private static func describe(_ aria: WidgetAria, on widget: NSView) {
        if aria.ariaHidden == true || aria.role == "none" || aria.role == "presentation" {
            setFound(false, widget)
        }
        widget.setAccessibilityHelp(aria.ariaDescription)

        if let description = aria.ariaRoleDescription { widget.setAccessibilityRoleDescription(description) }

        if !(widget is TextLabel) {
            if let role = role(aria.role) { widget.setAccessibilityRole(role) }

            // A slider keeps its number, and says these words with it.
            if let value = aria.resolvedValueText, !(widget is NSSlider) { widget.setAccessibilityValue(value) }
        }
        applyStates(aria, to: widget)
    }

    private static func applyStates(_ aria: WidgetAria, to widget: NSView) {
        if aria.isChosen { widget.setAccessibilitySelected(true) }

        if let isExpanded = aria.ariaExpanded { widget.setAccessibilityExpanded(isExpanded) }

        if aria.ariaRequired == true { widget.setAccessibilityRequired(true) }

        if aria.ariaModal == true { widget.setAccessibilityModal(true) }

        if aria.role == "switch" {
            // As `NSSwitch` reports itself: a button of the switch kind, whose value says on or off.
            widget.setAccessibilitySubrole(.switch)
            setState(aria.ariaChecked ?? "false", aria, on: widget)
        } else if aria.role == "tab" {
            // As a tab of `NSTabView`: the radio button of its group.
            widget.setAccessibilitySubrole(tab)
            setState(aria.isChosen ? "true" : "false", aria, on: widget)
        } else if let isPressed = aria.ariaPressed {
            // As a push button that stays pressed reports itself.
            widget.setAccessibilityRole(.checkBox)
            widget.setAccessibilitySubrole(.toggle)
            setState(isPressed, aria, on: widget)
        } else if let isChecked = aria.ariaChecked {
            setState(isChecked, aria, on: widget)
        }
    }

    /// Whether a control is on, off or neither, which VoiceOver says in the user's language.
    private static func setState(_ state: String, _ aria: WidgetAria, on widget: NSView) {
        guard aria.resolvedValueText == nil else { return }
        widget.setAccessibilityValue(NSNumber(value: state == "true" ? 1 : state == "mixed" ? 2 : 0))
    }

    /// What a tab of `NSTabView` says it is.
    static let tab = NSAccessibility.Subrole(rawValue: "AXTabButton")

    static func role(_ name: String?) -> NSAccessibility.Role? { name.flatMap { roles[$0] } }

    /// The same mapping as `ns_role` in `leptoskit_appkit`, whose views can't say where a cell of a table is.
    private static let roles: [String: NSAccessibility.Role] = [
        "alertdialog": .sheet, "banner": .group, "button": .button, "cell": .cell, "checkbox": .checkBox,
        "columnheader": .cell, "combobox": .comboBox, "contentinfo": .group, "dialog": .sheet, "form": .group,
        // `.grid` is for pictures side by side; a browser makes a table of this too.
        "grid": .table, "gridcell": .cell, "group": .group,
        // `NSAccessibility.Role.heading` only exists from macOS 26. VoiceOver has long understood this
        // value from web content.
        "heading": NSAccessibility.Role(rawValue: "AXHeading"),
        "img": .image, "link": .link, "list": .list, "listbox": .list, "main": .group, "menu": .menu,
        "menubar": .menuBar, "menuitem": .menuItem, "menuitemcheckbox": .checkBox,
        "menuitemradio": .radioButton, "meter": .levelIndicator, "navigation": .group,
        "progressbar": .progressIndicator, "radio": .radioButton, "radiogroup": .radioGroup, "region": .group,
        "row": .row, "rowheader": .cell, "scrollbar": .scrollBar, "searchbox": .textField,
        "separator": .splitter, "slider": .slider, "spinbutton": .incrementor, "switch": .button,
        "tab": .radioButton, "table": .table, "tablist": .tabGroup, "textbox": .textField,
        "toolbar": .toolbar, "tooltip": .helpTag, "tree": .outline, "treegrid": .table
    ]

    private static func announce(_ aria: WidgetAria, from widget: NSView) {
        guard aria.ariaLive == "polite" || aria.ariaLive == "assertive" else {
            announced.removeObject(forKey: widget)

            return
        }
        let text = aria.ariaLiveText ?? ""
        let before = announced.object(forKey: widget) as String?

        guard before != text else { return }
        announced.setObject(text as NSString, forKey: widget)

        // One that has just appeared speaks only when it is urgent, as on the web, so a status line doesn't read
        // itself out as a screen opens.
        guard before != nil || aria.ariaLive == "assertive" else { return }
        say(text, aria.ariaLive == "assertive" ? .high : .medium, for: widget)
    }

    /// Has VoiceOver say what is in a widget.
    static func say(_ text: String, _ priority: NSAccessibilityPriorityLevel, for widget: NSView) {
        guard !text.isEmpty else { return }
        NSAccessibility.post(
            element: widget.window ?? NSApplication.shared.mainWindow ?? NSApplication.shared as Any,
            notification: .announcementRequested,
            userInfo: [.announcement: text, .priority: priority.rawValue])
    }
}

extension NSView {
    /// What VoiceOver has to read here: the view's name, or the texts in it.
    var spokenWords: String {
        guard !isHidden else { return "" }

        // The app hides a text or a named view by taking it out of what VoiceOver finds.
        let isSilent = (self is TextLabel || self is FlippedView) && !isAccessibilityElement()

        if !isSilent, let own = accessibilityLabel() ?? accessibilityValue() as? String, !own.isEmpty { return own }

        return subviews.map(\.spokenWords).filter { !$0.isEmpty }.joined(separator: " ")
    }
}
