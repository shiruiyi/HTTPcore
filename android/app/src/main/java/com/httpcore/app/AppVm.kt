package com.httpcore.app

import android.Manifest
import android.app.Application
import android.app.DownloadManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.documentfile.provider.DocumentFile
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.io.RandomAccessFile
import java.security.MessageDigest
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.ConcurrentHashMap

class Store(ctx: Context) {
    private val sp = ctx.getSharedPreferences("httpcore", Context.MODE_PRIVATE)
    var token: String
        get() = SecureBox.decrypt(sp.getString("token", "") ?: "")
        set(v) = sp.edit().putString("token", SecureBox.encrypt(v)).apply()
    /** 客户端请求签名密钥（每次配对时由服务端下发） */
    var clientKey: String
        get() = SecureBox.decrypt(sp.getString("client_key", "") ?: "")
        set(v) = sp.edit().putString("client_key", SecureBox.encrypt(v)).apply()
    var serverId: String
        get() = sp.getString("server_id", "") ?: ""
        set(v) = sp.edit().putString("server_id", v).apply()
    var host: String
        get() = sp.getString("host", "") ?: ""
        set(v) = sp.edit().putString("host", v).apply()
    var port: Int
        get() = sp.getInt("port", 48620)
        set(v) = sp.edit().putInt("port", v).apply()
    var serverName: String
        get() = sp.getString("server_name", "") ?: ""
        set(v) = sp.edit().putString("server_name", v).apply()

    /** 本机自定义名称（服务端 Device.custom_name 的本地镜像；空 = 用型号名）。 */
    var deviceName: String
        get() = sp.getString("device_name", "") ?: ""
        set(v) = sp.edit().putString("device_name", v).apply()

    /** 最近一次在局域网里发现到的地址（和当前连接地址分开存，才能做到「局域网优先」） */
    var lanHost: String
        get() = sp.getString("lan_host", "") ?: ""
        set(v) = sp.edit().putString("lan_host", v).apply()
    var lanPort: Int
        get() = sp.getInt("lan_port", 48620)
        set(v) = sp.edit().putInt("lan_port", v).apply()

    /** 当前连接方式：lan / ipv4 / ipv6 / ddns / frp / manual / last */
    var activeKind: String
        get() = sp.getString("active_kind", "") ?: ""
        set(v) = sp.edit().putString("active_kind", v).apply()

    /** 线路模式：auto（默认，局域网优先 + 稳定远程兜底）/ manual（固定用户选的地址） */
    var lineMode: String
        get() = sp.getString("line_mode", "auto") ?: "auto"
        set(v) = sp.edit().putString("line_mode", v).apply()

    /** 手动线路选中的地址（完整基地址）；空 = 还没选 */
    var manualUrl: String
        get() = sp.getString("manual_url", "") ?: ""
        set(v) = sp.edit().putString("manual_url", v).apply()

    /** 远程访问密钥：局域网配对成功后由服务端 /api/info 自动下发，用于异地直接配对 */
    var remoteKey: String
        get() = SecureBox.decrypt(sp.getString("remote_key", "") ?: "")
        set(v) = sp.edit().putString("remote_key", SecureBox.encrypt(v)).apply()

    /** 服务端是否开启「远程密钥配对」（跟着 /api/info 更新，供设置页提示） */
    var remoteKeyEnabled: Boolean
        get() = sp.getBoolean("remote_key_enabled", false)
        set(v) = sp.edit().putBoolean("remote_key_enabled", v).apply()

    /**
     * 当前连接的完整基地址（含端口、IPv6 方括号）。
     * 不能只靠 host/port 反推：frp 的域名入口通常是 443，反推会补成 48620。
     */
    var activeBase: String
        get() = sp.getString("active_base", "") ?: ""
        set(v) = sp.edit().putString("active_base", v).apply()

    /** 远程候选（服务端下发 + 手填），JSON：SavedEndpoints */
    var endpointsJson: String
        get() = sp.getString("endpoints_json", "") ?: ""
        set(v) = sp.edit().putString("endpoints_json", v).apply()

    /** 服务端 TLS 叶子证书 SHA-256；为空表示还没完成过一次 HTTPS 配对。 */
    var tlsFingerprint: String
        get() = SecureBox.decrypt(sp.getString("tls_fp", "") ?: "")
        set(v) = sp.edit().putString("tls_fp", SecureBox.encrypt(v)).apply()

    /** 服务端声明的证书域名（DDNS）。Let's Encrypt 续期换证书时用它核对新证书 SAN。 */
    var serverDomain: String
        get() = sp.getString("server_domain", "") ?: ""
        set(v) = sp.edit().putString("server_domain", v).apply()

    /** 下载保存位置（相对于手机「下载」目录，可多级，如 HTTPcore/接收） */
    var downloadSubdir: String
        get() = sp.getString("download_subdir", "HTTPcore") ?: "HTTPcore"
        set(v) = sp.edit().putString("download_subdir", v).apply()

    /**
     * 允许电脑直接向这台手机下发文件（默认勾选）。
     *
     * 勾选：电脑点「下载到设备」立刻开始下载。
     * 取消：任务先停在服务端 `pending_consent`，手机上弹窗点「接受」才真正开始。
     * 这个偏好会通过 `/api/push/pref` 同步给电脑端。
     */
    var pushAutoAccept: Boolean
        get() = sp.getBoolean("push_auto_accept", true)
        set(v) = sp.edit().putBoolean("push_auto_accept", v).apply()

    /** v1.39：手动断开状态。true = 用户主动断开/被电脑端断开，保留配对信息，
     *  重启 App 也不会自动重连，必须点「连接」。普通断网不会改它。 */
    var manualDisconnected: Boolean
        get() = sp.getBoolean("manual_disconnected", false)
        set(v) = sp.edit().putBoolean("manual_disconnected", v).apply()

    /** v1.39：设备互聊「通告此设备」（默认关闭：不主动暴露，也不参与互聊）。 */
    var peerAnnounce: Boolean
        get() = sp.getBoolean("peer_announce", false)
        set(v) = sp.edit().putBoolean("peer_announce", v).apply()

    /** v1.39：允许接受其他设备发来的文件（默认关闭：只收发消息）。 */
    var peerAcceptFiles: Boolean
        get() = sp.getBoolean("peer_accept_files", false)
        set(v) = sp.edit().putBoolean("peer_accept_files", v).apply()

    /**
     * v1.41.2：设备互聊「本地清空」水位（JSON：peer id -> 最大消息 id）。
     * 只在本机隐藏 <= 水位的旧消息，不删服务端历史，也不影响其他设备。
     */
    var peerCleared: String
        get() = sp.getString("peer_cleared", "{}") ?: "{}"
        set(v) = sp.edit().putString("peer_cleared", v).apply()

    /** 手动输入配对时上次填的完整地址（下次打开对话框直接带出来，省得重新抄） */
    var manualAddress: String
        get() = sp.getString("manual_address", "") ?: ""
        set(v) = sp.edit().putString("manual_address", v).apply()

    /** 用户点了「跳过配对」：允许先进 App（只读本机文件），顶部会显示「未配对」 */
    var skippedPairing: Boolean
        get() = sp.getBoolean("skipped_pairing", false)
        set(v) = sp.edit().putBoolean("skipped_pairing", v).apply()

    /** 视频解码偏好：auto / hardware / software（手机有硬解/软解 codec 之分） */
    var videoDecoder: String
        get() = sp.getString("video_decoder", "auto") ?: "auto"
        set(v) = sp.edit().putString("video_decoder", v).apply()

    /** 共享文件页排序：new / size / name；默认按修改时间从新到旧 */
    var fileSort: String
        get() = sp.getString("file_sort", "new") ?: "new"
        set(v) = sp.edit().putString("file_sort", v).apply()

    /** 待上传/待发送队列（JSON） */
    var outbox: String
        get() = sp.getString("outbox", "[]") ?: "[]"
        set(v) = sp.edit().putString("outbox", v).apply()

    /**
     * 「下载到设备」任务记录（JSON）：任务 id + 已完成的文件序号。
     * 服务端会一直保留任务直到手机回执，所以 App 被杀掉后重连还能从断点继续。
     */
    var pushTasks: String
        get() = sp.getString("push_tasks", "[]") ?: "[]"
        set(v) = sp.edit().putString("push_tasks", v).apply()

    var nextPlanId: Long
        get() = sp.getLong("next_plan_id", 1L)
        set(v) = sp.edit().putLong("next_plan_id", v).apply()

    // ────────────────────────────────────────────── v1.37：后台运行 / 通知
    /**
     * 后台常驻（前台服务 + 常驻通知）。默认开：用户装这个 App 就是为了随时收发消息，
     * 「杀进程就收不到」才是意外；通知渠道/权限由设置页引导开启。
     */
    var backgroundRun: Boolean
        get() = sp.getBoolean("background_run", true)
        set(v) = sp.edit().putBoolean("background_run", v).apply()

    /** 开机自启：系统启动后恢复后台服务。默认开。 */
    var bootStart: Boolean
        get() = sp.getBoolean("boot_start", true)
        set(v) = sp.edit().putBoolean("boot_start", v).apply()

    /** 后台服务已经通知过的最大消息 id：用它去重，避免同一条消息反复弹通知。 */
    var lastNotifiedMsgId: Long
        get() = sp.getLong("last_notified_msg_id", 0L)
        set(v) = sp.edit().putLong("last_notified_msg_id", v).apply()

    /** 通知权限只主动请求一次：用户拒绝后由设置页引导，不在每次启动时反复弹系统框。 */
    var notiAskedOnce: Boolean
        get() = sp.getBoolean("noti_asked_once", false)
        set(v) = sp.edit().putBoolean("noti_asked_once", v).apply()

    /** v1.41：首次启动的权限引导是否已完成 / 已全部跳过（设置页可重新打开）。 */
    var permGuideDone: Boolean
        get() = sp.getBoolean("perm_guide_done", false)
        set(v) = sp.edit().putBoolean("perm_guide_done", v).apply()

    /**
     * 使用条款同意状态存在**独立的** SharedPreferences 里：
     * 断开配对会 `clear()` 主偏好，但不应该把「用户已经同意的法律文本」一并删掉
     * （否则每断一次配对都要重新弹一次条款，用户会以为程序在耍他）。
     */
    private val legal = ctx.getSharedPreferences("httpcore_legal", Context.MODE_PRIVATE)

    var termsAccepted: Boolean
        get() = legal.getBoolean("terms_accepted", false)
        set(v) = legal.edit().putBoolean("terms_accepted", v).apply()

    /** 已同意的条款版本；与 [com.httpcore.app.Terms.VERSION] 不一致时重新要求同意。 */
    var termsVersion: Int
        get() = legal.getInt("terms_version", 0)
        set(v) = legal.edit().putInt("terms_version", v).apply()

    /** 同意时间（仅本机展示/留痕）。 */
    var termsAcceptedMs: Long
        get() = legal.getLong("terms_accepted_ms", 0L)
        set(v) = legal.edit().putLong("terms_accepted_ms", v).apply()

    // ────────────────────────────────────────────── v1.37：更新（接口预留）
    /** 自动检查更新。默认关：不少用户在内网环境，App 不应该自己联网。 */
    var updateAuto: Boolean
        get() = sp.getBoolean("update_auto", false)
        set(v) = sp.edit().putBoolean("update_auto", v).apply()

    /** 更新镜像前缀（例如 https://ghproxy.example）。空 = 直连 GitHub。 */
    var updateMirror: String
        get() = sp.getString("update_mirror", "") ?: ""
        set(v) = sp.edit().putString("update_mirror", v).apply()

    /** 上次检查更新的时间与结果（接口接入后填）。 */
    var lastUpdateCheckMs: Long
        get() = sp.getLong("last_update_check_ms", 0L)
        set(v) = sp.edit().putLong("last_update_check_ms", v).apply()

    /** 老版本把 token/client_key/remote_key/tls_fp 明文写在 SharedPreferences 里：
     *  启动时顺手加密迁移一次，之后读到的就是密文。 */
    init {
        runCatching {
            val keys = listOf("token", "client_key", "remote_key", "tls_fp")
            var changed = false
            val ed = sp.edit()
            for (k in keys) {
                val raw = sp.getString(k, "") ?: ""
                if (raw.isNotEmpty() && !SecureBox.isEncrypted(raw)) {
                    ed.putString(k, SecureBox.encrypt(raw))
                    changed = true
                }
            }
            if (changed) ed.apply()
        }
    }

    fun clear() = sp.edit().clear().apply()
}

/** 规范化下载子目录：去掉 ..、控制字符，空则回退 HTTPcore。 */
fun normDownloadDir(raw: String): String {
    val parts = raw.trim().replace('\\', '/').split('/')
        .map { it.trim() }
        .filter { it.isNotEmpty() && it != "." && it != ".." }
    return parts.joinToString("/").ifEmpty { "HTTPcore" }
}

data class DownloadItem(
    val name: String,
    val done: Long,
    val total: Long,
    val state: String,
    val savedPath: String = "",
)

/** 排队中的下载任务（用于传输任务浮层显示真实任务数）。 */
data class QueuedDownload(
    val id: Long,
    val name: String,
    val files: Int = 1,
)

/**
 * 电脑下发到手机的任务记录（可持久化）。
 *
 * 只存「任务 id + 已完成文件序号」：清单每次从服务端分页重拉，不把几万条 JSON
 * 塞进 SharedPreferences；[done] 保证断线重连/App 重启后不会重复下载已完成文件。
 */
data class PushTaskRec(
    val id: Long,
    val title: String,
    val root: String,
    val files: Int,
    val bytes: Long,
    val done: MutableSet<Int> = mutableSetOf(),
)

/** 计划任务：服务端不在线时先把消息/文件排进队列，连接后自动上传。 */
data class PlanItem(
    val id: Long,
    val kind: String,
    val text: String = "",
    val uri: String = "",
    val dir: String = "",
    val name: String = "",
    val ts: Long = System.currentTimeMillis(),
    val done: Long = 0,
    val total: Long = 0,
    val status: String = "等待连接",
    val reason: String = "",
    /** 批量打包上传时缓存的本地 zip 路径（离线排队必须能持久化） */
    val localPath: String = "",
    /** 批量上传的 session（断点续传与重试都靠它） */
    val session: String = "",
    /** 打包时顺带算出的整包 SHA-256（上传时直接带上，不再整包预读一遍） */
    val sha256: String = "",
    /** 这个包里大概有多少个文件（仅用于展示） */
    val scanCount: Int = 0,
) {
    val path: String
        get() = if (dir.isEmpty()) name else "$dir/$name"
}

/** 本地自动解压需要密码时，等用户输入（archive 已保存到「下载」，取消就保留它） */
data class PendingArchive(
    val archive: File,
    val destDir: File,
    val folderName: String,
    val relDir: String,
    val seq: Int,
    /** 已经存进「下载」的 zip 引用；密码输入成功后连同它一起清掉。 */
    val savedZipPath: SavedRef? = null,
)

/** 保存到「下载」的引用：展示路径 +（Android 10+）MediaStore URI 或直写文件；取消时按引用回滚。 */
data class SavedRef(val label: String, val uri: Uri? = null, val file: File? = null)

/** 保存到「下载」的结果：数量 + 每个文件的引用（取消时按这个回滚）。 */
private data class SaveResult(val count: Int, val saved: List<SavedRef>)

/** 本地文件页的压缩/解压/删除进度（进度卡常驻在本地页顶部）。 */
data class LocalTask(
    val title: String,
    val status: String = "准备中",
    val done: Int = 0,
    val total: Int = 0,
    val doneBytes: Long = 0,
    val totalBytes: Long = 0,
    /** 额外的一行说明，例如「已删除 128 个文件」「已整理 64 项」。 */
    val detail: String = "",
)

/** 上传前的客户端打包进度（选文件 -> 直接流式写 zip）。 */
data class PackTask(
    val title: String,
    val stage: String = "读取文件",
    val done: Int = 0,
    val total: Int = 0,
    val cancellable: Boolean = true,
    val doneBytes: Long = 0,
    val totalBytes: Long = 0,
)

/** 本地解压任务：遇到密码时暂停，用户输入后从 index 处继续。 */
data class LocalExtractJob(
    val archives: List<File>,
    val destDir: File,
    /** 每个压缩包解到「保存目录/包名/」里的同名子文件夹（默认开，避免覆盖） */
    val makeFolder: Boolean,
    val index: Int = 0,
)

class SourceGoneException(message: String) : Exception(message)

/// 大文件阈值：超过它才值得开多连接分段（小文件多开连接反而被请求头开销拖慢）。
private const val SEG_MIN = 32L * 1024 * 1024

/**
 * 纯函数版连接数选择（方便 JVM 单测）：
 * 外网固定 2；局域网按文件数 4~8，再按总量/最大文件加档，封顶 8。
 */
internal fun adaptiveConnections(fileCount: Int, totalBytes: Long, largest: Long, lan: Boolean): Int {
    if (fileCount <= 0) return 1
    if (!lan) return 2
    var c = when {
        fileCount >= 32 -> 8
        fileCount >= 8 -> 6
        fileCount >= 3 -> 5
        else -> 4
    }
    if (totalBytes >= 2L * 1024 * 1024 * 1024) c += 1
    if (largest >= 512L * 1024 * 1024) c = maxOf(c, 6)
    return c.coerceIn(2, 8)
}

/**
 * 权重分配：每个文件至少 1 条连接；总连接有富余时优先给大文件，
 * 这样一个 3 GB 文件能开 6~8 段，而 1000 个小文件就是 6~8 个并发文件。
 * 混合场景下最大文件占主导时，额外给它一半连接，避免被小文件拖死。
 */
internal fun adaptiveWeights(sizes: List<Long>, connections: Int, segMin: Long): IntArray {
    val n = sizes.size
    val w = IntArray(n) { 1 }
    if (n == 0) return w
    val total = sizes.sum().coerceAtLeast(1)
    val largest = sizes.maxOrNull() ?: 0
    val li = sizes.indices.maxByOrNull { sizes[it] } ?: 0
    if (n >= connections && connections >= 4 &&
        largest >= 512L * 1024 * 1024 && largest * 2 >= total
    ) {
        w[li] = (connections / 2).coerceAtLeast(2)
    }
    var extra = if (n < connections) connections - n else 0
    if (extra > 0) {
        val eligible = sizes.indices
            .filter { sizes[it] >= segMin }
            .sortedByDescending { sizes[it] }
        var k = 0
        var guard = 0
        while (extra > 0 && eligible.isNotEmpty() && guard++ < connections * 8) {
            val i = eligible[k % eligible.size]
            val cap = if (n == 1) connections else (connections / 2).coerceAtLeast(2)
            if (w[i] < cap) {
                w[i]++
                extra--
            }
            k++
        }
    }
    return w
}

/**
 * 分段续传的固定布局：段数/每段长度只在**第一次**开始下载时定一次。
 *
 * 以前每次续传都按「当前网络」重新算连接数（局域网 5~8、外网 2），但续传的 `.hcseg.part`
 * 已经按旧段长预分配好了。换网后拿旧 sidecar 的 `done[]` 去套新段边界，会把字节拼到
 * 错误偏移上：文件长度刚好等于总大小，SHA-256 却对不上 —— 用户看到的就是
 * 「切换网络后继续下载，下完提示校验失败」。
 */
internal class SegLayout(val lens: LongArray) {
    val n: Int get() = lens.size
    val total: Long get() = lens.sum()

    fun starts(): LongArray {
        val out = LongArray(n)
        var at = 0L
        for (i in lens.indices) {
            out[i] = at
            at += lens[i]
        }
        return out
    }

    fun ends(): LongArray {
        val s = starts()
        return LongArray(n) { s[it] + lens[it] }
    }
}

/** 首次下载时的分段布局（与 v1.32 的切段公式保持一致）。 */
internal fun segLayoutFor(total: Long, connections: Int): SegLayout {
    if (total <= 0L) return SegLayout(LongArray(0))
    val byConn = connections.coerceIn(2, 8).toLong()
    val bySize = ((total + SEG_MIN - 1) / SEG_MIN).coerceAtLeast(2)
    val n = minOf(byConn, bySize, total.coerceAtMost(64L)).toInt().coerceAtLeast(1)
    val segLen = (total + n - 1) / n
    return SegLayout(LongArray(n) { i ->
        minOf(total, (i + 1) * segLen) - i * segLen
    })
}

/** 读 sidecar 里记录的旧布局；total 对不上、段数/段长非法都当没有（宁可重下，不拼坏文件）。
 *  格式（纯文本，便于 JVM 单测，不依赖 org.json）：
 *  `hcseg2` / total / 每段长度(逗号分隔) / 每段已完成字节数(逗号分隔)。 */
internal fun decodeSegLayout(raw: String?, total: Long): SegLayout? {
    if (raw.isNullOrBlank()) return null
    val lines = raw.trim().lines()
    if (lines.size < 3 || lines[0] != "hcseg2") return null
    if (lines[1].toLongOrNull() != total) return null
    val parts = lines[2].split(',')
    if (parts.size !in 1..64) return null
    val lens = LongArray(parts.size)
    for (i in lens.indices) {
        val v = parts[i].toLongOrNull() ?: return null
        if (v <= 0L) return null
        lens[i] = v
    }
    val layout = SegLayout(lens)
    return if (layout.total == total) layout else null
}

/** 读每段已完成字节数；长度/范围不合法就整份作废（返回 null = 从头下）。 */
internal fun decodeSegDone(raw: String?, layout: SegLayout): LongArray? {
    if (raw.isNullOrBlank() || layout.n == 0) return null
    val lines = raw.trim().lines()
    if (lines.size < 4 || lines[0] != "hcseg2") return null
    val parts = lines[3].split(',')
    if (parts.size != layout.n) return null
    val out = LongArray(layout.n)
    for (i in out.indices) {
        val v = parts[i].toLongOrNull() ?: return null
        if (v < 0L || v > layout.lens[i]) return null
        out[i] = v
    }
    return out
}

internal fun encodeSegSidecar(layout: SegLayout, done: LongArray): String = buildString {
    append("hcseg2\n")
    append(layout.total)
    append('\n')
    append(layout.lens.joinToString(","))
    append('\n')
    append(done.joinToString(","))
}

/// 这个 kotlinx-coroutines 版本的 Semaphore 没有 acquire(n)/release(n)，手动凑。
private suspend fun Semaphore.acquireN(n: Int) {
    repeat(n.coerceAtLeast(1)) { acquire() }
}

private fun Semaphore.releaseN(n: Int) {
    repeat(n.coerceAtLeast(1)) { release() }
}

/** 缓存临时文件名用的短摘要（不同目录的同名文件不能共用 .part）。 */
private fun String.digestTag(): String =
    MessageDigest.getInstance("SHA-256")
        .digest(toByteArray(Charsets.UTF_8))
        .take(8)
        .joinToString("") { "%02x".format(it) }

/**
 * 传输进度节流：网络读循环每 256 KiB 就回调一次，1 Gbps 下每秒能到 500 次。
 * 每次都 post 到主线程 + 新建 DownloadItem，Compose 会被重组淹没（用户感觉「下东西时整机卡」）。
 * UI 最多 ~8 次/秒；最后一块（done >= total）永远放行，保证 100% 和完成态不丢。
 */
private class UiThrottle(private val minMs: Long = 120L) {
    private var lastAt = 0L
    fun allow(done: Long, total: Long): Boolean {
        val now = System.currentTimeMillis()
        val complete = total > 0 && done >= total
        if (!complete && now - lastAt < minMs) return false
        lastAt = now
        return true
    }
}

class AppVm(app: Application) : AndroidViewModel(app) {
    val store = Store(app)
    val api = Api()
    /**
     * 远程桌面：和文件服务共用同一个 Api（TLS 指纹、令牌、客户端签名）。
     * screenPx 给的是横屏时的物理像素（长边 × 短边），用来在连上前估一个编码画布。
     */
    val remote = RemoteController(api) {
        @Suppress("DEPRECATION")
        val dm = app.resources.displayMetrics
        maxOf(dm.widthPixels, dm.heightPixels) to minOf(dm.widthPixels, dm.heightPixels)
    }

    var paired by mutableStateOf(false); private set
    /** 没配对但用户选择了「跳过配对」：进主界面，顶部显示未配对，点一下回配对页 */
    var skipPairing by mutableStateOf(false); private set
    var server by mutableStateOf<ServerInfo?>(null); private set
    var busy by mutableStateOf(false); private set
    var pairingMsg by mutableStateOf("")
    /** 正在等服务端（电脑端）点「允许」：等待确认弹窗据此显示倒计时和醒目提示。 */
    var pairingPending by mutableStateOf(false); private set
    /** 等待电脑端同意的剩余秒数（每秒刷新）。 */
    var pairingLeft by mutableStateOf(0); private set
    var error by mutableStateOf<String?>(null)
    var notice by mutableStateOf<String?>(null)
    var wsOnline by mutableStateOf(false); private set
    /** 服务端可达（WS 或 HTTP 任一可用） */
    var online by mutableStateOf(false); private set
    /** 当前连接方式（lan/ipv4/ipv6/ddns/frp/manual），设置页/顶栏展示 */
    var connectionKind by mutableStateOf(""); private set
    /** 当前连接方式的展示文案：`局域网 · 192.168.1.2:48620` */
    var connectionLabel by mutableStateOf(""); private set
    /** 线路模式：auto / manual（默认 auto） */
    var lineMode by mutableStateOf(store.lineMode); private set
    /** 手动线路选中的地址 */
    var manualUrl by mutableStateOf(store.manualUrl); private set
    /** 服务端自动下发的远程访问密钥（可分享给异地家人直接配对） */
    var remoteKey by mutableStateOf(store.remoteKey); private set
    /** 服务端是否允许远程密钥配对 */
    var remoteKeyEnabled by mutableStateOf(store.remoteKeyEnabled); private set
    /** 服务端下发的远程候选（只读展示） */
    var learnedEndpoints by mutableStateOf<List<RemoteEndpoint>>(emptyList()); private set
    /** 用户手填的远程地址 */
    var manualEndpoints by mutableStateOf<List<RemoteEndpoint>>(emptyList()); private set
    var pendingShare by mutableStateOf<String?>(null)
    /**
     * 使用条款是否已同意（v1.37）。版本不一致也算未同意：条款改版后必须重新阅读。
     * 未同意时 `HcApp` 只渲染条款页，不建立任何连接；不同意直接 finishAffinity()。
     */
    var termsAccepted by mutableStateOf(
        store.termsAccepted && store.termsVersion >= Terms.VERSION
    ); private set
    /** 条款页的错误提示（写入失败时别假装同意）。 */
    var termsError by mutableStateOf<String?>(null)
    /**
     * 未同意条款时从文件管理器分享进来的文件：先存着，用户同意后再自动发。
     * 分享 URI 的临时授权在本进程存活期间有效，所以不用先复制文件。
     */
    private var pendingShareUris: List<Uri>? = null
    /** 设置页「检查更新」的结果（v1.44 起真实请求 GitHub Releases）。 */
    var updateMsg by mutableStateOf<String?>(null)
    var updateOk by mutableStateOf(true)
    var updateChecking by mutableStateOf(false)
    /** 发布页 / APK 下载入口（已按镜像改写）；空 = 这次检查没有可用链接。 */
    var updateReleaseUrl by mutableStateOf<String?>(null)
    var updateApkUrl by mutableStateOf<String?>(null)
    /** 服务端文件变化计数，文件页观察它自动刷新 */
    var fsTick by mutableStateOf(0)
    var dlState by mutableStateOf("")
    var download by mutableStateOf<DownloadItem?>(null); private set
    /** 排队中的下载：浮层要显示真实任务数，不能只算正在下的那 1 个 */
    val queuedDownloads = mutableStateListOf<QueuedDownload>()
    private var nextDownloadTaskId = 0L
    var lastUploadError by mutableStateOf<String?>(null)
    /** 下载后自动解压被压缩包要密码时，等用户输入 */
    var pendingLocalPassword by mutableStateOf<PendingArchive?>(null); private set
    /** 本地文件页解压要密码时，等用户输入 */
    var pendingLocalArchive by mutableStateOf<LocalExtractJob?>(null); private set
    /** 本地文件页正在压缩/解压 */
    var localTask by mutableStateOf<LocalTask?>(null); private set
    /** 本地文件页的刷新信号（压缩/解压/删除后自增） */
    var localFsTick by mutableStateOf(0L); private set
    /** 上传前打包进度（选文件/压缩阶段） */
    var packTask by mutableStateOf<PackTask?>(null); private set

    val discovered = mutableStateListOf<Found>()
    val messages = mutableStateListOf<Message>()
    val outbox = mutableStateListOf<PlanItem>()

    /** 未读消息数：底部/侧边导航的「消息」数字气泡用；点开消息页清零 */
    var unread by mutableStateOf(0); private set
    /** 已读到的最大消息 id；比它新的消息才算未读 */
    private var readMsgId = 0L
    /** 第一次成功同步消息时把历史全当已读，避免一启动就顶着一个大数字 */
    private var unreadBaseline = false
    /** 消息页是否真的在前台可见（后台收到消息仍算未读） */
    private var chatOpen = false
    /** 自己的机型名：配对时上报的就是 Build.MODEL，用来区分「自己发的」和「别的设备发的」 */
    private val selfDevice = Build.MODEL

    private val main = Handler(Looper.getMainLooper())
    private var discovery: Discovery? = null
    /** 系统默认网络监听：Wi-Fi ↔ 蜂窝、断网/恢复时马上重选线路，不等看门狗的 5 秒轮询 */
    private var netCallback: ConnectivityManager.NetworkCallback? = null
    private var lastNetTransport = ""
    /** 防止看门狗、点开发现、手动「重新选择」同时切换连接 */
    private val switching = AtomicBoolean(false)
    /** 局域网出现了，但当时正在传输：等传输结束再切回局域网 */
    @Volatile private var preferLanPending = false
    /** 有一次换线请求因为「正在切换/正在传输」被挡下了：等条件满足后再跑一遍，别把用户点击吞掉 */
    @Volatile private var pendingBest = false
    /** 当前连接地址是否实际落在内网（DDNS 域名回环到局域网时也能按局域网并发下载） */
    @Volatile private var lanHintBase = ""
    @Volatile private var lanHintPrivate = false
    /** 在线时每 30 秒刷新一次 /api/info：电脑端刚改的穿透地址能及时同步到手机 */
    private var lastInfoRefreshMs = 0L
    private var ws: WebSocket? = null
    private var retryJob: Job? = null
    private var retryDelay = 2000L
    var downloadSeq = 0
    /**
     * 电脑下发到手机的待下载任务数（文件页顶部提示用）。
     *
     * 【必须声明在 init 之前】Kotlin 按「属性声明顺序 + init 块位置」初始化实例字段：
     * init 里会调 loadPushTasks()，它会同步写这个 Compose 状态；如果它的委托声明在 init
     * 之后（以前在「电脑下发到手机」小节里），构造期写入就是
     * `MutableState.setValue on null object` → 整个 AppVm 创建失败 → 一启动就闪退。
     */
    var pendingPush by mutableStateOf(0); private set
    /**
     * 设置页「允许电脑直接发送文件」的 Compose 状态（持久化在 `store.pushAutoAccept`）。
     * 默认勾选；取消后电脑下发会先弹确认框。声明在 init 之前，理由同 `pendingPush`。
     */
    var pushAutoAccept by mutableStateOf(store.pushAutoAccept)
    /**
     * 电脑想下发文件，但这台手机关掉了「允许电脑直接发送文件」：先在这里攒着，
     * 界面上弹一个「接受 / 拒绝」的确认框，点接受才开始下载。
     *
     * 【同样必须声明在 init 之前】理由同 `pendingPush`。
     */
    var pushRequest by mutableStateOf<PushJobMeta?>(null); private set
    /** 电脑下发的任务：id -> 记录（已完成文件序号）。 */
    private val pushRecs = mutableListOf<PushTaskRec>()
    /** 正在处理的推送任务 id；0 = 没有。用于去重和「电脑取消」时精准停止。 */
    @Volatile private var currentPushId = 0L
    /** 已启动（含排队等锁）的下发任务，防止 WS 重复事件把同一任务开两次 */
    private val pushActive = java.util.Collections.synchronizedSet(mutableSetOf<Long>())
    /** 下载串行队列：再点下载时排队，绝不取消正在进行的那个 */
    private val downloadLock = Mutex()
    private var downloadGen = 0
    private val downloadWaiting = AtomicInteger(0)
    /** 已经发起、但还没跑完的下载（含正在排队等锁的）；用来让连续点击/多选下载正确进队列 */
    private val downloadRequested = AtomicInteger(0)
    private val flushing = AtomicBoolean(false)
    private val flushAgain = AtomicBoolean(false)
    private val uploadSem = Semaphore(8)
    /** 取消令牌：下载 / 当前上传 / 上传前打包 / 本地压缩解压 */
    private var downloadToken: CancelToken? = null
    /** 用户暂停下载/上传：网络读循环会在断点处停下，任务仍留在浮层 */
    @Volatile private var downloadPaused = false
    @Volatile private var uploadPaused = false
    private var uploadToken: CancelToken? = null
    private var packToken: CancelToken? = null
    private var localToken: CancelToken? = null
    private val uploadAbort = AtomicBoolean(false)
    /** 上传前目标文件是否已存在（取消时避免误删共享目录原文件） */
    private val uploadDestExisted = ConcurrentHashMap<Long, Boolean>()
    /** 已经确认创建过的服务端目录，避免每个文件都 mkdir 一遍 */
    private val ensuredDirs = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()

