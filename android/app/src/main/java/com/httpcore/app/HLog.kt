package com.httpcore.app

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import androidx.core.content.FileProvider
import java.io.BufferedOutputStream
import java.io.BufferedWriter
import java.io.File
import java.io.FileOutputStream
import java.io.OutputStreamWriter
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/**
 * 运行日志（安卓端）。
 *
 * 目标与桌面端一致：**完整留档、界面不展示、设置页一键导出**。
 *
 * - 日志写到应用私有目录 `files/logs/httpcore-YYYY-MM-DD.log`，不需要存储权限；
 * - 按天滚动；单文件超过 [MAX_FILE_BYTES] 自动改名为 `...-1.log` 再开新文件；
 * - 默认保留 [KEEP_DAYS] 天，整个目录超过 [MAX_TOTAL_BYTES] 先删最旧的；
 * - 未捕获异常（闪退）会连同调用栈写进日志，再交给系统默认处理器；
 * - 导出时把日志 + 设备/App 信息打成一个 zip，通过系统分享面板交给用户。
 *
 * 日志本身不会上传；只有用户主动点「导出运行日志」并选择分享目标时才会离开本机。
 */
object HLog {
    private const val TAG = "HTTPcore"
    private const val LOG_DIR = "logs"
    private const val MAX_FILE_BYTES = 4L * 1024 * 1024
    private const val KEEP_DAYS = 7
    private const val MAX_TOTAL_BYTES = 16L * 1024 * 1024

    private val lock = Any()
    private val stampFmt = SimpleDateFormat("yyyy-MM-dd HH:mm:ss.SSS", Locale.US)
    private val dayFmt = SimpleDateFormat("yyyy-MM-dd", Locale.US)

    private var app: Context? = null
    private var dir: File? = null
    private var writer: BufferedWriter? = null
    private var currentDay = ""
    private var currentBytes = 0L

    /** 进程级初始化；重复调用是安全的（只认第一次）。 */
    fun init(context: Context) {
        synchronized(lock) {
            if (app != null) return
            val ctx = context.applicationContext
            app = ctx
            val root = File(ctx.filesDir, LOG_DIR)
            if (!root.exists() && !root.mkdirs()) {
                Log.w(TAG, "日志目录创建失败: ${root.absolutePath}")
                return
            }
            dir = root
            pruneLocked(root)
            installCrashHandler()
            openLocked(root)
        }
        app?.let { i("App", "HTTPcore v${versionName(it)} 启动 · ${deviceSummary()}") }
    }

    fun isReady(): Boolean = app != null

    fun d(tag: String, msg: String) = write("D", tag, msg, null)
    fun i(tag: String, msg: String) = write("I", tag, msg, null)
    fun w(tag: String, msg: String, tr: Throwable? = null) = write("W", tag, msg, tr)
    fun e(tag: String, msg: String) = write("E", tag, msg, null)
    fun e(tag: String, msg: String, tr: Throwable?) = write("E", tag, msg, tr)
    fun e(tag: String, tr: Throwable) =
        write("E", tag, tr.message ?: tr.javaClass.simpleName, tr)

    /** 崩溃处理器会先调它，保证队列里的最后一行完整落盘。 */
    fun flushSync() {
        synchronized(lock) {
            try {
                writer?.flush()
            } catch (_: Throwable) {
            }
        }
    }

    private fun write(level: String, tag: String, msg: String, tr: Throwable?) {
        // 未初始化（比如 JVM 单元测试直接调压缩工具）时完全静默：
        // 不碰 android.util.Log，也不写文件，避免把测试环境弄崩。
        if (app == null) return
        val priority = when (level) {
            "D" -> Log.DEBUG
            "W" -> Log.WARN
            "E" -> Log.ERROR
            else -> Log.INFO
        }
        Log.println(priority, tag, if (tr == null) msg else "$msg\n${Log.getStackTraceString(tr)}")

        val now = Date()
        synchronized(lock) {
            val root = dir ?: return
            val text = buildString(160) {
                append(stampFmt.format(now))
                append(' ')
                append(level)
                append('/')
                append(tag)
                append(": ")
                append(msg)
                if (tr != null) {
                    append('\n')
                    append(Log.getStackTraceString(tr))
                }
                append('\n')
            }
            val day = dayFmt.format(now)
            if (day != currentDay) openLocked(root)
            if (currentBytes >= MAX_FILE_BYTES) openLocked(root, forceRoll = true)
            val out = writer ?: return
            try {
                out.write(text)
                out.flush()
                currentBytes += text.toByteArray(Charsets.UTF_8).size
            } catch (t: Throwable) {
                // 日志写失败不能反过来把业务搞崩：丢掉这一行，继续干活。
                Log.w(TAG, "运行日志写入失败", t)
            }
        }
    }

