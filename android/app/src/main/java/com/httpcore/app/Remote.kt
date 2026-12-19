package com.httpcore.app

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

// ---------------------------------------------------------------- 服务端下发的远程状态

@Serializable
data class RemoteSize(val w: Int = 0, val h: Int = 0)

@Serializable
data class RemoteMonitor(
    val index: Int = 0,
    val primary: Boolean = false,
    val x: Int = 0,
    val y: Int = 0,
    val w: Int = 0,
    val h: Int = 0,
    @SerialName("refresh_hz") val refreshHz: Int = 60,
)

@Serializable
data class RemoteDefaults(
    val fps: Int = 60,
    @SerialName("max_width") val maxWidth: Int = 1920,
    /** 0 = 自适应；服务端未下发时为 -1，回退到 maxWidth。 */
    val width: Int = -1,
    val bitrate: Int = 16000,
)

@Serializable
data class RemoteLimits(
    @SerialName("max_fps") val maxFps: Int = 60,
    @SerialName("max_width") val maxWidth: Int = 3840,
    @SerialName("max_bitrate") val maxBitrate: Int = 40000,
    @SerialName("refresh_hz") val refreshHz: Int = 60,
)

@Serializable
data class RemoteSessionInfo(
    val id: Long = 0,
    val started: Long = 0,
    @SerialName("last_input") val lastInput: Long = 0,
)

@Serializable
data class RemoteInfo(
    val protocol: Int = 0,
    val enabled: Boolean = false,
    val allowed: Boolean = false,
    @SerialName("input_enabled") val inputEnabled: Boolean = true,
    /** 电脑端是否允许这台设备收听电脑的声音（设备页第二个勾选，默认允许）。 */
    @SerialName("audio_allowed") val audioAllowed: Boolean = true,
    val available: Boolean = false,
    val screen: RemoteSize? = null,
    val monitors: List<RemoteMonitor> = emptyList(),
    val monitor: Int = 0,
    val error: String? = null,
    val defaults: RemoteDefaults? = null,
    val limits: RemoteLimits? = null,
    @SerialName("refresh_hz") val refreshHz: Int = 60,
    val sessions: List<RemoteSessionInfo> = emptyList(),
    val busy: Boolean = false,
)

// ---------------------------------------------------------------- 打包帧解析

/**
 * 服务端把帧头和画面数据合并成一条二进制消息（客户端在 view 里声明 pack=true 后启用）：
 * "HCF1" + 4 字节大端头长 + JSON 头 + 负载。
 * 这样每帧少一条 WS 文本帧 + 一次 TLS 记录，也避免文本/二进制两条回调之间的配对竞态。
 */
internal class PackedFrame(
    val headerOffset: Int,
    val headerLength: Int,
    val bodyOffset: Int,
    val bodyLength: Int,
)

internal object RemoteFramePacker {
    fun hasMagic(data: ByteArray, offset: Int = 0, length: Int = data.size - offset): Boolean =
        length >= 8 &&
            data[offset] == 'H'.code.toByte() &&
            data[offset + 1] == 'C'.code.toByte() &&
            data[offset + 2] == 'F'.code.toByte() &&
            data[offset + 3] == '1'.code.toByte()

    /** 不是打包帧 / 长度字段损坏时返回 null。 */
    fun parse(data: ByteArray, offset: Int = 0, length: Int = data.size - offset): PackedFrame? {
        if (!hasMagic(data, offset, length)) return null
        val n = ((data[offset + 4].toInt() and 0xff) shl 24) or
            ((data[offset + 5].toInt() and 0xff) shl 16) or
            ((data[offset + 6].toInt() and 0xff) shl 8) or
            (data[offset + 7].toInt() and 0xff)
        if (n <= 0 || n > 64 * 1024 || n > length - 8) return null
        val body = length - 8 - n
        return PackedFrame(offset + 8, n, offset + 8 + n, body)
    }
}

// ---------------------------------------------------------------- 双击判定

/**
 * 手机双击 → Windows 双击。Windows 只认「两次按下在同一位置、间隔小于系统双击时间」，
 * 两根手指第二次很难落回同一像素；所以第二次点击直接复用第一次的坐标。
 */
internal object RemoteTap {
    /** Windows 默认双击时间 500ms；留一点余量给网络抖动。 */
    const val WINDOW_MS = 520L
    /** 两击的归一化坐标容差：超过就当成两次独立单击。 */
    const val X_SLOP = 0.02f
    const val Y_SLOP = 0.04f

    fun isDouble(
        now: Long,
        lastAt: Long,
        nx: Float,
        ny: Float,
        lastX: Float,
        lastY: Float,
    ): Boolean {
        if (lastAt <= 0 || now < lastAt) return false
        if (now - lastAt > WINDOW_MS) return false
        return kotlin.math.abs(nx - lastX) <= X_SLOP &&
            kotlin.math.abs(ny - lastY) <= Y_SLOP
    }
}

// ---------------------------------------------------------------- 远程桌面客户端

/**
 * 远程桌面连接器：用和文件服务同一个 OkHttpClient（同一套 TLS 指纹固定 + 令牌 + 客户端签名）
 * 连 `/api/remote/ws`。局域网 / DDNS / frp 只是 base 地址不同，这里完全不用区分。
 *
 * 线程约定：状态字段只允许在主线程写；WS 解码线程只负责把 Bitmap post 回来。
 */
