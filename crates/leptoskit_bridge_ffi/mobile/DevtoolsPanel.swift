import UIKit

/// The panel of a guided review: a card over the app that says what to look at,
/// switches between the versions, and takes comments. What it says and what its
/// buttons do is the hub's to decide, so this only draws it.
///
/// Its header folds it away and unfolds it, and drags it to the other edge of
/// the screen when it covers what you want to see. Each version of an app is a
/// new view, so both are kept for the process.
@MainActor
final class DevtoolsPanel: UIView {
    /// Whether only the header shows.
    static var folded = false
    /// Whether it is at the top of the screen.
    static var atTop = false

    private static let margin: CGFloat = 12
    private static let maximumWidth: CGFloat = 440
    private static let touch: CGFloat = 44
    /// How long the hub has to answer a button before it can be pressed again.
    private static let patience: TimeInterval = 1

    /// Tells the hub which button was pressed, and what the field had in it.
    private let press: (String, String) -> Void
    private let stack = UIStackView()
    let header = DevtoolsPanelHeader()
    private let body = UIScrollView()
    let title = UILabel()
    let text = UILabel()
    let choices = DevtoolsPanelRow(gap: 0)
    let field = UITextView()
    private let hint = UILabel()
    let buttons = DevtoolsPanelRow(gap: 8)
    private var top: NSLayoutConstraint?
    private var bottom: NSLayoutConstraint?
    private var wide: NSLayoutConstraint?
    /// As wide as the header, which doesn't give way to it. The parts that are folded away do.
    private var narrow: NSLayoutConstraint?
    private var shown: DevtoolsGuide?
    private var pressedAt: Date?

    init(press: @escaping (String, String) -> Void) {
        self.press = press
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        backgroundColor = DevtoolsPanelColor.surface
        layer.cornerRadius = 20
        layer.cornerCurve = .continuous
        layer.shadowOpacity = 0.25
        layer.shadowRadius = 16
        layer.shadowOffset = CGSize(width: 0, height: 4)
        accessibilityIdentifier = "leptoskit-review"

        header.addAction(UIAction { [weak self] _ in self?.fold() }, for: .touchUpInside)
        header.addGestureRecognizer(UIPanGestureRecognizer(target: self, action: #selector(drag)))

        title.font = .preferredFont(forTextStyle: .headline)
        title.accessibilityTraits = .header
        text.font = .preferredFont(forTextStyle: .subheadline)

        for label in [title, text] {
            label.textColor = DevtoolsPanelColor.ink
            label.numberOfLines = 0
            label.adjustsFontForContentSizeCategory = true
        }

        choices.backgroundColor = DevtoolsPanelColor.wash
        choices.layer.cornerRadius = 12
        choices.layer.cornerCurve = .continuous
        choices.isLayoutMarginsRelativeArrangement = true
        choices.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 3, leading: 3, bottom: 3, trailing: 3)
        arrangeField()
        arrangeParts()
        registerForTraitChanges([UITraitVerticalSizeClass.self]) { (panel: DevtoolsPanel, _) in panel.arrange() }
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (panel: DevtoolsPanel, _) in
            panel.showButtons()
        }
    }

    required init?(coder: NSCoder) { nil }

