plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val root: Directory = rootProject.layout.projectDirectory.dir("..")

/** The text after `start` in a file of the Rust workspace, up to the next quotation mark */
fun textIn(file: String, start: String): String =
    providers.fileContents(root.file(file)).asText.get().replace("\r\n", "\n").substringAfter(start).substringBefore('"')

val number = textIn("Cargo.toml", "\nversion = \"")
val verifier = textIn("Cargo.lock", "name = \"rustls-platform-verifier-android\"\nversion = \"")

android {
    namespace = "app.qldm"
    compileSdk {
        version = release(37) { minorApiLevel = 1 }
    }
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "app.qldm"
        minSdk = 26
        targetSdk = 36
        versionName = number
        versionCode = number.split('.').fold(0) { code, part -> code * 100 + part.toInt() }
    }

    splits.abi {
        isEnable = true
        reset()
        include("arm64-v8a", "armeabi-v7a", "x86_64")
        isUniversalApk = false
    }

    // Without the key, release builds are not signed and cannot be installed.
    val key = providers.environmentVariable("QLDM_ANDROID_KEY").orNull
    if (key != null) {
        signingConfigs.create("release") {
            storeFile = file(key)
            storePassword = providers.environmentVariable("QLDM_ANDROID_KEY_PASSWORD").get()
            keyAlias = "qldm"
            keyPassword = storePassword
        }
    }

    buildTypes.named("release") {
        signingConfig = signingConfigs.findByName("release")
        isMinifyEnabled = true
        isShrinkResources = true
        proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "rules.pro")
    }

    buildFeatures.compose = true
    // The default also leaves out folders that begin with an underscore.
    androidResources.ignoreAssetsPattern = ".*"
    packaging.jniLibs {
        // yt-dlp, which is a program of its own, can only be started from an installed file.
        useLegacyPackaging = true
        // These are not built here.
        keepDebugSymbols += listOf("**/libpy*.so", "**/lib*_python.so", "**/libqjs.so")
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    // The list of the dependencies is encrypted for Google and is of no use here.
    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }
}

/** The translations are shared with the other programs. */
abstract class CopyLanguages : DefaultTask() {
    @get:InputDirectory
    abstract val from: DirectoryProperty

    @get:OutputDirectory
    abstract val to: DirectoryProperty

    @TaskAction
    fun copy() {
        val folder = to.get().asFile.resolve("languages")
        folder.deleteRecursively()
        from.get().asFile.copyRecursively(folder)
    }
}

val languages = tasks.register<CopyLanguages>("copyLanguages") { from = root.dir("languages") }
androidComponents.onVariants { it.sources.assets?.addGeneratedSourceDirectory(languages, CopyLanguages::to) }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.core:core-ktx:1.20.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("org.rustls:rustls-platform-verifier:$verifier")
}
