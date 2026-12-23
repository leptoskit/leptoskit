import UIKit

/// Applies renderer-owned widget props in view, text and image order.
@MainActor
enum WidgetStyle {
    private static let redShift: UInt32 = 24
    private static let greenShift: UInt32 = 16
    private static let blueShift: UInt32 = 8
    private static let channelMask: UInt32 = 255
    private static let channelMaximum: CGFloat = 255

    /// Colors by their packed RGBA value: a screen reuses a few colors on
    /// many views, and creating each again costs an allocation.
    private static var colors: [UInt32: UIColor] = [:]

    /// The most colors kept: an animated arbitrary color makes a new one
    /// every frame, and the cache outlives every app the process runs.
    private static let colorLimit = 256

    /// Sets each property only when it differs from the view's own value: a
    /// new view already holds the defaults, and UIKit setters do work even
    /// for an unchanged value, which added up across a screen of views.
    @MainActor
    static func apply(_ props: WidgetProps, to widget: UIView) throws {
        // A scaled switch is what assistive technology reads, not the box that holds it.
        let element = (widget as? MobileSwitch)?.control ?? widget

        if element.accessibilityLabel != props.accessibilityLabel {
            element.accessibilityLabel = props.accessibilityLabel
        }

        if element.accessibilityIdentifier != props.accessibilityLabel {
            element.accessibilityIdentifier = props.accessibilityLabel
        }

        if let direction = props.direction {
            let attr: UISemanticContentAttribute = direction == "Rtl" ? .forceRightToLeft : .forceLeftToRight

            if widget.semanticContentAttribute != attr { widget.semanticContentAttribute = attr }
        }

        let background = props.background.map(color) ?? .clear

        if widget.backgroundColor != background { widget.backgroundColor = background }

        if widget.isOpaque { widget.isOpaque = false }
        let interactive = props.enabled ?? true

        if widget.isUserInteractionEnabled != interactive { widget.isUserInteractionEnabled = interactive }
        let hidden = props.hidden ?? false

        if widget.isHidden != hidden { widget.isHidden = hidden }
        let alpha = props.opacity ?? 1

        if widget.alpha != alpha { widget.alpha = alpha }
        let radius = fitRadius(props.cornerRadius ?? 0, to: widget.bounds.size)

        if widget.layer.cornerRadius != radius { widget.layer.cornerRadius = radius }
        applyBorder(props, to: widget)

        applyClipping(props, to: widget)
        applyFocusEffect(props, to: element)
        WidgetTextStyle.apply(props, to: widget)
        applyControl(props, to: widget)

        resetAccessibility(of: widget, props)
        applyAria(props, to: element)
        try WidgetImageStyle.apply(props, to: widget)
        (widget as? VectorView)?.apply(props)
    }

    private static let borderNames = ["lk.border.t", "lk.border.r", "lk.border.b", "lk.border.l"]

    private static func applyBorder(_ props: WidgetProps, to widget: UIView) {
        let borderColor = props.borderColor.map(color)?.cgColor

        if let widths = props.borderWidths, !widths.isUniform {
            if widget.layer.borderWidth != 0 { widget.layer.borderWidth = 0 }
            let edges = [widths.top, widths.right, widths.bottom, widths.left]
            updateEdgeBorders(on: widget.layer, edges: edges, color: borderColor)
            return
        }

        removeEdgeBorders(on: widget.layer)
        let borderWidth = props.borderWidths?.top ?? props.borderWidth ?? 0

        if widget.layer.borderWidth != borderWidth { widget.layer.borderWidth = borderWidth }

        if widget.layer.borderColor != borderColor { widget.layer.borderColor = borderColor }
    }

    private static func updateEdgeBorders(on layer: CALayer, edges: [CGFloat], color: CGColor?) {
        let size = layer.bounds.size
        let frames = [
            CGRect(x: 0, y: 0, width: size.width, height: edges[0]),
            CGRect(x: max(0, size.width - edges[1]), y: 0, width: edges[1], height: size.height),
            CGRect(x: 0, y: max(0, size.height - edges[2]), width: size.width, height: edges[2]),
            CGRect(x: 0, y: 0, width: edges[3], height: size.height)
        ]

        for (index, name) in borderNames.enumerated() {
            let existing = layer.sublayers?.first { $0.name == name }

            guard edges[index] > 0 else {
                existing?.removeFromSuperlayer()
                continue
            }

            let edge = existing ?? {
                let sub = CALayer()
                sub.name = name
                layer.addSublayer(sub)
                return sub
            }()
            edge.backgroundColor = color
            edge.frame = frames[index]
        }
    }

    private static func removeEdgeBorders(on layer: CALayer) {
        layer.sublayers?.filter { $0.name.map(borderNames.contains) == true }.forEach { $0.removeFromSuperlayer() }
    }