    // ────────────────────────────────────────────── v1.39：手动断开 / 设备互聊
    // 【必须声明在 init 之前】理由同 pendingPush：init/bootstrap 会同步写这些 Compose 状态。
    /** 手动断开（保留配对，重启也不自动连，点「连接」才重连）；普通断网不会置位。 */
    var manualDisconnected by mutableStateOf(store.manualDisconnected); private set
    /** 「通告此设备」：开启后能被其他通告设备发现并互聊。 */
    var peerAnnounce by mutableStateOf(store.peerAnnounce)
    /** 允许接受其他设备发来的文件（默认关闭，只收发消息）。 */
    var peerAcceptFiles by mutableStateOf(store.peerAcceptFiles)
    var peerSelfId by mutableStateOf(""); private set
    var peerSelfName by mutableStateOf(store.serverName); private set
    /** 本机在设备互聊/设置页显示的生效名称：自定义名称优先，否则型号名。 */
    var deviceDisplayName by mutableStateOf(store.deviceName.ifBlank { Build.MODEL }); private set
    /** 当前能看到的已通告设备（设备互聊列表）。 */
    val peers = mutableStateListOf<PeerInfo>()
    /** 当前打开的互聊设备 token_hash；空 = 设备列表页。 */
    var peerActive by mutableStateOf(""); private set
    val peerMessages = mutableStateListOf<PeerMsg>()
    /** 消息页当前页面：list（电脑消息/设备互聊两个独立页签）/ peer（某台设备的聊天页）。 */
    var messageView by mutableStateOf("list"); private set
    /** 消息页顶层页签：0 = 电脑消息（和原来一样独立），1 = 设备互聊。 */
    var chatTab by mutableStateOf(0); private set
    /** 每个互聊设备各自的未读消息数（会话列表和角标用）。 */
    val peerUnreadByPeer = mutableStateMapOf<String, Int>()
    var peerUnread by mutableStateOf(0); private set
    /** 当前正在阅读的互聊设备（进入页面才算已读）；空 = 没在看任何互聊。 */
    private var viewingPeerId = ""
    /** 互聊页顶部提示（发送失败/对方不允许文件/下载结果等）。 */
    var peerNotice by mutableStateOf<String?>(null)
    var peerBusy by mutableStateOf(false); private set
    var peerSendProgress by mutableStateOf(0); private set
    var peerDownloadingId by mutableStateOf(0L); private set
    var peerDownloadProgress by mutableStateOf(0); private set
    private var peerChatOpen = false

    // ────────────────────────────────────────────── v1.41：启动权限引导 / 前台提示音
    // 【必须声明在 init 之前】理由同 pendingPush：Compose 状态字段不能晚于 init 块。
    /** 首次启动权限引导是否已完成（全部跳过也算完成）；设置页「权限引导」可重新打开。 */
    var permGuideDone by mutableStateOf(store.permGuideDone)
    /** 从设置页手动打开权限引导（在全屏引导里完成后回到原页面）。 */
    var permGuideOpen by mutableStateOf(false)
    /** 已经提示过 / 已看过的最大新消息 id：前台提示音按它去重，不重复响。 */
    private var lastSoundMsgId = 0L

    /** bootstrap 只跑一次：条款同意后需要把启动逻辑补上，重复跑会重复加载队列/重复注册监听。 */
    private var bootstrapped = false

    init {
        HLog.i(
            "App",
            "AppVm 初始化：已配对=${store.token.isNotEmpty()} " +
                "服务端=${store.serverName}@${store.host}:${store.port}",
        )
        // 条款承诺「不同意不建立任何连接」：未同意时连发现/看门狗/后台服务都不启动，
        // 等用户在条款页点「同意」后 acceptTerms() 再补跑 bootstrap()。
        // 所有 Compose 状态字段都声明在 init 之前（见各字段注释），这里直接读也安全。
        if (termsAccepted) bootstrap()
    }

    private fun bootstrap() {
        if (bootstrapped) return
        bootstrapped = true
        loadOutbox()
        loadPushTasks()
        maybeAutoCheckUpdate()
        skipPairing = store.skippedPairing && !paired
        // 升级/异常情况下：手动线路却没选中地址，直接回自动，避免一开机就离线。
        if (store.lineMode == "manual" && store.manualUrl.isBlank()) {
            store.lineMode = "auto"
            lineMode = "auto"
        }
        if (store.token.isNotEmpty() && store.tlsFingerprint.isNotEmpty() && store.clientKey.isNotEmpty()) {
            paired = true
            // 先加载「服务端下发 + 手填」的远程候选；server_id 变了就整体丢掉。
            val saved = decodeSavedEndpoints(store.endpointsJson)
            if (saved.serverId.isNotEmpty() && saved.serverId != store.serverId) {
                learnedEndpoints = emptyList()
                manualEndpoints = emptyList()
                store.endpointsJson = ""
            } else {
                learnedEndpoints = saved.learned
                manualEndpoints = saved.manual
            }
            // 启动时优先试局域网（上次记住的地址），不行再由看门狗按「DDNS / frp / 手动」兜底。
            val first = candidateEndpoints().firstOrNull()
            api.base = first?.url
                ?: if (store.host.isNotBlank()) baseOf(store.host, store.port) else ""
            store.activeBase = api.base
            if (first != null) applyConnectionState(first)
            else updateConnectionLabel()
            api.pin = store.tlsFingerprint
            api.setDomain(store.serverDomain)
            api.token = store.token
            api.clientKey = store.clientKey
            refreshLanHint()
            refreshMessages()
            if (manualDisconnected || store.manualDisconnected) {
                // 上次是手动断开：保留配对信息，不自动拉起连接/实时通道。
                manualDisconnected = true
                HLog.i("连接", "启动时处于手动断开状态，跳过自动连接（保留配对信息）")
                updateConnectionLabel()
            } else {
                connectWs()
                // 后台立刻探测一次：启动时优先挂到局域网，不在局域网再自动换远程。
                viewModelScope.launch {
                    delay(900)
                    connectBest("启动")
                }
            }
        } else if (store.token.isNotEmpty()) {
            // 缺少证书指纹或签名密钥的旧配对记录不能安全复用，也不再兼容：
            // 只清配对信息，保留下载目录等偏好，要求重新配对一次。
            HLog.w("安全", "检测到不完整的配对记录，清除令牌并要求重新配对")
            store.token = ""
            store.serverId = ""
            store.serverName = ""
            store.host = ""
            store.tlsFingerprint = ""
            store.clientKey = ""
            paired = false
            notice = "配对记录不完整（缺少证书指纹或签名密钥），请重新配对一次"
        }
        startDiscovery()
        startWatchdog()
        startNetworkMonitor()
        maybeStartBackground()
    }

    /**
     * 同步并启动/停止后台常驻服务（v1.37）：
     * - 条件满足（条款已同意 + 已配对 + 用户开着「后台运行」）：先把连接信息写进
     *   [BgBridge] 文件桥，再启动/刷新独立进程（:bg）里的 [BackgroundService]；
     * - 条件不满足：写配置后停掉服务。
     */
    private fun maybeStartBackground() {
        // 手动断开时后台也停下：服务端会拒绝这条连接，继续重试只会白耗电；
        // 用户点「连接」恢复后 maybeStartBackground 会重新拉起。
        val ready = termsAccepted && paired && store.backgroundRun && store.token.isNotBlank() &&
            !store.manualDisconnected
        runCatching { BgBridge.writeConfig(getApplication()) }
            .onFailure { HLog.w("后台", "写后台配置失败：${it.message}") }
        if (!ready) {
            BackgroundService.stop(getApplication())
            return
        }
        BackgroundService.sync(getApplication())
    }

    /** 连接地址/开关变化时调用：把最新配置写给后台服务进程（不强制重启服务）。 */
    fun syncBgConfig() {
        runCatching { BgBridge.writeConfig(getApplication()) }
            .onFailure { HLog.w("后台", "同步后台配置失败：${it.message}") }
    }

    /** 条款页「同意」：只在本机留痕，然后继续正常的启动流程。 */
    fun acceptTerms() {
        store.termsAccepted = true
        store.termsVersion = Terms.VERSION
        store.termsAcceptedMs = System.currentTimeMillis()
        termsError = null
        termsAccepted = true
        HLog.i("条款", "用户已同意使用条款 v${Terms.VERSION}")
        bootstrap()
        // 用户是在「分享文件」时被条款页拦下的：同意后把这批文件接着发出去。
        pendingShareUris?.let { uris ->
            pendingShareUris = null
            shareFiles(uris)
        }
    }

    /** 条款页「不同意」后写日志用；退出动作由 Activity 完成（finishAffinity）。 */
    fun declineTerms() {
        HLog.w("条款", "用户不同意使用条款，退出 App")
        store.termsAccepted = false
        store.termsVersion = 0
        BackgroundService.stop(getApplication())
        BgBridge.clear(getApplication())
    }

    /** 设置页「后台运行」开关：立即起停服务，持久化选择。 */
    fun setBackgroundRun(on: Boolean) {
        store.backgroundRun = on
        HLog.i("后台", "后台运行已${if (on) "开启" else "关闭"}")
        if (on) maybeStartBackground() else {
            syncBgConfig()
            BackgroundService.stop(getApplication())
        }
    }

    /** 设置页「开机自启」开关。 */
    fun setBootStart(on: Boolean) {
        store.bootStart = on
        HLog.i("后台", "开机自启已${if (on) "开启" else "关闭"}")
        syncBgConfig()
    }

    /** 设置页「权限引导」按钮：重新打开首次启动时的逐项权限引导。 */
    fun openPermissionGuide() {
        permGuideOpen = true
    }

    /**
     * 权限引导走完（包括全部跳过）：记住不再每次启动都弹。
     * 顺手同步一次后台配置 —— 刚授予的通知权限 / 电池白名单要让后台服务立刻生效。
     */
    fun finishPermissionGuide() {
        store.permGuideDone = true
        permGuideDone = true
        permGuideOpen = false
        HLog.i("权限", "启动权限引导完成（部分权限可能被跳过）")
        runCatching { maybeStartBackground() }
    }

    /** 设置页「检查更新」：后台请求 GitHub Releases（不阻塞主线程），结果写回界面。 */
    fun checkUpdate(appVersion: String) {
        if (updateChecking) return
        updateChecking = true
        updateOk = true
        updateMsg = "正在检查更新…"
        viewModelScope.launch {
            val r = withContext(Dispatchers.IO) { UpdateApi.fetchLatest(appVersion, store.updateMirror) }
            store.lastUpdateCheckMs = System.currentTimeMillis()
            updateChecking = false
            updateOk = r.ok
            updateMsg = r.note
            updateReleaseUrl = r.releaseUrl.takeIf { r.ok && it.isNotBlank() }
            updateApkUrl = r.apkUrl.takeIf { r.ok && it.isNotBlank() }
            HLog.i("更新", "检查更新：${r.note}")
            if (r.ok && r.newer) {
                notice = "发现新版本 v${r.latest}，可在设置 → 关于 → 更新下载"
            }
        }
    }

    /** 自动检查更新：勾选开关且距上次检查满 24 小时时在后台查一次（不弹窗打扰）。 */
    private fun maybeAutoCheckUpdate() {
        val now = System.currentTimeMillis()
        if (!UpdateApi.autoDue(store.updateAuto, store.lastUpdateCheckMs, now)) return
        if (updateChecking) return
        val app = getApplication<Application>()
        val ver = runCatching {
            app.packageManager.getPackageInfo(app.packageName, 0).versionName
        }.getOrNull() ?: return
        checkUpdate(ver)
    }

    /**
     * App 回到前台：把「后台通知基线」推进到当前最新消息，避免刚看完的消息
     * 又被后台服务当成新消息弹一遍通知。
     */
    fun markMessagesSeenNow() {
        val newest = messages.maxOfOrNull { it.id } ?: 0L
        if (newest > store.lastNotifiedMsgId) store.lastNotifiedMsgId = newest
    }

    /**
     * Activity 进入后台（按 Home / 切走 / 从最近任务划掉）：把当前最新消息记成已读
     * 写进 [BgBridge] 状态文件，并把前台心跳置为 false —— 之后新消息由 :bg 后台服务
     * 负责弹系统通知。
     */
    fun onAppBackground() {
        BgBridge.markBackground(getApplication(), messages.maxOfOrNull { it.id } ?: 0L)
    }

    /**
     * 监听系统默认网络切换。以前只有 5 秒看门狗 + TCP 超时，
     * Wi-Fi 断掉或切蜂窝后要等好几轮才换到远程，用户看到的就是「一直连不上」。
     */
    private fun startNetworkMonitor() {
        if (netCallback != null) return
        val cm = getApplication<Application>().getSystemService(ConnectivityManager::class.java) ?: return
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                handleNetworkEvent("网络可用")
            }

