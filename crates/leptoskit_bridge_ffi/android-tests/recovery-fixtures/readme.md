# Controlled JVM application recovery tests

`ServiceRecoveryTest.kt` executes production `LeptosKitApplicationView` and `LeptosKitView` methods with deterministic native service completion. `QuietUpdatesTest.kt` drives the production `NativeQuietUpdates` session and the same application view methods through quiet code push: one launch, confirmation and background check per process across recreated Activities, staging without replacing or relaunching the running guest, a failed check, the next cold launch, and a cold-start trial that fails and rolls back. Its update store is a deterministic `NativeReleaseStore` whose answers arrive only when the test delivers them.

Compile production Kotlin against the actual Android platform JAR and coroutines with warnings denied. Compile these Java boundary doubles against that same Android JAR. Compile each test separately with those classes first on the classpath and the production JAR as a Kotlin friend path. Run `dev.leptoskit.mobile.ServiceRecoveryTestKt` or `dev.leptoskit.mobile.QuietUpdatesTestKt` with the boundary classes first.

For the installed identity checks in `QuietUpdatesTest.kt`, extract `org/json/*` from Android Studio's `plugins/design-tools/lib/layoutlib.jar` into the boundary classes directory. This runs Android's JSON parser instead of the SDK stubs. The tests supply package metadata and verify that mismatches cannot open or reuse the store, start a staged guest or admit protected work.

The doubles replace owner-loop identity, child-removal accounting, status text, enabled state, the application view's own background, and logcat. Unsafe allocation bypasses Android constructors. No production lifecycle method is copied. The closed update-store sentinel proves that rejection is reached after joined errors without doing native update-store work.

These are controlled JVM tests. They do not establish APK execution, real Android Looper dispatch, rendering, accessibility, update-store persistence, or a real Rust AppService journey, and they never draw the quiet update notice. Those require generated application integration tests.
