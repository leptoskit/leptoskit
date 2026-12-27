import Foundation
import LeptosKitBridge
import UIKit

/// Owns one mobile scene and keeps the working guest alive until its replacement
/// has rendered native controls and Rust has durably confirmed the launch.
///
/// With `enabled` alone, `codepush.json` gives the scene its own update toolbar.
/// With a `track` object as well, updates are quiet: the process session in
/// `MobileQuietUpdates` selects and confirms one release at cold start, checks
/// once in the background, and the scene only says a staged release can install at
/// the next start. Quiet scenes never replace their running guest.
@MainActor
public final class LeptosKitApplicationController: UIViewController {
    private struct Configuration: Decodable { let enabled: Bool }
    private let embedded: Data
    let register: (OpaquePointer, NativeDispatcher, NativePluginContext) throws -> Void
    /// This scene's own release store, behind the update toolbar.
    private let releases: NativeReleases?
    /// The process's quiet update session, shared with every other scene.
    let quiet: MobileQuietUpdates?
    /// Shared across scenes on enabled release tracks. Nil for legacy and development hosts.
    public var rollout: (any RolloutUpdates)? { quiet }
    private var notice: MobileUpdateNotice?
    let chrome = MobileApplicationChrome()
    // The active guest owns orientation policy (its plugin context) and the
    // canvas; UIKit asks only this container, so forward both and refresh them
    // whenever the guest changes.
    var active: LeptosKitViewController? { didSet { activeChanged() } }
    var pending: LeptosKitViewController?
    private var operation: Task<Void, Never>?
    private var staged = false
    private(set) var closed = false
    private var teardown: Task<Void, Error>?
    private var pendingFailure: Error?
    private var pendingRecovery: Error?
    private var confirming = false
    private var development: NativeDevelopmentGuests?

    public init(
        embedded: Data, configuration: Data,
        register: @escaping (OpaquePointer, NativeDispatcher, NativePluginContext) throws -> Void
    ) throws {
        self.embedded = embedded
        // `leptoskit dev` serves every new guest itself, so it replaces the release store.
        let enabled = try NativeDevelopmentGuests.url == nil
            && JSONDecoder().decode(Configuration.self, from: configuration).enabled
        let quiet = enabled && MobileQuietUpdates.isRequested(configuration)
        let session = quiet ? MobileQuietUpdates.shared(configuration: configuration, embedded: embedded) : nil
        self.quiet = session
        self.register = { bridge, dispatcher, context in
            try register(bridge, dispatcher, context)
            try dispatcher.register(MobileRolloutPlugin(updates: session), on: bridge)
        }
        releases = enabled && !quiet ? NativeReleases(configuration: configuration, embedded: embedded) : nil
        super.init(nibName: nil, bundle: nil)
        chrome.plainErrors = quiet
    }

    required init?(coder: NSCoder) { nil }

    public override var supportedInterfaceOrientations: UIInterfaceOrientationMask {
        active?.supportedInterfaceOrientations ?? super.supportedInterfaceOrientations
    }

    public override var preferredStatusBarStyle: UIStatusBarStyle {
        active?.canvasStatusBarStyle ?? .default
    }

    public override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        chrome.content.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(chrome.content)
        NSLayoutConstraint.activate([
            // The camera is at a side of a phone held sideways, and the clock at one of a folded iPhone Duo.
            chrome.content.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            chrome.content.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
            chrome.content.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
        ])

