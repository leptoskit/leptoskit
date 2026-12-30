import CLeptosKitBridge
import Foundation
import LeptosKitBridge

/// Decide before opening a store or reusing another scene's session. A rejected
/// track runs the embedded guest but must never grant the legacy rollout bypass.
enum MobileUpdateMode {
    case disabled, legacy, quiet, blocked

    static func resolve(
        _ configuration: Data, development: Bool,
        package: String? = Bundle.main.bundleIdentifier, info: [String: Any]? = Bundle.main.infoDictionary
    ) -> Self {
        guard let settings = try? JSONSerialization.jsonObject(with: configuration) as? [String: Any],
              let enabled = settings["enabled"] as? NSNumber, CFGetTypeID(enabled) == CFBooleanGetTypeID()
        else { return .blocked }

        guard enabled.boolValue else { return .disabled }

        guard let track = settings["track"] as? [String: Any] else {
            // Older hosts also accepted a channel name in place of a track object.
            let value = settings["track"]

            guard value == nil || value is NSNull || value is String,
                  (settings["channel"] as? String)?.hasPrefix("native-v1-") != true
            else { return .blocked }

            return development ? .disabled : .legacy
        }

        let runtime = settings["runtime"] as? [String: Any]
        let host = runtime?["host"] as? [String: Any]

        #if os(macOS)
        let expectedPlatform = "macos"
        #else
        let expectedPlatform = "ios"
        #endif

        guard host?["platform"] as? String == expectedPlatform,
              let package, !package.isEmpty, track["package_id"] as? String == package,
              let version = info?["CFBundleShortVersionString"] as? String, !version.isEmpty,
              track["native_version"] as? String == version,
              let build = track["native_build"] as? NSNumber, CFGetTypeID(build) == CFNumberGetTypeID(),
              !CFNumberIsFloatType(build), let number = UInt64(build.stringValue), number > 0,
              info?["CFBundleVersion"] as? String == String(number)
        else { return .blocked }

        return .quiet
    }
}

/// Only report store availability after confirming a suitable build for this installation.
public enum RolloutConnectivity: String, Sendable {
    case offline, online
    case storeAvailable = "store_available"
}

/// Wait for a token before starting protected work. Complete it only after settlement.
/// Separately acknowledge that all work, including earlier sessions, is durable.
public enum RolloutWork: Sendable {
    case running, safePoint
    case unsaved(sensitive: Bool), inFlight(sensitive: Bool)
    case completed(token: String)
    /// Only for a single owner excluding grants throughout save and acknowledgement.
    case savedOrRecovered
    /// Before an app-wide save. Supersedes the previous receipt without observing policy.
    case captureRecovery
    /// After durable reconciliation. A later grant invalidates the receipt even after completion.
    case acknowledgeRecovery(receipt: String)

    fileprivate func request(_ connectivity: RolloutConnectivity) throws -> Data {
        var fields: [String: Any] = ["connectivity": connectivity.rawValue]
        switch self {
        case .running: fields["work"] = "running"
        case .safePoint: fields["work"] = "safe_point"
        case .unsaved(let sensitive):
            fields["work"] = "unsaved"
            fields["sensitive"] = sensitive
        case .inFlight(let sensitive):
            fields["work"] = "in_flight"
            fields["sensitive"] = sensitive
        case .completed(let token):
            fields["work"] = "completed"
            fields["token"] = token
        case .savedOrRecovered: fields["work"] = "saved_or_recovered"
        case .captureRecovery: fields["work"] = "capture_recovery"
        case .acknowledgeRecovery(let receipt):
            fields["work"] = "acknowledge_recovery"
            fields["token"] = receipt
        }

        return try JSONSerialization.data(withJSONObject: fields)
    }
}

public struct RolloutDecision: Decodable, Sendable {
    public enum Action: String, Decodable, Sendable {
        case stageSilently = "stage_silently"
        case `defer`
        case withdrawStaged = "withdraw_staged"
        case saveOrRecover = "save_or_recover"
        /// Eligibility at the next cold start only.
        case activate
        case upgradeViaStore = "upgrade_via_store"
        case recovery
    }

    public enum Urgency: String, Decodable, Sendable {
        case optional, grace
        case restrictNewSensitiveOperations = "restrict_new_sensitive_operations"
    }

    public let action: Action
    public let urgency: Urgency
    public let deadlineUnix: UInt64?
    public let prompt: Bool
}

public struct RolloutObservation: Decodable, Sendable {
    /// Nil before a signed offer arrives. Protected work still needs its token.
    public let decision: RolloutDecision?
    /// An admission token for a granted begin, or a recovery receipt for captureRecovery only.
    public let token: String?
}

struct NativeLaunch: Decodable, Sendable {
    let receipt: String
    let version: String
    let build: UInt64
    let candidate: Bool
    let recovery: String?
}

