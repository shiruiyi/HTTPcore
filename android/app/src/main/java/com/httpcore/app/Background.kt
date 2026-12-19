package com.httpcore.app

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.RingtoneManager
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.VibrationEffect
import android.os.Vibrator
import android.provider.Settings
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject

/**
 * 通知统一出口（v1.37）：消息、文件下发、下发完成、连接离线。
 *
 * 通知规则（哪些需要、哪些不需要）：
 * - 需要：电脑发来的消息（短信/文件消息）、电脑下发文件、下发完成/失败、
 *   后台连不上电脑（低优先级、静默，连上后自动消失）。
 * - 不需要：自己发出的消息/上传回显、文件列表变化、连接正常、进入/切出页面、
 *   App 在前台时（界面自己会提示，不重复弹系统通知）。
 */
object HcNotifications {
    const val CH_BG = "hc_background"
    // v1.41.2：可响铃的渠道再次换代（v3）。旧版（v1/v2）渠道在部分机型上声音成了「无」、
    // 且新消息不弹横幅；Android 8+ 渠道建好后声音/重要级改不了，只能换新 ID 重建。
    const val CH_MSG = "hc_messages_v3"
    const val CH_PUSH = "hc_push_v3"
    const val CH_PEER = "hc_peer_v1"
    const val CH_OFFLINE = "hc_offline"
    private val LEGACY_CHANNELS = arrayOf(
        "hc_messages", "hc_push", "hc_messages_v2", "hc_push_v2", "hc_peer",
    )

    const val ID_BG = 1001
    const val ID_MSG = 1002
    const val ID_PUSH = 1003
    const val ID_OFFLINE = 1004
    const val ID_PUSH_DONE = 1005
    const val ID_PEER = 1006
    /** 点通知直接打开对应设备的互聊页（MainActivity 读它）。 */
    const val EXTRA_PEER_ID = "com.httpcore.app.EXTRA_PEER_ID"

    /** 系统默认通知音的音频属性（走通知音量，跟随系统静音/勿扰策略）。 */
    private fun defaultSoundAttrs(): AudioAttributes =
        AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_NOTIFICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()

