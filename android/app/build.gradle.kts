plugins {
    id("com.android.application")
}

android {
    namespace = "app.homeport"
    compileSdk = 37

    defaultConfig {
        applicationId = "app.homeport"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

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
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("personal")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.19.1")
    implementation("androidx.appcompat:appcompat:1.8.0")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
}
