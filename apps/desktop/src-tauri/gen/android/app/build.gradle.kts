import groovy.json.JsonSlurper
import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("rust")
}

val tauriProperties = Properties().apply {
    val propFile = file("tauri.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

// Local, git-ignored release signing; without it release APKs stay unsigned.
val keystoreProperties = Properties().apply {
    val propFile = rootProject.file("keystore.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

// Resolve the Java sources and TLS verifier version from the same Cargo graph as the host.
val metadata = providers.exec {
    workingDir(rootDir)
    commandLine("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", "aarch64-linux-android")
}.standardOutput.asText.get()
val packages = (JsonSlurper().parseText(metadata) as Map<*, *>)["packages"] as List<*>
val crates = packages.filterIsInstance<Map<*, *>>().associateBy { it["name"] }
val btleplug = File(crates.getValue("btleplug").get("manifest_path").toString()).parentFile
val verifierVersion = crates.getValue("rustls-platform-verifier-android")["version"]

repositories {
    maven("https://raw.githubusercontent.com/rustls/rustls-platform-verifier/maven-archive/android-release-support/maven") {
        content { includeGroup("org.rustls") }
    }
}

// btleplug 0.13.4 deduplicates its Rust inventory and looks up Android handles by UUID.
val javaSources = btleplug.resolve("src/droidplug/java/src/main/java")
val guardedBluetooth = tasks.register<Sync>("prepareBluetoothSources") {
    val lookup = "private BluetoothGattCharacteristic getCharacteristicByUuid(UUID uuid) {"
    val source = javaSources
    from(source)
    into(layout.buildDirectory.dir("generated/bluetooth"))
    filesMatching("**/Peripheral.java") {
        filter { line: String ->
            if (line.trim() == lookup) line + "\n        ControlInventory.check(uuid, this.getCharacteristics(), BluetoothGattCharacteristic::getUuid);"
            else line
        }
    }
    doFirst {
        check(source.walkTopDown().single { it.name == "Peripheral.java" }.readLines().count { it.trim() == lookup } == 1) {
            "Review the Android control inventory guard after the btleplug update."
        }
    }
}
tasks.named("preBuild").configure { dependsOn(guardedBluetooth) }

android {
    sourceSets["main"].java.srcDir(layout.buildDirectory.dir("generated/bluetooth").get().asFile)
    compileSdk = 37
    namespace = "io.github.elfunkhauser.yeetletics"
    defaultConfig {
        manifestPlaceholders["usesCleartextTraffic"] = "false"
        applicationId = "io.github.elfunkhauser.yeetletics"
        minSdk = 26
        targetSdk = 37
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "1").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.0")
    }
    if (!keystoreProperties.isEmpty) {
        signingConfigs.create("release") {
            storeFile = file(keystoreProperties.getProperty("storeFile"))
            storePassword = keystoreProperties.getProperty("password")
            keyAlias = keystoreProperties.getProperty("keyAlias")
            keyPassword = keystoreProperties.getProperty("password")
        }
    }
    buildTypes {
        getByName("debug") {
            manifestPlaceholders["usesCleartextTraffic"] = "true"
            isDebuggable = true
            isJniDebuggable = true
            isMinifyEnabled = false
            packaging {
                jniLibs.keepDebugSymbols.add("*/arm64-v8a/*.so")
                jniLibs.keepDebugSymbols.add("*/armeabi-v7a/*.so")
                jniLibs.keepDebugSymbols.add("*/x86/*.so")
                jniLibs.keepDebugSymbols.add("*/x86_64/*.so")
            }
        }
        getByName("release") {
            signingConfig = signingConfigs.findByName("release")
            optimization {
               enable = true
            }
            proguardFiles(
                *fileTree(".") {
                  include("**/*.pro")
                  exclude("build/**")
                }.files.toTypedArray()
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
    buildFeatures {
        buildConfig = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

rust {
    rootDirRel = "../../../"
}

dependencies {
    implementation("org.rustls:rustls-platform-verifier:$verifierVersion")
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.4")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.5.0")
}

apply(from = file("tauri.build.gradle.kts"))