    private fun openLocked(root: File, forceRoll: Boolean = false) {
        if (forceRoll && writer != null) {
            closeWriterLocked()
            val cur = File(root, "httpcore-$currentDay.log")
            if (cur.exists()) {
                var n = 1
                while (File(root, "httpcore-$currentDay-$n.log").exists()) n++
                cur.renameTo(File(root, "httpcore-$currentDay-$n.log"))
            }
            pruneLocked(root)
        }
        val day = dayFmt.format(Date())
        if (writer != null && day == currentDay) return
        closeWriterLocked()
        val file = File(root, "httpcore-$day.log")
        try {
            writer = BufferedWriter(OutputStreamWriter(FileOutputStream(file, true), Charsets.UTF_8))
            currentDay = day
            currentBytes = if (file.exists()) file.length() else 0L
        } catch (t: Throwable) {
            writer = null
            currentDay = day
            Log.w(TAG, "运行日志文件打开失败: ${file.absolutePath}", t)
        }
    }

    private fun closeWriterLocked() {
        try {
            writer?.flush()
            writer?.close()
        } catch (_: Throwable) {
        }
        writer = null
    }

    private fun pruneLocked(root: File) {
        val files = root.listFiles { f -> f.isFile && f.name.endsWith(".log") }
            ?.sortedBy { it.lastModified() } ?: return
        val cutoff = System.currentTimeMillis() - KEEP_DAYS * 24L * 3600_000L
        var total = files.sumOf { it.length() }
        for (f in files) {
            val active = currentDay.isNotEmpty() && f.name == "httpcore-$currentDay.log"
            if (active) continue
            if (f.lastModified() < cutoff || total > MAX_TOTAL_BYTES) {
                val len = f.length()
                if (f.delete()) total -= len
            }
        }
    }

    private fun installCrashHandler() {
        val prev = Thread.getDefaultUncaughtExceptionHandler()
        if (prev is CrashHandler) return
        Thread.setDefaultUncaughtExceptionHandler(CrashHandler(prev))
    }

    private class CrashHandler(private val prev: Thread.UncaughtExceptionHandler?) :
        Thread.UncaughtExceptionHandler {
        override fun uncaughtException(t: Thread, e: Throwable) {
            try {
                HLog.e("崩溃", "线程 ${t.name} 发生未捕获异常", e)
                HLog.flushSync()
            } catch (_: Throwable) {
                // 崩溃处理里再抛异常只会掩盖原始问题，这里直接吞掉。
            }
            prev?.uncaughtException(t, e)
        }
    }

    // ---------------------------------------------------------------- 导出

    /** 清空全部运行日志（用户手动触发），返回删除的文件数。 */
    fun clear(context: Context): Int {
        synchronized(lock) {
            closeWriterLocked()
            currentDay = ""
            currentBytes = 0
            val root = dir ?: File(context.filesDir, LOG_DIR).also {
                dir = it
                it.mkdirs()
            }
            var n = 0
            root.listFiles()?.forEach { f ->
                if (f.isFile && f.name.endsWith(".log") && f.delete()) n++
            }
            openLocked(root)
            return n
        }
    }

