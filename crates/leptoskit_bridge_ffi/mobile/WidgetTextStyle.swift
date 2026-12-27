import UIKit

/// Applies each text-capable view's existing UIKit defaults.
@MainActor
enum WidgetTextStyle {
    private static let defaultSize: CGFloat = 14

    static func apply(_ props: WidgetProps, to widget: UIView) {
        let font = font(props)
        let alignment = alignment(props)

        if let label = widget as? MobileLabel {
            let lineHeight = props.lineHeight?.points(fontSize: font.pointSize)
            let spans = props.spans ?? []
            label.insets = props.contentInsets ?? .zero
            label.prepare(styled: lineHeight != nil || !spans.isEmpty)
            let accessibilityLabel = props.accessibilityLabel ?? props.text

            if label.accessibilityLabel != accessibilityLabel { label.accessibilityLabel = accessibilityLabel }
            let accessibilityValue = props.accessibilityLabel == nil ? nil : props.text

            if label.accessibilityValue != accessibilityValue { label.accessibilityValue = accessibilityValue }

            if label.font !== font { label.font = font }
            let color = textColor(props)

            if label.textColor != color { label.textColor = color }

            if label.textAlignment != alignment { label.textAlignment = alignment }

            if !spans.isEmpty {
                let rich = attributed(
                    spans: spans, props: props, baseFont: font, baseColor: color,
                    alignment: alignment, lineHeight: lineHeight)

                if label.attributedText != rich { label.attributedText = rich }
            } else if let lineHeight {
                let lined = lined(props.text ?? "", font: font, color: color, alignment: alignment,
                                  lineHeight: lineHeight)

                if label.attributedText != lined { label.attributedText = lined }
            } else if label.text != props.text {
                label.text = props.text
            }
        }

        if let button = widget as? UIButton {
            if !(button is MobileSelectButton) { button.setTitle(props.text, for: .normal) }
            button.titleLabel?.font = font
            button.setTitleColor(
                props.color.map(WidgetStyle.color) ?? .systemBlue,
                for: .normal
            )
            button.isEnabled = props.enabled ?? true
        }

        if let field = widget as? UITextField {
            applyField(props, to: field, font: font, alignment: alignment)
        }

        if let area = widget as? MobileTextArea {
            applyArea(props, to: area, font: font, alignment: alignment)
        }
    }

    private static func attributed(
        spans: [WidgetTextSpan], props: WidgetProps, baseFont: UIFont, baseColor: UIColor,
        alignment: NSTextAlignment, lineHeight: CGFloat?
    ) -> NSAttributedString {
        let result = NSMutableAttributedString()
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = alignment
        paragraph.lineBreakMode = .byWordWrapping

        if let lineHeight {
            paragraph.minimumLineHeight = lineHeight
            paragraph.maximumLineHeight = lineHeight
        }

        for span in spans {
            let spanFont = resolveFont(
                size: props.fontSize ?? defaultSize,
                family: props.fontFamily?.declared,
                weightName: span.fontWeight ?? props.fontWeight,
                italic: span.italic ?? props.italic ?? false)
            var attrs: [NSAttributedString.Key: Any] = [
                .font: spanFont,
                .foregroundColor: span.color.map(WidgetStyle.color) ?? baseColor,
                .paragraphStyle: paragraph
            ]

            if let bg = span.background { attrs[.backgroundColor] = WidgetStyle.color(bg) }

            if let lineHeight {
                attrs[.baselineOffset] = (lineHeight - (baseFont.ascender - baseFont.descender)) / 2
            }

            result.append(NSAttributedString(string: span.text, attributes: attrs))
        }

        return result
    }

    private static func applyArea(
        _ props: WidgetProps, to area: MobileTextArea, font: UIFont, alignment: NSTextAlignment
    ) {
        let value = props.value ?? props.text ?? ""

        area.replaceText(with: value)

        area.hint.text = props.placeholder
        area.hint.font = font
        area.hint.textColor = placeholderColor(props)
        area.hint.textAlignment = alignment
        area.hint.isHidden = !value.isEmpty
        area.setNeedsLayout()
        area.textContentType = contentType(props.textContent)
        area.font = font
        area.textColor = textColor(props)
        area.textAlignment = alignment
        // A read-only area refuses edits but stays selectable and copyable.
        area.isEditable = props.enabled != false && props.readOnly != true
        area.isSelectable = props.enabled != false
        area.pad(props.contentInsets)
        if let keyboard = props.keyboard {
            area.keyboardType = keyboardType(keyboard)
        }
        if let capitalize = props.capitalize {
            area.autocapitalizationType = capitalization(capitalize)
        }
        // Unset or `true` hands correction back to the platform's default.
        let corrects = props.autocorrect != false
        area.autocorrectionType = corrects ? .default : .no
        area.spellCheckingType = corrects ? .default : .no
    }

