import UIKit

/// The view an overlay's children go into. It remembers the place holder it belongs to, so the renderer
/// can count the children of the widget and not of this view.
final class MobileOverlayContent: UIView {
    weak var owner: MobileOverlayView?
}

/// The controller UIKit presents for one overlay. It keeps what the overlay holds inside the safe area,
/// and turns Escape and the VoiceOver escape gesture into a request to close.
final class MobileOverlayController: UIViewController {
    var onDismiss: (() -> Void)?
    /// Offers the keys pressed over the overlay to the app, and returns those it left.
    var onPresses: ((Set<UIPress>) -> Set<UIPress>)?
    /// Sized to what the overlay shows.
    let holder = UIView()
    /// A popover's arrow takes part of the view, which the safe area leaves out.
    var hangs = false
    /// Whether the app last asked for the overlay open. It can still be on screen when it is not wanted:
    /// UIKit takes nothing down until it has finished showing it.
    var wanted = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.addSubview(holder)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let insets = view.safeAreaInsets
        let size = holder.frame.size
        let room = view.bounds.width - insets.left - insets.right
        // A sheet can be wider than what it holds.
        let offsetX = insets.left + (hangs ? 0 : max((room - size.width) / 2, 0))
        holder.frame = CGRect(origin: CGPoint(x: offsetX, y: insets.top), size: size)
    }

    override func accessibilityPerformEscape() -> Bool {
        onDismiss?()

        return true
    }

    override var keyCommands: [UIKeyCommand]? {
        [UIKeyCommand(input: UIKeyCommand.inputEscape, modifierFlags: [], action: #selector(dismissRequested))]
    }

    /// UIKit runs a key command after `pressesBegan`, and only when that passed the press on. So the app
    /// has already been offered this Escape, and left it.
    @objc private func dismissRequested() {
        onDismiss?()
    }

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let left = onPresses?(presses) ?? presses

        if !left.isEmpty { super.pressesBegan(left, with: event) }
    }
}

/// Notes a finger put down outside a popover. It recognizes nothing, so it delays and cancels no touch.
final class OutsideTouch: UIGestureRecognizer {
    /// What the popover shows, and the field a list of suggestions belongs to.
    var inside: [Weak] = []
    /// Whether a finger has come down outside since UIKit last asked to close the popover.
    var happened = false
    /// Hears of it at once. UIKit asks by itself about what it presents.
    var onTouch: (() -> Void)?

    struct Weak { weak var view: UIView? }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        if touches.contains(where: { isOutside($0.view) }) {
            happened = true
            onTouch?()
        }
        state = .failed
    }

    func isOutside(_ touched: UIView?) -> Bool {
        !inside.compactMap(\.view).contains { touched?.isDescendant(of: $0) == true }
    }
}

/// A `Modal` or `Popover`'s place in the tree.
///
/// The view itself is hidden and holds nothing. What the overlay holds goes into `content`, which UIKit
/// presents over the screen: a modal's as a form sheet, and a popover's hanging from its anchor. A hint, or a
/// popover that leaves the keyboard where it is, lies on the page in a `MobileOverlayPanel` instead. Keeping a view
/// in the tree keeps every sibling at the index the transaction gives it, and tells the overlay
/// which view controller to present over.
final class MobileOverlayView: UIView, UIPopoverPresentationControllerDelegate {
    enum Presentation { case sheet, popover }

    let presentation: Presentation
    /// Where the overlay's children go, and what its own style is applied to.
    let content = MobileOverlayContent()
    /// A swipe on a sheet, a press outside a popover, Escape: a request the app answers by closing it.
    var onDismiss: (() -> Void)?
    /// Offers the keys pressed over the overlay to the app, and returns those it left.
    var onPresses: ((Set<UIPress>) -> Set<UIPress>)?
    /// An open overlay may now have somewhere to show: the view joined or left a window, or UIKit finished
    /// taking this overlay down.
    var onReady: (() -> Void)?
    /// UIKit has taken the overlay down.
    var onGone: (() -> Void)?
    /// Where VoiceOver was when UIKit presented the overlay.
    weak var origin: UIView?
    /// Where VoiceOver goes once UIKit has the overlay on screen, or to the first element. Unless it is told which, it
    /// goes to the one it was on the last time the overlay was open.
    weak var arrival: UIView?
    /// What UIKit adds to a popover's height: its arrow, and the gap it keeps to the edge of the screen.
    private static let arrowAndMargin: CGFloat = 24
    /// What gets the keyboard back when the overlay closes, once opening it has moved the keyboard inside.
    weak var opener: UIView?
    let controller = MobileOverlayController()
    let panel = MobileOverlayPanel()
    let outside = OutsideTouch()