    private static func relayoutEdgeBorders(on layer: CALayer) {
        guard let subs = layer.sublayers else { return }
        let size = layer.bounds.size

        for sub in subs {
            switch sub.name {
            case "lk.border.t": sub.frame = CGRect(x: 0, y: 0, width: size.width, height: sub.frame.height)
            case "lk.border.r":
                sub.frame = CGRect(
                    x: max(0, size.width - sub.frame.width), y: 0, width: sub.frame.width, height: size.height)
            case "lk.border.b":
                sub.frame = CGRect(
                    x: 0, y: max(0, size.height - sub.frame.height), width: size.width, height: sub.frame.height)
            case "lk.border.l": sub.frame = CGRect(x: 0, y: 0, width: sub.frame.width, height: size.height)
            default: break
            }
        }
    }

    /// Brings a view, a label or a pressable back to what its kind is without ARIA properties, which
    /// `applyAria` then refines, so no role, state or hiding outlives the properties that set it. Views and
    /// labels also outlive their elements: one that hid a decoration may hold a whole page next.
    private static func resetAccessibility(of widget: UIView, _ props: WidgetProps) {
        let container = type(of: widget) == UIView.self
        let label = widget is MobileLabel

        guard container || label || widget is PressView else { return }
        var traits: UIAccessibilityTraits = container ? .none : .staticText

        if widget is PressView {
            traits = props.aria?.role == "link" ? .link : .button

            if props.enabled == false { traits.insert(.notEnabled) }
        }

        if widget.accessibilityElementsHidden { widget.accessibilityElementsHidden = false }

        if widget.isAccessibilityElement == container { widget.isAccessibilityElement = !container }

        if widget.accessibilityHint != nil { widget.accessibilityHint = nil }

        // A label's value is its text, which the text style sets.
        if !label, widget.accessibilityValue != nil { widget.accessibilityValue = nil }

        if widget.accessibilityTraits != traits { widget.accessibilityTraits = traits }
    }

    /// Maps WAI-ARIA roles, states, hints, and live regions to UIAccessibility.
    private static func applyAria(_ props: WidgetProps, to widget: UIView) {
        guard let aria = props.aria else { return }

        if let hidden = aria.ariaHidden {
            widget.accessibilityElementsHidden = hidden
            if hidden { widget.isAccessibilityElement = false }
        }

        if let desc = aria.ariaDescription, widget.accessibilityHint != desc {
            widget.accessibilityHint = desc
        }

        if let val = aria.resolvedValueText, widget.accessibilityValue != val {
            widget.accessibilityValue = val
        }

        var traits = widget.accessibilityTraits

        switch aria.role {
        case "heading": traits.insert(.header)
        case "button": traits.insert(.button)
        case "link": traits.insert(.link)
        case "img": traits.insert(.image)
        case "searchbox": traits.insert(.searchField)
        case "slider": traits.insert(.adjustable)
        case "switch": traits.formUnion([.button, .toggleButton])
        case "tablist": traits.insert(.tabBar)
        case "progressbar", "timer", "status", "marquee": traits.insert(.updatesFrequently)
        case "none", "presentation": widget.isAccessibilityElement = false
        default: break
        }

        if aria.role == "switch" {
            // As `UISwitch` reports it: VoiceOver reads the value of a toggle as on or off.
            if aria.resolvedValueText == nil { widget.accessibilityValue = aria.ariaChecked == "true" ? "1" : "0" }
        } else if aria.ariaSelected == true || aria.ariaChecked == "true" || aria.ariaPressed == "true" {
            traits.insert(.selected)
        }

        if props.enabled == false { traits.insert(.notEnabled) }

        if widget.accessibilityTraits != traits { widget.accessibilityTraits = traits }

        if let live = aria.ariaLive, live == "polite" || live == "assertive",
           let announcement = aria.ariaLiveText, !announcement.isEmpty {
            UIAccessibility.post(notification: .announcement, argument: announcement)
        }
    }

    /// A control whose app draws its own focus indicator gets an effect that
    /// draws nothing, so a hardware keyboard's focus halo does not ring it;
    /// every other view keeps the system's choice.
    private static func applyFocusEffect(_ props: WidgetProps, to widget: UIView) {
        let drawn = props.drawsOwnFocus

        if drawn != (widget.focusEffect != nil) { widget.focusEffect = drawn ? UIFocusEffect() : nil }
    }

