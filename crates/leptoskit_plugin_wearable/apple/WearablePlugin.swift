import Foundation
import LeptosKitBridge
#if canImport(HealthKit) && os(watchOS)
import HealthKit
#endif
#if canImport(CoreMotion) && os(watchOS)
import CoreMotion
#endif

/// Direct on-watch biometric sensor plugin for Apple Watch (watchOS).
///
/// Uses `HKWorkoutSession` + `HKLiveWorkoutBuilder` for continuous live wrist
/// biometrics (heart rate, active calories, distance, SpO2, respiratory rate),
/// `HKObserverQuery` + `enableBackgroundDelivery` for passive updates, and
/// `CMPedometer` for live steps and floors climbed.
///
/// Steps, floors, calories, and distance are amounts counted since the reading
/// before, though a workout and `CMPedometer` report running totals.
@MainActor
public final class WearablePlugin: NSObject, NativePlugin {
    public let name = "wearable"
    public let methods: [UInt32] = [0, 1, 2, 3, 4, 5, 6, 7]

    #if os(watchOS)
    private let healthStore = HKHealthStore()
    private let pedometer = CMPedometer()
    private var workoutSession: HKWorkoutSession?
    private var workoutBuilder: HKLiveWorkoutBuilder?
    private var observerQueries: [HKObserverQuery] = []
    private var passive: Passive?
    private var live: Live?
    private var buffer: [Data] = []
    private var dropped: UInt32 = 0
    private var waiters: [CheckedContinuation<Data, Error>] = []
    private var closed = false

    private static let maxBatch = 128
    /// Samples read at a time, so that a long gap never overflows the buffer.
    private nonisolated static let pageSize = 64

    /// One run of passive monitoring, and how far each type has been read.
    @MainActor
    private final class Passive {
        let predicate = HKQuery.predicateForSamples(withStart: Date(), end: nil, options: .strictStartDate)
        var anchors: [String: HKQueryAnchor] = [:]
        /// Types being read, and those written again meanwhile.
        var reading: [String: Bool] = [:]
    }

    /// One live session, and what of its totals has been passed on.
    @MainActor
    private final class Live {
        let mask: UInt32
        var totals: RunningTotals

        init(mask: UInt32, startMs: Int64) {
            self.mask = mask
            totals = RunningTotals(startMs: startMs)
        }
    }

    public override init() {
        super.init()
    }

    public func invoke(method: UInt32, payload: NativeBuffer) async throws -> Data {
        guard !closed else { throw PluginError.cancelled }
        let data = payload.withUnsafeBytes { Data($0) }
        switch method {
        case 0: return encodeCapabilities()
        case 1: return encodeU32(0) // HealthKit does not disclose read grant state.
        case 2:
            try await requestPermissions(mask: try readMask(data))
            return encodeU32(0)
        case 3:
            try await startPassive(mask: try readMask(data))
            return Data()
        case 4:
            stopPassive()
            return Data()
        case 5:
            try await startLive(data: data)
            return Data()
        case 6:
            stopLive()
            return Data()
        case 7:
            return try await nextBatch()
        default:
            throw PluginError.unavailable
        }
    }

    public func close() {
        closed = true
        stopPassive()
        stopLive()

        for waiter in waiters { waiter.resume(throwing: PluginError.cancelled) }
        waiters.removeAll()
    }

    private func encodeCapabilities() -> Data {
        let mask: UInt32 = (1 << 0) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7)
        let flags: UInt32 = 1 | 2 // passive + live workout sessions
        var out = Data()
        appendU32(&out, 2) // PlatformKind::WatchOs
        appendU32(&out, mask)
        appendU32(&out, flags)