    /**
     * 系统当前的通知音（具体铃声 URI）。
     *
     * 直接用 `Settings.System.DEFAULT_NOTIFICATION_URI`（content://settings/system/notification_sound）
     * 在部分国产 ROM 上会把渠道保存成「无声音」；把系统设置里的具体铃声 URI 写进渠道，
     * 等同于用户在系统通知设置里手动选「系统默认音」——声音正常，系统换铃声后渠道也能跟着生效。
     */
    private fun defaultSoundUri(ctx: Context): Uri {
        val raw = runCatching {
            Settings.System.getString(ctx.contentResolver, Settings.System.NOTIFICATION_SOUND)
        }.getOrNull()
        if (!raw.isNullOrBlank()) {
            val u = runCatching { Uri.parse(raw) }.getOrNull()
            if (u != null && (u.scheme == "content" || u.scheme == "file" || u.scheme == "android.resource")) {
                return u
            }
        }
        return runCatching { RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION) }.getOrNull()
            ?: Settings.System.DEFAULT_NOTIFICATION_URI
    }

    /** 创建通知渠道（幂等）。 */
    fun ensureChannels(ctx: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val nm = ctx.getSystemService(NotificationManager::class.java) ?: return
        runCatching {
            // 旧渠道删掉：渠道建好后声音/重要级改不了，只有换新 ID 才会按新配置生效。
            for (id in LEGACY_CHANNELS) nm.deleteNotificationChannel(id)
            val sound = defaultSoundUri(ctx)
            nm.createNotificationChannel(
                NotificationChannel(CH_BG, "后台运行", NotificationManager.IMPORTANCE_LOW).apply {
                    description = "保持与电脑的连接，显示常驻状态"
                    setShowBadge(false)
                },
            )
            nm.createNotificationChannel(
                NotificationChannel(CH_MSG, "新消息", NotificationManager.IMPORTANCE_HIGH).apply {
                    description = "电脑发来的消息与文件消息通知（系统默认提示音 + 横幅弹出）"
                    setSound(sound, defaultSoundAttrs())
                    enableVibration(true)
                    setShowBadge(true)
                    lockscreenVisibility = Notification.VISIBILITY_PUBLIC
                },
            )
            nm.createNotificationChannel(
                NotificationChannel(CH_PUSH, "文件下发", NotificationManager.IMPORTANCE_HIGH).apply {
                    description = "电脑「下载到设备」下发文件的通知与下载结果（系统默认提示音）"
                    setSound(sound, defaultSoundAttrs())
                    enableVibration(true)
                    setShowBadge(true)
                    lockscreenVisibility = Notification.VISIBILITY_PUBLIC
                },
            )
            nm.createNotificationChannel(
                NotificationChannel(CH_PEER, "设备消息", NotificationManager.IMPORTANCE_HIGH).apply {
                    description = "其他设备在「设备互聊」发来的消息（系统默认提示音 + 横幅弹出）"
                    setSound(sound, defaultSoundAttrs())
                    enableVibration(true)
                    setShowBadge(true)
                    lockscreenVisibility = Notification.VISIBILITY_PUBLIC
                },
            )
            nm.createNotificationChannel(
                NotificationChannel(CH_OFFLINE, "连接状态", NotificationManager.IMPORTANCE_LOW).apply {
                    description = "后台与电脑断开连接时的静默提示（恢复后自动消失）"
                    setShowBadge(false)
                },
            )
        }.onFailure { HLog.w("后台", "创建通知渠道失败：${it.message}") }
    }

    private fun canNotify(ctx: Context): Boolean =
        NotificationManagerCompat.from(ctx).areNotificationsEnabled()

    private fun openApp(ctx: Context, peerId: String? = null, reqCode: Int = 0): PendingIntent {
        val i = Intent(ctx, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            if (!peerId.isNullOrBlank()) putExtra(EXTRA_PEER_ID, peerId)
        }
        return PendingIntent.getActivity(
            ctx,
            reqCode,
            i,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun post(ctx: Context, id: Int, channel: String, n: Notification) {
        if (!canNotify(ctx)) {
            HLog.w("后台", "没有通知权限：跳过通知（id=$id）")
            return
        }
        runCatching { NotificationManagerCompat.from(ctx).notify(id, n) }
            .onFailure { HLog.w("后台", "发通知失败（id=$id）：${it.message}") }
    }

    /** 电脑发来的新消息（只显示最新一条摘要，多条合并成“N 条新消息”）。 */
    fun showMessage(ctx: Context, serverName: String, count: Int, preview: String) {
        ensureChannels(ctx)
        val who = serverName.ifBlank { "电脑" }
        val title = if (count > 1) "$who · $count 条新消息" else "$who · 新消息"
        val n = NotificationCompat.Builder(ctx, CH_MSG)
            .setSmallIcon(ctx.applicationInfo.icon)
            .setContentTitle(title)
            .setContentText(preview)
            .setStyle(NotificationCompat.BigTextStyle().bigText(preview))
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setDefaults(Notification.DEFAULT_SOUND or Notification.DEFAULT_VIBRATE)
            .setShowWhen(true)
            .setWhen(System.currentTimeMillis())
            // 渠道声音在 Android 8+ 生效；这里再显式带上系统默认通知音（兼容与自文档）。
            .setSound(defaultSoundUri(ctx))
            .setContentIntent(openApp(ctx, null, ID_MSG))
            .build()
        post(ctx, ID_MSG, CH_MSG, n)
    }

    /** 其他设备在「设备互聊」发来的新消息（点击直接打开那台设备的聊天页）。 */
    fun showPeerMessage(ctx: Context, fromName: String, count: Int, preview: String, peerId: String?) {
        ensureChannels(ctx)
        val who = fromName.ifBlank { "其他设备" }
        val title = if (count > 1) "$who · $count 条新消息" else "$who · 新消息"
        val n = NotificationCompat.Builder(ctx, CH_PEER)
            .setSmallIcon(ctx.applicationInfo.icon)
            .setContentTitle(title)
            .setContentText(preview)
            .setStyle(NotificationCompat.BigTextStyle().bigText(preview))
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setDefaults(Notification.DEFAULT_SOUND or Notification.DEFAULT_VIBRATE)
            .setShowWhen(true)
            .setWhen(System.currentTimeMillis())
            .setSound(defaultSoundUri(ctx))
            .setContentIntent(openApp(ctx, peerId, ID_PEER))
            .build()
        post(ctx, ID_PEER, CH_PEER, n)
    }

    /** 电脑下发了文件（任务已出现在会话里，打开 App 接收/确认）。 */
    fun showPush(ctx: Context, serverName: String, count: Int, preview: String) {
        ensureChannels(ctx)
        val who = serverName.ifBlank { "电脑" }
        val title = if (count > 1) "$who · $count 个下发任务" else "$who · 下发了文件"
        val n = NotificationCompat.Builder(ctx, CH_PUSH)
            .setSmallIcon(ctx.applicationInfo.icon)
            .setContentTitle(title)
            .setContentText(preview)
            .setStyle(NotificationCompat.BigTextStyle().bigText(preview))
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setDefaults(Notification.DEFAULT_SOUND or Notification.DEFAULT_VIBRATE)
            .setSound(defaultSoundUri(ctx))
            .setContentIntent(openApp(ctx, null, ID_PUSH))
            .build()
        post(ctx, ID_PUSH, CH_PUSH, n)
    }

    /** 下发下载完成 / 有失败（App 在后台时提示）。 */
    fun showPushDone(ctx: Context, title: String, ok: Int, failed: Int) {
        ensureChannels(ctx)
        val text = if (failed == 0) {
            "已接收 $ok 个文件，保存在「下载」目录"
        } else {
            "成功 $ok 个，失败 $failed 个，可在 App 本地文件页查看"
        }
        val n = NotificationCompat.Builder(ctx, CH_PUSH)
            .setSmallIcon(ctx.applicationInfo.icon)
            .setContentTitle("文件下发：$title")
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setSound(defaultSoundUri(ctx))
            .setContentIntent(openApp(ctx, null, ID_PUSH_DONE))
            .build()
        post(ctx, ID_PUSH_DONE, CH_PUSH, n)
    }

    /** 后台连不上电脑：低优先级、静默，恢复连接后自动取消。 */
    fun showOffline(ctx: Context, serverName: String) {
        ensureChannels(ctx)
        if (!canNotify(ctx)) return
        val who = serverName.ifBlank { "电脑" }
        val text = "暂时连不上「$who」，后台会持续重试；连上后自动收取消息和下发任务"
        val n = NotificationCompat.Builder(ctx, CH_OFFLINE)
            .setSmallIcon(ctx.applicationInfo.icon)
            .setContentTitle("HTTPcore 后台：连接已断开")
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setOngoing(true)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setContentIntent(openApp(ctx, null, ID_OFFLINE))
            .build()
        post(ctx, ID_OFFLINE, CH_OFFLINE, n)
    }

    fun cancelOffline(ctx: Context) {
        runCatching { NotificationManagerCompat.from(ctx).cancel(ID_OFFLINE) }
    }

    /** 服务自己的常驻通知（声明在前台服务里；用户划掉任务不影响它）。 */
    fun buildRunning(ctx: Context, serverName: String): Notification {
        ensureChannels(ctx)
        val who = serverName.ifBlank { "电脑" }
        return NotificationCompat.Builder(ctx, CH_BG)
            .setSmallIcon(ctx.applicationInfo.icon)
            .setContentTitle("HTTPcore 后台运行中")
            .setContentText("保持与「$who」的连接；即使划掉 App 也能收到消息通知")
            .setOngoing(true)
            .setShowWhen(false)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setContentIntent(openApp(ctx, null, ID_BG))
            .build()
    }
}

/**
 * 前台提示音（v1.41）：App 正在前台时收到电脑新消息，后台服务按设计不弹系统通知，
 * 这里用系统默认通知音补上提示（静音/勿扰跟随系统；振动模式给一个短振）。
 */
object HcSound {
    fun playDefaultNotification(ctx: Context) {
        val app = ctx.applicationContext
        runCatching {
            val am = app.getSystemService(AudioManager::class.java) ?: return@runCatching
            if (am.ringerMode == AudioManager.RINGER_MODE_SILENT) return@runCatching
            val nm = app.getSystemService(NotificationManager::class.java)
            if (nm != null && nm.currentInterruptionFilter != NotificationManager.INTERRUPTION_FILTER_ALL) {
                return@runCatching
            }
            if (am.ringerMode == AudioManager.RINGER_MODE_VIBRATE) {
                val vib = app.getSystemService(Vibrator::class.java)
                if (vib != null && vib.hasVibrator()) {
                    vib.vibrate(VibrationEffect.createOneShot(180L, VibrationEffect.DEFAULT_AMPLITUDE))
                }
                return@runCatching
            }
            val raw = runCatching {
                Settings.System.getString(app.contentResolver, Settings.System.NOTIFICATION_SOUND)
            }.getOrNull()
            val concrete = if (!raw.isNullOrBlank()) runCatching { Uri.parse(raw) }.getOrNull() else null
            val uri = concrete
                ?: RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION)
                ?: return@runCatching
            val r = RingtoneManager.getRingtone(app, uri) ?: return@runCatching
            r.audioAttributes = AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_NOTIFICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                .build()
            r.play()
        }.onFailure { HLog.w("后台", "播放默认通知提示音失败：${it.message}") }
    }
}

