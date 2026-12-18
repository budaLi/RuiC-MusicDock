package com.ruic.musicdock

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.webkit.ConsoleMessage
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.TextView
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import java.io.File

/**
 * 壳 Activity：把 WebView 指向 Rust 引擎在本机 127.0.0.1 起的服务。
 *
 * - 数据全部落在应用私有 filesDir（无需存储权限）：
 *   filesDir/            ← MUSICDOCK_HOME（数据库、设置）
 *   filesDir/web/        ← 前端静态文件（构建时从 assets 解出）
 *   filesDir/music/      ← MUSICDOCK_MUSIC_DIR（下载目录）
 * - 网络请求由 Rust 侧 ureq 完成，WebView 只加载本机页面。
 */
class MainActivity : Activity() {

    private lateinit var root: FrameLayout
    private lateinit var web: WebView
    private lateinit var splash: TextView
    private val mainHandler = Handler(Looper.getMainLooper())

    // 队列监视：Activity 在前台时每 3 秒轮询一次本机 API，
    // 发现进行中的下载任务就启动前台服务接管（用户按 Home / 锁屏后下载不被打断）。
    @Volatile
    private var watching = false
    private var watcherThread: Thread? = null

    // Android 13+ 预测性返回：走平台的 OnBackInvokedDispatcher 而非 onKeyDown。
    // 能后退就后退，否则 finish()（等价于系统默认退出行为；平台 dispatcher 没有
    // 「交还默认处理」的公开方法，见 android.window.OnBackInvokedDispatcher）。
    private val backCallback = OnBackInvokedCallback {
        if (web.canGoBack()) web.goBack() else finish()
    }

    companion object {
        private const val REQ_POST_NOTIFICATIONS = 1
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        root = FrameLayout(this).apply { fitsSystemWindows = true }

        web = WebView(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
        }
        root.addView(web)

        // 启动遮罩：引擎 boot 完成前盖在 WebView 上，页面就绪后移除。
        splash = TextView(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
            gravity = Gravity.CENTER
            setBackgroundColor(Color.BLACK)
            setTextColor(Color.parseColor("#D89A63"))
            textSize = 18f
            text = getString(R.string.starting)
        }
        root.addView(splash)

        setContentView(root)

        web.settings.javaScriptEnabled = true
        web.settings.domStorageEnabled = true
        // 前端自动播放/歌词滚动等不需要用户手势。
        web.settings.mediaPlaybackRequiresUserGesture = false
        // 调试：仅 debug 构建开启 WebView 远程调试（chrome://inspect / CDP），便于直接排查前端问题。
        if ((applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0) {
            WebView.setWebContentsDebuggingEnabled(true)
        }

        web.webViewClient = object : WebViewClient() {
            // 只允许本机服务页与 about:；其余外链交给系统浏览器。
            override fun shouldOverrideUrlLoading(view: WebView, url: String): Boolean {
                if (url.startsWith("http://127.0.0.1") ||
                    url.startsWith("https://127.0.0.1") ||
                    url.startsWith("about:")
                ) {
                    return false
                }
                return try {
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                    true
                } catch (_: Exception) {
                    true
                }
            }

            override fun onPageFinished(view: WebView, url: String) {
                splash.visibility = View.GONE
                // Rust 后端全匿名（无平台登录态）；「扫码登录」是 Electron 桥接专属功能，
                // 在 WebView 里点击无效果，这里直接隐藏（不改共享的 web/ 代码）。
                // 歌单导入有独立入口（#playlistBtn），不受影响。
                view.evaluateJavascript(
                    "document.getElementById('accountsBtn')?.style.setProperty('display','none')",
                    null,
                )
            }

            // 调试：主框架加载失败（连接拒绝等）时记日志。
            override fun onReceivedError(
                view: WebView,
                request: WebResourceRequest,
                error: WebResourceError,
            ) {
                if (request.isForMainFrame) {
                    Log.e("MusicDock", "main frame error: ${error.errorCode} ${error.description}")
                }
            }
        }
        web.webChromeClient = object : WebChromeClient() {
            // 调试：把前端 console 输出转发到 logcat（tag: MusicDock）。
            override fun onConsoleMessage(msg: ConsoleMessage): Boolean {
                Log.d("MusicDock", "JS[${msg.messageLevel()}] ${msg.message()} (${msg.sourceId()}:${msg.lineNumber()})")
                return true
            }
        }

        // 通知权限（API 33+）：显示前台服务的下载进度通知需要；
        // 未授予时下载照常进行，只是没有通知，不阻塞主流程。
        if (Build.VERSION.SDK_INT >= 33 &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQ_POST_NOTIFICATIONS)
        }

        // 预测性返回（API 33+）：注册平台返回回调，新路径不再经过 onKeyDown。
        if (Build.VERSION.SDK_INT >= 33) {
            window.onBackInvokedDispatcher.registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                backCallback,
            )
        }