class RemoteController(
    private val api: Api,
    /** 手机横屏时的屏幕像素尺寸（宽, 高）；连上前就用它估算编码目标，避免连上后再重建一次编码器。 */
    private val screenPx: () -> Pair<Int, Int> = { 0 to 0 },
) {
    var info by mutableStateOf<RemoteInfo?>(null); private set
    var loadingInfo by mutableStateOf(false); private set
    var connecting by mutableStateOf(false); private set
    var connected by mutableStateOf(false); private set
    /** 会话是否打开（含断线自动重连）：为 true 时保持全屏窗口，短断线不再踢回大厅。 */
    var sessionActive by mutableStateOf(false); private set
    /** 正在自动重连（界面显示提示，不打断全屏）。 */
    var reconnecting by mutableStateOf(false); private set
    var error by mutableStateOf<String?>(null); private set
    var notice by mutableStateOf<String?>(null)

    var bitmap by mutableStateOf<Bitmap?>(null); private set
    /** 服务端最终选用的编码方式：h264 / jpeg（由 video_config 下发）。 */
    var videoCodec by mutableStateOf(""); private set
    /** 是否已经收到过真实画面（H.264 用 Surface 渲染，bitmap 可能一直为空）。 */
    var videoReady by mutableStateOf(false); private set
    var screenW by mutableStateOf(0); private set
    var screenH by mutableStateOf(0); private set
    var frameW by mutableStateOf(0); private set
    var frameH by mutableStateOf(0); private set
    var monitors by mutableStateOf<List<RemoteMonitor>>(emptyList()); private set
    var monitorIndex by mutableStateOf(0); private set

    /** 光标位置（0~1，相对当前显示器）；-1 表示还没收到。 */
    var cursorX by mutableStateOf(-1f); private set
    var cursorY by mutableStateOf(-1f); private set

    var latencyMs by mutableStateOf(-1L); private set
    var liveFps by mutableStateOf(0); private set
    /** 桌面长时间没变化、服务端按需省流：画面静止，不代表连接卡死。 */
    var idle by mutableStateOf(false); private set
    var frames by mutableStateOf(0L); private set
    var bytes by mutableStateOf(0L); private set
    var inputEnabled by mutableStateOf(true); private set

    // ---------------------------------------------------------------- 远程声音
    /** 电脑端是否允许这台设备收听电脑声音（设备页第二个勾选）。 */
    var audioAllowed by mutableStateOf(true); private set
    /** 声音开关：**默认关闭**，由菜单里的「声音」按钮手动打开。 */
    var audioOn by mutableStateOf(false); private set
    /** 音质：native（原生，跟随电脑混音 48k 立体声）/ smooth（流畅 24k 单声道）。 */
    var audioQuality by mutableStateOf("native"); private set
    /** 音频最近一次真正写进扬声器的时间 / 累计字节，用来判断「到底有没有声音」。 */
    var audioLastWriteAt by mutableStateOf(0L); private set
    var audioBytes by mutableStateOf(0L); private set
    private val audioSink = RemoteAudioSink()
    /** WS 线程只读这个布尔（Compose 状态在非 UI 线程读可能滞后，声音开关要立刻生效）。 */
    private val audioActive = java.util.concurrent.atomic.AtomicBoolean(false)

    /** 用户可调的画面参数（默认：60fps / 自适应窗口 / 16Mbps，最高 40Mbps）。 */
    var fps by mutableStateOf(60)
    var bitrate by mutableStateOf(16000)
    /** 0 = 自适应（跟随手机画布）；>0 = 手动固定宽度。 */
    var viewWidth by mutableStateOf(0)

    /** 画面铺满（裁掉多余黑边）还是完整显示（保留黑边）。默认铺满，可按需切回适应。 */
    var displayFill by mutableStateOf(true)

    /** 画面缩放（1x / 1.25x / 1.5x / 2x）：手机上读桌面小字用，围绕屏幕中心放大，不额外传分辨率。 */
    var zoom by mutableStateOf(1f)

    /**
     * 自制软键盘的悬浮按钮位置（0~1，相对画面区域中心），拖到哪记到哪：
     * 转屏 / 收起键盘后还在原处，下次进来也不会又跳回角落挡视线。
     */
    var kbButtonX by mutableStateOf(0.93f)
    var kbButtonY by mutableStateOf(0.74f)

    fun cycleZoom() {
        zoom = when (zoom) {
            1f -> 1.25f
            1.25f -> 1.5f
            1.5f -> 2f
            else -> 1f
        }
    }

    fun zoomLabel(): String = when (zoom) {
        1.25f -> "125%"
        1.5f -> "150%"
        2f -> "200%"
        else -> "100%"
    }

    /** 视频显示区域的物理像素尺寸；交给服务端决定自适应编码分辨率，避免 1920 放大发糊。 */
    var viewportW by mutableStateOf(0); private set
    var viewportH by mutableStateOf(0); private set

    val maxFps: Int get() = (info?.limits?.maxFps ?: 60).coerceIn(1, 240)
    val maxWidth: Int get() = (info?.limits?.maxWidth ?: 3840).coerceAtLeast(320)
    val maxBitrate: Int get() = (info?.limits?.maxBitrate ?: 40000).coerceIn(256, 40000)

    @Volatile private var ws: WebSocket? = null
    private var manualClose = false
    private var reconnectAttempts = 0
    private var reconnectRunnable: Runnable? = null
    private val main = Handler(Looper.getMainLooper())
    private var fallbackRequested = false
    /** 真正渲染出来的帧数（H.264 由解码线程递增，JPEG 由解码完成时递增）。 */
    private val renderedFrames = AtomicInteger(0)
    /**
     * 已经收到的画面帧数（WS 线程递增）。
     *
     * 每 20ms 报给服务端一次：服务端据此把「在途帧数」限制在 12 帧以内。
     * 旧版是 40ms / 4 帧：WiFi 抖动或家庭宽带 RTT 到 80~120ms 时，
     * 4 / (40ms + RTT) 会直接把 60fps 压到 30fps；12 帧窗口在 60fps 下
     * 可容忍约 180ms 的单程等待，同时仍把最长积压限制在约 200ms。
     * 只看 `socket.send` 是不够的 —— 那只是写进内核缓冲，手机网络一顿，
     * 服务端照样会把几十帧塞进去，等链路通了再一起冲过来（就是「卡住→快进」的观感）。
     */
    private val recvFrames = AtomicLong(0)

    /**
     * 网络自适应：真正发给服务端的码率上限（kbps；0 = 不限制，直接用用户选的 bitrate）。
     *
     * UU 远程 / 向日葵这类远控在弱网下都会主动降码率而不是硬塞固定码率：链路带宽不够时
     * 继续按 16~30Mbps 发，只会把 TCP 缓冲灌满、延迟越来越大、画面反而掉到 30fps。
     * 这里只在「连续 3 秒实际渲染帧率明显低于目标」时把码率降 25%（最低 2Mbps），
     * 连续 8 秒恢复后再逐步升回去；用户手动改码率/预设/重连时清空上限。
     */
    private var netCapKbps = 0
    private var lowFpsStreak = 0
    private var goodFpsStreak = 0
    private var lastAdaptAt = 0L

    /**
     * 本次连接是否已经弹过「网络带宽不足」提示。
     *
     * 码率可能连续下调好几档（10 秒冷却 + 最低 2Mbps），以前每降一档就重写一次 notice，
     * 用户关掉后又弹，看起来像坏了。现在只在第一次下调时提醒，之后只写日志；
     * 用户手动改参数/重连后重置，新的会话再提醒一次。
     */
    private var bitrateWarned = false

    /**
     * 服务端每秒下发的 `netstat`：最近一档实际发出了多少帧、因为发送端拥堵跳过了多少帧。
     * 手机端用它们区分「桌面本来就没怎么变」和「真的发不过来」，
     * 避免静止桌面/低帧率视频被误判成带宽不足。
     */
    @Volatile private var serverSentFps = -1
    @Volatile private var serverSkipped = 0
    @Volatile private var serverStatAt = 0L

    /** 上一次统计点收到的视频帧数，用来算本秒的收包帧率（与渲染帧率区分）。 */
    private var lastRecvSnap = 0L
    /** 解码瓶颈诊断日志限频（每 10 秒最多一条）。 */
    private var lastDecodeDiagAt = 0L

    /** 菜单里展示用：用户设定码率与当前自适应上限中的较小值。 */
    val effectiveBitrate: Int
        get() = if (netCapKbps in 1 until bitrate) netCapKbps else bitrate

    private val h264 = RemoteH264Decoder(
        onNeedKeyframe = { requestKeyframe() },
        onFallback = { reason ->
            main.post {
                if (videoCodec == "h264" && !fallbackRequested) {
                    notice = "H.264 解码异常（$reason），正在切换兼容模式…"
                    requestJpegFallback()
                }
            }
        },
        // 只有真正画到 Surface 上的一帧才计入「实际帧率」：收包数 ≠ 看到的帧，
        // 光看 WS 到包数会把网络突发的 90 帧/秒当成画面也跑 90 帧。
        onRendered = { renderedFrames.incrementAndGet() },
    )
    private val decoder = Executors.newSingleThreadExecutor()
    private val decoding = AtomicBoolean(false)
    private data class PendingFrame(
        val bytes: ByteArray,
        val offset: Int,
        val length: Int,
        val meta: JSONObject?,
        val generation: Int,
    )
    private val latestFrame = AtomicReference<PendingFrame?>(null)
    /** 切换显示器后递增：解码线程里属于旧显示器的帧直接丢弃。 */
    private val monitorGeneration = AtomicInteger(0)
    private var pendingMeta: JSONObject? = null
    private var lastMoveMs = 0L
    private var frameCounter = 0
    private var lastFrameAt = 0L
    private var lastStatAt = 0L
    private var pingRunnable: Runnable? = null
    private var statRunnable: Runnable? = null
    /** 发送「收到第几帧」回执的后台线程（不能挂在主线程上：主线程卡顿时回执就停了）。 */
    private val ackExec = java.util.concurrent.Executors.newSingleThreadScheduledExecutor { r ->
        Thread(r, "httpcore-remote-ack").apply { isDaemon = true }
    }
    private var ackFuture: java.util.concurrent.ScheduledFuture<*>? = null

    suspend fun refreshInfo() {
        loadingInfo = true
        try {
            val i = api.remoteInfo()
            val first = info == null
            info = i
            if (i.defaults != null && first) {
                // 只在第一次进入时采用电脑端默认值；之后保留用户调好的画质/帧率/宽度/码率。
                val d = i.defaults
                fps = d.fps.coerceAtLeast(1)
                bitrate = d.bitrate.coerceAtLeast(256)
                viewWidth = (if (d.width >= 0) d.width else d.maxWidth).coerceAtLeast(0)
            }
            val lim = i.limits
            if (lim != null) {
                fps = fps.coerceIn(1, lim.maxFps.coerceIn(1, 240))
                bitrate = bitrate.coerceIn(256, lim.maxBitrate.coerceIn(256, 40000))
                viewWidth = if (viewWidth <= 0) 0 else viewWidth.coerceIn(320, lim.maxWidth.coerceAtLeast(320))
            } else {
                fps = fps.coerceIn(1, 240)
                bitrate = bitrate.coerceIn(256, 40_000)
                viewWidth = if (viewWidth <= 0) 0 else viewWidth.coerceIn(320, 3840)
            }
            inputEnabled = i.inputEnabled
            audioAllowed = i.audioAllowed
            if (!i.audioAllowed && audioOn) {
                audioOn = false
                audioActive.set(false)
                audioSink.stop()
            }
            monitors = i.monitors
            monitorIndex = i.monitor.coerceIn(0, (i.monitors.size - 1).coerceAtLeast(0))
            if (!i.enabled) {
                error = "电脑端已关闭远程桌面（服务 → 远程桌面）"
            } else if (!i.allowed) {
                error = "这台设备还没有被允许远程控制：请在电脑「设备 → 已配对」里勾选「允许远程控制」"
            } else if (!i.available) {
                error = i.error ?: "电脑当前没有可捕获的桌面"
            } else {
                error = null
            }
        } catch (e: ApiException) {
            error = when (e.code) {
                401 -> "配对令牌失效，请重新配对"
                404 -> "电脑端没有远程桌面接口，请确认电脑端版本与远程桌面功能已开启"
                else -> "读取远程状态失败（HTTP ${e.code}）"
            }
            HLog.w("远程", "读取 /api/remote/info 失败：HTTP ${e.code}", e)
        } catch (e: Exception) {
            error = "读取远程状态失败：${e.message ?: e.javaClass.simpleName}"
            HLog.w("远程", "读取 /api/remote/info 失败", e)
        } finally {
            loadingInfo = false
        }
    }

    fun connect() {
        val i = info ?: return
        if (!i.enabled || !i.allowed || !i.available) {
            error = when {
                !i.enabled -> "电脑端已关闭远程桌面（服务 → 远程桌面）"
                !i.allowed -> "这台设备还没有被允许远程控制：请在电脑「设备 → 已配对」里勾选"
                else -> i.error ?: "电脑当前没有可捕获的桌面"
            }
            return
        }
        if (ws != null || sessionActive) return
        manualClose = false
        sessionActive = true
        reconnecting = false
        reconnectAttempts = 0
        error = null
        connecting = true
        videoCodec = ""
        videoReady = false
        bitmap = null
        fallbackRequested = false
        pendingMeta = null
        latestFrame.set(null)
        frameW = 0
        frameH = 0
        frames = 0
        bytes = 0
        liveFps = 0
        latencyMs = -1
        idle = false
        renderedFrames.set(0)
        h264.reset()
        // 先用手机横屏尺寸 + 电脑屏幕比例估一个画布，连上时第一份 view 就带上它；
        // 服务端按这个宽度初始化编码器，避免「先 1920 编一版、再按手机画布重建」的二次卡顿。
        updateViewportEstimate(i.screen)
        openSocket()
    }

    /** 屏幕宽高比：优先用电脑屏幕（抓的就是它），拿不到再用手机横屏比例。 */
    private fun updateViewportEstimate(desk: RemoteSize?) {
        val (sw, sh) = screenPx()
        if (sw <= 0 || sh <= 0) return
        val long = maxOf(sw, sh)
        val short = minOf(sw, sh)
        val aspect = if (desk != null && desk.w > 0 && desk.h > 0) {
            desk.w.toFloat() / desk.h
        } else {
            long.toFloat() / short.toFloat()
        }
        // 完整显示：视频高度 = 屏幕短边，宽度按比例；铺满：宽度至少是屏幕长边。
        val byHeight = (short * aspect).toInt()
        val dispW = if (displayFill) maxOf(long, byHeight) else minOf(long, byHeight)
        viewportW = dispW.coerceIn(320, 3840)
        viewportH = (dispW / aspect).toInt().coerceAtLeast(2)
    }

    /**
     * 实际布局量出来的画面像素尺寸（铺满时可能比屏幕还大，裁掉的部分不显示）。
     * 只在小幅变化时忽略，避免动画期间把 view 刷爆。
     */
    fun setVideoViewport(pxW: Int, pxH: Int) {
        if (pxW < 2 || pxH < 2) return
        val w = pxW.coerceIn(320, 3840)
        if (Math.abs(w - viewportW) <= 8) return
        viewportW = w
        viewportH = pxH.coerceAtLeast(2)
        if (connected) sendView()
    }

    private fun openSocket() {
        val req: Request = try {
            api.wsBuilder("/api/remote/ws").build()
        } catch (t: Throwable) {
            sessionActive = false
            connecting = false
            reconnecting = false
            reconnectAttempts = 0
            error = "远程地址无效（${api.remoteWsUrl()}）：${t.message ?: t.javaClass.simpleName}"
            HLog.w("远程", "远程地址无效：${api.base}", t)
            return
        }
        recvFrames.set(0)
        HLog.i("远程", "建立远程桌面连接：${api.base}")
        ws = api.client.newWebSocket(req, listener)
    }

    /** 网络/线路切换导致断线时自动重连；全屏窗口保持不动，画面回来后接着显示。 */
    private fun scheduleReconnect() {
        if (manualClose || !sessionActive) return
        if (reconnectAttempts >= 40) {
            reconnecting = false
            sessionActive = false
            error = "远程连接已断开，自动重连失败；请检查线路后重试"
            return
        }
        reconnectRunnable?.let { main.removeCallbacks(it) }
        reconnecting = true
        reconnectAttempts += 1
        val delay = minOf(3000L, 300L * (1 shl minOf(reconnectAttempts - 1, 3)))
        val r = Runnable {
            if (manualClose || !sessionActive || ws != null) return@Runnable
            HLog.i("远程", "自动重连第 $reconnectAttempts 次：${api.base}")
            connecting = true
            openSocket()
        }
        reconnectRunnable = r
        main.postDelayed(r, delay)
    }

    /** 系统网络切了（Wi-Fi ↔ 蜂窝 / 换 Wi-Fi）：旧 WS 已经没意义，立刻收掉并重连新线路。 */
    fun onNetworkChanged() {
        if (!sessionActive) return
        main.post {
            if (!sessionActive) return@post
            val old = ws
            if (old == null) {
                scheduleReconnect()
                return@post
            }
            ws = null
            connected = false
            connecting = true
            runCatching { old.close(1000, "network-change") }
            resetForReconnect()
            reconnecting = true
            notice = "网络已切换，正在重连…"
            scheduleReconnect()
        }
    }

    fun disconnect() {
        manualClose = true
        sessionActive = false
        reconnecting = false
        reconnectAttempts = 0
        reconnectRunnable?.let { main.removeCallbacks(it) }
        reconnectRunnable = null
        pingRunnable?.let { main.removeCallbacks(it) }
        statRunnable?.let { main.removeCallbacks(it) }
        pingRunnable = null
        statRunnable = null
        ws?.close(1000, "bye")
        ws = null
        connected = false
        connecting = false
        // 主动断开：声音也一起关掉（下次会话按「默认关闭」重置）。
        audioOn = false
        audioActive.set(false)
        audioLastWriteAt = 0
        audioSink.resetStats()
        audioSink.stop()
        cursorX = -1f
        cursorY = -1f
        pendingMeta = null
        latestFrame.set(null)
    }

    /** 界面退出/切换页面时必须停掉：远程桌面不留在后台偷偷收画面。 */
    fun stop() {
        disconnect()
        h264.reset()
        latestFrame.set(null)
        pendingMeta = null
        bitmap = null
        videoReady = false
        frames = 0
        bytes = 0
        liveFps = 0
        latencyMs = -1
        renderedFrames.set(0)
    }

    fun sendView() {
        // 用户主动改画面参数 / 重连 / 切预设：重新按用户选择的码率来，并允许再提醒一次。
        netCapKbps = 0
        lowFpsStreak = 0
        goodFpsStreak = 0
        bitrateWarned = false
        sendViewNow()
    }

    /** 真正下发 view；网络自适应只改 [netCapKbps] 后走这里，不重置上限。 */
    private fun sendViewNow() {
        sendJson(
            JSONObject()
                .put("t", "view")
                .put("w", if (viewWidth <= 0) 0 else viewWidth)
                .put("bitrate", effectiveBitrate.coerceIn(128, maxBitrate))
                .put("fps", fps.coerceIn(1, maxFps))
                // 手机画布尺寸：服务端按它挑自适应编码分辨率。
                .put("vw", viewportW.coerceAtLeast(0))
                .put("vh", viewportH.coerceAtLeast(0))
                // 声明支持合并帧（HCF1）。
                .put("pack", true),
        )
    }

    // ---------------------------------------------------------------- 远程声音（音频共享）

    /**
     * 开关远程声音。开启时把音质一起发过去（服务端按 48k 立体声 / 24k 单声道重新开采集）。
     * 关闭只停本地播放并通知服务端停采集，不做任何画面相关的事。
     */
    fun setAudio(on: Boolean, quality: String? = null) {
        if (!on) {
            val was = audioOn
            audioOn = false
            audioActive.set(false)
            audioSink.stop()
            audioLastWriteAt = 0
            if (was) sendJson(JSONObject().put("t", "audio").put("on", false))
            return
        }
        if (!audioAllowed) {
            notice = "电脑端没有允许这台设备共享声音：请在电脑「设备 → 已配对」里勾选「允许共享远程设备音频」"
            return
        }
        val q = when (quality) {
            "smooth", "native" -> quality
            else -> audioQuality
        }
        audioQuality = q
        audioOn = true
        audioActive.set(true)
        // 换音质会换采样率/声道，AudioTrack 必须重建（不然会一直没声音）。
        audioSink.stop()
        audioSink.resetStats()
        audioBytes = 0
        sendAudio(true)
    }

    fun toggleAudio() = setAudio(!audioOn)

    /** 原生 ↔ 流畅。开着声音时立刻重启服务端的采集。 */
    fun toggleAudioQuality() {
        audioQuality = if (audioQuality == "smooth") "native" else "smooth"
        if (audioOn) {
            audioSink.stop()
            audioSink.resetStats()
            audioBytes = 0
            sendAudio(true)
        }
    }

    fun audioQualityLabel(): String = if (audioQuality == "smooth") "流畅 24k" else "原生 48k"

    /** 菜单里直接 ±2Mbps 调码率：改完立刻重发 view，不打断画面。 */
    fun adjustBitrate(deltaKbps: Int) {
        bitrate = (bitrate + deltaKbps).coerceIn(256, maxBitrate)
        sendView()
    }

    /** 菜单里直接调帧率（软件编码时降帧率是省 CPU 最直接的办法）。 */
    fun adjustFps(delta: Int) {
        fps = (fps + delta).coerceIn(10, maxFps)
        sendView()
    }

    /** 声音「真的在响」：最近 1.5 秒内往扬声器写过数据。 */
    fun audioLive(): Boolean = audioOn && System.currentTimeMillis() - audioLastWriteAt < 1500

    private fun sendAudio(on: Boolean) {
        sendJson(
            JSONObject()
                .put("t", "audio")
                .put("on", on)
                .put("quality", audioQuality),
        )
    }

    /** 常用预设：简单三档，细节在高级设置里手动改。画质由码率决定。 */
    fun applyPreset(kind: String) {
        val limMaxFps = maxFps
        val limMaxBps = maxBitrate
        val limMaxW = maxWidth
        when (kind) {
            "smooth" -> {
                fps = minOf(30, limMaxFps)
                bitrate = minOf(4000, limMaxBps)
                viewWidth = minOf(1280, limMaxW)
            }
            "hd" -> {
                fps = minOf(60, limMaxFps)
                bitrate = minOf(30000, limMaxBps)
                viewWidth = 0
            }
            else -> {
                fps = minOf(60, limMaxFps)
                bitrate = minOf(12000, limMaxBps)
                viewWidth = 0
            }
        }
        fps = fps.coerceIn(1, limMaxFps)
        bitrate = bitrate.coerceIn(256, limMaxBps)
        viewWidth = if (viewWidth <= 0) 0 else viewWidth.coerceIn(320, limMaxW)
    }

    fun currentPreset(): String? = when {
        viewWidth == 0 && kbpsClose(bitrate, 12000) && fps == minOf(60, maxFps) -> "balanced"
        viewWidth > 0 && viewWidth <= 1280 && kbpsClose(bitrate, 4000) && fps == minOf(30, maxFps) -> "smooth"
        viewWidth == 0 && fps == minOf(60, maxFps) && kbpsClose(bitrate, 30000) -> "hd"
        else -> null
    }

    private fun kbpsClose(a: Int, b: Int): Boolean = kotlin.math.abs(a - minOf(b, maxBitrate)) <= 256

    fun setVideoSurface(surface: android.view.Surface?) {
        h264.setSurface(surface)
    }

    /** TextureView 真正画出一帧后调用：只有这时才关掉「正在加载画面」遮罩。 */
    fun onFrameRendered() {
        if (!videoReady) videoReady = true
    }

    fun requestKeyframe() {
        main.post { sendJson(JSONObject().put("t", "keyframe")) }
    }

    fun requestJpegFallback() {
        if (fallbackRequested) return
        fallbackRequested = true
        sendJson(JSONObject().put("t", "fallback"))
    }

    fun resetVideoCodec() {
        h264.reset()
        bitmap = null
        videoReady = false
        frameW = 0
        frameH = 0
        latestFrame.set(null)
        pendingMeta = null
    }

    fun selectMonitor(index: Int) {
        if (index == monitorIndex) return
        monitorIndex = index
        val m = monitors.firstOrNull { it.index == index } ?: monitors.getOrNull(index)
        val sendIndex = m?.index ?: index
        sendJson(JSONObject().put("t", "monitor").put("i", sendIndex))
        // 一次只显示一台：切换后先清掉旧显示器画面/光标，等新帧回来再画，避免短暂同屏或坐标串屏。
        monitorGeneration.incrementAndGet()
        h264.reset()
        bitmap = null
        videoReady = false
        frameW = 0
        frameH = 0
        screenW = 0
        screenH = 0
        cursorX = -1f
        cursorY = -1f
        latestFrame.set(null)
        pendingMeta = null
    }

    fun sendMouseMove(nx: Float, ny: Float) {
        val now = System.currentTimeMillis()
        if (now - lastMoveMs < 16) return
        lastMoveMs = now
        sendJson(JSONObject().put("t", "move").put("x", nx.toDouble()).put("y", ny.toDouble()))
    }

    fun sendMouseButton(nx: Float, ny: Float, button: String, down: Boolean) {
        sendJson(
            JSONObject()
                .put("t", if (down) "down" else "up")
                .put("x", nx.toDouble())
                .put("y", ny.toDouble())
                .put("b", button),
        )
    }

    fun sendClick(nx: Float, ny: Float, button: String = "left") {
        sendJson(
            JSONObject()
                .put("t", "click")
                .put("x", nx.toDouble())
                .put("y", ny.toDouble())
                .put("b", button),
        )
    }

    fun sendWheel(nx: Float, ny: Float, delta: Int, horizontal: Boolean = false) {
        if (delta == 0) return
        sendJson(
            JSONObject()
                .put("t", "wheel")
                .put("x", nx.toDouble())
                .put("y", ny.toDouble())
                .put("d", delta.coerceIn(-1200, 1200))
                .put("h", horizontal),
        )
    }

    fun sendKey(vk: Int, mods: List<String> = emptyList(), action: String = "tap") {
        val o = JSONObject().put("t", "key").put("vk", vk).put("action", action)
        if (mods.isNotEmpty()) o.put("mods", JSONArray(mods))
        sendJson(o)
    }

    /** 文本走 KEYEVENTF_UNICODE，中文/emoji 都能到电脑；按 512 字符分片避免单帧过大。 */
    fun sendText(text: String) {
        if (text.isEmpty()) return
        var i = 0
        while (i < text.length) {
            var end = (i + 512).coerceAtMost(text.length)
            // 别把代理对（emoji）劈成两半：JSON 里出现孤立代理项会被服务端判成坏 JSON。
            if (end < text.length && Character.isHighSurrogate(text[end - 1])) end -= 1
            if (end <= i) end = (i + 1).coerceAtMost(text.length)
            sendJson(JSONObject().put("t", "text").put("s", text.substring(i, end)))
            i = end
        }
    }

    fun clearNotice() {
        notice = null
    }

    fun clearError() {
        error = null
    }

    private fun sendJson(o: JSONObject) {
        ws?.send(o.toString())
    }

    /** 每 20ms 告诉服务端「我已经收到第几帧」：服务端据此限制在途帧数（见 AckGate）。 */
    private fun startAckLoop() {
        ackFuture?.cancel(false)
        ackFuture = ackExec.scheduleWithFixedDelay(
            {
                val w = ws
                if (w == null || !connected) return@scheduleWithFixedDelay
                runCatching {
                    w.send(JSONObject().put("t", "ack").put("n", recvFrames.get()).toString())
                }
            },
            20L,
            20L,
            java.util.concurrent.TimeUnit.MILLISECONDS,
        )
    }

    private fun stopAckLoop() {
        ackFuture?.cancel(false)
        ackFuture = null
    }

    private fun startPing() {
        pingRunnable?.let { main.removeCallbacks(it) }
        val r = object : Runnable {
            override fun run() {
                if (ws == null || !connected) return
                sendJson(JSONObject().put("t", "ping").put("ts", System.currentTimeMillis()))
                main.postDelayed(this, 5000)
            }
        }
        pingRunnable = r
        main.postDelayed(r, 2500)
        statRunnable?.let { main.removeCallbacks(it) }
        val s = object : Runnable {
            override fun run() {
                val now = System.currentTimeMillis()
                val dt = now - lastStatAt
                // 这一秒真正画出来了几帧。以前统计的是「收到几条 WS 消息」：网络一旦突发，
                // 一个窗口里挤进几十帧，读数就从 60 飙到 90 多；解码卡住时读数却还是 60。
                // 现在只认渲染完成，读数才对得上眼睛看到的画面。
                val shown = renderedFrames.getAndSet(0)
                val raw = if (shown > 0 && dt > 0 && now - lastFrameAt < 1500) {
                    ((shown * 1000L) / dt).toInt().coerceIn(0, 240)
                } else {
                    0
                }
                // 三个窗口做一次平滑：一帧的抖动不再让读数上下跳；
                // 从 0 起来时直接给真值，避免「刚连上显示 20fps 慢慢爬」的误导。
                liveFps = when {
                    raw == 0 -> 0
                    liveFps == 0 -> raw
                    else -> (liveFps * 2 + raw) / 3
                }
                idle = connected && now - lastFrameAt > 1500
                // 本秒收到的视频帧数（含解码队列里随后被丢弃的）：和渲染帧率对比，
                // 用来区分「网络没送到」和「送到了但手机没解出来」。
                val recvNow = recvFrames.get()
                val recvDelta = (recvNow - lastRecvSnap).coerceAtLeast(0)
                lastRecvSnap = recvNow
                val recvFps = if (recvDelta > 0 && dt > 0) {
                    ((recvDelta * 1000L) / dt).toInt().coerceIn(0, 240)
                } else {
                    0
                }
                maybeAdaptBitrate(raw, recvFps)
                frameCounter = 0
                lastStatAt = now
                main.postDelayed(this, 1000)
            }
        }
        statRunnable = s
        main.postDelayed(s, 1000)
    }

    private var lastAudioStatPost = 0L

    /**
     * 弱网自适应：实际渲染帧率连续偏低时主动降码率（而不是继续把 TCP 缓冲灌满）。
     * 只在 H.264 会话、非静止画面时生效；降/升档间隔至少 10 秒，避免反复重建编码器。
     */
    private fun maybeAdaptBitrate(raw: Int, recvFps: Int) {
        if (!connected || videoCodec != "h264" || idle) {
            lowFpsStreak = 0
            goodFpsStreak = 0
            return
        }
        val target = fps.coerceAtLeast(1)
        val low = target * 65 / 100
        val nowMs = System.currentTimeMillis()
        // 服务端统计是否还新鲜（旧服务端不下发 netstat，或连接刚建立还没收到）。
        val statsFresh = serverStatAt > 0 && nowMs - serverStatAt <= 3000L
        val renderedLow = raw > 0 && raw < low
        // 只有「服务端确实在按目标帧率出帧」或「发送端因为拥堵主动跳帧」时，
        // 低渲染帧率才算网络问题。静止桌面/光标闪烁/30fps 视频本来就只发几帧，
        // 以前这里只看渲染帧率 < 目标 65%，在千兆局域网也会被误判成带宽不足。
        val netEvidence = statsFresh && (
            serverSkipped > 0 ||
                (serverSentFps >= low && recvFps < low)
            )
        if (renderedLow && netEvidence) {
            lowFpsStreak += 1
            goodFpsStreak = 0
        } else {
            lowFpsStreak = 0
            if (raw >= target * 85 / 100) goodFpsStreak += 1 else goodFpsStreak = 0
        }
        // 诊断：服务端发得够、手机也收到了，但真正渲染出来的帧少 → 解码/渲染跟不上，
        // 不是网络，降码率也没用；只写限频日志，不弹「带宽不足」。
        if (renderedLow && statsFresh && serverSkipped == 0 &&
            serverSentFps >= low && recvFps >= low
        ) {
            if (nowMs - lastDecodeDiagAt >= 10_000L) {
                lastDecodeDiagAt = nowMs
                HLog.i(
                    "远程",
                    "解码跟不上：渲染 $raw fps < 目标 $target（收到 $recvFps/s，" +
                        "服务端发出 ${serverSentFps}/s）；这不是网络带宽问题",
                )
            }
        }
        if (nowMs - lastAdaptAt < 10_000L) return
        val eff = effectiveBitrate
        if (lowFpsStreak >= 3 && eff > 2000) {
            val next = (eff * 75 / 100).coerceAtLeast(2000).coerceAtMost(bitrate)
            if (next < eff) {
                netCapKbps = next
                lowFpsStreak = 0
                lastAdaptAt = nowMs
                sendViewNow()
                HLog.i(
                    "远程",
                    "网络自适应：渲染 $raw fps 低于目标 $target（收到 $recvFps/s，" +
                        "服务端发出 ${serverSentFps}/s，跳过 ${serverSkipped}），" +
                        "码率 $eff → $next kbps",
                )
                // 连续下调只提示第一次；用户关掉提示后不再反复弹，日志仍然全量记录。
                if (!bitrateWarned) {
                    bitrateWarned = true
                    notice = "网络带宽不足，已自动把码率降到 " +
                        String.format(Locale.US, "%.1f", next / 1000.0) + " Mbps"
                }
            }
        } else if (netCapKbps in 1 until bitrate && goodFpsStreak >= 8) {
            val next = (netCapKbps * 125 / 100).coerceAtMost(bitrate)
            netCapKbps = if (next >= bitrate) 0 else next
            goodFpsStreak = 0
            lastAdaptAt = nowMs
            sendViewNow()
            HLog.i("远程", "网络自适应：帧率恢复，码率上限升到 $next kbps")
        }
    }

    /** 在主线程应用帧头里的屏幕尺寸/光标（与解码结果一起更新，保证顺序）。 */
    private fun applyMeta(meta: JSONObject) {
        val sw = meta.optInt("screen_w", 0)
        val sh = meta.optInt("screen_h", 0)
        if (sw > 0 && sh > 0) {
            screenW = sw
            screenH = sh
        }
        val cur = meta.optJSONObject("cursor")
        if (cur != null && sw > 0 && sh > 0) {
            // 服务端用 -1 表示「光标不在当前显示器上」，客户端隐藏光标即可。
            val px = cur.optInt("x", -1)
            val py = cur.optInt("y", -1)
            cursorX = if (px < 0 || py < 0) -1f else (px.toFloat() / sw).coerceIn(0f, 1f)
            cursorY = if (px < 0 || py < 0) -1f else (py.toFloat() / sh).coerceIn(0f, 1f)
        }
    }

    private fun onBinary(b: ByteString) {
        val data = b.toByteArray()
        // 音频帧：HCA1 + 序号(u32 BE) + 采样率(u32 BE) + 声道(u8) + 位深(u8) + 保留(u16) + PCM(i16 LE)。
        // 音频和视频共用一条 WSS，靠魔数区分，解包后直接喂 AudioTrack。
        if (data.size >= 16 && data[0] == 0x48.toByte() && data[1] == 0x43.toByte() &&
            data[2] == 0x41.toByte() && data[3] == 0x31.toByte()
        ) {
            val rate = ((data[8].toInt() and 0xff) shl 24) or
                ((data[9].toInt() and 0xff) shl 16) or
                ((data[10].toInt() and 0xff) shl 8) or
                (data[11].toInt() and 0xff)
            val ch = data[12].toInt() and 0xff
            val bits = data[13].toInt() and 0xff
            if (bits == 16 && audioActive.get()) audioSink.feed(rate, ch, data, 16, data.size - 16)
            // 统计不用每包都更新 UI 状态：半秒刷一次就够，免得主线程重组太勤。
            val now = System.currentTimeMillis()
            if (now - lastAudioStatPost > 800) {
                lastAudioStatPost = now
                val bytes = audioSink.totalBytes
                val at = audioSink.lastWriteAt
                main.post {
                    audioBytes = bytes
                    audioLastWriteAt = at
                }
            }
            return
        }
        var meta: JSONObject? = null
        var off = 0
        var len = data.size
        if (RemoteFramePacker.hasMagic(data)) {
            // 合并帧：帧头和负载都在这一条二进制里，不再依赖 pendingMeta。
            pendingMeta = null
            val pf = RemoteFramePacker.parse(data) ?: return
            val header = try {
                String(data, pf.headerOffset, pf.headerLength, Charsets.UTF_8)
            } catch (_: Throwable) {
                return
            }
            meta = try {
                JSONObject(header)
            } catch (_: Throwable) {
                return
            }
            off = pf.bodyOffset
            len = pf.bodyLength
        } else {
            meta = pendingMeta
            pendingMeta = null
        }
        if (meta == null || len <= 0) return
        recvFrames.incrementAndGet()
        val isH264 = meta.optString("codec") == "h264"
        if (isH264) {
            val w = meta.optInt("w", 0)
            val h = meta.optInt("h", 0)
            val key = meta.optBoolean("key", false)
            h264.feed(data, off, len, w, h, key)
            main.post {
                applyMeta(meta)
                // 帧头里的 w/h 是实际编码分辨率（自适应降档后会变小），工具栏显示它方便确认清晰度。
                if (w > 0 && h > 0) {
                    frameW = w
                    frameH = h
                }
                frames += 1
                bytes += len
                frameCounter += 1
                lastFrameAt = System.currentTimeMillis()
            }
            return
        }
        // JPEG：只保留最新一帧，解码慢时丢旧帧，不排队堆积延迟。
        latestFrame.set(PendingFrame(data, off, len, meta, monitorGeneration.get()))
        if (decoding.compareAndSet(false, true)) {
            decoder.execute { drainDecode() }
        }
    }

    private fun drainDecode() {
        while (true) {
            val item = latestFrame.getAndSet(null)
            if (item == null) {
                decoding.set(false)
                if (latestFrame.get() != null && decoding.compareAndSet(false, true)) continue
                return
            }
            try {
                val opts = BitmapFactory.Options().apply {
                    inPreferredConfig = Bitmap.Config.ARGB_8888
                    inScaled = false
                    inDither = false
                }
                val bmp = BitmapFactory.decodeByteArray(item.bytes, item.offset, item.length, opts)
                if (bmp != null) {
                    main.post {
                        if (item.generation != monitorGeneration.get()) {
                            bmp.recycle()
                            return@post
                        }
                        if (item.meta != null) applyMeta(item.meta)
                        // 旧 Bitmap 交给 GC 回收：Compose 可能还在绘制上一帧，立刻 recycle 会踩到
                        // 「trying to use a recycled bitmap」直接把 App 崩掉。
                        bitmap = bmp
                        videoReady = true
                        frameW = item.meta?.optInt("w", bmp.width) ?: bmp.width
                        frameH = item.meta?.optInt("h", bmp.height) ?: bmp.height
                        frames += 1
                        bytes += item.length
                        frameCounter += 1
                        renderedFrames.incrementAndGet()
                        lastFrameAt = System.currentTimeMillis()
                    }
                }
            } catch (_: Throwable) {
                // 损坏帧直接丢弃，等下一帧。
            }
        }
    }

    private fun parseErrorCode(body: String?): String? = try {
        if (body.isNullOrBlank()) null
        else JSONObject(body).optJSONObject("error")?.optString("code")
    } catch (_: Exception) {
        null
    }

    /** 连接结束/失败时统一收尾：取消定时器、释放待解码帧，避免下次连接还带着旧状态。 */
    private fun cleanupConnection() {
        ws = null
        connected = false
        connecting = false
        // 连接没了就先停播放；audioOn 保留用户的意图，重连成功后 onOpen 会重新请求音频。
        audioSink.stop()
        pingRunnable?.let { main.removeCallbacks(it) }
        statRunnable?.let { main.removeCallbacks(it) }
        pingRunnable = null
        statRunnable = null
        pendingMeta = null
        latestFrame.set(null)
        stopAckLoop()
    }

    /** 断线重连前清掉旧画面/解码器，避免把上一台显示器或旧分辨率的帧画出来。 */
    private fun resetForReconnect() {
        connected = false
        videoCodec = ""
        videoReady = false
        bitmap = null
        frameW = 0
        frameH = 0
        frames = 0
        bytes = 0
        liveFps = 0
        latencyMs = -1
        idle = false
        renderedFrames.set(0)
        pendingMeta = null
        latestFrame.set(null)
        cursorX = -1f
        cursorY = -1f
        netCapKbps = 0
        lowFpsStreak = 0
        goodFpsStreak = 0
        bitrateWarned = false
        serverSentFps = -1
        serverSkipped = 0
        serverStatAt = 0L
        lastRecvSnap = 0L
        h264.reset()
    }

    private val listener = object : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            try {
                HLog.i("远程", "远程桌面 WSS 已建立")
                main.post {
                    if (ws !== webSocket) return@post
                    connecting = false
                    connected = true
                    reconnecting = false
                    reconnectAttempts = 0
                    frames = 0
                    bytes = 0
                    frameCounter = 0
                    renderedFrames.set(0)
                    recvFrames.set(0)
                    lastRecvSnap = 0L
                    serverSentFps = -1
                    serverSkipped = 0
                    serverStatAt = 0L
                    lastFrameAt = System.currentTimeMillis()
                    lastStatAt = lastFrameAt
                    videoReady = false
                    sendView()
                    // 重连回来别把声音丢了：音频是每条会话独立开的，要重新请求一次。
                    if (audioOn) sendAudio(true)
                    if (monitorIndex > 0) {
                        val m = monitors.firstOrNull { it.index == monitorIndex } ?: monitors.getOrNull(monitorIndex)
                        sendJson(JSONObject().put("t", "monitor").put("i", m?.index ?: monitorIndex))
                    }
                    startPing()
                    startAckLoop()
                }
            } catch (t: Throwable) {
                HLog.w("远程", "onOpen 处理异常", t)
            }
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            if (ws !== webSocket) return
            try {
                handleTextMessage(webSocket, text)
            } catch (t: Throwable) {
                // 任何消息解析异常都不能冒泡到线程顶层把 App 带崩。
                HLog.w("远程", "处理远程文本消息失败", t)
            }
        }

        private fun handleTextMessage(webSocket: WebSocket, text: String) {
            val o = try {
                JSONObject(text)
            } catch (_: Exception) {
                return
            }
            when (o.optString("type")) {
                "video_config" -> {
                    val codec = o.optString("codec", "jpeg")
                    main.post {
                        if (ws !== webSocket) return@post
                        val prev = videoCodec
                        if (prev != codec) {
                            videoCodec = codec
                            // 首次协商（prev 为空）不要 reset：帧可能已经先到了，解码器已经
                            // 拿到 SPS/PPS；这里 reset 会把刚配置好的解码器拆掉，白卡 1~2 秒。
                            // 只有「真的换了编码方式」（H.264 ↔ JPEG 回退）才重建。
                            if (prev.isNotEmpty()) {
                                bitmap = null
                                videoReady = false
                                frameW = 0
                                frameH = 0
                                h264.reset()
                                // reset 之后可能把刚到的首个关键帧一起清掉，立刻向服务端要一个新的 IDR。
                                if (codec == "h264") requestKeyframe()
                            }
                        }
                    }
                }
                // 服务端每秒下发的发送统计：用于区分网络拥堵和「桌面本来就没变」。
                // WS 线程直接写 volatile 字段，下一秒的统计线程读取；不需要 main.post。
                "netstat" -> {
                    serverSentFps = o.optInt("sent_fps", -1)
                    serverSkipped = o.optInt("skipped", 0).coerceAtLeast(0)
                    serverStatAt = System.currentTimeMillis()
                }
                // 帧头必须和紧随其后的二进制帧在同一线程配对；状态更新放到解码完成时统一做。
                "frame" -> pendingMeta = o
                "remote_hello" -> main.post {
                    if (ws !== webSocket) return@post
                    val screen = o.optJSONObject("screen")
                    if (screen != null) {
                        screenW = screen.optInt("w", screenW)
                        screenH = screen.optInt("h", screenH)
                    }
                    inputEnabled = o.optBoolean("input_enabled", true)
                    audioAllowed = o.optBoolean("audio_allowed", audioAllowed)
                    val arr = o.optJSONArray("monitors")
                    if (arr != null) {
                        val list = ArrayList<RemoteMonitor>()
                        for (i in 0 until arr.length()) {
                            val m = arr.optJSONObject(i) ?: continue
                            list.add(
                                RemoteMonitor(
                                    index = m.optInt("index", i),
                                    primary = m.optBoolean("primary", false),
                                    x = m.optInt("x", 0),
                                    y = m.optInt("y", 0),
                                    w = m.optInt("w", 0),
                                    h = m.optInt("h", 0),
                                    refreshHz = m.optInt("refresh_hz", 60),
                                ),
                            )
                        }
                        monitors = list
                    }
                    // 服务端 hello 的 monitor 总是初始主屏；如果用户已经切过屏（或列表失效）才采用它。
                    val reported = o.optInt("monitor", 0)
                    if (monitors.none { it.index == monitorIndex }) {
                        monitorIndex = reported
                    }
                }
                "cursor" -> main.post {
                    if (ws !== webSocket) return@post
                    val sw = o.optInt("screen_w", screenW)
                    val sh = o.optInt("screen_h", screenH)
                    val px = o.optInt("x", -1)
                    val py = o.optInt("y", -1)
                    if (sw > 0 && sh > 0) {
                        cursorX = if (px < 0 || py < 0) -1f else (px.toFloat() / sw).coerceIn(0f, 1f)
                        cursorY = if (px < 0 || py < 0) -1f else (py.toFloat() / sh).coerceIn(0f, 1f)
                    }
                }
                "pong" -> {
                    val ts = o.optLong("ts", 0)
                    if (ts > 0) {
                        val ms = System.currentTimeMillis() - ts
                        if (ms in 0..10_000) main.post { latencyMs = ms }
                    }
                }
                "remote_error" -> {
                    val code = o.optString("code")
                    val msg = o.optString("message")
                    if (o.optBoolean("input", false)) {
                        // 输入类错误（例如注入失败）不打断画面，提示一次即可。
                        main.post {
                            if (code == "audio_not_allowed" || code == "audio_failed") {
                                // 声音类：本地立刻停掉，别让菜单显示「已开启」却一直没声。
                                audioOn = false
                                audioActive.set(false)
                                audioSink.stop()
                                if (code == "audio_not_allowed") audioAllowed = false
                            }
                            notice = "操作没有送达电脑：${msg.ifBlank { code }}"
                        }
                    } else {
                        HLog.w("远程", "服务端结束远程会话：$code $msg")
                        main.post {
                            if (ws !== webSocket) return@post
                            error = msg.ifBlank { "远程会话已结束（$code）" }
                            disconnect()
                        }
                    }
                }
                "remote_busy", "remote_disabled", "remote_not_allowed" -> main.post {
                    if (ws !== webSocket) return@post
                    error = o.optString("message").ifBlank { "远程会话被拒绝" }
                    disconnect()
                }
            }
        }

        override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
            if (ws !== webSocket) return
            try {
                onBinary(bytes)
            } catch (t: Throwable) {
                // 单帧数据异常（损坏/内存不足）丢帧即可，不能让解码线程或 WS 线程崩溃。
                HLog.w("远程", "处理远程画面数据失败", t)
            }
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            if (ws !== webSocket) return
            try {
                val body = try {
                    response?.body?.string()
                } catch (_: Exception) {
                    null
                }
                val code = parseErrorCode(body)
                val msg = when {
                    response?.code == 403 && code == "remote_disabled" ->
                        "电脑端已关闭远程桌面（服务 → 远程桌面）"
                    response?.code == 403 && code == "remote_not_allowed" ->
                        "这台设备还没有被允许远程控制：请在电脑「设备 → 已配对」里勾选"
                    response?.code == 403 && code == "remote_busy" ->
                        "电脑端远程会话已满，请先断开其他会话"
                    response?.code == 401 -> "配对令牌失效，请重新配对"
                    response != null -> "连接被拒绝（HTTP ${response.code}）"
                    else -> "远程连接失败：${t.message ?: t.javaClass.simpleName}"
                }
                HLog.w("远程", "远程连接失败：$msg", t)
                main.post {
                    if (ws !== webSocket) return@post
                    cleanupConnection()
                    // 线路切换/Wi-Fi↔蜂窝/网络闪断：保留全屏窗口，清画面后自动重连。
                    // 403/401 这类准入失败重试没有意义，直接回大厅显示原因。
                    if (!manualClose && sessionActive && response == null) {
                        resetForReconnect()
                        notice = "连接断开，正在自动重连…"
                        scheduleReconnect()
                    } else {
                        sessionActive = false
                        reconnecting = false
                        error = msg
                    }
                }
            } catch (e: Throwable) {
                HLog.w("远程", "处理远程连接失败回调异常", e)
            }
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            if (ws !== webSocket) return
            try {
                main.post {
                    if (ws !== webSocket) return@post
                    cleanupConnection()
                    if (!manualClose && sessionActive) {
                        resetForReconnect()
                        notice = "连接断开，正在自动重连…"
                        scheduleReconnect()
                    } else if (!manualClose && error == null) {
                        sessionActive = false
                        error = "远程连接已断开（$code${if (reason.isBlank()) "" else " $reason"}）"
                    }
                }
            } catch (t: Throwable) {
                HLog.w("远程", "处理远程关闭回调异常", t)
            }
        }
    }
}