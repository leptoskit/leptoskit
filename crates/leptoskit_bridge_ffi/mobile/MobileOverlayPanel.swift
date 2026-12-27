import UIKit

/// Lays a popover on the page beside its anchor: a hint, or a list of suggestions under a field that goes on
/// being typed in.
///
/// What UIKit presents takes over the screen. VoiceOver leaves the keyboard for it after every letter that
/// opens it, and can't go back to the field while it is there. A list on the page leaves both alone, and is
/// put again wherever there is room when the field or the keyboard moves.
final class MobileOverlayPanel: UIView {
    /// Between the anchor and the list, and between the list and the edge of the screen.
    private static let gap: CGFloat = 4
    private static let radius: CGFloat = 12
    /// Scrolls a list that is taller than the room there is.
    private let scroll = UIScrollView()
    private weak var content: UIView?
    private weak var anchor: UIView?
    /// The view of the controller the anchor is in, which has the whole screen or sheet.
    private weak var page: UIView?
    private var placement = ""
    /// The VoiceOver escape gesture on the list.
    var onDismiss: (() -> Void)?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .systemBackground
        layer.shadowOpacity = 0.2
        layer.shadowRadius = 12
        layer.shadowOffset = CGSize(width: 0, height: 4)
        scroll.contentInsetAdjustmentBehavior = .never
        scroll.alwaysBounceVertical = false
        scroll.clipsToBounds = true
        addSubview(scroll)
        shouldGroupAccessibilityChildren = true

        for change in [UIResponder.keyboardDidShowNotification, UIResponder.keyboardDidHideNotification,
                       UIResponder.keyboardDidChangeFrameNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(place), name: change, object: nil)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    /// Whether the panel is on the page.
    var isShown: Bool { superview != nil }

    /// Whether VoiceOver's cursor is on something in the list, which leaves with it.
    var hasCursor: Bool {
        guard isShown else { return false }

        return UIAccessibility.cursor?.isDescendant(of: self) ?? false
    }

    /// Shows `content` on `page`, beside `anchor`.
    func show(_ content: UIView, on page: UIView, beside anchor: UIView, _ placement: String?) {
        (self.content, self.anchor, self.page, self.placement) = (content, anchor, page, placement ?? "")
        content.frame.origin = .zero
        scroll.addSubview(content)
        Self.holder(for: anchor, on: page, height: content.frame.height).addSubview(self)
        place()
    }

    /// Where the list goes: into what scrolls the anchor, where VoiceOver finds it right after the anchor, or
    /// on the page itself when only that has room for all of it.
    private static func holder(for anchor: UIView, on page: UIView, height: CGFloat) -> UIView {
        let around = sequence(first: anchor, next: \.superview).prefix { $0 !== page }

        guard let outer = around.last(where: { $0 is UIScrollView && !($0 is UITextView) }) else { return page }

        return space(beside: anchor, in: outer, of: page) >= min(height, space(beside: anchor, in: page, of: page))
            ? outer : page
    }

    /// How tall a list has room beside the anchor.
    private static func space(beside anchor: UIView, in holder: UIView, of page: UIView) -> CGFloat {
        let room = room(in: holder, of: page)
        let place = anchor.convert(anchor.bounds, to: holder)

        // An empty room can be one that is nowhere, whose sides are infinite.
        guard !room.isEmpty else { return 0 }

        return max(place.minY - gap - room.minY, room.maxY - place.maxY - gap)
    }

    func hide() {
        superview?.accessibilityElements = nil
        (superview as? ListHolder)?.list = nil
        removeFromSuperview()
        content?.removeFromSuperview()
        (content, anchor) = (nil, nil)
    }