struct NativeLaunchBundle: Sendable {
    let wasm: Data
    let metadata: NativeLaunch
}

struct NativeSyncReport: Decodable, Sendable {
    enum Status: String, Decodable, Sendable { case current, staged }

    enum Contract: String, Decodable, Sendable { case verified, incomplete, legacy }
    let status: Status
    let version: String
    let build: UInt64
    let contract: Contract?

    var message: String {
        let release = status == .staged ? "Update \(version) (\(build)) downloaded" : "Up to date"
        switch contract {
        case .verified: return release + ". Host requirements checked."
        case .incomplete: return release + ". Plugin availability not fully checked."
        case .legacy: return release + ". Legacy compatibility checks only."
        case nil: return release + ". Compatibility not reported."
        }
    }
}

struct NativeCleanupReport: Decodable, Sendable {
    let removedReleases: Int
    let removedTempFiles: Int
    let bytesReclaimed: UInt64
}

private struct ReleaseFailure: Error, LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

/// Only owned data crosses this boundary. Every pointer access, including
/// destruction and blocking network I/O, executes on the same serial queue.
final class NativeReleases: Sendable {
    private let worker: ReleaseWorker

    init(configuration: Data, embedded: Data) {
        worker = ReleaseWorker(configuration: configuration, embedded: embedded)
    }

    func launch() async throws -> NativeLaunchBundle {
        try await worker.perform { state in
            let handle = try state.open()
            var wasm = lk_buffer()
            var metadata = lk_buffer()
            let status = lk_updates_launch(handle, &wasm, &metadata)
            defer {
                lk_buffer_release(wasm)
                lk_buffer_release(metadata)
            }
            try state.check(status)
            return NativeLaunchBundle(
                wasm: state.copy(wasm),
                metadata: try JSONDecoder().decode(NativeLaunch.self, from: state.copy(metadata))
            )
        }
    }

    func launchStagedInApp() async throws -> NativeLaunchBundle? {
        try await worker.perform { state in
            let handle = try state.open()
            var wasm = lk_buffer()
            var metadata = lk_buffer()
            let status = lk_updates_launch_staged(handle, &wasm, &metadata)
            defer {
                lk_buffer_release(wasm)
                lk_buffer_release(metadata)
            }

            if status == 0 { return nil }
            try state.check(status)
            return NativeLaunchBundle(
                wasm: state.copy(wasm),
                metadata: try JSONDecoder().decode(NativeLaunch.self, from: state.copy(metadata))
            )
        }
    }

    func cleanup() async throws -> NativeCleanupReport {
        try await worker.perform { state in
            var report = lk_buffer()
            let status = lk_updates_cleanup(try state.open(), &report)
            defer { lk_buffer_release(report) }
            try state.check(status)
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase

            return try decoder.decode(NativeCleanupReport.self, from: state.copy(report))
        }
    }

    func sync() async throws -> NativeSyncReport {
        try await worker.perform { state in
            var metadata = lk_buffer()
            let status = lk_updates_sync(try state.open(), &metadata)
            defer { lk_buffer_release(metadata) }
            try state.check(status)

            return try JSONDecoder().decode(NativeSyncReport.self, from: state.copy(metadata))
        }
    }

    func observeRollout(_ work: RolloutWork, connectivity: RolloutConnectivity) async throws -> RolloutObservation {
        try await worker.perform { state in
            try state.observe(work.request(connectivity), as: RolloutObservation.self)
        }
    }

    func eligibleNotice() async throws -> String? {
        struct Notice: Decodable { let eligible: String? }
        let request = Data(#"{"work":"notice","connectivity":"offline"}"#.utf8)

        return try await worker.perform { state in

            guard let bundle = try state.observe(request, as: Notice.self).eligible else { return nil }

            if let file = state.dismissal, FileManager.default.fileExists(atPath: file.path),

                try Data(contentsOf: file) == Data(bundle.utf8) { return nil }
            return bundle
        }
    }

    func dismissNotice(_ bundle: String) { worker.dismissNotice(bundle) }

    func snoozeRollout(until: UInt64) async throws {
        try await worker.perform { state in
            try state.check(lk_updates_snooze_rollout_until(try state.open(), until))
        }
    }

    func confirm(_ receipt: String) async throws {
        try await worker.perform { state in
            let handle = try state.open()
            try Data(receipt.utf8).withUnsafeBytes { bytes in
                try state.check(
                    lk_updates_confirm(
                        handle, bytes.bindMemory(to: UInt8.self).baseAddress,
                        bytes.count
                    ))
            }
        }
    }

    func reject(_ receipt: String) async throws {
        try await worker.perform { state in
            let handle = try state.open()
            try Data(receipt.utf8).withUnsafeBytes { bytes in
                try state.check(
                    lk_updates_reject(
                        handle, bytes.bindMemory(to: UInt8.self).baseAddress,
                        bytes.count
                    ))
            }
        }
    }

    func close() { worker.close() }

    /// The verified guest inside a store-shipped container, for running it without
    /// the update store. Any thread.
    static func entry(of embedded: Data) throws -> Data {
        var wasm = lk_buffer()
        var error = lk_buffer()
        let status = embedded.withUnsafeBytes { bytes in
            lk_bundle_entry(
                bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, &wasm, &error)
        }

        guard status == 0 else {
            throw ReleaseFailure(message: try NativeBuffer(taking: error).utf8())
        }

        return NativeBuffer(taking: wasm).withUnsafeBytes { Data($0) }
    }
}

private final class ReleaseWorker: Sendable {
    private let queue = DispatchQueue(label: "dev.leptoskit.releases", qos: .userInitiated)
    private let state: ReleaseState

