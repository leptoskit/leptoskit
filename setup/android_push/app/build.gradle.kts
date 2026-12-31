plugins { id("com.android.application") version "9.0.1" }

// The notifications plugin as apps get it, and no Firebase.
android {
    namespace = "dev.leptoskit.pushcheck"
    compileSdk = 36
    defaultConfig {
        applicationId = "dev.leptoskit.pushcheck"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "1"
    }
    sourceSets["main"].kotlin.directories +=
        listOf(
            "../../../crates/leptoskit_bridge_ffi/android",
            "../../../crates/leptoskit_plugin_notifications/android",
        )
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies { implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2") }
