// swift-tools-version:6.0
import PackageDescription

#if os(macOS)
let controllerTargets: [Target] = [
    .target(
        name: "LeptosKitMacControllers",
        dependencies: ["LeptosKitBridge"],
        path: ".",
        exclude: [
            "Cargo.toml", "apple", "apple-tests", "include", "harmonyos", "tests",
            "android", "benches", "android-tests", "async-host-tests",
            "apple-worker-tests", "src", "controller-tests", "ios-controls",
            "mobile/LeptosKitView.kt", "mobile/WidgetStyle.swift", "mobile/NativeReleases.kt",
            "mobile/WidgetTextStyle.swift", "mobile/WidgetImageStyle.swift", "mobile/WidgetAccessibility.swift",
            "mobile/NativeReleases.swift", "mobile/LeptosKitApplicationView.kt",
            "mobile/MobileWidgetRenderer.swift", "mobile/MobileWidgetControls.swift", "mobile/DevtoolsPanel.swift",
            "mobile/MobileOverlayView.swift", "mobile/MobileOverlayPanel.swift",
            "mobile/LeptosKitViewController.swift",
            "mobile/MobileApplicationChrome.swift", "desktop/LeptosKitMacViewController.swift",
            "mobile/NativeAppFactory.swift", "mobile/NativeAppRuntime.swift", "mobile/NativeGuestRuntime.swift",
            "mobile/NativeRustWorker.kt", "mobile/NativeRustAsync.kt", "mobile/NativeApp.kt",
            "mobile/NativeRiveAnimator.kt", "mobile/NativeScene3d.kt", "mobile/NativeVideo.kt",
            "mobile/NativeCamera.kt", "mobile/NativeMap.kt", "mobile/NativeLivePhoto.kt",
            "mobile/NativeApplicationTeardown.kt", "mobile/NativePluginJobs.kt",
            "mobile/NativeServiceOwner.kt", "mobile/NativeTextMeasurer.kt", "mobile/NativeFonts.kt",
            "mobile/NativeWidgetProps.kt", "mobile/NativeWidgetRenderer.kt", "mobile/RenderBatch.kt",
            "mobile/NativeOverlayView.kt", "mobile/NativeAccessibility.kt",
            "mobile/LeptosKitApplicationController.swift", "mobile/app.cpp",
            "mobile/MobileApplicationTeardown.swift", "mobile/NativeDevelopmentGuests.swift",
            "mobile/NativeDevelopmentGuests.kt", "mobile/NativeDevtoolsPanel.kt", "mobile/NativeHeadlessGuest.kt",
            "mobile/MobileApplicationDevelopment.swift",
            "mobile/MobileApplicationGuests.swift"
        ],
        sources: [
            "mobile/NativeRive.swift", "mobile/NativeScene3d.swift", "mobile/NativeVideo.swift",
            "mobile/NativeCamera.swift", "mobile/NativeMap.swift", "mobile/NativeLivePhoto.swift",
            "mobile/DevtoolsOverlay.swift",
            "desktop/MacWidgetRenderer.swift", "desktop/MacWidgetAccessibility.swift",
            "desktop/MacWidgetControls.swift",
            "desktop/MacTextLabel.swift", "desktop/MacScrollView.swift", "desktop/MacPointer.swift",
            "desktop/MacOverlayView.swift", "desktop/MacStatusPanel.swift",
            "desktop/MacTablePart.swift", "mobile/TableParts.swift",
            "mobile/RenderTransaction.swift", "mobile/BinaryTransaction.swift",
            "mobile/WidgetProps.swift", "mobile/NativeFonts.swift", "mobile/WidgetMotion.swift",
            "mobile/LayerMotion.swift",
            "mobile/ExitingViews.swift",
            "mobile/ScrollTracker.swift",
            "mobile/NativeRequestExecutor.swift", "mobile/NativeRustWorker.swift",
            "mobile/NativeRustAsync.swift"
        ]
    ),
    .testTarget(
        name: "LeptosKitMacControllerTests",
        dependencies: ["LeptosKitMacControllers"],
        path: "controller-tests"
    )
]
#else
let controllerTargets: [Target] = []
#endif

let package = Package(
    name: "LeptosKitBridge",
    platforms: [.macOS(.v14), .iOS(.v17), .watchOS(.v10)],
    products: [.library(name: "LeptosKitBridge", targets: ["LeptosKitBridge"])],
    targets: [
        .systemLibrary(name: "CLeptosKitBridge", path: "include"),
        .target(
            name: "LeptosKitBridge",
            dependencies: ["CLeptosKitBridge"],
            path: "apple",
            linkerSettings: [
                .linkedLibrary("leptoskit_bridge_ffi"),
                .linkedLibrary("c++", .when(platforms: [.macOS, .iOS, .watchOS]))
            ]
        ),
        .testTarget(
            name: "LeptosKitBridgeTests",
            dependencies: ["LeptosKitBridge", "WorkerTest"],
            path: "apple-tests"
        ),
        .target(
            name: "WorkerTest",
            path: "apple-worker-tests",
            exclude: ["WorkerLifecycle.swift", "workers.cpp"],
            sources: ["callbacks.cpp"],
            publicHeadersPath: "."
        )
    ] + controllerTargets,
    cxxLanguageStandard: .cxx17
)
