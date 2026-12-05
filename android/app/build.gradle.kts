plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Push (#31, docs/PUSH.md): Firebase Cloud Messaging is built in only when the Firebase project's
// google-services.json is here. Without it the app builds, runs and tests the same, with
// src/nofcm's do-nothing FcmBridge in place of src/fcm's, and never registers for push.
val fcm = file("google-services.json").exists()
if (fcm) apply(plugin = "com.google.gms.google-services")

android {
    namespace = "dev.donut"
    compileSdk = 35
    defaultConfig {
        applicationId = "com.marchvector.donut"
        minSdk = 28
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        // UI tests (scripts/android-ui-tests.sh, docs/TESTING.md): the testsshd port, pin and
        // scenario arrive as instrumentation arguments.
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        buildConfigField("boolean", "FCM", fcm.toString())
        manifestPlaceholders["fcmEnabled"] = fcm.toString()
    }
    sourceSets["main"].java.srcDir(if (fcm) "src/fcm/java" else "src/nofcm/java")
    // BuildConfig.DEBUG gates the UI-test hooks (TestHooks.kt): a release build ignores them.
    buildFeatures { compose = true; buildConfig = true }
    testOptions { animationsDisabled = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    // SnapshotDiff.kt is shared: the instrumentation tests compare screenshots with it, and the
    // JVM unit tests (testDebugUnitTest, no device) test it. The screenshot goldens ship in the
    // test APK's assets (src/androidTest/assets/goldens/<device>/).
    sourceSets {
        getByName("test").java.srcDir("src/sharedTest/java")
        getByName("androidTest").java.srcDir("src/sharedTest/java")
    }
}

dependencies {
    implementation("net.java.dev.jna:jna:5.15.0@aar")
    implementation(platform("androidx.compose:compose-bom:2024.12.01"))
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.fragment:fragment-ktx:1.8.5")
    implementation("androidx.appcompat:appcompat:1.7.0")
    if (fcm) {
        implementation(platform("com.google.firebase:firebase-bom:33.7.0"))
        implementation("com.google.firebase:firebase-messaging")
    }

    androidTestImplementation(platform("androidx.compose:compose-bom:2024.12.01"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
    // API 37 dropped InputManager.getInstance(), which Espresso before 3.7 calls on every input.
    androidTestImplementation("androidx.test.espresso:espresso-core:3.7.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test:rules:1.7.0")
    androidTestImplementation("androidx.test:core-ktx:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test.uiautomator:uiautomator:2.3.0")
    // AccessibilityUITests: Google's Accessibility Test Framework (the checks behind Espresso's
    // AccessibilityChecks), run over the window's accessibility tree.
    androidTestImplementation("com.google.android.apps.common.testing.accessibility.framework:accessibility-test-framework:4.1.1")

    // ATF needs Guava on the compile classpath (its own dependency on it is runtime-only).
    androidTestImplementation("com.google.guava:guava:31.1-android")

    testImplementation("junit:junit:4.13.2")
}
