import UIKit

/// Lays a popover on the page beside its anchor, for a list of suggestions under a field that goes on being
/// typed in.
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

        for change in [UIResponder.keyboardDidShowNotification, UIResponder.keyboardDidHideNotification,
                       UIResponder.keyboardDidChangeFrameNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(place), name: change, object: nil)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    /// Whether the panel is on the page.
    var isShown: Bool { superview != nil }

    /// Shows `content` on `page`, beside `anchor`.
    func show(_ content: UIView, on page: UIView, beside anchor: UIView, _ placement: String?) {
        (self.content, self.anchor, self.placement) = (content, anchor, placement ?? "")
        content.frame.origin = .zero
        scroll.addSubview(content)
        page.addSubview(self)
        place()
    }

    func hide() {
        removeFromSuperview()
        content?.removeFromSuperview()
        (content, anchor) = (nil, nil)
    }

    /// Puts the list on the side of the anchor the app asked for, or on the other one when only that has
    /// room, and no taller than the room there is. It is out of sight for as long as its anchor is.
    @objc func place() {
        guard let page = superview, let content, let anchor, anchor.window != nil else { return }
        let room = Self.room(on: page)
        let place = anchor.convert(anchor.bounds, to: page)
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

        isHidden = !room.intersects(place) || height == 0
        frame = CGRect(
            x: max(min(wanted, room.maxX - width), room.minX),
            y: goesAbove ? place.minY - Self.gap - height : place.maxY + Self.gap, width: width, height: height)
        scroll.contentSize = size
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let own = content?.layer.cornerRadius ?? 0
        let radius = min(own > 0 ? own : Self.radius, bounds.height / 2)
        layer.cornerRadius = radius
        layer.shadowPath = UIBezierPath(roundedRect: bounds, cornerRadius: radius).cgPath
        scroll.frame = bounds
        scroll.layer.cornerRadius = radius
    }

    override func accessibilityPerformEscape() -> Bool {
        onDismiss?()

        return true
    }

    /// The part of the page that neither the edges of the screen nor the on-screen keyboard take.
    static func room(on page: UIView) -> CGRect {
        // A guide has no place until the view it belongs to has been laid out with it.
        let keyboard = page.keyboardLayoutGuide
        page.layoutIfNeeded()
        let safe = page.safeAreaLayoutGuide.layoutFrame.insetBy(dx: gap, dy: gap)
        let bottom = min(safe.maxY, keyboard.layoutFrame.minY - gap)

        return CGRect(x: safe.minX, y: safe.minY, width: safe.width, height: max(bottom - safe.minY, 0))
    }
}