    init(_ presentation: Presentation) {
        self.presentation = presentation
        super.init(frame: .zero)
        isHidden = true
        content.owner = self
        controller.hangs = presentation == .popover
        controller.modalPresentationStyle = presentation == .popover ? .popover : .formSheet
        controller.holder.addSubview(content)
        controller.onDismiss = { [weak self] in self?.onDismiss?() }
        panel.onDismiss = { [weak self] in self?.onDismiss?() }
        controller.onPresses = { [weak self] in self?.onPresses?($0) ?? $0 }

        if presentation == .sheet { controller.view.backgroundColor = .systemBackground }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { return nil }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        onReady?()
    }

    /// Whether the overlay is on screen, or UIKit is about to put it there.
    var isShown: Bool {
        panel.isShown || controller.presentingViewController != nil && !controller.isBeingDismissed
    }

    /// Where VoiceOver starts when the app starts at `target`, if not there. Of a button in a dialog it says no more
    /// than its name, so it starts at the title, as in the system's alerts. Someone who types starts at the field.
    func start(before target: UIView) -> UIView? {
        guard let name = content.accessibilityLabel, !(target is UITextInput) else { return nil }

        return stop(in: content) { $0.spokenWords == name }
    }

    /// The first view in `view` that VoiceOver stops at and that is `wanted`.
    private func stop(in view: UIView, where wanted: (UIView) -> Bool = { _ in true }) -> UIView? {
        for part in view.subviews where !part.isHidden && !part.accessibilityElementsHidden {
            if part.isAccessibilityElement, wanted(part) { return part }

            if let found = stop(in: part, where: wanted) { return found }
        }

        return nil
    }

    /// Sets how large the overlay is. A sheet shows only what the modal holds; a popover is this large.
    func resize(_ size: CGSize) {
        content.frame.size = size

        if panel.isShown { panel.place() } else if presentation == .popover { fit(size) }
    }

    /// A sheet dims the screen behind it, so the backdrop a modal draws on the web has nothing to cover.
    func styled() {
        if presentation == .sheet { content.backgroundColor = .clear }
    }

    /// Shows the overlay, unless it has nowhere to show or has to wait for another to leave the screen.
    /// `onPage` is for a popover that leaves the keyboard with the field it belongs to, and VoiceOver with the
    /// control. Returns whether this call showed it.
    func present(anchor: UIView?, placement: String?, onPage: Bool = false) -> Bool {
        controller.wanted = true

        switch presentation {
        case .sheet: return showSheet()
        case .popover where panel.isShown || onPage && !isShown: return showPanel(anchor, placement)
        case .popover: return showPopover(anchor, placement)
        }
    }

    private func showPanel(_ anchor: UIView?, _ placement: String?) -> Bool {
        guard let anchor, let page = holder(of: anchor)?.view else {
            hide()

            return false
        }
        guard !panel.isShown else {
            panel.place()

            return false
        }
        panel.show(content, on: page, beside: anchor, placement)
        panel.overrideUserInterfaceStyle = controller.overrideUserInterfaceStyle
        watch(for: [panel, anchor], in: anchor.window)
        outside.onTouch = { [weak self] in self?.onDismiss?() }

        return true
    }

    /// Notes presses anywhere in the window but on `views`.
    private func watch(for views: [UIView], in window: UIWindow?) {
        outside.inside = views.map { OutsideTouch.Weak(view: $0) }
        outside.happened = false
        outside.onTouch = nil
        window?.addGestureRecognizer(outside)
    }

    private func fit(_ size: CGSize) {
        if controller.holder.frame.size != size {
            controller.holder.frame.size = size
            controller.view.setNeedsLayout()
        }

        if controller.preferredContentSize != size { controller.preferredContentSize = size }
    }