    /**
     * 打包日志为 zip。
     *
     * @param extra 调用方补充的运行信息（服务端地址/名称等），不要放令牌。
     */
    fun export(context: Context, extra: String = ""): File {
        flushSync()
        val root = dir ?: File(context.filesDir, LOG_DIR).also {
            it.mkdirs()
            dir = it
        }
        val outDir = File(context.cacheDir, "exports").apply { mkdirs() }
        val stamp = SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date())
        val zip = File(outDir, "HTTPcore-logs-$stamp.zip")
        ZipOutputStream(BufferedOutputStream(FileOutputStream(zip))).use { zos ->
            fun put(name: String, bytes: ByteArray) {
                zos.putNextEntry(ZipEntry(name))
                zos.write(bytes)
                zos.closeEntry()
            }
            put("README.txt", readme().toByteArray(Charsets.UTF_8))
            put("device-info.txt", deviceInfo(context, extra).toByteArray(Charsets.UTF_8))
            val logs = root.listFiles { f -> f.isFile && f.name.endsWith(".log") }
                ?.sortedBy { it.name } ?: emptyList()
            for (f in logs) {
                zos.putNextEntry(ZipEntry("logs/${f.name}"))
                f.inputStream().use { input -> input.copyTo(zos, 64 * 1024) }
                zos.closeEntry()
            }
        }
        return zip
    }

    /** 系统分享面板：把导出的 zip 交给微信/邮件/文件管理器等。 */
    fun share(context: Context, zip: File) {
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", zip)
        val send = Intent(Intent.ACTION_SEND).apply {
            type = "application/zip"
            putExtra(Intent.EXTRA_STREAM, uri)
            putExtra(Intent.EXTRA_SUBJECT, "HTTPcore 运行日志")
            clipData = ClipData.newRawUri("HTTPcore logs", uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val chooser = Intent.createChooser(send, "导出运行日志").apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(chooser)
    }

    private fun readme(): String = """
        HTTPcore ${versionNameOrNull()} 运行日志
        ============================================================
        这个 zip 由「设置 → 运行日志 → 导出运行日志」生成，
        仅包含本机的运行日志和设备信息，不会自动上传。

        内容说明：
        - logs/httpcore-*.log  按天滚动的完整日志（HTTP 请求、配对、传输、错误、崩溃）
        - device-info.txt      设备/系统/App 信息（不含配对令牌）
        - README.txt           本文件

        排查问题时把整个 zip 发给开发者即可。
        导出时间：${stampNow()}
    """.trimIndent()

    /** SimpleDateFormat 不是线程安全的；所有格式化都走锁内。 */
    private fun stampNow(): String = synchronized(lock) { stampFmt.format(Date()) }

    private fun deviceInfo(context: Context, extra: String): String {
        val activity = if (context is android.app.Activity) context else null
        return buildString {
            appendLine("HTTPcore 运行环境（安卓端）")
            appendLine("============================================================")
            appendLine("程序版本    : ${versionName(context)}")
            appendLine("版本号      : ${versionCode(context)}")
            appendLine("包名        : ${context.packageName}")
            appendLine("厂商/型号   : ${Build.MANUFACTURER} ${Build.MODEL}")
            appendLine("设备/产品   : ${Build.DEVICE} / ${Build.PRODUCT}")
            appendLine("Android     : ${Build.VERSION.RELEASE} (SDK ${Build.VERSION.SDK_INT})")
            appendLine("ABI         : ${Build.SUPPORTED_ABIS.joinToString(", ")}")
            appendLine("语言/时区   : ${Locale.getDefault()} / ${java.util.TimeZone.getDefault().id}")
            appendLine("内存上限    : ${Runtime.getRuntime().maxMemory() / 1024 / 1024} MiB")
            appendLine("日志目录    : ${(dir ?: File(context.filesDir, LOG_DIR)).absolutePath}")
            appendLine("保留策略    : $KEEP_DAYS 天 / 目录上限 ${MAX_TOTAL_BYTES / 1024 / 1024} MiB")
            appendLine("导出时间    : ${stampNow()}")
            if (extra.isNotBlank()) {
                appendLine()
                appendLine("---- 运行信息（令牌已省略）----")
                appendLine(extra.trim())
            }
            activity?.let { appendLine("窗口尺寸    : ${it.window.decorView.width} x ${it.window.decorView.height}") }
        }
    }

    @Suppress("DEPRECATION")
    private fun versionName(context: Context): String =
        runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }
            .getOrNull() ?: "?"

    private fun versionNameOrNull(): String = app?.let { versionName(it) } ?: "?"

    @Suppress("DEPRECATION")
    private fun versionCode(context: Context): Long {
        val info = runCatching {
            context.packageManager.getPackageInfo(context.packageName, 0)
        }.getOrNull() ?: return 0
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info.longVersionCode else info.versionCode.toLong()
    }

    private fun deviceSummary(): String =
        "${Build.MANUFACTURER} ${Build.MODEL} · Android ${Build.VERSION.RELEASE} (SDK ${Build.VERSION.SDK_INT})"
}