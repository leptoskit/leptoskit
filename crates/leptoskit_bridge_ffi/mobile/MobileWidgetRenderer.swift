import GameController
import LeptosKitBridge
import UIKit

/// A tappable container reporting holds from its touch's start to its end or
/// cancellation; a recognized tap cancels the touch.
///
/// Assistive technology finds one control named by the app's label. The shared tree refuses anything
/// interactive inside a pressable, so its content only decorates it.
final class PressView: UIView {
    var onHold: ((Bool) -> Void)?
    /// Whether a hardware keyboard is connected.
    static var hasKeyboard: () -> Bool = { GCKeyboard.coalesced != nil }

    /// Runs when assistive technology or a hardware keyboard activates the control.
    var onActivate: (() -> Void)?
    var onFocus: ((Bool) -> Void)?
    /// Whether the app shows where the keyboard is by itself.
    var drawsOwnFocus = false
    private var ring: CALayer?

    /// Keys go to the first responder, so a menu's item or a tab is one while the arrow keys walk through
    /// them. Touch alone needs none, and taking it would put the software keyboard away.
    override var canBecomeFirstResponder: Bool { isUserInteractionEnabled && Self.hasKeyboard() }

    override func becomeFirstResponder() -> Bool {
        let wasFirst = isFirstResponder
        let became = super.becomeFirstResponder()

        if became, !wasFirst { focused(true) }

        return became
    }

    override func resignFirstResponder() -> Bool {
        let wasFirst = isFirstResponder
        let resigned = super.resignFirstResponder()

        if resigned, wasFirst { focused(false) }

        return resigned
    }

    /// UIKit draws a ring only around what Full Keyboard Access reaches, not around a first responder.
    private func focused(_ isFocused: Bool) {
        ring?.removeFromSuperlayer()
        ring = nil

        if isFocused, !drawsOwnFocus {
            let ring = CALayer()
            ring.frame = bounds
            ring.borderWidth = 2
            ring.borderColor = tintColor.resolvedColor(with: traitCollection).cgColor
            ring.cornerRadius = layer.cornerRadius
            layer.addSublayer(ring)
            self.ring = ring
        }
        onFocus?(isFocused)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        ring?.frame = bounds
    }

    override func accessibilityActivate() -> Bool {
        guard isUserInteractionEnabled, let onActivate else { return false }
        onActivate()

        return true
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        onHold?(true)
        super.touchesBegan(touches, with: event)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesEnded(touches, with: event)
        onHold?(false)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesCancelled(touches, with: event)
        onHold?(false)
    }
}