/**
 * 后台常驻服务（v1.37）。
 *
 * 关键改动：
 * - 跑在独立进程 `:bg`（AndroidManifest 的 `android:process=":bg"`）：
 *   从最近任务划掉 App 只会结束主界面进程，服务进程继续活着收消息、弹通知；
 * - 关掉「后台运行」/ 解除配对 / 未同意条款时自行停止；
 * - 后台保持 WebSocket 实时连接（`/api/ws`）即时收新消息，30 秒 HTTP 轮询只做兜底：
 *   新消息（含电脑下发的卡片消息）→ 系统通知；
 *   电脑离线时退避重试并挂一条静默「连接已断开」通知，连上后自动消失并补发错过的通知；
 * - 配置与前台状态通过 [BgBridge] 文件桥同步（SharedPreferences 跨进程不可靠）。
 */
class BackgroundService : Service() {
    companion object {
        /** App 主界面是否在前台（主进程里的静态标记；后台进程各有一份）。 */
        @Volatile
        var appForeground = false

        val ACTION_START = "com.httpcore.app.ACTION_BG_START"
        val ACTION_SYNC = "com.httpcore.app.ACTION_BG_SYNC"

        /** 先写配置桥，再拉起/刷新后台服务。只能在主进程调用。 */
        fun sync(ctx: Context) {
            BgBridge.writeConfig(ctx)
            startInternal(ctx)
        }

        private fun startInternal(ctx: Context) {
            val i = Intent(ctx, BackgroundService::class.java).setAction(ACTION_START)
            runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    ctx.startForegroundService(i)
                } else {
                    ctx.startService(i)
                }
            }.onFailure { HLog.w("后台", "startForegroundService 失败：${it.message}") }
        }

        fun stop(ctx: Context) {
            KeepAlive.cancel(ctx)
            runCatching { ctx.stopService(Intent(ctx, BackgroundService::class.java)) }
        }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var pollJob: Job? = null
    private val api = Api()

    // ── 保活（v1.41）：CPU / Wi-Fi 唤醒锁 + 网络监听，尽量让锁屏与切网后的长连接不断。
    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var netWatch: ConnectivityManager.NetworkCallback? = null

    // ── 实时通道（v1.38.1）：服务端一有新消息就通过 WebSocket 推过来，通知延迟通常 < 1 秒；
    // 下面的 30 秒 HTTP 轮询只是兜底。详见 ensureRealtime / handleEvent。
    @Volatile private var ws: WebSocket? = null
    @Volatile private var wsConnected = false
    private var wsKey = ""
    private var wsRetryJob: Job? = null
    private var wsBackoffMs = 2_500L
    /** 通知去重与水位推进的共享锁：WS 回调和轮询线程可能同时看到同一条消息。 */
    private val notifyLock = Any()
    @Volatile private var offlineShown = false

    override fun onCreate() {
        super.onCreate()
        // 独立进程里也要初始化日志（HLog 未初始化时是静默 no-op，后台行为会查不到）。
        runCatching { HLog.init(applicationContext) }
        HLog.i("后台", "后台服务进程启动（独立进程 :bg）")
        val cfg = BgBridge.readConfig(this)
        if (!startForegroundCompat(cfg?.serverName.orEmpty())) {
            KeepAlive.cancel(this)
            stopSelf()
            return
        }
    }

    /** Android 14 起前台服务必须声明类型；这里用 specialUse（用户主动开启的后台连接）。 */
    private fun startForegroundCompat(serverName: String): Boolean {
        val n = HcNotifications.buildRunning(this, serverName)
        return runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                ServiceCompat.startForeground(
                    this,
                    HcNotifications.ID_BG,
                    n,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE,
                )
            } else {
                ServiceCompat.startForeground(this, HcNotifications.ID_BG, n, 0)
            }
        }.onFailure {
            // 系统拒绝前台服务（权限被改 / 机型策略）：记录并退出，别留下僵尸进程。
            HLog.e("后台", "startForeground 失败，后台服务停止", it)
        }.isSuccess
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val cfg = BgBridge.readConfig(this)
        if (cfg == null || !cfg.termsOk || !cfg.backgroundRun || !cfg.paired) {
            HLog.i(
                "后台",
                "后台条件不满足，服务停止（配置=${cfg != null} 条款=${cfg?.termsOk} " +
                    "后台开关=${cfg?.backgroundRun} 已配对=${cfg?.paired}）",
            )
            stopSelf()
            KeepAlive.cancel(this)
            return START_NOT_STICKY
        }
        // 每次 start / sync 都重刷前台通知（服务名/文案可能变了）
        if (!startForegroundCompat(cfg.serverName)) {
            KeepAlive.cancel(this)
            stopSelf()
            return START_NOT_STICKY
        }
        acquireKeepLocks()
        watchNetwork()
        // 保活看门狗：即使服务进程被 ROM 划掉，AlarmManager 也会隔一段时间把它拉起来
        KeepAlive.schedule(this)
        if (pollJob?.isActive != true) {
            HLog.i("后台", "后台服务已启动：实时通道 + 30 秒兜底轮询（服务端=${cfg.serverName}）")
            pollJob = scope.launch { pollLoop() }
        }
        // 每次 start / sync 都让实时通道跟上当前配置（切线路、换令牌、重新配对即时生效）。
        runCatching { ensureRealtime(cfg) }
        return START_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        // 主界面任务被划掉：本服务在独立进程 :bg 里，继续运行；这里补一条日志、
        // 确认常驻通知还挂着，并预约一次短延时保活唤醒（有的 ROM 会连 :bg 一起清理）。
        HLog.i("后台", "主界面任务被移除，后台服务继续运行（独立进程 :bg）")
        val cfg = BgBridge.readConfig(this)
        if (cfg == null || !cfg.termsOk || !cfg.backgroundRun || !cfg.paired) {
            KeepAlive.cancel(this)
            stopSelf()
        } else {
            startForegroundCompat(cfg.serverName)
            KeepAlive.schedule(this, 3_000L)
        }
        super.onTaskRemoved(rootIntent)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        // 服务停止：把实时通道和重连任务一起收掉，别留后台线程。
        val old = ws
        ws = null
        wsConnected = false
        runCatching { old?.close(1000, "service stop") }
        wsRetryJob?.cancel()
        releaseKeepLocks()
        unwatchNetwork()
        scope.cancel()
        super.onDestroy()
        HLog.i("后台", "后台服务已停止")
    }

    private suspend fun pollLoop() {
        var failures = 0
        while (scope.isActive) {
            val cfg = BgBridge.readConfig(this)
            if (cfg == null || !cfg.termsOk || !cfg.backgroundRun || !cfg.paired) {
                HLog.i("后台", "配置已失效或后台关闭，服务自行停止")
                KeepAlive.cancel(this)
                stopSelf()
                break
            }
            // 手动断开状态：服务端会拒绝请求/实时连接，后台别再反复重试；等用户在主界面点「连接」。
            if (cfg.manualDisconnect) {
                if (ws != null) {
                    val old = ws
                    ws = null
                    wsConnected = false
                    runCatching { old?.close(1000, "manual_disconnect") }
                }
                wsRetryJob?.cancel()
                wsRetryJob = null
                delay(5_000L)
                continue
            }
            // 实时通道跟着当前配置走（地址变了就重连；失败过就重连）。
            runCatching { ensureRealtime(cfg) }
            try {
                pollOnce(cfg)
                failures = 0
                markOnline()
            } catch (e: Exception) {
                failures++
                if (failures <= 3 || failures % 20 == 0) {
                    HLog.w("后台", "兜底轮询新消息失败（第 $failures 次）：${e.message}")
                }
                // 连续 2 次（约 30 秒）还不行、实时通道也没连上、App 不在前台：
                // 挂一条静默离线通知，让用户知道「是连不上电脑，不是没消息」。
                if (failures >= 2 && !BgBridge.isForeground(this) && !wsConnected && !offlineShown) {
                    offlineShown = true
                    HcNotifications.showOffline(this, cfg.serverName)
                }
            }
            // 实时通道负责「秒到」；轮询只兜底漏事件 / WS 不可用，30 秒一次就够；
            // 连续失败（多半断网）退避到 60 秒。
            delay(if (failures >= 2) 60_000L else 30_000L)
        }
    }

    /** 任何一次成功（实时通道连上 / 兜底轮询成功）都取消离线通知。 */
    private fun markOnline() {
        if (offlineShown) {
            offlineShown = false
            HLog.i("后台", "已重新连上电脑，取消离线通知")
        }
        HcNotifications.cancelOffline(this)
    }

    private fun acquireKeepLocks() {
        try {
            if (wakeLock?.isHeld != true) {
                val pm = getSystemService(PowerManager::class.java)
                if (pm != null) {
                    val l = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "HTTPcore:bg-connection")
                    l.setReferenceCounted(false)
                    l.acquire()
                    wakeLock = l
                    HLog.i("后台", "已持有 CPU 唤醒锁：锁屏后继续维持长连接")
                }
            }
        } catch (t: Throwable) {
            HLog.w("后台", "持有 CPU 唤醒锁失败：${t.message}")
        }
        try {
            if (wifiLock?.isHeld != true) {
                val wm = applicationContext.getSystemService(WifiManager::class.java)
                if (wm != null) {
                    val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                    } else {
                        @Suppress("DEPRECATION")
                        WifiManager.WIFI_MODE_FULL
                    }
                    val l = wm.createWifiLock(mode, "HTTPcore:bg-wifi")
                    l.setReferenceCounted(false)
                    l.acquire()
                    wifiLock = l
                }
            }
        } catch (t: Throwable) {
            HLog.w("后台", "持有 Wi-Fi 唤醒锁失败：${t.message}")
        }
    }

    private fun releaseKeepLocks() {
        runCatching { wakeLock?.release() }
        wakeLock = null
        runCatching { wifiLock?.release() }
        wifiLock = null
    }

    private fun watchNetwork() {
        if (netWatch != null) return
        val cm = applicationContext.getSystemService(ConnectivityManager::class.java) ?: return
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                HLog.i("后台", "网络可用：检查实时通道")
                reconnectIfBroken()
            }

            override fun onLost(network: Network) {
                HLog.i("后台", "网络断开：先断开旧实时通道，网络恢复后立即重连")
                dropRealtimeForNetwork()
            }

            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) return
                reconnectIfBroken()
            }
        }
        runCatching { cm.registerDefaultNetworkCallback(cb) }
            .onSuccess { netWatch = cb }
            .onFailure { HLog.w("后台", "注册后台网络监听失败：${it.message}") }
    }

    private fun unwatchNetwork() {
        val cb = netWatch ?: return
        netWatch = null
        runCatching {
            applicationContext.getSystemService(ConnectivityManager::class.java)
                ?.unregisterNetworkCallback(cb)
        }
    }

    /** 网络恢复/切换后：通道已断就立刻重连，不等 30 秒轮询或退避计时。 */
    @Synchronized
    private fun reconnectIfBroken() {
        val cfg = BgBridge.readConfig(this) ?: return
        if (!cfg.termsOk || !cfg.backgroundRun || !cfg.paired || cfg.manualDisconnect) return
        if (ws != null) return
        wsRetryJob?.cancel()
        wsRetryJob = null
        wsBackoffMs = 2_500L
        wsKey = cfgKey(cfg)
        connectRealtime(cfg)
    }

    /** 网络断开：OkHttp 的旧 socket 可能还会「假在线」几十秒，这里直接丢掉并安排重连。 */
    @Synchronized
    private fun dropRealtimeForNetwork() {
        val old = ws
        ws = null
        wsConnected = false
        runCatching { old?.close(1000, "network_lost") }
        val cfg = BgBridge.readConfig(this) ?: return
        if (!cfg.termsOk || !cfg.backgroundRun || !cfg.paired || cfg.manualDisconnect) return
        scheduleRealtimeReconnect()
    }

    private suspend fun pollOnce(cfg: BgConfig) {
        val base = configureApi(cfg)
        if (base.isBlank()) throw IllegalStateException("没有可用的服务端地址")
        val page = api.messages(limit = 100)
        processNewMessages(page.messages)
        // 设备互聊消息不在 /api/msg/list 里：单独建水位 + 拉各设备的增量（WS 在线时也兜底漏事件）。
        ensurePeerBaseline()
        runCatching { pollPeerOnce() }.onFailure { HLog.w("后台", "兜底轮询设备互聊消息失败：${it.message}") }
    }

    /** 把配置写进 Api（轮询与 WS 握手共用），返回基地址。 */
    private fun configureApi(cfg: BgConfig): String {
        val base = cfg.base.ifBlank {
            if (cfg.host.isNotBlank()) baseOf(cfg.host, cfg.port) else ""
        }
        api.base = base
        api.pin = cfg.pin
        api.setDomain(cfg.domain)
        api.token = cfg.token
        api.clientKey = cfg.clientKey
        return base
    }

    /**
     * 处理一批消息：按已读水位去重，App 在后台时弹通知。
     *
     * WebSocket 推送（单条）与 HTTP 兜底轮询（一批）都走这里，靠 [notifyLock] 串行化：
     * 同一条消息不会因为两条路都看到而弹两次；自己发的消息（from=android）不弹。
     */
    private fun processNewMessages(list: List<Message>) {
        if (list.isEmpty()) return
        synchronized(notifyLock) {
            val cfg = BgBridge.readConfig(this) ?: return
            val newestId = list.maxOfOrNull { it.id } ?: return
            val state = BgBridge.readStateForService(this)
            if (state == null) {
                // 首次运行：把当前最新消息当基线，不把历史消息全弹一遍。
                BgBridge.setMsgSeen(this, newestId)
                return
            }
            if (BgBridge.isForeground(this)) {
                // 主界面在前台：App 自己会提示，不重复弹系统通知；
                // 水位由 Activity onStop 时推进（用户看过的内容不再补通知）。
                return
            }
            val fresh = list.filter { it.id > state.msgSeen && it.from != "android" }
            if (fresh.isNotEmpty()) {
                // 下发卡片（kind=push）走「文件下发」通知；普通消息/文件消息走「新消息」通知。
                val pushes = fresh.filter { it.kind == "push" }
                val msgs = fresh.filter { it.kind != "push" }
                if (msgs.isNotEmpty()) {
                    val last = msgs.maxByOrNull { it.id } ?: msgs.last()
                    HcNotifications.showMessage(this, cfg.serverName, msgs.size, messagePreview(last))
                }
                if (pushes.isNotEmpty()) {
                    val last = pushes.maxByOrNull { it.id } ?: pushes.last()
                    HcNotifications.showPush(this, cfg.serverName, pushes.size, pushPreview(last))
                }
            }
            // 无论有没有可通知的内容，都把水位推到最新（自己发的、重复的、已处理的不重放）。
            if (newestId > state.msgSeen) BgBridge.setMsgSeen(this, newestId)
        }
    }

    /**
     * 处理一批设备互聊消息：按 peer_state.json 的 seen 水位去重，App 在后台时弹系统通知。
     * 自己发的消息（回显）跳过；App 在前台时只推进水位不弹通知（前台由 App 自己提示 + 提示音）。
     */
    private fun processNewPeerMessages(list: List<PeerMsg>) {
        if (list.isEmpty()) return
        synchronized(notifyLock) {
            val cfg = BgBridge.readConfig(this) ?: return
            val seen = BgBridge.readPeerSeen(this) ?: return
            val mine = cfg.token.toByteArray(Charsets.UTF_8).sha256Hex()
            val others = list.filter { it.from != mine }
            if (others.isEmpty()) return
            val newest = others.maxOfOrNull { it.id } ?: return
            val fresh = others.filter { it.id > seen }
            if (fresh.isNotEmpty() && !BgBridge.isForeground(this)) {
                val last = fresh.maxByOrNull { it.id } ?: fresh.last()
                val who = last.fromName.ifBlank { "其他设备" }
                HcNotifications.showPeerMessage(this, who, fresh.size, peerPreview(last), last.from)
            }
            if (newest > seen) BgBridge.setPeerSeen(this, newest)
        }
    }

    private fun peerPreview(m: PeerMsg): String {
        if (m.kind == "file") {
            val f = m.file ?: return "收到一个文件"
            val ext = f.name.substringAfterLast('.', "").lowercase()
            val image = ext in setOf("jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif", "avif")
            return (if (image) "图片：" else "文件：") + f.name
        }
        val t = m.text?.trim().orEmpty().lines().joinToString(" ").take(120)
        return t.ifEmpty { "收到一条新消息" }
    }

    /** 首次建立互聊通知水位：把当前已有互聊消息的最大 id 记成基线，历史消息不补弹。 */
    private suspend fun ensurePeerBaseline() {
        if (BgBridge.readPeerSeen(this) != null) return
        val st = api.peerState()
        // 未开启通告时 peers 为空：先不落基线，等开启后再建，避免旧消息日后被翻出来补弹。
        if (!st.announce) return
        var maxId = 0L
        for (p in st.peers) {
            val page = runCatching { api.peerMessages(p.id, limit = 1) }.getOrNull() ?: continue
            page.messages.maxOfOrNull { it.id }?.let { if (it > maxId) maxId = it }
        }
        BgBridge.setPeerSeen(this, maxId)
        HLog.i("后台", "设备互聊通知水位初始化：seen=$maxId（${st.peers.size} 台通告设备）")
    }

    /** 兜底轮询设备互聊：只拉 id > 水位的消息走 processNewPeerMessages 去重 + 通知。 */
    private suspend fun pollPeerOnce() {
        val seen = BgBridge.readPeerSeen(this) ?: return
        val st = api.peerState()
        if (!st.announce || st.peers.isEmpty()) return
        for (p in st.peers) {
            val page = runCatching {
                api.peerMessages(p.id, after = seen.takeIf { it > 0 }, limit = 50)
            }.getOrNull() ?: continue
            if (page.messages.isNotEmpty()) processNewPeerMessages(page.messages)
        }
    }

    // ------------------------------------------------------------ 实时通道

    private fun cfgKey(cfg: BgConfig): String =
        "${cfg.base}|${cfg.host}|${cfg.port}|${cfg.pin}|${cfg.domain}|${cfg.token}|${cfg.clientKey}"

    /** 配置变了就丢掉旧连接重连；没变但连接不存在（且没有重连任务在跑）就发起连接。 */
    @Synchronized
    private fun ensureRealtime(cfg: BgConfig) {
        if (cfg.manualDisconnect) return
        val key = cfgKey(cfg)
        if (key != wsKey) {
            wsKey = key
            wsRetryJob?.cancel()
            wsRetryJob = null
            val old = ws
            ws = null
            wsConnected = false
            runCatching { old?.close(1000, "config") }
            wsBackoffMs = 2_500L
            connectRealtime(cfg)
            return
        }
        if (ws == null && wsRetryJob?.isActive != true) connectRealtime(cfg)
    }

    @Synchronized
    private fun connectRealtime(cfg: BgConfig) {
        if (configureApi(cfg).isBlank()) return
        val req = runCatching { api.wsBuilder("/api/ws").build() }.getOrNull() ?: return
        val sock = try {
            api.client.newWebSocket(req, object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    if (ws !== webSocket) {
                        runCatching { webSocket.close(1000, "stale") }
                        return
                    }
                    wsConnected = true
                    wsBackoffMs = 2_500L
                    markOnline()
                    HLog.i("后台", "后台实时通道已连接（消息通知即时到达）")
                }

                override fun onMessage(webSocket: WebSocket, text: String) {
                    if (ws !== webSocket) return
                    runCatching { handleEvent(text) }
                        .onFailure { HLog.w("后台", "处理实时事件失败：${it.message}") }
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    if (ws !== webSocket) return
                    ws = null
                    wsConnected = false
                    val body = runCatching { response?.peekBody(4096)?.string() ?: "" }.getOrNull() ?: ""
                    if (apiErrorCodeForBody(body) == "manual_disconnect") {
                        // 电脑端手动断开：记住状态，不再自动重连；主界面回前台会同步。
                        BgBridge.setManualDisconnect(this@BackgroundService, true)
                        markOnline()
                        HLog.i("后台", "服务端手动断开连接：已记住状态，停止自动重连")
                        return
                    }
                    HLog.w("后台", "后台实时通道断开：${t.message ?: t.javaClass.simpleName}")
                    scheduleRealtimeReconnect()
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    if (ws !== webSocket) return
                    ws = null
                    wsConnected = false
                    HLog.w("后台", "后台实时通道关闭：code=$code reason=$reason")
                    scheduleRealtimeReconnect()
                }
            })
        } catch (t: Throwable) {
            HLog.w("后台", "建立后台实时通道失败：${t.message}")
            ws = null
            wsConnected = false
            scheduleRealtimeReconnect()
            return
        }
        ws = sock
    }

    @Synchronized
    private fun scheduleRealtimeReconnect() {
        if (wsRetryJob?.isActive == true) return
        wsRetryJob = scope.launch {
            delay(wsBackoffMs)
            wsBackoffMs = (wsBackoffMs * 2).coerceAtMost(30_000L)
            val cfg = BgBridge.readConfig(this@BackgroundService) ?: return@launch
            if (!cfg.termsOk || !cfg.backgroundRun || !cfg.paired || cfg.manualDisconnect) return@launch
            if (ws == null) {
                wsKey = cfgKey(cfg)
                connectRealtime(cfg)
            }
        }
    }

    /** 实时事件：只处理新消息（msg）。push 事件不重复通知——服务端已写入 kind=push 卡片消息。 */
    private fun handleEvent(text: String) {
        val o = JSONObject(text)
        when (o.optString("type")) {
            "msg" -> {
                val m = HcJson.decodeFromString(Message.serializer(), o.getJSONObject("data").toString())
                processNewMessages(listOf(m))
            }
            "peer_msg" -> {
                val m = HcJson.decodeFromString(PeerMsg.serializer(), o.getJSONObject("data").toString())
                processNewPeerMessages(listOf(m))
            }
            "manual_disconnect" -> {
                BgBridge.setManualDisconnect(this, true)
                wsRetryJob?.cancel()
                wsRetryJob = null
                val old = ws
                ws = null
                wsConnected = false
                runCatching { old?.close(1000, "manual_disconnect") }
                HLog.i("后台", "收到服务端手动断开事件：记住状态、停止自动重连")
            }
        }
    }

    private fun messagePreview(m: Message): String {
        if (m.kind == "file") {
            val f = m.file
            return if (f != null) "文件：${f.name}" else "收到一个文件"
        }
        val t = m.text?.trim().orEmpty().replace('\n', ' ').take(120)
        return t.ifEmpty { "收到一条新消息" }
    }

    private fun pushPreview(m: Message): String {
        val p = m.push
        if (p != null) {
            val extra = buildString {
                append(p.files).append(" 个文件")
                if (p.dirs > 0) append(" · ").append(p.dirs).append(" 个文件夹")
                if (p.bytes > 0) append(" · ").append(humanSize(p.bytes))
            }
            val head = "「${p.title}」"
            return if (p.id > 0) "$head · $extra\n打开 App 接收并保存到「下载」目录"
            else "$head · $extra"
        }
        return m.text?.trim().orEmpty().ifEmpty { "电脑下发了文件" }
    }
}

