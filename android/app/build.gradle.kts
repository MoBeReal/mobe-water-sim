import org.gradle.internal.os.OperatingSystem

plugins {
    id("com.android.application")
}

// The version comes from Cargo.toml: 0.5.2 becomes version code 502.
val appVersion = Regex("(?m)^version = \"(\\d+)\\.(\\d+)\\.(\\d+)\"")
    .find(providers.fileContents(rootProject.layout.projectDirectory.file("../Cargo.toml")).asText.get())!!
val (major, minor, patch) = appVersion.destructured

// Releases are signed with your own key if these are set, and otherwise with this computer's debug key.
val keystore: String? = System.getenv("ANDROID_KEYSTORE")

android {
    namespace = "io.github.mobereal.watersim"
    compileSdk = 36
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "io.github.mobereal.watersim"
        minSdk = 26
        targetSdk = 36
        versionCode = major.toInt() * 10000 + minor.toInt() * 100 + patch.toInt()
        versionName = "$major.$minor.$patch"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    if (keystore != null) {
        signingConfigs.create("own") {
            storeFile = file(keystore)
            storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
            keyAlias = System.getenv("ANDROID_KEY_ALIAS")
            keyPassword = System.getenv("ANDROID_KEY_PASSWORD") ?: System.getenv("ANDROID_KEYSTORE_PASSWORD")
        }
    }
    buildTypes {
        release {
            signingConfig = signingConfigs.getByName(if (keystore != null) "own" else "debug")
        }
    }
}

/** Builds the Rust side with cargo, once for phones and once for emulators and Chromebooks. */
abstract class BuildRust : DefaultTask() {
    @get:Internal abstract val repository: DirectoryProperty
    @get:Internal abstract val ndk: DirectoryProperty
    @get:Input abstract val minSdk: Property<Int>
    @get:OutputDirectory abstract val libraries: DirectoryProperty
    @get:Inject abstract val processes: ExecOperations

    init {
        outputs.upToDateWhen { false } // cargo knows best what has changed
    }

    @TaskAction
    fun build() {
        val os = OperatingSystem.current()
        val host = if (os.isWindows) "windows-x86_64" else if (os.isMacOsX) "darwin-x86_64" else "linux-x86_64"
        val tools = ndk.get().asFile.resolve("toolchains/llvm/prebuilt/$host/bin")
        for ((abi, target) in mapOf("arm64-v8a" to "aarch64-linux-android", "x86_64" to "x86_64-linux-android")) {
            val name = target.uppercase().replace('-', '_')
            val clang = tools.resolve("$target${minSdk.get()}-clang" + if (os.isWindows) ".cmd" else "")
            processes.exec {
                workingDir = repository.get().asFile
                environment("CARGO_TARGET_${name}_LINKER", clang.path)
                // New phones use memory pages of 16 KB.
                environment("CARGO_TARGET_${name}_RUSTFLAGS", "-Clink-arg=-Wl,-z,max-page-size=16384")
                commandLine("cargo", "build", "--release", "--locked", "-p", "mobe-water-sim-android", "--target", target)
            }
            repository.get().asFile.resolve("target/$target/release/libwater.so")
                .copyTo(libraries.get().asFile.resolve("$abi/libwater.so"), overwrite = true)
        }
    }
}

val buildRust = tasks.register<BuildRust>("buildRust") {
    repository.set(rootProject.layout.projectDirectory.dir(".."))
    ndk.set(androidComponents.sdkComponents.ndkDirectory)
    minSdk.set(android.defaultConfig.minSdk)
}

androidComponents.onVariants { variant ->
    variant.sources.jniLibs?.addGeneratedSourceDirectory(buildRust, BuildRust::libraries)
}