    /// Lies over everything in `view`, above the keyboard.
    func attach(to view: UIView) {
        view.addSubview(self)
        let safe = view.safeAreaLayoutGuide
        wide = widthAnchor.constraint(equalToConstant: Self.maximumWidth)
        narrow = widthAnchor.constraint(equalToConstant: 0)

        for constraint in [wide, narrow] { constraint?.priority = UILayoutPriority(800) }

        top = topAnchor.constraint(equalTo: safe.topAnchor, constant: Self.margin)
        bottom = bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor, constant: -Self.margin)
        NSLayoutConstraint.activate([
            centerXAnchor.constraint(equalTo: safe.centerXAnchor),
            leadingAnchor.constraint(greaterThanOrEqualTo: safe.leadingAnchor, constant: Self.margin),
            topAnchor.constraint(greaterThanOrEqualTo: safe.topAnchor, constant: Self.margin),
            bottomAnchor.constraint(lessThanOrEqualTo: view.keyboardLayoutGuide.topAnchor, constant: -Self.margin),
            // Long words scroll, so the buttons are always on the screen.
            body.heightAnchor.constraint(lessThanOrEqualTo: view.heightAnchor, multiplier: 0.4)
        ])
        arrange()
    }

    /// Says what `guide` says. The field keeps its words for as long as there is one.
    func show(_ guide: DevtoolsGuide) {
        let before = shown

        guard guide != before else { return }
        shown = guide
        pressedAt = nil
        header.caption.text = guide.caption
        title.text = guide.title
        text.text = guide.text
        showButtons()
        hint.text = guide.field
        field.accessibilityLabel = guide.field

        let isAsking = guide.field != nil && before?.field == nil

        if guide.field == nil { field.resignFirstResponder() }
        if isAsking { field.text = "" }
        arrange()

        if isAsking {
            field.becomeFirstResponder()
        } else if guide.title != before?.title || guide.text != before?.text {
            let words = [guide.title, guide.text].filter { !$0.isEmpty }.joined(separator: ". ")
            UIAccessibility.post(notification: .announcement, argument: words)
        }
    }

    private func showButtons() {
        guard let shown else { return }
        choices.show(shown.choices, as: .choice) { [weak self] in self?.pressed($0) }
        buttons.show(shown.buttons, as: .action) { [weak self] in self?.pressed($0) }
    }

    private func pressed(_ button: String) {
        // The answer is on its way, and a second tap would do the next thing too.
        if let pressedAt, Date().timeIntervalSince(pressedAt) < Self.patience { return }
        pressedAt = Date()
        press(button, shown?.field == nil ? "" : field.text)
    }

    private func fold() {
        // What asks for words can't be answered folded away.
        guard shown?.field == nil else { return }
        Self.folded.toggle()
        arrange()
        UIAccessibility.post(notification: .layoutChanged, argument: header)
    }

    private func move(up: Bool) {
        Self.atTop = up
        arrange()
    }

    /// Shows the parts that have something to say, at the edge it was last put.
    private func arrange() {
        let isAsking = shown?.field != nil
        let isFolded = Self.folded && !isAsking
        // Above the keyboard of a phone held sideways there is room for the field and the buttons.
        let isTight = isAsking && traitCollection.verticalSizeClass == .compact
        header.isHidden = isTight
        title.isHidden = title.text?.isEmpty != false
        text.isHidden = text.text?.isEmpty != false
        body.superview?.isHidden = isFolded || isTight || (title.isHidden && text.isHidden)
        wide?.constant = isTight ? 2 * Self.maximumWidth : Self.maximumWidth
        choices.superview?.isHidden = isFolded || isTight || choices.arrangedSubviews.isEmpty
        field.superview?.isHidden = !isAsking
        buttons.superview?.isHidden = isFolded || buttons.arrangedSubviews.isEmpty
        stack.directionalLayoutMargins.bottom = isFolded ? 0 : 16
        hint.isHidden = field.hasText
        header.say(isFolded: isFolded, canFold: !isAsking, atTop: Self.atTop) { [weak self] in
            self?.move(up: !Self.atTop)
        }

        // Never both of a pair at once.
        let (width, otherWidth) = isFolded ? (narrow, wide) : (wide, narrow)
        let (edge, otherEdge) = Self.atTop ? (top, bottom) : (bottom, top)

        for constraint in [otherWidth, otherEdge] { constraint?.isActive = false }
        for constraint in [width, edge] { constraint?.isActive = true }
    }

    @objc private func drag(_ gesture: UIPanGestureRecognizer) {
        switch gesture.state {
        case .changed:
            transform = CGAffineTransform(translationX: 0, y: gesture.translation(in: superview).y)
        case .ended, .cancelled, .failed:
            let isUp = frame.midY < (superview?.bounds.midY ?? 0)
            // It glides from where it was let go to the edge.
            UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0 : 0.25) {
                self.transform = .identity
                self.move(up: isUp)
                self.superview?.layoutIfNeeded()
            }
        default:
            break
        }
    }

    private func arrangeField() {
        field.backgroundColor = DevtoolsPanelColor.wash
        field.textColor = DevtoolsPanelColor.ink
        field.font = .preferredFont(forTextStyle: .body)
        field.adjustsFontForContentSizeCategory = true
        field.layer.cornerRadius = 12
        field.layer.cornerCurve = .continuous
        field.textContainerInset = UIEdgeInsets(top: 10, left: 8, bottom: 10, right: 8)
        field.delegate = self
        hint.font = .preferredFont(forTextStyle: .body)
        hint.adjustsFontForContentSizeCategory = true
        hint.textColor = DevtoolsPanelColor.quiet
        hint.numberOfLines = 0
        hint.isAccessibilityElement = false
        hint.translatesAutoresizingMaskIntoConstraints = false
        field.addSubview(hint)
        let roomy = field.heightAnchor.constraint(equalToConstant: 88)
        roomy.priority = .defaultHigh
        NSLayoutConstraint.activate([
            roomy,
            field.heightAnchor.constraint(greaterThanOrEqualToConstant: Self.touch),
            hint.topAnchor.constraint(equalTo: field.topAnchor, constant: 10),
            // Where the text starts: the inset and the text container's own padding.
            hint.leadingAnchor.constraint(equalTo: field.leadingAnchor, constant: 13),
            hint.widthAnchor.constraint(lessThanOrEqualTo: field.widthAnchor, constant: -26)
        ])
    }

    private func arrangeParts() {
        let words = UIStackView(arrangedSubviews: [title, text])
        words.axis = .vertical
        words.spacing = 4
        words.translatesAutoresizingMaskIntoConstraints = false
        body.addSubview(words)
        let natural = body.heightAnchor.constraint(equalTo: words.heightAnchor)
        // Less than what the header and the buttons need, so that the words are what scrolls.
        natural.priority = .defaultHigh - 1

        stack.axis = .vertical
        stack.isLayoutMarginsRelativeArrangement = true
        stack.directionalLayoutMargins = .zero
        stack.translatesAutoresizingMaskIntoConstraints = false
        stack.addArrangedSubview(header)

        for (part, above) in [(body, 0), (choices, 12), (field, 12), (buttons, 12)] as [(UIView, CGFloat)] {
            stack.addArrangedSubview(DevtoolsPanelInset(part, above: above))
        }

        addSubview(stack)
        NSLayoutConstraint.activate([
            words.topAnchor.constraint(equalTo: body.contentLayoutGuide.topAnchor),
            words.bottomAnchor.constraint(equalTo: body.contentLayoutGuide.bottomAnchor),
            words.leadingAnchor.constraint(equalTo: body.contentLayoutGuide.leadingAnchor),
            words.trailingAnchor.constraint(equalTo: body.contentLayoutGuide.trailingAnchor),
            words.widthAnchor.constraint(equalTo: body.frameLayoutGuide.widthAnchor),
            natural,
            header.heightAnchor.constraint(greaterThanOrEqualToConstant: Self.touch),
            stack.topAnchor.constraint(equalTo: topAnchor),
            stack.bottomAnchor.constraint(equalTo: bottomAnchor),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor)
        ])
    }
}

