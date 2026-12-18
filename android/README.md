# MusicDock Android

Rust 核心 + WebView 壳的 Android 移植（MVP）。

## 架构

```
┌─ Kotlin 壳（本目录）────────────────────────────┐
│  MainActivity                                   │
│    ├─ 解压 assets → filesDir/web（前端静态文件） │
│    ├─ NativeEngine.start(home, music)  ──JNI──┐ │
│    └─ WebView.loadUrl("http://127.0.0.1:…")   │ │
└────────────────────────────────────────────────┼─┘
                                                 ▼
┌─ native/（Rust，复用桌面版后端）────────────────┐
│  lib.rs boot()                                  │
│    ├─ tiny_http 服务 @ 127.0.0.1:18765(+随机前缀)│
│    ├─ rusqlite 数据库 / 下载队列（jobs.rs）      │
│    └─ ureq 网络栈（net.rs，自带 TLS，独立于平台）│
└─────────────────────────────────────────────────┘
```

- 前端零改动：直接复用仓库根目录 `web/`（构建时作为 assets 打入 APK，
  运行时解压到应用私有目录，由 Rust 侧 serve）。
- 数据全部落在应用私有 `filesDir`，无需任何存储权限：
  - `filesDir/` —— MUSICDOCK_HOME（数据库、设置）
  - `filesDir/web/` —— 前端静态文件
  - `filesDir/music/` —— 下载的音乐

## 环境要求

| 工具 | 版本 | 说明 |
|---|---|---|
| JDK | 17 | AGP 8.13 要求 |
| Android SDK | platform 36 + build-tools 36.1.0 | `local.properties` 的 `sdk.dir` 指向 SDK 根目录 |
| Android NDK | r27+ | `sdk.dir/ndk/<版本>` 自动扫描，或设 `ANDROID_NDK_HOME` / `ndk.dir` |
| Rust | 稳定版 | 需 `rustup target add aarch64-linux-android` |
| cargo-ndk | 4.x | `cargo install cargo-ndk`，且 `cargo` 在 Gradle 进程的 PATH 中 |

## 构建

```bash
cd android

./gradlew assembleDebug            # 自动先跑 cargoNdk 交叉编译 .so，再打 APK
./gradlew assembleDebug -x cargoNdk  # 跳过 Rust 编译（.so 未变时加速）
./gradlew cargoNdk                 # 只编译 libmusicdock.so
./gradlew installDebug             # 装到已连接的设备
```

产物：`app/build/outputs/apk/debug/app-debug.apk`（含 `lib/arm64-v8a/libmusicdock.so`）。

## 下载与前台服务

- Activity 在前台时，`MainActivity` 每 3 秒轮询引擎的 `GET api/downloads`
  （`Downloads.kt` 负责解析）；发现进行中的任务（queued/resolving/downloading/tagging）
  就启动 `DownloadService`（前台服务，类型 `dataSync`）。
- `DownloadService` 启动后自行轮询并在通知栏显示进度（静默渠道，不响铃）；
  用户按 Home / 锁屏后进程保持前台优先级，下载不被系统中断。点通知回到应用。
- 队列持续空闲 60 秒后服务自动停止并移除通知。
- Android 13+ 会请求通知权限（`POST_NOTIFICATIONS`）；未授予时下载照常，只是没有通知。
- `onPause` 时还有一次最终检查，兜住「刚点下载就立刻按 Home」的竞态。

## 返回处理

- API 26–32：`onKeyDown(KEYCODE_BACK)`，能后退就后退，否则退出。
- API 33+：注册平台 `OnBackInvokedCallback`（预测性返回路径），行为一致。

## 已知限制（MVP）

- 只打 **arm64-v8a**。需要 x86_64（模拟器）时：
  `rustup target add x86_64-linux-android`，`cargoNdk` 的 `-t` 改为
  `arm64-v8a,x86_64`，并在 `defaultConfig.ndk.abiFilters` 补 `x86_64`。
- release 未签名（打包阶段处理）。
- 后台**音频播放**（MediaSession / 锁屏控制）尚未实现；当前前台服务只保护下载。
- 用户从最近任务划掉应用会杀死进程，进行中的下载随之中断。
- 「扫码登录」入口已隐藏：Rust 后端全匿名，该功能是 Electron 桥接专属。