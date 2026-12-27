import AppKit
import LeptosKitBridge

final class MacChoiceButton: NSButton {
    var radio = false
}

/// Native macOS pop-up dropdown button for `Select` widgets.
final class MacSelectButton: NSPopUpButton {
    /// The option each line of the menu stands for. A heading and the placeholder stand for none.
    private(set) var optionValues: [String?] = []

    func show(_ props: WidgetProps) {
        let options = props.selectOptions ?? []
        optionValues = []
        removeAllItems()
        // Else AppKit turns every option on that has an action.
        autoenablesItems = false

        if !options.contains(where: { $0.value == props.value }) {
            // Without a line for it, AppKit would show the first option as if the app had chosen it.
            let item = NSMenuItem(title: props.placeholder ?? "", action: nil, keyEquivalent: "")
            item.isHidden = true
            add(item, value: nil)
        }
        var group: String?

        for option in options {
            if let next = option.group, next != group { add(heading(next), value: nil) }
            group = option.group
            let item = NSMenuItem(title: option.label, action: nil, keyEquivalent: "")
            item.isEnabled = option.disabled != true
            add(item, value: option.value)
        }
        selectItem(at: optionValues.firstIndex { $0 != nil && $0 == props.value } ?? 0)
    }

    private func heading(_ title: String) -> NSMenuItem {
        if #available(macOS 14.0, *) { return .sectionHeader(title: title) }
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.isEnabled = false

        return item
    }

    /// Adds a line by itself: `addItem(withTitle:)` drops an earlier one of the same name.
    private func add(_ item: NSMenuItem, value: String?) {
        menu?.addItem(item)
        optionValues.append(value)
    }
}

/// A slider's cell, whose knob VoiceOver would find in the place of a slider that the app hides from it.
final class MacSliderCell: NSSliderCell {
    override func accessibilityChildren() -> [Any]? { isAccessibilityElement() ? super.accessibilityChildren() : [] }
}

/// Keyboard and accessibility increments use the guest's step grid.
final class MacValueSlider: NSSlider {
    var state = WidgetSlider.initial

    override static var cellClass: AnyClass? {
        get { MacSliderCell.self }
        set { super.cellClass = newValue }
    }

    private func step(_ forward: Bool) -> Bool {
        guard isEnabled else { return false }
        let delta = state.step ?? (state.max - state.min) / 100
        doubleValue = state.snapped(state.value + (forward ? delta : -delta))

        return sendAction(action, to: target)
    }

    override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 123, 125: _ = step(false)
        case 124, 126: _ = step(true)
        default: super.keyDown(with: event)
        }
    }

    override func accessibilityPerformIncrement() -> Bool { step(true) }
    override func accessibilityPerformDecrement() -> Bool { step(false) }
}

/// A cell that keeps a field's one line of text inside the app's padding, centered from top to bottom.
/// AppKit's own cells draw it against the top edge, however tall the field is.
@MainActor
protocol MacFieldCell: NSTextFieldCell {
    /// The app's padding and borders, or nil for the cell's own insets.
    var insets: WidgetInsets? { get set }
}

extension MacFieldCell {
    /// Where the text goes in a field of `bounds`; AppKit would put it in `natural`.
    fileprivate func textRect(_ bounds: NSRect, natural: NSRect) -> NSRect {
        var rect = insets?.inset(bounds) ?? natural

        guard let font else { return rect }

        let line = (font.ascender - font.descender + font.leading).rounded(.up)
        let top = ((rect.height - line) / 2).rounded(.down)
        rect.origin.y += top
        rect.size.height = max(line, rect.height - top)

        return rect
    }
}

final class MacTextFieldCell: NSTextFieldCell, MacFieldCell {
    var insets: WidgetInsets?
    /// Whether AppKit is placing the field editor in a rectangle that is already the text's.
    private var isPlaced = false

    override func drawingRect(forBounds rect: NSRect) -> NSRect {
        isPlaced ? rect : textRect(rect, natural: super.drawingRect(forBounds: rect))
    }

