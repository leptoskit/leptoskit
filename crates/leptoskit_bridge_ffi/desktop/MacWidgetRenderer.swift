import AppKit
import LeptosKitBridge

// swiftlint:disable file_length
// The renderer's widget cases share the same view and transaction state; the
// file is a few lines past the default limit after the DevTools overlay.

final class FlippedView: TablePartView {
    /// Whether assistive technology finds nothing inside, because the view's name says it all.
    var readsAsOne = false
    /// Whether this holds a list that opens under a field, which keeps the keyboard. AppKit would give it
    /// to the first item that takes it.
    var leavesKeyboard = false
    override var isFlipped: Bool { true }

    override func accessibilityChildren() -> [Any]? { readsAsOne ? [] : super.accessibilityChildren() }

    /// A right click that no view inside took.
    override func rightMouseDown(with event: NSEvent) {
        if !MacPointer.openMenu(for: event, in: window) { super.rightMouseDown(with: event) }
    }

    private var isTabList: Bool { accessibilityRole() == .tabGroup }

    /// VoiceOver asks a list for its tabs, to say which of how many one is.
    override func accessibilityTabs() -> [Any]? { isTabList ? tabs(in: self) : nil }

    override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        selector == #selector(accessibilityTabs) ? isTabList : super.isAccessibilitySelectorAllowed(selector)
    }

    private func tabs(in view: NSView) -> [Any] {
        view.subviews.flatMap { part in
            guard part.accessibilitySubrole() == MacWidgetAccessibility.tab else { return tabs(in: part) }

            // VoiceOver knows a button by its cell.
            return NSAccessibility.unignoredDescendant(of: part).map { [$0] } ?? []
        }
    }

    /// A light or dark switch lays the guest out again, which passes it on.
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsLayout = true
    }
}

/// Draws a `Vector` in shape layers, repainted only when its drawing, size or backing scale changes.
final class MacVectorView: NSView {
    private var shapes = VectorLayers()
    var drawing: VectorDrawing? { didSet { paint() } }
    override var isFlipped: Bool { true }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        paint()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        paint()
    }

    /// A labelled drawing is an image to assistive technology; an unlabelled one is decorative.
    func apply(_ props: WidgetProps) {
        setAccessibilityElement(!(props.accessibilityLabel ?? "").isEmpty)
        setAccessibilityRole(.image)
        drawing = props.drawing
    }

    private func paint() {
        guard let layer else { return }
        withLayerActionsDisabled { shapes.paint(drawing, in: layer) }
    }
}

/// A push button reporting holds. `mouseDown` runs AppKit's tracking loop and
/// returns on release, so the hold spans the whole press, like CSS `:active`.
final class PressButton: NSButton {
    var onHold: ((Bool) -> Void)?

    override func mouseDown(with event: NSEvent) {
        let holding = isEnabled

        if holding { onHold?(true) }
        super.mouseDown(with: event)

        if holding { onHold?(false) }
    }
}

/// A flipped container activated by a click gesture, reporting holds from
/// the mouse down to its matching mouse up, which AppKit delivers here even
/// after the pointer leaves.
/// A text field that says when it gains keyboard focus. AppKit announces
/// the start of editing only at the first keystroke, so a field focused by a
/// click or Tab would not report focus until the person typed.
final class MacTextField: NSTextField {
    var onFocus: (() -> Void)?

    override static var cellClass: AnyClass? {
        get { MacTextFieldCell.self }
        set { super.cellClass = newValue }
    }

    /// Password autofill asks for these two a moment after the field got the keyboard. In a window that isn't on
    /// screen, AppKit raises an exception over it.
    override var previousValidKeyView: NSView? { window?.isVisible == true ? super.previousValidKeyView : nil }
    override var nextValidKeyView: NSView? { window?.isVisible == true ? super.nextValidKeyView : nil }

    override func becomeFirstResponder() -> Bool {
        let became = super.becomeFirstResponder()

        if became { onFocus?() }

        return became
    }
}

/// The masked twin of `MacTextField`.
final class MacSecureTextField: NSSecureTextField {
    var onFocus: (() -> Void)?

    override static var cellClass: AnyClass? {
        get { MacSecureTextFieldCell.self }
        set { super.cellClass = newValue }
    }

    /// Password autofill asks for these two a moment after the field got the keyboard. In a window that isn't on
    /// screen, AppKit raises an exception over it.
    override var previousValidKeyView: NSView? { window?.isVisible == true ? super.previousValidKeyView : nil }
    override var nextValidKeyView: NSView? { window?.isVisible == true ? super.nextValidKeyView : nil }

    override func becomeFirstResponder() -> Bool {
        let became = super.becomeFirstResponder()

        if became { onFocus?() }

        return became
    }
}

/// A pressable reports when the mouse goes down and up as well as its click.
///
/// Assistive technology finds one control named by the app's label. The shared tree refuses anything
/// interactive inside a pressable, so its content only decorates it.
final class PressView: TablePartView {
    /// Whether the Tab key visits buttons, which is Keyboard Navigation in System Settings.
    static var keyboardNavigation: () -> Bool = { NSApplication.shared.isFullKeyboardAccessEnabled }

    var onHold: ((Bool) -> Void)?
    /// Runs when the keyboard or assistive technology presses the control.
    var onActivate: (() -> Void)?
    var onFocus: ((Bool) -> Void)?
    var isEnabled = true {
        didSet {
            if !isEnabled, window?.firstResponder === self { window?.makeFirstResponder(nil) }
        }
    }
    override var isFlipped: Bool { true }

    /// Whether this is an item of a menu, which the arrow keys walk through with Keyboard Navigation off
    /// too, as they do in the system's menus.
    var isMenuItem = false

    /// As a push button: the keyboard reaches it with Keyboard Navigation on, and a click leaves focus
    /// where it was.
    override var acceptsFirstResponder: Bool {
        isEnabled && (isMenuItem || Self.keyboardNavigation())
            && NSApplication.shared.currentEvent?.type != .leftMouseDown
            && !isInList
    }