    /// Text whose every line is `lineHeight` tall with its glyphs centered, as
    /// CSS's `line-height` sets them and `UIKitTextMeasurer` measures them.
    static func lined(
        _ text: String, font: UIFont, color: UIColor, alignment: NSTextAlignment, lineHeight: CGFloat
    ) -> NSAttributedString {
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = alignment
        paragraph.lineBreakMode = .byWordWrapping
        paragraph.minimumLineHeight = lineHeight
        paragraph.maximumLineHeight = lineHeight

        return NSAttributedString(string: text, attributes: [
            .font: font, .foregroundColor: color, .paragraphStyle: paragraph,
            // UIKit puts a line's extra height above its glyphs; this centers them.
            .baselineOffset: (lineHeight - (font.ascender - font.descender)) / 2
        ])
    }

    /// How strongly a placeholder shows its field's text color, as on macOS.
    private static let placeholderOpacity: CGFloat = 0.45

    /// The field's own text color, faded, so it reads on any background the app paints. Without a text
    /// color it is the system's placeholder color, which adapts to the appearance as the text does.
    private static func placeholderColor(_ props: WidgetProps) -> UIColor {
        guard let text = props.color.map(WidgetStyle.color) else { return .placeholderText }

        return text.withAlphaComponent(placeholderOpacity * text.cgColor.alpha)
    }

    private static func applyField(
        _ props: WidgetProps, to field: UITextField, font: UIFont, alignment: NSTextAlignment
    ) {
        let value = props.value ?? props.text ?? ""

        field.replaceText(with: value)

        (field as? MobileTextField)?.insets = props.contentInsets ?? .zero
        field.attributedPlaceholder = props.placeholder.map {
            NSAttributedString(string: $0, attributes: [.foregroundColor: placeholderColor(props)])
        }
        field.textContentType = contentType(props.textContent)
        field.font = font
        field.textColor = textColor(props)
        field.textAlignment = alignment
        field.isEnabled = props.enabled ?? true
        // iOS shaping: keyboard, capitalization, correction, and the return key.
        if let keyboard = props.keyboard {
            field.keyboardType = keyboardType(keyboard)
        }
        if let capitalize = props.capitalize {
            field.autocapitalizationType = capitalization(capitalize)
        }
        // Unset or `true` hands correction back to the platform's default.
        let corrects = props.autocorrect != false
        field.autocorrectionType = corrects ? .default : .no
        field.spellCheckingType = corrects ? .default : .no
        if let label = props.submitLabel {
            field.returnKeyType = returnKey(label)
        }
    }

    private static func contentType(_ content: TextContent?) -> UITextContentType? {
        switch content {
        case .username: .username
        case .email: .emailAddress
        case .currentPassword: .password
        case .newPassword: .newPassword
        case nil: nil
        }
    }

    private static func textColor(_ props: WidgetProps) -> UIColor {
        props.color.map(WidgetStyle.color) ?? .label
    }

    private static func alignment(_ props: WidgetProps) -> NSTextAlignment {
        switch props.textAlign {
        case "center": .center
        case "end": props.isRtl ? .left : .right
        case "start": props.isRtl ? .right : .left
        default: props.isRtl ? .right : .natural
        }
    }

    /// System fonts by size, weight, and slant: every label asks for one, and a
    /// screen uses only a few.
    private static var fonts: [FontKey: UIFont] = [:]

    /// The most fonts kept: an animated arbitrary size makes a new one every
    /// frame, and the cache outlives every app the process runs.
    private static let fontLimit = 64

    private struct FontKey: Hashable {
        let size: CGFloat
        let weight: CGFloat
        let italic: Bool
        /// A system font made before the person turned Bold Text on or off stays as it was.
        let boldText: Bool
    }