/**
 * 开机自启（v1.37）：`BOOT_COMPLETED` 后按配置恢复后台服务（`:bg` 进程）。
 *
 * Android 12+ 对后台启动前台服务有严格限制，BOOT_COMPLETED 属于系统允许的豁免场景；
 * 个别 ROM 仍会拒绝，这里必须兜住异常 —— 广播里抛异常会直接 FC，用户只会看到
 * 「HTTPcore 已停止运行」而不知道是权限问题。
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED,
            Intent.ACTION_LOCKED_BOOT_COMPLETED,
            Intent.ACTION_MY_PACKAGE_REPLACED,
            -> {}
            else -> return
        }
        // 开机广播跑在主进程：先把最新的配对/开关写到桥文件（应用升级后桥文件可能还没生成）。
        // LOCKED_BOOT_COMPLETED 时凭据加密存储还不可用，写失败就跳过，等 BOOT_COMPLETED 再来。
        runCatching { BgBridge.writeConfig(ctx) }
        val cfg = BgBridge.readConfig(ctx)
        if (cfg == null || !cfg.termsOk || !cfg.backgroundRun || !cfg.bootStart || !cfg.paired) {
            HLog.i(
                "后台",
                "开机自启跳过：条件不满足（配置=${cfg != null} 条款=${cfg?.termsOk} " +
                    "后台=${cfg?.backgroundRun} 自启=${cfg?.bootStart} 已配对=${cfg?.paired}）",
            )
            return
        }
        runCatching {
            ctx.startForegroundService(Intent(ctx, BackgroundService::class.java))
            HLog.i("后台", "开机广播：已恢复后台服务")
        }.onFailure {
            HLog.e("后台", "开机恢复后台服务失败（系统限制或厂商省电策略）", it)
        }
    }
}

/**
 * 省电 / 自启动引导（v1.37）。
 *
 * 国产 ROM 默认会把「后台长连接」当成耗电大户冻结掉；只申请权限不够，
 * 必须在设置页明确引导用户去开：电池优化 → 无限制、自启动 → 允许。
 * 后台服务已经放在独立进程 `:bg` 并带常驻通知，正常 ROM 划掉任务不会掉；
 * 厂商强杀仍是主要风险，所以这条引导必须在。
 */