    /// A modal covers the viewport and centres what it holds. The sheet is sized to that content alone.
    private func showSheet() -> Bool {
        let held = content.subviews.filter { !$0.isHidden }.reduce(CGRect.null) { $0.union($1.frame) }

        guard let below = presenter(from: self), !held.isNull, held.width > 0, held.height > 0 else {
            hide()

            return false
        }
        content.frame.origin = CGPoint(x: -held.minX, y: -held.minY)
        fit(held.size)

        guard !isShown, !controller.isBeingDismissed, !isLeaving(below) else { return false }
        // UIKit makes a new presentation controller for each presentation.
        controller.presentationController?.delegate = self

        return show(over: below)
    }

    /// UIKit centres a popover on its anchor's edge and points an arrow at it, so a placement picks the
    /// side and nothing more. The popover takes the other side when only that one has room for it, as
    /// above a field that the on-screen keyboard has come up to.
    private func showPopover(_ anchor: UIView?, _ placement: String?) -> Bool {
        guard let anchor, let below = presenter(from: anchor) else {
            hide()

            return false
        }
        guard !isShown, !controller.isBeingDismissed, !isLeaving(below) else { return false }
        let above = placement?.hasPrefix("above") ?? false

        if let popover = controller.popoverPresentationController {
            popover.sourceView = anchor
            popover.sourceRect = anchor.bounds
            // The arrow points at the anchor, from the side the popover is on.
            popover.permittedArrowDirections = opensAbove(anchor, above, in: below.view) ? .down : .up
            popover.delegate = self
        }
        watch(for: [controller.view], in: anchor.window)

        return show(over: below)
    }

    private func show(over below: UIViewController) -> Bool {
        below.present(controller, animated: UIView.areAnimationsEnabled) { [weak self] in
            guard let self, self.controller.wanted else { return }
            UIAccessibility.post(notification: .screenChanged, argument: self.arrival ?? self.stop(in: self.content))
        }

        return isShown
    }

    private func opensAbove(_ anchor: UIView, _ wanted: Bool, in page: UIView) -> Bool {
        guard let window = anchor.window else { return wanted }
        // A guide has no place until the view it belongs to has been laid out with it.
        let keyboard = page.keyboardLayoutGuide
        page.layoutIfNeeded()
        let place = anchor.convert(anchor.bounds, to: window)
        let above = place.minY - window.safeAreaInsets.top
        let below = page.convert(keyboard.layoutFrame, to: window).minY - place.maxY
        let needed = content.frame.height + Self.arrowAndMargin

        return wanted ? above >= needed || above >= below : below < needed && above > below
    }

    /// The controller to present over: the one holding `view`, once it is in a window, or whatever that
    /// one has already presented.
    private func presenter(from view: UIView) -> UIViewController? {
        guard var found = holder(of: view) else { return nil }

        while let above = found.presentedViewController, above !== controller { found = above }

        return found
    }

    /// The controller holding `view`, once it is in a window.
    private func holder(of view: UIView) -> UIViewController? {
        guard view.window != nil else { return nil }
        var responder = view.next

        while let current = responder, !(current is UIViewController) { responder = current.next }

        return responder as? UIViewController
    }

    /// Whether `top`, or something under it, is on its way off screen. UIKit would take down what is shown
    /// over it now as well, so an overlay waits until it is gone.
    private func isLeaving(_ top: UIViewController) -> Bool {
        var current: UIViewController? = top

        while let shown = current {
            if shown.isBeingDismissed || (shown as? MobileOverlayController)?.wanted == false { return true }
            current = shown.presentingViewController
        }

        return false
    }

    /// Takes the overlay off screen without asking anyone, along with anything presented over it.
    func hide() {
        controller.wanted = false
        outside.view?.removeGestureRecognizer(outside)

        if panel.isShown {
            panel.hide()
            controller.holder.addSubview(content)
        }

        guard !controller.isBeingDismissed else { return }
        // UIKit ignores a dismissal while the presentation is still finishing, which can last until a
        // later turn of the run loop even without animation. Take it down once that is done, unless
        // the app opened it again meanwhile. This holds on to the overlay, which may have left the tree.
        guard !controller.isBeingPresented else {
            if let coordinator = controller.transitionCoordinator {
                coordinator.animate(alongsideTransition: nil) { _ in self.hideIfClosed() }
            } else {
                DispatchQueue.main.async { self.hideIfClosed() }
            }

            return
        }
        // Asking the presenter, not the controller itself, takes this one down even when it has
        // presented something of its own.
        let (ready, gone) = (onReady, onGone)
        controller.presentingViewController?.dismiss(animated: UIView.areAnimationsEnabled) {
            ready?()
            gone?()
        }
    }