    override func edit(
        withFrame rect: NSRect, in controlView: NSView, editor: NSText, delegate: Any?, event: NSEvent?
    ) {
        let text = drawingRect(forBounds: rect)
        isPlaced = true
        defer { isPlaced = false }
        super.edit(withFrame: text, in: controlView, editor: editor, delegate: delegate, event: event)
    }

    override func select(
        withFrame rect: NSRect, in controlView: NSView, editor: NSText, delegate: Any?,
        start: Int, length: Int
    ) {
        let text = drawingRect(forBounds: rect)
        isPlaced = true
        defer { isPlaced = false }
        super.select(
            withFrame: text, in: controlView, editor: editor, delegate: delegate, start: start, length: length)
    }
}

/// The masked twin of `MacTextFieldCell`.
final class MacSecureTextFieldCell: NSSecureTextFieldCell, MacFieldCell {
    var insets: WidgetInsets?
    private var isPlaced = false

    override func drawingRect(forBounds rect: NSRect) -> NSRect {
        isPlaced ? rect : textRect(rect, natural: super.drawingRect(forBounds: rect))
    }

    override func edit(
        withFrame rect: NSRect, in controlView: NSView, editor: NSText, delegate: Any?, event: NSEvent?
    ) {
        let text = drawingRect(forBounds: rect)
        isPlaced = true
        defer { isPlaced = false }
        super.edit(withFrame: text, in: controlView, editor: editor, delegate: delegate, event: event)
    }

    override func select(
        withFrame rect: NSRect, in controlView: NSView, editor: NSText, delegate: Any?,
        start: Int, length: Int
    ) {
        let text = drawingRect(forBounds: rect)
        isPlaced = true
        defer { isPlaced = false }
        super.select(
            withFrame: text, in: controlView, editor: editor, delegate: delegate, start: start, length: length)
    }
}

/// Holds one password field, which it fills, and puts macOS's password menu under it.
///
/// macOS opens the menu 5 points below the field's `frame.minY`, as its parent view counts. That is under
/// the field where y counts upwards, and on top of the text in the renderer's flipped views. This view is
/// not flipped, so the menu opens under it.
final class MacPasswordPlace: NSView {
    private let field: NSView

    /// Takes the place `field` was laid out in.
    init(for field: NSView) {
        self.field = field
        super.init(frame: field.frame)
        wantsLayer = true
        field.frame = bounds
        addSubview(field)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        field.frame = bounds
    }

    /// The view that stands for `widget` among its parent's children: its place, or the widget itself.
    static func of(_ widget: NSView) -> NSView { widget.superview as? MacPasswordPlace ?? widget }

    /// Takes the field out again, with the frame it was laid out in.
    func empty() {
        field.removeFromSuperview()
        field.frame = frame
    }
}

/// The text view inside a `MacTextArea`, whose padding can differ on every edge.
final class MacAreaTextView: NSTextView {
    /// The app's padding and borders, or nil for AppKit's own insets.
    var insets: WidgetInsets? {
        didSet {
            guard insets != oldValue else { return }
            let inset = insets ?? .zero
            textContainerInset = NSSize(
                width: (inset.left + inset.right) / 2, height: (inset.top + inset.bottom) / 2)
            // Inside the app's padding, text starts where a label's or a field's does.
            textContainer?.lineFragmentPadding = insets == nil ? 5 : 2
            invalidateTextContainerOrigin()
        }
    }

    override var textContainerOrigin: NSPoint {
        insets.map { NSPoint(x: $0.left, y: $0.top) } ?? super.textContainerOrigin
    }

    /// Tab leaves the text for the next control, as in a form on the web. Option and Tab still type a tab.
    override func insertTab(_ sender: Any?) { window?.selectKeyView(following: self) }

    override func insertBacktab(_ sender: Any?) { window?.selectKeyView(preceding: self) }
}