object PowerGuide {
    /** 是否已把本 App 排除在电池优化之外。 */
    fun ignoringBatteryOptimizations(ctx: Context): Boolean {
        val pm = ctx.getSystemService(PowerManager::class.java) ?: return false
        return runCatching { pm.isIgnoringBatteryOptimizations(ctx.packageName) }.getOrDefault(false)
    }

    /**
     * 打开「电池优化 → 无限制」的系统页面。
     * 优先直接请求忽略（一次点击就完成）；部分 ROM 不支持该 action，
     * 退回到电池优化列表页让用户自己找。
     */
    fun requestIgnoreBatteryOptimizations(ctx: Context): Boolean {
        val direct = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS).apply {
            data = Uri.parse("package:${ctx.packageName}")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        if (runCatching { ctx.startActivity(direct) }.isSuccess) return true
        val list = Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return runCatching { ctx.startActivity(list) }.isSuccess
    }

    /** 通知权限是否可用（Android 13+ 需要运行时授权）。 */
    fun notificationsEnabled(ctx: Context): Boolean =
        NotificationManagerCompat.from(ctx).areNotificationsEnabled()

    /** 打开本 App 的通知设置（被用户关掉后引导重新打开）。 */
    fun openNotificationSettings(ctx: Context): Boolean {
        val i = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
            putExtra(Settings.EXTRA_APP_PACKAGE, ctx.packageName)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return runCatching { ctx.startActivity(i) }.isSuccess
    }