    private static func applyControl(_ props: WidgetProps, to widget: UIView) {
        let tint = props.color.map(color) ?? .systemBlue
        (widget as? UIControl)?.isEnabled = props.enabled ?? true

        if let control = (widget as? MobileSwitch)?.control {
            control.isEnabled = props.enabled ?? true
            control.isOn = props.checked ?? false
            control.onTintColor = tint
        }

        if let button = widget as? ChoiceButton {
            button.isSelected = props.checked ?? false
            button.tintColor = tint

            button.setImage(UIImage(systemName: button.radio ? "circle" : "square"), for: .normal)
            button.setImage(UIImage(systemName: button.radio ? "largecircle.fill.circle" : "checkmark.square.fill"),
                for: .selected)
            button.accessibilityValue = button.isSelected ? "1" : "0"
            button.accessibilityTraits = [.button]

            if button.isSelected { button.accessibilityTraits.insert(.selected) }

            if !button.isEnabled { button.accessibilityTraits.insert(.notEnabled) }
        }

        if let slider = widget as? UISlider {
            let state = props.slider ?? .initial
            slider.value = state.coordinate
            slider.minimumTrackTintColor = tint
            slider.accessibilityValue = props.aria?.resolvedValueText ?? String(state.value)
        }

        if let progress = widget as? LinearProgressView { progress.apply(props) }

        if let spinner = widget as? UIActivityIndicatorView {
            spinner.color = tint
            spinner.hidesWhenStopped = false

            if props.running != false && props.hidden != true {
                spinner.startAnimating()
            } else { spinner.stopAnimating() }
            spinner.isAccessibilityElement = props.accessibilityLabel != nil
        }

        if let select = widget as? MobileSelectButton { select.apply(props) }

        if let well = widget as? UIColorWell, let hex = props.value, let parsed = parseHexColor(hex) {
            well.selectedColor = parsed
        }

        if widget is MobileSwitch || widget is ChoiceButton || widget is UISlider
            || widget is LinearProgressView || widget is UIActivityIndicatorView {
            widget.accessibilityElementsHidden = props.aria?.ariaHidden ?? false
        }
    }

    /// Parses `#rrggbb` into a `UIColor`.
    static func parseHexColor(_ hex: String) -> UIColor? {
        let cleaned = hex.hasPrefix("#") ? String(hex.dropFirst()) : hex

        guard cleaned.count == 6, let rgb = UInt32(cleaned, radix: 16) else { return nil }

        return UIColor(
            red: CGFloat((rgb >> 16) & 255) / 255,
            green: CGFloat((rgb >> 8) & 255) / 255,
            blue: CGFloat(rgb & 255) / 255,
            alpha: 1
        )
    }

    /// Formats a `UIColor` as `#rrggbb`.
    static func formatHexColor(_ color: UIColor) -> String {
        var red: CGFloat = 0
        var green: CGFloat = 0
        var blue: CGFloat = 0
        var alpha: CGFloat = 0
        color.getRed(&red, green: &green, blue: &blue, alpha: &alpha)
        let rVal = Int(max(0, min(255, (red * 255).rounded())))
        let gVal = Int(max(0, min(255, (green * 255).rounded())))
        let bVal = Int(max(0, min(255, (blue * 255).rounded())))

        return String(format: "#%02x%02x%02x", rVal, gVal, bVal)
    }

    @MainActor
    private static func applyClipping(_ props: WidgetProps, to widget: UIView) {
        let clips = (props.clip ?? false) || (props.cornerRadius ?? 0) > 0

        if widget.clipsToBounds != clips { widget.clipsToBounds = clips }
    }

    /// Places a widget at its layout frame. A transformed view's `frame` is its transformed outline, so
    /// one with a transform is placed by its untransformed box.
    static func place(_ widget: UIView, _ frame: CGRect) {
        if CATransform3DIsIdentity(widget.layer.transform) {
            widget.frame = frame
        } else {
            widget.bounds.size = frame.size
            widget.center = CGPoint(x: frame.midX, y: frame.midY)
        }
        relayoutEdgeBorders(on: widget.layer)
    }

    /// Scales a radius down to fit the view, as CSS does: `rounded-full`
    /// asks for 9999 points, and a layer whose radius exceeds half its size
    /// draws nothing once it clips.
    static func fitRadius(_ requested: CGFloat, to size: CGSize) -> CGFloat {
        max(0, min(requested, size.width / 2, size.height / 2))
    }

    static func color(_ rgba: UInt32) -> UIColor {
        if let cached = colors[rgba] { return cached }

        let created = UIColor(
            red: CGFloat((rgba >> redShift) & channelMask) / channelMaximum,
            green: CGFloat((rgba >> greenShift) & channelMask) / channelMaximum,
            blue: CGFloat((rgba >> blueShift) & channelMask) / channelMaximum,
            alpha: CGFloat(rgba & channelMask) / channelMaximum
        )

        if colors.count >= colorLimit { colors.removeAll(keepingCapacity: true) }

        colors[rgba] = created

        return created
    }
}

/// UIKit has no checkbox/radio control; system-symbol buttons match the Rust backend.
final class ChoiceButton: UIButton {
    var radio = false
}

