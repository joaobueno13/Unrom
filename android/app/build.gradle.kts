import javax.inject.Inject
import org.gradle.process.ExecOperations

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "dev.unromfs.extractor"
    compileSdk = 37
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "dev.unromfs.extractor"
        minSdk = 30
        targetSdk = 37
        versionCode = 4
        versionName = "1.3.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    buildTypes {
        // Must match buildRust below: libraries of any other ABI would let the app install and then crash.
        debug { ndk { abiFilters += listOf("arm64-v8a", "x86_64") } }
        release { ndk { abiFilters += "arm64-v8a" } }
    }
    buildFeatures.compose = true
}

/** Builds jni/ with cargo-ndk; cargo itself decides what is up to date. */
abstract class BuildRust @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Input abstract val abis: ListProperty<String>
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val ndk: DirectoryProperty
    @get:OutputDirectory abstract val output: DirectoryProperty

    init {
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        // Panic messages hold source paths; keep the builder's user name out of the APK. Merged with
        // .cargo/config.toml, which the RUSTFLAGS variable would replace, turning hardware AES off.
        val home = System.getProperty("user.home")
        val noHome = "target.aarch64-linux-android.rustflags=['--remap-path-prefix=$home=~']"
        val targets = abis.get().flatMap { listOf("-t", it) }
        try {
            exec.exec {
                workingDir = workspace.get().asFile
                environment("ANDROID_NDK_HOME", ndk.get().asFile.path)
                commandLine(
                    listOf("cargo", "ndk", "-P", "30") + targets +
                        listOf("-o", output.get().asFile.path, "build", "--release", "--locked", "-p", "unromfs-jni", "--config", noHome),
                )
            }
        } catch (e: Exception) {
            throw GradleException("falha no core Rust; instale Rust, cargo-ndk e o NDK 30.0.16248370", e)
        }
    }
}

androidComponents {
    onVariants { variant ->
        val debug = variant.buildType == "debug"
        val task = tasks.register<BuildRust>("buildRust${variant.name.replaceFirstChar(Char::uppercase)}") {
            abis.set(if (debug) listOf("arm64-v8a", "x86_64") else listOf("arm64-v8a"))
            workspace.set(rootProject.layout.projectDirectory.dir(".."))
            ndk.set(sdkComponents.ndkDirectory)
        }
        variant.sources.jniLibs!!.addGeneratedSourceDirectory(task, BuildRust::output)
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.core:core-ktx:1.20.0")

    testImplementation("junit:junit:4.13.2")

    androidTestImplementation(platform("androidx.compose:compose-bom:2026.09.00"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.7.0") // the one Compose brings breaks on new Android
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}
