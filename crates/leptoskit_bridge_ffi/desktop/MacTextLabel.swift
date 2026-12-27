import AppKit

/// A static text label that draws its own string.
///
/// An `NSTextField` label is a control, a cell, and a private drawing subview,
/// and a text change runs through all three; a screen of changing numbers spends
/// most of its frame there. This view draws the same attributed string into the
/// box layout measured for it (see `AppKitTextMeasurer`): line-fragment origins,
/// word wrapping, and the horizontal inset a label cell reserves. Like `UILabel`
/// and Android's `TextView`, it is not selectable.
///
/// It inks exactly the pixels an `NSTextField` label inks. AppKit's own label
/// also darkens glyph edges with private font dilation, which no public drawing
/// API offers, so edges here are a shade lighter.
final class TextLabel: TablePartView {
    /// The horizontal inset a label cell draws its text with, on each side;
    /// a centered paragraph reserves it twice.
    private static let inset: CGFloat = 2

    private(set) var text = ""
    private(set) var font = NSFont.systemFont(ofSize: NSFont.systemFontSize)
    private(set) var textColor = NSColor.labelColor
    private(set) var alignment = NSTextAlignment.natural
    /// The height of every line, or nil for the font's own.
    private(set) var lineHeight: CGFloat?
    private(set) var spans: [WidgetTextSpan]?
    /// The padding and borders around the text, inside the label's frame.
    private(set) var insets = WidgetInsets.zero
    private var string = NSAttributedString()

    override var isFlipped: Bool { true }

    /// Updates what the label shows, redrawing only when something changed.
    func update(
        text: String, font: NSFont, color: NSColor, alignment: NSTextAlignment,
        lineHeight: CGFloat? = nil, insets: WidgetInsets = .zero, spans: [WidgetTextSpan]? = nil,
        spanFont: ((WidgetTextSpan) -> NSFont)? = nil,
        spanColor: ((UInt32) -> NSColor)? = nil
    ) {
        guard text != self.text || font != self.font || color != textColor || alignment != self.alignment
            || lineHeight != self.lineHeight || insets != self.insets || spans != self.spans
        else { return }

        self.text = text
        self.font = font
        textColor = color
        self.alignment = alignment
        self.lineHeight = lineHeight
        self.insets = insets
        self.spans = spans
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = alignment
        paragraph.lineBreakMode = .byWordWrapping

        // Every line is exactly the line height with its glyphs centered, as
        // `AppKitTextMeasurer` measures them: AppKit puts the extra above the glyphs.
        if let lineHeight {
            paragraph.minimumLineHeight = lineHeight
            paragraph.maximumLineHeight = lineHeight
        }

        if let spans, !spans.isEmpty {
            let built = NSMutableAttributedString()

            for span in spans {
                let runFont = spanFont?(span) ?? font
                var attrs: [NSAttributedString.Key: Any] = [
                    .font: runFont,
                    .foregroundColor: span.color.flatMap { spanColor?($0) } ?? color,
                    .paragraphStyle: paragraph
                ]

                if let bg = span.background.flatMap({ spanColor?($0) }) { attrs[.backgroundColor] = bg }

                if let lineHeight {
                    attrs[.baselineOffset] = (lineHeight - (font.ascender - font.descender)) / 2
                }

                built.append(NSAttributedString(string: span.text, attributes: attrs))
            }

            string = built
        } else {
            var attributes: [NSAttributedString.Key: Any] = [
                .font: font, .foregroundColor: color, .paragraphStyle: paragraph
            ]

            if let lineHeight {
                attributes[.baselineOffset] = (lineHeight - (font.ascender - font.descender)) / 2
            }

            string = NSAttributedString(string: text, attributes: attributes)
        }

        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        let inset = alignment == .center ? Self.inset * 2 : Self.inset
        string.draw(with: insets.inset(bounds).insetBy(dx: inset, dy: 0), options: .usesLineFragmentOrigin)
    }

    /// The default label color is dynamic: it resolves again in the new appearance.
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }

    /// Whether the app has sent the person here, as to the heading of a page they came to. Only then does the text
    /// take the keyboard, so VoiceOver comes along and Tab goes on from it, and only until they leave.
    private var isVisited = false

    override var acceptsFirstResponder: Bool { isVisited }

    override func resignFirstResponder() -> Bool {
        isVisited = false

        return super.resignFirstResponder()
    }

    func visit() {
        isVisited = true
        isVisited = window?.makeFirstResponder(self) == true
    }

    /// What the app says the text is, which a role such as a heading changes.
    var aria: WidgetAria?
    private var isHeading: Bool { aria?.role == "heading" }

    override func isAccessibilityElement() -> Bool {
        aria?.ariaHidden != true && aria?.role != "none" && aria?.role != "presentation"
    }

    override func accessibilityRole() -> NSAccessibility.Role? {
        aria.flatMap { MacWidgetAccessibility.role($0.role) } ?? .staticText
    }

    /// A heading's name is its text, because its value is its level.
    override func accessibilityLabel() -> String? {
        let label = super.accessibilityLabel()

        return isHeading && (label ?? "").isEmpty ? text : label
    }

    override func accessibilityValue() -> Any? {
        if let value = aria?.resolvedValueText { return value }

        return isHeading ? aria?.ariaLevel.map { NSNumber(value: $0) } : text
    }
}