/// Several lines of editable text: a text view inside a scroll view. Return
/// adds a line, the text wraps at the view's width, and the view scrolls its
/// own content. AppKit's text view has no placeholder, so a label over the
/// empty text shows it.
final class MacTextArea: NSScrollView, NSTextViewDelegate {
    /// Lets clicks through to the text underneath.
    private final class Hint: NSTextField {
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
    }

    let text = MacAreaTextView()
    private let hint = Hint(labelWithString: "")
    private var maxLength: Int?
    var onChange: ((String) -> Void)?
    var onFocus: ((Bool) -> Void)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        showBars(horizontal: false)
        drawsBackground = false
        text.isRichText = false
        text.allowsUndo = true
        text.drawsBackground = false
        text.isVerticallyResizable = true
        text.isHorizontallyResizable = false
        text.autoresizingMask = [.width]
        text.textContainer?.widthTracksTextView = true
        text.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        text.delegate = self
        documentView = text
        hint.isHidden = true
        hint.usesSingleLineMode = false
        hint.lineBreakMode = .byWordWrapping
        hint.cell?.wraps = true
        hint.cell?.isScrollable = false
        text.addSubview(hint)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func layout() {
        super.layout()
        let inset = text.textContainerInset
        let origin = text.textContainerOrigin
        // The hint is itself a label, whose cell insets its text by the same 2 points as `TextLabel`.
        let padding = (text.textContainer?.lineFragmentPadding ?? 0) - 2
        let width = max(0, text.bounds.width - 2 * (inset.width + padding))
        let height = hint.cell?.cellSize(
            forBounds: NSRect(x: 0, y: 0, width: width, height: .greatestFiniteMagnitude)).height ?? 0
        hint.frame = NSRect(x: origin.x + padding, y: origin.y, width: width, height: height)
    }

    func apply(
        _ props: WidgetProps, font: NSFont, color: NSColor, placeholder: NSColor, alignment: NSTextAlignment
    ) {
        let value = props.value ?? props.text ?? ""

        text.replaceText(with: value)
        maxLength = props.maxLength
        hint.stringValue = props.placeholder ?? ""
        text.setAccessibilityPlaceholderValue(props.placeholder)
        hint.font = font
        hint.textColor = placeholder
        hint.alignment = alignment
        hint.isHidden = !value.isEmpty
        text.font = font
        text.textColor = color
        text.alignment = alignment
        text.insets = props.contentInsets
        // A read-only area refuses edits but stays selectable and copyable.
        text.isEditable = props.enabled != false && props.readOnly != true
        text.isSelectable = props.enabled != false
        // Unset or `true` hands correction back to the person's own settings.
        if props.autocorrect == false {
            text.isAutomaticSpellingCorrectionEnabled = false
            text.isContinuousSpellCheckingEnabled = false
        }
        borderType = props.isCustomDrawn ? .noBorder : .bezelBorder
        let ring: NSFocusRingType = props.drawsOwnFocus ? .none : .default
        focusRingType = ring
        text.focusRingType = ring
        needsLayout = true
    }

    func textDidChange(_ notification: Notification) {
        var value = text.string
        // The view accepts more characters than the app allows, so truncate
        // to `maxLength` before the proposal leaves.
        if let max = maxLength, value.count > max {
            value = String(value.prefix(max))
            text.replaceText(with: value)
        }
        hint.isHidden = !value.isEmpty
        onChange?(value)
    }

    func textDidBeginEditing(_ notification: Notification) { onFocus?(true) }
    func textDidEndEditing(_ notification: Notification) { onFocus?(false) }
}

extension NSView {
    /// The view that takes the keyboard for a widget, and that VoiceOver should know by its name: of a text area,
    /// the text and not the scroll view around it.
    var keyboardTarget: NSView { (self as? MacTextArea)?.text ?? self }
}

extension NSTextField {
    /// Shows `new` text, leaving the caret of a person typing at the text being typed.
    func replaceText(with new: String) {
        guard stringValue != new else { return }
        let old = stringValue
        let caret = currentEditor()?.caret
        stringValue = new
        currentEditor()?.putCaretBack(caret, from: old, to: new)
    }
}

