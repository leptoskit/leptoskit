import UIKit
import LeptosKitBridge

/// Ask at a natural safe point or before new work. Never gate reading, saving,
/// settlement or recovery on a decision. A store action requires a user tap.
@MainActor
public protocol RolloutUpdates {
    func observeRollout(_ work: RolloutWork, connectivity: RolloutConnectivity) async throws -> RolloutObservation
    func snoozeRollout(until unixSeconds: UInt64) async throws
}

/// Keep a failed identity check distinct from an explicitly disabled host.
struct UnavailableRollout: RolloutUpdates {
    func observeRollout(_ work: RolloutWork, connectivity: RolloutConnectivity) async throws -> RolloutObservation {
        throw PluginError.unavailable
    }

    func snoozeRollout(until unixSeconds: UInt64) async throws { throw PluginError.unavailable }
}

/// Quiet code push for one process. A store build opts in by shipping
/// `codepush.json` with `enabled: true` and a `track` matching the installed
/// bundle. Legacy configurations keep the scene's own update toolbar.
///
/// The first scene selects the release this process runs. Every scene made
/// later in the same process, such as a reconnected scene or a second window,
/// runs those same bytes under the same receipt: launching again would abandon
/// an unconfirmed trial, or start a release that a background check staged
/// beside the one already on screen. The trial is confirmed once, and after
/// that first healthy frame one background check stages the next release for
/// the next cold start. Nothing here replaces a running guest or restarts the
/// app: a staged release only ever starts at the next cold launch, where its
/// first frame is a trial like any other.
@MainActor
final class MobileQuietUpdates: RolloutUpdates {
    /// The single background check this process makes.
    enum Check: Equatable {
        case idle, checking, finished, failed
    }

    private static var process: MobileQuietUpdates?

    /// The process's session, opening the release store the first time.
    static func shared(configuration: Data, embedded: Data) -> MobileQuietUpdates {
        if let process { return process }
        let created = MobileQuietUpdates(releases: NativeReleases(configuration: configuration, embedded: embedded))
        process = created

        return created
    }

    /// Ends the session as the process exiting would; the next scene starts cold.
    /// Queued store work finishes first. Hosts never need this; controls do.
    static func endProcess() {
        if let process { NotificationCenter.default.removeObserver(process) }
        process?.releases.close()
        process = nil
    }

    let releases: NativeReleases
    private(set) var selection: NativeLaunchBundle?
    private(set) var confirmed = false
    private(set) var check = Check.idle
    private var notice: String?
    private var dismissed = false
    private var announced = false
    private var revision = 0
    private(set) var changing = 0
    private var launching: Task<NativeLaunchBundle, Error>?
    private var confirming: Task<Void, Error>?
    private let observers = NSHashTable<LeptosKitApplicationController>.weakObjects()

    private init(releases: NativeReleases) {
        self.releases = releases
        NotificationCenter.default.addObserver(
            self, selector: #selector(resumed), name: UIApplication.didBecomeActiveNotification, object: nil)
    }

    var announcesUpdate: Bool { notice != nil }

    func takeAnnouncement() -> Bool {
        guard !announced, announcesUpdate else { return false }
        announced = true

        return true
    }

    func observe(_ controller: LeptosKitApplicationController) {
        observers.add(controller)
        resumed()
    }

    func forget(_ controller: LeptosKitApplicationController) { observers.remove(controller) }

    @objc private func resumed() {
        hideNotice()
        refreshNotice()
    }

    func observeRollout(_ work: RolloutWork, connectivity: RolloutConnectivity) async throws -> RolloutObservation {
        switch work {
        case .captureRecovery:
            return try await releases.observeRollout(work, connectivity: connectivity)
        case .running, .safePoint:
            do {
                let result = try await releases.observeRollout(work, connectivity: connectivity)

                if case .safePoint = work {
                    if result.decision?.action == .activate { refreshNotice() } else { hideNotice() }
                }
                return result
            } catch {
                hideNotice()
                throw error
            }
        default:
            return try await changingWork { try await releases.observeRollout(work, connectivity: connectivity) }
        }
    }

    func snoozeRollout(until unixSeconds: UInt64) async throws {
        try await changingWork { try await releases.snoozeRollout(until: unixSeconds) }
    }

    // Invalidate before queueing work, even if an earlier positive reply
    // is already on its way to the main actor.
    private func changingWork<T>(_ perform: () async throws -> T) async throws -> T {
        changing += 1
        hideNotice()
        do {
            let result = try await perform()
            changing -= 1
            refreshNotice()

            return result
        } catch {
            changing -= 1
            throw error
        }
    }

    /// The release this process runs; the store selects it once.
    func launch() async throws -> NativeLaunchBundle {
        if let selection { return selection }

        if let launching { return try await launching.value }
        let task = Task {
            defer { self.launching = nil }
            let bundle = try await self.releases.launch()
            self.selection = bundle
            self.confirmed = false

            return bundle
        }
        launching = task

        return try await task.value
    }

    /// Confirms this process's launch once, however many scenes render it.
    func confirm(_ launch: NativeLaunch) async throws {
        guard selection?.metadata.receipt == launch.receipt else {
            throw NativeAppError(message: "This launch is no longer the selected release")
        }

        if confirmed { return }

        if let confirming { return try await confirming.value }
        let task = Task {
            defer { self.confirming = nil }
            try await self.releases.confirm(launch.receipt)

            guard self.selection?.metadata.receipt == launch.receipt else { return }
            self.confirmed = true
        }
        confirming = task
        try await task.value
    }

    /// Rejects a cold-start trial whose first frame failed; the next `launch` asks
    /// the store for the working release.
    func reject(_ launch: NativeLaunch) async throws {
        try await releases.reject(launch.receipt)

        guard selection?.metadata.receipt == launch.receipt else { return }
        selection = nil
        confirmed = false
    }

    /// Starts the one background check, after the first healthy frame. It runs on
    /// the release worker and only stages; the running guest is never touched.
    func checkOnce() {
        guard confirmed, check == .idle else { return }
        check = .checking
        Task {
            do {
                _ = try await releases.sync()
                check = .finished
                refreshNotice()
            } catch {
                check = .failed
                NativeLog.warn(NativeLog.bridge, "background update check failed", error)
            }
        }
    }

    private func hideNotice() {
        revision += 1

        guard notice != nil else { return }
        notice = nil
        notify()
    }

    private func refreshNotice() {
        guard check == .finished, !dismissed, changing == 0 else { return }
        revision += 1
        let request = revision
        Task {
            do {
                let eligible = try await releases.eligibleNotice()

                guard request == revision else { return }
                notice = eligible
                notify()
            } catch {
                guard request == revision else { return }
                hideNotice()
                NativeLog.warn(NativeLog.bridge, "update notice unavailable", error)
            }
        }
    }

    func dismiss() {
        guard let notice else { return }
        dismissed = true
        hideNotice()
        releases.dismissNotice(notice)
    }

    private func notify() {
        for controller in observers.allObjects { controller.quietUpdatesChanged() }
    }
}

/// One dispatcher per guest, one installer across guests. Closing a guest
/// invalidates its replies but never clears the installer's durable hold.
@MainActor
final class MobileRolloutPlugin: NativePlugin {
    let name = "leptoskit.rollout"
    let methods: [UInt32] = [0, 1, 2, 3, 4, 5, 6]
    private let updates: (any RolloutUpdates)?
    private var closed = false

