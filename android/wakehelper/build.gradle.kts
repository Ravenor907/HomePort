plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "app.homeport.wakehelper"
    compileSdk = 37

    defaultConfig {
        applicationId = "app.homeport.wakehelper"
        // Android TV 8 and later.
        minSdk = 26
        targetSdk = 36
        versionCode = 5
        versionName = "0.5"
        // Many TVs run 32-bit apps even on 64-bit chips; x86 is for the TV emulator.
        ndk { abiFilters += listOf("armeabi-v7a", "arm64-v8a", "x86") }
    }

    // The same Rust library as the phone app (built by tools/build-android.sh).
    sourceSets.getByName("main").jniLibs.srcDirs("../app/src/main/jniLibs")

    signingConfigs {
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
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName("personal")
        }
    }

    buildFeatures { compose = true }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.19.1")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui")
    implementation("com.google.zxing:core:3.5.3")
}
