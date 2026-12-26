plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "app.homeport"
    compileSdk = 37

    defaultConfig {
        applicationId = "app.homeport"
        minSdk = 26
        targetSdk = 36
        // -PversionCodeOverride / -PversionNameOverride: test builds only (e.g. a pretend newer version).
        versionCode = (project.findProperty("versionCodeOverride") as String?)?.toInt() ?: 20
        versionName = (project.findProperty("versionNameOverride") as String?) ?: "0.20"
        // Where updates are listed. -PupdateUrl=http://10.0.2.2:8000/latest.json points a test build at a local server.
        val updateUrl = (project.findProperty("updateUrl") as String?)
            ?: "https://github.com/Ravenor907/HomePort-updates/releases/latest/download/latest.json"
        buildConfigField("String", "UPDATE_URL", "\"$updateUrl\"")
        // Plain http only for such a test server.
        manifestPlaceholders["cleartext"] = updateUrl.startsWith("http://").toString()
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

    // The updater, shared with the Wake Helper.
    sourceSets.getByName("main").kotlin.srcDirs("../shared/kotlin")

    signingConfigs {
        // A personal signing key kept outside the repository (created by tools/build-android.sh).
        create("personal") {
            val ks = file(System.getenv("HOMEPORT_KEYSTORE") ?: "${System.getProperty("user.home")}/.config/homeport/android-signing.keystore")
            if (ks.exists()) {
                storeFile = ks
                storePassword = System.getenv("HOMEPORT_KEYSTORE_PASSWORD") ?: ""
                keyAlias = "homeport"
                keyPassword = System.getenv("HOMEPORT_KEYSTORE_PASSWORD") ?: ""
            }
        }
    }

    buildTypes {
        // The debug build IS the owner's app now: same package (app.homeport) and
        // label, so it replaces the release app and later builds update it in
        // place (pairing survives). -PdevTwin brings back the side-by-side
        // test copy (app.homeport.dev) for when two versions must coexist.
        debug {
            if (project.hasProperty("devTwin")) {
                applicationIdSuffix = ".dev"
                versionNameSuffix = "-dev"
                manifestPlaceholders["appLabel"] = "Homeport test"
            } else {
                manifestPlaceholders["appLabel"] = "Homeport"
            }
        }
        release {
            manifestPlaceholders["appLabel"] = "Homeport"
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName("personal")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    // Unit tests run on the PC with Robolectric: real Android code, no phone or emulator.
    testOptions { unitTests.isIncludeAndroidResources = true }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.19.1")
    implementation("androidx.appcompat:appcompat:1.8.0")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.0")
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.18.1")
}
