import LeptosKitBridge
import UIKit

/// The app's button, which a header of a table can hold.
final class MobileButton: UIButton {}

/// A label that draws its text inside its padding.
final class MobileLabel: UILabel {
    var insets = WidgetInsets.zero {
        didSet { if insets != oldValue { setNeedsDisplay() } }
    }

    /// Whether the text shown carries a paragraph style or spans.
    private var isStyled = false

    /// Call before giving the label its font, color, and text. A plain string set over a styled one
    /// keeps the styled one's line height and baseline offset, which cut the new text off in a box
    /// measured without them, so plain text starts from none.
    func prepare(styled: Bool) {
        if isStyled, !styled { attributedText = nil }
        isStyled = styled
    }

    override func drawText(in rect: CGRect) { super.drawText(in: insets.inset(rect)) }

    /// UIKit describes text only once something like VoiceOver is on. A label says it itself, so a view that
    /// holds one knows that there is something to find in it.
    private var isRead = true
    private var traits = UIAccessibilityTraits.staticText

    override var isAccessibilityElement: Bool {
        get { isRead && !(accessibilityLabel ?? text ?? "").isEmpty }
        set { isRead = newValue }
    }

    override var accessibilityTraits: UIAccessibilityTraits {
        get { traits }
        set { traits = newValue }
    }
}

/// A single-line field that keeps its text, its placeholder, and its caret inside its padding.
final class MobileTextField: UITextField {
    var insets = WidgetInsets.zero {
        didSet { if insets != oldValue { setNeedsLayout() } }
    }

    override func textRect(forBounds bounds: CGRect) -> CGRect { insets.inset(super.textRect(forBounds: bounds)) }
    override func editingRect(forBounds bounds: CGRect) -> CGRect {
        insets.inset(super.editingRect(forBounds: bounds))
    }

    /// What the app declares, besides what UIKit says of a text field once something like VoiceOver is on.
    private var declaredTraits = UIAccessibilityTraits.none

    override var accessibilityTraits: UIAccessibilityTraits {
        get { super.accessibilityTraits.union(declaredTraits) }
        set { declaredTraits = newValue }
    }
}

/// A `UISwitch` scaled into the box layout gives it, as `leptoskit_uikit` scales it. UIKit draws a
/// switch at one size, whatever its frame says, and that size changes between iOS versions.
final class MobileSwitch: UIView {
    let control = UISwitch()

    override init(frame: CGRect) {
        super.init(frame: frame)
        addSubview(control)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        let natural = control.bounds.size

        guard natural.width > 0, natural.height > 0, bounds.width > 0, bounds.height > 0 else { return }

        let scale = min(bounds.width / natural.width, bounds.height / natural.height)
        control.transform = CGAffineTransform(scaleX: scale, y: scale)
        control.center = CGPoint(x: bounds.midX, y: bounds.midY)
    }
}

/// Several lines of editable text. Return adds a line, the text wraps, and the
/// view scrolls its own content. `UITextView` has no placeholder, so a label
/// over the empty text shows it.
final class MobileTextArea: UITextView {
    /// The insets and the line padding of a new `UITextView`.
    private static let naturalInset = UIEdgeInsets(top: 8, left: 0, bottom: 8, right: 0)
    private static let naturalPadding: CGFloat = 5

    let hint = UILabel()