/// Owns the UIKit tree, mutation suppression and readiness after a visible UI turn.
@MainActor
final class MobileWidgetRenderer: NSObject, UIScrollViewDelegate, NativeRiveSink {
    static let pressIn: UInt32 = 8
    static let pressOut: UInt32 = 9
    static let dismiss: UInt32 = 10
    private static let focus: UInt32 = 3
    private static let blur: UInt32 = 4
    let view: UIView
    private var widgets: [Int: UIView] = [:]
    var properties: [Int: WidgetProps] = [:]
    /// Whether the guest answers events later, on its own thread, and ``settleEdits()`` follows.
    var answersLater = false
    /// Fields holding text the guest has not answered yet, which is newer than the value it last rendered.
    private var edited: Set<Int> = []
    private var focusRequests: [Int: Bool] = [:]
    /// The widget this transaction asks to focus once, through `Element::focus_on`.
    private var focusTarget: Int?
    /// Whether this transaction made something appear or go away.
    private var rearranged = false
    /// The widgets this transaction chose or let go of among others: tabs, segments and radio buttons.
    private var rechosen: [UIView] = []
    /// The widgets with another description now, as the header of a column that a table is sorted by.
    private var redescribed: [UIView] = []
    /// The list of suggestions VoiceOver's cursor was on before this transaction.
    private var listRead: Int?
    /// Where VoiceOver goes once the overlay that is closing has left the screen, unless another opens.
    private weak var wayBack: UIView?
    private var dismissTap: UITapGestureRecognizer?
    /// Requested corner radii, fitted to each frame as layout changes it.
    private var radii: [Int: CGFloat] = [:]
    /// How many children the renderer has inserted into each widget. Reading
    /// `UIView.subviews` copies the whole array, so counting through it made
    /// inserting n children cost n copies of a growing list: over 200 ms for
    /// 1,000 cards.
    private var childCounts: [Int: Int] = [:]
    /// Active `MobileOverlayView` node ids, so `presentOverlays` is O(1) when empty.
    private var overlayIds: Set<Int> = []
    /// Active `UIScrollView` (excluding `UITextView`) node ids for `updateScrollSizes`.
    private var scrollViewIds: Set<Int> = []
    /// Active `NativeRiveImageView` node ids for `visibleRiveNodes`.
    private var riveIds: Set<Int> = []
    /// Deleted containers and labels, kept for the next screen to reuse, as
    /// React Native's Fabric does: creating a `UILabel` costs far more than
    /// restyling one, and `WidgetStyle.apply` sets every property it owns.
    private var recycled = RecycledViews()
    private let scrolls = ScrollTracker()
    private let motion = LayerMotion()
    private let dialogs = DrawnDialogs()
    private var renderedHeight: CGFloat?
    /// Removed widgets still on screen while they animate out, above the children the renderer counts.
    private let exits = ExitingViews<UIView>(
        superview: { $0.superview }, layer: { $0.layer }, remove: { $0.removeFromSuperview() })
    private var applying = false
    private var readinessScheduled = false
    private var readinessDelivered = false
    private var open = true
    var onReady: (() -> Void)?
    var onEvent: ((Int, UInt32, String) -> Void)?
    /// Offers a key press to the app, which says whether it took it: the node, the press as JSON, and
    /// whether it types in a field.
    var onKey: ((Int, String, Bool) -> Bool)?
    var onRiveViewportChange: (() -> Void)?
    /// The root widget's opaque background. Like a browser painting the whole
    /// canvas with the root element's background, the host paints it behind
    /// the safe areas; nil leaves the host's own background.
    private(set) var canvas: UIColor?
    var onCanvasChange: (() -> Void)?
    /// A transaction names its root only when the root changes.
    private var root: Int?
    /// The DevTools highlight and picking, in apps `leptoskit dev` reports to a hub.
    private(set) var devtools: DevtoolsOverlay?
    /// What a guided review says, while there is one.
    private(set) var guide: DevtoolsPanel?
    init(view: UIView, devtools link: DevtoolsLink? = DevtoolsLink.live()) {
        self.view = view
        super.init()

        let tap = UITapGestureRecognizer(target: self, action: #selector(dismissKeyboard))
        tap.cancelsTouchesInView = false
        tap.delegate = self
        view.addGestureRecognizer(tap)
        dismissTap = tap
        // The first answer is always no: asking is what makes the system look for keyboards. Ask now, so the
        // first menu a person opens has the answer.
        _ = PressView.hasKeyboard()

        guard let link else { return }
        let overlay = DevtoolsOverlay(
            link: link, widget: { [weak self] in self?.widgets[$0] },
            node: { [weak self] view in self?.widgets[view.tag] === view ? view.tag : nil })
        overlay.onGuide = { [weak self] in self?.show($0, press: link.press) }
        overlay.attach(to: view)
        devtools = overlay
    }

    /// Shows what a guided review says above everything else, or nothing.
    private func show(_ says: DevtoolsGuide?, press: @escaping (String, String) -> Void) {
        guard let says else {
            guide?.removeFromSuperview()
            guide = nil

            return
        }

        let panel = guide ?? DevtoolsPanel(press: press)

        if guide == nil {
            panel.attach(to: view)
            guide = panel
        }

        panel.show(says)
    }
    func close() {
        open = false

        if let dismissTap { view.removeGestureRecognizer(dismissTap) }
        dismissTap = nil
        view.endEditing(true)
        properties.removeAll()
        edited.removeAll()
        focusRequests.removeAll()
        focusTarget = nil
        devtools?.close()
        devtools = nil
        guide?.removeFromSuperview()
        guide = nil

        onRiveViewportChange = nil

        for widget in widgets.values {
            (widget as? MobileOverlayView)?.hide()
            (widget as? UIImageView)?.image = nil
            (widget as? NativeScene3dView)?.close()
            (widget as? NativeVideoView)?.close()
            (widget as? NativeCameraView)?.close()
            (widget as? NativeMapView)?.close()
            (widget as? NativeLivePhotoView)?.close()
        }

        widgets.removeAll()
        radii.removeAll()
        childCounts.removeAll()
        overlayIds.removeAll()
        scrollViewIds.removeAll()
        riveIds.removeAll()

        scrolls.removeAll()
        recycled = RecycledViews()
        motion.removeAll()
        exits.removeAll()
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        onRiveViewportChange?()

        // A text area scrolls its own text and reports no offsets.
        guard widgets[scrollView.tag] === scrollView, !(scrollView is UITextView) else { return }

        for id in overlayIds { (widgets[id] as? MobileOverlayView)?.panel.place() }

        if applying { scrolls.movedWhileApplying(scrollView.tag) } else { reportScroll(scrollView.tag) }
    }

    private func reportScroll(_ id: Int) {
        guard let scroll = widgets[id] as? UIScrollView else { return }
        event(id, ScrollTracker.event, ScrollTracker.payload(scroll.contentOffset))
    }

    func render(_ transaction: Transaction) throws {
        guard transaction.version == 1 else { throw PluginError.unavailable }
        applying = true
        listRead = UIAccessibility.isVoiceOverRunning
            ? overlayIds.first { (widgets[$0] as? MobileOverlayView)?.panel.hasCursor == true } : nil
        defer {
            applying = false
            scrolls.transactionApplied { [weak self] id in self?.reportScroll(id) }
        }

        for change in transaction.mutations {
            try apply(change)
        }

        if let root = transaction.root, let widget = widgets[root], widget.superview !== view {
            if let devtools {
                view.insertSubview(widget, belowSubview: devtools)
            } else {
                view.addSubview(widget)
            }
        }

        applyAppearance(transaction.root)
        motion.finish(layer: { self.widgets[$0]?.layer }, props: { self.properties[$0] })
        exits.start(motion)
        scheduleReadiness(transaction.root)

        updateScrollSizes()
        scrollToTargets()
        let left = dialogs.mark(widgets, in: view)
        updateCanvas(transaction.root)
        let requests = focusRequests
        focusRequests.removeAll()

        for (id, focused) in requests {
            if !focused {
                widgets[id]?.resignFirstResponder()
            } else if widgets[id]?.becomeFirstResponder() == true, focusTarget.flatMap({ widgets[$0] }) is MobileLabel {
                // VoiceOver follows the keyboard to the field a screen opens with, and not to its heading.
                focusTarget = nil
            }
        }

        presentOverlays()
        moveFocus(orBackTo: left)
        revealEditorAfterResize()
    }

    /// Gives native controls the light or dark look the app chose for itself, whatever the device shows. The
    /// controller, which tells the guest what the device shows, does not take its look from its view.
    private func applyAppearance(_ root: Int?) {
        guard let root, let choice = properties[root]?.appearance else { return }
        let style: UIUserInterfaceStyle = ["light": .light, "dark": .dark][choice] ?? .unspecified

        if view.overrideUserInterfaceStyle != style { view.overrideUserInterfaceStyle = style }
    }

    /// Shows each open `Modal` and `Popover` and takes down each closed one, once the views they hold
    /// and hang from are in place. An overlay needs a window: until the modal's place in the tree, or
    /// the popover's anchor, is in one, it stays down.
    private func presentOverlays() {
        guard !overlayIds.isEmpty else { return }
        // Lowest id first, so an overlay inside another finds the outer one already on screen.
        let overlays = overlayIds.sorted().compactMap { id in
            (widgets[id] as? MobileOverlayView).flatMap { overlay in
                properties[id]?.overlay.map { (overlay, $0) }
            }
        }

        // The closed ones go first, so one that opens in their place, as a question does after a press in a
        // menu, sees that it has to wait for them.
        for (overlay, state) in overlays where !state.open {
            close(overlay)
            returnKeyboard(from: overlay)

            // A suggestion that was picked is gone, and its field has it.
            if overlay.tag == listRead, focusTarget == nil {
                focusTarget = state.anchor.flatMap(named)?.tag
            }
        }

        for (overlay, state) in overlays where state.open {
            let anchor = state.anchor.flatMap(named)
            let first = overlay.isShown ? nil : firstResponder
            let target = state.initialFocus.flatMap(named)
            let isInside = target?.isDescendant(of: overlay.content) ?? true
            let isHint = properties[overlay.tag]?.aria?.role == "tooltip"
            let cursor = overlay.isShown ? nil : wayBack ?? UIAccessibility.cursor
            // UIKit presents it over the app's view, not inside it.
            overlay.controller.overrideUserInterfaceStyle = view.overrideUserInterfaceStyle

            if !overlay.isShown { overlay.arrival = target.map { overlay.start(before: $0) ?? spoken($0) } }

            guard overlay.present(anchor: anchor, placement: state.placement, onPage: !isInside || isHint)
            else { continue }

            if overlay.panel.isShown {
                if isHint { WidgetAccessibility.say(overlay.content.spokenWords, from: overlay.content) }
            } else {
                (overlay.origin, wayBack) = (cursor, nil)
            }

            guard let target else { continue }

            if isInside {
                overlay.opener = first ?? anchor
                target.becomeFirstResponder()
            } else if !target.isFirstResponder {
                // Someone who types is on the keyboard with VoiceOver, and stays there.
                focus(target)
            }
        }
    }

    /// Takes an overlay down. VoiceOver would start at the top of the page, so it goes back to where it was.
    private func close(_ overlay: MobileOverlayView) {
        // One in another closes after it, and was opened from what is gone too.
        wayBack = wayBack ?? overlay.origin
        overlay.origin = nil
        overlay.hide()
    }

    private func goBack() {
        if let wayBack, wayBack.window != nil { UIAccessibility.post(notification: .layoutChanged, argument: wayBack) }
        wayBack = nil
    }

    /// Gives the keyboard back to what had it before an overlay took it, or to the control the overlay
    /// hangs from, unless something else has it by now.
    private func returnKeyboard(from overlay: MobileOverlayView) {
        guard let opener = overlay.opener else { return }
        overlay.opener = nil

        if firstResponder?.isDescendant(of: overlay.content) ?? true { opener.becomeFirstResponder() }
    }

    /// The widget with the keyboard.
    private var firstResponder: UIView? {
        widgets.values.first { $0.isFirstResponder }
    }

    /// The widget the app gave this `id`.
    private func named(_ name: String) -> UIView? {
        properties.first { $0.value.id == name }.flatMap { widgets[$0.key] }
    }

    /// A hidden place holder in the tree whose content UIKit presents as a sheet or a popover.
    private func overlay(_ presentation: MobileOverlayView.Presentation, _ id: Int) -> MobileOverlayView {
        let overlay = MobileOverlayView(presentation)
        // The place holder is hidden, so this does not go through `event`, which drops what a hidden
        // widget reports.
        overlay.onDismiss = { [weak self] in
            guard let self, self.open, !self.applying, self.widgets[id] != nil else { return }
            self.onEvent?(id, Self.dismiss, "")
        }
        overlay.onPresses = { [weak self, weak overlay] in self?.handlePresses($0, in: overlay) ?? $0 }
        overlay.onReady = { [weak self] in
            guard let self, self.open, !self.applying else { return }
            self.applying = true
            defer { self.applying = false }
            self.presentOverlays()
        }
        overlay.onGone = { [weak self] in self?.goBack() }

        return overlay
    }

    /// Applies a widget's style to the view that shows it: an overlay's is what it presents, not its
    /// place in the tree.
    private func style(_ props: WidgetProps, on widget: UIView) throws {
        guard let overlay = widget as? MobileOverlayView else {
            try WidgetStyle.apply(props, to: widget)

            return
        }

        try WidgetStyle.apply(props, to: overlay.content)
        overlay.styled()
    }

    /// Carries out a one-shot focus request. Without one VoiceOver stays where it is, but it has to be told
    /// what came and went, or the next swipe passes over what a press just opened. And it says that a control
    /// is the selected one now only when it is sent there again. It goes back to `left` when a dialog has closed.
    private func moveFocus(orBackTo left: UIView?) {
        defer { (focusTarget, rearranged, rechosen, redescribed) = (nil, false, [], []) }

        if let widget = focusTarget.flatMap({ widgets[$0] }) {
            let opening = overlayIds.lazy.compactMap { self.widgets[$0] as? MobileOverlayView }
                .first { $0.controller.isBeingPresented && widget.isDescendant(of: $0.content) }

            // What is still opening or closing would take VoiceOver away again.
            if let opening {
                widget.becomeFirstResponder()
                opening.arrival = spoken(widget)
            } else if wayBack == nil {
                focus(widget)
            } else {
                widget.becomeFirstResponder()
                wayBack = widget
            }
        } else if !rechosen.isEmpty, let cursor = UIAccessibility.cursor, rechosen.contains(cursor) {
            UIAccessibility.post(notification: .layoutChanged, argument: cursor)
        } else {
            if rearranged || left != nil { UIAccessibility.post(notification: .layoutChanged, argument: left) }

            // Sent to a control it is on already, VoiceOver keeps quiet about a description.
            if !redescribed.isEmpty, let cursor = UIAccessibility.cursor, redescribed.contains(cursor),
               let hint = cursor.accessibilityHint {
                WidgetAccessibility.say(hint, from: cursor)
            }
        }
    }

    /// Moves focus to a widget. A text field or text area takes the keyboard, and a pressable the keys of a
    /// hardware keyboard, when there is one. VoiceOver goes along only when the keyboard comes up for it, which
    /// it doesn't for a field that lets go of it while a button is pressed, so it is sent there too.
    private func focus(_ widget: UIView) {
        widget.becomeFirstResponder()
        UIAccessibility.post(notification: .layoutChanged, argument: spoken(widget))
    }

    /// The part of a widget that VoiceOver stops at.
    private func spoken(_ widget: UIView) -> UIView { (widget as? MobileSwitch)?.control ?? widget }

    private func updateCanvas(_ named: Int?) {
        if let named { root = named }
        let color = root.flatMap { widgets[$0]?.backgroundColor }.flatMap { $0.cgColor.alpha == 1 ? $0 : nil }

        guard color != canvas else { return }
        canvas = color
        onCanvasChange?()
    }

    private func scheduleReadiness(_ root: Int?) {
        guard let root, let widget = widgets[root], widget.superview === view,

            widget.bounds.width > 0, widget.bounds.height > 0, !readinessScheduled
        else { return }
        readinessScheduled = true
        Task { [weak self, weak widget] in self?.deliverReadiness(widget) }
    }

    private func deliverReadiness(_ widget: UIView?) {
        guard let widget, open, !readinessDelivered, widget.superview === view, view.window != nil
        else {
            readinessScheduled = false

            return
        }

        readinessDelivered = true
        onReady?()
    }
    private func create(_ item: Change.Widget) throws {
        let widget: UIView
        switch item.kind {
        case "view", "View", "form", "Form", "hidden_input", "HiddenInput",
            "file_input", "FileInput":
            widget = recycled.views.popLast() ?? ContainerView()
        case "text", "text_run", "Text", "TextRun", "rich_text", "RichText": widget = makeLabel()
        case "button", "Button": widget = makeButton(item.id)
        case "pressable", "Pressable": widget = makePressable(item.id)
        case "text_input", "TextInput": widget = makeTextField(item.id)
        case "password_input", "PasswordInput": widget = makeTextField(item.id, secure: true)
        case "number_input", "NumberInput":
            let field = makeTextField(item.id)
            // The keyboard Safari shows for one: the pads have no minus sign.
            field.keyboardType = .numbersAndPunctuation
            widget = field
        case "text_area", "TextArea": widget = makeTextArea()
        case "scroll_view", "ScrollView":
            let scroll = MobileScrollView()
            scroll.delegate = self
            scroll.keyboardDismissMode = .interactive
            // VoiceOver goes by place on the screen, and a scrolled page lies under the bars around it: all of the
            // page comes before what is beside it.
            scroll.shouldGroupAccessibilityChildren = true
            widget = scroll
        case "image", "Image": widget = UIImageView()
        case "vector", "Vector": widget = VectorView()
        case "rive", "Rive": widget = NativeRiveImageView()
        case "scene3d", "Scene3d": widget = NativeScene3dView()
        case "video", "Video": widget = NativeVideoView()
        case "camera", "Camera": widget = NativeCameraView()
        case "map", "Map": widget = NativeMapView()
        case "live_photo", "LivePhoto": widget = NativeLivePhotoView()
        case "modal", "Modal": widget = overlay(.sheet, item.id)
        case "popover", "Popover": widget = overlay(.popover, item.id)
        // A canvist editor or 2D canvas has no dedicated UIKit surface host yet: an empty view holds its place.
        case "canvist_editor", "CanvistEditor", "canvas", "Canvas": widget = UIView()
        default: widget = try makeControl(item)
        }
        (widget as? NativeScene3dView)?.show(scene: item.props.scene3d)
        (widget as? NativeVideoView)?.show(player: item.props.video)
        (widget as? NativeCameraView)?.show(session: item.props.camera)
        (widget as? NativeMapView)?.show(session: item.props.map)
        (widget as? NativeLivePhotoView)?.show(session: item.props.livePhoto)
        widget.tag = item.id
        widgets[item.id] = widget
        if widget is MobileOverlayView { overlayIds.insert(item.id) }
        if widget is UIScrollView, !(widget is UITextView) { scrollViewIds.insert(item.id) }
        if widget is NativeRiveImageView { riveIds.insert(item.id) }
        focusRequests[item.id] = item.props.focused
        if item.props.focusRequest != nil { focusTarget = item.id }
        properties[item.id] = item.props
        radii[item.id] = item.props.cornerRadius

        try style(item.props, on: widget)
        scrolls.receive(item.props.scrollOffset, for: item.id)
        dialogs.receive(item.props, for: item.id)
        motion.created(item.id, item.props)
    }

    private func makeLabel() -> MobileLabel {
        if let label = recycled.labels.popLast() { return label }

        let label = MobileLabel()
        label.numberOfLines = 0

        return label
    }

    private func apply(_ change: Change) throws {
        if let item = change.create { try create(item) }

        if let item = change.updateProps, let widget = widgets[item.id] {
            if item.props.focused != properties[item.id]?.focused {
                focusRequests[item.id] = item.props.focused
            }

            if item.props.focusRequest != nil { focusTarget = item.id }

            if item.props.hidden != properties[item.id]?.hidden { rearranged = true }

            motion.willChange(item.id, widget.layer, from: properties[item.id], to: item.props)
            // A field without a value keeps what the person typed, whatever else changes.
            let keepsText = item.props.value == nil && properties[item.id]?.value == nil
            properties[item.id] = item.props
            radii[item.id] = item.props.cornerRadius
            var shown = item.props
            if keepsText || edited.contains(item.id) { shown.value = typedText(in: widget) }
            let isHeard = UIAccessibility.isVoiceOverRunning
            let wasChosen = isHeard && widget.accessibilityTraits.contains(.selected)
            // That of a field can change with every letter.
            let isDescribed = isHeard && !(widget is UITextInput)
            let hint = isDescribed ? widget.accessibilityHint : nil
            try style(shown, on: widget)
            if isHeard, widget.accessibilityTraits.contains(.selected) != wasChosen { rechosen.append(widget) }
            if isDescribed, widget.accessibilityHint != hint { redescribed.append(widget) }
            scrolls.receive(item.props.scrollOffset, for: item.id)
            dialogs.receive(item.props, for: item.id)

            (widget as? NativeScene3dView)?.show(scene: item.props.scene3d)
            (widget as? NativeVideoView)?.show(player: item.props.video)
            (widget as? NativeCameraView)?.show(session: item.props.camera)
            (widget as? NativeMapView)?.show(session: item.props.map)
            (widget as? NativeLivePhotoView)?.show(session: item.props.livePhoto)
        }

        if let item = change.updateLayout, let widget = widgets[item.id] {
            motion.willChange(item.id, widget.layer, from: properties[item.id], to: properties[item.id])

            // UIKit places an overlay, so its frame says only how large it is.
            if let overlay = widget as? MobileOverlayView {
                overlay.resize(CGSize(width: item.width, height: item.height))
            } else {
                WidgetStyle.place(
                    widget, CGRect(x: item.offsetX, y: item.offsetY, width: item.width, height: item.height))
                widget.layer.cornerRadius = WidgetStyle.fitRadius(radii[item.id] ?? 0, to: widget.bounds.size)
            }
        }

        applyTree(change)
    }

    private func applyTree(_ change: Change) {
        if let edge = change.insertChild, let parent = widgets[edge.parent],
           let child = widgets[edge.child] {
            detach(child)

            let count = childCounts[edge.parent, default: 0]
            let container = (parent as? MobileOverlayView)?.content ?? parent
            container.insertSubview(child, at: min(edge.index ?? count, count))
            WidgetAccessibility.joined(child)
            rearranged = true
            childCounts[edge.parent] = count + 1
        }

        if let edge = change.removeChild, let child = widgets[edge.child] {
            detach(child, exiting: properties[edge.child])
            rearranged = true
        }

        if let item = change.delete {
            properties[item.id] = nil
            edited.remove(item.id)
            focusRequests[item.id] = nil
            if focusTarget == item.id { focusTarget = nil }
            radii[item.id] = nil
            overlayIds.remove(item.id)
            scrollViewIds.remove(item.id)
            riveIds.remove(item.id)
            scrolls.forget(item.id)
            dialogs.forget(item.id)
            motion.forget(item.id)
            // A view still holding children cannot be handed out again.
            let empty = childCounts.removeValue(forKey: item.id) ?? 0 == 0

            // A view animating out, or inside one, goes when its animation ends.
            if let widget = widgets.removeValue(forKey: item.id), !exits.holds(widget) {
                detach(widget)
                exits.drop(in: widget)

                if empty { recycled.keep(widget) }
            }
        }
    }

    /// Removes a widget from its parent, keeping the parent's child count. One `exiting` with an animation
    /// stays on screen above its former siblings until the animation, started after the transaction, ends.
    private func detach(_ child: UIView, exiting props: WidgetProps? = nil) {
        if exits.release(child) {
            // Back before its exit finished: it is no longer one of the parent's counted children.
            child.isUserInteractionEnabled = properties[child.tag]?.enabled ?? true
            child.removeFromSuperview()

            return
        }

        // An overlay off the tree has nothing to show over. One that is only moving shows again when
        // the transaction ends.
        (child as? MobileOverlayView).map(close)

        guard let container = child.superview else { return }
        // An overlay's children sit in its content view, and count as the overlay's.
        let parent = (container as? MobileOverlayContent)?.owner ?? container

        if widgets[parent.tag] === parent, let count = childCounts[parent.tag] {
            childCounts[parent.tag] = count - 1
        }

        guard props?.animation?.exiting != nil, child.window != nil else {
            child.removeFromSuperview()

            return
        }

        container.bringSubviewToFront(child)
        child.isUserInteractionEnabled = false
        exits.keep(child, props)
    }

    /// Sends what a person typed. The guest may refuse or rewrite it, so once it has answered, the field
    /// shows the guest's value. Until then the field keeps the typed text: comparing it with the last value
    /// at once would drop each letter typed before the answer.
    ///
    /// The keyboard of iOS 26 can report an edit for text the app has just put into the field. Nobody typed that,
    /// and the guest won't answer it.
    func edit(_ node: Int, _ text: String) {
        guard !applying else { return }

        if answersLater { edited.insert(node) }
        event(node, 1, text)
        if !answersLater { restoreText(node) }
    }

    /// Gives every edited field the guest's value, once the guest has answered every event it was sent.
    func settleEdits() {
        guard !edited.isEmpty else { return }
        let fields = edited
        edited.removeAll()
        fields.forEach(restoreText)
    }

    /// A field without a value belongs to the person typing in it.
    private func restoreText(_ node: Int) {
        guard let value = properties[node]?.value else { return }

        switch widgets[node] {
        case let field as UITextField: field.replaceText(with: value)
        case let area as MobileTextArea:
            area.replaceText(with: value)
            area.hint.isHidden = !value.isEmpty
        default: break
        }
    }

    private func typedText(in widget: UIView) -> String? {
        (widget as? UITextField)?.text ?? (widget as? UITextView)?.text
    }

    func event(_ node: Int, _ kind: UInt32, _ text: String = "") {
        guard open, !applying, let widget = widgets[node] else { return }

        if kind != 4 {
            var ancestor: UIView? = widget

            while let current = ancestor {
                if current.isHidden || !current.isUserInteractionEnabled { return }
                ancestor = current.superview
            }
        }

        onEvent?(node, kind, text)
    }

    @objc func pressedWidget(_ sender: UITapGestureRecognizer) {
        if let view = sender.view { event(view.tag, 0) }
    }

    /// Reports that a widget gained or lost focus. The app moves focus while a transaction is applied, and
    /// hears of that on the next turn.
    func focusChanged(_ id: Int, _ focused: Bool) {
        let kind = focused ? Self.focus : Self.blur

        if applying { Task { [weak self] in self?.event(id, kind) } } else { event(id, kind) }
    }
}

/// Presses on a hardware keyboard.
extension MobileWidgetRenderer {
    /// Offers key presses to the app before the view with focus acts on them, and returns those it left.
    /// `overlay` is the one whose sheet or popover has the keyboard, when one is up.
    ///
    /// While a text field composes a character, as in Chinese, the keys belong to the input method.
    func handlePresses(_ presses: Set<UIPress>, in overlay: MobileOverlayView? = nil) -> Set<UIPress> {
        let editor = widgets.values.first { $0.isFirstResponder } as? UITextInput

        guard open, !applying, editor?.markedTextRange == nil else { return presses }

        return presses.filter { press in
            guard let uiKey = press.key, let name = Self.keyName(for: uiKey) else { return true }

            return !handleKey(name, uiKey.modifierFlags, in: overlay)
        }
    }