extension NSTextView {
    /// Shows `new` text, leaving the caret of a person typing at the text being typed.
    func replaceText(with new: String) {
        guard string != new else { return }
        let old = string
        let caret = window?.firstResponder === self ? self.caret : nil
        string = new
        putCaretBack(caret, from: old, to: new)
    }
}

extension NSText {
    fileprivate var caret: Int { NSMaxRange(selectedRange) }

    /// AppKit leaves a field's caret as far along as it was, and moves an area's to the end of new text. This
    /// puts it before the same text as it was, or as far along as the new text reaches: the rule of
    /// `caret_in_new_text` in `leptoskit_native`.
    fileprivate func putCaretBack(_ caret: Int?, from old: String, to new: String) {
        guard let caret else { return }
        let after = (old as NSString).substring(from: min(caret, old.utf16.count))
        let length = new.utf16.count
        // `hasSuffix` takes an accent of its own and one in its letter for the same, which differ in length.
        let stays = new.utf16.reversed().starts(with: after.utf16.reversed())
        let place = stays ? length - after.utf16.count : min(caret, length)
        selectedRange = NSRange(location: place, length: 0)
    }
}

extension MacWidgetRenderer {
    func makeControl(_ item: Change.Widget) throws -> NSView {
        switch item.kind {
        case "switch", "Switch":
            let control = NSSwitch()
            control.target = self
            control.action = #selector(toggled(_:))
            return control
        case "checkbox", "Checkbox", "radio", "Radio":
            let control = MacChoiceButton()
            control.radio = ["radio", "Radio"].contains(item.kind)
            control.setButtonType(control.radio ? .radio : .switch)
            control.target = self
            control.action = #selector(toggled(_:))
            return control
        case "slider", "Slider":
            let control = MacValueSlider(value: 0, minValue: 0, maxValue: 1, target: self, action: #selector(slid(_:)))
            control.isContinuous = true
            return control
        case "select", "Select":
            let control = MacSelectButton(frame: .zero, pullsDown: false)
            control.target = self
            control.action = #selector(selectedOption(_:))
            return control
        case "color_picker", "ColorPicker":
            let control = NSColorWell()
            control.target = self
            control.action = #selector(pickedColor(_:))
            return control
        case "linear_progress_indicator", "LinearProgressIndicator", "activity_indicator", "ActivityIndicator":
            let control = NSProgressIndicator()
            control.style = ["activity_indicator", "ActivityIndicator"].contains(item.kind) ? .spinning : .bar
            return control
        default:
            throw NativeAppError(message: "Unsupported native widget: \(item.kind ?? "missing kind")")
        }
    }

    @objc private func selectedOption(_ control: MacSelectButton) {
        guard let id = node(control) else { return }
        let idx = control.indexOfSelectedItem

        guard control.optionValues.indices.contains(idx), let value = control.optionValues[idx] else { return }
        event(id, 1, value)

        if let props = properties[id] { MacControlStyle.apply(props, to: control) }
    }

    @objc private func pickedColor(_ control: NSColorWell) {
        guard let id = node(control) else { return }
        event(id, 1, MacControlStyle.formatHexColor(control.color))
    }

    @objc private func toggled(_ control: NSControl) {
        guard let id = node(control) else { return }
        let checked: Bool

        if let button = control as? MacChoiceButton {
            // AppKit goes from mixed to a state of its own choosing.
            checked = button.radio || properties[id]?.checked != true
        } else {
            checked = (control as? NSSwitch)?.state == .on
        }

        event(id, 6, "{\"checked\":\(checked)}")
        // AppKit can deselect sibling radios before invoking the target. Restore
        // every control from the guest's synchronous response, even on rejection.
        for (id, widget) in widgets {

            if let props = properties[id] { MacControlStyle.apply(props, to: widget) }
        }
    }

    @objc private func slid(_ control: NSSlider) {
        guard let id = node(control) else { return }
        let state = properties[id]?.slider ?? .initial
        event(id, 7, "{\"value\":\(state.snapped(control.doubleValue))}")

        if let props = properties[id] { MacControlStyle.apply(props, to: control) }
    }
}

@MainActor
enum MacControlStyle {
    static func apply(_ props: WidgetProps, to widget: NSView) {
        if let control = widget as? NSControl { control.isEnabled = props.enabled ?? true }

        if let control = widget as? NSSwitch { control.state = props.checked == true ? .on : .off }

        if let control = widget as? MacChoiceButton {
            control.allowsMixedState = !control.radio && props.isMixed
            control.state = control.allowsMixedState ? .mixed : props.checked == true ? .on : .off
            control.isBordered = false
        }

        (widget as? MacSelectButton)?.show(props)

        if let well = widget as? NSColorWell, let hex = props.value, let parsed = parseHexColor(hex) {
            well.color = parsed
        }

        if let control = widget as? NSSlider {
            let state = props.slider ?? .initial
            (control as? MacValueSlider)?.state = state

            control.minValue = state.min
            control.maxValue = state.max
            control.doubleValue = state.value
            control.setAccessibilityValue(NSNumber(value: state.value))
            // Without words VoiceOver says how far along the slider is, "25%" for 3 of 1 to 9.
            control.setAccessibilityValueDescription(props.aria?.resolvedValueText ?? state.value.formatted())
        }

        if let control = widget as? NSProgressIndicator {
            if control.style == .spinning {
                control.isIndeterminate = true

                if props.running ?? true { control.startAnimation(nil) } else { control.stopAnimation(nil) }
            } else {
                switch props.progress ?? .indeterminate {
                case .indeterminate:
                    control.isIndeterminate = true
                    control.startAnimation(nil)
                case .determinate(let value):
                    control.stopAnimation(nil)
                    control.isIndeterminate = false
                    control.minValue = 0
                    control.maxValue = 1
                    control.doubleValue = Double(value)
                }
            }
        }
    }

