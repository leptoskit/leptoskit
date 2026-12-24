import AppKit

/// A scroll view reporting each move of its content. AppKit reflects every
/// change of the clip view's bounds here: scrolling, code, and animation.
///
/// It also shows the control that the keyboard comes to, which AppKit leaves out of sight.
final class MacScrollView: NSScrollView {
    /// What the bar beside the content takes from it: nothing while bars float over the content, as they do
    /// without a mouse unless the person wants them always shown.
    static var barWidth: CGFloat {
        guard NSScroller.preferredScrollerStyle == .legacy else { return 0 }

        return NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
    }

    var onScroll: (() -> Void)?
    private var reported: CGPoint?
    private var focus: NSKeyValueObservation?

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        focus = window?.observe(\.firstResponder) { [weak self] _, _ in
            MainActor.assumeIsolated { self?.revealFocus() }
        }
    }

    /// Scrolls the pages around the control with focus as little as it takes to show it and its focus ring.
    /// The innermost page does it for all of them, and a control the mouse presses stays under the pointer.
    private func revealFocus() {
        guard NSApplication.shared.currentEvent?.type != .leftMouseDown, let control = focusedControl,
              Self.around(control) === self else { return }
        var next: MacScrollView? = self

        while let page = next {
            if let document = page.documentView {
                document.scrollToVisible(control.convert(control.bounds, to: document).insetBy(dx: -4, dy: -4))
            }
            next = Self.around(page)
        }
    }

    /// What has focus as the person sees it: the field, and not the editor AppKit puts into it.
    private var focusedControl: NSView? {
        guard let text = window?.firstResponder as? NSTextView else { return window?.firstResponder as? NSView }

        return text.isFieldEditor ? text.delegate as? NSView : text.enclosingScrollView
    }

    private static func around(_ view: NSView) -> MacScrollView? {
        sequence(first: view, next: \.superview).dropFirst().lazy.compactMap { $0 as? MacScrollView }.first
    }

    /// Sizes the document to content that reaches this far, and to at least what is visible.
    func fit(_ content: CGSize) {
        guard let document = documentView else { return }

        var fitted: CGSize {
            CGSize(width: max(contentSize.width, content.width), height: max(contentSize.height, content.height))
        }

        guard document.frame.size != fitted else { return }

        // The bars that the content needs come up first. A document as wide as the view was without them would
        // bring up a second one below, only for the room that the first one takes.
        document.setFrameSize(content)
        reflectScrolledClipView(contentView)
        document.setFrameSize(fitted)
    }

    override func reflectScrolledClipView(_ clipView: NSClipView) {
        super.reflectScrolledClipView(clipView)
        guard clipView === contentView, reported != clipView.bounds.origin else { return }
        reported = clipView.bounds.origin
        onScroll?()
    }

    /// Scrolls to a target, kept inside the document, once the document is sized.
    func scroll(to target: ScrollOffset) {
        guard let document = documentView else { return }
        let visible = contentView.bounds.size
        let point = ScrollTracker.clamp(
            target, least: .zero,
            most: CGPoint(x: document.frame.width - visible.width, y: document.frame.height - visible.height))

        if target.animated == true {
            NSAnimationContext.runAnimationGroup { _ in contentView.animator().setBoundsOrigin(point) }
        } else {
            contentView.scroll(to: point)
            reflectScrolledClipView(contentView)
        }
    }
}

extension NSScrollView {
    /// Shows bars while there is something to scroll. They refuse the keyboard: while Keyboard Navigation is on,
    /// AppKit counts them among the controls that Tab goes to.
    func showBars(horizontal: Bool) {
        hasVerticalScroller = true
        hasHorizontalScroller = horizontal
        autohidesScrollers = true
        verticalScroller?.refusesFirstResponder = true
        horizontalScroller?.refusesFirstResponder = true
    }
}
