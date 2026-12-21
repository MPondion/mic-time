import java.util.Properties
import javax.inject.Inject
import org.gradle.process.ExecOperations

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "io.github.mpondion.mictime"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    buildToolsVersion = "37.0.0"
    defaultConfig {
        // Fixed for good: Android treats another ID as another app.
        applicationId = "io.github.mpondion.mictime"
        minSdk = 29
        // 37 adds a local-network permission. Raise it together with pairing (M3).
        targetSdk = 37
        versionCode = 2
        versionName = "0.1.1"
        ndk { abiFilters += "arm64-v8a" }
    }
    // The release key stays outside the repository: a properties file with storeFile, storePassword,
    // keyAlias and keyPassword, named by MIC_SIGNING. Without it, builds use the local debug key.
    val signing = System.getenv("MIC_SIGNING")?.let { path ->
        Properties().apply { File(path).inputStream().use(::load) }
    }
    signingConfigs {
        if (signing != null) create("release") {
            storeFile = File(signing.getProperty("storeFile"))
            storePassword = signing.getProperty("storePassword")
            keyAlias = signing.getProperty("keyAlias")
            keyPassword = signing.getProperty("keyPassword")
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName(if (signing != null) "release" else "debug")
        }
    }
    buildFeatures { compose = true }
    // Screen tests run on the PC with Robolectric, no phone needed.
    testOptions { unitTests.isIncludeAndroidResources = true }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.0")
    // Needed by the generated Kotlin bindings (Apache-2.0 or LGPL-2.1).
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    testImplementation("junit:junit:4.13.2")
    // Screen tests on the PC: Robolectric (MIT) and Compose's test rules (Apache-2.0).
    testImplementation("org.robolectric:robolectric:4.18.1")
    testImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}

/** Builds the Rust engine for the phone and generates its Kotlin side. */
abstract class RustEngine @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Internal abstract val root: DirectoryProperty
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: ConfigurableFileCollection
    @get:Input abstract val ndk: Property<String>
    @get:OutputDirectory abstract val libraries: DirectoryProperty
    @get:OutputDirectory abstract val bindings: DirectoryProperty

    @TaskAction
    fun build() {
        val lib = libraries.get().asFile
        cargo(
            "ndk", "-t", "arm64-v8a", "-P", "29", "-o", lib.path,
            "build", "--release", "-p", "mic-android", "--lib",
        )
        cargo(
            "run", "-p", "mic-android", "--features", "bindgen", "--bin", "uniffi-bindgen", "--",
            "generate", "--library", "$lib/arm64-v8a/libmic_android.so",
            "--language", "kotlin", "--no-format", "--out-dir", bindings.get().asFile.path,
        )
    }

    private fun cargo(vararg args: String) {
        exec.exec {
            workingDir = root.get().asFile
            commandLine(listOf("cargo") + args)
            environment("ANDROID_NDK_HOME", ndk.get())
            // Only for the phone build: the PC build uses Visual Studio's own tools.
            environment("CMAKE_GENERATOR_aarch64_linux_android", "Ninja")
            visualStudioCmake()?.let {
                if (System.getenv("CMAKE") == null) environment("CMAKE", "$it/CMake/bin/cmake.exe")
                if (System.getenv("CMAKE_PROGRAM_PATH") == null) {
                    environment("CMAKE_PROGRAM_PATH", "$it/Ninja")
                }
            }
        }
    }

    /** CMake and Ninja ship with the Visual Studio Build Tools but are not on PATH. */
    private fun visualStudioCmake(): File? =
        listOf("C:/Program Files", "C:/Program Files (x86)")
            .flatMap { File(it, "Microsoft Visual Studio").listFiles().orEmpty().toList() }
            .flatMap { it.listFiles().orEmpty().toList() }
            .map { File(it, "Common7/IDE/CommonExtensions/Microsoft/CMake") }
            .firstOrNull { File(it, "CMake/bin/cmake.exe").exists() }
}

val rustEngine = tasks.register<RustEngine>("rustEngine") {
    val repo = rootDir.resolve("../..")
    root.set(repo)
    sources.from(fileTree(repo.resolve("crates")), repo.resolve("Cargo.toml"), repo.resolve("Cargo.lock"))
    ndk.set(androidComponents.sdkComponents.sdkDirectory.map { "$it/ndk/28.2.13676358" })
}

androidComponents.onVariants { variant ->
    variant.sources.jniLibs?.addGeneratedSourceDirectory(rustEngine, RustEngine::libraries)
    variant.sources.kotlin?.addGeneratedSourceDirectory(rustEngine, RustEngine::bindings)
}