extension DevtoolsPanel: UITextViewDelegate {
    func textViewDidChange(_ textView: UITextView) {
        hint.isHidden = textView.hasText
    }
}

/// The panel's colors, which are the same whatever the app looks like.
@MainActor
enum DevtoolsPanelColor {
    static let surface = color(light: 0xffffff, dark: 0x211f26)
    static let ink = color(light: 0x1b1a1f, dark: 0xf4eff4)
    static let quiet = color(light: 0x5b5867, dark: 0xc9c4d0)
    static let wash = color(light: 0xedebf0, dark: 0x3a3741)

    private static func color(light: Int, dark: Int) -> UIColor {
        UIColor { traits in
            let value = traits.userInterfaceStyle == .dark ? dark : light

            return UIColor(
                red: CGFloat(value >> 16 & 0xff) / 255, green: CGFloat(value >> 8 & 0xff) / 255,
                blue: CGFloat(value & 0xff) / 255, alpha: 1)
        }
    }
}

/// Keeps a part of the panel away from its sides and from what is above.
@MainActor
private final class DevtoolsPanelInset: UIView {
    init(_ part: UIView, above: CGFloat) {
        super.init(frame: .zero)
        part.translatesAutoresizingMaskIntoConstraints = false
        addSubview(part)
        NSLayoutConstraint.activate([
            part.topAnchor.constraint(equalTo: topAnchor, constant: above),
            part.bottomAnchor.constraint(equalTo: bottomAnchor),
            part.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16),
            part.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16)
        ])
    }

    required init?(coder: NSCoder) { nil }
}

