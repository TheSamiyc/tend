// Plain-JVM tests for the Android app's logic that needs no Android device
// (files under src-tauri/gen/android that import nothing from Android).
// Run: gradle -p tests/android-logic test
plugins {
    kotlin("jvm") version "2.1.21"
}

repositories { maven("https://repo1.maven.org/maven2") }

dependencies {
    testImplementation(kotlin("test"))
}

sourceSets {
    main {
        kotlin {
            srcDir("../../src-tauri/gen/android/app/src/main/java")
            include("app/tend/planner/ReminderPlan.kt")
        }
    }
}


tasks.test { useJUnitPlatform() }