        // 数据目录：全部在私有 filesDir 内，免存储权限。
        val home = filesDir.absolutePath
        val music = File(filesDir, "music").apply { mkdirs() }.absolutePath

        Thread {
            // 前端静态文件从 assets 解到 filesDir/web（Rust 侧从这里 serve）。
            // 进程首次启动时全量覆盖解出：1.4 MB，自愈，无需版本标记；
            // 进程复用时跳过，避免覆盖正在被服务线程读取的文件。
            try {
                if (!NativeEngine.isRunning()) extractWebAssets()
            } catch (e: Throwable) {
                mainHandler.post { showError(e) }
                return@Thread
            }
            val url = try {
                NativeEngine.startOrReuse(home, music)
            } catch (e: Throwable) {
                mainHandler.post { showError(e) }
                return@Thread
            }
            // 调试：记录引擎地址（含随机前缀），便于直接 curl 接口排查。
            Log.i("MusicDock", "engine url: $url")
            mainHandler.post { web.loadUrl(url) }
        }.start()
    }

    private fun extractWebAssets() {
        val outRoot = File(filesDir, "web")
        outRoot.mkdirs()
        copyAssets("", outRoot)
    }

    private fun copyAssets(dir: String, target: File) {
        for (name in assets.list(dir) ?: emptyArray()) {
            val path = if (dir.isEmpty()) name else "$dir/$name"
            val child = File(target, name)
            val children = assets.list(path)
            if (children == null || children.isEmpty()) {
                child.parentFile?.mkdirs()
                assets.open(path).use { input ->
                    child.outputStream().use { output -> input.copyTo(output) }
                }
            } else {
                child.mkdirs()
                copyAssets(path, child)
            }
        }
    }

    private fun showError(e: Throwable) {
        web.visibility = View.GONE
        splash.visibility = View.VISIBLE
        splash.textSize = 14f
        splash.gravity = Gravity.CENTER
        val pad = (24 * resources.displayMetrics.density).toInt()
        splash.setPadding(pad, pad, pad, pad)
        splash.text = getString(R.string.start_failed) + "\n\n" + (e.message ?: e.toString())
    }

    // 返回键兜底（API 26–32，或 33+ 预测性返回被系统禁用时走的旧路径）：
    // 能后退就后退，否则正常退出。
    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK && web.canGoBack()) {
            web.goBack()
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onResume() {
        super.onResume()
        watching = true
        if (watcherThread == null) {
            watcherThread = Thread({
                while (watching) {
                    try {
                        val base = NativeEngine.baseUrl()
                        if (base != null && Downloads.fetch(base)?.busy == true) {
                            startDownloadService()
                        }
                    } catch (_: Exception) {
                        // 引擎未就绪或瞬时错误：下一轮再试。
                    }
                    try {
                        Thread.sleep(3_000)
                    } catch (_: InterruptedException) {
                        return@Thread
                    }
                }
            }, "musicdock-queue-watch").apply {
                isDaemon = true
                start()
            }
        }
    }

    override fun onPause() {
        super.onPause()
        watching = false
        watcherThread = null
        // 退到后台前的最终检查：用户可能刚点了下载、轮询线程还没轮到，
        // 确保进程被降级之前前台服务已经启动。
        Thread {
            try {
                val base = NativeEngine.baseUrl()
                if (base != null && Downloads.fetch(base)?.busy == true) {
                    startDownloadService()
                }
            } catch (_: Exception) {
                // 忽略：回到前台后监视线程会补上。
            }
        }.start()
    }

    private fun startDownloadService() {
        try {
            DownloadService.start(this)
        } catch (_: Exception) {
            // Android 12+ 边缘情况下可能拒绝启动前台服务：忽略，下轮轮询再试。
        }
    }

    override fun onDestroy() {
        if (Build.VERSION.SDK_INT >= 33) {
            window.onBackInvokedDispatcher.unregisterOnBackInvokedCallback(backCallback)
        }
        // 注意：这里不停 DownloadService——用户带着下载退出应用时，
        // 前台服务应继续运行直到队列空闲后自行停止。
        web.stopLoading()
        (web.parent as? ViewGroup)?.removeView(web)
        web.destroy()
        super.onDestroy()
    }
}