/// Where you are in the review, which stays when the rest is folded away.
@MainActor
final class DevtoolsPanelHeader: UIControl {
    let caption = UILabel()
    private let action = UILabel()

    init() {
        super.init(frame: .zero)
        caption.font = .preferredFont(forTextStyle: .footnote)
        caption.textColor = DevtoolsPanelColor.quiet
        caption.numberOfLines = 0
        // More than the panel wants to be narrow when it is folded away.
        caption.setContentCompressionResistancePriority(UILayoutPriority(900), for: .horizontal)
        action.font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .systemFont(ofSize: 13, weight: .semibold))
        action.textColor = DevtoolsPanelColor.ink
        action.setContentCompressionResistancePriority(.required, for: .horizontal)
        action.setContentHuggingPriority(.required, for: .horizontal)

        let row = UIStackView(arrangedSubviews: [caption, action])
        row.spacing = 12
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: topAnchor, constant: 8),
            row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -8),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16)
        ])

        for label in [caption, action] { label.adjustsFontForContentSizeCategory = true }
        isAccessibilityElement = true
    }

    required init?(coder: NSCoder) { nil }

    /// Says what a tap does, and has an action for what dragging does.
    func say(isFolded: Bool, canFold: Bool, atTop: Bool, move: @escaping () -> Void) {
        action.text = isFolded ? "Show" : "Hide"
        action.isHidden = !canFold
        accessibilityLabel = caption.text
        accessibilityTraits = canFold ? .button : .staticText
        accessibilityHint = canFold ? (isFolded ? "Shows the review" : "Hides the review") : nil
        accessibilityCustomActions = [
            UIAccessibilityCustomAction(name: atTop ? "Move to the bottom" : "Move to the top") { _ in
                move()

                return true
            }
        ]
    }
}

/// Buttons side by side, sharing the width that is left. With large text they
/// don't fit, and are below each other instead.
@MainActor
final class DevtoolsPanelRow: UIStackView {
    init(gap: CGFloat) {
        super.init(frame: .zero)
        spacing = gap
    }

    required init(coder: NSCoder) { fatalError("the panel is made in code") }

    /// Has a button for each of `wanted`, keeping the ones it has so that VoiceOver's cursor stays.
    func show(
        _ wanted: [DevtoolsGuideButton], as kind: DevtoolsPanelButton.Kind, press: @escaping (String) -> Void
    ) {
        let made = arrangedSubviews.compactMap { $0 as? DevtoolsPanelButton }

        for extra in made.dropFirst(wanted.count) { extra.removeFromSuperview() }

        for (index, button) in wanted.enumerated() {
            if index < made.count {
                made[index].show(button)
            } else {
                let view = DevtoolsPanelButton(kind, press: press)
                view.show(button)
                addArrangedSubview(view)
            }
        }

        setNeedsLayout()
    }