    /** 直接打开「新消息」通知渠道的系统设置页（横幅弹出 / 提示音 / 震动 都在这里）。 */
    fun openMessageChannelSettings(ctx: Context): Boolean {
        val i = Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).apply {
            putExtra(Settings.EXTRA_APP_PACKAGE, ctx.packageName)
            putExtra(Settings.EXTRA_CHANNEL_ID, HcNotifications.CH_MSG)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        if (runCatching { ctx.startActivity(i) }.isSuccess) return true
        return openNotificationSettings(ctx)
    }

    /**
     * 厂商 ROM 的「自启动 / 后台保护 / 划掉任务不断线」操作提示（首次启动权限引导页用）。
     * 各家菜单名称和路径不一样，这里按 Build 品牌给出最接近的路径提示。
     */
    fun oemBackgroundHint(ctx: Context): String {
        val man = Build.MANUFACTURER.lowercase()
        val brand = Build.BRAND.lowercase()
        return when {
            man.contains("xiaomi") || brand.contains("redmi") || brand.contains("poco") ->
                "小米 / Redmi：设置 → 应用设置 → 应用管理 → HTTPcore：打开「自启动」，「省电策略」选「无限制」；最近任务卡片下拉锁定。"
            man.contains("huawei") || man.contains("honor") || brand.contains("honor") ->
                "华为 / 荣耀：设置 → 应用 → 应用启动管理 → HTTPcore → 关闭「自动管理」，打开「允许自启动 / 允许关联启动 / 允许后台活动」；最近任务卡片下拉锁定。"
            man.contains("oppo") || man.contains("realme") || brand.contains("oneplus") ->
                "OPPO / 一加 / realme：设置 → 应用 → 自启动管理里允许 HTTPcore；电池 → 应用耗电管理 → 允许完全后台行为；最近任务卡片锁定。"
            man.contains("vivo") || brand.contains("iqoo") ->
                "vivo / iQOO：i 管家 → 应用管理 → 权限管理 → 自启动允许 HTTPcore；电池 → 后台耗电管理 → 允许后台高耗电。"
            man.contains("samsung") ->
                "三星：设置 → 电池和设备维护 → 电池 → 后台使用限制 →「从不休眠的应用」加入 HTTPcore；「自动运行应用」允许 HTTPcore。"
            man.contains("meizu") ->
                "魅族：手机管家 → 权限管理 → 自启动允许 HTTPcore，后台运行加入白名单。"
            else ->
                "系统设置 → 应用 → HTTPcore → 电池 / 后台限制设为「无限制」，并在「自启动 / 后台运行」里允许本 App。"
        }
    }