            override fun onLost(network: Network) {
                handleNetworkEvent("网络断开")
            }

            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                handleNetworkEvent("网络能力变化")
            }
        }
        runCatching { cm.registerDefaultNetworkCallback(cb) }
            .onSuccess {
                netCallback = cb
                lastNetTransport = currentTransportKey()
                HLog.i("网络", "已监听系统网络变化（当前 ${lastNetTransport}）")
            }
            .onFailure { HLog.w("网络", "注册网络监听失败：${it.message}") }
    }

    private fun currentTransportKey(): String {
        val cm = getApplication<Application>().getSystemService(ConnectivityManager::class.java)
            ?: return "unknown"
        val network = cm.activeNetwork ?: return "none"
        val caps = cm.getNetworkCapabilities(network) ?: return "unknown"
        val transport = when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> "vpn"
            else -> "other"
        }
        // 带 Network 的 hash：从家里 Wi-Fi 换到公司 Wi-Fi 时 transport 都是 wifi，
        // 只比 transport 会漏掉「换了一个网络」这种情况。
        return "$transport#${network.hashCode()}"
    }

    private fun handleNetworkEvent(why: String) {
        // 回调在 Binder 线程：统一切主线程，避免和连接切换状态打架。
        // 断网时系统回调很密集（onLost / onCapabilitiesChanged / onAvailable 连着来），
        // 这里的所有步骤都必须兜住异常：任何一处抛到主线程 Looper 上都会直接闪退，
        // 而日志里只剩一条「应用已停止」。catch Throwable 后写 HLog，方便下次定位。
        main.post {
            try {
                val nowKey = currentTransportKey()
                val changed = nowKey != lastNetTransport
                lastNetTransport = nowKey
                // 同一网络的 onAvailable/onCapabilitiesChanged 会刷很多次，只处理真正变化；
                // onLost 即使还是老网络也要处理（可能是唯一网络断了）。
                if (!changed && why != "网络断开") return@post
                HLog.i("网络", "系统网络变化：$why（$nowKey）")
                // 远程桌面如果正开着，旧线路的 WSS 已经保不住了；直接让它换新地址重连，
                // 不要等 20 秒 WS ping 超时才断开（用户看到的就是画面卡死 / 下发画面失败）。
                remote.onNetworkChanged()
                rescan()
                if (!paired) return@post
                if (manualDisconnected) {
                    HLog.i("网络", "手动断开状态：网络变化不自动重连")
                    return@post
                }
                if (nowKey == "none") {
                    markOffline()
                    closeWsForNetwork("no-network")
                    HLog.w("网络", "当前没有任何可用网络，等服务恢复")
                    return@post
                }
                if (store.lineMode == "manual") {
                    HLog.i("网络", "手动线路：网络变化后只复验固定地址 ${store.manualUrl}")
                }
                // 网络刚切换时 DNS/路由可能还没完全就绪，稍等一下再探测。
                viewModelScope.launch {
                    try {
                        delay(600)
                        if (currentTransportKey() == "none") return@launch
                        api.client.connectionPool.evictAll()
                        markOffline()
                        // 旧网络的 WebSocket/TCP 已经没意义，主动关掉，避免假在线把换线卡住。
                        closeWsForNetwork("network-change")
                        connectBest("网络变化：$why", forceProbe = true)
                        if (ws == null) connectWs()
                    } catch (e: kotlinx.coroutines.CancellationException) {
                        throw e
                    } catch (t: Throwable) {
                        HLog.e("网络", "网络变化后的重连失败（$why）", t)
                        markOffline()
                    }
                }
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (t: Throwable) {
                HLog.e("网络", "处理系统网络变化失败（$why）", t)
            }
        }
    }

    private fun closeWsForNetwork(reason: String) {
        val old = ws
        ws = null
        wsOnline = false
        runCatching { old?.close(1000, reason) }
    }


    /** 后台看门狗：断网后在「局域网 → 已配置远程」候选里自动换线，避免“永久离线”。 */
    private fun startWatchdog() {
        viewModelScope.launch {
            while (true) {
                delay(5000)
                if (!paired || api.base.isEmpty()) continue
                if (manualDisconnected) continue
                if (!online) {
                    connectBest("看门狗")
                } else {
                    if (ws == null) {
                        // 实时连接断了但 HTTP 还标在线：先复验当前地址，真死了就换远程。
                        if (!wsOnline) connectBest("实时连接断开", forceProbe = true)
                        connectWs()
                    }
                    // 电脑端可能在 App 开着的时候改了「穿透」配置：定期刷新远程候选。
                    val now = System.currentTimeMillis()
                    if (now - lastInfoRefreshMs >= 30_000) {
                        lastInfoRefreshMs = now
                        runCatching { api.info() }.onSuccess { info ->
                            if (info.serverId == store.serverId) applyInfo(info)
                        }
                    }
                    // 之前因为正在传输没切回局域网：传完再切，别把任务掐了。
                    if (preferLanPending && !busyTransfer()) {
                        preferLanPending = false
                        connectBest("局域网优先")
                    }
                    // 用户切了线路/重新选线，但当时正在切换或正在传输：现在补跑一次。
                    if (pendingBest && !busyTransfer()) {
                        pendingBest = false
                        connectBest("补选线路")
                    }
                }
            }
        }
    }

    /** 回调可能在 OkHttp 线程：统一切回主线程再改 Compose 状态。 */
    private fun post(block: () -> Unit) {
        if (Looper.myLooper() == Looper.getMainLooper()) block() else main.post(block)
    }

    // ---------------------------------------------------------------- 连接方式（局域网优先 / 远程兜底）

    /** 手机当前是否处在 Wi-Fi / 以太网：蜂窝网络下没必要先试「上次的局域网地址」。 */
    private fun onWifiOrEthernet(): Boolean {
        val cm = getApplication<Application>().getSystemService(ConnectivityManager::class.java)
            ?: return true
        val network = cm.activeNetwork ?: return true
        val caps = cm.getNetworkCapabilities(network) ?: return true
        return caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
    }

    /** 局域网候选：优先用刚发现的地址，其次用上次成功记住的地址。 */
    private fun lanCandidates(): List<RemoteEndpoint> {
        if (!onWifiOrEthernet()) return emptyList()
        val out = mutableListOf<RemoteEndpoint>()
        discovered.firstOrNull { it.id == store.serverId && it.host.isNotBlank() }?.let {
            out += RemoteEndpoint("lan", "局域网", baseOf(it.host, it.port))
        }
        if (out.isEmpty() && store.lanHost.isNotBlank()) {
            out += RemoteEndpoint("lan", "局域网（上次地址）", baseOf(store.lanHost, store.lanPort))
        }
        return out
    }

    private fun lastActiveEndpoint(): RemoteEndpoint? {
        val base = when {
            store.activeBase.isNotBlank() -> store.activeBase
            store.host.isNotBlank() -> baseOf(store.host, store.port)
            else -> return null
        }
        val kind = store.activeKind.ifBlank { "last" }
        // 蜂窝网络下不要先拿「上次的局域网地址」白等：局域网地址走 Wi-Fi 才有意义。
        if (!onWifiOrEthernet() && (kind == "lan" || isLanHost(store.host))) return null
        return RemoteEndpoint(kind, endpointKindLabel(kind), base)
    }

    /** 完整候选顺序：局域网 → 服务端下发的稳定远程（DDNS → frp） → 上次地址 → 手动。 */
    private fun candidateEndpoints(): List<RemoteEndpoint> {
        // 手动线路：只连用户选中的那一个地址，绝不偷偷切到局域网或别的远程入口。
        if (store.lineMode == "manual") {
            val url = store.manualUrl.ifBlank { store.activeBase }
            if (url.isBlank()) return emptyList()
            val kind = when {
                url == store.activeBase && store.activeKind.isNotBlank() -> store.activeKind
                manualEndpoints.any { it.url == url } -> "manual"
                learnedEndpoints.any { it.url == url } -> learnedEndpoints.first { it.url == url }.kind
                else -> "manual"
            }
            return listOf(RemoteEndpoint(kind, endpointKindLabel(kind), url))
        }
        return orderEndpoints(lanCandidates(), lastActiveEndpoint(), learnedEndpoints, manualEndpoints)
    }

    /** 设置页「线路」：自动 = 局域网优先 + 稳定远程兜底；手动 = 固定所选地址。 */
    fun chooseLineMode(mode: String) {
        val next = if (mode == "manual") "manual" else "auto"
        if (next == store.lineMode) return
        // 切到手动前先用「自动」候选算一个兜底地址；切完再算会因为手动未选地址而为空。
        val fallback = api.base.ifBlank { candidateEndpoints().firstOrNull()?.url.orEmpty() }
        store.lineMode = next
        lineMode = next
        preferLanPending = false
        pendingBest = false
        if (next == "manual") {
            if (store.manualUrl.isBlank()) {
                store.manualUrl = fallback
                manualUrl = fallback
            }
            notice = "已切换为手动线路：固定这个地址，不再自动换线（选的是局域网地址就一直走局域网）"
            // 当前就在要固定的地址上：不关连接、不重新探测，立即生效。
            if (online && api.base.isNotBlank() && api.base == store.manualUrl) {
                connectionKind = store.activeKind.ifBlank { "manual" }
                connectionLabel = "手动地址 · ${prettyEndpoint(api.base)}"
                return
            }
            reconnectBest()
            return
        }
        notice = "已切换为自动线路：局域网优先，远程只走稳定入口"
        if (!online || api.base.isBlank()) {
            reconnectBest()
            return
        }
        // 关键：切回自动不拆当前连接。先继续用着，局域网出现了再在后台切过去 ——
        // 以前这里强制把「局域网 → DDNS → frp → 上次地址 → 手动」全探一遍，
        // 每个不通的候选都要等 5 秒超时，用户看到的就是「点了自动要等一会儿才回来」。
        val cur = candidateEndpoints().firstOrNull { it.url == api.base }
        if (cur != null) {
            store.activeKind = cur.kind
            applyConnectionState(cur)
            val lan = lanCandidates().firstOrNull()
            if (lan != null && lan.url != api.base) {
                preferLanPending = true
                if (busyTransfer()) pendingBest = true
                else viewModelScope.launch { connectBest("切回自动") }
            }
        } else {
            // 当前地址不在自动候选里（例如手动填的临时 IP）：按自动顺序重新选。
            reconnectBest()
        }
    }

    /** 手动线路里点某条地址：切过去并固定，不被自动发现/看门狗覆盖。 */
    fun useEndpoint(ep: RemoteEndpoint) {
        if (ep.url.isBlank()) return
        store.lineMode = "manual"
        store.manualUrl = ep.url
        lineMode = "manual"
        manualUrl = ep.url
        if (ep.url == api.base && online) {
            applyConnectionState(ep)
            notice = "当前已经使用这条线路"
            return
        }
        notice = "正在切换到 ${ep.label}…"
        reconnectBest()
    }

    /** 规范化远程密钥：去掉空格/短横线/引号，只留 hex 并转小写。 */
    private fun normalizeRemoteKey(raw: String): String =
        raw.filter { it.isDigit() || it in 'a'..'f' || it in 'A'..'F' }.lowercase()

    private fun applyConnectionState(ep: RemoteEndpoint) {
        connectionKind = ep.kind
        val label = ep.label.ifBlank { endpointKindLabel(ep.kind) }
        connectionLabel = "$label · ${prettyEndpoint(ep.url)}"
    }

    private fun updateConnectionLabel() {
        connectionKind = store.activeKind
        connectionLabel = if (api.base.isNotBlank()) {
            val label = if (store.activeKind.isBlank()) "上次连接" else endpointKindLabel(store.activeKind)
            "$label · ${prettyEndpoint(api.base)}"
        } else {
            "未连接"
        }
    }

    /** 正式传输期间不切线路，避免把正在跑的上传/下载掐断。 */
    private fun busyTransfer(): Boolean =
        download != null || queuedDownloads.isNotEmpty() || packTask != null ||
            outbox.any { it.status == "上传中" }

    /**
     * 保存服务端 `/api/info` 下发的远程候选（只含电脑「穿透」页的稳定 DDNS / frp 入口）。
     * 服务端换了 server_id 就重置 learned/manual，避免把 A 电脑的地址拿去连 B。
     */
    private fun mergeLearnedEndpoints(info: ServerInfo) {
        // 只有带有效配对令牌的 /api/info 才能覆盖候选：发现阶段的匿名探测
        // 永远不带远程入口，拿它覆盖会把刚学到的地址全清空。
        if (!info.authenticated) return
        if (info.serverId.isBlank()) return
        val learned = info.remoteEndpoints.mapNotNull { e ->
            val url = normalizeEndpointUrl(e.url) ?: return@mapNotNull null
            RemoteEndpoint(
                kind = e.kind.ifBlank { "remote" },
                label = e.label.ifBlank { endpointKindLabel(e.kind) },
                url = url,
            )
        }.distinctBy { it.url }
        val cur = decodeSavedEndpoints(store.endpointsJson)
        val next = if (cur.serverId == info.serverId) {
            cur.copy(learned = learned)
        } else {
            SavedEndpoints(info.serverId, learned, emptyList())
        }
        if (next != cur) store.endpointsJson = encodeSavedEndpoints(next)
        if (learnedEndpoints != next.learned) learnedEndpoints = next.learned
        if (manualEndpoints != next.manual) manualEndpoints = next.manual
    }

    /** 探测一个候选：server_id、协议版本、TLS 证书都必须和配对时一致。 */
    private suspend fun probeEndpoint(ep: RemoteEndpoint): ServerInfo? {
        if (ep.url.isBlank()) return null
        val probe = withContext(Dispatchers.IO) {
            try {
                val p = Api(
                    ep.url,
                    token = store.token,
                    tlsPin = store.tlsFingerprint,
                    tlsDomain = store.serverDomain,
                )
                p.clientKey = store.clientKey
                p to p.info()
            } catch (e: Exception) {
                // 离线期间电脑端可能手动断开了这台设备：/api/info 会返回 manual_disconnect。
                // 这里必须识别并切换到「已手动断开」状态，否则 App 会一直自动探测重连。
                if (apiErrorCode(e) == "manual_disconnect") {
                    main.post { applyServerManualDisconnect() }
                }
                null
            }
        } ?: return null
        val (apiProbe, info) = probe
        if (info.serverId != store.serverId || !info.tls || info.protocol < 2) return null
        // TLS 已由 TlsPinTrust 放行：要么指纹一致，要么是「公共 CA + 域名匹配」的续期证书。
        // 再比一次「声明指纹 == 实际握手指纹」，防止响应被改。
        val observed = apiProbe.observedTlsFp
        if (observed.isNullOrBlank() || !info.tlsFp.equals(observed, ignoreCase = true)) return null
        if (!info.tlsFp.equals(store.tlsFingerprint, ignoreCase = true)) {
            // 只有「带有效令牌的同一台服务端 + 公共 CA 续期证书」才更新指纹；
            // 令牌失效（设备被删/换令牌）时宁可要求重新配对。
            if (!apiProbe.tlsRenewed || !info.authenticated) return null
            adoptRenewedPin(info.tlsFp)
        }
        if (info.domain.isNotBlank() && info.domain != store.serverDomain) {
            store.serverDomain = info.domain
            api.setDomain(info.domain)
        }
        return info
    }

    /** 按「局域网 → DDNS → frp → 手动」顺序找到第一个能连的地址（自动线路）。 */
    private suspend fun connectBest(reason: String, forceProbe: Boolean = false) {
        if (!paired) return
        if (manualDisconnected) {
            HLog.i("连接", "手动断开状态：跳过自动选线（$reason）")
            return
        }
        if (!switching.compareAndSet(false, true)) {
            // 上一次切换还没结束（可能正卡在一个 5 秒超时的探测上）：把这次请求记下来，
            // 结束后按最新模式补跑，不能直接 return 把用户的点击吞掉。
            pendingBest = true
            return
        }
        try {
            val candidates = candidateEndpoints()
            if (candidates.isEmpty()) {
                if (online) HLog.w("网络", "没有可用候选地址：$reason")
                markOffline()
                return
            }
            // 「局域网刚出现，等传输结束再切」：只试局域网；局域网连不上就保持当前线路，
            // 不能顺手切到 DDNS / frp —— 那正是用户抱怨「明明在局域网却走了远程」的原因。
            if (preferLanPending && online && !forceProbe) {
                val lan = candidates.filter { it.kind == "lan" && it.url != api.base }
                for (ep in lan) {
                    val info = probeEndpoint(ep) ?: continue
                    HLog.i("网络", "局域网可用：${ep.url}（$reason）")
                    switchTo(ep, info)
                    return
                }
                preferLanPending = false
                HLog.i("网络", "没有可用的局域网地址，保持当前线路（$reason）")
                return
            }
            for (ep in candidates) {
                // 当前地址已经在线：不用再花 5 秒探测（除非局域网刚出现 / WS 已断，需要复验）。
                if (ep.url == api.base && online && !preferLanPending && !forceProbe) {
                    applyConnectionState(ep)
                    refreshLanHint()
                    return
                }
                if (online && busyTransfer() && ep.url != api.base) {
                    if (ep.kind == "lan") preferLanPending = true
                    pendingBest = true
                    HLog.i("网络", "正在传输，暂不切换线路（$reason）")
                    return
                }
                val info = probeEndpoint(ep) ?: continue
                HLog.i("网络", "候选可用：${ep.label} ${ep.url}（$reason）")
                if (ep.url != api.base) {
                    switchTo(ep, info)
                } else {
                    applyConnectionState(ep)
                    applyInfo(info)
                    markOnline()
                }
                preferLanPending = false
                return
            }
            HLog.w("网络", "局域网和已配置的远程地址都连不上（$reason），候选 ${candidates.size} 个")
            markOffline()
        } catch (e: Exception) {
            HLog.w("网络", "切换连接失败：${e.message}")
            markOffline()
        } finally {
            switching.set(false)
            if (pendingBest && !busyTransfer()) {
                // 被挡下的那次换线（用户点击 / 网络事件 / 看门狗）在这里补跑，
                // 否则界面显示「自动」但实际一直挂在手动地址上，要等下一次网络事件才动。
                pendingBest = false
                viewModelScope.launch { connectBest("补选线路") }
            }
        }
    }

    /** 真正切换 `Api.base`，关掉旧 WebSocket 并按新地址重连。 */
    private fun switchTo(ep: RemoteEndpoint, info: ServerInfo? = null) {
        val old = api.base
        post {
            if (old != ep.url) {
                HLog.i("网络", "切换连接：$old -> ${ep.url}（${ep.label}）")
                val oldWs = ws
                ws = null
                wsOnline = false
                runCatching { oldWs?.close(1000, "switch") }
                api.base = ep.url
                api.pin = store.tlsFingerprint
                api.setDomain(store.serverDomain)
                store.activeBase = ep.url
                hostPortOf(ep.url)?.let {
                    store.host = it.first
                    store.port = it.second
                }
                store.activeKind = ep.kind
            }
            applyConnectionState(ep)
            info?.let { applyInfo(it) }
            markOnline()
            refreshLanHint()
            connectWs()
            refreshMessages()
            flushOutbox()
            fsTick++
            if (old != ep.url) notice = "已切换连接：${endpointKindLabel(ep.kind)}"
            // 线路变了：把新地址/端口写给 :bg 后台服务进程（文件桥），并确保服务在跑。
            runCatching { maybeStartBackground() }
        }
    }

    /** 设置页「添加远程地址」：例如 `home.example.com:48620` 或 `https://[2408::1]:48620`。 */
    fun addManualEndpoint(raw: String): Boolean {
        val url = normalizeEndpointUrl(raw)
        if (url == null) {
            notice = "地址格式不对，示例：https://home.example.com:48620"
            return false
        }
        val cur = decodeSavedEndpoints(store.endpointsJson)
        if (cur.manual.any { it.url == url }) {
            notice = "这个地址已经添加过了"
            return false
        }
        val manual = cur.manual + RemoteEndpoint("manual", "手动地址", url)
        val next = cur.copy(manual = manual)
        store.endpointsJson = encodeSavedEndpoints(next)
        manualEndpoints = next.manual
        notice = "已添加远程地址"
        reconnectBest()
        return true
    }

    fun removeManualEndpoint(url: String) {
        val cur = decodeSavedEndpoints(store.endpointsJson)
        val next = cur.copy(manual = cur.manual.filterNot { it.url == url })
        store.endpointsJson = encodeSavedEndpoints(next)
        manualEndpoints = next.manual
        if (api.base == url) reconnectBest()
    }

    /** 用户点「重新选择最佳线路」：重新走一遍局域网优先 + 远程兜底。 */
    fun reconnectBest() {
        if (manualDisconnected) {
            notice = "当前是手动断开状态，请先点连接"
            return
        }
        preferLanPending = false
        pendingBest = false
        viewModelScope.launch { connectBest("手动切换", forceProbe = true) }
    }

    /**
     * 手动配对：地址可以是电脑「穿透」页显示的完整地址、IP、域名或 IPv6。
     * 端口不再单独问：带 `https://` 的地址按 URL 解析（没写端口 = 443），
     * 不带 scheme 的按局域网默认 48620。
     */
    fun pairManual(address: String, code: String) {
        val hp = pairTargetOf(address)
        if (hp == null) {
            error = "地址格式不对：直接粘贴电脑「穿透」页显示的完整地址（如 https://home.example.com:48620）"
            return
        }
        store.manualAddress = address.trim()
        pair(Found("manual", hp.first, hp.first, hp.second), code)
    }

    // ---------------------------------------------------------------- 发现

    fun startDiscovery() {
        if (discovery != null) return
        val d = Discovery(getApplication())
        discovery = d
        d.start(viewModelScope) { f -> onFound(f) }
    }

    fun rescan() {
        discovered.clear()
        discovery?.stop()
        discovery = null
        startDiscovery()
    }

    private fun onFound(f: Found) {
        viewModelScope.launch {
            if (f.host.isBlank()) return@launch
            HLog.d("发现", "收到候选服务器 ${f.name} ${f.host}:${f.port}")
            val probe = Api(
                baseOf(f.host, f.port),
                token = if (paired) store.token else "",
                tlsPin = if (paired) store.tlsFingerprint else null,
                tlsDomain = if (paired) store.serverDomain else null,
            )
            runCatching { probe.info() }
                .onSuccess { info ->
                    if (!info.tls || info.tlsFp.isBlank()) {
                        HLog.w("发现", "忽略未启用 HTTPS 的服务端 ${info.serverName}")
                        return@onSuccess
                    }
                    if (info.protocol < 2) {
                        HLog.w("发现", "忽略协议版本过旧的服务端 ${info.serverName}（protocol=${info.protocol}）")
                        return@onSuccess
                    }
                    val observed = probe.observedTlsFp
                    if (!info.tlsFp.equals(observed, ignoreCase = true)) {
                        HLog.w("发现", "服务端声明的证书指纹与实际不一致，拒绝 ${f.host}:${f.port}")
                        return@onSuccess
                    }
                    // 地址可能因为 DHCP 变了：同 id 的候选直接换新地址，而不是一直留第一次那个。
                    val found = Found(info.serverId, info.serverName, f.host, f.port, info.macHash, observed)
                    val idx = discovered.indexOfFirst { it.id == info.serverId }
                    if (idx >= 0) discovered[idx] = found else discovered.add(found)
                    HLog.i("发现", "确认服务器 ${info.serverName}（${f.host}:${f.port}）")
                    applyInfo(info)
                    if (paired && info.serverId == store.serverId) {
                        // 已配对设备只认原来那张证书；唯一的例外是「公共 CA 续期」：
                        // 指纹变了，但新证书能过系统 CA 校验且 SAN 命中已记录域名。
                        if (!store.tlsFingerprint.equals(observed, ignoreCase = true)) {
                            if (!probe.tlsRenewed || !info.authenticated) {
                                HLog.w("安全", "证书指纹与配对时不一致，拒绝连接 ${f.host}:${f.port}")
                                return@onSuccess
                            }
                            adoptRenewedPin(info.tlsFp)
                        }
                        store.lanHost = f.host
                        store.lanPort = f.port
                        // 手动线路：发现到局域网也只更新地址，不擅自切走
                        if (store.lineMode == "manual") {
                            HLog.i("网络", "手动线路：保留 ${store.manualUrl}，不自动切到局域网 ${f.host}:${f.port}")
                            return@onSuccess
                        }
                        val lan = RemoteEndpoint("lan", "局域网", baseOf(f.host, f.port))
                        if (api.base != lan.url) {
                            // 局域网优先：只要局域网还能连，就把连接从远程切回来；
                            // 但正在传文件时先记一笔，等传完再切，别把任务掐了。
                            if (busyTransfer()) {
                                preferLanPending = true
                                HLog.i("网络", "局域网已恢复，传输结束后切回 ${lan.url}")
                            } else {
                                switchTo(lan, info)
                            }
                        } else {
                            applyConnectionState(lan)
                            markOnline()
                        }
                    }
                }
        }
    }

    // ---------------------------------------------------------------- 配对

    fun pair(f: Found, code: String) {
        // 配对码是 6 位字母+数字；服务端大小写不敏感，这里统一转大写再算 HMAC。
        val normalized = code.trim().uppercase()
        if (normalized.length != 6 || !normalized.all { it.code < 128 && it.isLetterOrDigit() }) {
            error = "配对码是 6 位字母+数字"
            return
        }
        viewModelScope.launch {
            busy = true
            error = null
            pairingPending = false
            pairingLeft = 0
            pairingMsg = "正在配对…"
            val wantName = store.deviceName
            HLog.i("配对", "开始配对 ${f.name} ${f.host}:${f.port}")
            try {
                val p = Api(baseOf(f.host, f.port))
                var r = p.pair(normalized, Build.MODEL, deviceFingerprint())
                val observed = p.observedTlsFp
                    ?: throw IllegalStateException("TLS 握手没有拿到服务器证书")
                verifyPairTls(f, r, observed, normalized)
                // 证明通过后，这次连接立刻改成“只认这一张证书”，后续轮询和业务请求都走固定指纹。
                p.pin = observed
                if (r.status == "pending") {
                    // 电脑端开启配对确认 / 这台设备被电脑删除过：必须等电脑上点「允许」。
                    r = waitPairApproval(p, r) { s ->
                        verifyPairTls(f, s, observed, normalized)
                    }
                    pairingMsg = "电脑已同意，正在完成连接…"
                }
                val token = r.token ?: throw IllegalStateException("配对未返回令牌")
                if (r.clientKey.isBlank()) {
                    throw IllegalStateException("服务端未返回签名密钥，请升级电脑端")
                }
                // 先带上令牌再取 /api/info：否则服务端按「未配对连接」处理，
                // 不会下发远程入口和远程密钥（这正是「配对后自动下发」的关键一步）。
                p.token = token
                p.clientKey = r.clientKey
                // 先把 info 拿到并核对指纹，再落盘；否则会出现“令牌存了但配对没成”的半截状态。
                val info = p.info()
                if (!info.tlsFp.equals(observed, ignoreCase = true)) {
                    throw IllegalStateException("配对后证书指纹发生变化，已中止连接")
                }
                applyInfo(info)
                store.token = token
                store.clientKey = r.clientKey
                store.manualDisconnected = false
                manualDisconnected = false
                store.serverId = if (r.serverId.isNotEmpty()) r.serverId else f.id
                store.host = f.host
                store.port = f.port
                store.serverName = if (r.serverName.isNotEmpty()) r.serverName else f.name
                store.tlsFingerprint = observed
                if (info.domain.isNotBlank()) store.serverDomain = info.domain
                val pairedKind = when (f.id) {
                    "qr", "manual" -> "manual"
                    else -> "lan"
                }
                if (pairedKind == "lan") {
                    store.lanHost = f.host
                    store.lanPort = f.port
                }
                store.activeKind = pairedKind
                store.activeBase = p.base
                api.base = p.base
                api.pin = observed
                api.setDomain(store.serverDomain)
                api.token = token
                api.clientKey = r.clientKey
                applyConnectionState(
                    RemoteEndpoint(
                        kind = pairedKind,
                        label = if (pairedKind == "lan") "局域网" else "配对地址",
                        url = p.base,
                    )
                )
                paired = true
                skipPairing = false
                store.skippedPairing = false
                markOnline()
                refreshMessages()
                connectWs()
                flushOutbox()
                // 首次配对成功后立刻拉起后台服务（以前只有下次启动 App 才会起）。
                runCatching { maybeStartBackground() }
                notice = "已连接 ${store.serverName}"
                // 电脑端删过这台设备后重新配对：把本机记住的自定义名称恢复回去
                // （名称不能重复，冲突时由服务端拒绝并回退型号名）。
                syncDeviceNameAfterPair(p, info, wantName)
                HLog.i("配对", "配对成功：${store.serverName}@${f.host}:${f.port}，已固定证书指纹 $observed")
            } catch (e: Exception) {
                HLog.e("配对", "配对失败：${f.name} ${f.host}:${f.port}", e)
                error = "配对失败：${tlsAwareError(e)}"
            } finally {
                busy = false
                pairingPending = false
                pairingLeft = 0
                pairingMsg = ""
            }
        }
    }

    /**
     * 等待服务端（电脑端）点「允许」：统一处理配对码与访问密钥两种方式。
     * 每 500ms 刷新一次倒计时并轮询状态，界面据此弹出醒目的「需要电脑端同意」。
     */
    private suspend fun waitPairApproval(
        p: Api,
        first: PairResult,
        verifyApproved: (PairResult) -> Unit,
    ): PairResult {
        val timeout = first.timeout.coerceAtLeast(5)
        pairingPending = true
        pairingLeft = timeout
        pairingMsg = "等待电脑端同意…"
        HLog.i("配对", "等待电脑端确认（req=${first.req}，${timeout} 秒）")
        val deadline = System.currentTimeMillis() + (timeout + 1) * 1000L
        try {
            while (System.currentTimeMillis() < deadline) {
                pairingLeft = (((deadline - System.currentTimeMillis()) / 1000L).toInt())
                    .coerceIn(0, timeout)
                delay(500)
                val s = runCatching { p.pairStatus(first.req) }.getOrNull() ?: continue
                when (s.status) {
                    "approved" -> {
                        verifyApproved(s)
                        pairingLeft = 0
                        return s
                    }
                    "denied" -> throw IllegalStateException(
                        "电脑端拒绝了配对，或 ${timeout} 秒内没有在电脑上点「允许」"
                    )
                }
            }
            throw IllegalStateException("等待电脑端同意超时（${timeout} 秒），请重新发起配对")
        } finally {
            pairingPending = false
            pairingLeft = 0
        }
    }

    /**
     * 重新配对后恢复设备自定义名称：
     * - 服务端还保留着同一个自定义名称 → 直接用；
     * - 服务端是新记录（例如电脑删过这台设备）而本机还记着旧名称 → 调接口恢复；
     * - 名称已被其他设备/服务器占用 → 回退型号名并提示。
     */
    private suspend fun syncDeviceNameAfterPair(p: Api, info: ServerInfo, wantName: String) {
        val want = wantName.trim()
        if (want.isNotEmpty() && info.deviceName.isBlank()) {
            try {
                val rr = p.renameDevice(want)
                store.deviceName = rr.name
                deviceDisplayName = rr.deviceName.ifBlank {
                    rr.name.ifBlank { info.deviceModel.ifBlank { Build.MODEL } }
                }
            } catch (e: Exception) {
                HLog.w("设备名", "恢复自定义名称「$want」失败", e)
                store.deviceName = ""
                deviceDisplayName = info.deviceModel.ifBlank { Build.MODEL }
                notice = "原设备名称「$want」不可用（${humanMsg(e)}），已改用型号名"
            }
        } else {
            store.deviceName = info.deviceName
            deviceDisplayName = info.deviceName.ifBlank {
                info.deviceModel.ifBlank { Build.MODEL }
            }
        }
    }

    /** 设备自己改名称（「设置 → 服务器 → 本机名称」）；服务端保证不重复。 */
    fun renameSelfDevice(raw: String) {
        val name = raw.trim()
        if (name.length > 32) {
            error = "设备名称最多 32 个字"
            return
        }
        viewModelScope.launch {
            try {
                val r = api.renameDevice(name)
                store.deviceName = r.name
                deviceDisplayName = r.deviceName.ifBlank {
                    r.name.ifBlank { r.model.ifBlank { Build.MODEL } }
                }
                notice = if (r.name.isBlank()) {
                    "已恢复型号名「$deviceDisplayName」"
                } else {
                    "设备名称已改为「$deviceDisplayName」"
                }
                refreshPeerState()
            } catch (e: Exception) {
                HLog.w("设备名", "修改设备名称失败", e)
                error = "修改设备名称失败：${humanMsg(e)}"
            }
        }
    }

    /**
     * 异地（不在同一局域网）用访问密钥直接配对。
     *
     * 地址直接粘贴电脑「穿透」页显示的完整地址（DDNS 域名 / frp 入口），
     * 密钥由局域网配对成功后自动下发；家人只要把这两样填进手机即可，不用输 6 位动态码。
     */
    fun pairRemote(address: String, rawKey: String) {
        val key = normalizeRemoteKey(rawKey)
        if (key.length != 32) {
            error = "访问密钥是 32 位字符，可带空格或短横线"
            return
        }
        val raw = address.trim()
        if (raw.isEmpty()) {
            error = "先填电脑的远程地址：在电脑「穿透」页复制完整地址（DDNS 域名或 frp 入口）"
            return
        }
        val hp = pairTargetOf(raw)
        if (hp == null) {
            error = "地址格式不对：直接粘贴电脑「穿透」页显示的完整地址（如 https://home.example.com:48620）"
            return
        }
        store.manualAddress = raw
        viewModelScope.launch {
            busy = true
            error = null
            pairingPending = false
            pairingLeft = 0
            pairingMsg = "正在用远程密钥连接…"
            val wantName = store.deviceName
            HLog.i("配对", "远程密钥配对 ${hp.first}:${hp.second}")
            try {
                val p = Api(baseOf(hp.first, hp.second))
                var r = p.pairRemote(key, Build.MODEL, deviceFingerprint())
                val observed = p.observedTlsFp
                    ?: throw IllegalStateException("TLS 握手没有拿到服务器证书")
                // 用同一把访问密钥验证证书指纹证明：中间人不知道密钥，伪造不了。
                verifyRemotePair(r, observed, key)
                p.pin = observed
                if (r.status == "pending") {
                    // v1.40：访问密钥配对同样可能要求电脑端同意（被删除的设备重新连接必走审批）。
                    r = waitPairApproval(p, r) { s ->
                        verifyRemotePair(s, observed, key)
                    }
                    pairingMsg = "电脑已同意，正在完成连接…"
                }
                if (r.status != "approved") throw IllegalStateException("服务端没有批准这次访问密钥配对")
                val token = r.token ?: throw IllegalStateException("访问密钥配对未返回令牌")
                if (r.clientKey.isBlank()) {
                    throw IllegalStateException("服务端未返回签名密钥，请升级电脑端")
                }
                p.token = token
                p.clientKey = r.clientKey
                pairingMsg = "正在校验服务端证书…"
                val info = p.info()
                if (!info.tlsFp.equals(observed, ignoreCase = true)) {
                    throw IllegalStateException("配对后证书指纹发生变化，已中止连接")
                }
                applyInfo(info)
                store.token = token
                store.clientKey = r.clientKey
                store.manualDisconnected = false
                manualDisconnected = false
                store.serverId = if (r.serverId.isNotEmpty()) r.serverId else info.serverId
                store.host = hp.first
                store.port = hp.second
                store.serverName = if (r.serverName.isNotEmpty()) r.serverName else info.serverName
                store.tlsFingerprint = observed
                if (info.domain.isNotBlank()) store.serverDomain = info.domain
                // 远程配对记成 manual：不覆盖局域网地址，回家后自动线路仍会优先走局域网。
                store.activeKind = "manual"
                store.activeBase = p.base
                store.manualUrl = p.base
                manualUrl = p.base
                // 顺手记进「手动添加」列表：重启后还能在设置页看到并一键切回。
                val saved = decodeSavedEndpoints(store.endpointsJson)
                if (saved.manual.none { it.url == p.base }) {
                    val next = saved.copy(manual = saved.manual + RemoteEndpoint("manual", "访问密钥", p.base))
                    store.endpointsJson = encodeSavedEndpoints(next)
                    manualEndpoints = next.manual
                }
                api.base = p.base
                api.pin = observed
                api.setDomain(store.serverDomain)
                api.token = token
                api.clientKey = r.clientKey
                applyConnectionState(
                    RemoteEndpoint(kind = "manual", label = "访问密钥", url = p.base)
                )
                paired = true
                skipPairing = false
                store.skippedPairing = false
                markOnline()
                refreshMessages()
                connectWs()
                flushOutbox()
                // 首次配对成功后立刻拉起后台服务（以前只有下次启动 App 才会起）。
                runCatching { maybeStartBackground() }
                notice = "已通过访问密钥连接 ${store.serverName}"
                syncDeviceNameAfterPair(p, info, wantName)
                HLog.i("配对", "访问密钥配对成功：${store.serverName}@${hp.first}:${hp.second}，已固定证书指纹 $observed")
            } catch (e: Exception) {
                HLog.e("配对", "访问密钥配对失败：${hp.first}:${hp.second}", e)
                error = "远程连接失败：${tlsAwareError(e)}"
            } finally {
                busy = false
                pairingPending = false
                pairingLeft = 0
                pairingMsg = ""
            }
        }
    }

    /** 访问密钥配对的证书固定：协议、声明指纹、server_id 和 HMAC(密钥) 证明必须全过。 */
    private fun verifyRemotePair(r: PairResult, observed: String, key: String) {
        if (r.protocol < 2) {
            throw IllegalStateException("服务端协议版本过旧（${r.protocol}），请升级电脑端")
        }
        if (!r.tlsFp.equals(observed, ignoreCase = true)) {
            throw IllegalStateException("TLS 证书与服务端声明不一致，可能被中间人劫持，已中止")
        }
        if (r.serverId.isBlank()) {
            throw IllegalStateException("服务端没有返回 server_id，无法校验证书证明")
        }
        if (!HcTls.verifyPairProof(r.serverId, observed, key, r.fpProof)) {
            throw IllegalStateException("访问密钥不正确（或连接被劫持），已中止")
        }
    }

    /**
     * 证书自动续期后更新固定指纹。前提：TlsPinTrust 已经用系统根证书校验了
     * 新证书链，并确认 SAN 命中 store.serverDomain；调用点还必须确认
     * /api/info 的 server_id 与本地一致，三者同时成立才落到本地。
     */
    private fun adoptRenewedPin(newFp: String) {
        if (newFp.isBlank()) return
        store.tlsFingerprint = newFp
        api.pin = newFp
        HLog.i(
            "安全",
            "证书已自动续期（同一域名 ${store.serverDomain}），固定指纹更新为 ${newFp.take(12)}…",
        )
    }

    /** 把 OkHttp 包了几层的证书错误翻出来，界面上直接说人话。 */
    private fun tlsAwareError(e: Throwable): String {
        var t: Throwable? = e
        while (t != null) {
            val m = t.message.orEmpty()
            if (t is java.security.cert.CertificateException || m.contains("TLS 证书")) {
                return m.ifBlank { "TLS 证书校验失败，连接可能被劫持" }
            }
            t = t.cause
        }
        return e.message ?: e.javaClass.simpleName
    }

    /**
     * 配对阶段的“证书固定”握手：
     * 1. 实际 TLS 叶证书指纹必须等于服务端响应里声明的指纹；
     * 2. 如果二维码里带了指纹，也必须一致；
     * 3. 服务端用配对码计算的 HMAC 证明必须能验证通过。
     * 三条都过，才允许把这个指纹写进 Store 并长期信任。
     */
    private fun verifyPairTls(f: Found, r: PairResult, observed: String, code: String) {
        if (r.protocol < 2) {
            throw IllegalStateException("服务端协议版本过旧（${r.protocol}），请升级电脑端")
        }
        if (!r.tlsFp.equals(observed, ignoreCase = true)) {
            throw IllegalStateException("TLS 证书与服务端声明不一致，可能被中间人劫持，配对已中止")
        }
        if (!f.fp.isNullOrBlank() && !f.fp.equals(observed, ignoreCase = true)) {
            throw IllegalStateException("二维码里的证书指纹与实际连接不一致，配对已中止")
        }
        if (r.serverId.isBlank()) {
            throw IllegalStateException("服务端没有返回 server_id，无法校验证书证明")
        }
        if (!HcTls.verifyPairProof(r.serverId, observed, code, r.fpProof)) {
            throw IllegalStateException("证书指纹证明校验失败（配对码不匹配或连接被劫持）")
        }
    }

    /** 统一记录服务端下发的能力（打包阈值等），任何一次 info() 成功都顺手更新。 */
    private fun applyInfo(info: ServerInfo) {
        post {
            // 已配对后只认自己那台：同一局域网里发现别的 HTTPcore 不能覆盖名称/远程候选。
            if (paired && info.serverId != store.serverId) return@post
            server = info
            if (info.authenticated) {
                // 服务端是名称的唯一权威；但空白响应不能把本机刚配好/待恢复的
                // 自定义名称提前清掉（配对成功后由 syncDeviceNameAfterPair 统一处理）。
                if (info.deviceName.isNotBlank()) {
                    store.deviceName = info.deviceName
                }
                deviceDisplayName = store.deviceName.ifBlank {
                    info.deviceModel.ifBlank { Build.MODEL }
                }
                // 记住服务端证书域名：以后 Let's Encrypt 自动续期换证书时，
                // 只有「公共 CA + 这个域名」的新证书才允许更新固定指纹。
                if (info.domain.isNotBlank() && info.domain != store.serverDomain) {
                    store.serverDomain = info.domain
                    api.setDomain(info.domain)
                }
                // 局域网配对成功后的第一次 info 就会把远程密钥带回来；
                // 服务端重新生成密钥后，下一次 info 也会自动更新。
                info.remoteAccess?.let { ra ->
                    store.remoteKeyEnabled = ra.enabled
                    remoteKeyEnabled = ra.enabled
                    if (!ra.enabled) {
                        // 服务端关闭了「访问密钥直接配对」且不再下发密钥：App 侧也别留着旧密钥。
                        if (store.remoteKey.isNotEmpty()) {
                            store.remoteKey = ""
                            remoteKey = ""
                            HLog.i("安全", "服务端已关闭访问密钥配对，清除本机保存的旧密钥")
                        }
                    } else if (ra.key.isNotBlank() && ra.key != store.remoteKey) {
                        store.remoteKey = ra.key
                        remoteKey = ra.key
                        HLog.i("安全", "已更新访问密钥（已开启异地直连配对）")
                    }
                }
                mergeLearnedEndpoints(info)
                // 服务端刚确认支持下发（server.push=true）就把「允许直接发送文件」同步过去：
                // 用户可能在上次离线时改过勾选，这里补一次，电脑端策略不会落后。
                reportPushPref()
            }
        }
    }

    /** 「跳过配对」：先看看本机文件；不写令牌，电脑文件要配对后才能浏览。 */
    fun skipPairingNow() {
        store.skippedPairing = true
        skipPairing = true
        error = null
        notice = "已跳过配对：浏览电脑文件前请先配对"
    }

    /** 顶部「未配对」被点：回到配对页 */
    fun backToPairing() {
        store.skippedPairing = false
        skipPairing = false
        pairingMsg = ""
        error = null
    }

    fun unpair() {
        HLog.i("配对", "用户断开并清除配对：${store.serverName}@${store.host}:${store.port}")
        resetPairingAfterClear("")
    }

    /**
     * 服务端返回 401（这台设备已被电脑端删除 / 令牌失效）：
     * 清掉本机失效配对、回到配对页，并明确提示重新配对需要在电脑端同意。
     * 本机记住的自定义名称先保留，重新配对成功后自动尝试恢复（重名会回退型号名）。
     */
    private fun tokenRevokedByServer() {
        if (!paired && store.token.isEmpty()) return
        HLog.w("配对", "服务端已删除本设备（令牌失效），清除本机配对并等待重新配对（需电脑端同意）")
        resetPairingAfterClear("电脑已删除这台设备，请重新配对；配对请求需要在电脑上点「允许连接」")
    }

    private fun resetPairingAfterClear(message: String) {
        val keepName = store.deviceName
        // 断开后没有服务端可连，后台服务继续空转只会耗电，先停掉它。
        BackgroundService.stop(getApplication())
        BgBridge.clear(getApplication())
        ws?.close(1000, "bye")
        ws = null
        retryJob?.cancel()
        store.clear()
        // 设备自定义名称由服务端保管，但重配对后（尤其是被删除后新建记录）要恢复它；
        // 先记在本机，配对成功后再通过接口写回服务端。
        store.deviceName = keepName
        authenticated()
        paired = false
        skipPairing = false
        store.skippedPairing = false
        server = null
        online = false
        wsOnline = false
        messages.clear()
        unreadBaseline = false
        readMsgId = 0
        lastSoundMsgId = 0L
        unread = 0
        outbox.clear()
        api.base = ""
        api.token = ""
        api.clientKey = ""
        learnedEndpoints = emptyList()
        manualEndpoints = emptyList()
        lineMode = "auto"
        manualUrl = ""
        remoteKey = ""
        remoteKeyEnabled = false
        manualDisconnected = false
        busy = false
        pairingPending = false
        pairingLeft = 0
        pairingMsg = ""
        peerAnnounce = false
        peerAcceptFiles = false
        peerSelfId = ""
        peerSelfName = ""
        deviceDisplayName = keepName.ifBlank { Build.MODEL }
        peers.clear()
        peerActive = ""
        peerMessages.clear()
        peerUnread = 0
        peerUnreadByPeer.clear()
        messageView = "list"
        chatTab = 0
        viewingPeerId = ""
        peerNotice = null
        peerBusy = false
        peerSendProgress = 0
        peerDownloadingId = 0
        peerDownloadProgress = 0
        connectionKind = ""
        connectionLabel = "未连接"
        preferLanPending = false
        error = null
        if (message.isNotEmpty()) notice = message
        rescan()
    }

    private fun authenticated() {
        // SharedPreferences 已清空，内存里的令牌一并清掉
        api.token = ""
        api.clientKey = ""
    }

    // ---------------------------------------------------------------- 运行日志

    /** 设置页「导出运行日志」：打包到缓存目录并拉起系统分享面板。 */
    fun exportLogs() {
        if (!HLog.isReady()) HLog.init(getApplication())
        viewModelScope.launch {
            busy = true
            try {
                val file = withContext(Dispatchers.IO) {
                    HLog.export(
                        getApplication(),
                        buildString {
                            appendLine("服务器: ${store.serverName}")
                            appendLine("地址: ${api.base}")
                            appendLine("连接方式: $connectionLabel")
                            appendLine("已配对: $paired")
                            appendLine("HTTP 在线: $online / 实时连接: $wsOnline")
                            appendLine("待发送队列: ${outbox.size} 项")
                        },
                    )
                }
                HLog.i("日志", "运行日志已导出：${file.name}（${file.length()} B）")
                notice = "运行日志已导出，选择保存或发送即可"
                HLog.share(getApplication(), file)
            } catch (e: Exception) {
                HLog.e("日志", "导出运行日志失败", e)
                notice = "导出运行日志失败：${e.message}"
            } finally {
                busy = false
            }
        }
    }

    /** 清空本机运行日志（不涉及任何业务数据）。 */
    fun clearLogs() {
        viewModelScope.launch {
            val n = withContext(Dispatchers.IO) { HLog.clear(getApplication()) }
            HLog.i("日志", "用户清空运行日志：删除 $n 个文件")
            notice = if (n > 0) "已清空 $n 个运行日志文件" else "运行日志已经是空的"
        }
    }

    /** 稳定的设备指纹：重新配对时服务端据此更新原记录，而不是新增一条。 */
    private fun deviceFingerprint(): String? = runCatching {
        val id = Settings.Secure.getString(
            getApplication<Application>().contentResolver,
            Settings.Secure.ANDROID_ID,
        )
        if (id.isNullOrEmpty()) return@runCatching null
        val digest = MessageDigest.getInstance("SHA-256").digest("httpcore:$id".toByteArray())
        digest.joinToString("") { "%02x".format(it.toInt() and 0xff) }.take(32)
    }.getOrNull()

    // ---------------------------------------------------------------- 消息

    private fun newestMsgId(): Long = messages.maxOfOrNull { it.id } ?: 0L

    private fun markAllRead() {
        val newest = newestMsgId()
        if (newest > readMsgId) readMsgId = newest
        unread = 0
    }

    private fun recomputeUnread() {
        if (chatOpen) {
            markAllRead()
        } else {
            unread = countUnread(messages, readMsgId, selfDevice)
        }
    }

    /**
     * 消息页可见且在前台时标已读；切页或进后台后，新消息才重新累计。
     * 第一次同步的历史消息由 [unreadBaseline] 统一按已读处理，冷启动不会顶着大数字。
     */
    fun setChatVisible(visible: Boolean) {
        chatOpen = visible
        if (visible) markAllRead() else recomputeUnread()
    }

    fun refreshMessages() {
        viewModelScope.launch {
            runCatching { api.messages(200) }.onSuccess { list ->
                val before = newestMsgId()
                messages.clear()
                messages.addAll(list.messages)
                if (!unreadBaseline) {
                    unreadBaseline = true
                    markAllRead()
                    // 冷启动的历史消息不响提示音，只把水位对齐到最新。
                    lastSoundMsgId = maxOf(lastSoundMsgId, list.messages.maxOfOrNull { it.id } ?: 0L)
                } else {
                    recomputeUnread()
                    // WebSocket 断开期间漏掉的消息：这里补上应用内提示 + 提示音（系统通知由 :bg 服务弹）。
                    val fresh = list.messages.filter { it.id > before && it.from != "android" }
                    if (fresh.isNotEmpty()) {
                        noteIncoming(fresh)
                        if (!chatOpen) notice = foregroundMsgNotice(fresh.last())
                    }
                }
                markOnline()
            }.onFailure { e ->
                if (isNetworkError(e)) {
                    HLog.d("网络", "消息同步失败：${e.message}")
                    markOffline()
                } else {
                    HLog.e("消息", "消息同步失败", e)
                }
            }
        }
    }

    /** 前台（界面可见）时发到应用内提示条上的新消息/下发摘要。 */
    private fun foregroundMsgNotice(m: Message): String = when {
        m.kind == "push" -> {
            val p = m.push
            val title = p?.title?.takeIf { it.isNotBlank() } ?: "文件"
            val n = p?.files ?: 0
            if (n > 0) "电脑下发了文件：$title（$n 个文件）" else "电脑下发了文件：$title"
        }
        m.kind == "file" -> "收到新消息：文件 ${m.file?.name ?: ""}".trim()
        else -> {
            val t = m.text?.trim().orEmpty().replace('\n', ' ').take(60)
            if (t.isEmpty()) "收到新消息" else "收到新消息：$t"
        }
    }

    /**
     * 收到电脑发来的新消息：按消息 id 去重推进水位；App 在前台时补一声系统默认通知音
     * （前台不弹系统通知，声音不能也跟着丢）。不在前台时不响，由 :bg 的系统通知负责。
     */
    private fun noteIncoming(fresh: List<Message>) {
        val newest = fresh.maxOfOrNull { it.id } ?: return
        if (newest <= lastSoundMsgId) return
        lastSoundMsgId = newest
        if (BackgroundService.appForeground) {
            HcSound.playDefaultNotification(getApplication())
        }
    }

    fun sendText(text: String) {
        val t = text.trim()
        if (t.isEmpty()) return
        viewModelScope.launch {
            if (!online) {
                enqueueText(t)
                return@launch
            }
            try {
                val m = api.sendText(t)
                // 先把服务端回执塞进列表：发送后马上滚到底，不用等 WS/轮询绕一圈
                if (messages.none { it.id == m.id }) {
                    messages.add(m)
                    recomputeUnread()
                }
                markOnline()
            } catch (e: Exception) {
                if (isNetworkError(e)) {
                    enqueueText(t)
                    markOffline()
                } else {
                    HLog.e("消息", "发送消息失败", e)
                    error = "发送失败：${e.message}"
                }
            }
        }
    }

    fun shareText(t: String) {
        if (paired) sendText(t) else pendingShare = t
    }

    /**
     * 「文件管理器 → 分享 / 发送到 HTTPcore」（v1.37）。
     *
     * 流程：把文件流式上传到共享目录 `手机分享/`，再用 `/api/msg/send(kind=file)`
     * 在消息框里留一条可点击的文件消息 —— 电脑端聊天框点开就是共享目录里的真实文件。
     * 不先复制到 App 缓存：分享进来的可能是几个 GB 的视频，复制一遍既慢又占空间；
     * 分享 URI 的临时授权在本进程存活期间有效，上传就在当前进程里完成。
     */
    fun shareFiles(uris: List<Uri>) {
        if (uris.isEmpty()) return
        if (!termsAccepted) {
            // 分享启动时还没同意条款：先记下来，同意后再发（不要静默丢掉用户的文件）。
            pendingShareUris = uris
            return
        }
        if (!paired) {
            error = "分享发送需要先配对电脑：请先在 App 里完成配对"
            return
        }
        val all = uris.take(64)
        if (uris.size > all.size) {
            notice = "一次最多发送 64 个文件，已忽略其余 ${uris.size - all.size} 个"
        }
        viewModelScope.launch {
            var ok = 0
            val failed = mutableListOf<String>()
            for ((i, u) in all.withIndex()) {
                val name = safeFileName(queryName(u) ?: "分享_${System.currentTimeMillis()}")
                try {
                    if (!online) throw IOException("服务端未连接")
                    val size = queryOpenableSize(u) ?: -1L
                    if (size <= 0) throw IOException("读不到文件大小或文件为空")
                    notice = "正在发送文件 ${i + 1}/${all.size}：$name"
                    val target = safeRelDir("手机分享") + "/" + name
                    val receipt = api.upload(
                        target,
                        ContentUriUploadSource(
                            getApplication<Application>().contentResolver,
                            u,
                            size,
                        ),
                    )
                    val m = api.sendFile(receipt.path)
                    if (messages.none { it.id == m.id }) {
                        messages.add(m)
                        recomputeUnread()
                    }
                    ok++
                    HLog.i("分享", "已发送文件消息：${receipt.path}")
                } catch (e: Exception) {
                    failed.add(name)
                    HLog.e("分享", "分享发送失败：$name", e)
                }
            }
            notice = when {
                failed.isEmpty() -> "已发送 $ok 个文件到电脑消息"
                ok == 0 -> "发送失败：${failed.take(3).joinToString("、")}"
                else -> "已发送 $ok 个；失败 ${failed.size} 个（${failed.take(2).joinToString("、")}）"
            }
        }
    }

    fun deleteMessage(id: Long) {
        viewModelScope.launch {
            try {
                api.deleteMessage(id)
                messages.removeAll { it.id == id }
                recomputeUnread()
            } catch (e: ApiException) {
                // 消息可能已经被另一端删掉了：服务端返回 404 也按成功处理
                if (e.code == 404) {
                    messages.removeAll { it.id == id }
                    recomputeUnread()
                } else {
                    HLog.e("消息", "删除消息失败 id=$id", e)
                    error = "删除失败：${e.message}"
                }
            } catch (e: Exception) {
                HLog.e("消息", "删除消息失败 id=$id", e)
                error = "删除失败：${e.message}"
            }
        }
    }

    fun clearMessages() {
        viewModelScope.launch {
            try {
                val n = api.clearMessages()
                messages.clear()
                recomputeUnread()
                notice = "已清空 $n 条消息"
            } catch (e: Exception) {
                HLog.e("消息", "清空消息失败", e)
                error = "清空失败：${e.message}"
            }
        }
    }

    // ---------------------------------------------------------------- 手动断开与重连（v1.39）
    //
    // 语义：手动断开 = 用户主动点「断开」（或电脑端点了断开）→ 配对信息保留、记住状态、
    // 停掉后台服务、不走自动重连；普通断网只会让 online=false，看门狗照常重连。
    // 手动重连必须由用户点「连接」触发：先清服务端 manual_disconnect 标志再连。

    /** 用户点「断开连接」：立即停止本机连接与自动重连，并尽量通知服务端记住断开状态。 */
    fun manualDisconnect() {
        if (!paired) return
        val wasOnline = online || wsOnline
        store.manualDisconnected = true
        manualDisconnected = true
        retryJob?.cancel()
        retryJob = null
        pendingBest = false
        val old = ws
        ws = null
        wsOnline = false
        online = false
        runCatching { old?.close(1000, "manual_disconnect") }
        // 通知服务端：之后请求/实时连接都会被拒，直到任一端手动重连。
        viewModelScope.launch {
            runCatching { api.connectionDisconnect() }
                .onFailure { HLog.w("连接", "通知服务端手动断开失败（网络离线时正常）：${it.message}") }
        }
        syncBgConfig()
        runCatching { maybeStartBackground() } // 手动状态 ready=false → 停掉 :bg 重连
        updateConnectionLabel()
        notice = "已手动断开连接（配对信息保留，点顶部「连接」重新连接）"
        HLog.i("连接", "用户手动断开连接（之前${if (wasOnline) "在线" else "离线"}，保留配对）")
    }

    /** 用户点「连接」：清除服务端断开标志后重新走选线 + 实时连接。 */
    fun manualConnect() {
        if (!paired) return
        if (!manualDisconnected && !store.manualDisconnected && online && wsOnline) return
        // 先把本地标记放掉（后台恢复、选线才允许跑），若连服务端清除标志失败再回滚。
        store.manualDisconnected = false
        manualDisconnected = false
        peerNotice = null
        notice = "正在重新连接…"
        syncBgConfig()
        viewModelScope.launch {
            try {
                api.connectionReconnect()
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                val code = apiErrorCode(e)
                if (code == null && isNetworkError(e)) {
                    store.manualDisconnected = true
                    manualDisconnected = true
                    syncBgConfig()
                    notice = "网络不可用，暂时连不上；请检查网络后再点「连接」"
                    HLog.w("连接", "手动重连失败（网络不可用）：${e.message}")
                    return@launch
                }
                // 其它错误仍允许尝试连接；若服务端仍处于手动断开，WS 握手会再置回标记。
                HLog.w("连接", "清除服务端手动断开标志失败：${apiErrorMessage(e)}")
            }
            if (manualDisconnected) return@launch
            runCatching { maybeStartBackground() }
            connectBest("手动连接", forceProbe = true)
            if (ws == null) connectWs()
        }
    }

    /** 服务端主动断开（设备管理里点了「断开连接」）：停止自动重连并提示手动连接。 */
    private fun applyServerManualDisconnect() {
        if (!paired) return
        val already = manualDisconnected && store.manualDisconnected
        store.manualDisconnected = true
        manualDisconnected = true
        retryJob?.cancel()
        retryJob = null
        pendingBest = false
        val old = ws
        ws = null
        wsOnline = false
        online = false
        runCatching { old?.close(1000, "manual_disconnect") }
        syncBgConfig()
        runCatching { maybeStartBackground() }
        updateConnectionLabel()
        if (!already) notice = "电脑端已断开这台设备的连接（配对保留），请点顶部「连接」重新连接"
        HLog.i("连接", "服务端手动断开本设备：已记住状态、停止自动重连")
    }

    /** 主界面回到前台：把 :bg 进程可能记下的「手动断开」状态同步回主进程。 */
    fun onAppForeground() {
        runCatching {
            val cfg = BgBridge.readConfig(getApplication())
            if (cfg != null && paired && !manualDisconnected) {
                store.manualDisconnected = true
                manualDisconnected = true
                retryJob?.cancel()
                retryJob = null
                val old = ws
                ws = null
                wsOnline = false
                online = false
                runCatching { old?.close(1000, "manual_disconnect") }
                updateConnectionLabel()
                runCatching { maybeStartBackground() }
                notice = "电脑端已断开这台设备的连接（配对保留），请点顶部「连接」重新连接"
                HLog.i("连接", "从后台进程同步到手动断开状态")
            }
        }.onFailure { HLog.w("连接", "同步后台手动断开状态失败：${it.message}") }
        markMessagesSeenNow()
    }

    // ---------------------------------------------------------------- 设备互聊（v1.39）

    /** 每次连上实时通道把本机两个开关同步给服务端（重装/离线改过的偏好不会落后）。 */
    private fun syncPeerPrefs() {
        if (!paired) return
        viewModelScope.launch {
            try {
                val st = api.peerPref(announce = store.peerAnnounce, acceptFiles = store.peerAcceptFiles)
                main.post { applyPeerState(st) }
            } catch (e: Exception) {
                if (apiErrorCode(e) == "manual_disconnect") {
                    main.post { applyServerManualDisconnect() }
                } else {
                    HLog.w("互聊", "同步互聊设置失败：${apiErrorMessage(e)}")
                }
            }
        }
    }

    private fun applyPeerState(st: PeerState) {
        if (st.selfId.isNotBlank()) peerSelfId = st.selfId
        if (st.selfName.isNotBlank()) peerSelfName = st.selfName
        peerAnnounce = st.announce
        peerAcceptFiles = st.acceptFiles
        peers.clear()
        peers.addAll(st.peers)
        // 不在列表里的设备（关闭通告/被删除）连同未读一起清掉
        val valid = peers.map { it.id }.toSet()
        peerUnreadByPeer.keys.filter { it !in valid }.forEach { peerUnreadByPeer.remove(it) }
        recomputePeerUnread()
        if (peerActive.isNotBlank() && peers.none { it.id == peerActive }) {
            peerActive = ""
            peerMessages.clear()
            if (messageView == "peer") {
                messageView = "list"
                chatTab = 1
            }
        } else if (peerActive.isNotBlank() && messageView == "peer") {
            // 其他设备改名/电脑改备注后服务端会推新的 peer_update：
            // 重新拉一次当前会话，让历史消息里的展示名也同步刷新。
            loadPeerMessages(peerActive)
        }
    }

    private fun recomputePeerUnread() {
        peerUnread = peerUnreadByPeer.values.sum()
    }

    private fun clearPeerUnread(id: String) {
        if (peerUnreadByPeer.remove(id) != null) recomputePeerUnread()
    }

    /** 切换消息页顶层页签：0 = 电脑消息（独立保留），1 = 设备互聊。 */
    fun selectChatTab(tab: Int) {
        chatTab = if (tab == 0) 0 else 1
        if (messageView == "peer") {
            messageView = "list"
            viewingPeerId = ""
        }
    }

    /** 回到「电脑消息」独立页签。 */
    fun openComputerChat() {
        chatTab = 0
        messageView = "list"
        viewingPeerId = ""
    }

    /** 从某个聊天页返回消息会话列表；系统返回键和页面上的返回按钮都走这里。 */
    fun backToMessageList() {
        messageView = "list"
        viewingPeerId = ""
        if (peerActive.isNotBlank()) {
            peerActive = ""
            peerMessages.clear()
            peerNotice = null
        }
    }

    fun refreshPeerState() {
        if (!paired || manualDisconnected) return
        viewModelScope.launch {
            try {
                val st = api.peerState()
                main.post { applyPeerState(st) }
            } catch (e: Exception) {
                handleApiFailure(e)
            }
        }
    }

    fun updatePeerAnnounce(on: Boolean) {
        if (!paired) {
            notice = "先配对连接电脑后再开启设备互聊"
            return
        }
        store.peerAnnounce = on
        peerAnnounce = on
        if (!on) {
            peerActive = ""
            peerMessages.clear()
            peerNotice = null
            if (messageView == "peer") {
                messageView = "list"
                chatTab = 1
            }
        }
        if (manualDisconnected || !online) {
            notice = if (on) "已开启通告，连接电脑后其他设备就能看到这台设备" else "已关闭通告"
            syncBgConfig()
            return
        }
        viewModelScope.launch {
            try {
                val st = api.peerPref(announce = on, acceptFiles = null)
                main.post {
                    applyPeerState(st)
                    notice = if (on) "已开启「通告此设备」：其他通告设备可以看到这台设备并互发消息"
                    else "已关闭「通告此设备」：其他设备看不到这台设备"
                }
            } catch (e: Exception) {
                handleApiFailure(e)
                main.post { notice = "互聊设置同步失败：${peerErrorText(e)}" }
            }
        }
        HLog.i("互聊", "通告此设备已${if (on) "开启" else "关闭"}")
    }

    fun updatePeerAcceptFiles(on: Boolean) {
        if (!paired) {
            notice = "先配对连接电脑后再修改"
            return
        }
        store.peerAcceptFiles = on
        peerAcceptFiles = on
        if (manualDisconnected || !online) {
            notice = if (on) "已允许接收设备文件（连接后生效）" else "已关闭接收设备文件，只收发消息"
            syncBgConfig()
            return
        }
        viewModelScope.launch {
            try {
                val st = api.peerPref(announce = null, acceptFiles = on)
                main.post {
                    applyPeerState(st)
                    notice = if (on) "已允许其他设备向这台设备发送文件"
                    else "已关闭接收设备文件：其他设备会提示「对方不允许文件」"
                }
            } catch (e: Exception) {
                handleApiFailure(e)
                main.post { notice = "互聊设置同步失败：${peerErrorText(e)}" }
            }
        }
        HLog.i("互聊", "允许接收设备文件已${if (on) "开启" else "关闭"}")
    }

    /** 互聊页面生命周期回调：只有正在看某个设备的聊天页时才把该设备的未读清零。 */
    fun setPeerConversationVisible(peerId: String, visible: Boolean) {
        if (peerId.isBlank()) return
        if (visible) {
            viewingPeerId = peerId
            peerChatOpen = true
            clearPeerUnread(peerId)
        } else if (viewingPeerId == peerId) {
            viewingPeerId = ""
            peerChatOpen = false
        }
    }

    /** 点击设备列表里的某台设备：进入它自己的聊天页（而不是在列表里展开）。 */
    fun openPeer(id: String) {
        if (id.isBlank()) return
        chatTab = 1
        peerActive = id
        messageView = "peer"
        peerMessages.clear()
        peerNotice = null
        clearPeerUnread(id)
        loadPeerMessages(id)
    }

    fun closePeer() {
        peerActive = ""
        peerMessages.clear()
        peerNotice = null
        viewingPeerId = ""
        peerChatOpen = false
        chatTab = 1
        messageView = "list"
    }

    private fun loadPeerMessages(peerId: String) {
        if (!paired || manualDisconnected) return
        viewModelScope.launch {
            try {
                val page = api.peerMessages(peerId, limit = 200)
                main.post {
                    if (peerActive == peerId) {
                        val cut = peerClearedUpTo(peerId)
                        peerMessages.clear()
                        peerMessages.addAll(page.messages.filter { it.id > cut }.sortedBy { it.id })
                        if (page.selfId.isNotBlank()) peerSelfId = page.selfId
                    }
                }
            } catch (e: Exception) {
                if (apiErrorCode(e) == "manual_disconnect") {
                    main.post { applyServerManualDisconnect() }
                } else {
                    main.post { peerNotice = "加载消息失败：${peerErrorText(e)}" }
                }
            }
        }
    }

    private fun appendPeerMsg(m: PeerMsg) {
        val pid = if (m.from == peerSelfId && peerSelfId.isNotBlank()) m.to else m.from
        if (pid.isNotBlank() && m.id <= peerClearedUpTo(pid)) return
        if (peerMessages.none { it.id == m.id }) {
            peerMessages.add(m)
            peerMessages.sortBy { it.id }
        }
    }

    /** 某台设备在「本地清空」时的水位：<= 它的历史消息只在本机隐藏，服务端/其他设备不受影响。 */
    private fun peerClearedUpTo(peerId: String): Long {
        if (peerId.isBlank()) return 0L
        return runCatching { JSONObject(store.peerCleared).optLong(peerId, 0L) }.getOrDefault(0L)
    }

    private fun setPeerClearedUpTo(peerId: String, id: Long) {
        if (peerId.isBlank() || id <= 0L) return
        val o = runCatching { JSONObject(store.peerCleared) }.getOrDefault(JSONObject())
        if (id > o.optLong(peerId, 0L)) {
            o.put(peerId, id)
            store.peerCleared = o.toString()
        }
    }

    /**
     * 清空某台设备的互聊记录（v1.41.2）：只删除本机显示，不调用服务端删除接口，
     * 不影响其他设备/电脑端的历史；清空水位之后的新消息照常显示。
     */
    fun clearPeerMessages(peerId: String = peerActive) {
        if (peerId.isBlank()) return
        val newest = peerMessages.maxOfOrNull { it.id } ?: 0L
        if (newest <= 0L) {
            peerNotice = "本机没有可清空的互聊记录"
            return
        }
        setPeerClearedUpTo(peerId, newest)
        peerMessages.removeAll { it.id <= newest }
        clearPeerUnread(peerId)
        peerNotice = "已清空本机聊天记录（不影响其他设备）"
        HLog.i("互聊", "本地清空互聊记录：peer=${peerId.take(12)} 已清到 id=$newest")
    }

    /** 收到一条设备互聊消息（WS 推送，含自己消息的回显）。 */
    private fun onPeerMessage(m: PeerMsg) {
        val own = m.from == peerSelfId && peerSelfId.isNotBlank()
        val target = if (own) m.to else m.from
        if (target.isBlank()) return
        // 已被本机清空水位覆盖的旧消息（WS 延迟/重放）：不计未读、不响提示音、不上屏。
        if (!own && m.id <= peerClearedUpTo(target)) return
        if (!own) {
            // 前台收到其他设备消息：播放系统默认通知音（退到后台后由 :bg 弹系统通知）。
            if (BackgroundService.appForeground) {
                HcSound.playDefaultNotification(getApplication())
            }
            // 只有没正在看这台设备的聊天页时才计未读、给提示；各自记各自的角标。
            if (viewingPeerId != target) {
                peerUnreadByPeer[target] = (peerUnreadByPeer[target] ?: 0) + 1
                recomputePeerUnread()
                val who = m.fromName.ifBlank { peers.firstOrNull { it.id == target }?.name ?: "其他设备" }
                // 不在该设备聊天页：用全局提示条 + 该设备的角标，不要串到当前打开的别的聊天页里
                notice = "设备消息：$who ${if (m.kind == "file") "发来文件「${m.file?.name ?: ""}」" else "发来一条消息"}"
            }
            // 对方开关可能变了：刷新设备列表（文件按钮/是否允许文件提示）
            if (peers.none { it.id == target }) refreshPeerState()
        }
        // 只有当前打开的就是这台设备的聊天页时才直接上屏；其它设备的进 history 等点开时加载。
        if (messageView == "peer" && peerActive == target) {
            appendPeerMsg(m)
        }
    }

    fun sendPeerText(raw: String) {
        val text = raw.trim()
        val to = peerActive
        if (to.isBlank()) {
            notice = "先在设备互聊列表里选一台设备"
            return
        }
        if (text.isEmpty()) return
        if (!store.peerAnnounce) {
            peerNotice = "请先开启「通告此设备」"
            return
        }
        if (manualDisconnected || !online) {
            peerNotice = "当前离线（或已手动断开），无法发送"
            return
        }
        peerNotice = null
        viewModelScope.launch {
            try {
                val m = api.peerSend(to, text)
                main.post { appendPeerMsg(m) }
            } catch (e: Exception) {
                val msg = handleApiFailure(e)
                main.post { peerNotice = msg }
            }
        }
    }

    /** 发送设备间文件（多选/单文件都行）。对方关闭文件接收时直接提示「对方不允许文件」。 */
    fun sendPeerFiles(uris: List<Uri>) {
        val to = peerActive
        if (to.isBlank()) {
            notice = "先在设备互聊列表里选一台设备"
            return
        }
        if (uris.isEmpty()) return
        if (!store.peerAnnounce) {
            peerNotice = "请先开启「通告此设备」"
            return
        }
        if (manualDisconnected || !online) {
            peerNotice = "当前离线（或已手动断开），无法发送文件"
            return
        }
        val peer = peers.firstOrNull { it.id == to }
        if (peer != null && !peer.acceptFiles) {
            // 需求约定：对方不允许时必须明确提示
            peerNotice = "对方不允许文件"
            return
        }
        if (peerBusy) {
            peerNotice = "正在发送上一个文件，请稍候"
            return
        }
        peerBusy = true
        peerSendProgress = 0
        viewModelScope.launch {
            try {
                for ((idx, uri) in uris.withIndex()) {
                    if (manualDisconnected) break
                    val rawName = queryName(uri) ?: "文件_${System.currentTimeMillis()}"
                    val name = safeFileName(rawName)
                    val knownSize = queryOpenableSize(uri) ?: 0L
                    val maxSize = server?.peerMaxFileBytes ?: (8L * 1024 * 1024 * 1024)
                    if (knownSize > maxSize) {
                        peerNotice = "文件太大（上限 ${humanSize(maxSize)}）：$name"
                        continue
                    }
                    val tmp = File(getApplication<Application>().cacheDir, "peer_send_${System.currentTimeMillis()}_$idx")
                    try {
                        withContext(Dispatchers.IO) {
                            copyUriToCache(uri, tmp, if (knownSize > 0) knownSize else null)
                        }
                        val size = tmp.length()
                        if (size > maxSize) {
                            peerNotice = "文件太大（上限 ${humanSize(maxSize)}）：$name"
                            continue
                        }
                        peerNotice = "正在发送 $name…"
                        val start = api.peerFileStart(to, rawName, size, guessMime(name))
                        if (start.size != size) {
                            // 服务端可能按自己收到的原始文件长度校验；以本地实际长度为准。
                        }
                        api.peerFilePut(start.id, tmp, 0) { done, total ->
                            val pct = if (total > 0) ((done * 100) / total).toInt().coerceIn(0, 100) else 0
                            main.post {
                                peerSendProgress = pct
                                peerNotice = "正在发送 $name $pct%"
                            }
                        }
                        val m = api.peerFileFinish(start.id, "")
                        main.post {
                            appendPeerMsg(m)
                            peerSendProgress = 0
                            peerNotice = "已发送文件：$name"
                        }
                    } catch (e: Exception) {
                        val msg = handleApiFailure(e)
                        main.post { peerNotice = msg }
                        if (apiErrorCode(e) == "peer_files_disabled") {
                            refreshPeerState()
                            break
                        }
                    } finally {
                        runCatching { tmp.delete() }
                    }
                }
            } finally {
                main.post {
                    peerBusy = false
                    peerSendProgress = 0
                }
            }
        }
    }

    /** 下载一条设备间文件消息到「下载/<downloadSubdir>」，支持 Range 断点续传。 */
    fun downloadPeerFile(m: PeerMsg) {
        val f = m.file ?: return
        if (manualDisconnected || !online) {
            peerNotice = "当前离线（或已手动断开），无法接收文件"
            return
        }
        if (peerDownloadingId != 0L) {
            peerNotice = "正在接收另一个文件，请稍候"
            return
        }
        peerDownloadingId = f.id
        peerDownloadProgress = 0
        peerNotice = "正在接收 ${f.name}…"
        viewModelScope.launch {
            val cache = File(getApplication<Application>().cacheDir, "peer_recv_${f.id}")
            val part = File(getApplication<Application>().cacheDir, "peer_recv_${f.id}.part")
            try {
                api.downloadResume(
                    urlPath = api.peerFileUrl(f.id),
                    dest = cache,
                    token = null,
                    partFile = part,
                    onProgress = { d, t ->
                        val pct = if (t > 0) ((d * 100) / t).toInt().coerceIn(0, 100) else 0
                        main.post {
                            peerDownloadProgress = pct
                            peerNotice = "正在接收 ${f.name} $pct%"
                        }
                    },
                    verifyPath = null,
                )
                val sub = normDownloadDir(store.downloadSubdir)
                val saved = withContext(Dispatchers.IO) {
                    saveFileToDownloads(sub, f.name, cache, null, f.size)
                }
                runCatching { cache.delete() }
                main.post { peerNotice = "已保存到「${saved.label}」" }
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                val msg = handleApiFailure(e)
                main.post { peerNotice = "接收失败：$msg" }
            } finally {
                main.post {
                    peerDownloadingId = 0L
                    peerDownloadProgress = 0
                }
            }
        }
    }

    /** 统一的接口异常处理：遇到 manual_disconnect 同步断开状态；返回给 UI 的提示文案。 */
    private fun handleApiFailure(e: Throwable): String {
        if (apiErrorCode(e) == "manual_disconnect") {
            runCatching { main.post { applyServerManualDisconnect() } }
        }
        return peerErrorText(e)
    }

    private fun peerErrorText(e: Throwable): String = when (apiErrorCode(e)) {
        "peer_files_disabled" -> "对方不允许文件"
        "peer_not_announced" -> "对方未开启「通告此设备」，不能与它通信"
        "announce_required" -> "请先开启「通告此设备」"
        "peer_unknown" -> "对方设备不存在（可能已解除配对）"
        "peer_blocked" -> "设备已被拉黑，不能通信"
        "peer_rate" -> "发送太频繁，请稍后再试"
        "peer_too_long" -> "消息太长，发不出去"
        "peer_file_too_large" -> "文件太大，发不出去"
        "peer_file_unknown", "peer_file_done" -> "文件任务已失效，请重新发送"
        "manual_disconnect" -> "电脑端已断开连接，请点顶部「连接」重新连接"
        "unauthorized" -> "配对令牌已失效，请重新配对"
        else -> apiErrorMessage(e)
    }

    // ---------------------------------------------------------------- WebSocket

    private fun connectWs() {
        if (api.base.isEmpty() || api.token.isEmpty()) return
        if (manualDisconnected || store.manualDisconnected) return
        if (ws != null) return
        // 地址可能是刚从候选里切过来的：URL 拼错/证书层抛异常都要兜住，
        // 否则断网时主线程上抛一次就是「已停止」。
        val req = try {
            api.wsBuilder("/api/ws").build()
        } catch (t: Throwable) {
            HLog.e("WS", "WebSocket 地址无效：${api.base}", t)
            return
        }
        ws = try {
            api.client.newWebSocket(req, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                if (ws !== webSocket) {
                    // 切换线路时旧 socket 可能晚一拍才握手完成；别让它把状态改回旧地址。
                    runCatching { webSocket.close(1000, "stale") }
                    return
                }
                HLog.i("WS", "实时连接已建立：${api.base}")
                post {
                    wsOnline = true
                    online = true
                    retryDelay = 2000L
                    refreshMessages()
                    flushOutbox()
                    reportPushPref()
                    syncPeerPrefs()
                    syncPushQueue()
                    fsTick++
                }
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                if (ws !== webSocket) return
                runCatching {
                    val o = JSONObject(text)
                    when (o.optString("type")) {
                        "msg" -> {
                            val m = HcJson.decodeFromString<Message>(
                                Message.serializer(),
                                o.getJSONObject("data").toString(),
                            )
                            main.post {
                                if (messages.none { it.id == m.id }) {
                                    messages.add(m)
                                    recomputeUnread()
                                    // 前台：补一声系统默认提示音（不弹系统通知）；
                                    // 消息页之外再给一条应用内提示告知收到新消息/下发。
                                    if (m.from != "android") {
                                        noteIncoming(listOf(m))
                                        if (!chatOpen) notice = foregroundMsgNotice(m)
                                    }
                                }
                            }
                        }
                        "fs" -> main.post { fsTick++ }
                        "push" -> {
                            val meta = pushMetaFrom(o.optJSONObject("data"))
                            main.post { acceptPush(meta) }
                        }
                        // 手机设了「先问我」：电脑只发来一条请求，先弹窗确认再下载。
                        "push_request" -> {
                            val meta = pushMetaFrom(o.optJSONObject("data"))
                            main.post { askPushConsent(meta) }
                        }
                        "push_cancel" -> {
                            val id = o.optLong("id", -1)
                            if (id > 0) main.post {
                                if (pushRequest?.id == id) pushRequest = null
                                cancelPushTask(id, notifyServer = false)
                            }
                        }
                        "msg_delete" -> {
                            val id = o.optLong("id", -1)
                            if (id > 0) main.post {
                                messages.removeAll { it.id == id }
                                recomputeUnread()
                            }
                        }
                        "msg_clear" -> main.post {
                            messages.clear()
                            recomputeUnread()
                        }
                        "peer_update" -> {
                            val st = HcJson.decodeFromString(
                                PeerState.serializer(),
                                o.getJSONObject("data").toString(),
                            )
                            main.post { applyPeerState(st) }
                        }
                        "peer_msg" -> {
                            val m = HcJson.decodeFromString(
                                PeerMsg.serializer(),
                                o.getJSONObject("data").toString(),
                            )
                            main.post { onPeerMessage(m) }
                        }
                        "manual_disconnect" -> main.post { applyServerManualDisconnect() }
                        // 电脑端改了服务器名称：立即刷新本机保存的名字和设置页显示。
                        "server_update" -> {
                            val name = o.optJSONObject("data")?.optString("server_name", "").orEmpty()
                            if (name.isNotBlank()) {
                                main.post {
                                    store.serverName = name
                                    server = server?.copy(serverName = name)
                                }
                            }
                        }
                    }
                }
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                val active = ws === webSocket
                HLog.w(
                    "WS",
                    "实时连接失败：${t.message ?: t.javaClass.simpleName}" +
                        (response?.let { "（HTTP ${it.code}）" } ?: ""),
                    t,
                )
                if (!active) return
                // 服务端手动断开时 WS 握手返回 403 {"error":{"code":"manual_disconnect"}}；
                // 必须识别成「手动断开」并停止自动重连，不能当成普通网络错误。
                val body = runCatching { response?.peekBody(4096)?.string() ?: "" }.getOrNull() ?: ""
                if (apiErrorCodeForBody(body) == "manual_disconnect") {
                    main.post { applyServerManualDisconnect() }
                    return
                }
                // 电脑端删除了这台设备：令牌立即失效。清掉本地失效配对并回到配对页，
                // 不再死循环重连；重新发起配对时服务端会强制要求电脑端点同意。
                if (response?.code == 401 &&
                    (apiErrorCodeForBody(body) == "unauthorized" || body.contains("unauthorized"))
                ) {
                    main.post { tokenRevokedByServer() }
                    return
                }
                post {
                    if (ws === webSocket) {
                        ws = null
                        wsOnline = false
                    }
                    // 网络类失败别再死等同一个地址：先标离线，让看门狗/重连立即走候选探测。
                    if (isNetworkError(t)) online = false
                    // 只关实时通道，不马上把整个 App 判离线：HTTP 上传/列目录可能还是好的。
                    // 真离线会由下一次 HTTP 请求的 IOException 走 markOffline。
                }
                scheduleReconnect()
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                val active = ws === webSocket
                HLog.i("WS", "实时连接已关闭：code=$code reason=$reason")
                post {
                    if (ws === webSocket) {
                        ws = null
                        wsOnline = false
                    }
                }
                if (active) scheduleReconnect()
            }
        })
        } catch (t: Throwable) {
            HLog.e("WS", "建立实时连接失败：${api.base}", t)
            ws = null
            scheduleReconnect()
            null
        }
    }

    private fun scheduleReconnect() {
        if (!paired || manualDisconnected) return
        retryJob?.cancel()
        retryJob = viewModelScope.launch {
            try {
                delay(retryDelay)
                retryDelay = (retryDelay * 2).coerceAtMost(15_000L)
                if (!paired || ws != null) return@launch
                // 自动线路：重连前先按候选探测一遍，局域网断了就切 DDNS/frp；
                // 以前这里只对旧地址 connectWs，网络换掉后会无限重试一个不可达的地址。
                if (store.lineMode == "auto") connectBest("实时连接重连", forceProbe = true)
                if (ws == null) connectWs()
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (t: Throwable) {
                HLog.e("WS", "实时连接重连失败", t)
            }
        }
    }

    private fun markOnline() {
        post {
            if (!online) HLog.i("网络", "服务端在线：${api.base}")
            online = true
        }
    }

    private fun markOffline() {
        post {
            if (online) HLog.w("网络", "服务端离线/不可达：${api.base}")
            online = false
        }
    }

    /** 文件页等 UI 也参与在线状态判断（网络异常时统一落回离线，不弹错误）。 */
    fun markOnlineForUi() = markOnline()

    fun markOfflineForUi() = markOffline()

    /** 双端消息复制：文本消息复制正文，文件消息复制共享目录相对路径。 */
    fun copyText(text: String, what: String = "内容") {
        if (text.isBlank()) return
        val cm = getApplication<Application>().getSystemService(ClipboardManager::class.java)
        cm?.setPrimaryClip(ClipData.newPlainText("HTTPcore", text))
        notice = "已复制$what"
    }

    private fun isNetworkError(e: Throwable): Boolean =
        e is IOException || e is java.net.SocketTimeoutException || e is java.net.ConnectException ||
            // 网关/服务端短暂不可用（换网瞬间反代 502、服务重启 503）也算可重试，
            // 不能当成「文件坏了」把任务删掉——否则断点续传就白做了。
            (e is ApiException && e.code in intArrayOf(408, 429, 500, 502, 503, 504))

    // ---------------------------------------------------------------- 计划任务（离线队列）

    private fun enqueueText(text: String) {
        addPlan(
            PlanItem(
                id = nextId(),
                kind = "text",
                text = text,
                status = "等待连接",
            )
        )
        notice = "服务端不在线：消息已加入待发送队列，连接后自动发送"
    }

    private fun addPlan(item: PlanItem) {
        post {
            outbox.add(item)
            saveOutbox()
        }
    }

    /**
     * 批量入队：一个文件夹几千个文件时，逐个 addPlan 会把整个 outbox
     * 序列化写盘几千次（主线程直接卡死）。这里只写一次。
     */
    private fun addPlans(items: List<PlanItem>) {
        if (items.isEmpty()) return
        post {
            outbox.addAll(items)
            saveOutbox()
        }
    }

    private fun removePlan(id: Long) {
        post {
            val i = outbox.indexOfFirst { it.id == id }
            if (i >= 0) {
                val p = outbox[i]
                outbox.removeAt(i)
                saveOutbox()
            }
        }
    }

    private fun updatePlan(id: Long, block: (PlanItem) -> PlanItem) {
        post {
            val i = outbox.indexOfFirst { it.id == id }
            if (i >= 0) {
                outbox[i] = block(outbox[i])
                saveOutbox()
            }
        }
    }

    /**
     * 只刷进度、不写 SharedPreferences。
     * 以前每传 8 MiB 就 saveOutbox() 一次：把整个 outbox 序列化成 JSON 在主线程写盘，
     * 大文件上传时等于每隔几百毫秒卡一下。进度本来就可以从服务端 offset 恢复，不必落盘。
     */
    private fun updatePlanProgress(id: Long, done: Long, total: Long) {
        post {
            val i = outbox.indexOfFirst { it.id == id }
            if (i < 0) return@post
            val cur = outbox[i]
            if (cur.done == done && cur.total == total) return@post
            outbox[i] = cur.copy(done = done, total = total)
        }
    }

    private fun nextId(): Long {
        val v = store.nextPlanId
        store.nextPlanId = v + 1
        return v
    }

    private fun saveOutbox() {
        val arr = JSONArray()
        outbox.forEach { p ->
            arr.put(
                JSONObject()
                    .put("id", p.id)
                    .put("kind", p.kind)
                    .put("text", p.text)
                    .put("uri", p.uri)
                    .put("dir", p.dir)
                    .put("name", p.name)
                    .put("ts", p.ts)
                    .put("status", p.status)
                    .put("reason", p.reason)
                    .put("localPath", p.localPath)
                    .put("session", p.session)
                    .put("sha256", p.sha256)
                    .put("scanCount", p.scanCount)
            )
        }
        store.outbox = arr.toString()
    }

    private fun loadOutbox() {
        runCatching {
            val arr = JSONArray(store.outbox)
            var max = store.nextPlanId
            for (i in 0 until arr.length()) {
                val o = arr.getJSONObject(i)
                val id = o.optLong("id", -1)
                if (id < 0) continue
                if (id >= max) max = id + 1
                // 旧版本的打包上传任务已不再支持，加载时直接丢弃。
                if (o.optString("kind", "text") == "batch") continue
                outbox.add(
                    PlanItem(
                        id = id,
                        kind = o.optString("kind", "text"),
                        text = o.optString("text", ""),
                        uri = o.optString("uri", ""),
                        dir = o.optString("dir", ""),
                        name = o.optString("name", ""),
                        ts = o.optLong("ts", 0),
                        status = o.optString("status", "等待连接"),
                        reason = o.optString("reason", ""),
                        localPath = o.optString("localPath", ""),
                        session = o.optString("session", ""),
                        sha256 = o.optString("sha256", ""),
                        scanCount = o.optInt("scanCount", 0),
                    )
                )
            }
            store.nextPlanId = max
        }
    }

    /** 连接恢复后把队列里的消息/文件自动发出去。 */
    /** 连接恢复后把队列里的消息/文件自动发出去。 */
    fun flushOutbox() {
        if (uploadPaused) return
        if (!online || !paired) return
        if (outbox.isEmpty()) return
        if (!flushing.compareAndSet(false, true)) {
            // 正在收尾（暂停/断网）时又来了恢复/重连：等这一轮 finally 再补一次
            flushAgain.set(true)
            return
        }
        viewModelScope.launch {
            uploadAbort.set(false)
            HLog.i("队列", "开始处理上传队列：${outbox.size} 项")
            val token = CancelToken()
            uploadToken = token
            var fileTotal = 0
            var fileOk = 0
            var fileFailed = 0
            var msgOk = 0
            var msgFailed = 0
            var offline = false
            var cancelled = false
            var paused = false
            val reasons = mutableListOf<String>()
            try {
                var passes = 0
                while (online && passes < 10 && !uploadAbort.get() && !token.cancelled) {
                    val snapshot = outbox.toList()
                    if (snapshot.isEmpty()) break
                    passes++
                    fileTotal = maxOf(fileTotal, snapshot.count { it.kind == "file" })
                    // 消息先走；文件单独并发处理。
                    var stop = false
                    for (item in snapshot) {
                        if (item.kind == "file") continue
                        if (!online || uploadAbort.get() || token.cancelled) {
                            cancelled = true
                            stop = true
                            break
                        }
                        // 用户明确暂停的任务不自动开工；resumeUploads 会把状态改回「等待连接」
                        if (item.status == "已暂停") continue
                        when (item.kind) {
                            "text" -> {
                                try {
                                    api.sendText(item.text)
                                    removePlan(item.id)
                                    msgOk++
                                    refreshMessages()
                                } catch (e: Exception) {
                                    if (isNetworkError(e)) {
                                        markOffline()
                                        updatePlan(item.id) { it.copy(status = "等待连接") }
                                        offline = true
                                        stop = true
                                        break
                                    } else {
                                        removePlan(item.id)
                                        msgFailed++
                                        reasons.add("消息发送失败：${e.message}")
                                    }
                                }
                            }
                        }
                    }
                    if (stop || offline || cancelled || paused) break
                    // 文件上传：3 个并发（受限的 HTTP/1.1 连接池 + 每个 8 MiB 分块续传）。
                    // 小文件多时吞吐明显比逐个传快；大文件也不会把手机 IO 打满。
                    val fileItems = snapshot.filter { it.kind == "file" && it.status != "已暂停" }
                    if (fileItems.isNotEmpty()) {
                        val results = runFileWorkers(fileItems, token)
                        for ((item, result) in results) {
                            when (result) {
                                UploadResult.Ok -> {
                                    removePlan(item.id)
                                    fileOk++
                                }
                                UploadResult.Cancelled -> {
                                    removePlan(item.id)
                                    cancelled = true
                                }
                                UploadResult.Paused -> paused = true
                                UploadResult.Offline -> {
                                    markOffline()
                                    updatePlan(item.id) { it.copy(status = "等待连接") }
                                    offline = true
                                }
                                is UploadResult.Failed -> {
                                    removePlan(item.id)
                                    fileFailed++
                                    reasons.add(result.reason)
                                }
                            }
                        }
                    }
                    if (offline || cancelled || paused) break
                }
                if (fileOk + msgOk > 0) {
                    refreshMessages()
                    // 整批只刷一次文件列表：不再每个文件 post { fsTick++ }
                    post { fsTick++ }
                }
                if (offline) {
                    reasons.add("服务端连接中断，剩余任务已保留")
                }
            } finally {
                flushing.set(false)
                if (uploadToken === token) uploadToken = null
                uploadAbort.set(false)
                if (flushAgain.getAndSet(false) && !uploadPaused) {
                    flushOutbox()
                }
                val remainingFiles = outbox.count { it.kind == "file" }
                val remainingAll = outbox.size
                if (paused) {
                    notice = "上传已暂停：任务和断点已保留，点「继续」可接着传"
                } else if (cancelled) {
                    notice = "已取消上传：已清理未完成的部分；未发送的任务仍保留在计划任务里"
                } else if (fileFailed > 0 || (remainingFiles > 0 && offline)) {
                    uploadSummary(fileTotal, fileOk, fileFailed, remainingFiles, reasons)
                } else if (msgFailed > 0 || (remainingAll > 0 && offline)) {
                    uploadSummaryMsg(msgOk, msgFailed, remainingAll, reasons)
                }
            }
        }
    }

    /**
     * 文件上传工作池：最多 3 个文件同时传（受 [uploadSem] 限制）。
     *
     * 为什么不是「全串行」：几百个小文件逐个传，每次请求的头/回执/建目录占了大部分时间；
     * 3 个并发在局域网里差不多能快 2~3 倍，又不会像 10 个并发那样把手机存储和 WiFi
     * 打满、让单个大文件的进度条几乎不动。任一文件断线/取消就停掉整池，剩余任务保留。
     */
    private suspend fun runFileWorkers(
        items: List<PlanItem>,
        token: CancelToken,
    ): List<Pair<PlanItem, UploadResult>> {
        val results = java.util.Collections.synchronizedList(
            ArrayList<Pair<PlanItem, UploadResult>>(items.size)
        )
        val sizes = items.map { it.total }
        val total = sizes.sum()
        val largest = sizes.maxOrNull() ?: 0L
        val budget = transferConnections(items.size, total, largest)
        val weights = fileWeights(sizes, budget)
        val weightById = items.indices.associate { items[it].id to weights[it] }
        HLog.i("队列", "上传并发 $budget 路（${items.size} 个文件，${total} 字节）")
        val net = Semaphore(budget.coerceAtLeast(1))
        val stop = AtomicBoolean(false)
        coroutineScope {
            val q = Channel<PlanItem>(Channel.UNLIMITED)
            // 大文件先开工，避免被一堆小文件挤在后面
            items.sortedByDescending { it.total }.forEach { q.trySend(it) }
            q.close()
            val workers = minOf(items.size, budget.coerceAtLeast(1))
            repeat(workers) {
                launch(Dispatchers.IO) {
                    for (item in q) {
                        if (stop.get() || !online || uploadAbort.get() || token.cancelled) break
                        if (item.status == "已暂停") continue
                        val w = weightById[item.id]?.coerceIn(1, budget) ?: 1
                        net.acquireN(w)
                        val r = try {
                            try {
                                processFile(item, token, segments = w)
                            } catch (e: kotlinx.coroutines.CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                UploadResult.Failed(classifyUploadError(e, item))
                            }
                        } finally {
                            net.releaseN(w)
                        }
                        synchronized(results) { results.add(item to r) }
                        if (r is UploadResult.Offline || r is UploadResult.Cancelled || r is UploadResult.Paused) {
                            stop.set(true)
                        }
                    }
                }
            }
        }
        return synchronized(results) { results.toList() }
    }


    private fun uploadSummary(
        total: Int,
        ok: Int,
        failed: Int,
        remaining: Int,
        reasons: List<String>,
    ) {
        val sb = StringBuilder("本次上传 $total 个文件：成功 $ok 个")
        if (failed > 0) sb.append("，失败 $failed 个")
        if (remaining > 0) sb.append("，剩余 $remaining 个等待上传")
        if (reasons.isNotEmpty()) {
            sb.append("。失败原因：")
            sb.append(reasons.distinct().joinToString("；"))
        }
        val msg = sb.toString()
        HLog.i("队列", msg)
        lastUploadError = msg
        notice = msg
    }

    private fun uploadSummaryMsg(ok: Int, failed: Int, remaining: Int, reasons: List<String>) {
        val sb = StringBuilder("本次发送：成功 $ok 条")
        if (failed > 0) sb.append("，失败 $failed 条")
        if (remaining > 0) sb.append("，剩余 $remaining 条等待发送")
        if (reasons.isNotEmpty()) {
            sb.append("。失败原因：")
            sb.append(reasons.distinct().joinToString("；"))
        }
        val msg = sb.toString()
        HLog.i("队列", msg)
        lastUploadError = msg
        notice = msg
    }

    private sealed class UploadResult {
        object Ok : UploadResult()
        object Offline : UploadResult()

        /** 用户主动取消：不算失败，删除当前任务的半成品后停止本轮上传 */
        object Cancelled : UploadResult()

        /** 用户暂停：任务、本地缓存、服务端临时包全部保留 */
        object Paused : UploadResult()

        /** 压缩包要密码，等用户输入后再重试 */
        class Failed(val reason: String) : UploadResult()
    }

    private suspend fun processFile(
        item: PlanItem,
        token: CancelToken,
        segments: Int = 1,
    ): UploadResult {
        updatePlan(item.id) { it.copy(status = "上传中", done = 0, total = 0) }
        HLog.i("上传", "开始上传：${item.name}（${item.path}），分片 $segments")
        token.check()
        val ctx = getApplication<Application>()
        val uri = Uri.parse(item.uri)
        // 本地文件/相册文件优先边读边传：不再把整个大文件先复制进 cacheDir。
        // 大文件上传前那段「看起来卡住」的前摇，主要就是这次全量复制 + 再读一遍。
        val knownSize = item.total.takeIf { it > 0 } ?: queryOpenableSize(uri)
        val streamSource = knownSize?.takeIf { it > 0 }?.let { size ->
            runCatching { ContentUriUploadSource(ctx.contentResolver, uri, size) }
                .getOrNull()
                ?.takeIf { it.isSeekable() }
        }
        val tmp = if (streamSource == null) File(ctx.cacheDir, "up_${item.id}.tmp") else null
        var session = item.session
        return try {
            val source: UploadSource
            if (streamSource != null) {
                updatePlan(item.id) { it.copy(total = streamSource.length) }
                source = streamSource
            } else {
                val cached = tmp ?: throw IllegalStateException("无法准备上传缓存")
                withContext(Dispatchers.IO) {
                    copyUriToCache(uri, cached, knownSize, token) { done, total ->
                        updatePlanProgress(item.id, done, total)
                    }
                }
                token.check()
                if (!cached.exists() || cached.length() == 0L) {
                    throw SourceGoneException("读取所选文件失败（0 字节）")
                }
                updatePlan(item.id) { it.copy(total = cached.length()) }
                source = FileUploadSource(cached)
            }
            // 先确保服务端目标目录存在，修掉「提示找不到目标目录」的老问题
            ensureRemoteDir(item.dir)
            token.check()
            // 记录目标是否原本就存在：取消时只有本次新建的最终文件才删，避免误删同名旧文件
            uploadDestExisted[item.id] = runCatching { api.stat(item.path) }.isSuccess
            uploadSem.acquire()
            val receipt = try {
                val useParts = segments > 1 && source.length >= SEG_MIN
                if (useParts) {
                    if (session.isEmpty()) {
                        session = newSession()
                        updatePlan(item.id) { it.copy(session = session) }
                    }
                    api.uploadParallel(
                        path = item.path,
                        source = source,
                        total = source.length,
                        session = session,
                        concurrency = segments,
                        token = token,
                        onProgress = { done, total ->
                            updatePlanProgress(item.id, done, total)
                        },
                    )
                } else {
                    api.upload(item.path, source, { done, total ->
                        updatePlanProgress(item.id, done, total)
                    }, token)
                }
            } finally {
                uploadSem.release()
            }
            // 同名冲突：服务端默认不覆盖，可能把文件另存了，告诉用户最后叫什么
            if (receipt.skipped) {
                notice = "同名文件已存在，已跳过：${item.name}"
            } else if (receipt.renamed) {
                notice = "同名文件已存在，已另存为「${receipt.path.substringAfterLast('/')}」"
            }
            token.check()
            uploadDestExisted.remove(item.id)
            tmp?.delete()
            HLog.i("上传", "上传完成：${receipt.path}（${receipt.size} B）")
            UploadResult.Ok
        } catch (e: PausedException) {
            // 暂停：临时文件/缓存源都留着，恢复后按服务端已有偏移续传。
            // 如果用户已经抢先点了「继续」，不要又把状态写回已暂停。
            updatePlan(item.id) { it.copy(status = if (uploadPaused) "已暂停" else "等待连接") }
            UploadResult.Paused
        } catch (e: CancelledException) {
            tmp?.delete()
            cleanupRemoteUpload(item, session)
            UploadResult.Cancelled
        } catch (e: SourceGoneException) {
            uploadDestExisted.remove(item.id)
            tmp?.delete()
            HLog.w("上传", "源文件已被删除或无法读取：${item.name}")
            UploadResult.Failed("源文件已被删除或无法读取：${item.name}")
        } catch (e: Exception) {
            tmp?.delete()
            if (token.cancelled) {
                cleanupRemoteUpload(item, session)
                return UploadResult.Cancelled
            }
            if (token.paused) {
                updatePlan(item.id) { it.copy(status = if (uploadPaused) "已暂停" else "等待连接") }
                return UploadResult.Paused
            }
            uploadDestExisted.remove(item.id)
            if (isNetworkError(e)) {
                HLog.w("上传", "上传中断（网络）：${item.name}", e)
                UploadResult.Offline
            } else {
                HLog.e("上传", "上传失败：${item.name}", e)
                UploadResult.Failed(classifyUploadError(e, item))
            }
        }
    }

    /**
     * 取消上传后清服务端临时文件；分片会话和单文件 `.hcupload` 都清。
     * 只有目标文件本来是本次新建时才连最终文件一起删。
     */
    private suspend fun cleanupRemoteUpload(item: PlanItem, session: String = item.session) {
        val known = uploadDestExisted.remove(item.id)
        // known == false 才说明目标原本不存在，可以安全删除最终文件；null = 还没开始传，不删
        val deleteFinal = known != null && !known
        runCatching { api.cancelUpload(item.path, deleteFinal) }
        if (session.isNotEmpty()) runCatching { api.partsCancel(session) }
    }

    private fun classifyUploadError(e: Exception, item: PlanItem): String = when {
        e is ChecksumException -> e.message ?: "上传校验失败：文件内容可能已损坏，请重试"
        e is ApiException -> when (e.code) {
            401 -> "令牌失效，请重新配对"
            403 -> "服务端不允许写入：${item.dir.ifEmpty { "共享根目录" }}"
            404 -> "目标目录不存在：${item.dir.ifEmpty { "共享根目录" }}"
            413 -> "文件过大：${item.name}"
            else -> "服务端返回错误 ${e.code}：${item.name}"
        }
        else -> "上传失败：${item.name}（${humanMsg(e)}）"
    }

    /** 读 OpenableColumns.SIZE；拿不到就退回文件描述符的 statSize（本地文件 provider 都有）。 */
    private fun queryOpenableSize(uri: Uri): Long? {
        var size: Long? = null
        runCatching {
            getApplication<Application>().contentResolver
                .query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { c ->
                    val i = c.getColumnIndex(OpenableColumns.SIZE)
                    if (i >= 0 && c.moveToFirst() && !c.isNull(i)) size = c.getLong(i)
                }
        }
        val first = size
        if (first != null && first > 0) return first
        return runCatching {
            getApplication<Application>().contentResolver
                .openFileDescriptor(uri, "r")?.use { it.statSize }
        }.getOrNull()?.takeIf { it > 0 }
    }

    /**
     * 少数不可 seek 的 provider（网盘/云相册）没法分块定位，只能先落到缓存再传。
     * 这里顺便把复制进度报给 UI，至少不会显示成「0% 卡死」。
     */
    private fun copyUriToCache(
        uri: Uri,
        tmp: File,
        knownTotal: Long? = null,
        token: CancelToken? = null,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ) {
        val res = getApplication<Application>().contentResolver
        val input = try {
            res.openInputStream(uri)
        } catch (e: Exception) {
            null
        } ?: throw SourceGoneException("无法读取所选文件：$uri")
        val total = knownTotal ?: queryOpenableSize(uri) ?: -1L
        input.use { ins ->
            FileOutputStream(tmp).use { outs ->
                val buf = ByteArray(256 * 1024)
                var done = 0L
                var lastTick = System.currentTimeMillis()
                while (true) {
                    token?.check()
                    val n = ins.read(buf)
                    if (n <= 0) break
                    outs.write(buf, 0, n)
                    done += n
                    val now = System.currentTimeMillis()
                    if (now - lastTick >= 400) {
                        lastTick = now
                        onProgress(done, total)
                    }
                }
                onProgress(done, total)
            }
        }
    }

    // ---------------------------------------------------------------- 上传（含断点续传）

    private fun filePlan(uri: Uri, dir: String, withSize: Boolean): PlanItem {
        try {
            getApplication<Application>().contentResolver.takePersistableUriPermission(
                uri,
                Intent.FLAG_GRANT_READ_URI_PERMISSION,
            )
        } catch (_: Exception) {
        }
        val name = queryName(uri) ?: "upload_${System.currentTimeMillis()}"
        val safe = safeFileName(name)
        val size = if (withSize) (queryOpenableSize(uri) ?: 0L) else 0L
        return PlanItem(
            id = nextId(),
            kind = "file",
            uri = uri.toString(),
            dir = safeRelDir(dir),
            name = safe,
            total = size,
            status = "等待连接",
        )
    }

    /**
     * 多选文件上传。
     *
     * v1.31 起不再按数量打包：每个文件单独入队、单独断点续传。
     * 这样 10 个还是 1000 个没有区别，混合文件夹也不会先压一个几百 MB 的 zip；
     * 网络切换时只有正在传的那一个文件需要续传，其它文件根本还没开始。
     */
    fun uploadUris(uris: List<Uri>, dir: String) {
        if (uris.isEmpty()) return
        val target = safeRelDir(dir)
        val plans = uris.map { filePlan(it, target, withSize = uris.size <= 64) }
        addPlans(plans)
        if (online) {
            notice = if (plans.size == 1) {
                "开始上传文件…"
            } else {
                "开始上传 ${plans.size} 个文件（逐个续传）…"
            }
            flushOutbox()
        } else {
            notice = if (plans.size == 1) {
                "服务端不在线：文件已加入待上传队列，连接后自动上传"
            } else {
                "服务端不在线：${plans.size} 个文件已加入待上传队列，连接后自动上传"
            }
        }
    }

    /**
     * 整文件夹上传：递归读 SAF 目录 -> 每个文件单独入队（目录结构原样保留）。
     *
     * 只枚举目录，然后逐文件上传；空文件夹也会在服务端建出来。
     */
    fun uploadFolder(treeUri: Uri, dir: String) {
        packToken?.cancel()
        val token = CancelToken()
        packToken = token
        viewModelScope.launch {
            val target = safeRelDir(dir)
            notice = "正在读取文件夹…"
            packTask = PackTask(title = "读取文件夹", stage = "读取中")
            val found = AtomicInteger(0)
            val scanTicker = launch {
                while (true) {
                    delay(1000)
                    if (token.cancelled) break
                    val n = found.get()
                    post {
                        if (!token.cancelled) {
                            packTask = packTask?.copy(stage = "读取中", done = n)
                        }
                    }
                }
            }
            try {
                val info = try {
                    withContext(Dispatchers.IO) { collectFolderInfo(treeUri, { found.set(it) }, token) }
                } finally {
                    scanTicker.cancel()
                }
                token.check()
                if (info == null) {
                    notice = null
                    packTask = null
                    val msg = "没有读取到文件夹：系统可能不允许读取该目录"
                    lastUploadError = msg
                    error = msg
                    return@launch
                }
                val rootDir = if (target.isEmpty()) info.rootName else "$target/${info.rootName}"
                // 空文件夹：至少把目录建出来，别让用户在电脑上找不到
                if (info.files.isEmpty()) {
                    withContext(Dispatchers.IO) {
                        runCatching { ensureRemoteDir(rootDir) }
                    }
                    notice = "文件夹是空的：已在服务端创建「$rootDir」"
                    packTask = null
                    return@launch
                }
                val plans = ArrayList<PlanItem>(info.files.size)
                for (f in info.files) {
                    token.check()
                    val parent = f.rel.substringBeforeLast('/', "")
                    val name = f.rel.substringAfterLast('/')
                    if (name.isEmpty()) continue
                    plans.add(
                        PlanItem(
                            id = nextId(),
                            kind = "file",
                            uri = f.uri.toString(),
                            dir = if (parent.isEmpty()) rootDir else "$rootDir/$parent",
                            name = name,
                            total = f.size,
                            status = "等待连接",
                        )
                    )
                }
                addPlans(plans)
                notice = "已加入上传队列：${plans.size} 个文件（逐文件断点续传）"
                lastUploadError = null
                packTask = null
                if (online) flushOutbox()
            } catch (e: CancelledException) {
                notice = "已取消读取文件夹，源文件未改动"
                packTask = null
            } catch (e: Exception) {
                notice = null
                packTask = null
                val msg = "读取文件夹失败：${humanMsg(e)}"
                lastUploadError = msg
                error = msg
            } finally {
                if (packToken === token) packToken = null
            }
        }
    }

    private data class FolderFile(
        val uri: Uri,
        val rel: String,
        val size: Long = 0,
        val mtime: Long = 0,
    )

    private data class FolderPick(val rootName: String, val files: List<FolderFile>)

    private fun collectFolderInfo(
        treeUri: Uri,
        onProgress: (Int) -> Unit = {},
        token: CancelToken? = null,
    ): FolderPick? {
        val ctx = getApplication<Application>()
        runCatching {
            ctx.contentResolver.takePersistableUriPermission(
                treeUri,
                Intent.FLAG_GRANT_READ_URI_PERMISSION,
            )
        }
        token?.check()
        val root = DocumentFile.fromTreeUri(ctx, treeUri) ?: return null
        val rootName = safeFileName(root.name ?: "文件夹_${System.currentTimeMillis()}")
        val out = mutableListOf<FolderFile>()

        // SAF 的 DocumentFile 每个属性（name/isDirectory/length）都可能是一次 ContentResolver
        // 查询；700 个文件光遍历就能卡好几秒。这里改成 DocumentsContract 批量查询：
        // 一次 cursor 拿一个目录的全部子项（名字、MIME、大小、mtime），不再逐文件问。
        val bulkOk = runCatching {
            val resolver = ctx.contentResolver
            val treeDocId = DocumentsContract.getTreeDocumentId(treeUri)
            val projection = arrayOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE,
                DocumentsContract.Document.COLUMN_SIZE,
                DocumentsContract.Document.COLUMN_LAST_MODIFIED,
            )
            fun walk(docId: String, rel: String, depth: Int) {
                token?.check()
                if (depth > 16) return
                val children = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, docId)
                val cursor = resolver.query(children, projection, null, null, null)
                    ?: throw IllegalStateException("provider 不支持批量查询")
                cursor.use { c ->
                    while (c.moveToNext()) {
                        token?.check()
                        val id = c.getString(0) ?: continue
                        val name = c.getString(1) ?: continue
                        val mime = c.getString(2) ?: ""
                        val size = if (c.isNull(3)) 0L else c.getLong(3)
                        val mtime = if (c.isNull(4)) 0L else c.getLong(4)
                        val safe = safeFileName(name)
                        val childRel = if (rel.isEmpty()) safe else "$rel/$safe"
                        if (mime == DocumentsContract.Document.MIME_TYPE_DIR) {
                            walk(id, childRel, depth + 1)
                        } else {
                            out.add(
                                FolderFile(
                                    uri = DocumentsContract.buildDocumentUriUsingTree(treeUri, id),
                                    rel = childRel,
                                    size = size.coerceAtLeast(0),
                                    mtime = mtime,
                                )
                            )
                            onProgress(out.size)
                        }
                    }
                }
            }
            walk(treeDocId, "", 0)
            true
        }.getOrDefault(false)

        if (!bulkOk) {
            // 少数 provider 不支持 buildChildDocumentsUri 的批量查询：退回原来的 DocumentFile 遍历
            out.clear()
            fun walkFd(d: DocumentFile, rel: String, depth: Int) {
                token?.check()
                if (depth > 16) return
                val kids = runCatching { d.listFiles() }.getOrNull() ?: return
                for (f in kids) {
                    token?.check()
                    val n = f.name ?: continue
                    val safe = safeFileName(n)
                    if (f.isDirectory) {
                        walkFd(f, if (rel.isEmpty()) safe else "$rel/$safe", depth + 1)
                    } else {
                        out.add(
                            FolderFile(
                                uri = f.uri,
                                rel = if (rel.isEmpty()) safe else "$rel/$safe",
                                size = runCatching { f.length() }.getOrDefault(0L),
                                mtime = runCatching { f.lastModified() }.getOrDefault(0L),
                            )
                        )
                        onProgress(out.size)
                    }
                }
            }
            walkFd(root, "", 0)
        }
        return FolderPick(rootName, out)
    }

    /** 确保服务端目标目录存在（逐级 mkdir）。目录已存在时服务端可能报 400/409，按存在处理。 */
    private suspend fun ensureRemoteDir(dir: String) {
        val d = safeRelDir(dir)
        if (d.isEmpty()) return
        var cur = ""
        for (part in d.split('/')) {
            cur = if (cur.isEmpty()) part else "$cur/$part"
            if (ensuredDirs.contains(cur)) continue
            try {
                api.mkdir(cur)
                ensuredDirs.add(cur)
            } catch (e: Exception) {
                if (isNetworkError(e)) throw e
                if (e is ApiException && (e.code == 409 || e.code == 400)) {
                    // 多半是目录已存在：继续，真有问题上传时会给出明确错误
                    ensuredDirs.add(cur)
                } else if (e is ApiException && (e.code == 401 || e.code == 403)) {
                    throw IOException("没有权限在服务端创建目录「$cur」，请检查共享目录权限")
                } else {
                    throw IOException("创建服务端目录「$cur」失败：${humanMsg(e)}")
                }
            }
        }
    }

    fun clearUploads() {
        outbox.removeAll {
            it.kind == "file" && (it.status == "失败" || it.status == "完成")
        }
        saveOutbox()
    }

    fun removePlanItem(id: Long) {
        removePlan(id)
        notice = "已移除计划任务"
    }

    // ---------------------------------------------------------------- 取消当前任务

    /** 取消下载/下载后解压：中断 HTTP，已下载的临时文件、已保存的中间 zip 一并清除。 */
    /** 暂停当前下载：保留 .part / 缓存包，恢复后 Range 续传。 */
    fun pauseDownload() {
        val d = download ?: return
        // 解压/保存阶段没有可续传的网络字节，不能暂停；「写入下载」可以暂停，
        // 网络部分已经下完，恢复后只重做复制那一步（不会重新下载文件）。
        if (d.state.startsWith("解压") || d.state.startsWith("保存")) {
            notice = "正在解压/保存，不能暂停；可以取消"
            return
        }
        val token = downloadToken
        if (token == null) {
            if (queuedDownloads.isNotEmpty()) notice = "排队任务会在当前任务结束后开始"
            return
        }
        downloadPaused = true
        token.pause()
        download = d.copy(state = "已暂停")
        dlState = "已暂停 ${d.name}（恢复后从断点继续）"
        notice = "已暂停下载：${d.name}"
    }

    /** 继续被暂停/等待网络的下载。 */
    fun resumeDownload() {
        val d = download ?: return
        downloadPaused = false
        downloadToken?.resume()
        download = d.copy(state = "恢复中")
        dlState = "正在恢复 ${d.name}…"
        notice = "继续下载：${d.name}"
    }

    fun cancelDownload() {
        val token = downloadToken
        val waiting = downloadWaiting.get()
        // 可能刚好在两个任务之间：没有活动 token，但队列里还有排队的
        if (token == null && waiting == 0 && queuedDownloads.isEmpty()) return
        downloadGen++ // 队列里等着的任务也一起作废
        downloadSeq++
        downloadPaused = false
        queuedDownloads.clear()
        token?.cancel()
        download = null
        busy = false
        dlState = ""
        notice = if (waiting > 0) {
            "已取消下载，队列中 $waiting 项也一并取消"
        } else {
            "已取消下载，正在清理未完成的部分…"
        }
    }

    /** 传输浮层的「取消全部」：下载（含排队）、上传/打包、本地解压一起停。 */
    fun cancelAllTransfers() {
        val pending = outbox.filter {
            it.kind == "file" &&
                (it.status == "已暂停" || it.status == "等待连接" || it.status == "等待上传")
        }
        val had = downloadToken != null || queuedDownloads.isNotEmpty() ||
            packTask != null || localTask != null || pending.isNotEmpty() ||
            outbox.any { it.status == "上传中" || it.status == "解压中" || it.status == "取消中" }
        cancelDownload()
        cancelUploads()
        if (localTask != null) cancelLocalTask()
        // 排队/暂停的上传不会被 cancelUploads 碰到，这里连本地缓存包和服务端暂存一起收掉
        pending.forEach { p -> removePlan(p.id) }
        if (had) notice = "已取消全部传输任务，源文件未删除"
    }

    /** 暂停上传：当前块收尾后停下；服务端临时包/本地 zip 都保留，恢复后按偏移续传。 */
    fun pauseUploads() {
        val active = outbox.filter {
            it.kind == "file" &&
                (it.status == "上传中" || it.status == "等待连接" || it.status == "等待上传")
        }
        if (uploadToken == null && active.isEmpty()) {
            if (packTask != null) notice = "正在打包，打包完成后可暂停上传"
            return
        }
        uploadPaused = true
        uploadToken?.pause()
        // 还没开始的「等待连接」也一起标成暂停；已传的断点服务端/本地都保留
        active.filter { it.status == "等待连接" || it.status == "等待上传" }.forEach { p ->
            updatePlan(p.id) { it.copy(status = "已暂停") }
        }
        notice = "已暂停上传，任务和断点都保留"
    }

    /** 继续暂停/等待网络的上传任务。 */
    fun resumeUploads() {
        uploadPaused = false
        uploadToken?.resume()
        // 把暂停标记改回等待，flushOutbox 才会重新取到这些任务
        outbox.forEach { p ->
            if (p.status == "已暂停") updatePlan(p.id) { it.copy(status = "等待连接") }
        }
        notice = "继续上传…"
        flushOutbox()
    }

    /** 单个上传任务取消：正在传的停本轮，排队/暂停的直接从计划里移除。 */
    fun cancelUploadTask(id: Long) {
        val p = outbox.firstOrNull { it.id == id } ?: return
        val running = p.status == "上传中" || p.status == "解压中" || p.status == "取消中"
        if (running) {
            cancelUploads()
            return
        }
        removePlan(id)
        notice = "已取消上传任务：${p.name}"
    }

    /** 取消上传（含上传前打包）：远端临时文件、本地缓存包都清理，源文件不动。 */
    fun cancelUploads() {
        uploadPaused = false
        val active = outbox.filter { it.status == "上传中" || it.status == "解压中" || it.status == "取消中" }
        val wasPacking = packTask != null
        if (active.isEmpty() && !wasPacking) return
        uploadAbortFlag(true)
        uploadToken?.cancel()
        packToken?.cancel()
        active.forEach { p ->
            updatePlan(p.id) { it.copy(status = "取消中") }
        }
        packTask = null
        notice = if (wasPacking && active.isEmpty()) {
            "已取消打包，正在清理临时文件…"
        } else {
            "正在取消上传并清理未完成的部分…"
        }
    }

    fun cancelPack() {
        // 打包和紧接着的上传是同一件事：如果刚好在交接点，两个令牌一起取消
        cancelUploads()
    }

    fun cancelLocalTask() {
        val t = localTask ?: return
        if (t.status == "整理文件") {
            notice = "正在把文件整理到目标目录，请稍候"
            return
        }
        if (t.status == "正在取消" || t.status == "正在清理") return
        localToken?.cancel()
        localTask = t.copy(status = "正在取消")
        notice = "正在取消，正在清理已完成的部分…"
    }

    private fun uploadAbortFlag(v: Boolean) = uploadAbort.set(v)

    // ---------------------------------------------------------------- 下载（含文件夹打包、断点续传）

    /** 网络断开/用户暂停时挂起当前下载，等网络回来或用户点继续再返回 true。 */
    private suspend fun waitDownloadResume(token: CancelToken, seq: Int): Boolean {
        var shown = ""
        while (!token.cancelled) {
            if (!downloadPaused && online) return true
            val state = if (downloadPaused) "已暂停" else "等待网络"
            if (state != shown) {
                shown = state
                val name = download?.name ?: ""
                main.post {
                    if (seq == downloadSeq && !token.cancelled) {
                        download = download?.copy(state = state)
                        dlState = if (state == "已暂停") {
                            "已暂停 $name（恢复后从断点继续）"
                        } else {
                            "网络已断开，$name 已暂停等待重连（断点保留）"
                        }
                    }
                }
            }
            delay(500)
        }
        return false
    }


    /**
     * 多选 / 文件夹下载：统一拉清单，逐文件断点续传，不再在服务端即时压 zip。
     */
    fun downloadMany(entries: List<Entry>) {
        if (entries.isEmpty()) return
        // 单个普通文件沿用单文件下载（断点续传 + 直写「下载」）
        if (entries.size == 1 && !entries[0].isDir) {
            download(entries[0].path, entries[0].name, isDir = false)
            return
        }
        // 文件夹 / 多选：只拉一份文件清单，逐文件续传下载。
        startManifestDownload(entries)
    }

    // ---------------------------------------------------------------- 电脑下发到手机
    // 注意：`pendingPush` 这个 Compose 状态声明在类顶部（init 之前），
    // 因为 init 里的 loadPushTasks() 会写它，声明在 init 之后会导致构造期 NPE 闪退。

    private fun pushMetaFrom(d: JSONObject?): PushJobMeta {
        val o = d ?: JSONObject()
        return PushJobMeta(
            id = o.optLong("id"),
            title = o.optString("title"),
            root = o.optString("root"),
            files = o.optInt("files"),
            dirs = o.optInt("dirs"),
            bytes = o.optLong("total_bytes"),
            created = o.optLong("created"),
            status = o.optString("status"),
            deviceName = o.optString("device_name"),
        )
    }

    /**
     * 把「允许电脑直接下发文件」同步给电脑端。
     *
     * 不发出去的后果：用户取消勾选后，电脑不知道，仍然直接下发 —— 这个开关就成了摆设。
     * 连上实时通道、以及用户改动勾选时各调一次；离线失败就静默跳过。
     */
    fun reportPushPref() {
        if (!online || !paired) return
        viewModelScope.launch {
            runCatching { api.pushPref(store.pushAutoAccept) }
                .onFailure { HLog.w("下发", "上报「允许直接下发」偏好失败", it) }
        }
    }

    /** 用户在设置页切换了「允许电脑直接发送文件」。 */
    fun updatePushAutoAccept(on: Boolean) {
        if (store.pushAutoAccept == on) return
        store.pushAutoAccept = on
        pushAutoAccept = on
        notice = if (on) {
            "电脑下发文件将直接开始下载"
        } else {
            "以后电脑下发文件时会先弹窗，点「接受」才下载"
        }
        reportPushPref()
    }

    /** 电脑请求下发、但这台手机关掉了「直接接收」：弹窗等用户表态。 */
    private fun askPushConsent(meta: PushJobMeta) {
        if (meta.id <= 0) return
        pushRequest = meta
        notice = "电脑想把「${meta.title}」发到这台手机，等你确认"
        HLog.i("下发", "电脑请求下发 #${meta.id}「${meta.title}」（${meta.files} 个文件），等待用户同意")
    }

    /** 用户点了「接受」：服务端把任务改成 sent，然后照常逐文件断点续传。 */
    fun acceptPushRequest() {
        val meta = pushRequest ?: return
        pushRequest = null
        viewModelScope.launch {
            runCatching { api.pushConsent(meta.id, true) }
                .onSuccess { job -> acceptPush(job ?: meta) }
                .onFailure {
                    HLog.w("下发", "同意接收任务 #${meta.id} 失败", it)
                    error = "同意接收失败：${humanMsg(it)}"
                }
        }
    }

    /** 用户点了「拒绝」：任务作废，电脑端会看到「手机拒绝接收」。 */
    fun rejectPushRequest(reason: String = "") {
        val meta = pushRequest ?: return
        pushRequest = null
        viewModelScope.launch {
            runCatching { api.pushConsent(meta.id, false, reason) }
                .onFailure { HLog.w("下发", "拒绝任务 #${meta.id} 失败", it) }
        }
        notice = "已拒绝电脑下发的「${meta.title}」"
    }

    private fun loadPushTasks() {
        runCatching {
            val arr = JSONArray(store.pushTasks)
            pushRecs.clear()
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val id = o.optLong("id", -1)
                if (id <= 0) continue
                val done = java.util.Collections.synchronizedSet(mutableSetOf<Int>())
                o.optJSONArray("done")?.let { a ->
                    for (k in 0 until a.length()) done.add(a.optInt(k, -1))
                }
                pushRecs.add(
                    PushTaskRec(
                        id = id,
                        title = o.optString("title", "文件"),
                        root = o.optString("root", ""),
                        files = o.optInt("files", 0),
                        bytes = o.optLong("bytes", 0),
                        done = done,
                    )
                )
            }
        }
        // 构造期就会走到这里（init → loadPushTasks）。字段声明已经挪到 init 之前，
        // 但这里再兜一层：万一以后有人把它挪回去，宁可角标不更新，也不能让 App 一启动就闪退。
        runCatching { pendingPush = pushRecs.size }
    }

    private fun savePushTasks() {
        val arr = JSONArray()
        synchronized(pushRecs) {
            for (r in pushRecs) {
                arr.put(
                    JSONObject()
                        .put("id", r.id)
                        .put("title", r.title)
                        .put("root", r.root)
                        .put("files", r.files)
                        .put("bytes", r.bytes)
                        .put("done", JSONArray(r.done.toList().sorted()))
                )
            }
        }
        store.pushTasks = arr.toString()
        val n = synchronized(pushRecs) { pushRecs.size }
        if (Looper.myLooper() == Looper.getMainLooper()) {
            pendingPush = n
        } else {
            main.post { pendingPush = n }
        }
    }

    /** 文件页「电脑下发的任务」卡片：取消当前正在下载的下发任务。 */
    fun cancelCurrentPush() {
        val id = currentPushId.takeIf { it > 0 }
            ?: synchronized(pushRecs) { pushRecs.firstOrNull()?.id }
            ?: return
        cancelPushTask(id)
    }

    /** 连上实时通道后：补拉当前任务 + 继续上次没下完的任务。 */
    private fun syncPushQueue() {
        if (!online || !paired) return
        viewModelScope.launch {
            runCatching { api.pushCurrent() }
                .onSuccess { (job, queued) ->
                    job?.let { it0 ->
                        main.post {
                            // 服务端说「等你同意」：先弹确认框，绝不偷偷开始下载。
                            if (it0.status == "pending_consent") askPushConsent(it0) else acceptPush(it0)
                        }
                    }
                    if (queued > 0) HLog.i("下发", "服务端还有 $queued 个任务排队")
                }
            // 上次没下完（App 被杀/断网）：服务端任务还在，直接续传
            main.post {
                for (r in pushRecs.toList()) startPushDownload(r.id)
            }
        }
    }

    /** 收到下发的任务：落记录、入队，等下载锁空闲后逐个文件续传。 */
    private fun acceptPush(meta: PushJobMeta) {
        if (meta.id <= 0) return
        if (pushRecs.none { it.id == meta.id }) {
            pushRecs.add(
                PushTaskRec(
                    id = meta.id,
                    title = meta.title.ifBlank { "文件" },
                    root = meta.root,
                    files = meta.files,
                    bytes = meta.bytes,
                )
            )
            savePushTasks()
            notice = "收到电脑下发的任务：${meta.title}（${meta.files} 个文件，逐文件续传）"
            HLog.i("下发", "收到任务 #${meta.id}「${meta.title}」：${meta.files} 个文件")
        }
        // 已经在跑/排队的不重复启动
        startPushDownload(meta.id)
    }

    /** 电脑端取消：如果正在下就停当前 token；记录一并删掉。 */
    fun cancelPushTask(id: Long, notifyServer: Boolean = true) {
        val rec = pushRecs.firstOrNull { it.id == id } ?: return
        if (currentPushId == id) {
            downloadToken?.cancel()
            notice = "已取消下发任务：${rec.title}"
        }
        synchronized(pushRecs) { pushRecs.removeAll { it.id == id } }
        savePushTasks()
        if (notifyServer) {
            viewModelScope.launch { runCatching { api.pushAck(id, "cancelled", "手机取消") } }
        }
    }

    private fun startPushDownload(id: Long) {
        val rec = synchronized(pushRecs) { pushRecs.firstOrNull { it.id == id } }
        if (rec == null) {
            pushActive.remove(id)
            return
        }
        if (!pushActive.add(id)) return
        val gen = downloadGen
        val queued = downloadLock.isLocked || downloadWaiting.get() > 0 || downloadRequested.get() > 0
        val taskId = ++nextDownloadTaskId
        downloadRequested.incrementAndGet()
        if (queued) {
            downloadWaiting.incrementAndGet()
            queuedDownloads.add(QueuedDownload(taskId, "下发：${rec.title}", rec.files))
            notice = "下发任务已排队：${rec.title}（当前下载完成后自动开始）"
        }
        viewModelScope.launch {
            var counted = queued
            try {
                downloadLock.withLock {
                    if (counted) {
                        counted = false
                        downloadWaiting.decrementAndGet()
                    }
                    queuedDownloads.removeAll { it.id == taskId }
                    if (gen != downloadGen) {
                        // 用户点了「取消全部」：任务作废，回执给服务端，别让它一直等
                        synchronized(pushRecs) { pushRecs.removeAll { it.id == id } }
                        savePushTasks()
                        runCatching { api.pushAck(id, "cancelled", "手机取消全部") }
                        return@withLock
                    }
                    // 排队期间电脑/手机已经把任务取消了：不要再开
                    if (synchronized(pushRecs) { pushRecs.none { it.id == id } }) {
                        runCatching { api.pushAck(id, "cancelled", "手机取消") }
                        return@withLock
                    }
                    val seq = ++downloadSeq
                    downloadToken?.cancel()
                    val token = CancelToken()
                    downloadToken = token
                    currentPushId = id
                    busy = true
                    runCatching { api.pushAck(id, "running") }
                    try {
                        runPushJob(rec, seq, token)
                    } catch (e: CancelledException) {
                        synchronized(pushRecs) { pushRecs.removeAll { it.id == id } }
                        savePushTasks()
                        runCatching { api.pushAck(id, "cancelled", "手机取消") }
                        if (seq == downloadSeq) {
                            download = null
                            dlState = ""
                        }
                        notice = "已取消下发任务：${rec.title}（未完成的部分保留断点，可重新下发）"
                    } catch (e: Exception) {
                        HLog.e("下发", "任务 #${id}「${rec.title}」失败", e)
                        synchronized(pushRecs) { pushRecs.removeAll { it.id == id } }
                        savePushTasks()
                        runCatching { api.pushAck(id, "failed", humanMsg(e), 0) }
                        if (seq == downloadSeq) {
                            download = DownloadItem("下发：${rec.title}", 0, 0, "失败")
                            error = "下发下载失败：${humanMsg(e)}"
                            hideDownloadLater(seq)
                        }
                        if (!BackgroundService.appForeground) {
                            runCatching {
                                HcNotifications.showPushDone(getApplication(), rec.title, 0, 1)
                            }
                        }
                    } finally {
                        if (downloadToken === token) downloadToken = null
                        busy = false
                        if (currentPushId == id) currentPushId = 0
                        dlState = ""
                    }
                }
            } finally {
                if (counted) {
                    counted = false
                    downloadWaiting.decrementAndGet()
                }
                downloadRequested.decrementAndGet()
                pushActive.remove(id)
            }
        }
    }

    /** 真正处理一条下发任务：拉清单 -> 逐文件续传 -> 回执。 */
    private suspend fun runPushJob(rec: PushTaskRec, seq: Int, token: CancelToken) {
        val sub = normDownloadDir(store.downloadSubdir)
        if (seq == downloadSeq) {
            download = DownloadItem("下发：${rec.title}", 0, rec.bytes, "读取清单")
            dlState = "正在读取下发清单：${rec.title}…"
        }
        // 清单分页拉：几万个文件也不会在一条 JSON 里爆内存
        val items = ArrayList<PushItemMeta>()
        var offset = 0
        while (true) {
            token.check()
            val page = try {
                api.pushItems(rec.id, offset, 500)
            } catch (e: Exception) {
                if (isNetworkError(e) || e is PausedException) {
                    if (isNetworkError(e)) markOffline()
                    if (!waitDownloadResume(token, seq)) token.check()
                    continue
                }
                throw e
            }
            if (page.items.isEmpty()) break
            items.addAll(page.items)
            val next = page.nextOffset ?: break
            offset = next
        }
        if (items.isEmpty()) {
            throw IOException("服务端清单为空（任务可能已被取消）")
        }
        val total = items.sumOf { if (it.isDir) 0L else it.size }
        val shownTotal = if (total > 0) total else rec.bytes
        if (seq == downloadSeq) download = DownloadItem("下发：${rec.title}", 0, shownTotal, "下载中")
        // 空目录先建出来；文件下载交给多连接调度器（大文件分段、小文件并发）。
        for ((idx, item) in items.withIndex()) {
            if (!item.isDir) continue
            ensureDownloadDir(jobRelDir(sub, rec.root, item.dest))
            if (!rec.done.contains(idx)) {
                rec.done.add(idx)
                savePushTasks()
            }
        }
        val fileIdx = items.indices.filter { !items[it].isDir }
        val fileItems = fileIdx.map { items[it] }
        val reasons = java.util.Collections.synchronizedList(ArrayList<String>())
        val largest = fileItems.maxOfOrNull { it.size } ?: 0L
        val budget = transferConnections(fileItems.size, total, largest)
        val lastAckMs = java.util.concurrent.atomic.AtomicLong(0)
        val (ok, failed) = try {
            downloadItemsParallel(
                items = fileItems,
                seq = seq,
                token = token,
                budget = budget,
                relDirOf = { jobRelDir(sub, rec.root, it.dest) },
                preDone = { i ->
                    val item = fileItems[i]
                    rec.done.contains(fileIdx[i]) ||
                        downloadedAlready(jobRelDir(sub, rec.root, item.dest), item.name, item.size)
                },
                onDone = { i ->
                    rec.done.add(fileIdx[i])
                    savePushTasks()
                },
                title = "下发：${rec.title}",
                totalBytes = shownTotal,
                onProgress = { done, t, cur, filesDone ->
                    main.post {
                        if (seq == downloadSeq && !token.cancelled) {
                            download = DownloadItem("下发：${rec.title}", done, t, cur)
                            dlState = cur
                        }
                    }
                    // 电脑端聊天框/设备页的进度条：约 1.5 秒回执一次，别把 WS/HTTP 刷爆。
                    val now = System.currentTimeMillis()
                    if (now - lastAckMs.get() >= 1500) {
                        lastAckMs.set(now)
                        viewModelScope.launch {
                            runCatching { api.pushAck(rec.id, "running", "", 0, filesDone, done) }
                        }
                    }
                },
                reasons = reasons,
            )
        } catch (e: CancelledException) {
            cleanupTaskParts(fileItems) { jobRelDir(sub, rec.root, it.dest) }
            throw e
        }
        if (token.cancelled) {
            cleanupTaskParts(fileItems) { jobRelDir(sub, rec.root, it.dest) }
            token.check()
        }
        // 完成：先给界面一个 100%，再回执让服务端发下一条任务
        if (seq == downloadSeq) {
            download = DownloadItem("下发：${rec.title}", shownTotal, shownTotal, "完成")
        }
        synchronized(pushRecs) { pushRecs.removeAll { it.id == rec.id } }
        savePushTasks()
        if (failed == 0) {
            notice = "下发完成：${rec.title}（$ok 个文件，$budget 路并发）"
            runCatching { api.pushAck(rec.id, "done") }
        } else {
            notice = "下发完成 $ok 个，失败 $failed 个：${reasons.take(3).joinToString("；")}"
            runCatching {
                api.pushAck(rec.id, "partial", reasons.take(5).joinToString("；"), failed)
            }
        }
        HLog.i("下发", "任务 #${rec.id}「${rec.title}」完成：$ok 个成功，$failed 个失败")
        // App 退到后台时，完成/失败也弹一条系统通知（前台有进度浮层 + 提示，不重复弹）。
        if (!BackgroundService.appForeground) {
            runCatching { HcNotifications.showPushDone(getApplication(), rec.title, ok, failed) }
                .onFailure { HLog.w("下发", "发下发完成通知失败：${it.message}") }
        }
    }

    /** 电脑下发任务的落盘相对目录（保留文件夹结构）。 */
    private fun jobRelDir(sub: String, root: String, dest: String): String {
        val parent = dest.replace('\\', '/').substringBeforeLast('/', "")
        // 服务端可能是 Linux，文件名里带 Windows 不接受的字符；落盘前逐段清洗
        val parentSafe = parent.split('/')
            .filter { it.isNotEmpty() && it != "." && it != ".." }
            .joinToString("/") { safeFileName(it) }
        val parts = listOf(sub, root, parentSafe).filter { it.isNotBlank() && it != "." }
        return normDownloadDir(parts.joinToString("/"))
    }

    /** 多选/文件夹下载的落盘相对目录。 */
    private fun manifestRelDir(sub: String, root: String, dest: String): String =
        jobRelDir(sub, root, dest)

    private fun ensureDownloadDir(relDir: String) {
        if (Build.VERSION.SDK_INT >= 30 && !Environment.isExternalStorageManager()) return
        runCatching {
            File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                normDownloadDir(relDir),
            ).mkdirs()
        }
    }

    /**
     * 断点恢复时先看目标文件是不是已经下完了：
     * 上次可能在「文件已落盘」和「记录已完成序号」之间被杀掉，直接跳过避免重复下载
     * （否则 directDownloadTarget 会另存一个「名字 (2)」）。
     */
    private fun downloadedAlready(relDir: String, name: String, size: Long): Boolean {
        val allowed = if (Build.VERSION.SDK_INT >= 30) {
            Environment.isExternalStorageManager()
        } else {
            getApplication<Application>().checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) ==
                PackageManager.PERMISSION_GRANTED
        }
        if (!allowed) return false
        return runCatching {
            val f = File(
                File(
                    Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                    normDownloadDir(relDir),
                ),
                safeFileName(name),
            )
            f.isFile && (size <= 0 || f.length() == size)
        }.getOrDefault(false)
    }

    /**
     * 下单个文件并保存到「下载」：
     * - 有「所有文件访问」：直接写 Downloads 里的隐藏 .hcpart，Range 续传，无边拷贝；
     * - 没有：先写 App 缓存 .part，下完再走 MediaStore 复制，网络中断时 .part 不删，下次续传。
     */
    // ---------------------------------------------------------------- 多连接自适应（v1.32）

    private fun isLanTransfer(): Boolean {
        val transport = currentTransportKey().substringBefore('#')
        if (transport == "cellular" || transport == "vpn") return false
        if (store.activeKind == "lan") return true
        val host = runCatching { java.net.URI(api.base).host }.getOrNull()
            ?: store.host
        if (isPrivateHost(host)) return true
        // DDNS 域名在局域网里经常被路由器回环到内网地址：后台解析过一次就按结果算，
        // 否则会一直按「外网 2 路」下载，千兆局域网也只能跑十几 MB/s。
        if (api.base == lanHintBase && host.isNotBlank()) return lanHintPrivate
        return false
    }

    /** 后台解析一次当前主机名，判断它实际是不是内网地址（不阻塞主线程）。 */
    private fun refreshLanHint() {
        val base = api.base
        if (base.isBlank()) return
        val host = runCatching { java.net.URI(base).host }.getOrNull() ?: return
        if (host.isBlank()) return
        if (isPrivateHost(host)) {
            lanHintBase = base
            lanHintPrivate = true
            return
        }
        viewModelScope.launch(Dispatchers.IO) {
            val priv = runCatching {
                java.net.InetAddress.getAllByName(host).any { isPrivateHost(it.hostAddress) }
            }.getOrDefault(false)
            lanHintBase = base
            lanHintPrivate = priv
        }
    }

    private fun isPrivateHost(raw: String?): Boolean {
        val h = (raw ?: "").lowercase().trim('[', ']')
        if (h.isEmpty()) return false
        if (h == "localhost" || h.endsWith(".local") || h == "::1" || h.startsWith("fe80:")) return true
        if (h.startsWith("fc") || h.startsWith("fd")) return true
        val p = h.split('.')
        if (p.size != 4) return false
        val a = p[0].toIntOrNull() ?: return false
        val b = p[1].toIntOrNull() ?: return false
        return a == 10 || a == 127 || (a == 192 && b == 168) ||
            (a == 172 && b in 16..31) || (a == 169 && b == 254)
    }

    /**
     * 自动连接数：
     * - 外网固定 2（上行带宽就那点，开 8 条只会互相抢）；
     * - 局域网按文件数量 4~8，总大小/最大文件再 +1~2；
     * - 真正用几条由权重分配决定，不是无脑拉满。
     */
    private fun transferConnections(fileCount: Int, totalBytes: Long, largest: Long): Int =
        adaptiveConnections(fileCount, totalBytes, largest, isLanTransfer())

    private fun fileWeights(sizes: List<Long>, connections: Int): IntArray =
        adaptiveWeights(sizes, connections, SEG_MIN)

    /**
     * 多连接分段下载：每条连接一个 Range，各自写同一个 `.hcseg.part` 的不同偏移。
     * 每段进度写进 `.hcseg.json`；断网/切 Wi-Fi/App 重启后按记录接着下。
     */
    private suspend fun segmentedDownload(
        urlPath: String,
        part: File,
        dest: File?,
        total: Long,
        connections: Int,
        token: CancelToken,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
        onPhase: ((String, Long, Long) -> Unit)? = null,
        verifyPath: String? = null,
        sink: OutputStream? = null,
    ): Long = withContext(Dispatchers.IO) {
        if (total <= 0) throw IOException("分段下载缺少文件大小")
        part.parentFile?.mkdirs()
        val sidecar = File(part.parentFile, part.name + ".json")
        // 布局只跟「第一次开始」时的连接数绑定；续传沿用 sidecar 里的旧布局，
        // 换网导致自动连接数变化也不能重新切段（否则拼出长度对、内容错的坏文件）。
        var layout = segLayoutFor(total, connections)
        var state = LongArray(layout.n)
        if (part.exists() && part.length() == total && sidecar.isFile) {
            val raw = runCatching { sidecar.readText() }.getOrNull()
            val stored = decodeSegLayout(raw, total)
            if (stored != null) {
                layout = stored
                state = decodeSegDone(raw, stored) ?: LongArray(stored.n)
            }
        }
        val n = layout.n
        val segStart = layout.starts()
        val segEnd = layout.ends()
        if (!part.exists() || part.length() != total) {
            RandomAccessFile(part, "rw").use { it.setLength(total) }
            state = LongArray(n)
        }
        val lock = Any()
        var lastPersist = 0L
        fun persist(force: Boolean = false) {
            synchronized(lock) {
                val now = System.currentTimeMillis()
                if (!force && now - lastPersist < 500) return
                lastPersist = now
                runCatching { sidecar.writeText(encodeSegSidecar(layout, state)) }
            }
        }
        val initial = state.sum()
        val overall = java.util.concurrent.atomic.AtomicLong(initial)
        val gate = UiThrottle()
        onProgress(initial, total)
        var wantSha: String? = null
        val lockSha = Any()
        // 段完成标记：写手（sink 模式）只读「已经下完」的段，边下边落盘，避免下完再等一遍全量复制。
        val segDone = java.util.concurrent.atomic.AtomicIntegerArray(n)
        val sinkHex = java.util.concurrent.atomic.AtomicReference<String?>(null)
        val copied = java.util.concurrent.atomic.AtomicLong(0)
        var lastSinkPhase = 0L
        try {
            coroutineScope {
                if (sink != null) {
                    launch(Dispatchers.IO) {
                        val md = MessageDigest.getInstance("SHA-256")
                        RandomAccessFile(part, "r").use { reader ->
                            val buf = ByteArray(256 * 1024)
                            for (i in 0 until n) {
                                while (segDone.get(i) == 0) {
                                    token.check()
                                    delay(50)
                                }
                                token.check()
                                reader.seek(segStart[i])
                                var left = layout.lens[i]
                                while (left > 0) {
                                    token.check()
                                    val k = reader.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
                                    if (k <= 0) throw IOException("分段缓存读取不完整：还缺 $left 字节")
                                    sink.write(buf, 0, k)
                                    md.update(buf, 0, k)
                                    left -= k
                                    val done = copied.addAndGet(k.toLong())
                                    val now = System.currentTimeMillis()
                                    if (onPhase != null && (now - lastSinkPhase >= 250 || done >= total)) {
                                        lastSinkPhase = now
                                        onPhase.invoke("写入下载", done, total)
                                    }
                                }
                            }
                        }
                        sinkHex.set(md.digest().joinToString("") { "%02x".format(it) })
                    }
                }
                for (i in 0 until n) {
                    launch(Dispatchers.IO) {
                        var pos = segStart[i] + state[i]
                        val end = segEnd[i]
                        var segTries = 0
                        val raf = RandomAccessFile(part, "rw")
                        try {
                            raf.seek(pos)
                            while (pos < end) {
                                token.check()
                                val sha = try {
                                    api.downloadRangeTo(
                                        urlPath, raf, pos, end, token,
                                    ) { delta ->
                                        pos += delta
                                        synchronized(lock) {
                                            state[i] = pos - segStart[i]
                                        }
                                        val now = overall.addAndGet(delta)
                                        if (gate.allow(now, total)) onProgress(now, total)
                                        persist(false)
                                    }
                                } catch (e: Exception) {
                                    if (e is CancelledException || e is PausedException) throw e
                                    segTries++
                                    if (!isNetworkError(e) || segTries > 30) throw e
                                    // 单条连接抖一下不用把整个文件重来：按已落盘的偏移重开这条 Range。
                                    delay(300L * minOf(segTries, 5))
                                    pos = segStart[i] + synchronized(lock) { state[i] }
                                    runCatching { raf.seek(pos) }
                                    continue
                                }
                                if (!sha.isNullOrEmpty()) {
                                    synchronized(lockSha) {
                                        if (wantSha == null) wantSha = sha
                                    }
                                }
                                persist(true)
                            }
                            if (pos >= end) segDone.set(i, 1)
                        } finally {
                            runCatching { raf.close() }
                            persist(true)
                        }
                    }
                }
            }
            token.check()
            val got = synchronized(lock) { state.sum() }
            if (got != total) throw IOException("分段下载不完整：$got/$total 字节")
            // 校验：响应头里通常有整文件 SHA；没有就问服务端现算。
            // sink 模式下摘要已经在按顺序写盘时算好了，不用再把整份文件读一遍。
            val want = wantSha ?: verifyPath?.let {
                runCatching { api.fileHash(it, token) }.getOrDefault("")
            }
            if (!want.isNullOrEmpty()) {
                onPhase?.invoke("校验中", 0, 0)
                val hash = sinkHex.get() ?: part.sha256Hex()
                if (!want.equals(hash, ignoreCase = true)) {
                    throw ChecksumException("下载校验失败：服务端 $want / 本地 $hash")
                }
            }
            if (sink != null) {
                sink.flush()
                part.delete()
                sidecar.delete()
                total
            } else {
                val target = dest ?: throw IOException("分段下载缺少目标文件")
                if (target.exists()) target.delete()
                if (!part.renameTo(target)) {
                    FileInputStream(part).use { ins ->
                        FileOutputStream(target).use { outs -> ins.copyTo(outs) }
                    }
                    part.delete()
                }
                sidecar.delete()
                target.length()
            }
        } catch (e: CancelledException) {
            runCatching { part.delete() }
            runCatching { sidecar.delete() }
            throw e
        } catch (e: ChecksumException) {
            runCatching { part.delete() }
            runCatching { sidecar.delete() }
            throw e
        } catch (e: Exception) {
            persist(true)
            throw e
        }
    }

    /** 分段下载要同时占「缓存半成品 + 下载里的 pending 文件」，空间不够就别分段：
     *  宁可单连接直接写进「下载」，也不要下到一半把手机缓存撑爆。 */
    private fun cacheHasRoom(bytes: Long): Boolean {
        if (bytes <= 0) return true
        return runCatching {
            getApplication<Application>().cacheDir.usableSpace > bytes + 256L * 1024 * 1024
        }.getOrDefault(true)
    }

    private suspend fun downloadOneToDownloads(
        remotePath: String,
        relDir: String,
        fileName: String,
        seq: Int,
        token: CancelToken,
        onBytes: (Long, Long) -> Unit,
        totalSize: Long = 0,
        connections: Int = 1,
        onPhase: ((String, Long, Long) -> Unit)? = null,
    ): SavedRef = withContext(Dispatchers.IO) {
        val ctx = getApplication<Application>()
        val direct = directDownloadTarget(relDir, fileName)
        if (direct != null) {
            if (connections > 1 && totalSize >= SEG_MIN) {
                val seg = File(direct.parentFile, ".${direct.name}.hcseg.part")
                segmentedDownload(
                    api.rawUrl(remotePath),
                    seg,
                    direct,
                    totalSize,
                    connections,
                    token,
                    onProgress = onBytes,
                    onPhase = onPhase,
                    verifyPath = remotePath,
                )
                scanDownloadedFile(direct)
                return@withContext SavedRef(
                    "下载/${normDownloadDir(relDir)}/${direct.name}",
                    file = direct,
                )
            }
            // 断点文件名故意不带本次任务的 seq：App 被杀掉/重启后同一个目标文件
            // 还能找到上次的 .hcpart 继续 Range 续传，而不是从头写。
            val part = File(direct.parentFile, ".${direct.name}.hcpush.hcpart")
            api.downloadResume(
                api.rawUrl(remotePath),
                direct,
                token,
                part,
                onProgress = onBytes,
                verifyPath = remotePath,
                onPhase = { p -> onPhase?.invoke(p, 0, 0) },
            )
            scanDownloadedFile(direct)
            return@withContext SavedRef("下载/${normDownloadDir(relDir)}/${direct.name}", file = direct)
        }
        val cache = File(
            ctx.cacheDir,
            // 缓存名带上源路径摘要：同一个任务里两个不同目录的同名文件
            // 不能共用 .part，否则会拼出一个两边内容混合的坏文件。
            // 同样不带 seq，进程重启后还能接着上次的 .part 续传。
            "push_${remotePath.digestTag()}_${safeFileName(fileName)}",
        )
        // 网络部分已经下完、只剩「复制进下载」这步被暂停/中断：直接续复制，别把整个文件重下一遍。
        if (cache.isFile && totalSize > 0 && cache.length() == totalSize) {
            val saved = copyToDownloadsWithProgress(cache, fileName, relDir, seq, token, onPhase)
            cache.delete()
            deleteCacheParts(cache)
            return@withContext saved
        }
        // 没有「所有文件访问」时：单片文件直接写进 MediaStore 的 pending 文件。
        // 以前是「先写 App 缓存、下完再整包复制进下载」，同一份字节写两遍；
        // 多文件时每个 worker 都被复制卡住，千兆局域网也只剩十几 MB/s。
        if (connections <= 1 || !cacheHasRoom(totalSize)) {
            val media = runCatching { openMediaTarget(relDir, fileName) }.getOrNull()
            if (media != null) {
                try {
                    api.downloadToStream(
                        api.rawUrl(remotePath),
                        media.out,
                        token,
                        onProgress = { done, total -> onBytes(done, if (total > 0) total else totalSize) },
                        verifyPath = remotePath,
                        onPhase = { p -> onPhase?.invoke(p, 0, 0) },
                    )
                    media.out.close()
                    commitMediaTarget(media)
                    return@withContext SavedRef(
                        "下载/${normDownloadDir(relDir)}/${safeFileName(fileName)}",
                        media.uri,
                    )
                } catch (e: CancelledException) {
                    abortMediaTarget(media)
                    throw e
                } catch (e: ChecksumException) {
                    abortMediaTarget(media)
                    throw e
                } catch (e: Exception) {
                    // 直写不能随机续传：网络抖动/暂停时删掉这条 pending 记录，
                    // 等恢复后改走缓存 + Range（这条文件从 0 开始，但任务不断）。
                    abortMediaTarget(media)
                    if (!token.cancelled && (token.paused || isNetworkError(e))) {
                        if (e !is PausedException) markOffline()
                        if (!waitDownloadResume(token, seq)) token.check()
                    } else {
                        throw e
                    }
                }
            }
        }
        try {
            if (connections > 1 && totalSize >= SEG_MIN && cacheHasRoom(totalSize)) {
                val media = runCatching { openMediaTarget(relDir, fileName) }.getOrNull()
                if (media != null) {
                    // 大文件：分段下到缓存，同时按段顺序写进「下载」pending 文件 ——
                    // 网络和落盘重叠，下完不用再等一遍全量复制；断网/暂停仍按段续传。
                    val seg = File(ctx.cacheDir, "push_${remotePath.digestTag()}_${safeFileName(fileName)}.hcseg.part")
                    try {
                        segmentedDownload(
                            api.rawUrl(remotePath),
                            seg,
                            null,
                            totalSize,
                            connections,
                            token,
                            onProgress = onBytes,
                            onPhase = onPhase,
                            verifyPath = remotePath,
                            sink = media.out,
                        )
                        media.out.close()
                        commitMediaTarget(media)
                    } catch (e: Exception) {
                        abortMediaTarget(media)
                        throw e
                    }
                    seg.delete()
                    return@withContext SavedRef(
                        "下载/${normDownloadDir(relDir)}/${safeFileName(fileName)}",
                        media.uri,
                    )
                }
                val seg = File(cache.parentFile, cache.name + ".hcseg.part")
                segmentedDownload(
                    api.rawUrl(remotePath),
                    seg,
                    cache,
                    totalSize,
                    connections,
                    token,
                    onProgress = onBytes,
                    onPhase = onPhase,
                    verifyPath = remotePath,
                )
                val saved = copyToDownloadsWithProgress(cache, fileName, relDir, seq, token, onPhase)
                cache.delete()
                deleteCacheParts(cache)
                return@withContext saved
            }
            val part = File(cache.parentFile, cache.name + ".part")
            // 注意：异常时**不删** cache/.part —— 下次 Range 从这里续传。
            api.downloadResume(
                api.rawUrl(remotePath),
                cache,
                token,
                part,
                onProgress = onBytes,
                verifyPath = remotePath,
                onPhase = { p -> onPhase?.invoke(p, 0, 0) },
            )
            val saved = copyToDownloadsWithProgress(cache, fileName, relDir, seq, token, onPhase)
            cache.delete()
            deleteCacheParts(cache)
            saved
        } catch (e: CancelledException) {
            // 用户手动取消：缓存/分段半成品直接清掉，不留续传数据。
            runCatching { cache.delete() }
            deleteCacheParts(cache)
            throw e
        }
    }

    /**
 * 多文件 / 单文件下载调度（v1.32）：
 * - 按文件大小分配权重，总连接数不超过 [budget]（外网 2，局域网 4~8）；
 * - 大文件拿到多条连接，内部再切 Range 分段；
 * - 小文件就是并发文件，数量多也不会把连接数拉爆。
 */
