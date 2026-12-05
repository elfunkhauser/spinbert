buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        classpath("com.android.tools.build:gradle:9.3.1")
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.2.10")
    }
}

allprojects {
    repositories {
        google()
        mavenCentral()
    }
}

project(":tauri-plugin-barcode-scanner") {
    plugins.withId("com.android.library") {
        // This bundles the model and supplies its own version of Play Services' barcode API.
        dependencies.add("implementation", "com.google.mlkit:barcode-scanning:17.3.0")
    }
}

tasks.register("clean").configure {
    delete("build")
}
