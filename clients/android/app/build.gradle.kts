import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermissions
import java.util.Base64
import java.util.Properties
import java.util.UUID
import org.gradle.api.flow.FlowAction
import org.gradle.api.flow.FlowParameters
import org.gradle.api.flow.FlowScope

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.detekt)
}

@Suppress("UNCHECKED_CAST")
val androidTargets = rootProject.extra["androidTargets"] as Map<String, String>
@Suppress("UNCHECKED_CAST")
val debugAbis = rootProject.extra["debugAbis"] as Set<String>

interface SigningServices {
    @get:Inject val flowScope: FlowScope
}

abstract class RemoveKeystore : FlowAction<RemoveKeystore.Params> {
    interface Params : FlowParameters {
        @get:Input val keystorePath: Property<String>
    }

    override fun execute(parameters: Params) {
        Files.deleteIfExists(File(parameters.keystorePath.get()).toPath())
    }
}

abstract class GenerateLocalization : Exec() {
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    override fun exec() {
        args("--output", outputDir.get().asFile)
        super.exec()
    }
}

androidComponents.onVariants { variant ->
    val generate = tasks.register<GenerateLocalization>("generate${variant.name.replaceFirstChar { it.uppercase() }}Localization") {
        val root = rootProject.file("../..")
        inputs.file(root.resolve("scripts/localize.py"))
        inputs.dir(root.resolve("localization"))
        inputs.files(fileTree("src") { include("**/*.kt", "**/*.java", "**/*.xml") })
        commandLine("python3", root.resolve("scripts/localize.py"), "generate", "--target", "android")
    }
    variant.sources.res?.addGeneratedSourceDirectory(generate, GenerateLocalization::outputDir)
}

val licenseAssets = tasks.register<Sync>("copyLicenseNotices") {
    from(rootProject.file("../..")) { include("LICENSE", "NOTICE") }
    into(layout.buildDirectory.dir("generated/licenseAssets"))
}

val workspaceVersion = providers.exec {
    workingDir(rootProject.file("../.."))
    commandLine("bash", "scripts/version.sh")
}.standardOutput.asText.map { it.trim() }

// Same build identity as Apple: commit count, with a timestamp for tracked local changes.
val gitBuildId = providers.exec {
    workingDir(rootProject.file("../.."))
    commandLine("bash", "-c", """
        commits=${'$'}(git rev-list --count HEAD 2>/dev/null || echo 0)
        if git diff-index --quiet HEAD -- 2>/dev/null; then
            echo "${'$'}commits"
        else
            echo "${'$'}commits.${'$'}(date +%Y%m%d%H%M)"
        fi
    """.trimIndent())
}.standardOutput.asText.get().trim()

