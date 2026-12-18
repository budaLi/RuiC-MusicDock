package com.ruic.musicdock

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder

/**
 * 下载队列前台服务。
 *
 * 目的：用户开始下载后按 Home / 锁屏，进程仍以前台优先级运行，Rust 下载线程
 * 不被系统杀掉；进度显示在通知栏。队列持续空闲 IDLE_STOP_MS 后自动停止并移除通知。
 *
 * 生命周期由 MainActivity 管理：Activity 在前台时轮询队列，发现进行中的任务就
 * start() 本服务；服务启动后自行轮询（POLL_INTERVAL_MS），Activity 退到后台
 * （onPause 最终检查）或销毁时都不停止服务——下载应继续。
 *
 * 通知权限（API 33+ POST_NOTIFICATIONS）未授予时服务照常运行，只是通知不显示。
 */
class DownloadService : Service() {

    companion object {
        private const val CHANNEL_ID = "downloads"
        private const val NOTIFICATION_ID = 1
        private const val POLL_INTERVAL_MS = 3_000L
        private const val IDLE_STOP_MS = 60_000L

        fun start(context: Context) {
            context.startForegroundService(Intent(context, DownloadService::class.java))
        }
    }

    private val thread = HandlerThread("musicdock-download").also { it.start() }
    private val handler = Handler(thread.looper)

    @Volatile
    private var running = false

    /** 最近一次「不忙碌」的时间戳；0 表示当前忙碌或尚未判定。 */
    private var idleSince = 0L

    private val pollRunnable = object : Runnable {
        override fun run() {
            if (!running) return
            // 引擎未就绪或网络/解析瞬时失败都按 null 处理：不立即停服务，
            // 连续空闲 IDLE_STOP_MS 才退出，避免一次失败就中断下载监控。
            val snapshot = try {
                val base = NativeEngine.baseUrl()
                if (base == null) null else Downloads.fetch(base)
            } catch (_: Exception) {
                null
            }
            val now = System.currentTimeMillis()
            if (snapshot != null && snapshot.busy) {
                idleSince = 0L
                postBusy(snapshot)
            } else {
                if (idleSince == 0L) idleSince = now
                if (now - idleSince >= IDLE_STOP_MS) {
                    stopSelfSafely()
                    return
                }
                notifyManager().notify(
                    NOTIFICATION_ID,
                    buildNotification(
                        getString(R.string.app_name),
                        getString(R.string.dl_idle),
                        -1,
                    ),
                )
            }
            handler.postDelayed(this, POLL_INTERVAL_MS)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Activity 可能在服务已运行时重复 start：直接返回，不叠加轮询任务。
        if (running) return START_NOT_STICKY
        createChannel()
        val initial = buildNotification(
            getString(R.string.app_name),
            getString(R.string.dl_starting),
            -1,
        )
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(
                NOTIFICATION_ID,
                initial,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
            )
        } else {
            startForeground(NOTIFICATION_ID, initial)
        }
        running = true
        handler.post(pollRunnable)
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        running = false
        thread.quitSafely()
        super.onDestroy()
    }

    private fun stopSelfSafely() {
        running = false
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun notifyManager(): NotificationManager =
        getSystemService(NotificationManager::class.java)

    private fun createChannel() {
        val channel = NotificationChannel(
            CHANNEL_ID,
            getString(R.string.dl_channel),
            // LOW：静默渠道，进度更新不响铃、不弹屏。
            NotificationManager.IMPORTANCE_LOW,
        )
        notifyManager().createNotificationChannel(channel)
    }

    private fun postBusy(snapshot: Downloads.Snapshot) {
        val title = if (snapshot.busyCount > 1) {
            getString(R.string.dl_count, snapshot.busyCount)
        } else {
            getString(R.string.dl_downloading)
        }
        val body = when {
            snapshot.topTitle == null -> null
            snapshot.busyCount > 1 || snapshot.topPercent < 0 -> snapshot.topTitle
            else -> getString(R.string.dl_progress, snapshot.topTitle, snapshot.topPercent)
        }
        val progress = if (snapshot.topPercent in 0..100) snapshot.topPercent else -1
        notifyManager().notify(NOTIFICATION_ID, buildNotification(title, body, progress))
    }

    private fun buildNotification(title: String, body: String?, progress: Int): Notification {
        val tap = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val builder = Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setContentTitle(title)
            .setContentIntent(tap)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .setCategory(Notification.CATEGORY_PROGRESS)
        if (body != null) builder.setContentText(body)
        if (progress in 0..100) builder.setProgress(100, progress, false)
        return builder.build()
    }
}