    override init(frame: CGRect, textContainer: NSTextContainer?) {
        super.init(frame: frame, textContainer: textContainer)
        backgroundColor = .clear
        hint.numberOfLines = 0
        hint.isUserInteractionEnabled = false
        hint.isAccessibilityElement = false
        addSubview(hint)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    /// Places the text inside the app's padding, or inside UIKit's own when the app sets none.
    func pad(_ insets: WidgetInsets?) {
        let inset = insets.map { UIEdgeInsets(top: $0.top, left: $0.left, bottom: $0.bottom, right: $0.right) }
            ?? Self.naturalInset

        if textContainerInset != inset { textContainerInset = inset }
        let padding = insets == nil ? Self.naturalPadding : 0

        if textContainer.lineFragmentPadding != padding { textContainer.lineFragmentPadding = padding }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let inset = textContainerInset
        let padding = textContainer.lineFragmentPadding
        let width = max(0, bounds.width - inset.left - inset.right - 2 * padding)
        hint.frame = CGRect(
            x: inset.left + padding, y: inset.top, width: width,
            height: hint.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height)
    }

    /// VoiceOver reads the placeholder of an empty text field with the field.
    override var accessibilityValue: String? {
        get { text.isEmpty ? hint.text : super.accessibilityValue }
        set { super.accessibilityValue = newValue }
    }

    /// What the app declares, besides what UIKit says of a text field once something like VoiceOver is on.
    private var declaredTraits = UIAccessibilityTraits.none

    override var accessibilityTraits: UIAccessibilityTraits {
        get { super.accessibilityTraits.union(declaredTraits) }
        set { declaredTraits = newValue }
    }
}

/// UIKit calls every color well "Color", whatever label it is given.
final class MobileColorWell: UIColorWell {
    private var name: String?

    override var accessibilityLabel: String? {
        get { name ?? super.accessibilityLabel }
        set { name = newValue }
    }
}

/// Native controls and keyboard gestures for the generated iOS renderer.
extension MobileWidgetRenderer: UITextFieldDelegate, UITextViewDelegate, UIGestureRecognizerDelegate {
    /// Press in and out follow the events on which UIKit sets and clears the
    /// button's highlight, so `active:` styles track it.
    func makeButton(_ id: Int) -> UIButton {
        let button = MobileButton(type: .system)
        button.addAction(UIAction { [weak self] _ in self?.event(id, 0) }, for: .touchUpInside)
        button.addAction(
            UIAction { [weak self] _ in self?.event(id, Self.pressIn) }, for: [.touchDown, .touchDragEnter])
        button.addAction(
            UIAction { [weak self] _ in self?.event(id, Self.pressOut) },
            for: [.touchDragExit, .touchUpInside, .touchUpOutside, .touchCancel])

        return button
    }

