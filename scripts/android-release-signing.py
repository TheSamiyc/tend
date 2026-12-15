"""Sign the generated Android project's release build with tend's key.

`tauri android init` creates src-tauri/gen/android fresh in CI, so this adds
the signing settings to its app/build.gradle.kts. The keystore path and
password come from the ANDROID_KEYSTORE_PATH and ANDROID_KEYSTORE_PASSWORD
environment variables at build time.
"""
import pathlib

path = pathlib.Path("src-tauri/gen/android/app/build.gradle.kts")
gradle = path.read_text()

signing = """    signingConfigs {
        create("release") {
            storeFile = System.getenv("ANDROID_KEYSTORE_PATH")?.let { file(it) }
            storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
            keyAlias = "tend"
            keyPassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
        }
    }
    buildTypes {"""
release = """getByName("release") {
            signingConfig = signingConfigs.getByName("release")"""

assert gradle.count("    buildTypes {") == 1, "buildTypes block not found"
assert gradle.count('getByName("release") {') == 1, "release build type not found"
gradle = gradle.replace("    buildTypes {", signing).replace('getByName("release") {', release)
path.write_text(gradle)
print("release signing added")
