package com.httpcore.app

import android.content.Context
import org.json.JSONObject
import java.io.File

/**
 * 后台服务配置（主进程 :main 写 → 后台进程 :bg 读）。
 *
 * 只放连接与开关信息，不落额外凭据：令牌本来就是配对时存在本机 SharedPreferences 里的。
 */
data class BgConfig(
    val token: String = "",
    val base: String = "",
    val pin: String = "",
    val domain: String = "",
    val clientKey: String = "",
    val serverName: String = "",
    val host: String = "",
    val port: Int = 48620,
    val backgroundRun: Boolean = true,
    val bootStart: Boolean = true,
    val termsAccepted: Boolean = false,
    val termsVersion: Int = 0,
    val pushAutoAccept: Boolean = true,
    val manualDisconnect: Boolean = false,
) {
    val termsOk: Boolean get() = termsAccepted && termsVersion >= Terms.VERSION
    val paired: Boolean get() = token.isNotBlank() && (base.isNotBlank() || host.isNotBlank())
}

/**
 * 主进程（Activity/AppVm）与后台服务进程（`:bg`）之间的桥（v1.37）。
 *
 * 为什么需要它：
 * 1. 把后台服务放进**独立进程**，用户从最近任务划掉 App 时，主界面进程被杀，
 *    后台服务进程仍能继续收消息/弹通知（微信、QQ 式的常驻体验）。
 * 2. Android 的 SharedPreferences 按进程缓存，主进程写入的配对信息/设置，
 *    服务进程看不到；这里改用应用私有目录里的 JSON 文件传递，并在主进程每次
 *    连接信息或开关变化时重写它。
 *
 * 两个文件：
 * - `bg_config.json`：主进程写，后台服务只读（连接地址、令牌、开关）；
 * - `bg_state.json`：两边读写（已读水位 msgSeen + 前台心跳 fg/fgTs）。
 */
object BgBridge {
    private const val CFG = "bg_config.json"
    private const val STATE = "bg_state.json"
    private const val PEER_STATE = "peer_state.json"

    /** 前台心跳有效期：主进程每 5 秒刷新一次，后台服务实时收消息时按它判断 App 是否在前台。 */
    private const val FG_TTL_MS = 25_000L

    // ------------------------------------------------------------ 文件工具

    private fun atomicWrite(ctx: Context, name: String, text: String) {
        val dir = ctx.filesDir
        runCatching { dir.mkdirs() }
        val tmp = File(dir, "$name.tmp")
        val target = File(dir, name)
        tmp.writeText(text)
        // rename 覆盖在 Android(Linux) 上原子；rename 失败就退化为直接写。
        if (!tmp.renameTo(target)) {
            target.writeText(text)
            tmp.delete()
        }
    }

    private fun readJson(ctx: Context, name: String): File? =
        File(ctx.filesDir, name).takeIf { it.exists() && it.length() > 0 && it.length() < 512 * 1024 }

    // ------------------------------------------------------------ 配置（主 → 后）

    /** 主进程调用：把当前连接信息与开关写到桥文件。写文件失败不抛，只记日志。 */
    fun writeConfig(ctx: Context) {
        runCatching {
            val s = Store(ctx)
            val o = JSONObject()
                // 凭据用 Keystore 加密后再写桥文件：:bg 进程同应用、同一把密钥可解。
                .put("token", SecureBox.encrypt(s.token))
                .put("base", s.activeBase)
                .put("pin", SecureBox.encrypt(s.tlsFingerprint))
                .put("domain", s.serverDomain)
                .put("clientKey", SecureBox.encrypt(s.clientKey))
                .put("serverName", s.serverName)
                .put("host", s.host)
                .put("port", s.port)
                .put("backgroundRun", s.backgroundRun)
                .put("bootStart", s.bootStart)
                .put("termsAccepted", s.termsAccepted)
                .put("termsVersion", s.termsVersion)
                .put("pushAutoAccept", s.pushAutoAccept)
                .put("manualDisconnect", s.manualDisconnected)
            atomicWrite(ctx, CFG, o.toString())
        }.onFailure { HLog.w("后台", "写后台配置失败：${it.message}") }
    }

    /** 后台服务读取配置；没有桥文件（还没做主进程启动过）返回 null。 */
    fun readConfig(ctx: Context): BgConfig? {
        val f = readJson(ctx, CFG) ?: return null
        return runCatching {
            val o = JSONObject(f.readText())
            BgConfig(
                token = SecureBox.decrypt(o.optString("token", "")),
                base = o.optString("base", ""),
                pin = SecureBox.decrypt(o.optString("pin", "")),
                domain = o.optString("domain", ""),
                clientKey = SecureBox.decrypt(o.optString("clientKey", "")),
                serverName = o.optString("serverName", ""),
                host = o.optString("host", ""),
                port = o.optInt("port", 48620),
                backgroundRun = o.optBoolean("backgroundRun", true),
                bootStart = o.optBoolean("bootStart", true),
                termsAccepted = o.optBoolean("termsAccepted", false),
                termsVersion = o.optInt("termsVersion", 0),
                pushAutoAccept = o.optBoolean("pushAutoAccept", true),
                manualDisconnect = o.optBoolean("manualDisconnect", false),
            )
        }.getOrNull()
    }

