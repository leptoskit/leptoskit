// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "LeptosKitHomeWidgets",
    platforms: [.macOS(.v14), .iOS(.v17)],
    products: [.library(name: "LeptosKitHomeWidgets", targets: ["LeptosKitHomeWidgets"])],
    dependencies: [.package(path: "../leptoskit_bridge_ffi")],
    targets: [
        // What the app and its widget extension both read and write.
        .target(name: "LeptosKitWidgetContent", path: "apple-widgets/Content"),
        .target(
            name: "LeptosKitHomeWidgets",
            dependencies: [
                "LeptosKitWidgetContent",
                .product(name: "LeptosKitBridge", package: "leptoskit_bridge_ffi")
            ],
            path: "apple"
        ),
        // The build compiles these sources into each app's widget extension
        // instead of linking them: Xcode finds the App Intent behind a
        // widget's buttons only in the extension's own sources. The target is
        // here so the package's tests cover them.
        .target(
            name: "LeptosKitWidgetExtension",
            dependencies: ["LeptosKitWidgetContent"],
            path: "apple-widgets/Extension"
        ),
        .testTarget(
            name: "LeptosKitHomeWidgetsTests",
            dependencies: [
                "LeptosKitHomeWidgets", "LeptosKitWidgetContent", "LeptosKitWidgetExtension"
            ],
            path: "apple-tests"
        )
    ]
)