    static func parseHexColor(_ hex: String) -> NSColor? {
        let cleaned = hex.hasPrefix("#") ? String(hex.dropFirst()) : hex

        guard cleaned.count == 6, let rgb = UInt32(cleaned, radix: 16) else { return nil }

        return NSColor(
            srgbRed: CGFloat((rgb >> 16) & 255) / 255,
            green: CGFloat((rgb >> 8) & 255) / 255,
            blue: CGFloat(rgb & 255) / 255,
            alpha: 1
        )
    }

    static func formatHexColor(_ color: NSColor) -> String {
        let srgb = color.usingColorSpace(.sRGB) ?? color
        let rVal = Int(max(0, min(255, (srgb.redComponent * 255).rounded())))
        let gVal = Int(max(0, min(255, (srgb.greenComponent * 255).rounded())))
        let bVal = Int(max(0, min(255, (srgb.blueComponent * 255).rounded())))

        return String(format: "#%02x%02x%02x", rVal, gVal, bVal)
    }
}

extension NSView {
    /// Shows a control in the light or dark theme its text can be read in. AppKit picks the fill of a field and
    /// a button, and the color of a selection, to suit its own text. An app's color goes with its page instead:
    /// white text on a dark page cannot be read on the light theme's white field. A color that shows on either
    /// fill leaves the app's theme, as `dark_fill` in `leptoskit_appkit` does.
    func suitFill(to text: UInt32?) {
        let name: NSAppearance.Name? = switch text.map(Self.luminance) {
        // Where the contrast with the light theme's white field, and with the dark one's #1e1e1e, falls under
        // 2 to 1.
        case let light? where light > 0.475: .darkAqua
        case let dark? where dark < 0.076: .aqua
        default: nil
        }

        if appearance?.name != name { appearance = name.flatMap(NSAppearance.init(named:)) }
    }

    private static func luminance(_ rgba: UInt32) -> Double {
        let linear = [24, 16, 8].map { (shift: UInt32) in
            let value = Double((rgba >> shift) & 255) / 255

            return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
        }

        return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
    }
}
