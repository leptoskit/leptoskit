#if canImport(HealthKit) && (os(iOS) || os(watchOS))
import Foundation
import HealthKit
import LeptosKitBridge

/// Hears from HealthKit when data is written, also while the app is in the
/// background, and passes it on to one waiting caller.
///
/// HealthKit wants every background delivery answered. It is answered when the
/// caller waits again, which says the earlier change has been dealt with, or
/// after ``answerWithin`` when nothing is waiting, as when HealthKit started
/// the app with no screen.
@MainActor
final class HealthUpdates {
    static let shared = HealthUpdates()

    /// How long the system is kept from suspending the app for one delivery.
    private static let answerWithin: Duration = .seconds(20)
    /// One sync writes many types; waiting a moment reports them together.
    private static let settle: Duration = .seconds(1)
    private static let savedTypes = "dev.leptoskit.health.updates"

    private let store = HKHealthStore()
    private var watched: [Int: HKObserverQuery] = [:]
    private var changed: Set<Int> = []
    private var waiter: CheckedContinuation<Set<Int>, any Error>?
    private var settling = false
    private var unanswered: [UUID: HKObserverQueryCompletionHandler] = [:]

    private init() {}

    /// Watches the types saved by an earlier run of the app.
    func resumeAtLaunch() {
        for code in UserDefaults.standard.array(forKey: Self.savedTypes) as? [Int] ?? []
        where HealthWire.appleTypes & (1 << UInt32(code)) != 0 {
            watch(code)
        }
    }

    /// Waits until any of `types` is written or deleted, and answers which.
    /// The first call for a type answers at once, since anything may have
    /// happened before.
    func nextChange(of types: Set<Int>) async throws -> Set<Int> {
        guard waiter == nil else { throw PluginError.busy }
        answerDeliveries()

        for (code, query) in watched where !types.contains(code) {
            forget(code, query)

            store.disableBackgroundDelivery(for: HealthKitTypes.sample(code)) { _, _ in }
        }

        changed.formIntersection(types)

        for code in types {
            watch(code)
        }

        UserDefaults.standard.set(types.sorted(), forKey: Self.savedTypes)

        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in

                if Task.isCancelled {
                    continuation.resume(throwing: PluginError.cancelled)

                    return
                }

                waiter = continuation
                reportWhenSettled()
            }
        } onCancel: {
            Task { @MainActor in self.cancelWaiting() }
        }
    }

    func cancelWaiting() {
        waiter?.resume(throwing: PluginError.cancelled)
        waiter = nil
    }

    /// Observes one type, here and in the background. Without the background
    /// delivery entitlement only changes made while the app runs are heard.
    private func watch(_ code: Int) {
        guard watched[code] == nil else { return }
        let type = HealthKitTypes.sample(code)
        let query = HKObserverQuery(sampleType: type, predicate: nil) { @Sendable [weak self] _, answer, error in
            let failure = error.map(HealthKitTypes.failure)
            let delivery = Delivery(answer: answer)
            Task { @MainActor in self?.heard(code, delivery, failure) }
        }
        watched[code] = query
        store.execute(query)

        store.enableBackgroundDelivery(for: type, frequency: .immediate) { @Sendable enabled, error in

            if !enabled {
                NativeLog.warn(
                    NativeLog.bridge,
                    "health: no background updates for \(type.identifier): \(error?.localizedDescription ?? "refused")"
                )
            }
        }
    }

    private func heard(_ code: Int, _ delivery: Delivery, _ failure: PluginError?) {
        if let failure {
            // HealthKit has ended this query; the next wait starts another.
            delivery.answer()
            watched[code] = nil

            if watched.isEmpty {
                waiter?.resume(throwing: failure)
                waiter = nil
            }

            return
        }

        changed.insert(code)

        let id = UUID()
        unanswered[id] = delivery.answer
        Task {
            try? await Task.sleep(for: Self.answerWithin)
            unanswered.removeValue(forKey: id)?()
        }
        reportWhenSettled()
    }

    private func reportWhenSettled() {
        guard waiter != nil, !changed.isEmpty, !settling else { return }
        settling = true
        Task {
            try? await Task.sleep(for: Self.settle)
            settling = false

            guard let waiter else { return }
            self.waiter = nil
            let types = changed
            changed.removeAll()
            waiter.resume(returning: types)
        }
    }

    private func answerDeliveries() {
        for answer in unanswered.values {
            answer()
        }

        unanswered.removeAll()
    }

    private func forget(_ code: Int, _ query: HKObserverQuery) {
        store.stop(query)
        watched[code] = nil
    }

    /// HealthKit's completion handler may be called from any thread.
    private struct Delivery: @unchecked Sendable {
        let answer: HKObserverQueryCompletionHandler
    }
}
#endif