    /// Offers one key press to the app. Space and Return press the control with focus when the app has no
    /// other use for them. Returns whether the key has done something.
    func handleKey(
        _ name: String, _ modifiers: UIKeyModifierFlags = [], in overlay: MobileOverlayView? = nil
    ) -> Bool {
        guard let target = focusedNode() ?? overlay?.tag ?? root else { return false }
        let payload: [String: Any] = [
            "key": name,
            "ctrl": modifiers.contains(.control),
            "alt": modifiers.contains(.alternate),
            "shift": modifiers.contains(.shift),
            "meta": modifiers.contains(.command)
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let press = String(data: data, encoding: .utf8) else { return false }
        let isChord = !modifiers.isDisjoint(with: [.control, .command])
        let isTyping = widgets[target] is UITextInput && name.count == 1 && !isChord

        if onKey?(target, press, isTyping) == true { return true }

        guard let control = widgets[target] as? PressView, control.isFirstResponder, [" ", "Enter"].contains(name),
              !isChord, !modifiers.contains(.alternate) else { return false }

        return control.accessibilityActivate()
    }

    /// The widget with the keyboard: the first responder, or what Full Keyboard Access has reached.
    private func focusedNode() -> Int? {
        if let first = widgets.first(where: { $0.value.isFirstResponder }) { return first.key }
        var cursor = UIFocusSystem.focusSystem(for: view)?.focusedItem as? UIView

        while let current = cursor {
            if widgets[current.tag] === current { return current.tag }
            cursor = current.superview
        }

        return nil
    }

    /// The name of the key as a browser gives it, or nil for one without a name, such as Shift alone.
    private static func keyName(for uiKey: UIKey) -> String? {
        switch uiKey.keyCode {
        case .keyboardReturnOrEnter, .keypadEnter: return "Enter"
        case .keyboardEscape: return "Escape"
        case .keyboardTab: return "Tab"
        case .keyboardDeleteOrBackspace: return "Backspace"
        case .keyboardDeleteForward: return "Delete"
        case .keyboardUpArrow: return "ArrowUp"
        case .keyboardDownArrow: return "ArrowDown"
        case .keyboardLeftArrow: return "ArrowLeft"
        case .keyboardRightArrow: return "ArrowRight"
        case .keyboardHome: return "Home"
        case .keyboardEnd: return "End"
        case .keyboardPageUp: return "PageUp"
        case .keyboardPageDown: return "PageDown"
        case .keyboardSpacebar: return " "
        default: return characterName(for: uiKey)
        }
    }

    /// The character the key types, or the one on it when it is held with Command or Control. UIKit gives
    /// the other keys without a character a name of its own.
    private static func characterName(for uiKey: UIKey) -> String? {
        let functionKeys = UIKeyboardHIDUsage.keyboardF1.rawValue...UIKeyboardHIDUsage.keyboardF12.rawValue

        if functionKeys.contains(uiKey.keyCode.rawValue) {
            return "F\(uiKey.keyCode.rawValue - functionKeys.lowerBound + 1)"
        }
        let isChord = !uiKey.modifierFlags.isDisjoint(with: [.control, .command])
        let typed = isChord ? uiKey.charactersIgnoringModifiers : uiKey.characters

        return typed.isEmpty || typed.hasPrefix("UIKeyInput") ? nil : typed
    }
}

/// The Rive views the guest thread advances, and the frames it presents.
extension MobileWidgetRenderer {
    /// The Rive views on screen now, for the guest thread to advance.
    func visibleRiveNodes() -> [Int] {
        guard !riveIds.isEmpty else { return [] }

        return riveIds.compactMap { riveVisible($0) ? $0 : nil }
    }

