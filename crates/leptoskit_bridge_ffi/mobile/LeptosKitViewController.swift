import CLeptosKitBridge
import LeptosKitBridge
import UIKit

// WidgetStyle shares the controller's runtime diagnostic.
typealias RuntimeFailure = NativeAppError

/// Owns the platform view while the shared runtime owns native admission and teardown.
@MainActor
public final class LeptosKitViewController: UIViewController, UITextFieldDelegate {
    private var runtime: NativeGuestRuntime?
    private var renderer: MobileWidgetRenderer?
    private var riveAnimator: NativeRiveAnimator?
    private static let errorInset = CGSize(width: 20, height: 40)
    public var onReady: (() -> Void)?
    public var onFailure: ((Error) -> Void)?
    /// Called when ``canvasColor`` changes.
    public var onCanvasColorChange: (() -> Void)?
    /// The guest root's opaque background, which a host paints behind the safe areas.
    public var canvasColor: UIColor? { renderer?.canvas }
    /// Status bar content that contrasts with ``canvasColor``.
    public var canvasStatusBarStyle: UIStatusBarStyle {
        guard let canvas = canvasColor else { return .default }
        var red: CGFloat = 0, green: CGFloat = 0, blue: CGFloat = 0
        canvas.getRed(&red, green: &green, blue: &blue, alpha: nil)
        let luminance = 0.2126 * red + 0.7152 * green + 0.0722 * blue

        return luminance > 0.5 ? .darkContent : .lightContent
    }

    public init(
        wasm: Data,
        register: (OpaquePointer, NativeDispatcher, NativePluginContext) throws -> Void
    ) throws {
        super.init(nibName: nil, bundle: nil)
        runtime = try NativeGuestRuntime(wasm: wasm, identifier: nil, owner: self, register: register)
        runtime?.onTransaction = { [weak self] bytes in try self?.renderer?.render(try Transaction(binary: bytes)) }
        runtime?.onSettled = { [weak self] in self?.renderer?.settleEdits() }
        runtime?.onRiveFrame = { [weak self] node, width, height, pixels in
            try self?.renderer?.presentRive(node, width: width, height: height, pixels: pixels)
        }
        runtime?.onRive = { [weak self] scenes in

            if scenes { self?.riveAnimator?.requestFrame() } else { self?.riveAnimator?.stop() }
        }
        runtime?.onFailure = { [weak self] error in self?.fail(error) }
    }

    required init?(coder: NSCoder) { nil }
    isolated deinit { close() }

    public override var supportedInterfaceOrientations: UIInterfaceOrientationMask {
        runtime?.pluginContext.orientationMask ?? super.supportedInterfaceOrientations
    }

    public override func loadView() {
        view = MobilePageView()
        view.backgroundColor = .systemBackground
        let renderer = MobileWidgetRenderer(view: view)
        renderer.answersLater = true
        renderer.onEvent = { [weak self] node, kind, text in self?.runtime?.event(node, kind, text) }
        renderer.onKey = { [weak self] node, press, typing in
            self?.runtime?.key(node, press, typing: typing) ?? false
        }
        renderer.onReady = { [weak self] in self?.onReady?() }
        renderer.onCanvasChange = { [weak self] in self?.onCanvasColorChange?() }
        self.renderer = renderer
        let animator = NativeRiveAnimator(view: view)

        animator.sink = renderer
        animator.hasScenes = { [weak runtime = self.runtime] in runtime?.hasRive == true }
        // The guest thread advances the scenes; their frames come back through onRiveFrame.
        animator.tick = { [weak runtime = self.runtime, weak renderer] elapsed, scale, flags, _ in
            try runtime?.riveTick(
                elapsed, scale: scale, flags: flags, visible: renderer?.visibleRiveNodes() ?? []) ?? false
        }
        animator.onFailure = { [weak self] error in self?.fail(error) }
        renderer.onRiveViewportChange = { [weak animator] in animator?.requestFrame() }
        riveAnimator = animator
    }

    public override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        riveAnimator?.setPresented(true)
    }

    public override func viewWillDisappear(_ animated: Bool) {
        riveAnimator?.setPresented(false)
        super.viewWillDisappear(animated)
    }

    public override func viewDidLoad() {
        super.viewDidLoad()
        // A light or dark switch, or another text size or weight, lays the guest out again, which passes it on.
        let traits: [UITrait] = [
            UITraitUserInterfaceStyle.self, UITraitPreferredContentSizeCategory.self, UITraitLegibilityWeight.self
        ]
        registerForTraitChanges(traits) { (controller: Self, _) in
            controller.view.setNeedsLayout()
        }
    }

    /// How much larger than usual the person wants body text, under Text Size and Larger Text in Settings.
    private var textScale: CGFloat {
        let body: CGFloat = 17

        return UIFontMetrics(forTextStyle: .body).scaledValue(for: body, compatibleWith: traitCollection) / body
    }

    public override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        do {
            try runtime?.layout(
                size: view.bounds.size, dark: traitCollection.userInterfaceStyle == .dark, textScale: textScale,
                boldText: traitCollection.legibilityWeight == .bold)
        } catch { fail(error) }
    }

    public func close() {
        riveAnimator?.close()
        onReady = nil
        onFailure = nil
        onCanvasColorChange = nil
        runtime?.close()
        renderer?.close()
    }

    public func closeAndWait() async throws {
        close()
        try await runtime?.closeAndWait()
    }

    public func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        renderer?.textFieldShouldReturn(textField) ?? true
    }

    public func textFieldDidBeginEditing(_ textField: UITextField) {
        renderer?.textFieldDidBeginEditing(textField)
    }

    public func textFieldDidEndEditing(_ textField: UITextField) {
        renderer?.textFieldDidEndEditing(textField)
    }

    /// A press the app takes ends here, before UIKit types it or moves a cursor with it.
    public override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let left = renderer?.handlePresses(presses) ?? presses

        if !left.isEmpty { super.pressesBegan(left, with: event) }
    }

    private func fail(_ error: Error) {
        // Every build logs why the app stopped drawing, with its causes.
        NativeLog.error(NativeLog.bridge, "the app stopped", error)
        let callback = onFailure
        close()

        if let callback {
            callback(error)

            return
        }

        let label = UILabel()
        label.text = error.localizedDescription
        label.accessibilityIdentifier = "leptoskit-error"

        label.numberOfLines = 0
        label.translatesAutoresizingMaskIntoConstraints = false
        view.subviews.forEach { $0.removeFromSuperview() }
        view.addSubview(label)
        // Constraints, not a frame: a launch failure can arrive before layout.
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: Self.errorInset.width),
            label.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -Self.errorInset.width),
            label.topAnchor.constraint(equalTo: view.topAnchor, constant: Self.errorInset.height),
            label.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -Self.errorInset.height)
        ])
        // What VoiceOver was on is gone, so it goes to the message and says it.
        UIAccessibility.post(notification: .screenChanged, argument: label)
    }
}