    /**
     * 打开厂商的「自启动 / 后台运行」管理页。
     * 各家 ROM 页面名不一样，逐个试；全都不存在就退回应用详情页。
     */
    fun openAutoStartSettings(ctx: Context): Boolean {
        val candidates = listOf(
            // 小米 / Redmi
            ComponentName(
                "com.miui.securitycenter",
                "com.miui.permcenter.autostart.AutoStartManagementActivity",
            ),
            // 华为 / 荣耀
            ComponentName(
                "com.huawei.systemmanager",
                "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
            ),
            ComponentName(
                "com.hihonor.systemmanager",
                "com.hihonor.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
            ),
            ComponentName(
                "com.hihonor.systemmanager",
                ".startupmgr.ui.StartupNormalAppListActivity",
            ),
            // OPPO / 一加 / realme
            ComponentName(
                "com.coloros.safecenter",
                "com.coloros.safecenter.permission.startup.StartupAppListActivity",
            ),
            ComponentName(
                "com.oppo.safe",
                "com.oppo.safe.permission.startup.StartupAppListActivity",
            ),
            // vivo / iQOO
            ComponentName(
                "com.vivo.permissionmanager",
                "com.vivo.permissionmanager.activity.BgStartUpManagerActivity",
            ),
            // 三星
            ComponentName(
                "com.samsung.android.lool",
                "com.samsung.android.sm.ui.battery.BatteryActivity",
            ),
            // 魅族
            ComponentName("com.meizu.safe", "com.meizu.safe.permission.SmartBGActivity"),
        )
        for (c in candidates) {
            val i = Intent().apply {
                component = c
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            if (runCatching { ctx.startActivity(i) }.isSuccess) return true
        }
        val detail = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS).apply {
            data = Uri.parse("package:${ctx.packageName}")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return runCatching { ctx.startActivity(detail) }.isSuccess
    }
}

/**
 * 保活看门狗（v1.41）：定时确认后台服务还活着。
 *
 * 为什么需要：国产 ROM 从最近任务划掉 App 时，经常把同一应用的**所有进程**（包括独立进程 :bg
 * 的前台服务）一起清理掉，START_STICKY 也不一定生效。这里用 AlarmManager 预约一次宽限唤醒：
 * 进程被杀后，闹钟广播会把 :bg 进程/前台服务重新拉起；电池白名单 + 自启动开启时系统会放行。
 */
object KeepAlive {
    private const val ACTION = "com.httpcore.app.ACTION_KEEPALIVE"
    private const val REQ = 48621
    const val INTERVAL_MS = 120_000L

