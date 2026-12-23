import UIKit

/// Tells VoiceOver the roles, states and live regions an app declares with ARIA.
///
/// UIKit's own controls describe themselves, and ARIA properties refine them. Views are reused and apps
/// take properties back, so each view first gets back what it said before any app described it.
@MainActor
enum WidgetAccessibility {
    /// What a view says of itself, kept while ARIA properties say otherwise.
    private final class Native {
        let traits: UIAccessibilityTraits
        let isElement: Bool

        @MainActor
        init(_ widget: UIView) {
            traits = widget is PressView ? .button : widget.accessibilityTraits.subtracting(.notEnabled)
            isElement = widget is PressView || widget.isAccessibilityElement
        }
    }

    private static let natives = NSMapTable<UIView, Native>.weakToStrongObjects()

    /// The text each live region announced last: only a change is news.
    private static let announced = NSMapTable<UIView, NSString>.weakToStrongObjects()

    static func apply(_ props: WidgetProps, to widget: UIView) {
        if let container = widget as? ContainerView {
            container.reads = reading(props)
            let type = containerType(props)

            if container.accessibilityContainerType != type { container.accessibilityContainerType = type }
        }
        let known = natives.count > 0 ? natives.object(forKey: widget) : nil

        // Most views are never described.
        guard props.aria != nil || known != nil || widget is PressView else { return }
        let native = known ?? Native(widget)
        restore(native, to: widget, props)

        guard let aria = props.aria else {
            natives.removeObject(forKey: widget)
            announced.removeObject(forKey: widget)

            return
        }

        if known == nil { natives.setObject(native, forKey: widget) }
        describe(aria, props, on: widget)
        announce(aria, from: widget)
    }

    private static func restore(_ native: Native, to widget: UIView, _ props: WidgetProps) {
        widget.accessibilityElementsHidden = false
        widget.accessibilityHint = nil
        widget.accessibilityViewIsModal = false

        if #available(iOS 18.0, *) { widget.accessibilityExpandedStatus = .unsupported }

        // The renderer has just told these what they are.
        if widget is ChoiceButton || widget is LinearProgressView || widget is UIActivityIndicatorView { return }
        widget.accessibilityTraits = native.traits

        if props.enabled == false { widget.accessibilityTraits.insert(.notEnabled) }

        if !(widget is UISlider) { widget.accessibilityValue = nil }

        if !(widget is ContainerView) { widget.isAccessibilityElement = native.isElement }
    }

    private static func describe(_ aria: WidgetAria, _ props: WidgetProps, on widget: UIView) {
        if aria.ariaHidden == true {
            widget.accessibilityElementsHidden = true
            widget.isAccessibilityElement = false
        }

        if aria.role == "none" || aria.role == "presentation" { widget.isAccessibilityElement = false }

        if aria.role == "link", widget is PressView { widget.accessibilityTraits.remove(.button) }
        widget.accessibilityHint = aria.ariaDescription
        widget.accessibilityViewIsModal = aria.ariaModal ?? false
        applyTraits(aria, to: widget)

        if let value = aria.resolvedValueText { widget.accessibilityValue = value }

        if #available(iOS 18.0, *), let isExpanded = aria.ariaExpanded {
            // Before this VoiceOver has no words for it that UIKit would translate.
            widget.accessibilityExpandedStatus = isExpanded ? .expanded : .collapsed
        }
    }

    private static func applyTraits(_ aria: WidgetAria, to widget: UIView) {
        var traits = widget.accessibilityTraits.union(roleTraits(aria.role))

        if let state = toggled(aria) {
            // As `UISwitch` reports it: VoiceOver reads the value of a toggle as on or off.
            traits.formUnion([.button, .toggleButton])
            widget.accessibilityValue = ["true": "1", "false": "0"][state] ?? state
        }

        if aria.isChosen { traits.insert(.selected) }

        if widget.accessibilityTraits != traits { widget.accessibilityTraits = traits }
    }

    /// Whether a control that is on or off is on. A switch is off until the app says otherwise.
    private static func toggled(_ aria: WidgetAria) -> String? {
        switch aria.role {
        case "switch": aria.ariaChecked ?? "false"
        case "checkbox", "menuitemcheckbox": aria.ariaChecked
        default: aria.ariaPressed
        }
    }

    private static func roleTraits(_ role: String?) -> UIAccessibilityTraits {
        switch role {
        case "button", "menuitem", "menuitemradio", "option", "radio", "tab", "treeitem": .button
        case "heading": .header
        case "img": .image
        case "link": .link
        case "search", "searchbox": .searchField
        case "slider", "spinbutton", "scrollbar": .adjustable
        case "tablist": .tabBar
        case "alert", "feed", "log", "marquee", "meter", "progressbar", "status", "timer": .updatesFrequently
        case "article", "code", "definition", "note", "paragraph", "term", "time", "tooltip": .staticText
        default: .none
        }
    }

    /// How VoiceOver reads a plain view. UIKit hides everything inside a view that is an element, so a named
    /// one that holds others is one only when its role reads as one thing.
    private static func reading(_ props: WidgetProps) -> ContainerView.Reading {
        guard !(props.accessibilityLabel ?? "").isEmpty else { return .contents }

        guard let role = props.aria?.role else { return .nameUnlessItHoldsElements }

        return WidgetAria.readAsOne.contains(role) ? .name : .contents
    }

    /// VoiceOver says a group's or a landmark's name on the way in, and where a list starts and ends.
    private static func containerType(_ props: WidgetProps) -> UIAccessibilityContainerType {
        switch props.aria?.role {
        case "feed", "list", "listbox", "menu", "menubar", "tablist", "tree": .list
        case "banner", "complementary", "contentinfo", "form", "main", "navigation", "region", "search": .landmark
        default: (props.accessibilityLabel ?? "").isEmpty ? .none : .semanticGroup
        }
    }

    private static func announce(_ aria: WidgetAria, from widget: UIView) {
        guard aria.ariaLive == "polite" || aria.ariaLive == "assertive" else {
            announced.removeObject(forKey: widget)

            return
        }
        let text = aria.ariaLiveText ?? ""

        guard announced.object(forKey: widget) as String? != text else { return }
        announced.setObject(text as NSString, forKey: widget)

        guard !text.isEmpty else { return }
        // Low waits for what VoiceOver is saying, and high interrupts it.
        let priority: UIAccessibilityPriority = aria.ariaLive == "assertive" ? .high : .low
        UIAccessibility.post(
            notification: .announcement,
            argument: NSAttributedString(
                string: text, attributes: [.accessibilitySpeechAnnouncementPriority: priority]))
    }
}

/// A plain view of the shared tree, which VoiceOver looks into unless it reads as one thing.
final class ContainerView: UIView {
    enum Reading { case contents, name, nameUnlessItHoldsElements }

    var reads = Reading.contents

    override var isAccessibilityElement: Bool {
        get {
            guard !accessibilityElementsHidden else { return false }

            return switch reads {
            case .contents: false
            case .name: true
            case .nameUnlessItHoldsElements: !Self.holdsElements(self)
            }
        }
        set { if !newValue { reads = .contents } }
    }

    private static func holdsElements(_ view: UIView) -> Bool {
        view.subviews.contains {
            !$0.isHidden && !$0.accessibilityElementsHidden && ($0.isAccessibilityElement || holdsElements($0))
        }
    }
}
