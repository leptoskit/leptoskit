// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "LeptosKitAccessibility",
    platforms: [.macOS(.v14), .iOS(.v17)],
    products: [.library(name: "LeptosKitAccessibility", targets: ["LeptosKitAccessibility"])],
    dependencies: [.package(path: "../leptoskit_bridge_ffi")],
    targets: [
        .target(
            name: "LeptosKitAccessibility",
            dependencies: [.product(name: "LeptosKitBridge", package: "leptoskit_bridge_ffi")],
            path: "apple"
        ),
        .testTarget(
            name: "LeptosKitAccessibilityTests",
            dependencies: [
                "LeptosKitAccessibility", .product(name: "LeptosKitBridge", package: "leptoskit_bridge_ffi")
            ],
            path: "apple-tests"
        )
    ]
)