    private fun alarmIntent(ctx: Context): Intent =
        Intent(ctx, KeepAliveReceiver::class.java).setAction(ACTION)

    /** 预约下一次唤醒（链式：每次触发后再约下一次；[delayMs] 默认是 2 分钟周期性看门狗）。 */
    fun schedule(ctx: Context, delayMs: Long = INTERVAL_MS) {
        val am = ctx.getSystemService(AlarmManager::class.java) ?: return
        val pi = PendingIntent.getBroadcast(
            ctx,
            REQ,
            alarmIntent(ctx),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val at = System.currentTimeMillis() + delayMs.coerceAtLeast(1_000L)
        runCatching {
            am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
        }.onFailure { HLog.w("后台", "预约保活唤醒失败：${it.message}") }
    }

    fun cancel(ctx: Context) {
        val am = ctx.getSystemService(AlarmManager::class.java) ?: return
        val pi = PendingIntent.getBroadcast(
            ctx,
            REQ,
            alarmIntent(ctx),
            PendingIntent.FLAG_NO_CREATE or PendingIntent.FLAG_IMMUTABLE,
        ) ?: return
        runCatching { am.cancel(pi) }
        pi.cancel()
    }
}

/** 保活闹钟广播：先看条件，再把 :bg 后台服务拉起来（已经在跑时会刷新通知/重连）。 */
class KeepAliveReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        if (intent.action != "com.httpcore.app.ACTION_KEEPALIVE") return
        runCatching { HLog.init(ctx.applicationContext) }
        val cfg = BgBridge.readConfig(ctx)
        if (cfg == null || !cfg.termsOk || !cfg.backgroundRun || !cfg.paired || cfg.manualDisconnect) {
            KeepAlive.cancel(ctx)
            return
        }
        HLog.i("后台", "保活唤醒：确认后台服务存活并预约下一次")
        runCatching {
            ctx.startForegroundService(
                Intent(ctx, BackgroundService::class.java).setAction(BackgroundService.ACTION_START),
            )
        }.onFailure {
            // Android 12+ 后台启动前台服务受限：没给「电池无限制」时会抛 ForegroundServiceStartNotAllowed；
            // 不抛给用户（广播里崩溃会显示「已停止运行」），只记日志并继续下一次预约。
            HLog.w("后台", "保活唤醒拉起服务失败（多半还没允许后台无限制）：${it.message}")
        }
        KeepAlive.schedule(ctx)
    }
}