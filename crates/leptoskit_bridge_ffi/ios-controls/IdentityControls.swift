import Foundation

/// The same inputs drive the macOS unit test and the UIKit store counters.
enum IdentityControls {
    static let package = "dev.leptoskit.join-controls"
    /// The gate is shared with Mac apps, and each accepts only its own releases.
    #if os(macOS)
    static let platform = "macos"
    private static let otherPlatform = "ios"
    #else
    static let platform = "ios"
    private static let otherPlatform = "macos"
    #endif
    static let valid = """
        {"enabled":true,"runtime":{"host":{"platform":"\(platform)"}},
         "track":{"package_id":"dev.leptoskit.join-controls","native_version":"1.0.0","native_build":1,
                  "logical_channel":"milestone","distribution":"internal"}}
        """
    static let rejected = [
        valid.replacingOccurrences(of: package, with: "dev.leptoskit.other"),
        valid.replacingOccurrences(of: "1.0.0", with: "1.0.1"),
        valid.replacingOccurrences(of: platform, with: "android"),
        valid.replacingOccurrences(of: platform, with: otherPlatform),
        valid.replacingOccurrences(of: "package_id", with: "missing"),
        valid.replacingOccurrences(of: "runtime", with: "missing"),
        #"{"enabled":true,"track":{}}"#,
        #"{"enabled":true,"track":[]}"#,
        #"{"enabled":true,"channel":"native-v1-missing"}"#,
        "{"
    ] + ["2", "1.0", "true", "null", #""1""#].map { value in
        valid.replacingOccurrences(of: #""native_build":1"#, with: #""native_build":"# + value)
    }
}

#if os(macOS)
@main
extension IdentityControls {
    static func main() {
        let info = ["CFBundleShortVersionString": "1.0.0", "CFBundleVersion": "1"]
        func mode(_ json: String, development: Bool = false) -> MobileUpdateMode {
            MobileUpdateMode.resolve(Data(json.utf8), development: development, package: package, info: info)
        }

        precondition(mode(valid) == .quiet)
        precondition(mode(valid, development: true) == .quiet)
        for json in rejected {
            precondition(mode(json) == .blocked && mode(json, development: true) == .blocked)
        }
        let data = Data(valid.utf8)
        precondition(MobileUpdateMode.resolve(data, development: false, package: nil, info: info) == .blocked)
        precondition(MobileUpdateMode.resolve(data, development: false, package: package, info: nil) == .blocked)
        for key in info.keys {
            var missing = info
            missing[key] = nil
            let result = MobileUpdateMode.resolve(data, development: false, package: package, info: missing)
            precondition(result == .blocked)
        }
        precondition(mode(#"{"enabled":false,"track":{}}"#) == .disabled)
        precondition(mode(#"{"enabled":true}"#) == .legacy)
        precondition(mode(#"{"enabled":true,"track":"production"}"#) == .legacy)
        precondition(mode(#"{"enabled":true}"#, development: true) == .disabled)
        print("PASS iOS installed identity, \(rejected.count) mismatches, unreadable metadata, disabled and legacy")
    }
}
#endif