    init(updates: (any RolloutUpdates)?) { self.updates = updates }

    func close() { closed = true }

    func invoke(method: UInt32, payload: NativeBuffer) async throws -> Data {
        guard payload.count <= 513 else { throw PluginError.tooLarge }

        return try await invoke(method: method, bytes: payload.withUnsafeBytes { Array($0) })
    }

    // Validate the entire request before queueing work, then recheck guest lifetime on delivery.
    func invoke(method: UInt32, bytes: [UInt8]) async throws -> Data {
        guard !closed && !Task.isCancelled else { throw PluginError.cancelled }

        guard let updates else { return Data([0]) }

        if method == 4 {
            guard bytes.count == 8, bytes[7] < 128 else { throw PluginError.invalidArgument }
            let until = bytes.withUnsafeBytes { UInt64(littleEndian: $0.loadUnaligned(as: UInt64.self)) }
            try await updates.snoozeRollout(until: until)

            guard !closed && !Task.isCancelled else { throw PluginError.cancelled }

            return Data([1])
        }

        let connectivity: RolloutConnectivity
        switch bytes.first {
        case 0: connectivity = .offline
        case 1: connectivity = .online
        case 2: connectivity = .storeAvailable
        default: throw PluginError.invalidArgument
        }
        let work = try Self.decodeWork(method: method, bytes: bytes)
        let observation = try await updates.observeRollout(work, connectivity: connectivity)

        guard !closed && !Task.isCancelled else { throw PluginError.cancelled }

        return Self.encode(observation)
    }

    private static func decodeWork(method: UInt32, bytes: [UInt8]) throws -> RolloutWork {
        switch method {
        case 0 where bytes.count == 2 && bytes[1] <= 1:
            return bytes[1] == 0 ? .running : .safePoint
        case 1 where bytes.count == 3 && bytes[1] <= 1 && bytes[2] <= 1:
            return bytes[1] == 0 ? .unsaved(sensitive: bytes[2] == 1) : .inFlight(sensitive: bytes[2] == 1)
        case 2 where bytes.count > 1, 6 where bytes.count == 33:
            guard let token = String(bytes: bytes.dropFirst(), encoding: .utf8) else {
                throw PluginError.invalidArgument
            }

            return method == 2 ? .completed(token: token) : .acknowledgeRecovery(receipt: token)
        case 3 where bytes.count == 1:
            return .savedOrRecovered
        case 5 where bytes == [0]:
            return .captureRecovery
        default: throw PluginError.invalidArgument
        }
    }

    // v1 header, then the opaque token. See leptoskit_bridge::guest::rollout.
    private static func encode(_ observation: RolloutObservation) -> Data {
        var data = Data(repeating: 0, count: 12)
        data[0] = 1

        if let decision = observation.decision {
            switch decision.action {
            case .stageSilently: data[1] = 1
            case .defer: data[1] = 2
            case .withdrawStaged: data[1] = 3
            case .saveOrRecover: data[1] = 4
            case .activate: data[1] = 5
            case .upgradeViaStore: data[1] = 6
            case .recovery: data[1] = 7
            }
            switch decision.urgency {
            case .optional: break
            case .grace: data[2] = 1
            case .restrictNewSensitiveOperations: data[2] = 2
            }
            data[3] = decision.prompt ? 1 : 0
            withUnsafeBytes(of: (decision.deadlineUnix ?? 0).littleEndian) {
                data.replaceSubrange(4..<12, with: $0)
            }
        }

        if let token = observation.token { data.append(contentsOf: token.utf8) }

        return data
    }
}