    private var isInList: Bool {
        sequence(first: self as NSView, next: \.superview).contains { ($0 as? FlippedView)?.leavesKeyboard == true }
    }

    override var canBecomeKeyView: Bool { acceptsFirstResponder && super.canBecomeKeyView }

    override func becomeFirstResponder() -> Bool {
        let became = super.becomeFirstResponder()

        if became { onFocus?(true) }

        return became
    }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()

        if resigned { onFocus?(false) }

        return resigned
    }

    /// Space and Return press it, once however long they are held.
    override func keyDown(with event: NSEvent) {
        let chord = event.modifierFlags.intersection([.command, .control, .option])

        guard chord.isEmpty, [" ", "\r", "\u{3}"].contains(event.charactersIgnoringModifiers) else {
            super.keyDown(with: event)

            return
        }

        if isEnabled, !event.isARepeat { onActivate?() }
    }

    override var focusRingMaskBounds: NSRect { bounds }

    override func drawFocusRingMask() {
        let radius = min(layer?.cornerRadius ?? 0, bounds.width / 2, bounds.height / 2)
        NSBezierPath(roundedRect: bounds, xRadius: radius, yRadius: radius).fill()
    }

    static let probe = ProcessInfo.processInfo.environment["LK_SAY"] ?? "plain"

    @objc
    private func probePress() { onActivate?() }

    override func accessibilityPerformPress() -> Bool {
        guard isAccessibilityEnabled(), let onActivate else { return false }
        NSLog("LKPROBE press \(Self.probe) role \(String(describing: accessibilityRole()))")
        switch Self.probe {
        case "async": perform(#selector(probePress), with: nil, afterDelay: 0)
        case "later1": perform(#selector(probePress), with: nil, afterDelay: 0.1)
        case "later3": perform(#selector(probePress), with: nil, afterDelay: 0.3)
        case "later6": perform(#selector(probePress), with: nil, afterDelay: 0.6)
        default: onActivate()
        }

        return true
    }

    override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        if Self.probe == "unlinked", selector == #selector(NSAccessibilityProtocol.accessibilityLinkedUIElements) {
            return false
        }

        return super.isAccessibilitySelectorAllowed(selector)
    }

    override func accessibilityLinkedUIElements() -> [Any]? {
        Self.probe == "unlinked" ? nil : super.accessibilityLinkedUIElements()
    }

    override func accessibilityRole() -> NSAccessibility.Role? {
        let role = super.accessibilityRole()

        return Self.probe == "button" && role == .link ? .button : role
    }

    override func accessibilityRoleDescription() -> String? {
        Self.probe == "button" && super.accessibilityRole() == .link
            ? "link" : super.accessibilityRoleDescription()
    }

    override func mouseDown(with event: NSEvent) {
        onHold?(true)
        super.mouseDown(with: event)
    }

    override func mouseUp(with event: NSEvent) {
        super.mouseUp(with: event)
        onHold?(false)
    }
}

@MainActor
final class MacWidgetRenderer: NSObject, NSTextFieldDelegate, NativeRiveSink {
    private static let focus: UInt32 = 3
    private static let blur: UInt32 = 4
    private static let pressIn: UInt32 = 8
    private static let pressOut: UInt32 = 9
    private static let dismiss: UInt32 = 10
    private let view: NSView
    var widgets: [Int: NSView] = [:]
    var properties: [Int: WidgetProps] = [:]
    /// How many children the renderer has inserted into each widget, avoiding
    /// repeated `NSView.subviews` array copies on append.
    private var childCounts: [Int: Int] = [:]
    /// Which parent widget currently holds each inserted child.
    private var parents: [Int: Int] = [:]
    /// Active `MacOverlayView` node ids, so `presentOverlays` is O(1) when empty.
    private var overlayIds: Set<Int> = []
    /// Active `MacScrollView` node ids, so `updateScrollSizes` skips non-scroll widgets.
    private var scrollViewIds: Set<Int> = []
    private let scrolls = ScrollTracker()
    private let motion = LayerMotion()
    private lazy var pointer: MacPointer = {
        let pointer = MacPointer(node: { [weak self] in self?.node($0) })
        pointer.onEvent = { [weak self] id, kind, payload in self?.event(id, kind, payload) }

        return pointer
    }()
    /// Removed widgets still on screen while they animate out, after the children the renderer places.
    private let exits = ExitingViews<NSView>(
        superview: { $0.superview }, layer: { $0.layer }, remove: { $0.removeFromSuperview() })
    private var applying = false
    /// The widget this transaction asks to focus once, through `Element::focus_on`.
    private var focusTarget: Int?
    /// The text field being edited, which has reported focus and not yet blur.
    private var editing: Int?
    /// The latest rendered root node, used as keyboard fallback when no widget is focused.
    private var root: Int?
    /// The DevTools highlight and picking, in apps `leptoskit dev` reports to a hub.
    private(set) var devtools: DevtoolsOverlay?
    var onEvent: ((Int, UInt32, String) -> Void)?
    /// Offers a key press to the app, which says whether it took it.
    var onKey: ((Int, String) -> Bool)?
    init(view: NSView, devtools link: DevtoolsLink? = DevtoolsLink.live()) {
        self.view = view
        super.init()

        guard let link else { return }
        let overlay = DevtoolsOverlay(
            link: link, widget: { [weak self] in self?.widgets[$0] }, node: { [weak self] in self?.node($0) })
        overlay.attach(to: view)
        devtools = overlay
    }
    func close() {
        devtools?.close()
        devtools = nil

        for widget in widgets.values {
            (widget as? MacOverlayView)?.hide()
            (widget as? NSImageView)?.image = nil
            (widget as? NativeScene3dView)?.close()
            (widget as? NativeVideoView)?.close()
            (widget as? NativeCameraView)?.close()
            (widget as? NativeMapView)?.close()
            (widget as? NativeLivePhotoView)?.close()
        }

        widgets.removeAll()
        properties.removeAll()
        childCounts.removeAll()
        parents.removeAll()
        overlayIds.removeAll()
        scrollViewIds.removeAll()
        scrolls.removeAll()
        motion.removeAll()
        pointer.removeAll()
        exits.removeAll()
        root = nil
    }

    func riveVisible(_ node: Int) -> Bool {
        guard let widget = widgets[node], widget.window != nil else { return false }
        var ancestor: NSView? = widget

        while let view = ancestor {
            if view.alphaValue <= 0 { return false }
            ancestor = view.superview
        }

        return !widget.isHiddenOrHasHiddenAncestor && !widget.visibleRect.isEmpty
    }

    func presentRive(_ node: Int, width: Int, height: Int, pixels: UnsafeBufferPointer<UInt8>) throws {
        guard let image = widgets[node] as? NSImageView else { throw PluginError.native }
        let upload = try nativeRiveImage(width: width, height: height, pixels: pixels)
        image.image = NSImage(cgImage: upload, size: NSSize(width: width, height: height))
    }

    /// Mutations precede root attachment and scroll sizing while native events are suppressed.
    func render(_ transaction: Transaction) throws {
        guard transaction.version == 1 else { throw PluginError.unavailable }
        applying = true
        defer {
            applying = false
            scrolls.transactionApplied { [weak self] id in self?.reportScroll(id) }
        }

        for change in transaction.mutations { try apply(change) }

        if let rootNode = transaction.root {
            root = rootNode
            if let widget = widgets[rootNode], widget.superview !== view {
                if let devtools {
                    view.addSubview(widget, positioned: .below, relativeTo: devtools)
                } else {
                    view.addSubview(widget)
                }
            }
        }

        motion.finish(layer: { self.widgets[$0]?.layer }, props: { self.properties[$0] })
        exits.start(motion)
        updateScrollSizes()
        scrollToTargets()
        applyAppearance()
        presentOverlays()
        refreshTabOrder()
        moveFocus()
    }

    /// AppKit works out where the Tab key goes as a window opens, and leaves out every view that comes later.
    /// Asked again, it does so at the next press.
    private func refreshTabOrder() {
        view.window?.recalculateKeyViewLoop()

        for id in overlayIds { (widgets[id] as? MacOverlayView)?.presentedWindow?.recalculateKeyViewLoop() }
    }

    /// Gives native controls the light or dark look the app chose for itself, whatever the Mac shows. It goes
    /// on the root widget and not on the window's view, which goes on telling the guest what the Mac shows.
    private func applyAppearance() {
        guard let root, let choice = properties[root]?.appearance, let widget = widgets[root] else { return }
        let name: NSAppearance.Name? = ["light": .aqua, "dark": .darkAqua][choice]

        if widget.appearance?.name != name { widget.appearance = name.flatMap(NSAppearance.init(named:)) }
    }

    /// Shows each open `Modal` and `Popover` and takes down each closed one, once the views they hold
    /// and hang from are in place. An overlay needs a window: until the modal's place in the tree, or
    /// the popover's anchor, is in one, it stays down.
    private func presentOverlays() {
        guard !overlayIds.isEmpty else { return }

        // Lowest id first, so an overlay inside another finds the outer one already on screen.
        for id in overlayIds.sorted() {
            guard let overlay = widgets[id] as? MacOverlayView, let state = properties[id]?.overlay else { continue }
            let anchor = state.open ? state.anchor.flatMap(named) : nil
            let target = state.open ? state.initialFocus.flatMap(named) : nil
            // The field above a list of suggestions, which is typed in while the list is open.
            let field = target.flatMap { $0.isDescendant(of: overlay.content) ? nil : $0 }
            overlay.content.leavesKeyboard = field != nil
            let selection = (field as? NSTextField)?.currentEditor()?.selectedRange

            overlay.look = root.flatMap { widgets[$0]?.appearance }

            guard overlay.present(open: state.open, anchor: anchor, placement: state.placement) else { continue }

            if properties[id]?.aria?.role == "tooltip" {
                // Nothing in a hint takes focus, so VoiceOver would not come to its words.
                MacWidgetAccessibility.say(overlay.content.spokenWords, .medium, for: overlay)
            }

            if let field {
                focusOutside(overlay, field, selection)
            } else if let target {
                focusInside(overlay, target)
            }
        }
    }

    /// The widget the app gave this `id`.
    private func named(_ name: String) -> NSView? {
        properties.first { $0.value.id == name }.flatMap { widgets[$0.key] }
    }

    /// Keeps the keyboard with a widget outside an overlay that has just been shown, or gives it to that
    /// widget, with the text in it selected as it was.
    private func focusOutside(_ overlay: MacOverlayView, _ widget: NSView, _ selection: NSRange?) {
        guard let window = widget.window else { return }
        overlay.leaveKeyboard(to: window)
        let field = widget as? NSTextField
        let target = widget.keyboardTarget

        guard field?.currentEditor() == nil, window.firstResponder !== target,
              window.makeFirstResponder(target) else { return }

        if let selection { field?.currentEditor()?.selectedRange = selection }
    }

    /// Moves keyboard focus to the widget named by `initial_focus` inside an overlay that has just been
    /// shown. Without a name, AppKit picks what its window focuses first.
    private func focusInside(_ overlay: MacOverlayView, _ widget: NSView) {
        let target = widget.keyboardTarget

        guard target.acceptsFirstResponder, let window = overlay.presentedWindow else { return }
        // A popover's window takes keys only when asked: until then they go to the window behind it.
        window.makeKey()
        window.makeFirstResponder(target)
    }

    /// A hidden place holder in the tree whose content AppKit shows as a sheet or a popover.
    private func overlay(_ presentation: MacOverlayView.Presentation, _ id: Int) -> MacOverlayView {
        let overlay = MacOverlayView(presentation)
        overlay.onDismiss = { [weak self] in self?.event(id, Self.dismiss) }
        overlay.onWindowChange = { [weak self] in
            guard let self, !self.applying else { return }
            self.applying = true
            defer { self.applying = false }
            self.presentOverlays()
        }

        return overlay
    }

    private func typedText(in widget: NSView) -> String? {
        (widget as? NSTextField)?.stringValue ?? (widget as? MacTextArea)?.text.string
    }

    /// The view a widget's style goes on: an overlay's is what it shows, not its place in the tree.
    private func style(_ props: WidgetProps, on widget: NSView) throws {
        guard let overlay = widget as? MacOverlayView else {
            try MacWidgetStyle.apply(props, to: widget)

            return
        }
        try MacWidgetStyle.apply(props, to: overlay.content)
        overlay.styled()
    }

    /// Carries out a one-shot focus request by making the widget the window's
    /// first responder. macOS gives buttons and toggles key focus only while
    /// Keyboard Navigation is on, and never gives it to containers, so those
    /// requests leave focus where it was. A text has it until the person moves
    /// on, such as the heading of a page they came to.
    private func moveFocus() {
        defer { focusTarget = nil }
        guard let id = focusTarget, let widget = widgets[id] else { return }
        let target = widget.keyboardTarget

        if let text = widget as? TextLabel { return text.visit() }

        // Focusing a field again would select its text, which the next key would replace.
        guard target.acceptsFirstResponder, (widget as? NSTextField)?.currentEditor() == nil else { return }
        target.window?.makeFirstResponder(target)
    }

    /// Scrolls each view whose target changed, once its document is sized.
    private func scrollToTargets() {
        for (id, target) in scrolls.takeChanged() { (widgets[id] as? MacScrollView)?.scroll(to: target) }
    }

    private func scrolled(_ id: Int) {
        if applying { scrolls.movedWhileApplying(id) } else { reportScroll(id) }
    }

    private func reportScroll(_ id: Int) {
        guard let scroll = widgets[id] as? NSScrollView else { return }
        event(id, ScrollTracker.event, ScrollTracker.payload(scroll.contentView.bounds.origin))
    }

    private func updateScrollSizes() {
        guard !scrollViewIds.isEmpty else { return }

        // A text area is a scroll view too, and sizes its own text.
        for id in scrollViewIds {
            guard let scroll = widgets[id] as? MacScrollView, let document = scroll.documentView else { continue }

            scroll.fit(document.subviews.reduce(.zero) { size, child in
                guard !exits.contains(child) else { return size }

                return CGSize(
                    width: max(size.width, child.frame.maxX),
                    height: max(size.height, child.frame.maxY)
                )
            })
        }
    }

    private func create(_ item: Change.Widget) throws {
        let widget: NSView
        switch item.kind {
        case "view", "View", "form", "Form", "hidden_input", "HiddenInput",
            "file_input", "FileInput":
            widget = FlippedView()
        case "modal", "Modal": widget = overlay(.sheet, item.id)
        case "popover", "Popover": widget = overlay(.popover, item.id)
        case "text", "text_run", "Text", "TextRun", "rich_text", "RichText": widget = TextLabel()
        case "button", "Button":
            let button = PressButton(title: "", target: self, action: #selector(pressed(_:)))
            button.bezelStyle = .rounded
            button.onHold = { [weak self] held in self?.event(item.id, held ? Self.pressIn : Self.pressOut) }
            widget = button
        case "pressable", "Pressable":
            let press = PressView()
            press.onHold = { [weak self] held in self?.event(item.id, held ? Self.pressIn : Self.pressOut) }
            press.onActivate = { [weak self] in self?.event(item.id, 0) }
            press.onFocus = { [weak self] focused in self?.focusChanged(item.id, focused) }
            let click = NSClickGestureRecognizer(target: self, action: #selector(clicked(_:)))
            click.delegate = pointer
            press.addGestureRecognizer(click)
            widget = press
        case "text_input", "TextInput", "password_input", "PasswordInput", "number_input", "NumberInput":
            let secure = ["password_input", "PasswordInput"].contains(item.kind)
            let report: () -> Void = { [weak self] in self?.focused(item.id) }
            if secure {
                let field = MacSecureTextField()
                field.onFocus = report
                widget = editable(field)
            } else {
                let field = MacTextField()
                field.onFocus = report
                widget = editable(field)
            }
        case "text_area", "TextArea":
            let area = MacTextArea()
            area.onChange = { [weak self, weak area] value in
                guard let self, let area else { return }
                self.event(item.id, 1, value)
                if let expected = self.properties[item.id]?.value { area.text.replaceText(with: expected) }
            }
            area.onFocus = { [weak self] focused in self?.focusChanged(item.id, focused) }
            widget = area
        case "scroll_view", "ScrollView":
            let scroll = MacScrollView()
            scroll.onScroll = { [weak self] in self?.scrolled(item.id) }
            scroll.contentView.postsBoundsChangedNotifications = true
            scroll.documentView = FlippedView()
            scroll.showBars(horizontal: true)
            scroll.drawsBackground = false
            widget = scroll
        case "image", "Image": widget = NSImageView()
        case "vector", "Vector": widget = MacVectorView()
        case "rive", "Rive": widget = NativeRiveImageView()
        case "scene3d", "Scene3d": widget = NativeScene3dView()
        case "video", "Video": widget = NativeVideoView()
        case "camera", "Camera": widget = NativeCameraView()
        case "map", "Map": widget = NativeMapView()
        case "live_photo", "LivePhoto": widget = NativeLivePhotoView()
        // A canvist editor or 2D canvas has no dedicated AppKit surface host yet: an empty view holds its place.
        case "canvist_editor", "CanvistEditor", "canvas", "Canvas": widget = FlippedView()
        default: widget = try makeControl(item)
        }
        (widget as? NativeScene3dView)?.show(scene: item.props.scene3d)
        (widget as? NativeVideoView)?.show(player: item.props.video)
        (widget as? NativeCameraView)?.show(session: item.props.camera)
        (widget as? NativeMapView)?.show(session: item.props.map)
        (widget as? NativeLivePhotoView)?.show(session: item.props.livePhoto)
        widget.identifier = NSUserInterfaceItemIdentifier(String(item.id))
        widgets[item.id] = widget
        if widget is MacOverlayView { overlayIds.insert(item.id) }
        if widget is MacScrollView { scrollViewIds.insert(item.id) }
        if item.props.focusRequest != nil { focusTarget = item.id }
        properties[item.id] = item.props
        try style(item.props, on: widget)
        pointer.apply(item.props, to: widget, item.id)
        scrolls.receive(item.props.scrollOffset, for: item.id)

        motion.created(item.id, item.props)
    }

    /// Sends the field's edits, submission, focus and blur to the guest.
    private func editable(_ field: NSTextField) -> NSTextField {
        field.delegate = self
        field.target = self
        field.action = #selector(submitted(_:))

        return field
    }

    private func apply(_ change: Change) throws {
        if let item = change.create { try create(item) }

        if let item = change.updateProps, let widget = widgets[item.id] {
            if let layer = widget.layer { motion.willChange(item.id, layer, from: properties[item.id], to: item.props) }
            if item.props.focusRequest != nil { focusTarget = item.id }
            // A field without a value keeps what the person typed, whatever else changes.
            let keepsText = item.props.value == nil && properties[item.id]?.value == nil
            properties[item.id] = item.props
            var shown = item.props
            if keepsText { shown.value = typedText(in: widget) }
            try style(shown, on: widget)
            pointer.apply(item.props, to: widget, item.id)
            scrolls.receive(item.props.scrollOffset, for: item.id)
            (widget as? NativeScene3dView)?.show(scene: item.props.scene3d)
            (widget as? NativeVideoView)?.show(player: item.props.video)
            (widget as? NativeCameraView)?.show(session: item.props.camera)
            (widget as? NativeMapView)?.show(session: item.props.map)
            (widget as? NativeLivePhotoView)?.show(session: item.props.livePhoto)
        }

        if let item = change.updateLayout, let widget = widgets[item.id] {
            if let layer = widget.layer {
                motion.willChange(item.id, layer, from: properties[item.id], to: properties[item.id])
            }

            // AppKit places an overlay, so its frame says only how large it is.
            if let overlay = widget as? MacOverlayView {
                overlay.resize(CGSize(width: item.width, height: item.height))
            } else {
                MacPasswordPlace.of(widget).frame = CGRect(
                    x: item.offsetX, y: item.offsetY, width: item.width, height: item.height
                )
                if let layer = widget.layer { MacWidgetStyle.relayoutEdgeBorders(on: layer) }
            }
            MacWidgetStyle.fitCorners(
                of: (widget as? MacOverlayView)?.content ?? widget, to: properties[item.id]?.cornerRadius)
        }

        applyTree(change)
    }

    private func applyTree(_ change: Change) {
        if let edge = change.insertChild { insertChild(edge) }

        if let edge = change.removeChild, let child = widgets[edge.child] { remove(child, edge.child) }

        if let item = change.delete {
            scrolls.forget(item.id)
            pointer.forget(item.id, widgets[item.id])
            properties[item.id] = nil
            overlayIds.remove(item.id)
            scrollViewIds.remove(item.id)
            childCounts.removeValue(forKey: item.id)
            if focusTarget == item.id { focusTarget = nil }
            if editing == item.id { editing = nil }
            motion.forget(item.id)

            // A view animating out, or inside one, goes when its animation ends.
            if let widget = widgets.removeValue(forKey: item.id), !exits.holds(widget) {
                detach(widget, childId: item.id)
                exits.drop(in: widget)
            } else {
                releaseParent(childId: item.id)
            }
        }
    }

    /// Decrements the tracked child count of `childId`'s former parent, if any.
    private func releaseParent(childId: Int) {
        if let parentId = parents.removeValue(forKey: childId),
           let count = childCounts[parentId], count > 0 {
            childCounts[parentId] = count - 1
        }
    }

    /// Removes a widget from its parent; one with an exiting animation moves after its former siblings,
    /// where it stays until the animation, started after the transaction, ends.
    private func remove(_ child: NSView, _ id: Int) {
        let props = properties[id]
        let place = MacPasswordPlace.of(child)

        guard props?.animation?.exiting != nil, child.window != nil, let parent = place.superview,
              !exits.contains(place), !(child is MacOverlayView)
        else {
            detach(child, childId: id)

            return
        }
        releaseParent(childId: id)
        place.removeFromSuperview()
        parent.addSubview(place)
        exits.keep(place, props)
    }

    /// Takes a widget off screen, cancelling its exit if it was animating out.
    private func detach(_ child: NSView, childId: Int) {
        let place = MacPasswordPlace.of(child)
        _ = exits.release(place)
        releaseParent(childId: childId)
        // An overlay off the tree has no window to show on. One that is only moving shows again when
        // the transaction ends.
        (child as? MacOverlayView)?.hide()
        place.removeFromSuperview()
        (place as? MacPasswordPlace)?.empty()
    }

    private func insertChild(_ edge: Change.Edge) {
        if let parent = widgets[edge.parent], let child = widgets[edge.child] {
            let container = (parent as? NSScrollView)?.documentView ?? (parent as? MacOverlayView)?.content ?? parent
            detach(child, childId: edge.child)
            let place = child is MacSecureTextField ? MacPasswordPlace(for: child) : child
            let count = childCounts[edge.parent, default: 0]
            let index = min(edge.index ?? count, count)

            if index == count && exits.isEmpty {
                container.addSubview(place)
            } else {
                let subviews = container.subviews
                let sibling = index < subviews.count ? subviews[index] : nil
                container.addSubview(
                    place, positioned: sibling == nil ? .above : .below, relativeTo: sibling
                )
            }
            parents[edge.child] = edge.parent
            childCounts[edge.parent] = count + 1
        }
    }

    func node(_ widget: NSView) -> Int? {
        widget.identifier.flatMap { Int($0.rawValue) }.flatMap { widgets[$0] === widget ? $0 : nil }
    }

    @objc private func pressed(_ sender: NSButton) {
        if let id = node(sender) { event(id, 0) }
    }

    @objc private func clicked(_ sender: NSClickGestureRecognizer) {
        if let view = sender.view, let id = node(view) { event(id, 0) }
    }

    @objc private func submitted(_ sender: NSTextField) {
        if let id = node(sender) { event(id, 2, sender.stringValue) }
    }

    func controlTextDidChange(_ notification: Notification) {
        if let field = notification.object as? NSTextField, let id = node(field) {
            var value = field.stringValue
            // The field accepts more characters than the app allows, so
            // truncate to `maxLength` before the proposal leaves.
            if let max = properties[id]?.maxLength, value.count > max {
                value = String(value.prefix(max))
                field.replaceText(with: value)
            }

            event(id, 1, value)

            if let expected = properties[id]?.value { field.replaceText(with: expected) }
        }
    }

    func controlTextDidBeginEditing(_ notification: Notification) {
        if let field = notification.object as? NSTextField, let id = node(field) {
            // The field editor exists from here through end editing; this is
            // where its correction and continuous spell checking follow
            // `autocorrect`.
            if properties[id]?.autocorrect == false, let editor = field.currentEditor() as? NSTextView {
                editor.isAutomaticSpellingCorrectionEnabled = false
                editor.isContinuousSpellCheckingEnabled = false
            }

            focused(id)
        }
    }

    func controlTextDidEndEditing(_ notification: Notification) {
        if let field = notification.object as? NSTextField, let id = node(field) {
            if editing == id { editing = nil }
            focusChanged(id, false)
        }
    }

    /// Reports focus once per editing session: when the field gains focus,
    /// not again when the first keystroke begins editing.
    private func focused(_ id: Int) {
        guard editing != id else { return }
        editing = id
        focusChanged(id, true)
    }

    /// Reports that a widget gained or lost focus. The app moves focus while a transaction is applied, and
    /// hears of that on the next turn, so the guest is never re-entered.
    private func focusChanged(_ id: Int, _ focused: Bool) {
        let kind = focused ? Self.focus : Self.blur

        if applying { Task { [weak self] in self?.event(id, kind) } } else { event(id, kind) }
    }

    func event(_ node: Int, _ kind: UInt32, _ text: String = "") {
        guard !applying, properties[node]?.enabled != false, widgets[node] != nil else { return }
        onEvent?(node, kind, text)
    }

    /// Offers a key press to the app before the view with focus acts on it. Returns whether the app took it.
    ///
    /// Keys reach the window this app is in, and its sheets and popovers. While a text field composes a
    /// character, as for an accent or in Chinese, the keys belong to the input method.
    func handleKeyDown(_ keyEvent: NSEvent) -> Bool {
        guard !applying, let window = keyEvent.window,
              (window.firstResponder as? NSTextView)?.hasMarkedText() != true,
              let target = keyTarget(in: window), let name = Self.keyName(for: keyEvent),
              properties[target]?.enabled != false, widgets[target] != nil else { return false }
        let flags = keyEvent.modifierFlags
        let payload: [String: Any] = [
            "key": name,
            "ctrl": flags.contains(.control),
            "alt": flags.contains(.option),
            "shift": flags.contains(.shift),
            "meta": flags.contains(.command)
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let press = String(data: data, encoding: .utf8) else { return false }

        return onKey?(target, press) ?? false
    }

    /// The widget a key in `window` goes to: the one with focus, or else the last overlay open there, or
    /// the app's root. None when the window is not one of the app's.
    private func keyTarget(in window: NSWindow) -> Int? {
        let shown = overlayIds.filter { id in
            guard let overlay = widgets[id] as? MacOverlayView, overlay.isShown else { return false }

            return overlay.presentedWindow === window || window === view.window
        }.max()

        guard window === view.window || shown != nil else { return nil }
        var cursor = window.firstResponder as? NSView

        while let current = cursor {
            if let id = node(current) { return id }
            cursor = current.superview
        }

        return shown ?? root
    }

    /// The name of the key as a browser gives it, or nil for one without a name, such as an accent that
    /// waits for its letter.
    private static func keyName(for keyEvent: NSEvent) -> String? {
        switch keyEvent.keyCode {
        case 36, 76: return "Enter"
        case 53: return "Escape"
        case 48: return "Tab"
        case 51: return "Backspace"
        case 117: return "Delete"
        case 126: return "ArrowUp"
        case 125: return "ArrowDown"
        case 123: return "ArrowLeft"
        case 124: return "ArrowRight"
        case 115: return "Home"
        case 119: return "End"
        case 116: return "PageUp"
        case 121: return "PageDown"
        case 49: return " "
        default: return characterName(for: keyEvent)
        }
    }

    /// The character the key types, or the one on it when it is held with Command or Control. AppKit gives
    /// keys without a character one from a private range, where F1 is the first function key.
    private static func characterName(for keyEvent: NSEvent) -> String? {
        let isChord = !keyEvent.modifierFlags.isDisjoint(with: [.command, .control])

        guard let typed = isChord ? keyEvent.charactersIgnoringModifiers : keyEvent.characters,
              let scalar = typed.unicodeScalars.first else { return nil }
        let functionKeys = UInt32(NSF1FunctionKey)...UInt32(NSF12FunctionKey)

        if functionKeys.contains(scalar.value) { return "F\(scalar.value - functionKeys.lowerBound + 1)" }

        return (0xF700...0xF8FF).contains(scalar.value) ? nil : typed
    }
}

/// Resolves AppKit properties at the rendering boundary.
@MainActor
enum MacWidgetStyle {
    private static let defaultFontSize: CGFloat = 14
    private static let greenShift: UInt32 = 16
    private static let blueShift: UInt32 = 8
    private static let borderNames = ["lk.border.t", "lk.border.r", "lk.border.b", "lk.border.l"]

    static func apply(_ props: WidgetProps, to widget: NSView) throws {
        let named = widget.keyboardTarget
        named.setAccessibilityLabel(props.accessibilityLabel)
        named.setAccessibilityIdentifier(props.accessibilityLabel)
        if let direction = props.direction {
            widget.userInterfaceLayoutDirection = direction == "Rtl" ? .rightToLeft : .leftToRight
        }
        widget.wantsLayer = true
        applyLayer(props, to: widget)
        widget.isHidden = props.hidden ?? false
        widget.alphaValue = props.opacity ?? 1
        applyText(props, to: widget)
        MacControlStyle.apply(props, to: widget)

        if let press = widget as? PressView {
            applyPress(props, to: press)
        }
        MacWidgetAccessibility.apply(props, to: widget)

        if let image = widget as? NativeRiveImageView {
            image.imageScaling = .scaleProportionallyUpOrDown
            image.setAccessibilityElement(props.aria?.ariaHidden != true)
        } else if let image = widget as? NSImageView { try applyImage(props.source, to: image) }

        if let vector = widget as? MacVectorView { vector.apply(props) }
    }

    private static func applyLayer(_ props: WidgetProps, to widget: NSView) {
        let layer = widget.layer
        layer?.backgroundColor = props.background.map(color)?.cgColor
        fitCorners(of: widget, to: props.cornerRadius)
        applyBorder(props, to: widget)
        layer?.masksToBounds = (props.clip ?? false) || (props.cornerRadius ?? 0) > 0
    }

    /// Rounds the widget's corners, scaled down to fit it as CSS does: `rounded-full` asks for 9999
    /// points, and a layer whose radius exceeds half its size draws nothing once it clips.
    static func fitCorners(of widget: NSView, to requested: CGFloat?) {
        let size = widget.bounds.size
        widget.layer?.cornerRadius = max(0, min(requested ?? 0, size.width / 2, size.height / 2))
    }

    private static func applyBorder(_ props: WidgetProps, to widget: NSView) {
        guard let layer = widget.layer else { return }
        let borderColor = props.borderColor.map(color)?.cgColor

        if let widths = props.borderWidths, !widths.isUniform {
            layer.borderWidth = 0
            updateEdgeBorders(
                on: layer, edges: [widths.top, widths.right, widths.bottom, widths.left], color: borderColor)
            return
        }

        layer.sublayers?.filter { $0.name.map(borderNames.contains) == true }.forEach { $0.removeFromSuperlayer() }
        layer.borderWidth = props.borderWidths?.top ?? props.borderWidth ?? 0
        layer.borderColor = borderColor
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

    static func relayoutEdgeBorders(on layer: CALayer) {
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

    private static func applyImage(_ source: String?, to image: NSImageView) throws {
        image.imageScaling = .scaleProportionallyUpOrDown

        image.image = try source.flatMap(shownImage)
    }

    /// A debug build stops on a picture it cannot show; a release build logs it and shows nothing.
    private static func shownImage(_ source: String) throws -> NSImage? {
        #if DEBUG
        return try loadImage(source)
        #else
        do {
            return try loadImage(source)
        } catch let failure as NativeAppError {
            NativeLog.error(NativeLog.render, failure.message)
            return nil
        }
        #endif
    }

    /// The picture an `asset://` path, a `file://` URL, or a file's own path names.
    private static func loadImage(_ source: String) throws -> NSImage {
        if let asset = try assetURL(source) {
            guard let loaded = NSImage(contentsOf: asset) else {
                throw NativeAppError(
                    message: "Image \(source) is not in the app bundle, or is not a PNG, JPEG, or WebP "
                        + "(looked at \(asset.path))")
            }

            return loaded
        }

        let file = source.hasPrefix("/") ? URL(fileURLWithPath: source) : URL(string: source)

        guard let file, file.isFileURL, let loaded = NSImage(contentsOf: file) else {
            throw NativeAppError(message: "Image \(source) is not a picture in a local file")
        }

        return loaded
    }

    /// `asset://<path>`: a file in the app's `assets/` folder, which `leptoskit build` copies into
    /// `Contents/Resources/assets`. macOS 11 and later decode PNG, JPEG, and WebP.
    private static func assetURL(_ source: String) throws -> URL? {
        let scheme = "asset://"
        guard source.hasPrefix(scheme) else { return nil }
        let path = String(source.dropFirst(scheme.count))
        let segments = path.split(separator: "/", omittingEmptySubsequences: false)

        guard !path.isEmpty, !path.contains("\\"), !path.contains("\0"),
              segments.allSatisfy({ $0 != "" && $0 != "." && $0 != ".." }) else {
            throw NativeAppError(message: "\(source) is not an asset path inside the app's assets folder")
        }
        guard let resources = Bundle.main.resourceURL else {
            throw NativeAppError(message: "The app bundle has no resources for \(source)")
        }

        return resources.appendingPathComponent("assets").appendingPathComponent(path)
    }

    /// The font every text view draws in: the declared face its family,
    /// weight, and style choose, as layout measured it, else the system font.
    private static func font(_ props: WidgetProps) -> NSFont {
        resolveFont(
            size: props.fontSize ?? defaultFontSize,
            family: props.fontFamily?.declared,
            weightName: props.fontWeight,
            italic: props.italic ?? false)
    }

    private static func resolveFont(
        size: CGFloat, family: UInt32?, weightName: String?, italic: Bool
    ) -> NSFont {
        if let declared = NativeFonts.font(
            family: family, weight: weightName, italic: italic, size: size
        ) {
            return declared as NSFont
        }

        let weight: NSFont.Weight = switch weightName {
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

        let base = NSFont.systemFont(ofSize: size, weight: weight)

        return italic ? NSFontManager.shared.convert(base, toHaveTrait: .italicFontMask) : base
    }

    private static func alignment(_ props: WidgetProps) -> NSTextAlignment {
        switch props.textAlign {
        case "center": .center
        case "end": props.isRtl ? .left : .right
        case "start": props.isRtl ? .right : .left
        default: props.isRtl ? .right : .natural
        }
    }

    private static func applyText(_ props: WidgetProps, to widget: NSView) {
        if let button = widget as? NSButton, !(button is MacSelectButton) {
            applyButton(props, to: button)
            button.suitFill(to: props.color)
        }

        if let field = widget as? NSTextField {
            applyField(props, to: field)
            field.suitFill(to: props.color)
        }

        if let area = widget as? MacTextArea {
            area.suitFill(to: props.color)
            area.apply(
                props, font: font(props), color: props.color.map(color) ?? .labelColor,
                placeholder: placeholderColor(props), alignment: alignment(props))
        }

        if let label = widget as? TextLabel {
            let font = font(props)
            let size = props.fontSize ?? defaultFontSize
            let family = props.fontFamily?.declared
            label.update(
                text: props.text ?? "", font: font,
                color: props.color.map(color) ?? .labelColor, alignment: alignment(props),
                lineHeight: props.lineHeight?.points(fontSize: font.pointSize),
                insets: props.contentInsets ?? .zero,
                spans: props.spans,
                spanFont: { span in
                    resolveFont(
                        size: size, family: family,
                        weightName: span.fontWeight ?? props.fontWeight,
                        italic: span.italic ?? props.italic ?? false)
                },
                spanColor: { color($0) }
            )
        }
    }

    private static func applyPress(_ props: WidgetProps, to press: PressView) {
        press.isMenuItem = props.aria?.role?.hasPrefix("menuitem") == true
        press.isEnabled = props.enabled ?? true
        press.focusRingType = props.drawsOwnFocus ? .none : .default
        press.noteFocusRingMaskChanged()
    }

    private static func applyButton(_ props: WidgetProps, to button: NSButton) {
        button.title = props.text ?? ""
        button.font = font(props)
        button.contentTintColor = props.color.map(color)
        button.isEnabled = props.enabled ?? true
        button.isBordered = !props.isCustomDrawn
        button.focusRingType = props.drawsOwnFocus ? .none : .default

        // AppKit tints the title of a borderless button only.
        if let color = button.contentTintColor, button.isBordered, button.isEnabled {
            let title = NSMutableAttributedString(attributedString: button.attributedTitle)
            title.addAttribute(.foregroundColor, value: color, range: NSRange(location: 0, length: title.length))
            button.attributedTitle = title
        }
    }

    private static func applyField(_ props: WidgetProps, to field: NSTextField) {
        // Every `NSTextField` here is an input; labels are `TextLabel`s. Read
        // the value whether or not the field is read-only, since `isEditable`
        // is turned off below for a read-only one.
        let value = props.value ?? props.text ?? ""

        field.replaceText(with: value)
        field.contentType = contentType(props.textContent)
        field.font = font(props)
        (field.cell as? MacFieldCell)?.insets = props.contentInsets
        field.textColor = props.color.map(color) ?? .labelColor
        field.alignment = alignment(props)
        applyPlaceholder(props, to: field)
        field.isEnabled = props.enabled ?? true
        // A field the app paints draws none of its own chrome: no bezel, no
        // fill and no border inside the app's frame, as `MacTextArea` does.
        let custom = props.isCustomDrawn
        // Clearing the border also clears the bezel, so the bezel comes second.
        field.isBordered = false
        field.isBezeled = !custom
        field.drawsBackground = !custom
        // The app draws the focus indicator, so AppKit draws no ring.
        field.focusRingType = props.drawsOwnFocus ? .none : .default
        // A read-only field refuses edits but stays selectable and copyable.
        field.isEditable = props.readOnly != true
        field.isSelectable = true
    }

    /// How strongly a placeholder shows its field's text color, as in `leptoskit_appkit`.
    private static let placeholderOpacity: CGFloat = 0.45

    /// The field's own text color, faded, so it reads on any background the app paints. Without a text
    /// color it is the system's secondary label color, which adapts to the appearance as the text does.
    private static func placeholderColor(_ props: WidgetProps) -> NSColor {
        guard let text = props.color.map(color) else { return .secondaryLabelColor }

        return text.withAlphaComponent(placeholderOpacity * text.alphaComponent)
    }

    private static func applyPlaceholder(_ props: WidgetProps, to field: NSTextField) {
        guard let placeholder = props.placeholder else {
            field.placeholderAttributedString = nil

            return
        }

        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = alignment(props)
        paragraph.lineBreakMode = .byTruncatingTail
        field.placeholderAttributedString = NSAttributedString(string: placeholder, attributes: [
            .font: font(props), .foregroundColor: placeholderColor(props), .paragraphStyle: paragraph
        ])
    }

    private static func contentType(_ content: TextContent?) -> NSTextContentType? {
        switch content {
        case .username: .username
        case .email: .emailAddress
        case .currentPassword: .password
        case .newPassword: .newPassword
        case nil: nil
        }
    }

    private static func color(_ rgba: UInt32) -> NSColor {
        NSColor(
            red: CGFloat((rgba >> 24) & 255) / 255,
            green: CGFloat((rgba >> greenShift) & 255) / 255,
            blue: CGFloat((rgba >> blueShift) & 255) / 255,
            alpha: CGFloat(rgba & 255) / 255
        )
    }
}