    private func hideIfClosed() {
        if !controller.wanted { hide() }
    }

    /// Asks to close as Escape does. The overlay stays until the app closes it.
    func cancel() {
        onDismiss?()
    }

    func presentationControllerShouldDismiss(_ presentationController: UIPresentationController) -> Bool {
        // A press outside a popover ends here. A sheet's swipe goes on to
        // `presentationControllerDidAttemptToDismiss`. UIKit also asks whenever assistive technology
        // reads the screen, to know whether to offer a way out, and that is no wish to close.
        if presentation == .popover, outside.happened {
            outside.happened = false
            onDismiss?()
        }

        // The app closes it by sending the next tree without it open.
        return false
    }

    func presentationControllerDidAttemptToDismiss(_ presentationController: UIPresentationController) {
        if presentation == .sheet { onDismiss?() }
    }

    /// A popover stays a popover on a phone, and does not turn into a sheet that covers the control it
    /// hangs from.
    func adaptivePresentationStyle(
        for controller: UIPresentationController, traitCollection: UITraitCollection
    ) -> UIModalPresentationStyle { .none }
}

extension UIAccessibility {
    /// The view VoiceOver is on.
    @MainActor static var cursor: UIView? { focusedElement(using: .notificationVoiceOver) as? UIView }
}

extension UIView {
    /// What VoiceOver has to read here: the view's name, or the texts in it.
    var spokenWords: String {
        if let own = accessibilityLabel ?? (self as? UILabel)?.text, !own.isEmpty { return own }

        return subviews.spokenWords
    }
}

@MainActor
extension [UIView] {
    var spokenWords: String {
        filter { !$0.isHidden && !$0.accessibilityElementsHidden }
            .map(\.spokenWords).filter { !$0.isEmpty }.joined(separator: " ")
    }
}

/// Keeps VoiceOver inside an open dialog that the app draws in its own page, as `aria_modal` asks. UIKit
/// passes over only the views beside one that is modal, so each view around the dialog is marked with it.
@MainActor
final class DrawnDialogs {
    private var nodes: Set<Int> = []
    private var marked: Set<UIView> = []
    /// Where VoiceOver was when the first one opened, for it to go back to after the last.
    private weak var origin: UIView?

    func receive(_ props: WidgetProps, for node: Int) {
        if props.aria?.ariaModal == true { nodes.insert(node) } else { nodes.remove(node) }
    }

    func forget(_ node: Int) { nodes.remove(node) }

    /// Marks the dialogs in sight within `app`, the view that holds everything the app draws, and has
    /// VoiceOver go to one that just opened. Returns where it was before that once the last one has closed.
    func mark(_ widgets: [Int: UIView], in app: UIView) -> UIView? {
        guard !nodes.isEmpty || !marked.isEmpty else { return nil }
        var around: Set<UIView> = []
        var opened: UIView?

        for dialog in nodes.compactMap({ widgets[$0] }) where dialog.isDescendant(of: app) {
            let path = sequence(first: dialog, next: \.superview).prefix { $0 !== app }

            guard !path.contains(where: \.isHidden) else { continue }
            around.formUnion(path)

            if !marked.contains(dialog) { opened = dialog }
        }

        if marked.isEmpty { origin = opened.flatMap { _ in UIAccessibility.cursor } }
        let left = around.isEmpty && origin?.window != nil ? origin : nil
        marked.subtracting(around).forEach { $0.accessibilityViewIsModal = false }
        // Setting a view's own accessibility properties takes the mark off again.
        around.forEach { if !$0.accessibilityViewIsModal { $0.accessibilityViewIsModal = true } }
        marked = around

        if let opened {
            UIAccessibility.post(notification: .screenChanged, argument: opened)
        }

        return left
    }
}