/// Native iOS dropdown menu button for `Select` widgets.
final class MobileSelectButton: UIButton {
    var onSelect: ((String) -> Void)?

    func apply(_ props: WidgetProps) {
        let options = props.selectOptions ?? []
        let selected = props.value
        let title = options.first { $0.value == selected }?.label ?? props.placeholder ?? selected ?? ""
        setTitle(title, for: .normal)
        showsMenuAsPrimaryAction = true
        menu = UIMenu(children: options.map { option in
            let state: UIMenuElement.State = option.value == selected ? .on : .off
            let attrs: UIMenuElement.Attributes = option.disabled == true ? .disabled : []
            return UIAction(title: option.label, attributes: attrs, state: state) { [weak self] _ in
                self?.onSelect?(option.value)
            }
        })
    }
}

/// A determinate native bar or an indeterminate sweep, within the guest's frame.
final class LinearProgressView: UIView {
    private let bar = UIProgressView(progressViewStyle: .bar)
    private let sweep = CALayer()
    private var indeterminate = true

    override init(frame: CGRect) {
        super.init(frame: frame)
        addSubview(bar)
        layer.addSublayer(sweep)
        isAccessibilityElement = true
        bar.isAccessibilityElement = false
        clipsToBounds = true
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    func apply(_ props: WidgetProps) {
        let tint = props.color.map(WidgetStyle.color) ?? .systemBlue
        bar.progressTintColor = tint
        bar.trackTintColor = props.background.map(WidgetStyle.color)
        sweep.backgroundColor = tint.cgColor
        switch props.progress ?? .indeterminate {
        case .indeterminate:
            indeterminate = true
            accessibilityValue = props.aria?.resolvedValueText ?? "Loading"
        case .determinate(let value):
            indeterminate = false
            bar.progress = value
            accessibilityValue = props.aria?.resolvedValueText ?? "\(Int((value * 100).rounded()))%"
        }
        bar.isHidden = indeterminate
        sweep.isHidden = !indeterminate
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        bar.transform = .identity
        bar.frame = bounds
        let height = bar.bounds.height

        if height > 0 { bar.transform = CGAffineTransform(scaleX: 1, y: bounds.height / height) }
        bar.center = CGPoint(x: bounds.midX, y: bounds.midY)
        sweep.frame = CGRect(x: -bounds.width / 3, y: 0, width: bounds.width / 3, height: bounds.height)
        sweep.removeAnimation(forKey: "progress")

        if indeterminate && window != nil && !isHidden && bounds.width > 0 {
            let animation = CABasicAnimation(keyPath: "transform.translation.x")
            animation.fromValue = 0
            animation.toValue = bounds.width * 4 / 3
            animation.duration = 1
            animation.repeatCount = .infinity
            sweep.add(animation, forKey: "progress")
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        setNeedsLayout()

        if window == nil { sweep.removeAllAnimations() }
    }
}

/// VoiceOver adjusts by the guest's step, rather than UIKit's normalized 10%.
final class ValueSlider: UISlider {
    var onStep: ((Bool) -> Void)?
    override func accessibilityIncrement() { onStep?(true) }
    override func accessibilityDecrement() { onStep?(false) }
}

/// Draws a `Vector` in shape layers, repainted only when its drawing, size or screen scale changes.
final class VectorView: UIView {
    private var shapes = VectorLayers()
    var drawing: VectorDrawing? { didSet { paint() } }

    override func layoutSubviews() {
        super.layoutSubviews()
        paint()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        paint()
    }

    /// A labelled drawing is an image to assistive technology; an unlabelled one is decorative.
    func apply(_ props: WidgetProps) {
        isAccessibilityElement = !(props.accessibilityLabel ?? "").isEmpty
        accessibilityTraits = .image
        drawing = props.drawing
    }

    private func paint() {
        withLayerActionsDisabled { shapes.paint(drawing, in: layer) }
    }
}

/// Plain containers and labels waiting to be reused, by exact class so a
/// subclass with its own behaviour is never handed out as a plain view.
struct RecycledViews {
    /// Enough for a screen of a few thousand views; beyond it, views go.
    private static let limit = 4096
    var views: [UIView] = []
    var labels: [MobileLabel] = []

    @MainActor
    mutating func keep(_ widget: UIView) {
        if labels.count < Self.limit, let label = widget as? MobileLabel {
            Self.reset(label)
            labels.append(label)
        } else if type(of: widget) == UIView.self, views.count < Self.limit {
            Self.reset(widget)
            views.append(widget)
        }
    }

    /// The next element to get `widget` starts still. An animation that repeats, such as `animate-pulse`,
    /// stays on the layer until it is removed, and would go on in whatever that element draws.
    @MainActor
    private static func reset(_ widget: UIView) {
        widget.layer.removeAllAnimations()
        widget.frame = .zero
    }
}