android {
    namespace = "net.dighole.vault"
    sourceSets.getByName("main").assets.directories.add(
        layout.buildDirectory.dir("generated/licenseAssets").get().asFile.absolutePath
    )
    compileSdk = libs.versions.compile.sdk.get().toInt()

    defaultConfig {
        applicationId = "net.dighole.vault"
        minSdk = libs.versions.min.sdk.get().toInt()
        targetSdk = libs.versions.target.sdk.get().toInt()
        versionCode = providers.gradleProperty("versionCode").map(String::toInt).orElse(1).get()
        versionName = providers.gradleProperty("versionName").orElse(workspaceVersion).get()
        buildConfigField("String", "GIT_BUILD_ID", "\"$gitBuildId\"")
    }

    signingConfigs {
        create("release") {
            val localProps = try {
                val props = Properties()
                rootProject.file("local.properties").takeIf { it.exists() }?.inputStream()?.use {
                    props.load(it)
                }
                props
            } catch (e: Exception) {
                null
            }

            val keystoreBase64 = localProps?.getProperty("signing.keyStoreBase64")
                ?: System.getenv("ANDROID_SIGNING_KEY_STORE_BASE64")
            val storePasswordValue = localProps?.getProperty("signing.keyStorePassword")
                ?: System.getenv("ANDROID_SIGNING_KEY_STORE_PASSWORD")
            val keyAliasValue = localProps?.getProperty("signing.keyAlias")
                ?: System.getenv("ANDROID_SIGNING_KEY_ALIAS")

            // Signing consumes this file after validation. Clean up at build
            // completion, including failed builds and direct Gradle invocations.
            val keystoreFile = layout.buildDirectory
                .file("signing/vault-release-${UUID.randomUUID()}.keystore").get().asFile
            objects.newInstance<SigningServices>().flowScope.always(RemoveKeystore::class.java) {
                parameters.keystorePath.set(keystoreFile.absolutePath)
            }
            tasks.matching { it.name == "validateSigningRelease" }.configureEach {
                // The key may change without the alias changing; always refresh it.
                outputs.upToDateWhen { false }
                doFirst {
                    if (keystoreBase64.isNullOrEmpty()) {
                        throw GradleException("Release signing keystore not configured")
                    }
                    val path = keystoreFile.toPath()
                    Files.createDirectories(path.parent)
                    if (Files.getFileStore(path.parent).supportsFileAttributeView("posix")) {
                        val permissions = PosixFilePermissions.fromString("rw-------")
                        Files.createFile(path, PosixFilePermissions.asFileAttribute(permissions))
                    } else {
                        Files.createFile(path)
                    }
                    // Mime decoder: tolerates line-wrapped base64 output.
                    keystoreFile.writeBytes(Base64.getMimeDecoder().decode(keystoreBase64))
                }
            }
            storeFile = keystoreFile
            storePassword = storePasswordValue.orEmpty()
            keyAlias = keyAliasValue.orEmpty()
            // PKCS12 keystores (the default format) do not support a key
            // password different from the store password; use it for both.
            keyPassword = storePasswordValue.orEmpty()

            // AGP validates signing when packaging, without blocking lint or unit tests.

            enableV1Signing = true
            enableV2Signing = true
        }
    }

    buildTypes {
        release {
            ndk.abiFilters += androidTargets.keys
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            signingConfig = signingConfigs.getByName("release")
        }
        debug {
            ndk.abiFilters += debugAbis
            isDebuggable = true
            applicationIdSuffix = ".debug"
        }
    }

    detekt {
        config.setFrom(files("$rootDir/detekt.yml"))
        buildUponDefaultConfig.set(false)
    }

    buildFeatures {
        buildConfig = true
    }

    testOptions.unitTests.all {
        // Validation and defaults use the same host bridge built for UniFFI generation.
        val hostDir = rootProject.file("../bridge/target/debug")
        it.dependsOn(":vaultcore:cargoBuildHost")
        it.inputs.file(hostDir.resolve(System.mapLibraryName("vault_bridge")))
        it.systemProperty("jna.library.path", hostDir.absolutePath)
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_24
        targetCompatibility = JavaVersion.VERSION_24
    }

    // Auto-provision the compile JDK (foojay resolver in settings.gradle.kts),
    // so any JDK 17+ is enough to run Gradle itself.
    java {
        toolchain {
            languageVersion = JavaLanguageVersion.of(24)
        }
    }

    packaging {
        jniLibs {
            // JNA AAR ships native libs for many ABIs; only keep the ones we target.
            excludes += setOf(
                "lib/armeabi/libjnidispatch.so",
                "lib/mips/libjnidispatch.so",
                "lib/mips64/libjnidispatch.so",
                "lib/x86/libjnidispatch.so"
            )
        }
    }
}

dependencies {
    implementation(project(":vaultcore"))

    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.appcompat)
    implementation(libs.androidx.recyclerview)
    implementation(libs.androidx.material)
    implementation(libs.kotlinx.coroutines.android)

    implementation(libs.datastore.preferences)

    testImplementation(libs.junit)
    // The Android JNA AAR omits desktop native libraries needed by JVM tests.
    testRuntimeOnly(libs.jna)
}

tasks.named("preBuild").configure { dependsOn(licenseAssets) }
