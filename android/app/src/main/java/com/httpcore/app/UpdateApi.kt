package com.httpcore.app

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.OkHttpClient
import okhttp3.Request
import java.util.concurrent.TimeUnit

/**
 * 更新检查（GitHub Releases）。
 *
 * 发布包传到 GitHub Releases；国内网络直连 GitHub 经常失败，所以检查/下载地址
 * 支持镜像前缀：`<mirror>/https://github.com/...`（ghproxy 一类反代通用形式）。
 *
 * 与服务端 `src/update.rs` 保持同一套规则：
 * - 仓库固定为 [REPO]；
 * - 镜像为空 → 直连；已经带镜像前缀的地址不重复叠加；
 * - 版本比较只看前三段数字，忽略 `v` 前缀与预发布后缀；
 * - 只检查新版本并给出发布页 / APK 下载入口，不自动安装。
 */
object UpdateApi {
    /** GitHub 仓库（和服务端 `src/update.rs` 的 REPO 一致）。 */
    const val REPO = "shiruiyi/HTTPcore"

    /** 自动检查更新的最短间隔：24 小时。 */
    const val AUTO_INTERVAL_MS = 24L * 60 * 60 * 1000

    fun latestApiUrl(): String = "https://api.github.com/repos/$REPO/releases/latest"

    fun releasesPageUrl(): String = "https://github.com/$REPO/releases"

    /** 给 GitHub 地址套镜像前缀（幂等）。 */
    fun withMirror(mirror: String, url: String): String {
        val m = mirror.trim().trimEnd('/')
        if (m.isEmpty() || url.startsWith(m)) return url
        return "$m/$url"
    }

    /** 语义版本比较：忽略 v 前缀、预发布后缀，只比前三段数字。 */
    fun isNewer(current: String, latest: String): Boolean {
        val parse = { s: String ->
            s.trim().trimStart('v', 'V')
                .split('-', '+').first()
                .split('.')
                .map { it.trim().toIntOrNull() ?: 0 }
        }
        val a = parse(current)
        val b = parse(latest)
        for (i in 0 until 3) {
            val x = a.getOrElse(i) { 0 }
            val y = b.getOrElse(i) { 0 }
            if (y != x) return y > x
        }
        return false
    }

    /** 自动检查是否到期：上次没查过，或距上次检查已满 24 小时。 */
    fun autoDue(auto: Boolean, lastCheckMs: Long, nowMs: Long): Boolean =
        auto && (lastCheckMs <= 0L || nowMs - lastCheckMs >= AUTO_INTERVAL_MS)

    /**
     * 一次检查的结果。
     * `ok = false` 时 `note` 是给用户看的失败原因（网络不通 / API 限流 / 没有发布版本等）。
     */
    data class Result(
        val supported: Boolean = true,
        val current: String = "",
        val latest: String = "",
        val newer: Boolean = false,
        val note: String,
        val url: String,
        val releaseUrl: String = "",
        val apkUrl: String = "",
        val exeUrl: String = "",
        val ok: Boolean = true,
    )

