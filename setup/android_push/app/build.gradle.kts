plugins { id("com.android.application") version "9.0.1" }

// Not one library: only what Android itself has.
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
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
