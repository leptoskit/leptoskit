#if canImport(HealthKit) && (os(iOS) || os(watchOS))
import HealthKit
import LeptosKitBridge

/// The HealthKit side of the wire's data type codes and errors.
enum HealthKitTypes {
    /// The type to ask permission for.
    static func object(_ code: Int) -> HKObjectType {
        if code == HealthWire.exercise { return HKObjectType.workoutType() }
        if code == HealthWire.sleep, let type = HKObjectType.categoryType(forIdentifier: .sleepAnalysis) {
            return type
        }
        guard let type = HKObjectType.quantityType(forIdentifier: quantityIdentifier(code)) else {
            preconditionFailure("unsupported health type code \(code)")
        }

        return type
    }

    /// The type to query.
    static func sample(_ code: Int) -> HKSampleType {
        guard let type = object(code) as? HKSampleType else {
            preconditionFailure("unsupported health type code \(code)")
        }

        return type
    }

    private static func quantityIdentifier(_ code: Int) -> HKQuantityTypeIdentifier {
        switch code {
        case HealthWire.heartRate: .heartRate
        case HealthWire.restingHeartRate: .restingHeartRate
        case HealthWire.hrvSdnn: .heartRateVariabilitySDNN
        case HealthWire.steps: .stepCount
        case HealthWire.oxygenSaturation: .oxygenSaturation
        case HealthWire.respiratoryRate: .respiratoryRate
        case HealthWire.skinTemperature: .appleSleepingWristTemperature
        case HealthWire.activeCalories: .activeEnergyBurned
        case HealthWire.distance: .distanceWalkingRunning
        case HealthWire.floorsClimbed: .flightsClimbed
        default: preconditionFailure("unsupported health type code \(code)")
        }
    }

    /// What a failed query means for the app. HealthKit's data is encrypted
    /// while the device is locked, so reads then fail as unavailable and work
    /// again after it is unlocked.
    static func failure(_ error: any Error) -> PluginError {
        switch (error as? HKError)?.code {
        case .errorAuthorizationNotDetermined, .errorAuthorizationDenied, .errorRequiredAuthorizationDenied:
            .permissionDenied
        case .errorDatabaseInaccessible: .unavailable
        default: .native
        }
    }
}
#endif
