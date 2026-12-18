package com.ruic.musicdock

import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/**
 * 拉取并解析 Rust 引擎的下载队列 API（GET {baseUrl}api/downloads）。
 *
 * MainActivity（判断是否要启动前台服务）与 DownloadService（通知栏进度）共用。
 * 响应格式见 native/src/jobs.rs 的 snapshot()：
 * {"active":[...],"recent":[...],"concurrency":N}
 * 任务状态：queued/resolving/downloading/tagging 为进行中；done/canceled/failed 为终态
 * （终态任务会被移入 recent，正常情况下不出现在 active 里，这里仍做防御性过滤）。
 *
 * 只在后台线程调用（HTTP 同步请求）。
 */
internal object Downloads {

    class Snapshot(
        val busyCount: Int,
        val topTitle: String?,
        val topPercent: Int,
    ) {
        val busy: Boolean get() = busyCount > 0
    }

    private val BUSY_STATES = setOf("queued", "resolving", "downloading", "tagging")

    /** 网络/解析出错返回 null；由调用方决定处理方式（服务按暂不忙碌处理，Activity 直接忽略）。 */
    fun fetch(baseUrl: String): Snapshot? {
        val conn = (URL(baseUrl + "api/downloads").openConnection() as HttpURLConnection).apply {
            connectTimeout = 5_000
            readTimeout = 5_000
            requestMethod = "GET"
        }
        try {
            val text = conn.inputStream.bufferedReader().use { it.readText() }
            val active: JSONArray = JSONObject(text).optJSONArray("active") ?: return null
            var busyCount = 0
            var topTitle: String? = null
            var topPercent = -1
            for (i in 0 until active.length()) {
                val job = active.optJSONObject(i) ?: continue
                if (job.optString("status") !in BUSY_STATES) continue
                busyCount++
                if (topTitle == null) {
                    topTitle = job.optJSONObject("track")
                        ?.optString("title")
                        ?.takeIf { it.isNotEmpty() }
                    topPercent = job.optInt("percent", -1)
                }
            }
            return Snapshot(busyCount, topTitle, topPercent)
        } finally {
            conn.disconnect()
        }
    }
}