private suspend fun downloadItemsParallel(
        items: List<PushItemMeta>,
        seq: Int,
        token: CancelToken,
        budget: Int,
        relDirOf: (PushItemMeta) -> String,
        preDone: (Int) -> Boolean,
        onDone: (Int) -> Unit,
        title: String,
        totalBytes: Long,
        onProgress: (Long, Long, String, Long) -> Unit,
        reasons: MutableList<String>,
    ): Pair<Int, Int> {
        if (items.isEmpty()) return 0 to 0
        val sizes = items.map { it.size }
        val weights = fileWeights(sizes, budget)
        val completed = java.util.concurrent.atomic.AtomicLong(0)
        val inflight = Array(items.size) { java.util.concurrent.atomic.AtomicLong(0) }
        val okCount = java.util.concurrent.atomic.AtomicInteger(0)
        val failCount = java.util.concurrent.atomic.AtomicInteger(0)
        // completed 与 inflight 必须在同一把锁里更新：以前先把 inflight 清零、再给 completed 加，
        // 中间被读到就会「进度往回掉一整个文件」，看起来像进度条反复横跳。
        val progressLock = Any()
        val gate = UiThrottle()
        val gateLock = Any()
        val lastShown = java.util.concurrent.atomic.AtomicLong(0)
        // 每个文件当前的阶段（下载/写入下载）；只用于行内提示，不参与总进度，避免两套数字打架。
        val phases = java.util.Collections.synchronizedMap(HashMap<Int, String>())
        for (i in items.indices) {
            if (preDone(i)) {
                synchronized(progressLock) { completed.addAndGet(items[i].size) }
                okCount.incrementAndGet()
            }
        }
        fun snapshot(): Long = synchronized(progressLock) {
            (completed.get() + inflight.sumOf { it.get() }).coerceAtMost(totalBytes)
        }
        fun phaseLabel(label: String, done: Long, total: Long): String =
            if (total > 0) "$label ${(done * 100 / total).coerceIn(0, 100)}%" else label
        fun report() {
            // 暂停/取消后不再发进度：否则会把 waitDownloadResume 写上的「已暂停」盖回「下载中」，
            // 浮层按钮就从「继续」又变回「暂停」。
            if (token.cancelled || token.paused) return
            // 单文件失败重下 / 校验失败重试时字节会从 0 再来一遍：显示上只进不退，
            // 否则进度条会「往回掉一大截」，看起来像横跳。
            val done = maxOf(snapshot(), lastShown.get()).coerceAtMost(totalBytes)
            lastShown.set(done)
            synchronized(gateLock) {
                if (!gate.allow(done, totalBytes)) return
            }
            val active = synchronized(phases) { phases.values.toList() }
            val state = if (active.isEmpty()) {
                title
            } else {
                buildString {
                    append("下载中")
                    append(" · ")
                    append(active.take(2).joinToString("、"))
                    if (active.size > 2) append(" 等 ${active.size} 项")
                }
            }
            onProgress(done, totalBytes, state, (okCount.get() + failCount.get()).toLong())
        }
        report()
        val order = items.indices.sortedByDescending { sizes[it] }
        val net = Semaphore(budget.coerceAtLeast(1))
        coroutineScope {
            val q = Channel<Int>(Channel.UNLIMITED)
            order.forEach { q.trySend(it) }
            q.close()
            val workers = minOf(items.size, budget.coerceAtLeast(1))
            repeat(workers) {
                launch(Dispatchers.IO) {
                    for (idx in q) {
                        if (token.cancelled) break
                        if (preDone(idx)) continue
                        val item = items[idx]
                        val relDir = relDirOf(item)
                        val w = weights[idx].coerceIn(1, budget.coerceAtLeast(1))
                        net.acquireN(w)
                        try {
                            var attempt = 0
                            var hashRetry = false
                            while (true) {
                                try {
                                    token.check()
                                    phases[idx] = "下载 ${item.name}"
                                    report()
                                    downloadOneToDownloads(
                                        item.path,
                                        relDir,
                                        item.name,
                                        seq,
                                        token,
                                        onBytes = { d, t ->
                                            // total 为 0（服务端没给长度）时别把 d 截成 0
                                            inflight[idx].set(if (t > 0) d.coerceAtMost(t) else d)
                                            report()
                                        },
                                        totalSize = item.size,
                                        connections = w,
                                        onPhase = { label, done, total ->
                                            phases[idx] = phaseLabel(label, done, total)
                                            report()
                                        },
                                    )
                                    synchronized(progressLock) {
                                        inflight[idx].set(0)
                                        completed.addAndGet(item.size)
                                    }
                                    phases.remove(idx)
                                    okCount.incrementAndGet()
                                    onDone(idx)
                                    report()
                                    break
                                } catch (e: CancelledException) {
                                    throw e
                                } catch (e: PausedException) {
                                    if (!waitDownloadResume(token, seq)) token.check()
                                } catch (e: Exception) {
                                    if (token.cancelled) token.check()
                                    if (e is ApiException && e.code == 404) {
                                        synchronized(progressLock) {
                                            inflight[idx].set(0)
                                            completed.addAndGet(item.size)
                                        }
                                        failCount.incrementAndGet()
                                        synchronized(reasons) { reasons.add("${item.name}：服务端已不存在") }
                                        onDone(idx)
                                        break
                                    }
                                    if (isNetworkError(e) || token.paused) {
                                        if (isNetworkError(e)) markOffline()
                                        attempt++
                                        if (attempt > 60) throw e
                                        if (!waitDownloadResume(token, seq)) token.check()
                                    } else if (e is ChecksumException && !hashRetry) {
                                        // 续传拼出来的文件校验不过：缓存自己已经删掉，从头再下一遍
                                        // （只自动重试一次，避免服务端文件在变时无限重下）。
                                        hashRetry = true
                                        synchronized(progressLock) { inflight[idx].set(0) }
                                        HLog.w("下载", "${item.name} 校验失败，自动从头重下一次")
                                        report()
                                    } else {
                                        synchronized(progressLock) {
                                            inflight[idx].set(0)
                                            completed.addAndGet(item.size)
                                        }
                                        failCount.incrementAndGet()
                                        synchronized(reasons) {
                                            reasons.add("${item.name}：${humanMsg(e)}")
                                        }
                                        onDone(idx)
                                        break
                                    }
                                }
                            }
                        } finally {
                            phases.remove(idx)
                            net.releaseN(w)
                        }
                    }
                }
            }
        }
        return okCount.get() to failCount.get()
    }

    /**
     * 文件夹 / 多选下载（v1.31）：
     * 先 `POST /api/fs/manifest` 拿清单（服务端只扫目录，不压包），再逐文件下载。
     * 中途换网络时，正在下的那个文件用 `.part + Range` 续传，已完成的文件不会重下。
     */
    private fun startManifestDownload(entries: List<Entry>) {
        if (entries.isEmpty()) return
        val gen = downloadGen
        val queued = downloadLock.isLocked || downloadWaiting.get() > 0 || downloadRequested.get() > 0
        val taskId = ++nextDownloadTaskId
        downloadRequested.incrementAndGet()
        val singleDir = entries.size == 1 && entries[0].isDir
        val title = if (singleDir) entries[0].name else "批量下载 ${entries.size} 项"
        val root = if (singleDir) "" else "批量下载_${timestamp()}"
        if (queued) {
            downloadWaiting.incrementAndGet()
            queuedDownloads.add(QueuedDownload(taskId, title, entries.size))
            notice = "已加入下载队列：$title（当前任务完成后自动开始）"
        }
        viewModelScope.launch {
            var counted = queued
            try {
                downloadLock.withLock {
                    if (counted) {
                        counted = false
                        downloadWaiting.decrementAndGet()
                    }
                    queuedDownloads.removeAll { it.id == taskId }
                    if (gen != downloadGen) return@withLock
                    val seq = ++downloadSeq
                    downloadToken?.cancel()
                    val token = CancelToken()
                    downloadToken = token
                    busy = true
                    val sub = normDownloadDir(store.downloadSubdir)
                    download = DownloadItem(title, 0, 0, "准备下载")
                    dlState = "正在获取文件清单…"
                    val paths = entries.map { it.path }
                    var files: List<PushItemMeta> = emptyList()
                    val startedAt = System.currentTimeMillis()
                    try {
                        val page = fetchManifest(paths, token, seq)
                        files = page.items.filter { !it.isDir }
                        val dirs = page.items.filter { it.isDir }
                        if (files.isEmpty() && dirs.isEmpty()) {
                            throw IOException("服务端没有返回可下载的文件")
                        }
                        val total = files.sumOf { it.size }.let { if (it > 0) it else page.totalBytes }
                        if (seq == downloadSeq) download = DownloadItem(title, 0, total, "下载中")
                        val reasons = java.util.Collections.synchronizedList(ArrayList<String>())
                        val largest = files.maxOfOrNull { it.size } ?: 0L
                        val budget = transferConnections(files.size, total, largest)
                        val (ok, failed) = downloadItemsParallel(
                            items = files,
                            seq = seq,
                            token = token,
                            budget = budget,
                            relDirOf = { manifestRelDir(sub, root, it.dest) },
                            preDone = { false },
                            onDone = { },
                            title = title,
                            totalBytes = total,
                            onProgress = { done, t, cur, _ ->
                                main.post {
                                    if (seq == downloadSeq && !token.cancelled) {
                                        download = DownloadItem(title, done, t, cur)
                                        dlState = cur
                                    }
                                }
                            },
                            reasons = reasons,
                        )
                        // 空文件夹：有直写权限就把目录建出来
                        for (d in dirs) ensureDownloadDir(manifestRelDir(sub, root, d.dest))
                        if (token.cancelled) token.check()
                        if (seq == downloadSeq) {
                            download = DownloadItem(title, total, total, "完成")
                        }
                        notice = if (failed == 0) {
                            if (singleDir) "下载完成：${title}（${ok} 个文件）"
                            else "下载完成：$title（${ok} 个文件，$budget 路并发）"
                        } else {
                            "下载完成 $ok 个，失败 $failed 个：${reasons.take(3).joinToString("；")}"
                        }
                        HLog.i("下载", "清单下载完成：$title，$ok 个成功，$failed 个失败（并发 $budget）")
                        val secs = ((System.currentTimeMillis() - startedAt) / 1000.0).coerceAtLeast(0.001)
                        if (total > 0) {
                            HLog.i("下载", "本批 $title：${humanSize(total)} / ${"%.1f".format(secs)}s = ${"%.1f".format(total / secs / 1024 / 1024)} MB/s")
                        }
                        hideDownloadLater(seq)
                    } catch (e: CancelledException) {
                        // 手动取消 = 不要了：这批文件留下的缓存 / .part / 分段 sidecar 全清。
                        cleanupTaskParts(files) { manifestRelDir(sub, root, it.dest) }
                        if (seq == downloadSeq) {
                            download = null
                            dlState = ""
                        }
                        notice = "已取消下载，未完成的缓存已清理"
                    } catch (e: Exception) {
                        HLog.e("下载", "清单下载失败：$title", e)
                        if (seq == downloadSeq) {
                            download = DownloadItem(title, 0, 0, "失败")
                            error = "下载失败：${humanMsg(e)}"
                            hideDownloadLater(seq)
                        }
                    } finally {
                        if (downloadToken === token) downloadToken = null
                        busy = false
                        if (seq == downloadSeq) dlState = ""
                    }
                }
            } finally {
                if (counted) {
                    counted = false
                    downloadWaiting.decrementAndGet()
                }
                downloadRequested.decrementAndGet()
            }
        }
    }

    /** 取清单；网络断了就原地等重连，不抛错、不从头开始。 */
    private suspend fun fetchManifest(
        paths: List<String>,
        token: CancelToken,
        seq: Int,
    ): ManifestPage {
        var attempt = 0
        while (true) {
            token.check()
            try {
                return api.manifest(paths)
            } catch (e: Exception) {
                if (e is CancelledException) throw e
                if (isNetworkError(e) || e is PausedException) {
                    if (isNetworkError(e)) markOffline()
                    attempt++
                    if (attempt > 60) throw e
                    if (!waitDownloadResume(token, seq)) token.check()
                } else {
                    throw e
                }
            }
        }
    }

    fun download(path: String, name: String, isDir: Boolean = false) {
        // 文件夹下载：走清单 + 逐文件续传，不再在服务端即时压 zip。
        if (isDir) {
            startManifestDownload(listOf(Entry(name = name, path = path, isDir = true)))
            return
        }
        val gen = downloadGen
        val queued = downloadLock.isLocked || downloadWaiting.get() > 0 || downloadRequested.get() > 0
        val taskId = ++nextDownloadTaskId
        downloadRequested.incrementAndGet()
        if (queued) {
            downloadWaiting.incrementAndGet()
            queuedDownloads.add(QueuedDownload(taskId, name))
            notice = "已加入下载队列：$name（当前任务完成后自动开始）"
        }
        viewModelScope.launch {
            var counted = queued
            try {
                downloadLock.withLock {
                    if (counted) {
                        counted = false
                        downloadWaiting.decrementAndGet()
                    }
                    queuedDownloads.removeAll { it.id == taskId }
                    if (gen != downloadGen) return@withLock
            val seq = ++downloadSeq
            downloadToken?.cancel()
            val token = CancelToken()
            downloadToken = token
            busy = true
            val sub = normDownloadDir(store.downloadSubdir)
            val safeName = safeFileName(name)
            val fileName = if (isDir) "$safeName.zip" else safeName
            HLog.i("下载", "开始下载：${if (isDir) "[文件夹] " else ""}$path")
            val ctx = getApplication<Application>()
            val urlPath = if (isDir) {
                "/api/fs/zip?path=${enc(path)}"
            } else {
                "/api/fs/raw?path=${enc(path)}"
            }
            // 单文件尽量「一次写成」，别让 3 GB 下完再抄一遍：
            // 1) 有「所有文件访问」→ 直接写「下载」里的真实路径；
            // 2) 没有 → 先建 MediaStore 的 pending 记录，字节直接写进最终文件；
            // 3) 都不行 / 直写失败 → 退回「缓存 .part → 复制进下载」那条可续传的老路。
            val direct = if (isDir) null else withContext(Dispatchers.IO) {
                directDownloadTarget(sub, fileName)
            }
            // 大文件先量一下大小：够大就开 2~8 条 Range 连接，单 TCP 跑不满千兆。
            val sizeHint = if (!isDir) {
                withContext(Dispatchers.IO) { runCatching { api.stat(path).size }.getOrDefault(0) }
            } else 0L
            val segConn = if (!isDir && sizeHint >= SEG_MIN && (direct != null || cacheHasRoom(sizeHint))) {
                transferConnections(1, sizeHint, sizeHint)
            } else 1
            var media = if (direct != null || isDir) null else withContext(Dispatchers.IO) {
                runCatching { openMediaTarget(sub, fileName) }.getOrNull()
            }
            val cacheTmp = File(ctx.cacheDir, "dl_${seq}_$fileName")
            // 直写时用带序号的隐藏临时名，避免和目录里同名的 .part 撞车。
            val directPart = direct?.let { File(it.parentFile, ".${it.name}.$seq.hcpart") }
            var savedPath: SavedRef? = null
            download = DownloadItem(fileName, 0, 0, "准备下载")
            notice = "开始下载：$fileName"
            dlState = "准备下载 $fileName…"
            val firstByte = AtomicBoolean(false)
            /** 「写入下载」阶段一旦开始，网络进度回调就不要再把状态改回「下载中」（两个来源会闪） */
            val writing = AtomicBoolean(false)
            val progressGate = UiThrottle()
            val shownBytes = java.util.concurrent.atomic.AtomicLong(0)
            val onBytes: (Long, Long) -> Unit = { done, total ->
                if (seq == downloadSeq) {
                    firstByte.set(true)
                    if (progressGate.allow(done, total)) main.post {
                        if (seq != downloadSeq || token.cancelled) return@post
                        // 失败重下时字节会从 0 再来：显示上只进不退
                        val shown = maxOf(done, shownBytes.get()).let {
                            if (total > 0) it.coerceAtMost(total) else it
                        }
                        shownBytes.set(shown)
                        download = DownloadItem(
                            fileName,
                            shown,
                            if (total > 0) total else 0,
                            if (writing.get() && download?.state?.startsWith("写入") == true) {
                                download?.state ?: "写入下载"
                            } else {
                                "下载中"
                            },
                        )
                        dlState = if (total > 0) {
                            "下载 $fileName ${done * 100 / total}%"
                        } else {
                            "下载 $fileName ${done / 1024 / 1024}MB"
                        }
                    }
                }
            }
            // 网络字节读完、摘要核对/服务端现算、以及「边下边落盘」的写入进度：
            // 统一走这个回调，界面只由一个写入者更新，不再「下载中 / 写入下载」来回跳。
            val phaseGate = UiThrottle(250)
            val onPhase: (String, Long, Long) -> Unit = { label, pd, pt ->
                if (label == "校验中" || phaseGate.allow(pd, pt)) main.post {
                    if (seq == downloadSeq && !token.cancelled) {
                        // 只改行内阶段文字，不动总进度：分段下载时「网络」和「写盘」是并发的，
                        // 两个数字抢同一个下载条目就会来回横跳。
                        val text = if (pt > 0) "$label ${pd * 100 / pt}%" else label
                        if (label != "校验中") writing.set(true)
                        download = download?.copy(state = text)
                            ?: DownloadItem(fileName, 0, 0, text)
                        dlState = if (label == "校验中") {
                            "正在校验 $fileName 的 SHA-256…"
                        } else {
                            "正在$label「下载/$sub/$fileName」" +
                                if (pt > 0) " ${pd * 100 / pt}%" else ""
                        }
                    }
                }
            }
            val waiter = if (isDir) launch {
                var sec = 0
                while (true) {
                    delay(1000)
                    if (seq != downloadSeq || token.cancelled || firstByte.get()) break
                    sec++
                    post {
                        if (seq == downloadSeq && !token.cancelled && !firstByte.get()) {
                            download = DownloadItem(fileName, 0, 0, "服务端打包中 ${sec}s")
                            dlState = "服务端正在打包文件夹… 已等待 ${sec}s"
                        }
                    }
                }
            } else null
            var hashRetry = false
            try {
                if (segConn > 1 && !isDir && savedPath == null) {
                    // 分段下载自己就是可续传的：断网/暂停后等恢复，再按 sidecar 的段边界接着下，
                    // 不能把一次网络抖动直接升级成「下载失败：socket closed」。
                    var segTries = 0
                    while (savedPath == null) {
                        try {
                            token.check()
                            if (direct != null) {
                                val target = direct
                                val segPart = File(target.parentFile, ".${target.name}.hcseg.part")
                                withContext(Dispatchers.IO) {
                                    segmentedDownload(
                                        urlPath,
                                        segPart,
                                        target,
                                        sizeHint,
                                        segConn,
                                        token,
                                        onProgress = onBytes,
                                        onPhase = onPhase,
                                        verifyPath = path,
                                    )
                                    scanDownloadedFile(target)
                                }
                                savedPath = SavedRef("下载/$sub/${target.name}", file = target)
                            } else {
                                if (media == null) {
                                    media = withContext(Dispatchers.IO) {
                                        runCatching { openMediaTarget(sub, fileName) }.getOrNull()
                                    }
                                }
                                val mt = media
                                if (mt != null) {
                                    // 没有「所有文件访问」：分段写入缓存的同时，按段顺序写进
                                    // 「下载」pending 文件。网络和落盘重叠，下完不用再整包复制一遍。
                                    val segPart = File(ctx.cacheDir, "dl_${seq}_$fileName.hcseg.part")
                                    try {
                                        withContext(Dispatchers.IO) {
                                            segmentedDownload(
                                                urlPath,
                                                segPart,
                                                null,
                                                sizeHint,
                                                segConn,
                                                token,
                                                onProgress = onBytes,
                                                onPhase = onPhase,
                                                verifyPath = path,
                                                sink = mt.out,
                                            )
                                            mt.out.close()
                                            commitMediaTarget(mt)
                                        }
                                        savedPath = SavedRef("下载/$sub/$fileName", mt.uri)
                                    } catch (e: Exception) {
                                        runCatching { withContext(Dispatchers.IO) { abortMediaTarget(mt) } }
                                        media = null
                                        throw e
                                    }
                                } else {
                                    val segPart = File(ctx.cacheDir, "dl_${seq}_$fileName.hcseg.part")
                                    withContext(Dispatchers.IO) {
                                        segmentedDownload(
                                            urlPath,
                                            segPart,
                                            cacheTmp,
                                            sizeHint,
                                            segConn,
                                            token,
                                            onProgress = onBytes,
                                            onPhase = onPhase,
                                            verifyPath = path,
                                        )
                                    }
                                    val saved = withContext(Dispatchers.IO) {
                                        copyToDownloadsWithProgress(cacheTmp, fileName, sub, seq, token, onPhase)
                                    }
                                    cacheTmp.delete()
                                    deleteCacheParts(cacheTmp)
                                    savedPath = saved
                                }
                            }
                        } catch (e: PausedException) {
                            if (!waitDownloadResume(token, seq)) token.check()
                        } catch (e: Exception) {
                            if (!token.cancelled && (token.paused || isNetworkError(e))) {
                                segTries++
                                if (segTries > 20) throw e
                                if (isNetworkError(e)) markOffline()
                                if (!waitDownloadResume(token, seq)) token.check()
                            } else if (e is ChecksumException && !hashRetry) {
                                // 分段缓存校验不过：segmentedDownload 已删掉半成品，从头再来一次
                                hashRetry = true
                                HLog.w("下载", "$fileName 校验失败，自动从头重下一次")
                            } else {
                                throw e
                            }
                        }
                    }
                }
                if (savedPath == null && media != null) {
                    val target = media!!
                    try {
                        withContext(Dispatchers.IO) {
                            api.downloadToStream(
                                urlPath,
                                target.out,
                                token,
                                onProgress = onBytes,
                                verifyPath = path,
                                onPhase = { p -> onPhase(p, 0, 0) },
                            )
                        }
                        withContext(Dispatchers.IO) {
                            target.out.close()
                            commitMediaTarget(target)
                        }
                        savedPath = SavedRef("下载/$sub/$fileName", target.uri)
                    } catch (e: Exception) {
                        runCatching { withContext(Dispatchers.IO) { abortMediaTarget(target) } }
                        media = null
                        // 取消 / 校验失败要如实报出去；其它（provider 不支持、网络中断）
                        // 退回可续传的缓存路径，别让用户白点一次。
                        if (token.cancelled || e is CancelledException || e is ChecksumException) throw e
                        if (e is PausedException || token.paused || isNetworkError(e)) {
                            if (!(e is PausedException)) markOffline()
                            if (!waitDownloadResume(token, seq)) token.check()
                            // MediaStore 直写没法随机续传；恢复后改走缓存 + Range 的稳路径
                            if (seq == downloadSeq) dlState = "恢复后改走缓存续传 $fileName…"
                        } else {
                            throw e
                        }
                    }
                }
                if (savedPath == null) {
                    val directDest = direct
                    // 关键：有直写目标时最终文件就是「下载」里的 direct，临时 .hcpart 只是
                    // 下载中的半成品。以前这里把 cacheTmp 当最终目标，下完一个字节都没进
                    // 「下载」，于是报「下载完成后文件为空」。
                    val downloadDest = directDest ?: cacheTmp
                    val downloadPart = if (directDest != null) directPart else null
                    var transientRetries = 0
                    while (true) {
                        try {
                            withContext(Dispatchers.IO) {
                                api.downloadResume(
                                    urlPath,
                                    downloadDest,
                                    token,
                                    downloadPart,
                                    onProgress = onBytes,
                                    verifyPath = if (isDir) null else path,
                                    onPhase = { p -> onPhase(p, 0, 0) },
                                )
                            }
                            break
                        } catch (e: PausedException) {
                            if (!waitDownloadResume(token, seq)) token.check()
                        } catch (e: Exception) {
                            if (!token.cancelled && (token.paused || isNetworkError(e))) {
                                transientRetries++
                                if (transientRetries > 4) throw e
                                if (isNetworkError(e)) markOffline()
                                if (!waitDownloadResume(token, seq)) token.check()
                            } else if (e is ChecksumException && !hashRetry) {
                                // 续传拼出来的文件校验不过：checkDownloaded 已删 .part，从头再下一次
                                hashRetry = true
                                HLog.w("下载", "$fileName 校验失败，自动从头重下一次")
                            } else {
                                throw e
                            }
                        }
                    }
                    if (downloadPaused && !waitDownloadResume(token, seq)) token.check()
                    savedPath = when {
                        directDest != null -> {
                            if (!directDest.isFile) {
                                throw IOException("下载完成后文件不存在：$fileName")
                            }
                            withContext(Dispatchers.IO) { scanDownloadedFile(directDest) }
                            SavedRef("下载/$sub/$fileName", file = directDest)
                        }
                        // 文件夹压缩包只是解压源，不往「下载」里另存一份；解压成功直接删缓存。
                        isDir -> null
                        else -> {
                            // 直写都不行时才会走到这里：缓存 → MediaStore 的那一遍全量复制。
                            // 以前只显示「保存中」没进度，几 GB 看着像卡死；现在按字节报。
                            // 复制中途暂停也要能接着来：缓存文件已经完整，恢复后只重做复制。
                            var copied: SavedRef? = null
                            while (copied == null) {
                                try {
                                    copied = copyToDownloadsWithProgress(
                                        cacheTmp, fileName, sub, seq, token, onPhase,
                                    )
                                } catch (e: PausedException) {
                                    if (!waitDownloadResume(token, seq)) token.check()
                                }
                            }
                            copied
                        }
                    }
                }
                if (isDir) {
                    // 文件夹：缓存 zip 直接当解压源。解压成功就删，绝不在「下载」里留压缩包。
                    withContext(Dispatchers.IO) { ensureZipFile(cacheTmp, fileName) }
                    if (seq == downloadSeq) {
                        download = DownloadItem(fileName, cacheTmp.length(), cacheTmp.length(), "解压中")
                        dlState = "正在解压 $fileName…"
                    }
                    extractToDownloads(seq, cacheTmp, sub, safeName, fileName, token)
                } else {
                    if (direct == null) {
                        cacheTmp.delete()
                        deleteCacheParts(cacheTmp)
                    }
                    val archive = isArchiveFileName(safeName)
                    val total = download?.total ?: 0L
                    download = DownloadItem(fileName, total, total, "完成", savedPath?.label ?: "")
                    notice = if (archive) {
                        "已保存压缩包：$fileName（原样保存，未自动解压）"
                    } else {
                        "下载完成：$fileName（${savedPath?.label}）"
                    }
                    HLog.i("下载", "下载完成：$fileName（${savedPath?.label ?: "本地"}）")
                    hideDownloadLater(seq)
                }
            } catch (e: Exception) {
                if (token.cancelled) {
                    HLog.i("下载", "已取消下载：$fileName")
                } else {
                    HLog.e("下载", "下载失败：$fileName", e)
                }
                runCatching { direct?.delete() }
                directPart?.let { runCatching { it.delete() } }
                cacheTmp.delete()
                deleteCacheParts(cacheTmp)
                savedPath?.let { deleteSavedRef(it) }
                if (token.cancelled) {
                    if (seq == downloadSeq) download = null
                    notice = "已取消下载，未完成的部分已清理"
                } else if (seq == downloadSeq) {
                    download = DownloadItem(fileName, 0, 0, "失败")
                    error = "下载失败：${humanMsg(e)}"
                    hideDownloadLater(seq)
                }
            } finally {
                waiter?.cancel()
                busy = false
                dlState = ""
                if (downloadToken === token) downloadToken = null
            }
                } // withLock
            } finally {
                if (counted) {
                    counted = false
                    downloadWaiting.decrementAndGet()
                }
                downloadRequested.decrementAndGet()
            }
        }
    }

    /** 把缓存里的 zip 解压并逐文件写入「下载」。
     *  成功 → **静默删除**缓存 zip（以及之前失败/等密码时临时保存的那份），
     *  失败 / 要密码 / 不支持的格式 → 才把 zip 保存到「下载」，留给用户重试。 */
    private suspend fun extractToDownloads(
        seq: Int,
        zip: File,
        sub: String,
        folder: String,
        displayName: String,
        token: CancelToken? = null,
    ) {
        val ctx = getApplication<Application>()
        val staging = File(ctx.cacheDir, "ex_${seq}_${System.currentTimeMillis()}")
        dropTree(staging)
        staging.mkdirs()
        // 有「所有文件访问」时直接解到「下载/<sub>/<folder>」的真实目录：
        // 省掉「缓存里解 3 GB → 再抄 3 GB 进 MediaStore」的第二遍写。
        val directDir = withContext(Dispatchers.IO) { directTreeTarget(sub, folder) }
        val dest = directDir ?: staging
        val extracting = AtomicBoolean(true)
        var lastBytes = 0L
        var savedZipPath: SavedRef? = null
        val ticker = viewModelScope.launch {
            var sec = 0
            while (true) {
                delay(1000)
                if (seq != downloadSeq || token?.cancelled == true || !extracting.get()) break
                sec++
                post {
                    if (seq == downloadSeq && token?.cancelled != true && extracting.get()) {
                        // 只补「已用 Ns」，字节数由解压回调负责，别互相覆盖
                        download = download?.copy(state = "解压中 ${sec}s")
                            ?: DownloadItem(displayName, lastBytes, 0, "解压中 ${sec}s", "")
                    }
                }
            }
        }
        try {
            token?.check()
            val result = withContext(Dispatchers.IO) {
                extractArchive(zip, dest, null, token) { files, bytes, total ->
                    lastBytes = bytes
                    main.post {
                        if (seq == downloadSeq && extracting.get()) {
                            download = DownloadItem(
                                displayName,
                                bytes,
                                total,
                                "解压中",
                                download?.savedPath ?: "",
                            )
                            dlState = "正在解压 $displayName：${humanSize(bytes)}" +
                                if (total > 0) " / ${humanSize(total)}" else ""
                        }
                    }
                }
            }
            token?.check()
            extracting.set(false)
            if (directDir != null) {
                // 直写目录：文件已经在最终位置，扫一次目录让相册/文件管理器看到即可
                withContext(Dispatchers.IO) { scanDownloadedTree(directDir) }
                dropTree(staging)
                dropArchive(zip, savedZipPath)
                savedZipPath = null
                if (seq == downloadSeq) {
                    download = DownloadItem(
                        displayName,
                        result.bytes,
                        result.bytes,
                        "完成",
                        "下载/$sub/$folder",
                    )
                    notice = "下载并解压完成：$displayName（${result.files} 个文件）"
                    lastUploadError = null
                    hideDownloadLater(seq)
                }
                return
            }
            if (seq == downloadSeq) {
                download = DownloadItem(displayName, 0, 0, "保存中", "下载/$sub/$folder")
                dlState = "正在写入「下载/$sub/$folder」…"
            }
            val fileTotal = withContext(Dispatchers.IO) {
                staging.walkTopDown().count { it.isFile }
            }
            val saveResult = withContext(Dispatchers.IO) {
                saveTreeToDownloads(staging, "$sub/$folder", token) { done ->
                    if (seq == downloadSeq) {
                        download = DownloadItem(
                            displayName,
                            0,
                            0,
                            "保存中 $done/$fileTotal 个文件",
                            "下载/$sub/$folder",
                        )
                    }
                }
            }
            token?.check()
            dropTree(staging)
            dropArchive(zip, savedZipPath)
            savedZipPath = null
            if (seq == downloadSeq) {
                download = DownloadItem(displayName, saveResult.count.toLong(), saveResult.count.toLong(), "完成", "下载/$sub/$folder")
                notice = "下载并解压完成：$displayName（${result.files} 个文件）"
                lastUploadError = null
                hideDownloadLater(seq)
            }
        } catch (e: CancelledException) {
            dropTree(staging)
            dropArchive(zip, savedZipPath)
            if (seq == downloadSeq) download = null
            notice = "已取消解压，下载的中间文件和解压出的部分已清理"
        } catch (e: ArchiveException.NeedsPassword) {
            // 只有要密码才需要把 zip 留一份到「下载」；输入密码后连它一起删。
            savedZipPath = keepArchive(zip, sub, displayName)
            pendingLocalPassword = PendingArchive(zip, staging, folder, "$sub/$folder", seq, savedZipPath)
            if (seq == downloadSeq) download = DownloadItem(displayName, 0, 0, "等密码", "下载/$sub/$folder")
            notice = if (savedZipPath != null) {
                "压缩包有密码：原 zip 已保存到「下载」，输入密码后自动解压"
            } else {
                "压缩包有密码：原 zip 留在缓存，输入密码后自动解压"
            }
        } catch (e: ArchiveException.WrongPassword) {
            savedZipPath = keepArchive(zip, sub, displayName)
            pendingLocalPassword = PendingArchive(zip, staging, folder, "$sub/$folder", seq, savedZipPath)
            if (seq == downloadSeq) download = DownloadItem(displayName, 0, 0, "等密码", "下载/$sub/$folder")
            error = "密码不对，请重新输入"
        } catch (e: ArchiveException.Unsupported) {
            dropTree(staging)
            savedZipPath = keepArchive(zip, sub, displayName)
            if (savedZipPath != null) {
                zip.delete()
                deleteCacheParts(zip)
                if (seq == downloadSeq) {
                    download = DownloadItem(displayName, 0, 0, "完成", "下载/$sub")
                    notice = "已保存压缩包（${e.message}），未自动解压"
                    hideDownloadLater(seq)
                }
            } else {
                // 连保存都失败：宁可把缓存包留下，也不能让它被顺手删掉
                if (seq == downloadSeq) {
                    download = DownloadItem(displayName, 0, 0, "完成")
                    notice = "已保留压缩包（${e.message}），未自动解压：${zip.absolutePath}"
                    hideDownloadLater(seq)
                }
            }
        } catch (e: ArchiveException) {
            dropTree(staging)
            savedZipPath = keepArchive(zip, sub, displayName)
            if (savedZipPath != null) {
                zip.delete()
                deleteCacheParts(zip)
                if (seq == downloadSeq) {
                    download = DownloadItem(displayName, 0, 0, "失败", "下载/$sub")
                    error = "${e.message}（原压缩包已保留）"
                    hideDownloadLater(seq)
                }
            } else if (seq == downloadSeq) {
                download = DownloadItem(displayName, 0, 0, "失败")
                error = "${e.message}（缓存压缩包仍保留：${zip.absolutePath}）"
                hideDownloadLater(seq)
            }
        } catch (e: Exception) {
            dropTree(staging)
            if (token?.cancelled == true) {
                dropArchive(zip, savedZipPath)
                if (seq == downloadSeq) download = null
                notice = "已取消解压，未完成的部分已清理"
            } else {
                savedZipPath = keepArchive(zip, sub, displayName)
                if (savedZipPath != null) {
                    zip.delete()
                    deleteCacheParts(zip)
                    if (seq == downloadSeq) {
                        download = DownloadItem(displayName, 0, 0, "失败", "下载/$sub")
                        error = "解压失败：${humanMsg(e)}（原压缩包已保留）"
                        hideDownloadLater(seq)
                    }
                } else if (seq == downloadSeq) {
                    download = DownloadItem(displayName, 0, 0, "失败")
                    error = "解压失败：${humanMsg(e)}（缓存压缩包仍保留：${zip.absolutePath}）"
                    hideDownloadLater(seq)
                }
            }
        } finally {
            extracting.set(false)
            ticker.cancel()
        }
    }

    /** 解压失败时才把原 zip 存进「下载」，保存失败返回 null（调用方保留缓存包）。 */
    private suspend fun keepArchive(zip: File, sub: String, displayName: String): SavedRef? =
        withContext(Dispatchers.IO) {
            runCatching { saveFileToDownloads(sub, displayName, zip) }.getOrNull()
        }

    /** 解压成功/取消后清掉 zip：缓存、.part、以及临时保存到「下载」的那份，全部静默删。 */
    private fun dropArchive(zip: File, saved: SavedRef?) {
        runCatching { zip.delete() }
        deleteCacheParts(zip)
        saved?.let { runCatching { deleteSavedRef(it) } }
    }

    /** 缓存 → 「下载」的整包复制兜底路径（直写和 MediaStore 都不行时）：按字节报进度。
     *  [onPhase] 非空时只把「写入下载」阶段回报给调用方（多文件下载由调度器统一显示，
     *  不能自己直接改 `download`，否则界面会在「下载中」和「写入下载」之间反复横跳）。 */
    private suspend fun copyToDownloadsWithProgress(
        src: File,
        name: String,
        sub: String,
        seq: Int,
        token: CancelToken,
        onPhase: ((String, Long, Long) -> Unit)? = null,
    ): SavedRef = withContext(Dispatchers.IO) {
        val total = src.length()
        var lastPost = 0L
        saveFileToDownloads(sub, name, src, token, totalBytes = total) { done, totalBytes ->
            val now = System.currentTimeMillis()
            if (now - lastPost >= 250 || done >= totalBytes) {
                lastPost = now
                if (onPhase != null) {
                    onPhase.invoke("写入下载", done, totalBytes)
                } else {
                    main.post {
                        if (seq == downloadSeq && !token.cancelled) {
                            download = DownloadItem(
                                name,
                                done,
                                if (totalBytes > 0) totalBytes else 0,
                                "写入下载",
                                "下载/$sub/$name",
                            )
                            dlState = "正在写入「下载/$sub/$name」${if (totalBytes > 0) " ${done * 100 / totalBytes}%" else ""}"
                        }
                    }
                }
            }
        }
    }

    /** 下载/解压失败或完成后的进度卡自动收起（与旧行为一致，5 秒）。 */
    private fun hideDownloadLater(seq: Int) {
        main.postDelayed({
            if (seq == downloadSeq) download = null
            if (seq == downloadSeq) dlState = ""
        }, 5000)
    }

    /** 用户输入本地解压密码：清掉半成品后整包重解，再逐文件写入「下载」。 */
    fun submitLocalPassword(pw: String) {
        val p = pendingLocalPassword ?: return
        if (pw.isEmpty()) {
            error = "密码不能为空"
            return
        }
        pendingLocalPassword = null
        viewModelScope.launch {
            downloadToken?.cancel()
            val token = CancelToken()
            downloadToken = token
            withContext(Dispatchers.IO) {
                p.destDir.deleteRecursively()
                p.destDir.mkdirs()
            }
            var saveResult: SaveResult? = null
            download = DownloadItem(p.folderName, 0, 0, "解压中", p.relDir)
            var ticker: Job? = null
            val extracting = AtomicBoolean(true)
            try {
                var lastBytes = 0L
                ticker = launch {
                    var sec = 0
                    while (true) {
                        delay(1000)
                        if (p.seq != downloadSeq || token.cancelled || !extracting.get()) break
                        sec++
                        post {
                            if (p.seq == downloadSeq && !token.cancelled && extracting.get()) {
                                download = download?.copy(state = "解压中 ${sec}s")
                                    ?: DownloadItem(p.folderName, lastBytes, 0, "解压中 ${sec}s", p.relDir)
                            }
                        }
                    }
                }
                val result = withContext(Dispatchers.IO) {
                    extractArchive(p.archive, p.destDir, pw, token) { _, bytes, total ->
                        lastBytes = bytes
                        main.post {
                            if (p.seq == downloadSeq && extracting.get()) {
                                download = DownloadItem(p.folderName, bytes, total, "解压中", p.relDir)
                                dlState = "正在解压 ${p.folderName}：${humanSize(bytes)}" +
                                    if (total > 0) " / ${humanSize(total)}" else ""
                            }
                        }
                    }
                }
                ticker?.cancel()
                token.check()
                saveResult = withContext(Dispatchers.IO) {
                    saveTreeToDownloads(p.destDir, p.relDir, token) { done ->
                        if (p.seq == downloadSeq) {
                            download = DownloadItem(p.folderName, 0, 0, "保存中 $done 个文件", p.relDir)
                        }
                    }
                }
                token.check()
                dropTree(p.destDir)
                // 密码输入成功、文件都落盘了：缓存 zip 和之前保存到「下载」的那份一起静默删掉
                dropArchive(p.archive, p.savedZipPath)
                if (p.seq == downloadSeq) {
                    download = DownloadItem(p.folderName, (saveResult?.count ?: 0).toLong(), (saveResult?.count ?: 0).toLong(), "完成", p.relDir)
                    notice = "解压完成：${result.files} 个文件（压缩包已自动清理）"
                    hideDownloadLater(p.seq)
                }
            } catch (e: CancelledException) {
                dropTree(p.destDir)
                saveResult?.saved?.forEach { deleteSavedRef(it) }
                // 取消：保存到「下载」的那份 zip 保留；保存失败时把缓存包也留下，别让用户两头空
                if (p.savedZipPath != null) {
                    runCatching { p.archive.delete() }
                    deleteCacheParts(p.archive)
                }
                if (p.seq == downloadSeq) download = null
                notice = if (p.savedZipPath != null) {
                    "已取消解压，已解压出的部分已清理（原压缩包保留）"
                } else {
                    "已取消解压，已解压出的部分已清理（压缩包留在缓存：${p.archive.absolutePath}）"
                }
            } catch (e: ArchiveException.WrongPassword) {
                pendingLocalPassword = p
                error = "密码不对，请重新输入"
            } catch (e: ArchiveException) {
                dropTree(p.destDir)
                saveResult?.saved?.forEach { deleteSavedRef(it) }
                // 解压失败：保存到「下载」的原包保留；缓存副本没必要再占地方
                if (p.savedZipPath != null) {
                    runCatching { p.archive.delete() }
                    deleteCacheParts(p.archive)
                }
                if (p.seq == downloadSeq) {
                    download = DownloadItem(p.folderName, 0, 0, "失败", "")
                    error = "${e.message}（原压缩包已保留）"
                    hideDownloadLater(p.seq)
                }
            } catch (e: Exception) {
                dropTree(p.destDir)
                saveResult?.saved?.forEach { deleteSavedRef(it) }
                if (p.savedZipPath != null) {
                    runCatching { p.archive.delete() }
                    deleteCacheParts(p.archive)
                }
                if (p.seq == downloadSeq) {
                    download = DownloadItem(p.folderName, 0, 0, "失败", "")
                    error = "解压失败：${humanMsg(e)}（原压缩包已保留）"
                    hideDownloadLater(p.seq)
                }
            } finally {
                extracting.set(false)
                ticker?.cancel()
                if (downloadToken === token) downloadToken = null
            }
        }
    }

    /** 取消解压密码：保留原压缩包，清理半成品。 */
    fun cancelLocalPassword() {
        val p = pendingLocalPassword ?: return
        pendingLocalPassword = null
        // 缓存半成品可能很多，别在 Main 线程上删；异步清掉即可
        viewModelScope.launch { dropTree(p.destDir) }
        // 用户选择保留 zip：保存成功就删缓存里的重备份；保存失败则缓存包必须留下
        if (p.savedZipPath != null) {
            runCatching { p.archive.delete() }
            deleteCacheParts(p.archive)
        }
        if (p.seq == downloadSeq) download = null
        notice = if (p.savedZipPath != null) {
            "已保留原压缩包，未解压"
        } else {
            "压缩包留在缓存，未解压：${p.archive.absolutePath}"
        }
    }

    // ---------------------------------------------------------------- 本地文件页：压缩 / 解压

    /** 本地目录变化后通知界面重读（删除、重命名、压缩、解压都走这里）。 */
    fun refreshLocal() {
        localFsTick++
    }

    fun clearLocalTask() {
        localTask = null
    }

    /**
     * 只有当前令牌对应的任务才能改进度。
     * 用户点了取消又立刻开了新任务时，旧任务收尾不能把新任务的进度卡清掉。
     */
    private fun setLocalTask(token: CancelToken, task: LocalTask?) {
        if (localToken === token) localTask = task
    }

    private fun editLocalTask(token: CancelToken, block: (LocalTask) -> LocalTask) {
        if (localToken === token) localTask = localTask?.let(block)
    }

    /**
     * 多文件删除放进统一「本地任务」进度里：以前 deleteRecursively() 在主线程
     * 之外一声不吭地跑，几百个文件时界面就是毫无反应。现在逐个删、逐个报数。
     */
    fun deleteLocalFiles(files: List<File>) {
        val list = files.filter { it.exists() }
        if (list.isEmpty()) {
            error = "没有可删除的文件"
            return
        }
        if (localTask?.status == "整理文件") {
            error = "正在把解压出来的文件整理到目标目录，请稍后再删"
            return
        }
        localToken?.cancel()
        val token = CancelToken()
        localToken = token
        viewModelScope.launch {
            localTask = LocalTask("删除 ${list.size} 项", "删除中", 0, list.size)
            var postedAt = 0L
            var lastDeleted = 0
            try {
                val stats = withContext(Dispatchers.IO) {
                    val stats = DeleteStats()
                    for ((index, file) in list.withIndex()) {
                        token.check()
                        deleteLocalTree(file, token, stats) { st ->
                            lastDeleted = st.deleted
                            val now = System.currentTimeMillis()
                            if (now - postedAt >= 100) {
                                postedAt = now
                                val done = index
                                val deleted = st.deleted
                                main.post {
                                    editLocalTask(token) {
                                        it.copy(
                                            status = "删除中",
                                            done = done,
                                            total = list.size,
                                            doneBytes = deleted.toLong(),
                                            detail = "已删除 $deleted 个文件",
                                        )
                                    }
                                }
                            }
                        }
                        val done = index + 1
                        val deleted = stats.deleted
                        main.post {
                            editLocalTask(token) {
                                it.copy(done = done, doneBytes = deleted.toLong(), detail = "已删除 $deleted 个文件")
                            }
                        }
                        token.check()
                    }
                    stats
                }
                localFsTick++
                if (localToken === token) {
                    localTask = null
                    if (stats.failed > 0) {
                        error = "删除结束：${stats.deleted} 个文件已删除，${stats.failed} 项失败（可能没有权限）"
                    } else {
                        notice = "已删除 ${list.size} 项（共 ${stats.deleted} 个文件）"
                    }
                }
            } catch (_: CancelledException) {
                localFsTick++
                if (localToken === token) {
                    localTask = null
                    notice = "已停止删除：已删除 $lastDeleted 个文件，没删掉的还留在原处"
                }
            } catch (e: Exception) {
                localFsTick++
                if (localToken === token) {
                    localTask = null
                    error = "删除失败：${humanMsg(e)}"
                }
            } finally {
                if (localToken === token) localToken = null
            }
        }
    }

    /**
     * 解压本地压缩包。
     * - 单包默认直接解到「文件所在目录」；用户也可以在弹窗改保存目录。
     * - 多包默认各自解到「保存目录/包名/」，避免同名文件打架（弹窗可关）。
     */
    fun extractLocalArchives(archives: List<File>, destDir: File, makeFolder: Boolean) {
        val list = archives.filter { it.isFile }
        if (list.isEmpty()) {
            error = "没有可解压的压缩包"
            return
        }
        localToken?.cancel()
        val token = CancelToken()
        localToken = token
        viewModelScope.launch { runLocalExtract(LocalExtractJob(list, destDir, makeFolder), null, token) }
    }

    private suspend fun runLocalExtract(job: LocalExtractJob, password: String?, token: CancelToken) {
        setLocalTask(token, LocalTask("解压 ${job.archives.size} 个压缩包", "准备中"))
        var index = job.index
        var pw = password
        var okFiles = 0
        var failed = 0
        var lastErr: String? = null
        try {
            while (index < job.archives.size) {
                token.check()
                val archive = job.archives[index]
                val target = if (job.makeFolder) {
                    val base = archive.name.substringBeforeLast('.').ifBlank { "解压_${index + 1}" }
                    File(job.destDir, safeFileName(base))
                } else {
                    job.destDir
                }
                // 先解到目标目录下的隐藏暂存目录，成功后再合并；取消只删暂存，绝不动源包和已有文件
                val staging = File(job.destDir, ".hcextract-${System.currentTimeMillis()}-${UUID.randomUUID().toString().take(8)}-${index}")
                discardStaging(staging)
                setLocalTask(
                    token,
                    LocalTask(
                        "解压 ${archive.name}",
                        if (job.archives.size > 1) "第 ${index + 1}/${job.archives.size} 个" else "解压中",
                    ),
                )
                try {
                    val r = withContext(Dispatchers.IO) {
                        staging.mkdirs()
                        extractArchive(archive, staging, pw, token) { files, bytes, total ->
                            main.post {
                                if (!token.cancelled) {
                                    editLocalTask(token) {
                                        it.copy(
                                            done = files,
                                            doneBytes = bytes,
                                            totalBytes = total,
                                            status = "解压中",
                                        )
                                    }
                                }
                            }
                        }
                    }
                    token.check()
                    editLocalTask(token) {
                        it.copy(status = "整理文件", done = r.files, detail = "正在合并到目标目录…")
                    }
                    withContext(Dispatchers.IO) {
                        moveLocalStaging(staging, target, job.makeFolder) { moved ->
                            main.post {
                                editLocalTask(token) {
                                    it.copy(status = "整理文件", done = moved, detail = "已整理 $moved 项")
                                }
                            }
                        }
                    }
                    token.check()
                    okFiles += r.files
                    pw = null // 密码只对当前包有效
                } catch (e: CancelledException) {
                    editLocalTask(token) { it.copy(status = "正在清理") }
                    discardStaging(staging)
                    setLocalTask(token, null)
                    if (localToken === token) notice = "已取消解压：已清理解压出的部分，原压缩包保持不变"
                    return
                } catch (e: ArchiveException.NeedsPassword) {
                    discardStaging(staging)
                    setLocalTask(token, null)
                    if (localToken === token) {
                        pendingLocalArchive = job.copy(index = index)
                        notice = "「${archive.name}」有密码，输入后继续解压（已完成 $okFiles 个文件）"
                    }
                    return
                } catch (e: ArchiveException.WrongPassword) {
                    discardStaging(staging)
                    setLocalTask(token, null)
                    if (localToken === token) {
                        pendingLocalArchive = job.copy(index = index)
                        error = "密码不对，请重新输入（${archive.name}）"
                    }
                    return
                } catch (e: ArchiveException) {
                    discardStaging(staging)
                    // rar 库可能把取消包装成自己的异常，先看令牌，别把它当「解压失败」继续下一个包
                    if (token.cancelled) {
                        setLocalTask(token, null)
                        if (localToken === token) notice = "已取消解压：已清理解压出的部分"
                        return
                    }
                    failed++
                    lastErr = e.message ?: "解压失败"
                } catch (e: Exception) {
                    discardStaging(staging)
                    if (token.cancelled) {
                        setLocalTask(token, null)
                        if (localToken === token) notice = "已取消解压：已清理解压出的部分"
                        return
                    }
                    failed++
                    lastErr = humanMsg(e)
                }
                index++
            }
            setLocalTask(token, null)
            localFsTick++
            if (localToken === token) {
                if (failed > 0) {
                    error = "解压结束：${okFiles} 个文件成功，${failed} 个失败（${lastErr ?: "未知错误"}）"
                } else {
                    notice = "解压完成：${job.archives.size} 个压缩包 · ${okFiles} 个文件"
                }
            }
        } finally {
            if (localToken === token) localToken = null
        }
    }

    /**
     * 清理解压暂存目录。以前在 Main 线程直接 deleteRecursively()，
     * 上千个文件时取消解压会「卡死」在清理上——现在全部丢到 IO 线程。
     */
    private suspend fun discardStaging(staging: File) {
        withContext(Dispatchers.IO) { runCatching { dropTree(staging) } }
    }

    /** 与 [discardStaging] 相同，但给下载后解压/等密码等路径复用。 */
    private suspend fun dropTree(dir: File) {
        withContext(Dispatchers.IO) { runCatching { dir.deleteRecursively() } }
    }

    /** 本地暂存 -> 目标目录：目标不存在且允许包裹时直接 rename，否则递归合并（覆盖同名文件）。 */
    private fun moveLocalStaging(
        staging: File,
        target: File,
        makeFolder: Boolean,
        onMoved: (Int) -> Unit = {},
    ) {
        if (makeFolder && !target.exists()) {
            target.parentFile?.mkdirs()
            if (staging.renameTo(target)) return
        }
        target.mkdirs()
        var moved = 0
        mergeLocalTree(staging, target) { moved++; onMoved(moved) }
    }

    /**
     * 合并暂存目录。整理阶段刻意不响应取消：此时用户已经看到「整理文件」，
     * 取消一半会在目标目录留下半套文件，比等几秒更糟；进度按文件数照常刷新。
     */
    private fun mergeLocalTree(from: File, to: File, onMoved: () -> Unit) {
        to.mkdirs()
        for (f in from.listFiles().orEmpty()) {
            if (f.isDirectory) {
                mergeLocalTree(f, File(to, f.name), onMoved)
            } else {
                val dst = File(to, f.name)
                if (dst.exists()) dst.delete()
                if (!f.renameTo(dst)) {
                    f.copyTo(dst, overwrite = true)
                    f.delete()
                }
                onMoved()
            }
        }
        from.deleteRecursively()
    }

    /** 本地解压密码：从当前暂停的压缩包继续。 */
    fun submitLocalArchivePassword(pw: String) {
        val job = pendingLocalArchive ?: return
        if (pw.isEmpty()) {
            error = "密码不能为空"
            return
        }
        pendingLocalArchive = null
        localToken?.cancel()
        val token = CancelToken()
        localToken = token
        viewModelScope.launch { runLocalExtract(job, pw, token) }
    }

    fun cancelLocalArchivePassword() {
        if (pendingLocalArchive == null) return
        pendingLocalArchive = null
        notice = "已取消解压，原压缩包保持不变"
    }

    /** 手动压缩：把选中的文件/文件夹打成一个 zip。目标是用户弹窗里确认的路径。 */
    fun compressLocal(sources: List<File>, zipFile: File) {
        val list = sources.filter { it.exists() }
        if (list.isEmpty()) {
            error = "没有可压缩的文件"
            return
        }
        if (zipFile.exists()) {
            error = "保存位置已有同名文件：${zipFile.name}"
            return
        }
        localToken?.cancel()
        val token = CancelToken()
        localToken = token
        viewModelScope.launch {
            setLocalTask(token, LocalTask("压缩 ${list.size} 项", "准备打包"))
            try {
                val entries = withContext(Dispatchers.IO) { collectPackEntries(list, zipFile, token) }
                token.check()
                if (entries.isEmpty()) {
                    setLocalTask(token, null)
                    if (localToken === token) error = "没有可压缩的文件（可能全是临时文件）"
                    return@launch
                }
                // 一个大文件也要让进度条动起来：按字节准备总量，并立刻切到「压缩中」。
                val totalBytes = entries.sumOf { it.file.length() }
                setLocalTask(token, LocalTask("压缩 ${list.size} 项", "压缩中", 0, entries.size, 0, totalBytes))
                val packed = withContext(Dispatchers.IO) {
                    zipFile.parentFile?.mkdirs()
                    packZip(
                        entries,
                        zipFile,
                        rootFolder = null,
                        onProgress = { done, total ->
                            main.post {
                                if (!token.cancelled) {
                                    editLocalTask(token) {
                                        it.copy(done = done, total = total, status = "压缩中")
                                    }
                                }
                            }
                        },
                        token = token,
                        onBytes = { done, total ->
                            main.post {
                                if (!token.cancelled) {
                                    editLocalTask(token) {
                                        it.copy(
                                            doneBytes = done,
                                            totalBytes = total,
                                            status = "压缩中",
                                        )
                                    }
                                }
                            }
                        },
                    )
                }
                token.check()
                setLocalTask(token, null)
                localFsTick++
                if (localToken === token) notice = "压缩完成：${zipFile.name}（${packed.count} 个文件）"
            } catch (e: CancelledException) {
                setLocalTask(token, null)
                runCatching { zipFile.delete() }
                if (localToken === token) notice = "已取消压缩：已删除未完成的 zip，源文件未改动"
            } catch (e: Exception) {
                setLocalTask(token, null)
                runCatching { zipFile.delete() }
                if (localToken === token) error = "压缩失败：${humanMsg(e)}"
            } finally {
                if (localToken === token) localToken = null
            }
        }
    }

    /** 把文件/文件夹展开成 zip 条目（文件夹保留目录结构，排除目标 zip 自身）。 */
    private fun collectPackEntries(sources: List<File>, exclude: File, token: CancelToken? = null): List<PackEntry> {
        val out = ArrayList<PackEntry>()
        val ex = runCatching { exclude.canonicalFile }.getOrElse { exclude.absoluteFile }
        for (src in sources) {
            token?.check()
            if (src.isDirectory) {
                val root = safeFileName(src.name)
                for (f in src.walkTopDown()) {
                    token?.check()
                    if (f.isFile && runCatching { f.canonicalFile }.getOrElse { f.absoluteFile } != ex) {
                        val rel = f.relativeTo(src).path.replace('\\', '/')
                        if (rel.isNotEmpty()) out.add(PackEntry(f, "$root/$rel"))
                    }
                }
            } else if (src.isFile) {
                if (runCatching { src.canonicalFile }.getOrElse { src.absoluteFile } != ex) {
                    out.add(PackEntry(src, src.name))
                }
            }
        }
        return out
    }

    /** 「下载」里预建的 MediaStore 目标（IS_PENDING=1）：网络字节直接写进最终文件。 */
    private class MediaTarget(val uri: Uri, val out: OutputStream)

    /**
     * 没有「所有文件访问」时，先在「下载/<sub>/<name>」建一条 pending 记录并拿输出流。
     * 下载期间字节直接落在最终位置，省掉「下完再从缓存整包复制一遍」那 3 GB 写入；
     * 失败/取消时调用方删掉这条记录，不会在「下载」里留下半成品。
     * Android 9 及以下没有 pending 语义，返回 null 走老的缓存路径。
     */
    private fun openMediaTarget(relDir: String, name: String): MediaTarget? {
        if (Build.VERSION.SDK_INT < 29) return null
        val ctx = getApplication<Application>()
        val resolver = ctx.contentResolver
        val sub = normDownloadDir(relDir)
        val safe = safeFileName(name)
        // 上次中断留下的同名 pending 残片先清掉：用户看不见，但会一直占着磁盘。
        // 限定 RELATIVE_PATH，避免把其它子目录里同名、正在下载的文件误删。
        val relPath = Environment.DIRECTORY_DOWNLOADS + "/" + sub + "/"
        runCatching {
            resolver.delete(
                MediaStore.Downloads.EXTERNAL_CONTENT_URI,
                "${MediaStore.MediaColumns.DISPLAY_NAME}=? AND ${MediaStore.MediaColumns.IS_PENDING}=1" +
                    " AND ${MediaStore.MediaColumns.RELATIVE_PATH}=?",
                arrayOf(safe, relPath),
            )
        }
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, safe)
            put(MediaStore.MediaColumns.MIME_TYPE, guessMime(safe))
            put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/" + sub)
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = runCatching { resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) }
            .getOrNull() ?: return null
        val out = runCatching { resolver.openOutputStream(uri) }.getOrNull()
        if (out == null) {
            runCatching { resolver.delete(uri, null, null) }
            return null
        }
        return MediaTarget(uri, out)
    }

    /** 下载完成：把 pending 撤掉，「下载」里立刻可见。 */
    private fun commitMediaTarget(t: MediaTarget) {
        val done = ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }
        runCatching {
            getApplication<Application>().contentResolver.update(t.uri, done, null, null)
        }
    }

    /** 失败/取消：关流并删掉这条 pending 记录（不留半成品）。 */
    private fun abortMediaTarget(t: MediaTarget) {
        runCatching { t.out.close() }
        runCatching { getApplication<Application>().contentResolver.delete(t.uri, null, null) }
    }

    /**
     * 单文件直写目标：有「所有文件访问」（或旧系统写权限）时，直接把网络数据写进
     * 系统「下载/<子目录>」，省掉下完再从缓存复制一遍的全量 IO。
     * 返回 null 表示没权限/目录不可写，调用方继续走 MediaStore。
     */
    private fun directDownloadTarget(relDir: String, name: String): File? {
        val ctx = getApplication<Application>()
        val allowed = if (Build.VERSION.SDK_INT >= 30) {
            Environment.isExternalStorageManager()
        } else {
            ctx.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) ==
                PackageManager.PERMISSION_GRANTED
        }
        if (!allowed) return null
        val base = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        val dir = File(base, normDownloadDir(relDir))
        if (!dir.isDirectory && !dir.mkdirs()) return null
        val probe = File(dir, ".hc_write_test")
        val writable = runCatching {
            probe.createNewFile()
            probe.delete()
        }.getOrDefault(false)
        if (!writable) return null
        val safe = safeFileName(name)
        var dest = File(dir, safe)
        var i = 2
        while (dest.exists()) {
            dest = File(dir, withSuffix(safe, i))
            i++
        }
        return dest
    }

    /**
     * 「下载/<sub>/<folder>」的真实目录：只在有「所有文件访问」（或旧系统写权限）时返回。
     * 文件夹下载走这条路时，解压直接落在最终目录，省掉「缓存解 3 GB → 再抄 3 GB 进 MediaStore」。
     * 返回 null 就照旧走暂存 + MediaStore。
     */
    private fun directTreeTarget(relDir: String, folder: String): File? {
        val ctx = getApplication<Application>()
        val allowed = if (Build.VERSION.SDK_INT >= 30) {
            Environment.isExternalStorageManager()
        } else {
            ctx.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) ==
                PackageManager.PERMISSION_GRANTED
        }
        if (!allowed) return null
        val base = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        val dir = File(base, normDownloadDir(relDir))
        if (!dir.isDirectory && !dir.mkdirs()) return null
        val probe = File(dir, ".hc_write_test")
        if (!runCatching { probe.createNewFile(); probe.delete() }.getOrDefault(false)) return null
        val target = File(dir, safeFileName(folder))
        if (!target.isDirectory && !target.mkdirs()) return null
        return target
    }

    /** 直接解压进「下载」的目录：扫一次目录（递归）让相册 / 文件管理器看见，不逐文件扫。 */
    private fun scanDownloadedTree(dir: File) {
        val ctx = getApplication<Application>()
        runCatching {
            MediaScannerConnection.scanFile(ctx, arrayOf(dir.absolutePath), null, null)
        }
    }

    /**
     * 直写完成后通知媒体库，让系统「下载」/文件管理器也能立即看到这个文件。
     * Android 9 及以下没有 MediaStore.Downloads，额外用 DownloadManager 补一条
     * 「下载记录」；失败不影响文件本身（runCatching 吞掉）。
     */
    private fun scanDownloadedFile(file: File) {
        val ctx = getApplication<Application>()
        val mime = guessMime(file.name)
        runCatching {
            MediaScannerConnection.scanFile(ctx, arrayOf(file.absolutePath), arrayOf(mime), null)
        }
        if (Build.VERSION.SDK_INT < 29) {
            runCatching {
                val dm = ctx.getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
                dm.addCompletedDownload(
                    file.name,
                    "HTTPcore 下载",
                    false,
                    mime,
                    file.absolutePath,
                    file.length(),
                    false,
                )
            }
        }
    }

    /** 逐文件把解压结果写入系统「下载」目录（Android 10+ 走 MediaStore，逐条流式写）。 */
    private fun saveTreeToDownloads(
        root: File,
        relRoot: String,
        token: CancelToken? = null,
        onFile: ((Int) -> Unit)? = null,
    ): SaveResult {
        var n = 0
        val saved = mutableListOf<SavedRef>()
        try {
            for (f in root.walkTopDown().filter { it.isFile }) {
                token?.check()
                val rel = f.relativeTo(root).path.replace('\\', '/')
                if (rel.isEmpty()) continue
                val name = rel.substringAfterLast('/')
                val parent = rel.substringBeforeLast('/', "")
                val relDir = if (parent.isEmpty()) relRoot else "$relRoot/$parent"
                FileInputStream(f).use { input ->
                    saved.add(saveStreamToDownloads(relDir, name, input, token, totalBytes = f.length()))
                }
                n++
                onFile?.invoke(n)
            }
        } catch (e: Exception) {
            saved.forEach { deleteSavedRef(it) }
            throw e
        }
        return SaveResult(n, saved)
    }

    private fun saveFileToDownloads(
        relDir: String,
        name: String,
        src: File,
        token: CancelToken? = null,
        totalBytes: Long = -1L,
        onProgress: ((Long, Long) -> Unit)? = null,
    ): SavedRef = FileInputStream(src).use { input ->
        saveStreamToDownloads(relDir, name, input, token, totalBytes, onProgress)
    }

    /**
     * 把一段流存到「下载/<relDir>/<name>」，返回展示路径 + 精确 URI。
     * Android 10+ 用 MediaStore（不申请存储权限），更老版本落到 App 外部下载目录。
     */
    private fun saveStreamToDownloads(
        relDir: String,
        name: String,
        input: InputStream,
        token: CancelToken? = null,
        totalBytes: Long = -1L,
        onProgress: ((Long, Long) -> Unit)? = null,
    ): SavedRef {
        val ctx = getApplication<Application>()
        val sub = normDownloadDir(relDir)
        val safe = safeFileName(name)
        val rel = if (sub.isEmpty()) safe else "$sub/$safe"
        token?.check()
        if (Build.VERSION.SDK_INT >= 29) {
            val values = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, safe)
                put(MediaStore.MediaColumns.MIME_TYPE, guessMime(safe))
                put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/" + sub)
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }
            val mediaUri = ctx.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: throw IllegalStateException("无法在「下载」里创建 $safe")
            try {
                ctx.contentResolver.openOutputStream(mediaUri)?.use { out ->
                    // 256 KiB：往 MediaStore（FUSE）里写大包时，syscall 少一半
                    val buf = ByteArray(256 * 1024)
                    var done = 0L
                    while (true) {
                        token?.check()
                        val n = input.read(buf)
                        if (n <= 0) break
                        out.write(buf, 0, n)
                        done += n
                        onProgress?.invoke(done, totalBytes)
                    }
                } ?: throw IllegalStateException("无法写入「下载/$rel」")
                token?.check()
            } catch (e: Exception) {
                runCatching { ctx.contentResolver.delete(mediaUri, null, null) }
                throw e
            }
            val done = ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }
            runCatching { ctx.contentResolver.update(mediaUri, done, null, null) }
            return SavedRef("下载/$rel", mediaUri)
        }
        val dir = File(ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), sub)
        dir.mkdirs()
        var dest = File(dir, safe)
        var i = 2
        while (dest.exists()) {
            dest = File(dir, withSuffix(safe, i))
            i++
        }
        try {
            FileOutputStream(dest).use { out ->
                val buf = ByteArray(256 * 1024)
                var done = 0L
                while (true) {
                    token?.check()
                    val n = input.read(buf)
                    if (n <= 0) break
                    out.write(buf, 0, n)
                    done += n
                    onProgress?.invoke(done, totalBytes)
                }
            }
            token?.check()
        } catch (e: Exception) {
            runCatching { dest.delete() }
            throw e
        }
        return SavedRef(dest.absolutePath)
    }

    /** 删除本次已经写进「下载」的文件；只对本次操作产出的引用调用。 */
    private fun deleteSavedRef(ref: SavedRef) {
        try {
            val direct = ref.file
            if (direct != null) {
                direct.deleteRecursively()
            } else if (ref.uri != null) {
                getApplication<Application>().contentResolver.delete(ref.uri, null, null)
            } else {
                File(ref.label).deleteRecursively()
            }
        } catch (_: Exception) {
        }
    }

    /** 下载完先确认是 zip：0 字节或不是 PK 开头的，直接报清楚，别拖到解压才说「文件为空」。 */
    private fun ensureZipFile(zip: File, name: String) {
        if (!zip.isFile || zip.length() < 4L) {
            throw IOException("服务端返回的压缩包是空的（可能目录里没有可打包的文件）：$name")
        }
        val head = ByteArray(2)
        val n = runCatching { FileInputStream(zip).use { it.read(head) } }.getOrDefault(0)
        if (n < 2 || head[0] != 0x50.toByte() || head[1] != 0x4B.toByte()) {
            throw IOException("服务端返回的不是 zip（内容为空或已损坏）：$name")
        }
    }

    /** 删除缓存文件的 `.part` 半成品。 */
    /** 手动取消多文件/下发任务：把这批文件留下的缓存、`.part`、分段 sidecar 全部清掉。
     *  只有「暂停 / 断网」才保留断点；用户点取消就是不要了，不留缓存。 */
    private fun cleanupTaskParts(
        items: List<PushItemMeta>,
        relDirOf: (PushItemMeta) -> String,
    ) {
        val ctx = getApplication<Application>()
        val downloadRoot = runCatching {
            Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        }.getOrNull()
        for (item in items) {
            if (item.isDir) continue
            val name = safeFileName(item.name)
            val relDir = runCatching { relDirOf(item) }.getOrNull().orEmpty()
            if (downloadRoot != null && relDir.isNotBlank()) {
                val dir = File(downloadRoot, normDownloadDir(relDir))
                runCatching { File(dir, ".$name.hcpush.hcpart").delete() }
                runCatching { File(dir, ".$name.hcseg.part").delete() }
                runCatching { File(dir, ".$name.hcseg.part.json").delete() }
                runCatching { File(dir, ".$name.hcpart").delete() }
            }
            val cache = File(ctx.cacheDir, "push_${item.path.digestTag()}_$name")
            runCatching { cache.delete() }
            deleteCacheParts(cache)
        }
    }

    private fun deleteCacheParts(cacheFile: File) {
        val dir = cacheFile.parentFile ?: return
        runCatching { File(dir, cacheFile.name + ".part").delete() }
        runCatching { File(dir, cacheFile.name + ".hcseg.part").delete() }
        runCatching { File(dir, cacheFile.name + ".hcseg.part.json").delete() }
    }

    private fun withSuffix(name: String, i: Int): String {
        val stem = name.substringBeforeLast('.', name)
        val ext = if (name.contains('.')) "." + name.substringAfterLast('.') else ""
        return "$stem ($i)$ext"
    }

    private fun humanMsg(e: Throwable): String =
        e.message?.takeIf { it.isNotBlank() } ?: e.javaClass.simpleName

    private fun timestamp(): String = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())

    /** 批量上传 session：8~64 位安全字符，用随机十六进制即可。 */
    private fun newSession(): String = UUID.randomUUID().toString().replace("-", "")
    private fun guessMime(name: String): String {
        val ext = name.substringAfterLast('.', "").lowercase()
        return when (ext) {
            "jpg", "jpeg" -> "image/jpeg"
            "png" -> "image/png"
            "gif" -> "image/gif"
            "webp" -> "image/webp"
            "mp4" -> "video/mp4"
            "mp3" -> "audio/mpeg"
            "pdf" -> "application/pdf"
            "txt", "md", "log" -> "text/plain"
            else -> "application/octet-stream"
        }
    }

    private fun queryName(uri: Uri): String? = runCatching {
        var name: String? = null
        getApplication<Application>().contentResolver.query(uri, null, null, null, null)?.use { c ->
            val i = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (i >= 0 && c.moveToFirst()) name = c.getString(i)
        }
        name
    }.getOrNull()

    // ---------------------------------------------------------------- 远程桌面

    /** 进入「远程」页时刷新电脑端状态（开关/设备勾选/屏幕/会话数）。 */
    fun refreshRemoteInfo() {
        viewModelScope.launch { remote.refreshInfo() }
    }

    fun connectRemote() {
        remote.connect()
    }

    fun disconnectRemote() {
        remote.disconnect()
    }

    /** 目录相对路径安全化：逐段替换 Windows 非法字符，丢掉 . 与 ..，空表示共享根目录。 */
    private fun safeRelDir(raw: String): String = raw.replace('\\', '/')
        .split('/')
        .map { it.trim() }
        .filter { it.isNotEmpty() && it != "." && it != ".." }
        .map { safeFileName(it) }
        .joinToString("/")

    /** Windows 文件名非法字符替换掉，避免传到服务端后创建文件失败。 */
    private fun safeFileName(n: String): String =
        n.replace(Regex("[\\\\/:*?\"<>|\\u0000-\\u001F]"), "_").trim().ifEmpty { "file" }

    override fun onCleared() {
        netCallback?.let { cb ->
            runCatching {
                getApplication<Application>()
                    .getSystemService(ConnectivityManager::class.java)
                    ?.unregisterNetworkCallback(cb)
            }
        }
        netCallback = null
        discovery?.stop()
        ws?.close(1000, "bye")
        remote.stop()
        super.onCleared()
    }
}