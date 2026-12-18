// 显式导入：脚本作用域里 java 会被 Gradle 生成的扩展访问器遮蔽，
// 直接写 java.io.File 会报 Unresolved reference: io。
import java.io.File
import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// 读取 local.properties（sdk.dir / ndk.dir），用于运行时解析 NDK 路径。
val localProperties = Properties().apply {
    val f = rootProject.file("local.properties")
    if (f.exists()) f.inputStream().use { load(it) }
}

fun resolveNdkHome(): String {
    System.getenv("ANDROID_NDK_HOME")?.let { return it }
    localProperties.getProperty("ndk.dir")?.let { return it }
    val sdkDir = localProperties.getProperty("sdk.dir")
        ?: error("找不到 NDK：请设置 ANDROID_NDK_HOME，或在 local.properties 中配置 sdk.dir/ndk.dir")
    val ndkRoot = File(sdkDir, "ndk")
    val versionDir = ndkRoot.listFiles()
        ?.filter { it.isDirectory && it.resolve("source.properties").exists() }
        ?.maxByOrNull { it.name }
        ?: error("SDK 里没有已安装的 NDK：$ndkRoot")
    return versionDir.absolutePath
}

android {
    namespace = "com.ruic.musicdock"
    compileSdk = 36
    buildToolsVersion = "36.1.0"

    defaultConfig {
        applicationId = "com.ruic.musicdock"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "2.1.0"
        // 只打 arm64：MVP 阶段不覆盖 x86_64 模拟器；需要时加 abiFilters 并补 rustup target。
        ndk { abiFilters += "arm64-v8a" }
    }

    sourceSets {
        getByName("main") {
            // 与桌面版共用同一份前端（web/ 是零构建静态站点），单一来源。
            // 用绝对路径，避免相对路径按模块目录还是根目录解析的歧义。
            assets.srcDirs(rootProject.projectDir.parentFile.resolve("web"))
        }
    }

    buildTypes {
        release {
            // MVP 不混淆、不签名（签名留到打包阶段）。
            isMinifyEnabled = false
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

// 把 Rust 交叉编译挂进构建：assembleDebug 前自动产出 libmusicdock.so。
// 不声明 inputs/outputs（任务恒执行，实际增量由 cargo 指纹决定；
// 若声明 outputs 而不声明 inputs，反而会被错误判为 up-to-date）。
// 跳过：./gradlew assembleDebug -x cargoNdk
val cargoNdk = tasks.register<Exec>("cargoNdk") {
    group = "build"
    description = "用 cargo-ndk 交叉编译 libmusicdock.so（arm64-v8a）"
    workingDir = rootProject.projectDir.parentFile.resolve("native")
    doFirst {
        environment("ANDROID_NDK_HOME", resolveNdkHome())
    }
    commandLine(
        "cargo", "ndk",
        "-t", "arm64-v8a",
        // 显式指定 API 级别（cargo-ndk 4.x 是大写 -P/--platform；小写 -p 是 cargo 的 --package，传 26 会 panic）。
        "-P", "26",
        "-o", layout.projectDirectory.dir("src/main/jniLibs").asFile.absolutePath,
        "build", "--release", "--locked", "--lib",
    )
}

tasks.named("preBuild") { dependsOn(cargoNdk) }