    func riveVisible(_ node: Int) -> Bool {
        guard let widget = widgets[node], let window = widget.window, !widget.isHidden,

            widget.alpha > 0 else { return false }
        var visible = widget.convert(widget.bounds, to: window)
        var ancestor = widget.superview

        while let parent = ancestor {
            if parent.isHidden || parent.alpha == 0 { return false }

            if parent.clipsToBounds { visible = visible.intersection(parent.convert(parent.bounds, to: window)) }
            ancestor = parent.superview
        }

        return !visible.isEmpty && visible.intersects(window.bounds)
    }

    func presentRive(_ node: Int, width: Int, height: Int, pixels: UnsafeBufferPointer<UInt8>) throws {
        guard let image = widgets[node] as? UIImageView else { throw PluginError.native }
        image.image = UIImage(cgImage: try nativeRiveImage(width: width, height: height, pixels: pixels))
    }
}

/// Scroll content sizes and programmatic scrolling, once a transaction's frames are set.
extension MobileWidgetRenderer {
    /// Reveal the editor after the viewport shrinks, then leave scrolling under the user's control.
    private func revealEditorAfterResize() {
        let height = view.bounds.height
        defer { renderedHeight = height }
        guard let renderedHeight, height < renderedHeight, height > 0,
              let editor = widgets.values.first(where: { $0.isFirstResponder }) else { return }

        var ancestor = editor.superview
        while let parent = ancestor {
            if let scroll = parent as? UIScrollView {
                scroll.scrollRectToVisible(editor.convert(editor.bounds, to: scroll), animated: false)

                return
            }
            ancestor = parent.superview
        }
    }