        return out
    }

    private func requestPermissions(mask: UInt32) async throws {
        var readTypes = Set<HKObjectType>()

        if mask & (1 << 0) != 0,
           let heartRate = HKObjectType.quantityType(forIdentifier: .heartRate) {
            readTypes.insert(heartRate)
        }

        if mask & (1 << 2) != 0,
           let spo2 = HKObjectType.quantityType(forIdentifier: .oxygenSaturation) {
            readTypes.insert(spo2)
        }

        if mask & (1 << 3) != 0,
           let skinTemp = HKObjectType.quantityType(forIdentifier: .appleSleepingWristTemperature) {
            readTypes.insert(skinTemp)
        }

        if mask & (1 << 4) != 0,
           let steps = HKObjectType.quantityType(forIdentifier: .stepCount) {
            readTypes.insert(steps)
        }

        if mask & (1 << 5) != 0,
           let floors = HKObjectType.quantityType(forIdentifier: .flightsClimbed) {
            readTypes.insert(floors)
        }

        if mask & (1 << 6) != 0,
           let cal = HKObjectType.quantityType(forIdentifier: .activeEnergyBurned) {
            readTypes.insert(cal)
        }

        if mask & (1 << 7) != 0,
           let dist = HKObjectType.quantityType(forIdentifier: .distanceWalkingRunning) {
            readTypes.insert(dist)
        }
        let shareTypes: Set<HKSampleType> = [HKObjectType.workoutType()]
        try await healthStore.requestAuthorization(toShare: shareTypes, read: readTypes)
    }

    private func startPassive(mask: UInt32) async throws {
        stopPassive()
        let ids: [(UInt32, HKQuantityTypeIdentifier)] = [
            (1 << 0, .heartRate),
            (1 << 2, .oxygenSaturation),
            (1 << 3, .appleSleepingWristTemperature),
            (1 << 4, .stepCount),
            (1 << 5, .flightsClimbed),
            (1 << 6, .activeEnergyBurned),
            (1 << 7, .distanceWalkingRunning)
        ]
        let run = Passive()
        passive = run

        for (bit, identifier) in ids where mask & bit != 0 {
            guard let sampleType = HKObjectType.quantityType(forIdentifier: identifier) else { continue }
            let query = HKObserverQuery(
                sampleType: sampleType, predicate: nil
            ) { @Sendable [weak self] _, completion, _ in
                let delivery = Delivery(answer: completion)

                Task { @MainActor in
                    await self?.readNew(sampleType, run)
                    delivery.answer()
                }
            }
            observerQueries.append(query)
            healthStore.execute(query)
            do {
                try await healthStore.enableBackgroundDelivery(for: sampleType, frequency: .immediate)
            } catch {
                // Readings still arrive while the app runs.
                NativeLog.warn(
                    NativeLog.bridge,
                    "wearable: no background updates for \(identifier.rawValue): \(error.localizedDescription)"
                )
            }

            guard passive === run else { return }
        }
    }

    private func stopPassive() {
        for query in observerQueries {
            healthStore.stop(query)
        }

        observerQueries.removeAll()
        passive = nil
    }

    /// HealthKit's completion handler may be called from any thread.
    private struct Delivery: @unchecked Sendable {
        let answer: HKObserverQueryCompletionHandler
    }

    private func startLive(data: Data) async throws {
        guard data.count == 12 else { throw PluginError.invalidArgument }
        let mask = data.withUnsafeBytes {
            UInt32(littleEndian: $0.loadUnaligned(fromByteOffset: 0, as: UInt32.self))
        }
        let intervalMs = data.withUnsafeBytes {
            UInt32(littleEndian: $0.loadUnaligned(fromByteOffset: 4, as: UInt32.self))
        }
        let activityCode = data.withUnsafeBytes {
            UInt32(littleEndian: $0.loadUnaligned(fromByteOffset: 8, as: UInt32.self))
        }

        guard mask != 0, intervalMs >= 200 else { throw PluginError.invalidArgument }

        stopLive()
        let config = HKWorkoutConfiguration()
        config.activityType = Self.mapWorkoutActivity(activityCode)
        config.locationType = .unknown
        let session = try HKWorkoutSession(healthStore: healthStore, configuration: config)
        let builder = session.associatedWorkoutBuilder()
        builder.dataSource = HKLiveWorkoutDataSource(healthStore: healthStore, workoutConfiguration: config)
        builder.delegate = self

        workoutSession = session
        workoutBuilder = builder
        let now = Date()
        let run = Live(mask: mask, startMs: Int64(now.timeIntervalSince1970 * 1000))
        live = run
        session.startActivity(with: now)
        try await builder.beginCollection(at: now)

        guard live === run else { return }

        if (mask & ((1 << 4) | (1 << 5))) != 0, CMPedometer.isStepCountingAvailable() {
            pedometer.startUpdates(from: now) { @Sendable [weak self] data, _ in

                guard let data else { return }
                let endMs = Int64(data.endDate.timeIntervalSince1970 * 1000)
                let steps = data.numberOfSteps.doubleValue
                let floors = data.floorsAscended?.doubleValue ?? 0
                Task { @MainActor in
                    self?.enqueueTotal(run, kind: 4, total: steps, endMs: endMs)
                    self?.enqueueTotal(run, kind: 5, total: floors, endMs: endMs)
                }
            }
        }
    }

    private func stopLive() {
        pedometer.stopUpdates()
        let activeSession = workoutSession
        let activeBuilder = workoutBuilder
        workoutSession = nil
        workoutBuilder = nil
        live = nil
        activeSession?.end()

        if let activeBuilder {
            activeBuilder.endCollection(withEnd: Date()) { _, _ in
                activeBuilder.discardWorkout()
            }
        }
    }

    /// Passes on a live session's running total as what it adds.
    private func enqueueTotal(_ run: Live, kind: UInt32, total: Double, endMs: Int64) {
        guard live === run, run.mask & (1 << kind) != 0,

              let added = run.totals.added(kind: kind, total: total, endMs: endMs) else { return }

        if kind == 4 {
            enqueue(Self.encodeSteps(startMs: added.startMs, endMs: endMs, count: Int64(added.amount)))
        } else {
            enqueue(Self.encodeIntervalDouble(kind: kind, startMs: added.startMs, endMs: endMs, value: added.amount))
        }
    }

    /// Passes on every sample written since the last read of this type.
    private func readNew(_ type: HKQuantityType, _ run: Passive) async {
        let name = type.identifier

        guard run.reading[name] == nil else {
            run.reading[name] = true

            return
        }

        defer { run.reading[name] = nil }
        var more = true

        while more, passive === run {
            run.reading[name] = false
            // The app takes a full buffer in one batch; wait for it to.
            guard buffer.count <= Self.maxBatch - Self.pageSize else {
                try? await Task.sleep(for: .milliseconds(200))
                continue
            }

            guard let page = await newSamples(type, run) else { return }
            run.anchors[name] = page.anchor

            for reading in page.readings {
                enqueue(reading)
            }

            more = page.isFull || run.reading[name] == true
        }
    }

    private struct Page: @unchecked Sendable {
        let anchor: HKQueryAnchor?
        let readings: [Data]
        let isFull: Bool
    }

    private func newSamples(_ type: HKQuantityType, _ run: Passive) async -> Page? {
        await withCheckedContinuation { continuation in
            let query = HKAnchoredObjectQuery(
                type: type,
                predicate: run.predicate,
                anchor: run.anchors[type.identifier],
                limit: Self.pageSize
            ) { @Sendable _, samples, _, anchor, error in

                guard error == nil, let samples else {
                    continuation.resume(returning: nil)

                    return
                }

                continuation.resume(returning: Page(
                    anchor: anchor,
                    readings: samples.compactMap { ($0 as? HKQuantitySample).flatMap(Self.encodeQuantitySample) },
                    isFull: samples.count == Self.pageSize
                ))
            }
            healthStore.execute(query)
        }
    }

    private nonisolated static func encodeQuantitySample(_ sample: HKQuantitySample) -> Data? {
        let startMs = Int64(sample.startDate.timeIntervalSince1970 * 1000)
        let endMs = Int64(sample.endDate.timeIntervalSince1970 * 1000)
        switch sample.quantityType.identifier {
        case HKQuantityTypeIdentifier.heartRate.rawValue:
            let bpm = sample.quantity.doubleValue(for: HKUnit.count().unitDivided(by: .minute()))
            return encodeHeartRate(timeMs: endMs, bpm: bpm, accuracy: 4)
        case HKQuantityTypeIdentifier.oxygenSaturation.rawValue:
            let pct = sample.quantity.doubleValue(for: .percent()) * 100.0
            return encodeInstantDouble(kind: 2, timeMs: endMs, value: pct)
        case HKQuantityTypeIdentifier.appleSleepingWristTemperature.rawValue:
            let celsius = sample.quantity.doubleValue(for: .degreeCelsius())
            return encodeInstantDouble(kind: 3, timeMs: endMs, value: celsius)
        case HKQuantityTypeIdentifier.stepCount.rawValue:
            let steps = Int64(sample.quantity.doubleValue(for: .count()))
            return encodeSteps(startMs: startMs, endMs: endMs, count: steps)
        case HKQuantityTypeIdentifier.flightsClimbed.rawValue:
            let floors = sample.quantity.doubleValue(for: .count())
            return encodeIntervalDouble(kind: 5, startMs: startMs, endMs: endMs, value: floors)
        case HKQuantityTypeIdentifier.activeEnergyBurned.rawValue:
            let kcal = sample.quantity.doubleValue(for: .kilocalorie())
            return encodeIntervalDouble(kind: 6, startMs: startMs, endMs: endMs, value: kcal)
        case HKQuantityTypeIdentifier.distanceWalkingRunning.rawValue:
            let meters = sample.quantity.doubleValue(for: .meter())
            return encodeIntervalDouble(kind: 7, startMs: startMs, endMs: endMs, value: meters)
        default:
            return nil
        }
    }

    private static func mapWorkoutActivity(_ code: UInt32) -> HKWorkoutActivityType {
        switch code {
        case 1: .walking
        case 2: .running
        case 3: .cycling
        case 4: .swimming
        case 5: .hiking
        case 6: .traditionalStrengthTraining
        case 7: .yoga
        case 8: .highIntensityIntervalTraining
        case 9: .rowing
        case 10: .elliptical
        case 11: .stairClimbing
        case 12: .cardioDance
        case 13: .pilates
        case 14: .martialArts
        default: .other
        }
    }

    private func enqueue(_ reading: Data) {
        if buffer.count >= Self.maxBatch {
            buffer.removeFirst()
            dropped &+= 1
        }

        buffer.append(reading)

        if !waiters.isEmpty {
            let pending = waiters.removeFirst()
            pending.resume(returning: drainBatch())
        }
    }

    private func nextBatch() async throws -> Data {
        if !buffer.isEmpty || dropped > 0 {
            return drainBatch()
        }

        return try await withCheckedThrowingContinuation { continuation in
            waiters.append(continuation)
        }
    }

    private func drainBatch() -> Data {
        var out = Data()
        appendU32(&out, dropped)
        appendU32(&out, UInt32(buffer.count))
        dropped = 0

        for item in buffer {
            out.append(item)
        }

        buffer.removeAll()

        return out
    }

    private func readMask(_ data: Data) throws -> UInt32 {
        guard data.count == 4 else { throw PluginError.invalidArgument }
        let mask = data.withUnsafeBytes { UInt32(littleEndian: $0.loadUnaligned(as: UInt32.self)) }

        guard mask != 0 else { throw PluginError.invalidArgument }

        return mask
    }

    private nonisolated static func encodeHeartRate(timeMs: Int64, bpm: Double, accuracy: UInt32) -> Data {
        var out = Data()
        appendU32(&out, 0)
        appendI64(&out, timeMs)
        appendF64(&out, bpm)
        appendU32(&out, accuracy)

        return out
    }

    private nonisolated static func encodeInstantDouble(kind: UInt32, timeMs: Int64, value: Double) -> Data {
        var out = Data()
        appendU32(&out, kind)
        appendI64(&out, timeMs)
        appendF64(&out, value)

        return out
    }

    private nonisolated static func encodeSteps(startMs: Int64, endMs: Int64, count: Int64) -> Data {
        var out = Data()
        appendU32(&out, 4)
        appendI64(&out, startMs)
        appendI64(&out, endMs)
        appendI64(&out, count)

        return out
    }

    private nonisolated static func encodeIntervalDouble(
        kind: UInt32, startMs: Int64, endMs: Int64, value: Double
    ) -> Data {
        var out = Data()
        appendU32(&out, kind)
        appendI64(&out, startMs)
        appendI64(&out, endMs)
        appendF64(&out, value)

        return out
    }
    #else
    public override init() {
        super.init()
    }

    public func invoke(method: UInt32, payload: NativeBuffer) async throws -> Data {
        _ = payload.withUnsafeBytes { $0.count }

        if method == 0 {
            var out = Data()
            appendU32(&out, 0) // Unsupported on non-watchOS Apple hosts
            appendU32(&out, 0)
            appendU32(&out, 0)

            return out
        }

        if method == 1 {

            return encodeU32(4) // Unsupported
        }

        throw PluginError.unavailable
    }
    #endif
}