    /// Puts the list on the side of the anchor the app asked for, or on the other one when only that has
    /// room, and no taller than the room there is. It is out of sight for as long as its anchor is.
    @objc func place() {
        guard let holder = superview, let page, let content, let anchor, anchor.window != nil else { return }
        defer {
            holder.accessibilityElements = isHidden ? nil : order(in: holder, after: anchor)
            (holder as? ListHolder)?.list = isHidden ? nil : self
        }
        let room = Self.room(in: holder, of: page)
        let place = anchor.convert(anchor.bounds, to: holder)
        isHidden = room.isEmpty || !room.intersects(place)

        guard !isHidden else { return }
        let size = content.frame.size
        let above = place.minY - Self.gap - room.minY
        let below = room.maxY - place.maxY - Self.gap
        let goesAbove = placement.hasPrefix("above")
            ? above >= size.height || above >= below : below < size.height && above > below
        let height = min(size.height, max(goesAbove ? above : below, 0))
        let width = min(size.width, room.width)
        let wanted: CGFloat = if placement.hasSuffix("_end") {
            place.maxX - width
        } else if placement.hasSuffix("_start") || placement.isEmpty {
            place.minX
        } else {
            place.midX - width / 2
        }

        isHidden = height == 0
        frame = CGRect(
            x: max(min(wanted, room.maxX - width), room.minX),
            y: goesAbove ? place.minY - Self.gap - height : place.maxY + Self.gap, width: width, height: height)
        scroll.contentSize = size
    }

    /// What VoiceOver finds in a view on the page, with the list right after its field. By itself it goes by
    /// where things are: it would mix the suggestions with what they cover, and find a list that opened upwards
    /// before the field. The views around the field are opened up instead of naming the list themselves, because
    /// a finger finds nothing that is outside the view that names it.
    private func order(in view: UIView, after anchor: UIView) -> [UIView] {
        view.subviews.filter { $0 !== self && !$0.isHidden }.flatMap { part -> [UIView] in
            if part === anchor { return [part, self] }

            return anchor.isDescendant(of: part) ? order(in: part, after: anchor) : [part]
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let own = content?.layer.cornerRadius ?? 0
        let radius = min(own > 0 ? own : Self.radius, bounds.height / 2)
        layer.cornerRadius = radius
        // A hint has a color of its own, and nothing of the page's behind its edges.
        backgroundColor = content?.backgroundColor ?? .systemBackground
        layer.shadowPath = UIBezierPath(roundedRect: bounds, cornerRadius: radius).cgPath
        scroll.frame = bounds
        scroll.layer.cornerRadius = radius
    }

    override func accessibilityPerformEscape() -> Bool {
        onDismiss?()

        return true
    }

    /// The part of `holder`, a page or what scrolls on it, that is in sight and that neither the edges of the
    /// screen nor the on-screen keyboard take. Empty when nothing of it is.
    static func room(in holder: UIView, of page: UIView) -> CGRect {
        // A guide has no place until the view it belongs to has been laid out with it.
        let keyboard = page.keyboardLayoutGuide
        page.layoutIfNeeded()
        let safe = page.safeAreaLayoutGuide.layoutFrame
        let bottom = min(safe.maxY, keyboard.layoutFrame.minY)
        let free = CGRect(x: safe.minX, y: safe.minY, width: safe.width, height: max(bottom - safe.minY, 0))

        return holder.convert(free, from: page).intersection(holder.bounds).insetBy(dx: gap, dy: gap)
    }
}

/// A view that a list of suggestions can lie on.
protocol ListHolder: UIView {
    /// The list that lies on it now, held weakly.
    var list: MobileOverlayPanel? { get set }
}

extension ListHolder {
    /// What of the list is under a finger. VoiceOver takes the first view in its order that is there, and that
    /// can be one the list covers.
    @available(iOS 18.0, *)
    func suggestion(at point: CGPoint, _ event: UIEvent?) -> Any? {
        guard let list, list.window != nil else { return nil }
        let place = convert(point, to: list)

        return list.bounds.contains(place) ? list.accessibilityHitTest(place, event: event) : nil
    }
}

/// The view a screen of the app is drawn in.
final class MobilePageView: UIView, ListHolder {
    weak var list: MobileOverlayPanel?

    @available(iOS 18.0, *)
    override func accessibilityHitTest(_ point: CGPoint, event: UIEvent?) -> Any? {
        if let found = suggestion(at: point, event) { return found }

        return super.accessibilityHitTest(point, event: event)
    }
}

/// A `ScrollView`.
final class MobileScrollView: UIScrollView, ListHolder {
    weak var list: MobileOverlayPanel?

    @available(iOS 18.0, *)
    override func accessibilityHitTest(_ point: CGPoint, event: UIEvent?) -> Any? {
        if let found = suggestion(at: point, event) { return found }

        return super.accessibilityHitTest(point, event: event)
    }
}