    func makePressable(_ id: Int) -> UIView {
        let press = PressView()
        press.onHold = { [weak self] held in self?.event(id, held ? Self.pressIn : Self.pressOut) }
        press.onActivate = { [weak self] in self?.event(id, 0) }
        press.onFocus = { [weak self] focused in self?.focusChanged(id, focused) }
        press.isUserInteractionEnabled = true
        press.addGestureRecognizer(
            UITapGestureRecognizer(
                target: self, action: #selector(pressedWidget(_:))))

        return press
    }

    func makeTextField(_ id: Int, secure: Bool = false) -> UITextField {
        let field = MobileTextField()
        field.delegate = self

        if secure { field.maskEntry() }
        field.addAction(
            UIAction { [weak self, weak field] _ in
                guard let self, let field else { return }
                self.edit(id, field.text ?? "")
            }, for: .editingChanged)

        return field
    }

    func makeSelect(_ id: Int) -> MobileSelectButton {
        let button = MobileSelectButton(type: .system)
        button.onSelect = { [weak self] value in self?.event(id, 1, value) }

        return button
    }

    func makeColorPicker(_ id: Int) -> UIColorWell {
        let well = MobileColorWell()
        well.supportsAlpha = false
        well.addAction(UIAction { [weak self, weak well] _ in
            guard let self, let color = well?.selectedColor else { return }
            self.event(id, 1, WidgetStyle.formatHexColor(color))
        }, for: .valueChanged)

        return well
    }

    func makeTextArea() -> MobileTextArea {
        let area = MobileTextArea()
        area.delegate = self

        return area
    }

    func textViewDidChange(_ textView: UITextView) {
        edit(textView.tag, textView.text ?? "")
        (textView as? MobileTextArea)?.hint.isHidden = !textView.text.isEmpty
    }

    func textViewDidBeginEditing(_ textView: UITextView) { focusChanged(textView.tag, true) }
    func textViewDidEndEditing(_ textView: UITextView) { focusChanged(textView.tag, false) }

    func textView(
        _ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String
    ) -> Bool {
        guard let max = properties[textView.tag]?.maxLength else { return true }

        let current = (textView.text as NSString?)?.length ?? 0
        return current - range.length + (text as NSString).length <= max
    }

    func makeControl(_ item: Change.Widget) throws -> UIView {
        let widget: UIView
        switch item.kind {
        case "switch", "Switch": widget = makeSwitch(item.id)
        case "checkbox", "Checkbox", "radio", "Radio":
            widget = makeChoice(item.id, radio: ["radio", "Radio"].contains(item.kind))
        case "slider", "Slider": widget = makeSlider(item.id)
        case "select", "Select": widget = makeSelect(item.id)
        case "color_picker", "ColorPicker": widget = makeColorPicker(item.id)
        case "linear_progress_indicator", "LinearProgressIndicator": widget = LinearProgressView()
        case "activity_indicator", "ActivityIndicator": widget = UIActivityIndicatorView(style: .medium)
        default:
            throw NativeAppError(message: "Unsupported native widget: \(item.kind ?? "missing kind")")
        }

        return widget
    }

    func makeSwitch(_ id: Int) -> MobileSwitch {
        let widget = MobileSwitch()
        let control = widget.control
        control.addAction(UIAction { [weak self, weak control] _ in
            guard let self, let control else { return }
            self.event(id, 6, "{\"checked\":\(control.isOn)}")
            control.isOn = self.properties[id]?.checked ?? false
        }, for: .valueChanged)

        return widget
    }

    func makeChoice(_ id: Int, radio: Bool) -> UIButton {
        // A system button draws a filled box behind its picture while it is selected.
        let button = ChoiceButton(type: .custom)
        button.radio = radio
        button.addAction(UIAction { [weak self, weak button] _ in
            guard let self, let button else { return }
            let checked = radio || !(self.properties[id]?.checked ?? false)
            self.event(id, 6, "{\"checked\":\(checked)}")
            button.isSelected = self.properties[id]?.checked ?? false
        }, for: .touchUpInside)

        return button
    }

    func makeSlider(_ id: Int) -> UISlider {
        let slider = ValueSlider()
        slider.onStep = { [weak self, weak slider] increment in

            guard let self, let slider else { return }
            let state = self.properties[id]?.slider ?? .initial
            let step = state.step ?? (state.max - state.min) / 100
            let value = state.snapped(state.value + (increment ? step : -step))
            self.event(id, 7, "{\"value\":\(value)}")
            slider.value = (self.properties[id]?.slider ?? .initial).coordinate
        }
        slider.addAction(UIAction { [weak self, weak slider] _ in
            guard let self, let slider else { return }
            let state = self.properties[id]?.slider ?? .initial
            self.event(id, 7, "{\"value\":\(state.proposal(slider.value))}")
            slider.value = (self.properties[id]?.slider ?? .initial).coordinate
        }, for: .valueChanged)

        return slider
    }

    @objc func dismissKeyboard() { view.endEditing(true) }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        acceptsDismissal(from: touch.view)
    }

    /// Keep text selection and moving between fields under UIKit's control.
    func acceptsDismissal(from touched: UIView?) -> Bool {
        var ancestor = touched

        while let current = ancestor {
            // A review's panel puts the keyboard away itself, after its buttons have done their work.
            if current is UITextField || current is UITextView || current is DevtoolsPanel { return false }
            ancestor = current.superview
        }

        return true
    }

    func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
    ) -> Bool { true }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        // End editing before submitting so a handler can deliberately focus its
        // next field without having that focus dismissed afterwards.
        let text = textField.text ?? ""
        textField.resignFirstResponder()
        event(textField.tag, 2, text)

        return false
    }

    func textFieldDidBeginEditing(_ textField: UITextField) { focusChanged(textField.tag, true) }
    func textFieldDidEndEditing(_ textField: UITextField) { focusChanged(textField.tag, false) }

    func textField(
        _ textField: UITextField, shouldChangeCharactersIn range: NSRange, replacementString string: String
    ) -> Bool {
        guard let props = properties[textField.tag] else { return true }

        // A read-only field refuses every edit and stays selectable.
        if props.readOnly == true { return false }

        guard let max = props.maxLength else { return true }

        let current = (textField.text as NSString?)?.length ?? 0
        let replacementLength = (string as NSString).length
        return current - range.length + replacementLength <= max
    }
}