    /**
     * 解析 `releases/latest` 的 JSON（纯函数，方便单测）。
     * 输入非法 / 缺少 tag_name 时返回 `ok = false`。
     */
    fun parseRelease(currentVersion: String, mirror: String, apiUrl: String, body: String): Result {
        val root = runCatching { Json.parseToJsonElement(body).jsonObject }.getOrElse {
            return Result(ok = false, current = currentVersion, url = apiUrl,
                note = "GitHub 返回的不是合法 JSON：${it.message ?: it.javaClass.simpleName}")
        }
        val tag = root["tag_name"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
        if (tag.isEmpty()) {
            return Result(ok = false, current = currentVersion, url = apiUrl,
                note = "发布信息里没有版本号（tag_name）")
        }
        val latest = tag.trimStart('v', 'V')
        val htmlUrl = root["html_url"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
        val releaseUrl = withMirror(mirror, htmlUrl.ifEmpty { releasesPageUrl() })
        var exeUrl = ""
        var apkUrl = ""
        val assets = root["assets"]?.let { runCatching { it.jsonArray }.getOrNull() }
        if (assets != null) {
            for (el in assets) {
                val a = runCatching { el.jsonObject }.getOrNull() ?: continue
                val name = a["name"]?.jsonPrimitive?.contentOrNull?.lowercase().orEmpty()
                val url = a["browser_download_url"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
                if (url.isEmpty()) continue
                if (exeUrl.isEmpty() && name.endsWith(".exe")) {
                    exeUrl = withMirror(mirror, url)
                } else if (apkUrl.isEmpty() && name.endsWith(".apk")) {
                    apkUrl = withMirror(mirror, url)
                }
            }
        }
        val newer = isNewer(currentVersion, latest)
        val note = if (newer) "发现新版本 v$latest（当前 v$currentVersion）"
                   else "已是最新版本 v$currentVersion"
        return Result(
            supported = true,
            current = currentVersion,
            latest = latest,
            newer = newer,
            note = note,
            url = apiUrl,
            releaseUrl = releaseUrl,
            apkUrl = apkUrl,
            exeUrl = exeUrl,
            ok = true,
        )
    }

    /**
     * 解析 GitHub Releases Atom 源里的最新一条（没有 entry 返回 null）。
     * API 限流时用它兜底：能拿 tag 和发布页，资产地址按发布命名 `HTTPcore-<版本>.<ext>` 拼。
     */
    fun parseAtomRelease(currentVersion: String, mirror: String, apiUrl: String, feed: String): Result? {
        val start = feed.indexOf("<entry>")
        if (start < 0) return null
        val entry = feed.substring(start).let { s ->
            val end = s.indexOf("</entry>")
            if (end >= 0) s.substring(0, end) else s
        }
        val tStart = entry.indexOf("<title")
        if (tStart < 0) return null
        val tEnd = entry.indexOf("</title>", tStart)
        if (tEnd < 0) return null
        val raw = entry.substring(tStart + 6, tEnd)
        var title = (raw.substringAfter('>', raw)).trim()
        if (title.startsWith("<![CDATA[") && title.endsWith("]]>")) {
            title = title.removePrefix("<![CDATA[").removeSuffix("]]>").trim()
        }
        if (title.isEmpty()) return null
        val latest = title.trimStart('v', 'V')
        var href = ""
        var from = 0
        while (true) {
            val i = entry.indexOf("href=\"", from)
            if (i < 0) break
            val st = i + 6
            val e = entry.indexOf('"', st)
            if (e < 0) break
            val u = entry.substring(st, e)
            if (u.contains("/releases/tag/")) {
                href = u
                break
            }
            from = e + 1
        }
        if (href.isEmpty()) href = "https://github.com/$REPO/releases/tag/$title"
        val newer = isNewer(currentVersion, latest)
        return Result(
            supported = true,
            current = currentVersion,
            latest = latest,
            newer = newer,
            note = if (newer) "发现新版本 v$latest（当前 v$currentVersion）"
                   else "已是最新版本 v$currentVersion",
            url = apiUrl,
            releaseUrl = withMirror(mirror, href),
            apkUrl = withMirror(
                mirror,
                "https://github.com/$REPO/releases/download/$title/HTTPcore-$latest.apk",
            ),
            exeUrl = withMirror(
                mirror,
                "https://github.com/$REPO/releases/download/$title/HTTPcore-$latest.exe",
            ),
            ok = true,
        )
    }

    /**
     * 联网检查一次（阻塞，调用方放到 IO 线程）。
     * 使用系统公共 CA 校验 GitHub（不经过服务端那套证书指纹）；GitHub API 未认证
     * 每小时 60 次，碰到限流会给出可读提示而不是抛异常。
     */
    fun fetchLatest(currentVersion: String, mirror: String): Result {
        val api = withMirror(mirror, latestApiUrl())
        return try {
            val client = OkHttpClient.Builder()
                .connectTimeout(8, TimeUnit.SECONDS)
                .readTimeout(15, TimeUnit.SECONDS)
                .callTimeout(20, TimeUnit.SECONDS)
                .build()
            val req = Request.Builder()
                .url(api)
                .header("Accept", "application/vnd.github+json")
                .header("User-Agent", "HTTPcore-Updater")
                .build()
            client.newCall(req).execute().use { resp ->
                val text = resp.body?.string() ?: ""
                when {
                    resp.code == 404 -> Result(ok = false, current = currentVersion, url = api,
                        note = "仓库 $REPO 还没有发布任何版本（HTTP 404）；发布页：${releasesPageUrl()}")
                    resp.code == 403 || resp.code == 429 || resp.code >= 500 -> {
                        // API 匿名限流（每小时 60 次）或 API 被网络拦掉时，退回 Releases Atom 源。
                        fetchAtom(client, currentVersion, mirror, api) ?: Result(
                            ok = false, current = currentVersion, url = api,
                            note = "GitHub API 限流或拒绝访问（HTTP ${resp.code}）：匿名接口每小时 60 次，稍后再试；也可以填写可访问 api.github.com 的镜像",
                        )
                    }
                    resp.isSuccessful -> parseRelease(currentVersion, mirror, api, text)
                    else -> {
                        val msg = runCatching {
                            Json.parseToJsonElement(text).jsonObject["message"]
                                ?.jsonPrimitive?.contentOrNull
                        }.getOrNull().orEmpty()
                        Result(ok = false, current = currentVersion, url = api,
                            note = "检查更新失败（HTTP ${resp.code}）" + if (msg.isBlank()) "" else "：$msg")
                    }
                }
            }
        } catch (e: Exception) {
            // api.github.com 不通（国内直连常见）时，仍试一次 github.com 的 Atom 源。
            val fallbackClient = runCatching {
                OkHttpClient.Builder()
                    .connectTimeout(8, TimeUnit.SECONDS)
                    .readTimeout(15, TimeUnit.SECONDS)
                    .callTimeout(20, TimeUnit.SECONDS)
                    .build()
            }.getOrNull()
            if (fallbackClient != null) {
                fetchAtom(fallbackClient, currentVersion, mirror, api)?.let { return it }
            }
            Result(ok = false, current = currentVersion, url = api,
                note = "检查更新失败：${e.message ?: e.javaClass.simpleName}")
        }
    }

    /** 读 Releases Atom 源做兜底；无法访问返回 null。 */
    private fun fetchAtom(
        client: OkHttpClient,
        currentVersion: String,
        mirror: String,
        apiUrl: String,
    ): Result? {
        val atomUrl = withMirror(mirror, "https://github.com/$REPO/releases.atom")
        val req = Request.Builder()
            .url(atomUrl)
            .header("User-Agent", "HTTPcore-Updater")
            .build()
        val feed = runCatching {
            client.newCall(req).execute().use { a ->
                if (a.isSuccessful) a.body?.string().orEmpty() else ""
            }
        }.getOrDefault("")
        if (feed.isEmpty()) return null
        if (!feed.contains("<entry>")) {
            return Result(ok = false, current = currentVersion, url = apiUrl,
                note = "仓库 $REPO 还没有发布任何版本；发布页：${releasesPageUrl()}")
        }
        return parseAtomRelease(currentVersion, mirror, apiUrl, feed)
    }
}