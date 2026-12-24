import UIKit

/// Tells VoiceOver the roles, states and live regions an app declares with ARIA.
///
/// UIKit describes its own controls, and only once something like VoiceOver is on, which can be long after
/// an app declared something. Read before that they say nothing, so this never asks a control what it is.
/// It leaves one alone until an app says something else, and then adds to what UIKit is known to say.
@MainActor
enum WidgetAccessibility {
    /// The views whose traits or visibility this has set. Views are reused and apps take properties back,
    /// so these are told again what they are by nature.
    private static let described = NSHashTable<UIView>.weakObjects()

    /// The text each live region announced last: only a change is news.
    private static let announced = NSMapTable<UIView, NSString>.weakToStrongObjects()

    /// Lets the next text a view is used for speak for itself.
    static func forget(_ widget: UIView) { announced.removeObject(forKey: widget) }

    /// The languages the app names, by the view that holds what is in them.
    private static let languages = NSMapTable<UIView, NSString>.weakToStrongObjects()

    static func apply(_ props: WidgetProps, to widget: UIView) {
        applyLanguage(props.language, to: widget)

        TableParts.apply(props.aria, to: widget)

        if let container = widget as? ContainerView {
            container.reads = reading(props)
            let type = containerType(props)

            if container.accessibilityContainerType != type { container.accessibilityContainerType = type }
        }
        // UIKit has nothing to say of these.
        let isOurs = widget is PressView || widget is UIImageView || widget is VectorView
        let wasDescribed = described.count > 0 && described.contains(widget)
        let isDescribed = props.aria != nil || wasDescribed

        // Most views never are.
        guard isDescribed || isOurs else { return }
        let natural = nature(of: widget, props)
        applyVisibility(props.aria, natural.isElement, isKnown: isOurs || wasDescribed, to: widget)
        applyTraits(props, natural.traits, isKnown: isOurs || wasDescribed, to: widget)

        guard isDescribed else { return }
        described.add(widget)
        applyValue(props.aria, to: widget)
        widget.accessibilityHint = props.aria?.ariaDescription
        widget.accessibilityViewIsModal = props.aria?.ariaModal ?? false

        // Before this VoiceOver has no words for it that UIKit would translate.
        if #available(iOS 18.0, *) {
            switch props.aria?.ariaExpanded {
            case true?: widget.accessibilityExpandedStatus = .expanded
            case false?: widget.accessibilityExpandedStatus = .collapsed
            case nil: widget.accessibilityExpandedStatus = .unsupported
            }
        }
        announce(props.aria, from: widget)
    }

    /// What VoiceOver finds of a widget no app described.
    private static func nature(
        of widget: UIView, _ props: WidgetProps
    ) -> (traits: UIAccessibilityTraits, isElement: Bool) {
        let isNamed = !(props.accessibilityLabel ?? "").isEmpty

        return switch widget {
        // The renderer has just told a checkbox or radio button what it is.
        case is ChoiceButton: (widget.accessibilityTraits, true)
        case is UILabel: (.staticText, true)
        // A text field adds these to what UIKit says of it.
        case is UITextField, is UITextView: (.none, true)
        case is UISlider: (.adjustable, true)
        case is UISwitch: ([.button, .toggleButton], true)
        case is PressView, is UIControl: (.button, true)
        case is LinearProgressView: (.updatesFrequently, true)
        case is UIActivityIndicatorView: (.updatesFrequently, isNamed)
        case is NativeRiveImageView, is NativeScene3dView: (.image, true)
        case is UIImageView, is VectorView, is NativeLivePhotoView: (.image, isNamed)
        default: (.none, false)
        }
    }

    private static func applyVisibility(
        _ aria: WidgetAria?, _ isNaturallyFound: Bool, isKnown: Bool, to widget: UIView
    ) {
        let isHidden = aria?.ariaHidden == true
        let isIgnored = isHidden || aria?.role == "none" || aria?.role == "presentation"

        if widget.accessibilityElementsHidden != isHidden { widget.accessibilityElementsHidden = isHidden }

        // A plain view finds out from what it holds whether it is an element.
        guard isKnown || isIgnored, !(widget is ContainerView) else { return }
        let isElement = isNaturallyFound && !isIgnored

        if widget.isAccessibilityElement != isElement { widget.isAccessibilityElement = isElement }
    }

    private static func applyTraits(
        _ props: WidgetProps, _ natural: UIAccessibilityTraits, isKnown: Bool, to widget: UIView
    ) {
        var traits = natural.union(roleTraits(props.aria?.role))

        if props.aria?.role == "link", widget is PressView { traits.remove(.button) }

        if toggleState(props.aria, of: widget) != nil { traits.formUnion([.button, .toggleButton]) }

        if props.aria?.isChosen == true { traits.insert(.selected) }

        guard isKnown || traits != natural else { return }

        if props.enabled == false { traits.insert(.notEnabled) }

        if widget.accessibilityTraits != traits { widget.accessibilityTraits = traits }
    }

    private static func applyValue(_ aria: WidgetAria?, to widget: UIView) {
        if let value = aria?.resolvedValueText {
            widget.accessibilityValue = value
        } else if let state = toggleState(aria, of: widget) {
            // As `UISwitch` and WebKit report it: VoiceOver reads the value of a toggle as on, off or mixed.
            widget.accessibilityValue = ["true": "1", "mixed": "2"][state] ?? "0"
        } else if !(widget is UILabel || widget is ChoiceButton || widget is UISlider
            || widget is LinearProgressView || widget is MobileSelectButton || widget is UIColorWell) {
            // The renderer has just told those theirs.
            widget.accessibilityValue = nil
        }
    }

    /// Whether a control the app drew itself, and says is on or off, is on. A switch is off until the app
    /// says otherwise. UIKit's own controls know.
    private static func toggleState(_ aria: WidgetAria?, of widget: UIView) -> String? {
        guard let aria, !(widget is UISwitch), !(widget is ChoiceButton) else { return nil }

        return switch aria.role {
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
    /// one that holds others is one only when its role reads as one thing. One whose parts are all hidden, such
    /// as a row of a list that says itself in one sentence, has only its name to read. A landmark names what is
    /// in it, and is nothing to read while that is nothing: an empty place for messages can lie over a whole page.
    private static func reading(_ props: WidgetProps) -> ContainerView.Reading {
        guard !(props.accessibilityLabel ?? "").isEmpty, containerType(props) != .landmark else {
            return TableParts.cells.contains(props.aria?.role ?? "") ? .texts : .contents
        }

        return props.aria?.role.map(WidgetAria.readAsOne.contains) == true ? .name : .nameUnlessItHoldsElements
    }

    /// VoiceOver says a group's or a landmark's name on the way in, and where a list starts and ends.
    private static func containerType(_ props: WidgetProps) -> UIAccessibilityContainerType {
        switch props.aria?.role {
        case "feed", "list", "listbox", "menu", "menubar", "tablist", "tree": .list
        case "banner", "complementary", "contentinfo", "form", "main", "navigation", "region", "search": .landmark
        case "table", "grid", "treegrid": .dataTable
        default: (props.accessibilityLabel ?? "").isEmpty ? .none : .semanticGroup
        }
    }

    /// UIKit asks each element for its language by itself, and never the view around it.
    private static func applyLanguage(_ language: String?, to widget: UIView) {
        guard languages.object(forKey: widget) as String? != language else { return }

        if let language {
            languages.setObject(language as NSString, forKey: widget)
        } else {
            languages.removeObject(forKey: widget)
        }
        spread(language ?? spoken(around: widget), through: widget)
    }

    /// Tells a view that joined the tree, and everything in it, which language it is in now.
    static func joined(_ widget: UIView) {
        guard languages.count > 0 || widget.accessibilityLanguage != nil,
              languages.object(forKey: widget) == nil
        else { return }
        spread(spoken(around: widget), through: widget)
    }

    /// The language around a view. What an overlay holds is in the language of the overlay's place in the tree.
    private static func spoken(around widget: UIView) -> String? {
        var next = (widget as? MobileOverlayContent)?.owner ?? widget.superview

        while let view = next {
            if let language = languages.object(forKey: view) { return language as String }
            next = (view as? MobileOverlayContent)?.owner ?? view.superview
        }

        return nil
    }

    private static func spread(_ language: String?, through widget: UIView) {
        guard widget.accessibilityLanguage != language else { return }
        widget.accessibilityLanguage = language
        let inside: [UIView] = (widget as? MobileOverlayView).map { [$0.content] } ?? widget.subviews

        for view in inside where languages.object(forKey: view) == nil { spread(language, through: view) }
    }

    private static func announce(_ aria: WidgetAria?, from widget: UIView) {
        guard let aria, aria.ariaLive == "polite" || aria.ariaLive == "assertive" else {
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
        say(text, from: widget, isUrgent: aria.ariaLive == "assertive")
    }

    /// Has VoiceOver say `text`, in the language `widget` is in, and stay where it is.
    static func say(_ text: String, from widget: UIView, isUrgent: Bool = false) {
        guard !text.isEmpty else { return }
        // Low waits for what VoiceOver is saying, and high interrupts it.
        let priority: UIAccessibilityPriority = isUrgent ? .high : .low
        var attributes: [NSAttributedString.Key: Any] = [.accessibilitySpeechAnnouncementPriority: priority]
        attributes[.accessibilitySpeechLanguage] = widget.accessibilityLanguage
        UIAccessibility.post(
            notification: .announcement, argument: NSAttributedString(string: text, attributes: attributes))
    }
}

/// A plain view of the shared tree, which VoiceOver looks into unless it reads as one thing.
final class ContainerView: UIView {
    enum Reading { case contents, texts, name, nameUnlessItHoldsElements }

    var reads = Reading.contents

    override var isAccessibilityElement: Bool {
        get {
            guard !accessibilityElementsHidden else { return false }

            return switch reads {
            case .contents: false
            case .texts: Self.holdsElements(self) && !Self.holdsControls(self)
            case .name: true
            case .nameUnlessItHoldsElements: !Self.holdsElements(self)
            }
        }
        set { if !newValue { reads = .contents } }
    }

    /// A cell is one stop for all the text in it.
    override var accessibilityLabel: String? {
        get { super.accessibilityLabel ?? (reads == .texts ? subviews.spokenWords : nil) }
        set { super.accessibilityLabel = newValue }
    }

    /// VoiceOver stops at a landmark that has nothing to read, and finds none of what it lies over.
    override var accessibilityContainerType: UIAccessibilityContainerType {
        get {
            let type = super.accessibilityContainerType

            return type == .landmark && !Self.holdsElements(self) ? .none : type
        }
        set { super.accessibilityContainerType = newValue }
    }

    private static func holdsElements(_ view: UIView) -> Bool {
        view.subviews.contains {
            !$0.isHidden && !$0.accessibilityElementsHidden && ($0.isAccessibilityElement || holdsElements($0))
        }
    }

    /// Whether there is more in a view than texts and pictures.
    private static func holdsControls(_ view: UIView) -> Bool {
        view.subviews.contains {
            guard !$0.isHidden, !$0.accessibilityElementsHidden else { return false }

            return $0.isAccessibilityElement && !($0 is UILabel || $0 is UIImageView || $0 is VectorView)
                || holdsControls($0)
        }
    }
}

/// What VoiceOver asks of a table: where a cell is, and which header stands over it.
@MainActor
enum TableParts {
    static let tables: Set = ["table", "grid", "treegrid"]
    static let headers: Set = ["columnheader", "rowheader"]
    static let cells: Set = ["cell", "gridcell", "columnheader", "rowheader"]

    /// The roles of the parts, and the places the app names, by the view.
    private static let parts = NSMapTable<UIView, Part>.weakToStrongObjects()

    /// Counted from 0.
    struct Place: Equatable {
        let row: Int
        let column: Int
    }

    private final class Part {
        let role: String
        let rowCount, rowIndex, columnCount, columnIndex: Int?

        init(_ role: String, _ aria: WidgetAria) {
            func number(_ name: String) -> Int? {
                guard let text = aria.ariaExtra?[name], let number = Int(text), number > 0 else { return nil }

                return number
            }
            self.role = role
            (rowCount, rowIndex) = (number("aria-rowcount"), number("aria-rowindex"))
            (columnCount, columnIndex) = (number("aria-colcount"), number("aria-colindex"))
        }
    }

    static func apply(_ aria: WidgetAria?, to widget: UIView) {
        if let aria, let role = aria.role, role == "row" || tables.contains(role) || cells.contains(role) {
            parts.setObject(Part(role, aria), forKey: widget)
        } else if parts.count > 0 {
            parts.removeObject(forKey: widget)
        }
    }

    static func rows(of table: UIView) -> [UIView] { inside(table, ["row"]) }

    static func cells(of row: UIView) -> [UIView] { inside(row, cells) }

    static func rowCount(of table: UIView) -> Int {
        parts.object(forKey: table)?.rowCount ?? rows(of: table).count
    }

    static func columnCount(of table: UIView) -> Int {
        parts.object(forKey: table)?.columnCount ?? rows(of: table).map { cells(of: $0).count }.max() ?? 0
    }

    static func place(of cell: UIView) -> Place? {
        guard let row = around(cell, ["row"]), let table = around(row, tables),
              let rowIndex = parts.object(forKey: row)?.rowIndex.map({ $0 - 1 }) ?? rows(of: table).firstIndex(of: row),
              let columnIndex = parts.object(forKey: cell)?.columnIndex.map({ $0 - 1 })
                  ?? cells(of: row).firstIndex(of: cell)
        else { return nil }

        return Place(row: rowIndex, column: columnIndex)
    }

    static func cell(in table: UIView, at wanted: Place) -> UIView? {
        rows(of: table).lazy.flatMap { cells(of: $0) }.first { place(of: $0) == wanted }
    }

    static func headers(of table: UIView, role: String, where isHere: (Place) -> Bool) -> [UIView] {
        rows(of: table).flatMap { cells(of: $0) }
            .filter { parts.object(forKey: $0)?.role == role && place(of: $0).map(isHere) == true }
    }

    /// The views inside `view` with one of the `wanted` roles, without those inside one of them, in order.
    private static func inside(_ view: UIView, _ wanted: Set<String>) -> [UIView] {
        view.subviews.flatMap { part in
            parts.object(forKey: part).map { wanted.contains($0.role) } == true ? [part] : inside(part, wanted)
        }
    }

    /// The view itself or the nearest one around it with one of the `wanted` roles.
    private static func around(_ view: UIView, _ wanted: Set<String>) -> UIView? {
        sequence(first: view, next: \.superview)
            .first { parts.object(forKey: $0).map { wanted.contains($0.role) } == true }
    }

    /// The table a view is or is in. Every plain view is a table by type, so VoiceOver asks the nearest one around a
    /// cell, which is its row.
    static func table(of view: UIView) -> UIView { around(view, tables) ?? view }

    static func cell(of view: UIView) -> UIView { around(view, cells) ?? view }

    /// What VoiceOver stops at in a header: the cell, or the button in it. Told that the button is the header, it says
    /// the name once there.
    static func stop(in header: UIView) -> UIAccessibilityContainerDataTableCell? {
        let stop = header.isAccessibilityElement ? header : header.stop { $0 is UIAccessibilityContainerDataTableCell }

        return (stop ?? header) as? UIAccessibilityContainerDataTableCell
    }
}

extension ContainerView: UIAccessibilityContainerDataTable {
    private var table: UIView { TableParts.table(of: self) }

    func accessibilityDataTableCellElement(forRow row: Int, column: Int) -> UIAccessibilityContainerDataTableCell? {
        TableParts.cell(in: table, at: .init(row: row, column: column)) as? UIAccessibilityContainerDataTableCell
    }

    func accessibilityRowCount() -> Int { TableParts.rowCount(of: table) }

    func accessibilityColumnCount() -> Int { TableParts.columnCount(of: table) }

    func accessibilityHeaderElements(forColumn column: Int) -> [UIAccessibilityContainerDataTableCell]? {
        TableParts.headers(of: table, role: "columnheader") { $0.column == column }.compactMap(TableParts.stop)
    }

    func accessibilityHeaderElements(forRow row: Int) -> [UIAccessibilityContainerDataTableCell]? {
        TableParts.headers(of: table, role: "rowheader") { $0.row == row }.compactMap(TableParts.stop)
    }
}

extension ContainerView: UIAccessibilityContainerDataTableCell {
    func accessibilityRowRange() -> NSRange { range(\.row) }
    func accessibilityColumnRange() -> NSRange { range(\.column) }
}

extension MobileLabel: UIAccessibilityContainerDataTableCell {
    func accessibilityRowRange() -> NSRange { range(\.row) }
    func accessibilityColumnRange() -> NSRange { range(\.column) }
}

// A cell with a control in it leaves the stop to that, so the control is asked for its place.

extension MobileButton: UIAccessibilityContainerDataTableCell {
    func accessibilityRowRange() -> NSRange { TableParts.cell(of: self).range(\.row) }
    func accessibilityColumnRange() -> NSRange { TableParts.cell(of: self).range(\.column) }
}

extension PressView: UIAccessibilityContainerDataTableCell {
    func accessibilityRowRange() -> NSRange { TableParts.cell(of: self).range(\.row) }
    func accessibilityColumnRange() -> NSRange { TableParts.cell(of: self).range(\.column) }
}

private extension UIView {
    func range(_ side: KeyPath<TableParts.Place, Int>) -> NSRange {
        TableParts.place(of: self).map { NSRange(location: $0[keyPath: side], length: 1) }
            ?? NSRange(location: NSNotFound, length: 0)
    }
}