        if let quiet {
            chrome.content.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor).isActive = true
            quiet.observe(self)
            launch()
        } else if releases != nil {
            chrome.configureToolbar(in: view) { [weak self] in self?.updateTapped() }
            launch()

        } else {
            chrome.content.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor).isActive = true
            mountEmbedded()
        }
    }

    /// Call on scene disconnection. Network work has a bounded Rust timeout;
    /// queued destruction retains its owner and never blocks the UI thread.
    public func close() {
        guard !closed else { return }
        closed = true
        development?.close()
        development = nil
        quiet?.forget(self)
        notice?.removeFromSuperview()
        notice = nil
        operation?.cancel()
        operation = nil
        let controllers = [pending, active].compactMap { $0 }

        for controller in controllers { controller.close() }
        let releases = releases
        teardown = Task { [weak self] in
            let failure = await MobileApplicationTeardown.join(controllers, releases: releases)
            self?.pending = nil
            self?.active = nil
            self?.pendingRecovery = nil

            if let failure { throw failure }
        }
    }

    /// Waits for retained teardown, including when the scene's calling task cancels.
    public func closeAndWait() async throws {
        close()
        try await teardown?.value
    }

    /// A staged update activates directly; otherwise the store synchronizes first.
    private func updateTapped() {
        guard operation == nil, let releases, !closed else { return }

        if staged {
            staged = false
            chrome.update.setTitle("Check for update", for: .normal)
            launch()

            return
        }

        chrome.update.isEnabled = false
        chrome.status.text = "Checking for update…"

        operation = runReleaseOperation { [weak self] in
            let report = try await releases.sync()
            self?.didSync(report)
        } onFailure: { [weak self] error in self?.didFailSync(error) }
    }

    private func didSync(_ report: NativeSyncReport) {
        guard !closed, !Task.isCancelled else { return }
        staged = report.status == .staged
        chrome.status.text = report.message
        chrome.update.setTitle(staged ? "Activate update" : "Check for update", for: .normal)
        chrome.update.isEnabled = true
        operation = nil
    }

    private func didFailSync(_ error: Error) {
        guard !closed, !Task.isCancelled else { return }
        chrome.status.text = error.localizedDescription
        chrome.update.isEnabled = true
        operation = nil
    }

    private func launch() {
        guard releases != nil || quiet != nil, !closed else { return }

        // A quiet scene starts a release only while nothing runs: it never swaps a live guest.
        guard quiet == nil || active == nil else { return }
        chrome.update.isEnabled = false
        chrome.status.text = "Loading application…"
        let quiet = quiet, releases = releases
        operation = runReleaseOperation { [weak self] in
            let launch = try await Self.select(quiet, releases)
            self?.didLoadLaunch(launch)
        } onFailure: { [weak self] error in self?.didFailLaunch(error) }
    }

    private func didLoadLaunch(_ launch: NativeLaunchBundle) {
        guard !closed, !Task.isCancelled else { return }
        operation = nil
        mount(launch)
    }

    private func didFailLaunch(_ error: Error) {
        guard !closed, !Task.isCancelled else { return }
        operation = nil
        runBundledIfIdle(after: error)
    }

    private func mount(_ launch: NativeLaunchBundle, recovery: Error? = nil) {
        pendingFailure = nil
        pendingRecovery = recovery
        confirming = false
        do {
            let controller = try LeptosKitViewController(wasm: launch.wasm, register: register)
            controller.onReady = { [weak self, weak controller] in
                self?.candidateReady(controller, launch.metadata)
            }
            controller.onFailure = { [weak self, weak controller] error in
                self?.candidateFailed(controller, launch.metadata, error)
            }
            attachCandidate(controller)
        } catch { recover(launch.metadata, error: error) }
    }

    private func candidateReady(_ controller: LeptosKitViewController?, _ launch: NativeLaunch) {
        guard let controller, pending === controller else { return }
        confirm(controller, launch)
    }

    private func candidateFailed(_ controller: LeptosKitViewController?, _ launch: NativeLaunch, _ error: Error) {
        guard let controller, pending === controller else { return }
        pendingFailure = error

        guard !confirming else {
            chrome.status.text = "Application failed while confirming: \(error.localizedDescription)"

            return
        }

        recover(launch, error: error)
    }

    private func confirm(_ controller: LeptosKitViewController, _ launch: NativeLaunch) {
        guard releases != nil || quiet != nil, operation == nil, !confirming else { return }
        confirming = true
        controller.view.isUserInteractionEnabled = false
        let quiet = quiet, releases = releases
        operation = runReleaseOperation { [weak self, weak controller] in
            if let quiet { try await quiet.confirm(launch) } else { try await releases?.confirm(launch.receipt) }
            await self?.commitCandidate(controller, launch)
        } onFailure: { [weak self] error in self?.confirmationFailed(launch, error) }
    }

    /// Recheck the candidate after every suspension before making it visible.
    private func commitCandidate(_ controller: LeptosKitViewController?, _ launch: NativeLaunch) async {
        guard let controller, canConfirm(controller, launch) else { return }
        var cleanupFailure: Error?

        if let active {
            cleanupFailure = await remove(active)
        }

        guard canConfirm(controller, launch) else { return }
        operation = nil
        confirming = false
        reveal(controller)
        chrome.status.text = "Running \(launch.version) (\(launch.build))"

        if let quiet {
            logDiagnostics(launch, cleanupFailure)
            quiet.checkOnce()
            quietUpdatesChanged()
        } else {
            presentDiagnostics(launch, cleanupFailure)
        }

        pendingRecovery = nil
        chrome.update.isEnabled = true
    }

    private func canConfirm(_ controller: LeptosKitViewController, _ launch: NativeLaunch) -> Bool {
        guard !closed, !Task.isCancelled, pending === controller else { return false }

        guard let pendingFailure else { return true }
        operation = nil
        confirming = false
        recover(launch, error: pendingFailure)

        return false
    }

    private func confirmationFailed(_ launch: NativeLaunch, _ error: Error) {
        guard !closed, !Task.isCancelled else { return }
        operation = nil
        confirming = false
        recover(launch, error: error)
    }

    private func recover(_ launch: NativeLaunch, error: Error) {
        let failed = pending
        failed?.close()
        chrome.status.text = "Application failed: \(error.localizedDescription)"
        operation = Task { [weak self] in await self?.recoverLaunch(failed, launch, error) }
    }

    /// Join the failed candidate before asking the release store for recovery.
    private func recoverLaunch(_ failed: LeptosKitViewController?, _ launch: NativeLaunch, _ error: Error) async {
        var failure = error

        if let failed, let cleanup = await remove(failed) {
            failure = MobileApplicationFailure(primary: error, cleanup: cleanup)
        }

        guard !closed, !Task.isCancelled else { return }

        do {
            try await rejectCandidate(launch, failure)
        } catch { didFailLaunch(MobileApplicationFailure(primary: failure, cleanup: error)) }
    }

    /// Reject only candidates; a running confirmed guest remains interactive.
    private func rejectCandidate(_ launch: NativeLaunch, _ error: Error) async throws {
        guard launch.candidate, releases != nil || quiet != nil else {
            finishRecovery(error)

            return
        }

        if let quiet { try await quiet.reject(launch) } else { try await releases?.reject(launch.receipt) }

        guard !closed, !Task.isCancelled else { return }

        guard active == nil else {
            operation = nil
            chrome.status.text = "Update could not start: \(error.localizedDescription)"
            chrome.update.isEnabled = true

            return
        }

        let fallback = try await Self.select(quiet, releases)

        guard !closed, !Task.isCancelled else { return }
        operation = nil
        mount(fallback, recovery: error)
    }

    /// The release a launch runs: the process's quiet selection, or this scene's store.
    private static func select(_ quiet: MobileQuietUpdates?, _ releases: NativeReleases?) async throws
    -> NativeLaunchBundle {
        if let quiet { return try await quiet.launch() }

        guard let releases else { throw NativeAppError(message: "Updates are off") }

        return try await releases.launch()
    }

    /// Present a verified download without interrupting the running guest.
    func quietUpdatesChanged() {
        guard let quiet, isViewLoaded, !closed else { return }
        let announce = quiet.announcesUpdate && active != nil && pending == nil

        if announce, notice == nil {
            let notice = MobileUpdateNotice { [weak quiet] in quiet?.dismiss() }
            notice.present(in: view, announce: quiet.takeAnnouncement())
            self.notice = notice
        } else if !announce, let notice {
            notice.removeFromSuperview()
            self.notice = nil
        }
    }

    /// The update store failed before any guest ran. The store-shipped guest still
    /// works without it, so run that rather than leave the scene empty.
    private func runBundledIfIdle(after error: Error) {
        guard active == nil, pending == nil else {
            chrome.showError(error, hasActive: active != nil)

            return
        }

        chrome.status.text = "Updates unavailable: \(error.localizedDescription)"
        chrome.update.isEnabled = false

        if quiet != nil { NativeLog.warn(NativeLog.bridge, "updates unavailable; running the bundled release", error) }
        do {
            let wasm = try NativeReleases.entry(of: embedded)
            let controller = try LeptosKitViewController(wasm: wasm, register: register)
            controller.onFailure = { [weak self] error in self?.showError(error) }
            attach(controller)
            active = controller
        } catch { chrome.showError(error, hasActive: active != nil) }
    }
}

