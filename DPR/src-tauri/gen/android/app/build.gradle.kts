import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("rust")
}

val tauriProperties = Properties().apply {
    val propFile = file("tauri.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

android {
    compileSdk = 36
    namespace = "app.DPRecorder.Next"

    defaultConfig {
        // 局域网 LocalSend / 集群渲染走明文 HTTP；侧载应用，显式允许。
        manifestPlaceholders["usesCleartextTraffic"] = "true"
        applicationId = "app.DPRecorder.Next"
        minSdk = 26
        // 28 是刻意的：噪域播放器要 exec 私有目录里的 ffmpeg，API 29+ 的 W^X 会禁止。
        targetSdk = 28
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "10601").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.4.7-android")
        ndk {
            // 与旧 Android 工程保持一致：arm64-v8a 真机、armeabi-v7a 32 位 ROM、x86 模拟器。
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86")
        }
    }

    sourceSets["main"].java.srcDirs(
        "src/main/java",
        // 复用原 Android 工程的 Kotlin 后端（新包 app.DPRecorder.Next：引擎宿主、导出队列、
        // 工具、编辑器、网络、存储等；旧 Compose 界面与旧包 com.daogemm.dpr 已删除）。
        "../../../../../android/app/src/main/java",
    )

    sourceSets["main"].jniLibs.srcDirs(
        "src/main/jniLibs",
        // 旧的 `android/` 目录继续作为原生库（libdps_engine.so / libc++_shared.so）的产出落点；
        // Tauri CLI 自己交叉编译出来的 libdpr_lib.so 放在本工程的 src/main/jniLibs 下，两边一起打包。
        "../../../../../android/app/src/main/jniLibs",
    )

    androidResources {
        // miniquad 用 AAssetManager_open(AASSET_MODE_BUFFER) 读引擎资源，不能是 deflate 压缩的。
        noCompress += listOf(
            "ttf", "otf", "yml", "yaml", "json", "toml", "txt",
            "frag", "vert", "glsl", "bin",
        )
    }

    buildTypes {
        getByName("debug") {
            manifestPlaceholders["usesCleartextTraffic"] = "true"
            isDebuggable = true
            isJniDebuggable = true
            isMinifyEnabled = false
            packaging {
                jniLibs.keepDebugSymbols.add("*/arm64-v8a/*.so")
                jniLibs.keepDebugSymbols.add("*/armeabi-v7a/*.so")
                jniLibs.keepDebugSymbols.add("*/x86/*.so")
                jniLibs.keepDebugSymbols.add("*/x86_64/*.so")
            }
        }
        getByName("release") {
            // 侧载自用包：和旧工程一样用 debug 签名，避免产出 unsigned APK 装不上。
            signingConfig = signingConfigs.getByName("debug")
            isMinifyEnabled = false
            optimization {
                enable = true
            }
            proguardFiles(
                *fileTree(".") {
                    include("**/*.pro")
                    exclude("build/**")
                }.files.toTypedArray()
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        jniLibs {
            // 随包 FFmpeg 以 libffmpeg.so 的形式放在 jniLibs/<abi>/；它实际是可执行文件，
            // 必须解压到 nativeLibraryDir（而不是压缩在 APK 里）才能被 exec 启动。
            // 与旧版 Android 工程的 jniLibs.useLegacyPackaging = true 保持一致。
            useLegacyPackaging = true
        }
    }

    lint {
        checkReleaseBuilds = false
        abortOnError = false
    }

    buildFeatures {
        buildConfig = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_17
    }
}

rust {
    rootDirRel = "../../../"
}

dependencies {
    // Tauri Android / WebView
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")

    // 原 Kotlin 后端依赖（不再需要 Compose / window 嵌入）
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.4")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.5.0")
}

/**
 * 把仓库根 `assets/` 平铺到 APK 的 assets 根。
 *
 * 引擎的 miniquad 在 Android 上直接 `AAssetManager_open("font.ttf")`，所以 APK 里必须
 * 正好是 `assets/font.ttf`，不能再套一层 `assets/assets/`。
 */
val syncEngineAssets by tasks.registering(Sync::class) {
    val repoRoot = rootProject.projectDir.resolve("../../../..").canonicalFile
    from(repoRoot.resolve("assets"))
    into(layout.projectDirectory.dir("src/main/assets"))
    duplicatesStrategy = DuplicatesStrategy.INCLUDE
}

/**
 * 浏览器链接分享页（DPR/dist-share）平铺到 APK 的 assets/share/，
 * 供 ShareServer 静态托管；未构建 dist-share 时跳过，不影响主流程。
 */
val syncShareAssets by tasks.registering(Sync::class) {
    val shareDist = rootProject.projectDir.resolve("../../../dist-share").canonicalFile
    onlyIf { shareDist.isDirectory }
    from(shareDist)
    into(layout.projectDirectory.dir("src/main/assets/share"))
}

tasks.named("preBuild") {
    dependsOn(syncEngineAssets, syncShareAssets)
}

apply(from = file("tauri.build.gradle.kts"))
