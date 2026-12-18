buildscript {
    dependencies {
        // Android's plugin brings an older Kotlin. The Compose plugin must match it.
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.5.0")
    }
}
plugins {
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0" apply false
}

// Windows cannot handle very long paths. Set MIC_BUILD_DIR to a short folder if needed.
System.getenv("MIC_BUILD_DIR")?.let { short ->
    allprojects { layout.buildDirectory.set(file("$short/${project.name}")) }
}