#if os(watchOS)
extension WearablePlugin: @preconcurrency HKLiveWorkoutBuilderDelegate {
    public func workoutBuilder(
        _ workoutBuilder: HKLiveWorkoutBuilder,
        didCollectDataOf collectedTypes: Set<HKSampleType>
    ) {
        guard let live, workoutBuilder === self.workoutBuilder else { return }
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)

        for sampleType in collectedTypes {
            guard let quantityType = sampleType as? HKQuantityType,
                  let stats = workoutBuilder.statistics(for: quantityType) else { continue }
            switch quantityType.identifier {
            case HKQuantityTypeIdentifier.heartRate.rawValue where live.mask & (1 << 0) != 0:
                if let bpm = stats.mostRecentQuantity()?.doubleValue(for: HKUnit.count().unitDivided(by: .minute())) {
                    enqueue(Self.encodeHeartRate(timeMs: nowMs, bpm: bpm, accuracy: 4))
                }
            case HKQuantityTypeIdentifier.activeEnergyBurned.rawValue:
                if let kcal = stats.sumQuantity()?.doubleValue(for: .kilocalorie()) {
                    enqueueTotal(live, kind: 6, total: kcal, endMs: nowMs)
                }
            case HKQuantityTypeIdentifier.distanceWalkingRunning.rawValue:
                if let meters = stats.sumQuantity()?.doubleValue(for: .meter()) {
                    enqueueTotal(live, kind: 7, total: meters, endMs: nowMs)
                }
            default: break
            }
        }
    }

    public func workoutBuilderDidCollectEvent(_ workoutBuilder: HKLiveWorkoutBuilder) {}
}
#endif

private func encodeU32(_ value: UInt32) -> Data {
    var out = Data()
    appendU32(&out, value)

    return out
}

private func appendU32(_ out: inout Data, _ value: UInt32) {
    var encoded = value.littleEndian
    withUnsafeBytes(of: &encoded) { out.append(contentsOf: $0) }
}

private func appendI64(_ out: inout Data, _ value: Int64) {
    var encoded = value.littleEndian
    withUnsafeBytes(of: &encoded) { out.append(contentsOf: $0) }
}

private func appendF64(_ out: inout Data, _ value: Double) {
    var encoded = value.bitPattern.littleEndian
    withUnsafeBytes(of: &encoded) { out.append(contentsOf: $0) }
}
