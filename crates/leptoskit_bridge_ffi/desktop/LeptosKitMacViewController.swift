import CLeptosKitBridge
import AppKit
import LeptosKitBridge

/// Owns the platform view while the shared runtime owns native admission and teardown.
@MainActor
public final class LeptosKitMacViewController: NSViewController, NSTextFieldDelegate {
    private var runtime: NativeAppRuntime?
    private var renderer: MacWidgetRenderer?
    private var development: NativeDevelopmentGuests?
    private var releases: NativeReleases?
    private var embeddedBundle: Data?
    private var runningWasm: Data?
    private var inAppActivation = true
    private var codePushTask: Task<Void, Never>?
    private var closed = false
    private let register: (OpaquePointer, NativeDispatcher, NativePluginContext) throws -> Void
    private var riveAnimator: NativeRiveAnimator?
    private var keyMonitor: Any?
    private static let errorInset = CGSize(width: 20, height: 40)

    public init(
        wasm: Data,
        register: @escaping (OpaquePointer, NativeDispatcher, NativePluginContext) throws -> Void
    ) throws {
        self.register = register
        self.runningWasm = wasm
        super.init(nibName: nil, bundle: nil)
        runtime = try makeRuntime(wasm)

        if let url = NativeDevelopmentGuests.url {
            development = NativeDevelopmentGuests(url: url, running: wasm) { [weak self] wasm in
                self?.reload(wasm)
            }
        }
    }

    /// Initializes the macOS view controller from a packaged CodePush `.lkb`
    /// container and `codepush.json` policy. Launches the verified release from
    /// the local CodePush store, confirms first-frame startup, cleans up
    /// superseded versions, and runs background OTA checks with in-app refresh.
    public init(
        configuration: Data,
        embedded: Data,
        register: @escaping (OpaquePointer, NativeDispatcher, NativePluginContext) throws -> Void
    ) throws {
        self.register = register
        self.embeddedBundle = embedded
        let mode = MobileUpdateMode.resolve(configuration, development: NativeDevelopmentGuests.url != nil)
        self.inAppActivation = Self.resolveInAppActivation(configuration, mode: mode)
        super.init(nibName: nil, bundle: nil)

        switch mode {
        case .disabled, .blocked:
            let wasm = try NativeReleases.entry(of: embedded)
            runningWasm = wasm
            runtime = try makeRuntime(wasm)

            if let url = NativeDevelopmentGuests.url {
                development = NativeDevelopmentGuests(url: url, running: wasm) { [weak self] wasm in
                    self?.reload(wasm)
                }
            }
        case .legacy, .quiet:
            releases = NativeReleases(configuration: configuration, embedded: embedded)
        }
    }

    required init?(coder: NSCoder) { nil }
    isolated deinit { close() }

    private static func resolveInAppActivation(_ configuration: Data, mode: MobileUpdateMode) -> Bool {
        if let settings = try? JSONSerialization.jsonObject(with: configuration) as? [String: Any],
           let activation = settings["activation"] as? String {
            return activation == "in-app" || activation == "in_app"
        }

        return mode == .legacy
    }

    public override func loadView() {
        view = NativeFileDropView()
        view.wantsLayer = true
        view.layer?.backgroundColor = NSColor.windowBackgroundColor.cgColor
        installRenderer()
        NotificationCenter.default.addObserver(
            self, selector: #selector(scrollBarsChanged),
            name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)

        if releases != nil && runtime == nil {
            startCodePushLaunch()
        }
    }

    /// Triggers an on-demand CodePush check in the background. When `applyInApp`
    /// is true (or configured for in-app activation), a verified update swaps
    /// the running guest in place without restarting the app.
    public func checkForUpdates(applyInApp: Bool? = nil) {
        guard let releases, !closed else { return }
        let apply = applyInApp ?? inAppActivation
        codePushTask?.cancel()
        codePushTask = Task { [weak self] in
            await self?.runCodePushSync(releases: releases, applyInApp: apply)
        }
    }

    /// The person plugged a mouse in, or chose when scroll bars show.
    @objc private func scrollBarsChanged() {
        view.needsLayout = true
    }

    public override func viewDidAppear() {
        super.viewDidAppear()
        installKeyMonitor()
        riveAnimator?.setPresented(true)
    }

    public override func viewWillDisappear() {
        removeKeyMonitor()
        riveAnimator?.setPresented(false)
        super.viewWillDisappear()
    }

    public override func viewDidLayout() {
        super.viewDidLayout()

        do { try layoutRuntime() } catch { fail(error) }
    }

