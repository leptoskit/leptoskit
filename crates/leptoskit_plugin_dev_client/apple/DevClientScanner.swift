#if os(iOS)
import AVFoundation
import LeptosKitBridge
import UIKit

/// Opens the camera over the app and reads one QR code.
@MainActor
final class DevClientScanner {
    private let context: NativePluginContext
    private var busy = false
    private var cancelled = false
    private var waiting: CheckedContinuation<String, any Error>?
    private var screen: ScannerController?

    init(context: NativePluginContext) { self.context = context }

    /// The text of the first code the camera sees. It asks for the camera the
    /// first time.
    func scan() async throws -> String {
        guard !busy else { throw PluginError.busy }

        // Asking for the camera takes the app out of the foreground for a
        // moment, so the owner has to be found before.
        let owner = try context.requirePresentationOwner()

        guard owner.presentedViewController == nil else { throw PluginError.busy }

        // The simulator has no camera.
        guard let camera = AVCaptureDevice.default(for: .video), Self.saysWhy() else {
            throw PluginError.unavailable
        }

        busy = true
        cancelled = false
        defer { busy = false }

        guard await AVCaptureDevice.requestAccess(for: .video) else { throw PluginError.permissionDenied }

        // The question can stay open for long.
        guard !cancelled, !Task.isCancelled else { throw PluginError.cancelled }

        return try await withTaskCancellationHandler {
            try await read(from: camera, over: owner)
        } onCancel: {
            Task { @MainActor [weak self] in self?.cancel() }
        }
    }

    /// Takes the camera away, and ends the scan that waits for it.
    func cancel() {
        cancelled = true
        screen?.dismiss(animated: false)
        finish(.failure(PluginError.cancelled))
    }

    /// iOS ends an app that asks for the camera without a reason in its
    /// `Info.plist`.
    private static func saysWhy() -> Bool {
        let reason = Bundle.main.object(forInfoDictionaryKey: "NSCameraUsageDescription") as? String

        return reason?.isEmpty == false
    }

    private func read(from camera: AVCaptureDevice, over owner: UIViewController) async throws -> String {
        let screen = try ScannerController(camera: camera) { [weak self] text in
            self?.screen?.dismiss(animated: true)
            self?.finish(text.map(Result.success) ?? .failure(PluginError.cancelled))
        }
        self.screen = screen

        return try await withCheckedThrowingContinuation { continuation in
            waiting = continuation
            owner.present(screen, animated: true)
        }
    }

    private func finish(_ result: Result<String, any Error>) {
        screen = nil
        waiting?.resume(with: result)
        waiting = nil
    }
}

/// The camera's picture, what to point it at, and a way out.
@MainActor
private final class ScannerController: UIViewController {
    private let session: AVCaptureSession
    private let preview: AVCaptureVideoPreviewLayer
    private let rotation: AVCaptureDevice.RotationCoordinator
    private var turns: NSKeyValueObservation?
    /// Called once, with the code's text, or nil when the person cancels.
    private var finish: ((String?) -> Void)?

    init(camera: AVCaptureDevice, finish: @escaping (String?) -> Void) throws {
        let session = AVCaptureSession()
        let input = try AVCaptureDeviceInput(device: camera)
        let codes = AVCaptureMetadataOutput()

        guard session.canAddInput(input), session.canAddOutput(codes) else { throw PluginError.unavailable }

        session.addInput(input)
        session.addOutput(codes)

        guard codes.availableMetadataObjectTypes.contains(.qr) else { throw PluginError.unavailable }

        codes.metadataObjectTypes = [.qr]
        let preview = AVCaptureVideoPreviewLayer(session: session)
        preview.videoGravity = .resizeAspectFill
        self.session = session
        self.preview = preview
        rotation = AVCaptureDevice.RotationCoordinator(device: camera, previewLayer: preview)
        self.finish = finish
        super.init(nibName: nil, bundle: nil)

        codes.setMetadataObjectsDelegate(self, queue: .main)
        modalPresentationStyle = .fullScreen
    }

    required init?(coder: NSCoder) { nil }

    override var preferredStatusBarStyle: UIStatusBarStyle { .lightContent }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        view.layer.addSublayer(preview)

        let hint = hint()
        let cancel = cancelButton()
        view.addSubview(hint)
        view.addSubview(cancel)

        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            hint.topAnchor.constraint(equalTo: safe.topAnchor, constant: 24),
            hint.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 24),
            hint.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -24),
            cancel.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -24),
            cancel.centerXAnchor.constraint(equalTo: safe.centerXAnchor),
            cancel.heightAnchor.constraint(greaterThanOrEqualToConstant: 44)
        ])

        let level = \AVCaptureDevice.RotationCoordinator.videoRotationAngleForHorizonLevelPreview
        turns = rotation.observe(level, options: [.initial, .new]) { [weak self] rotation, _ in
            let angle = rotation.videoRotationAngleForHorizonLevelPreview
            MainActor.assumeIsolated { self?.turn(to: angle) }
        }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        preview.frame = view.bounds
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        run(true)
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        run(false)
    }

    /// VoiceOver's gesture to go back.
    override func accessibilityPerformEscape() -> Bool {
        answer(nil)

        return true
    }

    /// Starting and stopping the camera waits for it, so neither runs on the
    /// main thread.
    private func run(_ on: Bool) {
        nonisolated(unsafe) let session = session
        DispatchQueue.global(qos: .userInitiated).async {
            if on { session.startRunning() } else { session.stopRunning() }
        }
    }

    private func turn(to angle: CGFloat) {
        guard let connection = preview.connection, connection.isVideoRotationAngleSupported(angle) else { return }

        connection.videoRotationAngle = angle
    }

    private func answer(_ text: String?) {
        finish?(text)
        finish = nil
    }

    private func hint() -> UIView {
        let label = UILabel()
        label.text = "Point the camera at the code on your computer."
        label.font = .preferredFont(forTextStyle: .headline)
        label.adjustsFontForContentSizeCategory = true
        label.textColor = .white
        label.textAlignment = .center
        label.numberOfLines = 0
        // Readable over whatever the camera shows.
        label.layer.shadowColor = UIColor.black.cgColor
        label.layer.shadowOpacity = 0.8
        label.layer.shadowRadius = 4
        label.layer.shadowOffset = .zero
        label.translatesAutoresizingMaskIntoConstraints = false

        return label
    }

    private func cancelButton() -> UIView {
        var style = UIButton.Configuration.filled()
        style.title = "Cancel"
        style.baseBackgroundColor = .black
        style.baseForegroundColor = .white
        style.cornerStyle = .capsule
        style.contentInsets = NSDirectionalEdgeInsets(top: 12, leading: 24, bottom: 12, trailing: 24)
        let button = UIButton(
            configuration: style,
            primaryAction: UIAction { [weak self] _ in self?.answer(nil) })
        button.translatesAutoresizingMaskIntoConstraints = false

        return button
    }
}

extension ScannerController: AVCaptureMetadataOutputObjectsDelegate {
    /// AVFoundation calls this on the main queue, as asked for above.
    nonisolated func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput objects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        let codes = objects.compactMap { ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }

        guard let text = codes.first(where: { !$0.isEmpty }) else { return }

        MainActor.assumeIsolated { answer(text) }
    }
}
#endif