// Canvas and error presentation helpers, kept outside the class body. Guests are
// mounted, swapped, and removed in MobileApplicationGuests.swift.
extension LeptosKitApplicationController {
    private func mountEmbedded() {
        var running = Data()
        do {
            running = try NativeReleases.entry(of: embedded)
            let controller = try LeptosKitViewController(wasm: running, register: register)
            attach(controller)
            active = controller
        } catch { chrome.showError(error, hasActive: active != nil) }

        if let url = NativeDevelopmentGuests.url { development = followDevelopment(url, running: running) }
        DevelopmentSession.follow = { [weak self] url in
            self?.openDevelopmentGuest(url) ?? false
        }
    }

    /// Follows a guest the companion scanned or pasted. Release builds still
    /// refuse the unsigned module inside the follower.
    func openDevelopmentGuest(_ url: String) -> Bool {
        guard !closed else { return false }
        guard url.hasPrefix("http://") || url.hasPrefix("https://"),
              !url.contains("?"), !url.contains("#"), !url.contains("@")
        else { return false }
        development?.close()
        development = followDevelopment(url, running: Data())
        return true
    }

    /// Paints the guest's root background behind the safe areas, like a browser canvas.
    func activeChanged() {
        setNeedsUpdateOfSupportedInterfaceOrientations()

        guard isViewLoaded else { return }
        view.backgroundColor = active?.canvasColor ?? .systemBackground
        setNeedsStatusBarAppearanceUpdate()
    }

