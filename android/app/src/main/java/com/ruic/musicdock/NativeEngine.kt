package com.ruic.musicdock

/**
 * Rust 原生引擎入口。
 *
 * native/src/lib.rs 的 jni_bridge 以静态方法（带 JClass 参数）导出 start，
 * 因此这里必须是 object 里的 @JvmStatic external，加载的库名为 musicdock。
 *
 * start 会：设置 MUSICDOCK_HOME / MUSICDOCK_MUSIC_DIR → 调用 crate::boot()
 * 在 127.0.0.1 起 tiny_http 服务 → 返回形如 http://127.0.0.1:<port>/<prefix>/ 的地址。
 * 服务线程常驻，进程存活期间不重复启动。
 */
object NativeEngine {

    @Volatile
    private var startedUrl: String? = null

    init {
        System.loadLibrary("musicdock")
    }

    /** 对应 native/src/lib.rs 的 Java_com_ruic_musicdock_NativeEngine_start。 */
    @JvmStatic
    external fun start(home: String, music: String): String

    /** 进程内复用：Activity 重建（如旋转）时不重复 boot，直接返回已启动的服务地址。 */
    fun startOrReuse(home: String, music: String): String =
        startedUrl ?: start(home, music).also { startedUrl = it }

    /** 本进程内引擎是否已启动（Activity 重建时跳过资源重解压等一次性工作）。 */
    fun isRunning(): Boolean = startedUrl != null

    /** 已启动引擎的 URL（含结尾 /）；未启动返回 null。供队列监视/前台服务轮询本机 API。 */
    fun baseUrl(): String? = startedUrl
}