buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        classpath("com.android.tools.build:gradle:9.5.2")
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.2.10")
    }
}

val verifierPackage = file("../../Cargo.lock").readText()
    .split("[[package]]")
    .firstOrNull { it.contains("""name = "rustls-platform-verifier-android"""") }
    ?: error("rustls-platform-verifier-android is missing from Cargo.lock")
val rustlsPlatformVerifierVersion = Regex("""version = "([^"]+)"""")
    .find(verifierPackage)?.groupValues?.get(1)
    ?: error("Could not read rustls-platform-verifier-android version from Cargo.lock")
extra["rustlsPlatformVerifierVersion"] = rustlsPlatformVerifierVersion

allprojects {
    repositories {
        google()
        mavenCentral()
        maven {
            url = uri("https://github.com/rustls/rustls-platform-verifier/raw/maven-archive/android-release-support/maven/")
        }
    }
}

tasks.register("clean").configure {
    delete("build")
}