    fileprivate func updateScrollSizes() {
        guard !scrollViewIds.isEmpty else { return }

        // A text area is a scroll view too, and sizes its own text.
        for id in scrollViewIds {
            guard let scroll = widgets[id] as? UIScrollView, !(scroll is UITextView) else { continue }
            let size = scroll.subviews.reduce(CGSize.zero) { size, child in
                // UIKit's scroll indicators are in there too, at the end of what is in sight.
                guard widgets[child.tag] === child, !exits.contains(child) else { return size }

                return CGSize(
                    width: max(size.width, child.frame.maxX),
                    height: max(size.height, child.frame.maxY))
            }

            if scroll.contentSize != size {
                scroll.contentSize = size
                staysInside(scroll)
            }
        }
    }

    /// Moves a scroll view back when what it holds got shorter than where it had scrolled to, which UIKit
    /// leaves until the next touch. A scroll view someone is moving springs back by itself.
    private func staysInside(_ scroll: UIScrollView) {
        guard !scroll.isTracking, !scroll.isDecelerating else { return }
        let inset = scroll.adjustedContentInset
        let most = CGPoint(
            x: max(-inset.left, scroll.contentSize.width + inset.right - scroll.bounds.width),
            y: max(-inset.top, scroll.contentSize.height + inset.bottom - scroll.bounds.height))
        let offset = CGPoint(x: min(scroll.contentOffset.x, most.x), y: min(scroll.contentOffset.y, most.y))

        if scroll.contentOffset != offset { scroll.contentOffset = offset }
    }

    /// Scrolls each view whose target changed, once its frame and content size are current.
    fileprivate func scrollToTargets() {
        for (id, target) in scrolls.takeChanged() {
            guard let scroll = widgets[id] as? UIScrollView else { continue }
            let inset = scroll.adjustedContentInset
            let offset = ScrollTracker.clamp(
                target, least: CGPoint(x: -inset.left, y: -inset.top),
                most: CGPoint(
                    x: scroll.contentSize.width + inset.right - scroll.bounds.width,
                    y: scroll.contentSize.height + inset.bottom - scroll.bounds.height))
            scroll.setContentOffset(offset, animated: target.animated == true)
        }
    }
}