    init(configuration: Data, embedded: Data) {
        state = ReleaseState(configuration: configuration, embedded: embedded)
    }

    deinit {
        let state = state
        queue.async { state.close() }
    }

    func perform<Value: Sendable>(
        _ action: @escaping @Sendable (ReleaseState) throws -> Value
    ) async throws -> Value {
        try await withCheckedThrowingContinuation { continuation in
            let state = state
            queue.async {
                Self.complete(continuation, action: action, state: state)
            }
        }
    }

    private static func complete<Value: Sendable>(
        _ continuation: CheckedContinuation<Value, any Error>,
        action: @Sendable (ReleaseState) throws -> Value,
        state: ReleaseState
    ) {
        do { continuation.resume(returning: try action(state)) } catch {
            continuation.resume(throwing: error)
        }
    }

    func dismissNotice(_ bundle: String) {
        let state = state
        queue.async {
            guard let file = state.dismissal else { return }

            do { try Data(bundle.utf8).write(to: file, options: .atomic) } catch {
                NativeLog.warn(NativeLog.bridge, "cannot remember update dismissal", error)
            }
        }
    }

    func close() {
        let state = state
        queue.async { state.close() }
    }
}

// This type's mutable state is exclusively accessed by ReleaseWorker.queue.
// It never contains a guest/interpreter handle or calls back into UIKit.
private final class ReleaseState: @unchecked Sendable {
    private let configuration: Data
    private let embedded: Data
    private var handle: OpaquePointer?
    private(set) var dismissal: URL?
    private var closed = false

    init(configuration: Data, embedded: Data) {
        self.configuration = configuration
        self.embedded = embedded
    }

    func open() throws -> OpaquePointer {
        guard !closed else { throw ReleaseFailure(message: "Release manager closed") }

        if let handle { return handle }
        let manager = FileManager.default
        var baseDirectory = try manager.url(
            for: .applicationSupportDirectory, in: .userDomainMask,
            appropriateFor: nil, create: true
        )

        #if os(macOS)

        if let bundleId = Bundle.main.bundleIdentifier, !bundleId.isEmpty {
            baseDirectory = baseDirectory.appendingPathComponent(bundleId, isDirectory: true)
        }

        #endif
        var directory = baseDirectory.appendingPathComponent("LeptosKitReleases", isDirectory: true)

        try manager.createDirectory(at: directory, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try directory.setResourceValues(values)

        let path = Data(directory.path.utf8)
        var error = lk_buffer()
        let raw = configuration.withUnsafeBytes { config in
            embedded.withUnsafeBytes { bundle in
                path.withUnsafeBytes { path in
                    lk_updates_open(
                        config.bindMemory(to: UInt8.self).baseAddress, config.count,
                        bundle.bindMemory(to: UInt8.self).baseAddress, bundle.count,
                        path.bindMemory(to: UInt8.self).baseAddress, path.count, &error
                    )
                }
            }
        }
        let failure = NativeBuffer(taking: error)

        guard let raw else {
            throw ReleaseFailure(message: try failure.utf8())
        }

        handle = raw
        dismissal = directory.appendingPathComponent("dismissed-notice")

        return raw
    }

    func observe<T: Decodable>(_ request: Data, as type: T.Type) throws -> T {
        let handle = try open()
        var report = lk_buffer()
        defer { lk_buffer_release(report) }
        try request.withUnsafeBytes { bytes in
            try check(
                lk_updates_observe_rollout(
                    handle, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, &report))
        }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase

        return try decoder.decode(type, from: copy(report))
    }

    func close() {
        if let handle { lk_updates_destroy(handle) }
        handle = nil
        closed = true
    }

    func check(_ status: Int32) throws {
        guard status >= 0 else {
            guard let handle else { throw ReleaseFailure(message: "Release manager unavailable") }
            throw ReleaseFailure(message: try NativeBuffer(taking: lk_updates_error(handle)).utf8())
        }
    }

    func copy(_ buffer: lk_buffer) -> Data {
        guard buffer.len > 0, let data = buffer.data else { return Data() }
        return Data(bytes: data, count: buffer.len)
    }
}