    override func layoutSubviews() {
        let margins = isLayoutMarginsRelativeArrangement
            ? directionalLayoutMargins.leading + directionalLayoutMargins.trailing : 0
        let views = arrangedSubviews.compactMap { $0 as? DevtoolsPanelButton }
        let gaps = spacing * CGFloat(max(0, views.count - 1))
        let left = bounds.width - views.reduce(margins + gaps) { $0 + $1.oneLine }

        if bounds.width > 0, !views.isEmpty {
            let fitting: NSLayoutConstraint.Axis = left < 0 ? .vertical : .horizontal

            if axis != fitting { axis = fitting }

            for view in views { view.share(left < 0 ? nil : left / CGFloat(views.count)) }
        }

        super.layoutSubviews()
    }
}

/// A button of the panel.
@MainActor
final class DevtoolsPanelButton: UIButton {
    enum Kind {
        /// It does something.
        case action
        /// It is one of a few things of which one is on.
        case choice
    }

    private let kind: Kind
    /// The name the runtime knows it by.
    private var name = ""
    /// How wide it is with its words on one line. Its own size says how wide it is with the lines it has.
    private(set) var oneLine: CGFloat = 0
    /// Whether its words can take more lines, which only buttons below each other need. A stack view
    /// makes buttons with words that wrap equally wide, over what they ask for.
    private var wraps = false
    private var breaking: NSLineBreakMode { wraps ? .byWordWrapping : .byTruncatingTail }
    /// Gives way to the panel's width, so buttons that are folded away don't hold it.
    private lazy var width: NSLayoutConstraint = {
        let width = widthAnchor.constraint(equalToConstant: 0)
        width.priority = UILayoutPriority(700)

        return width
    }()

    init(_ kind: Kind, press: @escaping (String) -> Void) {
        self.kind = kind
        super.init(frame: .zero)
        let height = heightAnchor.constraint(greaterThanOrEqualToConstant: 44)
        // Turning the phone leaves too little room for a moment, before the rest of the panel is hidden.
        height.priority = .required - 1
        height.isActive = true
        addAction(UIAction { [weak self] _ in self.map { press($0.name) } }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) { nil }

    func show(_ button: DevtoolsGuideButton) {
        name = button.id
        let (fill, words) = colors(isStrong: button.strong)
        var look = UIButton.Configuration.plain()
        look.background.backgroundColor = fill
        look.background.cornerRadius = kind == .choice ? 10 : 12
        look.contentInsets = NSDirectionalEdgeInsets(top: 8, leading: 10, bottom: 8, trailing: 10)
        look.baseForegroundColor = words
        let font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15, weight: .semibold))
        look.attributedTitle = AttributedString(button.label, attributes: AttributeContainer([.font: font]))
        look.titleLineBreakMode = breaking
        configuration = look
        accessibilityTraits = kind == .choice && button.strong ? [.button, .selected] : .button
        let line = (button.label as NSString).size(withAttributes: [.font: font])
        oneLine = ceil(line.width) + look.contentInsets.leading + look.contentInsets.trailing
    }

    /// Is `extra` wider than its words, or as wide as the row without one.
    func share(_ extra: CGFloat?) {
        let isStacked = extra == nil

        if wraps != isStacked {
            wraps = isStacked
            configuration?.titleLineBreakMode = breaking
        }

        guard let extra else {
            if width.isActive { width.isActive = false }

            return
        }

        if abs(width.constant - oneLine - extra) > 0.5 { width.constant = oneLine + extra }
        if !width.isActive { width.isActive = true }
    }

    private func colors(isStrong: Bool) -> (UIColor, UIColor) {
        switch (kind, isStrong) {
        case (.action, true): (DevtoolsPanelColor.ink, DevtoolsPanelColor.surface)
        case (.action, false): (DevtoolsPanelColor.wash, DevtoolsPanelColor.ink)
        case (.choice, true): (DevtoolsPanelColor.surface, DevtoolsPanelColor.ink)
        case (.choice, false): (.clear, DevtoolsPanelColor.quiet)
        }
    }
}