    private func presentDiagnostics(_ launch: NativeLaunch, _ cleanup: Error?) {
        if let recovery = launch.recovery { chrome.status.text?.append("\nRecovered: \(recovery)") }

        if let pendingRecovery { chrome.status.text?.append("\nRecovered: \(pendingRecovery.localizedDescription)") }

        if let cleanup { chrome.status.text?.append("\nPrevious guest cleanup: \(cleanup.localizedDescription)") }
    }

    /// Quiet updates keep recovery and cleanup details in the log, off the screen.
    private func logDiagnostics(_ launch: NativeLaunch, _ cleanup: Error?) {
        NativeLog.info(NativeLog.bridge, "running \(launch.version) (\(launch.build))")

        if let recovery = launch.recovery { NativeLog.warn(NativeLog.bridge, "recovered: \(recovery)") }

        if let pendingRecovery { NativeLog.warn(NativeLog.bridge, "recovered", pendingRecovery) }

        if let cleanup { NativeLog.warn(NativeLog.bridge, "previous guest cleanup", cleanup) }
    }

    private func finishRecovery(_ error: Error) {
        operation = nil

        if active == nil { chrome.showError(error, hasActive: active != nil) }
        chrome.update.isEnabled = active != nil
    }

    func showError(_ error: Error) {
        chrome.showError(error, hasActive: active != nil)
    }
}

/// Keep the task's error boundary outside view ownership and route every failure.
@MainActor
private func runReleaseOperation(
    _ operation: @escaping @MainActor () async throws -> Void,
    onFailure: @escaping @MainActor (Error) -> Void
) -> Task<Void, Never> {
    Task {
        do { try await operation() } catch { onFailure(error) }
    }
}