    public func close() {
        closed = true
        removeKeyMonitor()
        codePushTask?.cancel()
        codePushTask = nil
        development?.close()
        development = nil
        releases?.close()
        releases = nil

        closeGuest()
    }

    /// Every key press in the app's windows comes here before a control or a menu acts on it, and one the
    /// app takes goes no further.
    private func installKeyMonitor() {
        guard keyMonitor == nil else { return }
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] keyEvent in
            let taken = MainActor.assumeIsolated { self?.renderer?.handleKeyDown(keyEvent) ?? false }

            return taken ? nil : keyEvent
        }
    }

    private func removeKeyMonitor() {
        if let monitor = keyMonitor { NSEvent.removeMonitor(monitor) }
        keyMonitor = nil
    }

    public func closeAndWait() async throws {
        close()
        try await runtime?.closeAndWait()
    }

    public func controlTextDidChange(_ notification: Notification) {
        renderer?.controlTextDidChange(notification)
    }

    public func controlTextDidBeginEditing(_ notification: Notification) {
        renderer?.controlTextDidBeginEditing(notification)
    }

    public func controlTextDidEndEditing(_ notification: Notification) {
        renderer?.controlTextDidEndEditing(notification)
    }

    private func makeRuntime(_ wasm: Data) throws -> NativeAppRuntime {
        guard let identifier = Bundle.main.bundleIdentifier else { throw PluginError.invalidArgument }
        let runtime = try NativeAppRuntime(wasm: wasm, identifier: identifier, owner: self, register: register)
        runtime.onRender = { [weak self] raw in try self?.render(raw) }
        runtime.onFailure = { [weak self] error in self?.fail(error) }

        return runtime
    }

    private func installRenderer() {
        let renderer = MacWidgetRenderer(view: view)
        renderer.onEvent = { [weak self] node, kind, text in self?.runtime?.event(node, kind, text) }
        renderer.onKey = { [weak self] node, press in self?.runtime?.key(node, press) ?? false }
        self.renderer = renderer
        let animator = NativeRiveAnimator(view: view)
        animator.sink = renderer
        animator.hasScenes = { [weak runtime = self.runtime] in runtime?.hasRive == true }
        animator.tick = { [weak runtime = self.runtime] elapsed, scale, flags, callbacks in
            try runtime?.riveTick(elapsed, scale: scale, flags: flags, callbacks: callbacks) ?? false
        }

        animator.onFailure = { [weak self] error in self?.fail(error) }

        animator.setPresented(view.window != nil)
        riveAnimator = animator
    }

    private func layoutRuntime() throws {
        let dark = view.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        try runtime?.layout(size: view.bounds.size, dark: dark, scrollBarWidth: MacScrollView.barWidth)
    }

    /// Launches the active CodePush bundle, rolling back on mount error and
    /// falling back to the embedded bundle when storage fails.
    private func startCodePushLaunch() {
        guard let releases else { return }

        codePushTask = Task { [weak self] in
            guard let self, !self.closed else { return }

            await self.launchInitialRelease(releases: releases)
        }
    }

    private func launchInitialRelease(releases: NativeReleases) async {
        do {
            let launched = try await releases.launch()
            guard !closed else { return }

            try await mountOrRollback(launched: launched, releases: releases)
            await runCodePushSync(releases: releases, applyInApp: inAppActivation)
        } catch {
            guard !closed else { return }

            fallbackToEmbedded(error: error)
        }
    }

    private func mountOrRollback(
        launched: NativeReleases.LaunchedRelease,
        releases: NativeReleases
    ) async throws {
        do {
            try mountGuest(launched.wasm)
            try await releases.confirm(launched.metadata.receipt)
            await logCleanup(releases: releases)
        } catch {
            NativeLog.warn(NativeLog.bridge, "codepush: candidate launch failed, rolling back", error)
            try? await releases.reject(launched.metadata.receipt)
            let fallback = try await releases.launch()
            guard !closed else { return }

            try mountGuest(fallback.wasm)
            try? await releases.confirm(fallback.metadata.receipt)
        }
    }

    private func fallbackToEmbedded(error: Error) {
        guard let embedded = embeddedBundle,
              let fallbackWasm = try? NativeReleases.entry(of: embedded)
        else {
            fail(error)
            return
        }

        NativeLog.warn(NativeLog.bridge, "codepush: falling back to embedded bundle", error)
        mountOrFail(fallbackWasm)
    }

    private func mountOrFail(_ wasm: Data) {
        do {
            try mountGuest(wasm)
        } catch {
            fail(error)
        }
    }

    private func logCleanup(releases: NativeReleases) async {
        guard let report = try? await releases.cleanup(), report.bytesReclaimed > 0 else { return }

        let summary = "codepush: cleaned up \(report.removedReleases) old release(s), "
            + "freed \(report.bytesReclaimed) bytes"
        NativeLog.info(NativeLog.bridge, summary)
    }

    /// Synchronizes CodePush updates in the background and optionally hot-swaps
    /// the running Wasm guest in-app without restarting the macOS process.
    private func runCodePushSync(releases: NativeReleases, applyInApp: Bool) async {
        do {
            let report = try await releases.sync()
            guard !closed else { return }

            NativeLog.info(NativeLog.bridge, "codepush: \(report.message)")
            guard report.status == .staged, applyInApp else { return }

            guard let staged = try await releases.launchStagedInApp(), !closed else { return }

            await applyStagedRelease(staged, releases: releases)
        } catch {
            if !Task.isCancelled {
                NativeLog.warn(NativeLog.bridge, "codepush: background sync failed", error)
            }
        }
    }

    private func applyStagedRelease(
        _ staged: NativeReleases.LaunchedRelease,
        releases: NativeReleases
    ) async {
        let previousWasm = runningWasm

        do {
            try mountGuest(staged.wasm)
            try await releases.confirm(staged.metadata.receipt)
            NativeLog.info(
                NativeLog.bridge,
                "codepush: hot-refreshed to \(staged.metadata.version) (\(staged.metadata.build))"
            )
            await logCleanup(releases: releases)
        } catch {
            NativeLog.warn(NativeLog.bridge, "codepush: in-app refresh failed, restoring previous guest", error)
            try? await releases.reject(staged.metadata.receipt)
            restorePreviousGuest(previousWasm, error: error)
        }
    }

    private func restorePreviousGuest(_ previousWasm: Data?, error: Error) {
        guard let previousWasm else {
            fail(error)
            return
        }

        mountOrFail(previousWasm)
    }

    private func closePreviousRuntime(_ previous: NativeRuntime) {
        previous.close()
        Task {
            do {
                try await previous.closeAndWait()
            } catch {
                NativeLog.warn(NativeLog.bridge, "previous guest cleanup", error)
            }
        }
    }

    private func mountGuest(_ wasm: Data) throws {
        riveAnimator?.close()
        riveAnimator = nil

        if let previous = runtime {
            closePreviousRuntime(previous)
        }

        runtime = nil
        renderer?.close()
        view.subviews.forEach { $0.removeFromSuperview() }

        let next = try makeRuntime(wasm)
        runtime = next
        runningWasm = wasm
        installRenderer()
        try layoutRuntime()
    }

    /// Replaces the guest with one from `leptoskit dev` in the same window, which
    /// keeps its size and position. The replaced guest's teardown finishes behind it.
    private func reload(_ wasm: Data) {
        do {
            try mountGuest(wasm)
            NativeLog.info(NativeLog.bridge, "leptoskit dev: reloaded")
        } catch { fail(error) }
    }

    private func closeGuest() {
        riveAnimator?.close()
        riveAnimator = nil
        runtime?.close()
        renderer?.close()
    }

    /// Shows why the guest stopped. A development session keeps following, so
    /// the next rebuilt guest replaces the message.
    private func fail(_ error: Error) {
        closeGuest()
        NativeLog.error(NativeLog.bridge, "the app stopped", error)
        let label = NSTextField(wrappingLabelWithString: error.localizedDescription)
        label.setAccessibilityIdentifier("leptoskit-error")
        label.translatesAutoresizingMaskIntoConstraints = false
        view.subviews.forEach { $0.removeFromSuperview() }
        view.addSubview(label)
        // Constraints, not a frame: a launch failure can arrive before layout.
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: Self.errorInset.width),
            label.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -Self.errorInset.width),
            label.topAnchor.constraint(equalTo: view.topAnchor, constant: Self.errorInset.height),
            label.bottomAnchor.constraint(lessThanOrEqualTo: view.bottomAnchor, constant: -Self.errorInset.height)
        ])

        // What VoiceOver was on is gone, and nothing takes it to the message.
        MacWidgetAccessibility.say(label.stringValue, .high, for: label)
    }

    private func render(_ raw: OpaquePointer) throws {
        if lk_app_render_pending(raw) != 0 {
            let buffer = NativeBuffer(taking: lk_app_render_binary(raw))

            guard buffer.count > 0 else {
                throw NativeAppError(message: try NativeBuffer(taking: lk_app_error(raw)).utf8())
            }

            let transaction = try buffer.withUnsafeBytes { try Transaction(binary: $0) }
            try renderer?.render(transaction)
        }

        if lk_app_has_rive(raw) == 1 { riveAnimator?.requestFrame() } else { riveAnimator?.stop() }
    }
}