    /// The font every text view draws in: the declared face its family,
    /// weight, and style choose, as layout measured it, else the system font.
    private static func font(_ props: WidgetProps) -> UIFont {
        resolveFont(
            size: props.fontSize ?? defaultSize,
            family: props.fontFamily?.declared,
            weightName: props.fontWeight,
            italic: props.italic ?? false)
    }

    private static func resolveFont(
        size: CGFloat, family: UInt32?, weightName: String?, italic: Bool
    ) -> UIFont {
        if let declared = NativeFonts.font(
            family: family, weight: weightName, italic: italic, size: size
        ) {
            return declared as UIFont
        }

        let weight = WidgetFontWeight.uiKit(weightName)
        let key = FontKey(
            size: size, weight: weight.rawValue, italic: italic, boldText: UIAccessibility.isBoldTextEnabled)

        if let cached = fonts[key] { return cached }

        let base = UIFont.systemFont(ofSize: size, weight: weight)
        let font: UIFont

        if italic, let desc = base.fontDescriptor.withSymbolicTraits(.traitItalic) {
            font = UIFont(descriptor: desc, size: size)
        } else {
            font = base
        }

        if fonts.count >= fontLimit { fonts.removeAll(keepingCapacity: true) }

        fonts[key] = font

        return font
    }

    private static func keyboardType(_ keyboard: String) -> UIKeyboardType {
        switch keyboard {
        case "email": .emailAddress
        case "number": .numberPad
        case "decimal": .decimalPad
        case "phone": .phonePad
        case "url": .URL
        case "search": .webSearch
        // No picker: the ISO text's digits and separators.
        case "date", "time", "date_time": .numbersAndPunctuation
        default: .default
        }
    }

    private static func capitalization(_ capitalize: String) -> UITextAutocapitalizationType {
        switch capitalize {
        case "none": .none
        case "words": .words
        case "sentences": .sentences
        case "characters": .allCharacters
        default: .sentences
        }
    }

    private static func returnKey(_ label: String) -> UIReturnKeyType {
        switch label {
        case "go": .go
        case "next": .next
        case "search": .search
        case "send": .send
        case "done": .done
        default: .default
        }
    }
}

/// UIKit's weight for each weight a render transaction names: ultralight is
/// CSS's 100 and thin its 200, as Apple's fonts number them, and heavy is 800.
enum WidgetFontWeight {
    static func uiKit(_ name: String?) -> UIFont.Weight {
        switch name {
        case "thin": .ultraLight
        case "extra_light": .thin
        case "light": .light
        case "medium": .medium
        case "semibold": .semibold
        case "bold": .bold
        case "extra_bold": .heavy
        case "black": .black
        default: .regular
        }
    }
}

extension UITextField {
    /// Masks the field's text, and keeps the keyboard from correcting or learning it.
    func maskEntry() {
        isSecureTextEntry = true
        autocorrectionType = .no
        spellCheckingType = .no
        autocapitalizationType = .none
    }
}

extension UITextField {
    /// Shows `new` text, leaving the cursor of a person typing where it was.
    func replaceText(with new: String) {
        let old = text ?? ""

        if old != new { keepCursor(from: old, to: new) { text = new } }
    }
}

extension UITextView {
    /// Shows `new` text, leaving the cursor of a person typing where it was.
    func replaceText(with new: String) {
        let old = text ?? ""

        if old != new { keepCursor(from: old, to: new) { text = new } }
    }
}

extension UITextInput where Self: UIView {
    /// Runs `assign`, which shows `new` in place of `old`. UIKit moves the cursor to the end of new text;
    /// this puts it before the same text as it was, or as far along as the new text reaches.
    fileprivate func keepCursor(from old: String, to new: String, assign: () -> Void) {
        guard isFirstResponder, let selection = selectedTextRange else { return assign() }
        let cursor = min(offset(from: beginningOfDocument, to: selection.end), old.utf16.count)
        let after = (old as NSString).substring(from: cursor)
        assign()
        let length = new.utf16.count
        // `hasSuffix` takes an accent of its own and one in its letter for the same, which differ in length.
        let stays = new.utf16.reversed().starts(with: after.utf16.reversed())
        let target = stays ? length - after.utf16.count : min(cursor, length)

        guard let position = position(from: beginningOfDocument, offset: max(target, 0)) else { return }
        selectedTextRange = textRange(from: position, to: position)
    }
}