    /**
     * 后台进程收到服务端的 manual_disconnect 事件后，把断开状态写回桥文件；
     * 主界面下次回到前台时 [AppVm.onAppForeground] 会读出来并停止自动重连。
     */
    fun setManualDisconnect(ctx: Context, value: Boolean) {
        runCatching {
            val f = readJson(ctx, CFG) ?: return
            val o = JSONObject(f.readText()).put("manualDisconnect", value)
            atomicWrite(ctx, CFG, o.toString())
        }.onFailure { HLog.w("后台", "更新手动断开状态失败：${it.message}") }
    }

    /** 解除配对时清掉桥文件，服务进程下次轮询会发现配置没了并自行停止。 */
    fun clear(ctx: Context) {
        runCatching {
            File(ctx.filesDir, CFG).delete()
            File(ctx.filesDir, STATE).delete()
            File(ctx.filesDir, PEER_STATE).delete()
        }
    }

    // ------------------------------------------------------------ 状态（已读水位 + 前台）

    data class BgState(val msgSeen: Long = 0L, val fg: Boolean = false, val fgTs: Long = 0L)

    private fun parseState(f: File): BgState? = runCatching {
        val o = JSONObject(f.readText())
        BgState(
            msgSeen = o.optLong("msgSeen", 0L),
            fg = o.optBoolean("fg", false),
            fgTs = o.optLong("fgTs", 0L),
        )
    }.getOrNull()

    private fun readState(ctx: Context): BgState? =
        readJson(ctx, STATE)?.let { parseState(it) }

    private fun writeState(ctx: Context, s: BgState) {
        runCatching {
            atomicWrite(
                ctx,
                STATE,
                JSONObject()
                    .put("msgSeen", s.msgSeen)
                    .put("fg", s.fg)
                    .put("fgTs", s.fgTs)
                    .toString(),
            )
        }.onFailure { HLog.w("后台", "写后台状态失败：${it.message}") }
    }

    /** 后台服务用：读状态；没文件返回 null（首次运行，由服务自行初始化，避免旧历史刷屏）。 */
    fun readStateForService(ctx: Context): BgState? = readState(ctx)

    /** 后台服务初始化 / 更新已读水位（保留前台标记）。 */
    fun setMsgSeen(ctx: Context, id: Long) {
        val cur = readState(ctx)
        if (cur == null) {
            // 首次运行：即使 id=0 也必须落一份状态文件，否则每轮都当成首次运行，
            // 之后来的第一条新消息会被静默吞掉。
            writeState(ctx, BgState(msgSeen = id))
            return
        }
        if (id > cur.msgSeen) {
            writeState(ctx, cur.copy(msgSeen = id))
        }
    }

    // ------------------------------------------------------------ 前台心跳（主进程写）

    /**
     * Activity 在前台时定期调用：刷新心跳时间。服务进程以此判断「App 在前台」，
     * 前台时消息由 App 自己显示（界面提示），不再重复弹系统通知。
     */
    fun markForeground(ctx: Context) {
        val cur = readState(ctx) ?: BgState()
        writeState(ctx, cur.copy(fg = true, fgTs = System.currentTimeMillis()))
    }

    /**
     * Activity 进入后台/被切走：写已读水位（主进程里用户已经看到的消息不再通知），
     * 并把前台标记置为 false。
     */
    fun markBackground(ctx: Context, msgSeen: Long) {
        val cur = readState(ctx) ?: BgState()
        writeState(
            ctx,
            cur.copy(
                msgSeen = maxOf(cur.msgSeen, msgSeen),
                fg = false,
                fgTs = System.currentTimeMillis(),
            ),
        )
    }

    /** 服务进程判断 App 是否仍在前台（心跳未过期）。 */
    fun isForeground(ctx: Context): Boolean {
        val s = readState(ctx) ?: return false
        return s.fg && System.currentTimeMillis() - s.fgTs < FG_TTL_MS
    }

    // ------------------------------------------------------------ 设备互聊通知水位（v1.41.2）

    /** 后台服务用：设备互聊通知水位；null = 第一次运行还没建基线（历史消息不补弹）。 */
    fun readPeerSeen(ctx: Context): Long? {
        val f = readJson(ctx, PEER_STATE) ?: return null
        return runCatching {
            val o = JSONObject(f.readText())
            if (!o.optBoolean("inited", false)) null else o.optLong("seen", 0L)
        }.getOrNull()
    }

    /** 推进设备互聊通知水位（只增不减）；首次写入即标记已建基线。 */
    fun setPeerSeen(ctx: Context, id: Long) {
        runCatching {
            val cur = readPeerSeen(ctx) ?: 0L
            atomicWrite(
                ctx,
                PEER_STATE,
                JSONObject()
                    .put("inited", true)
                    .put("seen", maxOf(cur, id))
                    .toString(),
            )
        }.onFailure { HLog.w("后台", "写设备互聊水位失败：${it.message}") }
    }
}