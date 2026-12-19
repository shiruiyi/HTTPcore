package com.httpcore.app

import android.content.ContentResolver
import android.net.Uri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okio.BufferedSink
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.FilterInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.io.RandomAccessFile
import java.security.MessageDigest
import java.net.URLEncoder
import java.util.UUID
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

val HcJson = Json { ignoreUnknownKeys = true; encodeDefaults = true; explicitNulls = false }

/** 流式计算 SHA-256（小写 hex）。上传前算本地摘要、下载后核对都用它。 */
fun sha256Hex(input: InputStream, onBytes: ((Long) -> Unit)? = null): String {
    val md = MessageDigest.getInstance("SHA-256")
    val buf = ByteArray(256 * 1024)
    var total = 0L
    while (true) {
        val n = input.read(buf)
        if (n <= 0) break
        md.update(buf, 0, n)
        total += n
        onBytes?.invoke(total)
    }
    return md.digest().joinToString("") { "%02x".format(it) }
}

fun File.sha256Hex(onBytes: ((Long) -> Unit)? = null): String =
    FileInputStream(this).use { sha256Hex(it, onBytes) }

/** 上传源（缓存文件 / SAF 相册 URI）的 SHA-256。 */
fun UploadSource.sha256Hex(onBytes: ((Long) -> Unit)? = null): String =
    openAt(0).use { sha256Hex(it, onBytes) }

/** 内容校验失败（上传/下载的 SHA-256 对不上）。 */
class ChecksumException(message: String, val remotePath: String = "") : Exception(message)

/** 上传完成回执：服务端实际落盘位置、大小、摘要，以及同名冲突的结果。 */
data class UploadReceipt(
    val path: String,
    val size: Long,
    val sha256: String,
    val renamed: Boolean = false,
    val skipped: Boolean = false,
)

/** 服务端单文件上传的最后一个响应。用 kotlinx 解析，JVM 单测里也能跑（org.json 是桩）。 */
@Serializable
private data class UploadDone(
    val done: Boolean = false,
    val path: String = "",
    val size: Long = 0,
    val sha256: String = "",
    val renamed: Boolean = false,
    val skipped: Boolean = false,
)

fun enc(s: String): String = URLEncoder.encode(s, "UTF-8").replace("+", "%20")

/** hex -> ByteArray（客户端签名密钥是 64 位 hex）。 */
fun hexToBytes(s: String): ByteArray {
    require(s.length % 2 == 0) { "密钥长度不合法" }
    val out = ByteArray(s.length / 2)
    for (i in out.indices) {
        val hi = Character.digit(s[i * 2], 16)
        val lo = Character.digit(s[i * 2 + 1], 16)
        require(hi >= 0 && lo >= 0) { "密钥不是合法 hex" }
        out[i] = ((hi shl 4) + lo).toByte()
    }
    return out
}

@Serializable
data class ServerInfo(
    @SerialName("server_id") val serverId: String,
    @SerialName("server_name") val serverName: String,
    val port: Int = 48620,
    @SerialName("mac_hash") val macHash: String? = null,
    @SerialName("root_name") val rootName: String = "",
    val protocol: Int = 1,
    val version: String = "",
    @SerialName("allow_edit") val allowEdit: Boolean = true,
    /** 这次 /api/info 是否带着有效配对令牌；远程候选和远程密钥只信任 authenticated=true 的响应 */
    val authenticated: Boolean = false,
    /** 「最近」分类的时间窗口（天） */
    @SerialName("recent_days") val recentDays: Int = 7,
    /** 是否强制 HTTPS */
    val tls: Boolean = false,
    /** 服务端 TLS 叶子证书的 SHA-256 指纹（首次配对后固定） */
    @SerialName("tls_fp") val tlsFp: String = "",
    /** 证书来源：acme（Let's Encrypt）/ self_signed / import */
    @SerialName("tls_mode") val tlsMode: String = "",
    /** 服务端当前证书签给的域名（DDNS）。续期换证书时 App 用它校验新证书的 SAN。 */
    val domain: String = "",
    /** 证书到期时间（毫秒）；0 = 未知 */
    @SerialName("cert_expire_ms") val certExpireMs: Long = 0,
    /** 电脑「穿透」页已配好的稳定远程入口（DDNS / frp）；只有已配对连接才会下发 */
    @SerialName("remote_endpoints") val remoteEndpoints: List<RemoteEndpoint> = emptyList(),
    /** 远程密钥配对：局域网配对成功后自动下发，异地设备可凭密钥直接连 */
    @SerialName("remote_access") val remoteAccess: RemoteAccess? = null,
    /** 设备互聊单个文件上限（字节） */
    @SerialName("peer_max_file_bytes") val peerMaxFileBytes: Long = 8L * 1024 * 1024 * 1024,
    /** v1.40：本机在服务端登记的自定义名称（空 = 还没自定义，用 deviceModel / Build.MODEL） */
    @SerialName("device_name") val deviceName: String = "",
    /** 服务端记录的机型名（Build.MODEL） */
    @SerialName("device_model") val deviceModel: String = "",
    /** 本机当前生效名称（自定义优先，否则型号名） */
    @SerialName("device_display_name") val deviceDisplayName: String = "",
)

@Serializable
data class DeviceRenameReq(val name: String)

@Serializable
data class DeviceRenameResp(
    val ok: Boolean = true,
    /** 保存后的自定义名称；空 = 已恢复型号名 */
    val name: String = "",
    /** 保存后的生效名称（自定义或型号名） */
    @SerialName("device_name") val deviceName: String = "",
    @SerialName("display_name") val displayName: String = "",
    val model: String = "",
)

@Serializable
data class RemoteAccess(
    val enabled: Boolean = false,
    val key: String = "",
)

@Serializable
data class PairResult(
    val status: String = "",
    val req: String = "",
    val token: String? = null,
    /** 客户端请求签名密钥；1.19+ 服务端会下发，之后每个请求都要带 X-HC-* 签名 */
    @SerialName("client_key") val clientKey: String = "",
    val timeout: Int = 30,
    @SerialName("server_id") val serverId: String = "",
    @SerialName("server_name") val serverName: String = "",
    @SerialName("root_name") val rootName: String = "",
    /** 协议版本（当前要求 2） */
    val protocol: Int = 0,
    /** 服务端声明的 TLS 指纹 */
    @SerialName("tls_fp") val tlsFp: String = "",
    /** HMAC-SHA256(配对码, server_id|tls_fp)，客户端据此确认 TLS 没被中间人替换 */
    @SerialName("fp_proof") val fpProof: String = "",
)

@Serializable
data class RemotePairReq(
    /** 远程访问密钥（可带空格/短横线，服务端会规范化） */
    val key: String,
    val name: String,
    @SerialName("mac_hash") val macHash: String? = null,
)

@Serializable
data class PairReq(
    val code: String,
    val name: String,
    @SerialName("mac_hash") val macHash: String? = null,
)

@Serializable
data class Entry(
    val name: String,
    val path: String,
    @SerialName("is_dir") val isDir: Boolean = false,
    val size: Long = 0,
    val mtime: Long = 0,
    /** 创建时间（毫秒）。从旧目录复制进来的文件 mtime 很旧，但 created 是新的，排序用它兜底 */
    val created: Long = 0,
    val kind: String = "other",
    val readonly: Boolean = false,
)

/** 排序用的「新鲜度」：修改时间 / 创建时间取较大值。与桌面端 fsops::fresh_ms 一致。 */
fun Entry.freshMs(): Long = maxOf(mtime, created)

/** 按新鲜度倒序；同时间按名称稳定兜底。 */
fun List<Entry>.byFresh(): List<Entry> =
    sortedWith(compareByDescending<Entry> { it.freshMs() }.thenBy { it.name.lowercase() })

@Serializable
data class EntryList(
    val path: String = "",
    val entries: List<Entry> = emptyList(),
    val total: Int = 0,
    @SerialName("next_offset") val nextOffset: Int? = null,
)

@Serializable
data class UploadStatus(
    val uploaded: Long = 0,
    val size: Long? = null,
    val exists: Boolean = false,
)

/** 服务端「下载到设备」任务的摘要（清单本身分页拉，避免一条 WS 消息几 MB）。 */
@Serializable
data class PushJobMeta(
    val id: Long = 0,
    val title: String = "",
    val root: String = "",
    val files: Int = 0,
    val dirs: Int = 0,
    @SerialName("total_bytes") val bytes: Long = 0,
    val created: Long = 0,
    val status: String = "",
    @SerialName("device_name") val deviceName: String = "",
)

/** 清单里的一项：服务端源路径 + 手机落盘相对路径。 */
@Serializable
data class PushItemMeta(
    val path: String = "",
    val dest: String = "",
    val name: String = "",
    val size: Long = 0,
    val mtime: Long = 0,
    @SerialName("is_dir") val isDir: Boolean = false,
)

@Serializable
data class PushItemsPage(
    val items: List<PushItemMeta> = emptyList(),
    val total: Int = 0,
    @SerialName("next_offset") val nextOffset: Int? = null,
)

/** 文件夹 / 多选下载的服务端清单（不打包）。 */
@Serializable
data class ManifestPage(
    val items: List<PushItemMeta> = emptyList(),
    val files: Int = 0,
    val dirs: Int = 0,
    @SerialName("total_bytes") val totalBytes: Long = 0,
)

/** 大文件分片上传会话状态；`done=true` 时同时带落盘回执。 */
@Serializable
data class PartsState(
    val session: String = "",
    val total: Long = 0,
    @SerialName("part_size") val partSize: Long = 0,
    val received: List<Long> = emptyList(),
    val done: Boolean = false,
    val path: String = "",
    val size: Long = 0,
    val sha256: String = "",
    val renamed: Boolean = false,
    val skipped: Boolean = false,
)

@Serializable
private data class PushCurrentResp(
    val job: PushJobMeta? = null,
    val queued: Int = 0,
    val online: Boolean = false,
)

@Serializable
private data class ManifestReq(val paths: List<String>)

@Serializable
private data class PushAckReq(
    val id: Long,
    val state: String,
    val reason: String = "",
    val failed: Int = 0,
    /** running 回执的实时进度：已完成文件数 / 已完成字节数（电脑端聊天框画进度条用） */
    val files: Long = 0,
    val bytes: Long = 0,
)

/** 上报「允许电脑直接发送文件」（手机设置里的勾选框）。 */
@Serializable
private data class PushPrefReq(val auto: Boolean)

/** 对服务端「等我同意」的下发任务表态。 */
@Serializable
private data class PushConsentReq(
    val id: Long,
    val accept: Boolean,
    val reason: String = "",
)

@Serializable
private data class PushConsentResp(val job: PushJobMeta? = null)

@Serializable
data class FileStat(
    val name: String = "",
    val path: String = "",
    @SerialName("is_dir") val isDir: Boolean = false,
    val size: Long = 0,
    val mtime: Long = 0,
    /** 创建时间（毫秒）。从旧目录复制进来的文件 mtime 很旧，但 created 是新的，排序用它兜底 */
    val created: Long = 0,
    val kind: String = "other",
    val etag: String = "",
    val readonly: Boolean = false,
)

@Serializable
data class TextFile(
    val path: String = "",
    val content: String = "",
    val encoding: String = "utf-8",
    val truncated: Boolean = false,
    val etag: String = "",
    val mtime: Long = 0,
    val size: Long = 0,
)

@Serializable
data class TextPut(val path: String, val content: String, val etag: String? = null)

@Serializable
data class FileRef(
    val path: String = "",
    val name: String = "",
    val size: Long = 0,
    val kind: String = "other",
)

/** 电脑「下发文件」卡片（kind=push）引用的任务摘要。 */
@Serializable
data class PushRef(
    val id: Long = 0,
    val title: String = "",
    val files: Int = 0,
    val dirs: Int = 0,
    val bytes: Long = 0,
    val root: String = "",
)

@Serializable
data class Message(
    val id: Long = 0,
    val ts: Long = 0,
    val from: String = "server",
    val device: String = "",
    val kind: String = "text",
    val text: String? = null,
    val file: FileRef? = null,
    /** kind=push 时指向电脑下发任务。 */
    val push: PushRef? = null,
)

@Serializable
data class MsgList(val messages: List<Message> = emptyList())

// ---------------------------------------------------------------- 设备互聊（v1.39）

@Serializable
data class PeerFileRef(
    val id: Long = 0,
    val name: String = "",
    val size: Long = 0,
)

@Serializable
data class PeerMsg(
    val id: Long = 0,
    val ts: Long = 0,
    val from: String = "",
    @SerialName("from_name") val fromName: String = "",
    val to: String = "",
    @SerialName("to_name") val toName: String = "",
    /** text | file */
    val kind: String = "text",
    val text: String? = null,
    val file: PeerFileRef? = null,
)

@Serializable
data class PeerInfo(
    val id: String = "",
    val name: String = "",
    val model: String = "",
    /** 对方是否允许接收其他设备发来的文件；false = 只能发消息 */
    @SerialName("accept_files") val acceptFiles: Boolean = false,
    val online: Boolean = false,
    @SerialName("last_seen") val lastSeen: Long = 0,
)

@Serializable
data class PeerState(
    @SerialName("self_id") val selfId: String = "",
    @SerialName("self_name") val selfName: String = "",
    val announce: Boolean = false,
    @SerialName("accept_files") val acceptFiles: Boolean = false,
    val peers: List<PeerInfo> = emptyList(),
)

@Serializable
data class PeerMsgList(
    @SerialName("self_id") val selfId: String = "",
    val peer: String = "",
    val messages: List<PeerMsg> = emptyList(),
    @SerialName("max_id") val maxId: Long = 0,
)

@Serializable
data class PeerSendReq(val to: String, val text: String)

@Serializable
data class PeerSendResp(val ok: Boolean = true, val message: PeerMsg)

@Serializable
data class PeerPrefReq(
    val announce: Boolean? = null,
    @SerialName("accept_files") val acceptFiles: Boolean? = null,
)

@Serializable
data class PeerFileStartReq(
    val to: String,
    val name: String,
    val size: Long,
    val mime: String = "",
)

@Serializable
data class PeerFileStartResp(
    val ok: Boolean = true,
    val id: Long = 0,
    val name: String = "",
    val size: Long = 0,
)

@Serializable
data class PeerFileFinishReq(val id: Long, val text: String = "")

@Serializable
data class PeerFileFinishResp(val ok: Boolean = true, val message: PeerMsg)

@Serializable
data class SendReq(val kind: String = "text", val text: String? = null, val path: String? = null)

/** 每个 HTTP 请求落一条运行日志（方法/路径/状态/耗时），失败连调用栈一起记。
 *  这只是故障排查用的本地日志，不改变请求本身。 */
private val httpLogInterceptor = okhttp3.Interceptor { chain ->
    val req = chain.request()
    val started = System.nanoTime()
    val target = buildString {
        append(req.url.encodedPath)
        req.url.encodedQuery?.let {
            append('?')
            append(it.take(240))
        }
    }
    try {
        val resp = chain.proceed(req)
        val ms = (System.nanoTime() - started) / 1_000_000
        HLog.i("HTTP", "${req.method} $target -> ${resp.code} ${ms}ms")
        resp
    } catch (e: IOException) {
        val ms = (System.nanoTime() - started) / 1_000_000
        HLog.e("HTTP", "${req.method} $target 失败（${ms}ms）", e)
        throw e
    }
}

class Api(
    var base: String = "",
    var token: String = "",
    tlsPin: String? = null,
    tlsDomain: String? = null,
) {
    /** 客户端签名密钥：每次配对都会下发。 */
    var clientKey: String = ""

    /** 证书指纹固定 + 续期时按域名校验公共 CA 链；探测阶段可为空（只观察，不信任）。 */
    private val tls = TlsPinTrust(tlsPin, tlsDomain)
    val observedTlsFp: String?
        get() = tls.observed
    /** 这次 TLS 放行是不是「公共 CA + 域名匹配」的续期证书（需要上层确认后更新指纹）。 */
    val tlsRenewed: Boolean
        get() = tls.caValidated
    var pin: String?
        get() = tls.expected
        set(v) {
            tls.expected = v?.trim()?.takeIf { it.isNotEmpty() }
        }
    fun setDomain(v: String?) {
        tls.domain = v?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
    }

    private val sslFactory by lazy { tls.sslContext().socketFactory }

    val client: OkHttpClient = OkHttpClient.Builder()
        // OkHttp 默认每主机只排 5 个请求；大文件要开 6~8 段 Range，别被客户端自己卡住。
        .dispatcher(okhttp3.Dispatcher().apply {
            maxRequests = 64
            maxRequestsPerHost = 16
        })
        .sslSocketFactory(sslFactory, tls)
        // 服务端证书是自签的，主机名/IP 可能随 DHCP 变化；信任完全由上面的指纹固定负责。
        .hostnameVerifier { _, session -> tls.verify(session) }
        .addInterceptor(httpLogInterceptor)
        // 严格客户端验证：对「方法 + 路径?查询 + 时间戳 + nonce」做 HMAC-SHA256。
        // 服务端开启后，只偷到 Bearer 令牌也无法伪造请求；WebSocket 握手同样走这里。
        .addInterceptor { chain ->
            // 客户端门禁：服务端只回应带 X-HC-Client 的 HTTPcore 客户端；
            // 浏览器/扫描器/curl 没有这个头，会直接收不到任何 HTTP 响应。
            val req = chain.request().newBuilder()
                .header("X-HC-Client", "2")
                .build()
            val key = clientKey
            if (key.isEmpty() || token.isEmpty()) {
                return@addInterceptor chain.proceed(req)
            }
            val ts = (System.currentTimeMillis() / 1000).toString()
            val nonce = UUID.randomUUID().toString().replace("-", "")
            val target = req.url.encodedPath + (req.url.encodedQuery?.let { "?$it" } ?: "")
            val msg = "${req.method}\n$target\n$ts\n$nonce"
            val mac = javax.crypto.Mac.getInstance("HmacSHA256")
            mac.init(
                javax.crypto.spec.SecretKeySpec(hexToBytes(key), "HmacSHA256"),
            )
            val sig = mac.doFinal(msg.toByteArray(Charsets.UTF_8))
                .joinToString("") { "%02x".format(it) }
            chain.proceed(
                req.newBuilder()
                    .header("X-HC-Ts", ts)
                    .header("X-HC-Nonce", nonce)
                    .header("X-HC-Sig", sig)
                    .build(),
            )
        }
        .connectTimeout(5, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(300, TimeUnit.SECONDS)
        // 心跳：服务端重启 / Wi-Fi 切网后能更快发现假连接并触发重连
        .pingInterval(20, TimeUnit.SECONDS)
        .retryOnConnectionFailure(true)
        .build()

    /** 打包上传/打包下载要等服务端先解压/压完才回第一个字节，60 秒读超时会误判断线。 */
    private val longClient: OkHttpClient by lazy {
        client.newBuilder().readTimeout(15, TimeUnit.MINUTES).build()
    }

    fun builder(path: String): Request.Builder {
        val full = path.startsWith("http://", ignoreCase = true) ||
            path.startsWith("https://", ignoreCase = true) ||
            path.startsWith("ws://", ignoreCase = true) ||
            path.startsWith("wss://", ignoreCase = true)
        // 防御：万一调用方传了完整 URL（含 WebSocket 地址），不要再拼一次 base。
        val url = if (full) path else base.trimEnd('/') + path
        return Request.Builder().url(url).apply {
            if (token.isNotEmpty()) header("Authorization", "Bearer $token")
        }
    }

    fun rawUrl(path: String): String = "$base/api/fs/raw?path=${enc(path)}"
    private fun wsBase(): String {
        val b = base.trim().trimEnd('/')
        return when {
            b.startsWith("https://", ignoreCase = true) -> "wss://" + b.substring(8)
            b.startsWith("http://", ignoreCase = true) -> "ws://" + b.substring(7)
            b.startsWith("wss://", ignoreCase = true) || b.startsWith("ws://", ignoreCase = true) -> b
            else -> "wss://" + b.removePrefix("//")
        }
    }
    fun wsUrl(): String = wsBase() + "/api/ws"
    /** 远程桌面和主 WebSocket 同一个端口、同一套 TLS/令牌/签名。 */
    fun remoteWsUrl(): String = wsBase() + "/api/remote/ws"
    /** 构造 WebSocket 握手请求（带 Bearer；客户端签名由拦截器统一加）。 */
    fun wsBuilder(path: String): Request.Builder {
        val p = if (path.startsWith("/")) path else "/$path"
        return Request.Builder().url(wsBase() + p).apply {
            if (token.isNotEmpty()) header("Authorization", "Bearer $token")
        }
    }

    private suspend fun <T> exec(r: Request, parse: (String) -> T): T = withContext(Dispatchers.IO) {
        client.newCall(r).execute().use { resp ->
            val body = resp.body?.string() ?: ""
            if (!resp.isSuccessful) throw ApiException(resp.code, body)
            parse(body)
        }
    }

    suspend fun info(): ServerInfo =
        // 走 builder：已配对时带 Bearer（以及设备签名），服务端才会下发远程入口/远程密钥。
        exec(builder("/api/info").get().build()) { HcJson.decodeFromString(it) }

    /** 发起配对：服务端开启「电脑端确认」时返回 pending + req，需要轮询 pairStatus。 */
    suspend fun pair(code: String, name: String, mac: String?): PairResult {
        val body = HcJson.encodeToString(PairReq.serializer(), PairReq(code, name, mac))
        val req = builder("/api/pair")
            .post(body.toRequestBody("application/json".toMediaType())).build()
        return exec(req) { HcJson.decodeFromString(it) }
    }

    /** 异地配对：不在同一局域网时用电脑「安全」页显示的远程访问密钥直接换令牌。 */
    suspend fun pairRemote(key: String, name: String, mac: String?): PairResult {
        val body = HcJson.encodeToString(
            RemotePairReq.serializer(),
            RemotePairReq(key = key, name = name, macHash = mac),
        )
        val req = builder("/api/pair/remote")
            .post(body.toRequestBody("application/json".toMediaType())).build()
        return exec(req) { HcJson.decodeFromString(it) }
    }

    suspend fun pairStatus(req: String): PairResult =
        exec(builder("/api/pair/status?req=${enc(req)}").get().build()) { HcJson.decodeFromString(it) }

    /** 修改本机设备名称（设备自定义名称，服务端保证唯一）。 */
    suspend fun renameDevice(name: String): DeviceRenameResp {
        val body = HcJson.encodeToString(DeviceRenameReq.serializer(), DeviceRenameReq(name))
        val req = builder("/api/device/rename")
            .post(body.toRequestBody("application/json".toMediaType())).build()
        return exec(req) { HcJson.decodeFromString(it) }
    }

    /** 远程桌面状态：总开关/本设备是否被允许/屏幕尺寸/多显示器。 */
    suspend fun remoteInfo(): RemoteInfo =
        exec(builder("/api/remote/info").get().build()) { HcJson.decodeFromString(it) }

    suspend fun list(path: String, sort: String = "new"): EntryList =
        exec(builder("/api/fs/list?path=${enc(path)}&sort=${enc(sort)}").get().build()) { HcJson.decodeFromString(it) }

    /** 分类浏览：recent/image/video/archive/text/package */
    suspend fun category(kind: String, limit: Int = 300): EntryList =
        exec(builder("/api/fs/category?kind=${enc(kind)}&limit=$limit").get().build()) { HcJson.decodeFromString(it) }

    /** 在共享目录里按文件名/路径搜索 */
    suspend fun search(query: String, limit: Int = 300): EntryList =
        exec(builder("/api/fs/search?q=${enc(query)}&limit=$limit").get().build()) { HcJson.decodeFromString(it) }

    suspend fun stat(path: String): FileStat =
        exec(builder("/api/fs/stat?path=${enc(path)}").get().build()) { HcJson.decodeFromString(it) }

    /** 服务端文件的 SHA-256（下载后核对用；服务端按大小+mtime 缓存）。
     *  大文件现算可能超过普通 60s 读超时，所以用 longClient；传 token 后可被取消。 */
    suspend fun fileHash(path: String, token: CancelToken? = null): String = withContext(Dispatchers.IO) {
        val call = longClient.newCall(builder("/api/fs/hash?path=${enc(path)}").get().build())
        token?.attach(call)
        try {
            call.execute().use { resp ->
                val body = resp.body?.string() ?: ""
                if (!resp.isSuccessful) throw ApiException(resp.code, body)
                JSONObject(body).optString("sha256")
            }
        } catch (e: java.io.IOException) {
            token.throwIfStopped(e)
        } finally {
            token?.detach(call)
        }
    }

    suspend fun uploadStatus(path: String): UploadStatus =
        exec(builder("/api/fs/upload/status?path=${enc(path)}").get().build()) { HcJson.decodeFromString(it) }

    // ---------------------------------------------------------- 电脑下发到手机

    /** 服务端当前发给这台设备的队头任务；`queued` 是还没发完的任务数。 */
    suspend fun pushCurrent(): Pair<PushJobMeta?, Int> =
        exec(builder("/api/push/current").get().build()) { body ->
            val r = HcJson.decodeFromString<PushCurrentResp>(body)
            r.job to r.queued
        }

    /** 分页拉取任务清单（几千个文件也不会一条 WS/JSON 撑爆内存）。 */
    suspend fun pushItems(id: Long, offset: Int = 0, limit: Int = 500): PushItemsPage =
        exec(
            builder("/api/push/items?id=$id&offset=$offset&limit=$limit").get().build()
        ) { body ->
            HcJson.decodeFromString<PushItemsPage>(body)
        }

    /** 回执：running / done / partial / failed / cancelled。 */
    suspend fun pushAck(
        id: Long,
        state: String,
        reason: String = "",
        failed: Int = 0,
        files: Long = 0,
        bytes: Long = 0,
    ) {
        val body = HcJson.encodeToString(
            PushAckReq.serializer(),
            PushAckReq(id = id, state = state, reason = reason, failed = failed, files = files, bytes = bytes),
        )
        exec(
            builder("/api/push/ack").post(body.toRequestBody("application/json".toMediaType())).build()
        ) { }
    }

    /** 上报「允许电脑直接下发文件」：false 之后电脑下发会先让手机确认。 */
    suspend fun pushPref(auto: Boolean) {
        val body = HcJson.encodeToString(PushPrefReq.serializer(), PushPrefReq(auto = auto))
        exec(
            builder("/api/push/pref").post(body.toRequestBody("application/json".toMediaType())).build()
        ) { }
    }

    /** 对「等同意」的下发任务表态：true = 接受并开始下载，false = 拒绝。 */
    suspend fun pushConsent(id: Long, accept: Boolean, reason: String = ""): PushJobMeta? {
        val body = HcJson.encodeToString(
            PushConsentReq.serializer(),
            PushConsentReq(id = id, accept = accept, reason = reason),
        )
        return exec(
            builder("/api/push/consent").post(body.toRequestBody("application/json".toMediaType())).build()
        ) { b -> HcJson.decodeFromString<PushConsentResp>(b).job }
    }

    // ---------------------------------------------------------- 手动断开 / 重连（v1.39）

    /** 手动断开：只掐连接，配对信息保留；服务端记住断开状态直到手动重连。 */
    suspend fun connectionDisconnect() {
        exec(
            builder("/api/connection/disconnect")
                .post("{}".toRequestBody("application/json".toMediaType())).build()
        ) { }
    }

    /** 手动重新连接：清除服务端的断开标志。 */
    suspend fun connectionReconnect() {
        exec(
            builder("/api/connection/reconnect")
                .post("{}".toRequestBody("application/json".toMediaType())).build()
        ) { }
    }

    // ---------------------------------------------------------- 设备互聊（v1.39）

    suspend fun peerState(): PeerState =
        exec(builder("/api/peer/state").get().build()) { HcJson.decodeFromString(it) }

    suspend fun peerPref(announce: Boolean? = null, acceptFiles: Boolean? = null): PeerState {
        val body = HcJson.encodeToString(
            PeerPrefReq.serializer(),
            PeerPrefReq(announce = announce, acceptFiles = acceptFiles),
        )
        return exec(
            builder("/api/peer/pref")
                .post(body.toRequestBody("application/json".toMediaType())).build()
        ) { HcJson.decodeFromString(it) }
    }

    suspend fun peerMessages(peer: String, after: Long? = null, limit: Int = 200): PeerMsgList {
        val q = StringBuilder("peer=${enc(peer)}&limit=$limit")
        if (after != null && after > 0) q.append("&after=$after")
        return exec(builder("/api/peer/messages?$q").get().build()) { HcJson.decodeFromString(it) }
    }

    suspend fun peerSend(to: String, text: String): PeerMsg {
        val body = HcJson.encodeToString(PeerSendReq.serializer(), PeerSendReq(to = to, text = text))
        return exec(
            builder("/api/peer/send")
                .post(body.toRequestBody("application/json".toMediaType())).build()
        ) { HcJson.decodeFromString<PeerSendResp>(it).message }
    }

    suspend fun peerFileStart(to: String, name: String, size: Long, mime: String = ""): PeerFileStartResp {
        val body = HcJson.encodeToString(
            PeerFileStartReq.serializer(),
            PeerFileStartReq(to = to, name = name, size = size, mime = mime),
        )
        return exec(
            builder("/api/peer/files/start")
                .post(body.toRequestBody("application/json".toMediaType())).build()
        ) { HcJson.decodeFromString(it) }
    }

    /** 流式上传设备间文件（每 1 MiB 回调进度），使用长超时客户端。 */
    suspend fun peerFilePut(
        id: Long,
        file: File,
        offset: Long = 0,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ) = withContext(Dispatchers.IO) {
        val total = file.length()
        val reqBody = object : RequestBody() {
            override fun contentType() = "application/octet-stream".toMediaType()
            override fun contentLength(): Long = (total - offset).coerceAtLeast(0)
            override fun writeTo(sink: BufferedSink) {
                FileInputStream(file).use { ins ->
                    var skipped = 0L
                    while (skipped < offset) {
                        val s = ins.skip(offset - skipped)
                        if (s <= 0) break
                        skipped += s
                    }
                    val buf = ByteArray(256 * 1024)
                    var sent = offset
                    var lastTick = 0L
                    while (true) {
                        val n = ins.read(buf)
                        if (n <= 0) break
                        sink.write(buf, 0, n)
                        sent += n
                        val now = System.currentTimeMillis()
                        if (now - lastTick >= 250 || sent >= total) {
                            lastTick = now
                            onProgress(sent, total)
                        }
                    }
                    sink.flush()
                }
            }
        }
        val req = builder("/api/peer/files/$id?offset=$offset").put(reqBody).build()
        longClient.newCall(req).execute().use { resp ->
            val txt = resp.body?.string() ?: ""
            if (!resp.isSuccessful) throw ApiException(resp.code, txt)
        }
    }

    suspend fun peerFileFinish(id: Long, text: String = ""): PeerMsg {
        val body = HcJson.encodeToString(
            PeerFileFinishReq.serializer(),
            PeerFileFinishReq(id = id, text = text),
        )
        return exec(
            builder("/api/peer/files/finish")
                .post(body.toRequestBody("application/json".toMediaType())).build()
        ) { HcJson.decodeFromString<PeerFileFinishResp>(it).message }
    }

    /** 设备间文件下载地址（走 /api/peer/files/{id}，支持 Range 续传）。 */
    fun peerFileUrl(id: Long): String = base.trimEnd('/') + "/api/peer/files/$id"

    /** 文件夹 / 多选下载的文件清单：服务端不打包，手机逐文件下载并断点续传。 */
    suspend fun manifest(paths: List<String>): ManifestPage {
        val body = HcJson.encodeToString(ManifestReq.serializer(), ManifestReq(paths))
        return exec(
            builder("/api/fs/manifest")
                .post(body.toRequestBody("application/json".toMediaType()))
                .build()
        ) { text -> HcJson.decodeFromString<ManifestPage>(text) }
    }

    suspend fun readText(path: String): TextFile =
        exec(builder("/api/fs/text?path=${enc(path)}").get().build()) { HcJson.decodeFromString(it) }

    suspend fun writeText(path: String, content: String, etag: String?): FileStat {
        val body = HcJson.encodeToString(TextPut.serializer(), TextPut(path, content, etag))
        val req = builder("/api/fs/text").put(body.toRequestBody("application/json".toMediaType())).build()
        return exec(req) { HcJson.decodeFromString(it) }
    }

    suspend fun sendText(text: String): Message {
        val body = HcJson.encodeToString(SendReq.serializer(), SendReq("text", text, null))
        val req = builder("/api/msg/send").post(body.toRequestBody("application/json".toMediaType())).build()
        return exec(req) { HcJson.decodeFromString(it) }
    }

    /**
     * 文件消息：把共享目录里的文件作为一条消息发到聊天框（v1.37）。
     *
     * 「文件管理器 → 分享到 HTTPcore」会先把选中的文件上传到共享目录，
     * 再用这个接口在消息框里留一条可点击的文件消息（和拍照上传图片同一条链路）。
     */
    suspend fun sendFile(path: String): Message {
        val body = HcJson.encodeToString(SendReq.serializer(), SendReq("file", null, path))
        val req = builder("/api/msg/send").post(body.toRequestBody("application/json".toMediaType())).build()
        return exec(req) { HcJson.decodeFromString(it) }
    }

    suspend fun messages(limit: Int = 200): MsgList =
        exec(builder("/api/msg/list?limit=$limit").get().build()) { HcJson.decodeFromString(it) }

    suspend fun deleteMessage(id: Long) {
        val req = builder("/api/msg/delete")
            .post("{\"id\":$id}".toRequestBody("application/json".toMediaType())).build()
        exec(req) { }
    }

    suspend fun clearMessages(): Int {
        val req = builder("/api/msg/clear").post(ByteArray(0).toRequestBody()).build()
        return exec(req) { HcJson.decodeFromString<ClearResp>(it).cleared }
    }

    suspend fun mkdir(path: String) {
        val req = builder("/api/fs/mkdir")
            .post("{\"path\":\"${esc(path)}\"}".toRequestBody("application/json".toMediaType())).build()
        exec(req) { }
    }

    suspend fun delete(path: String) {
        val req = builder("/api/fs/delete")
            .post("{\"paths\":[\"${esc(path)}\"]}".toRequestBody("application/json".toMediaType())).build()
        exec(req) { }
    }

    suspend fun deleteMany(paths: List<String>) {
        val arr = paths.joinToString(",") { "\"${esc(it)}\"" }
        val req = builder("/api/fs/delete")
            .post("{\"paths\":[$arr]}".toRequestBody("application/json".toMediaType())).build()
        exec(req) { }
    }

    suspend fun rename(from: String, to: String) {
        val body = "{\"from\":\"${esc(from)}\",\"to\":\"${esc(to)}\"}"
        val req = builder("/api/fs/rename").post(body.toRequestBody("application/json".toMediaType())).build()
        exec(req) { }
    }

    /** 直接上传一个本地文件（缓存回退/批量包用）。 */
    suspend fun upload(
        path: String,
        file: File,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
        token: CancelToken? = null,
    ): UploadReceipt = upload(path, FileUploadSource(file), onProgress, token)

    /**
     * 分块上传，支持断点续传：先向服务端查询上次中断的偏移，再从中断处继续。
     * [source] 可以是缓存文件，也可以是 SAF/相册 URI —— 后者直接边读边传，
     * 不再先把整个大文件复制进 App 缓存（大文件上传的「前摇」主要就是那次复制）。
     * onProgress 在 IO 线程回调，调用方需自行切回主线程更新 UI。
     */
    suspend fun upload(
        path: String,
        source: UploadSource,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
        token: CancelToken? = null,
        onConflict: String = "rename",
    ): UploadReceipt =
        withContext(Dispatchers.IO) {
            val total = source.length
            token?.check()
            // 以前先整文件读一遍算 SHA-256（1.7GB 要先干等一次全量读）；
            // 现在改成边传边算：最后一个块本来就要本地读，顺手把摘要收尾，
            // 仍然在最后一个请求上带 X-Hc-Sha256，服务端照样能落盘前拦坏内容。
            var offset = try {
                val st = uploadStatus(path)
                if (st.uploaded in 1 until total) st.uploaded else 0L
            } catch (e: Exception) {
                // 关键：断网/切 Wi-Fi 时 uploadStatus 会失败。以前这里吞掉异常并从 0 开始，
                // 服务端看到 offset=0 就把已有的 .hcupload 截断——用户看到的就是「换网从头传」。
                // 网络类失败必须抛出去，让队列保留任务，等连接恢复后重新查询已有偏移。
                if (e is IOException || (e is ApiException && e.code >= 500)) throw e
                0L
            }
            val md = if (offset == 0L) {
                MessageDigest.getInstance("SHA-256")
            } else {
                // 续传：只把已上传的那段补进摘要（通常远小于整文件），后面继续累加。
                digestPrefix(source, offset)
            }
            var localSha: String? = null
            var receipt: UploadReceipt? = null
            while (offset < total) {
                token?.check()
                val end = minOf(offset + CHUNK_BYTES, total)
                val len = end - offset
                val last = end >= total
                val body: RequestBody
                if (last) {
                    // 最后一块读进内存（最多 8 MiB），先算出整文件摘要再发请求：
                    // 摘要放在 header 里，服务端落盘前就能核对，不需要客户端先全量预读。
                    val bytes = readRange(source, offset, len)
                    synchronized(md) {
                        md.update(bytes)
                        localSha = md.digest().joinToString("") { "%02x".format(it) }
                    }
                    body = bytes.toRequestBody()
                } else {
                    body = ChunkedUploadBody(source, offset, len, md, token)
                }
                // 注意：builder() 会自己拼 base，这里只能传相对路径。
                // 旧代码传了带 base 的完整 URL，拼成 http://ip:48620http://... 才报
                // IllegalArgumentException: Invalid URL port "48620http:"。
                val rel = "/api/fs/upload?path=${enc(path)}&offset=$offset&total=$total&on_conflict=$onConflict"
                val rb = builder(rel).post(body)
                val sha = localSha
                if (sha != null) rb.header("X-Hc-Sha256", sha)
                val req = rb.build()
                val call = client.newCall(req)
                token?.attach(call)
                try {
                    call.execute().use { resp ->
                        val text = resp.body?.string() ?: ""
                        if (!resp.isSuccessful) throw ApiException(resp.code, text)
                        if (last) {
                            receipt = runCatching {
                                val o = HcJson.decodeFromString<UploadDone>(text)
                                if (o.done) {
                                    UploadReceipt(
                                        path = o.path.ifEmpty { path },
                                        size = if (o.size > 0) o.size else total,
                                        sha256 = o.sha256,
                                        renamed = o.renamed,
                                        skipped = o.skipped,
                                    )
                                } else {
                                    null
                                }
                            }.getOrNull()
                        }
                    }
                } finally {
                    token?.detach(call)
                }
                token?.check()
                offset = end
                onProgress(offset, total)
            }
            // 断点续传时如果服务端早就收齐了（一字节都不用发），回执要单独问
            val r = receipt ?: UploadReceipt(path = path, size = total, sha256 = "")
            val serverSha = r.sha256.ifEmpty { runCatching { fileHash(r.path) }.getOrDefault("") }
            if (localSha != null && serverSha.isNotEmpty() && !serverSha.equals(localSha, ignoreCase = true)) {
                // 服务端已经落盘了坏内容：删掉它，别让它留在共享目录里
                runCatching { cancelUpload(r.path, true) }
                throw ChecksumException(
                    "上传校验失败：本地 $localSha / 服务端 $serverSha，文件可能已损坏，请重试",
                    r.path,
                )
            }
            r.copy(sha256 = serverSha.ifEmpty { localSha ?: "" })
        }

    /** 取消单个文件上传：清服务端 `.hcupload` 临时文件；deleteFinal=true 时连最终文件一起删。 */
    suspend fun cancelUpload(path: String, deleteFinal: Boolean) {
        val rel = "/api/fs/upload/cancel?path=${enc(path)}" + if (deleteFinal) "&delete_final=true" else ""
        val req = builder(rel).post(ByteArray(0).toRequestBody()).build()
        exec(req) { }
    }

    /**
 * 大文件多连接分片上传（v1.32）。
 *
 * 服务端把目标文件预分配好，每片写到自己的偏移并留一个完成标记；
 * commit 只 rename，不复制。断网/切 Wi-Fi 后再次调用会先查 received，
 * 只补没传完的片，不会从头来。
 */
suspend fun partsStart(
        path: String,
        total: Long,
        partSize: Long,
        session: String,
        onConflict: String = "rename",
    ): PartsState = exec(
        builder(
            "/api/fs/upload/parts/start?session=$session&path=${enc(path)}" +
                "&total=$total&part_size=$partSize&on_conflict=$onConflict"
        ).post(ByteArray(0).toRequestBody()).build()
    ) { HcJson.decodeFromString(it) }

    suspend fun partsStatus(session: String): PartsState =
        exec(builder("/api/fs/upload/parts/status?session=$session").get().build()) {
            HcJson.decodeFromString(it)
        }

    suspend fun partsCommit(session: String): PartsState =
        exec(
            builder("/api/fs/upload/parts/commit?session=$session")
                .post(ByteArray(0).toRequestBody())
                .build()
        ) { HcJson.decodeFromString(it) }

    suspend fun partsCancel(session: String) {
        runCatching {
            exec(
                builder("/api/fs/upload/parts/cancel?session=$session")
                    .post(ByteArray(0).toRequestBody())
                    .build()
            ) { }
        }
    }

    private suspend fun uploadOnePart(
        session: String,
        index: Long,
        offset: Long,
        length: Long,
        source: UploadSource,
        token: CancelToken?,
        onRead: (Long) -> Unit,
    ) {
        val body = ChunkedUploadBody(source, offset, length, null, token, onRead)
        val req = builder(
            "/api/fs/upload/part?session=$session&index=$index&offset=$offset&length=$length"
        ).post(body).build()
        val call = client.newCall(req)
        token?.attach(call)
        try {
            call.execute().use { resp ->
                if (!resp.isSuccessful) {
                    throw ApiException(resp.code, resp.body?.string() ?: "")
                }
            }
        } finally {
            token?.detach(call)
        }
    }

    /**
     * 把一个文件切成多片并发上传。`concurrency` 是本次允许的连接数（外网默认 2）。
     * 片大小 8 MiB；进度按所有片已读字节汇总，重试时以服务端 received 为准。
     */
    suspend fun uploadParallel(
        path: String,
        source: UploadSource,
        total: Long,
        session: String,
        concurrency: Int,
        token: CancelToken? = null,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
        onConflict: String = "rename",
    ): UploadReceipt = withContext(Dispatchers.IO) {
        val partSize = CHUNK_BYTES
        val count = ((total + partSize - 1) / partSize).toInt().coerceAtLeast(1)
        val st = partsStart(path, total, partSize, session, onConflict)
        if (st.done) {
            return@withContext UploadReceipt(
                path = st.path.ifEmpty { path },
                size = if (st.size > 0) st.size else total,
                sha256 = st.sha256,
                renamed = st.renamed,
                skipped = st.skipped,
            )
        }
        val missing = (0 until count).filter { idx -> st.received.none { it == idx.toLong() } }
        if (missing.isNotEmpty()) {
            val progress = Array(count) { java.util.concurrent.atomic.AtomicLong(0) }
            val gate = java.util.concurrent.atomic.AtomicLong(0)
            val report: (Long, Int) -> Unit = { n, idx ->
                progress[idx].addAndGet(n)
                val now = System.currentTimeMillis()
                if (now - gate.get() >= 120 || n <= 0) {
                    gate.set(now)
                    val done = progress.sumOf { it.get() }
                    onProgress(done.coerceAtMost(total), total)
                }
            }
            coroutineScope {
                val q = Channel<Int>(Channel.UNLIMITED)
                missing.forEach { q.trySend(it) }
                q.close()
                val workers = minOf(concurrency.coerceAtLeast(1), missing.size)
                repeat(workers) {
                    launch(Dispatchers.IO) {
                        for (idx in q) {
                            token?.check()
                            val off = idx.toLong() * partSize
                            val len = minOf(partSize, total - off)
                            uploadOnePart(
                                session, idx.toLong(), off, len, source, token,
                            ) { partRead -> report(partRead, idx) }
                        }
                    }
                }
            }
        }
        val rc = partsCommit(session)
        if (!rc.done) throw IOException("服务端没有确认分片上传完成")
        onProgress(total, total)
        UploadReceipt(
            path = rc.path.ifEmpty { path },
            size = if (rc.size > 0) rc.size else total,
            sha256 = rc.sha256,
            renamed = rc.renamed,
            skipped = rc.skipped,
        )
    }

    /** 拉取原始内容（图片/文本预览）。 */
    suspend fun bytes(path: String, maxBytes: Long = 96L * 1024 * 1024): ByteArray = withContext(Dispatchers.IO) {
        client.newCall(builder("/api/fs/raw?path=${enc(path)}").get().build()).execute().use { resp ->
            if (!resp.isSuccessful) throw ApiException(resp.code, "")
            val body = resp.body ?: throw ApiException(0, "空响应")
            val len = body.contentLength()
            if (len > maxBytes) throw ApiException(413, "文件过大，无法预览")
            body.bytes()
        }
    }

    /**
     * 直接写进已经开好的输出流（「下载」里预建的 MediaStore 文件）。
     *
     * 单文件下载的大头往往是「下载完再从缓存抄进 下载/」那一遍：3 GB 要再写 3 GB。
     * 这条路径让网络字节直接就位，全程只写一次。不支持续传——中断时调用方删掉
     * 这条 MediaStore 记录，退回 [downloadResume] 那条可续传的缓存路径。
     * 返回写入的字节数；摘要对不上会抛 [ChecksumException]。
     */
    suspend fun downloadToStream(
        urlPath: String,
        out: OutputStream,
        token: CancelToken? = null,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
        verifyPath: String? = null,
        onPhase: ((String) -> Unit)? = null,
    ): Long = withContext(Dispatchers.IO) {
        token?.check()
        val req = builder(urlPath).get().build()
        val call = longClient.newCall(req)
        token?.attach(call)
        var md: MessageDigest? = null
        var want: String? = null
        var written = 0L
        var expected = -1L
        try {
            call.execute().use { resp ->
                if (!resp.isSuccessful) throw ApiException(resp.code, "")
                val total = resp.body?.contentLength() ?: -1L
                expected = total
                want = resp.header("X-Hc-Sha256")
                md = if (verifyPath != null || !want.isNullOrEmpty()) {
                    MessageDigest.getInstance("SHA-256")
                } else {
                    null
                }
                resp.body!!.byteStream().use { input ->
                    val buf = ByteArray(256 * 1024)
                    while (true) {
                        token?.check()
                        val n = input.read(buf)
                        if (n <= 0) break
                        out.write(buf, 0, n)
                        md?.update(buf, 0, n)
                        written += n
                        onProgress(written, total)
                    }
                }
            }
            token?.check()
            out.flush()
        } catch (e: java.io.IOException) {
            token.throwIfStopped(e)
        } finally {
            token?.detach(call)
        }
        // 和缓存路径同一套核对规则：有响应头就用响应头，没有才回退问服务端
        if (want.isNullOrEmpty() && verifyPath != null) {
            // 服务端没缓存摘要时要现算（大文件会慢）：明确告诉界面「在核对」，别停在 100%
            onPhase?.invoke("校验中")
        }
        val wantSha = want ?: verifyPath?.let { runCatching { fileHash(it, token) }.getOrDefault("") }
        if (!wantSha.isNullOrEmpty() && md != null) {
            val got = md!!.digest().joinToString("") { "%02x".format(it) }
            if (!wantSha.equals(got, ignoreCase = true)) {
                throw ChecksumException("下载校验失败：服务端 $wantSha / 本地 $got，文件可能已损坏", verifyPath ?: "")
            }
        }
        if (expected > 0 && written != expected) {
            throw IOException("下载不完整：$written/$expected 字节")
        }
        written
    }

    /**
     * 单条 Range 连接写进已经打开的 [raf]（多段并发下载共用同一个目标文件）。
     * 返回服务端顺带给的整文件 SHA-256（没有则 null）。
     * 服务端返回 200 说明 Range 没生效，必须报错，不能把整文件写到段偏移上。
     */
    internal suspend fun downloadRangeTo(
        urlPath: String,
        raf: RandomAccessFile,
        start: Long,
        endExclusive: Long,
        token: CancelToken? = null,
        onBytes: (Long) -> Unit = {},
    ): String? = withContext(Dispatchers.IO) {
        token?.check()
        val req = builder(urlPath).get()
            .header("Range", "bytes=$start-${endExclusive - 1}")
            .build()
        val call = longClient.newCall(req)
        token?.attach(call)
        var sha: String? = null
        try {
            call.execute().use { resp ->
                if (resp.code == 200) throw IOException("服务端不支持 Range，分段下载中止")
                if (resp.code == 416) throw ApiException(416, "Range 无效")
                if (!resp.isSuccessful) throw ApiException(resp.code, resp.body?.string() ?: "")
                sha = resp.header("X-Hc-Sha256")
                resp.body!!.byteStream().use { input ->
                    val buf = ByteArray(256 * 1024)
                    var pos = start
                    while (true) {
                        token?.check()
                        val n = input.read(buf)
                        if (n <= 0) break
                        if (pos + n > endExclusive) throw IOException("分段响应超出范围")
                        raf.seek(pos)
                        raf.write(buf, 0, n)
                        pos += n
                        onBytes(n.toLong())
                    }
                }
            }
            sha
        } catch (e: java.io.IOException) {
            token.throwIfStopped(e)
        } finally {
            token?.detach(call)
        }
    }

    /**
     * 流式下载到文件，支持断点续传：目标用 .part 临时文件，已存在则带 Range 续传。
     * 返回最终大小。onProgress 在 IO 线程回调。
     * [partFile] 可指定临时文件（直写「下载」时用带序号的隐藏名，避免和用户文件撞车）。
     */
    suspend fun downloadResume(
        urlPath: String,
        dest: File,
        token: CancelToken? = null,
        partFile: File? = null,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
        /// 传了服务端相对路径就做 SHA-256 校验（下载到的文件对不上就删掉并抛 ChecksumException）
        verifyPath: String? = null,
        onPhase: ((String) -> Unit)? = null,
    ): Long = withContext(Dispatchers.IO) {
        val part = partFile ?: File(dest.parentFile, dest.name + ".part")
        dest.parentFile?.mkdirs()
        token?.check()
        var start = if (part.exists()) part.length() else 0L
        // 边下边算的摘要，以及服务端在响应头里顺带给的摘要（有就不用再 /api/fs/hash）
        var downloadMd: MessageDigest? = null
        var wantSha: String? = null
        // 整文件长度（含续传前缀）；-1 = 服务端流式响应没给 Content-Length（打包下载）
        var expected = -1L
        val req = builder(urlPath).get().apply { if (start > 0) header("Range", "bytes=$start-") }.build()
        val call = longClient.newCall(req)
        token?.attach(call)
        try {
            call.execute().use { resp ->
                if (resp.code == 416) {
                    // 范围无效：从头来
                    part.delete()
                    start = 0
                    token?.check()
                    val call2 = longClient.newCall(builder(urlPath).get().build())
                    token?.attach(call2)
                    try {
                        call2.execute().use { r2 ->
                            if (!r2.isSuccessful) throw ApiException(r2.code, "")
                            val total = r2.body?.contentLength() ?: -1
                            expected = total
                            val want = r2.header("X-Hc-Sha256")
                            val md = if (verifyPath != null || !want.isNullOrEmpty()) {
                                MessageDigest.getInstance("SHA-256")
                            } else {
                                null
                            }
                            RandomAccessFile(part, "rw").use { raf ->
                                raf.setLength(0)
                                r2.body!!.byteStream().use { input ->
                                    val buf = ByteArray(256 * 1024)
                                    var done = 0L
                                    while (true) {
                                        token?.check()
                                        val n = input.read(buf)
                                        if (n <= 0) break
                                        raf.write(buf, 0, n)
                                        md?.update(buf, 0, n)
                                        done += n
                                        onProgress(done, total)
                                    }
                                }
                            }
                            if (want.isNullOrEmpty() && verifyPath != null) {
                                onPhase?.invoke("校验中")
                            }
                            val wantSha2 = want
                                ?: verifyPath?.let { runCatching { fileHash(it, token) }.getOrDefault("") }
                            checkDownloaded(part, md, wantSha2, verifyPath)
                        }
                    } finally {
                        token?.detach(call2)
                    }
                    token?.check()
                    if (dest.exists()) dest.delete()
                    if (!part.renameTo(dest)) {
                        FileInputStream(part).use { ins ->
                            FileOutputStream(dest).use { outs -> ins.copyTo(outs) }
                        }
                        runCatching { part.delete() }
                    }
                    val len = dest.length()
                    if (expected > 0 && len != expected) {
                        runCatching { dest.delete() }
                        throw IOException("下载不完整：$len/$expected 字节")
                    }
                    return@withContext len
                }
                if (!resp.isSuccessful) throw ApiException(resp.code, "")
                // 只有 206 才是真正的续传；服务端忽略 Range 返回 200 时必须从头写，否则会拼坏文件
                val continuing = resp.code == 206
                val base = if (continuing) start else 0L
                if (!continuing) {
                    part.delete()
                    part.createNewFile()
                }
                val total = resp.body?.contentLength()?.let { if (it > 0) it + base else -1 } ?: -1
                expected = total
                // 边下边算：下完直接拿摘要核对，不再把整个文件从头读第二遍。
                // 没有响应头、也没有 verifyPath（例如文件夹 zip）时压根不建 hasher：
                // 几 GB 的 SHA-256 是白烧 CPU，还会拖慢下载。
                wantSha = resp.header("X-Hc-Sha256")
                val needMd = verifyPath != null || !wantSha.isNullOrEmpty()
                val md = if (needMd) MessageDigest.getInstance("SHA-256") else null
                if (base > 0 && md != null) seedDigestFrom(part, base, md)
                RandomAccessFile(part, "rw").use { raf ->
                    raf.seek(base)
                    resp.body!!.byteStream().use { input ->
                        val buf = ByteArray(256 * 1024)
                        var done = base
                        while (true) {
                            token?.check()
                            val n = input.read(buf)
                            if (n <= 0) break
                            raf.write(buf, 0, n)
                            md?.update(buf, 0, n)
                            done += n
                            onProgress(done, total)
                        }
                    }
                }
                downloadMd = md
            }
            token?.check()
            // 先校验再改名：校验失败只删 .part，不会把「下载」目录里原有的同名文件搞丢。
            if (downloadMd != null) {
                if (wantSha.isNullOrEmpty() && verifyPath != null) {
                    // 服务端没有现成摘要，要现算大文件哈希：界面切到「校验中」，
                    // 避免 100% 之后长时间不动像卡死。
                    onPhase?.invoke("校验中")
                }
                val want = wantSha ?: verifyPath?.let { runCatching { fileHash(it, token) }.getOrDefault("") }
                checkDownloaded(part, downloadMd, want, verifyPath)
            }
            if (dest.exists()) dest.delete()
            if (!part.renameTo(dest)) {
                FileInputStream(part).use { ins ->
                    FileOutputStream(dest).use { outs -> ins.copyTo(outs) }
                }
                runCatching { part.delete() }
            }
            val len = dest.length()
            // 有 Content-Length 就必须一字节不差；流式 zip 没有长度，交给解压去发现坏包。
            if (expected > 0 && len != expected) {
                runCatching { dest.delete() }
                throw IOException("下载不完整：$len/$expected 字节")
            }
            len
        } catch (e: PausedException) {
            throw e
        } catch (e: java.io.IOException) {
            token.throwIfStopped(e)
        } catch (e: Exception) {
            runCatching { part.delete() }
            throw e
        } finally {
            token?.detach(call)
        }
    }
}

@Serializable
data class ClearResp(val cleared: Int = 0)

class ApiException(val code: Int, val body: String) : Exception("HTTP $code $body")

/** 从 {"error":{"code":"...","message":"..."}} 里取错误码。 */
private fun errorCodeOf(body: String): String? = runCatching {
    JSONObject(body).getJSONObject("error").optString("code", "")
}.getOrNull()?.takeIf { it.isNotEmpty() }

/** 供 AppVm 判断 ApiException 的错误码（例如 peer_files_disabled / manual_disconnect）。 */
fun apiErrorCode(e: Throwable): String? = (e as? ApiException)?.let { errorCodeOf(it.body) }

/** 判断一段错误 JSON 的错误码（WS 握手失败时从 response body 里读）。 */
fun apiErrorCodeForBody(body: String): String? = errorCodeOf(body)

/** 供 AppVm 显示服务端返回的错误信息。 */
fun apiErrorMessage(e: Throwable): String {
    val ex = e as? ApiException
    if (ex != null) {
        runCatching {
            val m = JSONObject(ex.body).getJSONObject("error").optString("message", "")
            if (m.isNotBlank()) return m
        }
        return "HTTP ${ex.code}"
    }
    return e.message ?: e.javaClass.simpleName
}

/** 上传数据源：可随机定位，分块断点续传时只读需要的区间。 */
interface UploadSource {
    val length: Long
    fun openAt(offset: Long): InputStream
}

/** 上传/下载分块大小：8 MiB。 */
private const val CHUNK_BYTES = 8L * 1024 * 1024

private fun readRange(source: UploadSource, offset: Long, length: Long): ByteArray {
    require(length in 0..CHUNK_BYTES) { "最后一块过大: $length" }
    val out = ByteArray(length.toInt())
    source.openAt(offset).use { input ->
        var read = 0
        while (read < out.size) {
            val n = input.read(out, read, out.size - read)
            if (n < 0) throw IOException("上传源提前结束（还差 ${out.size - read} 字节）")
            read += n
        }
    }
    return out
}

/** 续传时把已经上传的 [length] 字节前缀补进摘要，后续块继续 update。 */
private fun digestPrefix(source: UploadSource, length: Long): MessageDigest {
    val md = MessageDigest.getInstance("SHA-256")
    source.openAt(0).use { input ->
        val buf = ByteArray(256 * 1024)
        var left = length
        while (left > 0) {
            val n = input.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
            if (n < 0) throw IOException("上传源提前结束（还缺 $left 字节）")
            md.update(buf, 0, n)
            left -= n
        }
    }
    return md
}

class FileUploadSource(private val file: File) : UploadSource {
    override val length: Long get() = file.length()

    override fun openAt(offset: Long): InputStream {
        val input = FileInputStream(file)
        return try {
            input.channel.position(offset)
            input
        } catch (e: Exception) {
            runCatching { input.close() }
            throw e
        }
    }
}

/**
 * SAF / 相册 URI 上传源。file provider 的文件描述符可以 seek，分块续传时直接定位；
 * 少数只给管道（不可 seek）的 provider 会退化为顺序读并跳过 offset。
 */
class ContentUriUploadSource(
    private val resolver: ContentResolver,
    private val uri: Uri,
    override val length: Long,
) : UploadSource {
    fun isSeekable(): Boolean = runCatching { openSeekable(0)?.use { true } ?: false }.getOrDefault(false)

    override fun openAt(offset: Long): InputStream = openSeekable(offset) ?: openSequential(offset)

    private fun openSeekable(offset: Long): InputStream? {
        val afd = runCatching { resolver.openAssetFileDescriptor(uri, "r") }.getOrNull() ?: return null
        val input = FileInputStream(afd.fileDescriptor)
        return try {
            input.channel.position(afd.startOffset + offset)
            object : FilterInputStream(input) {
                override fun close() {
                    runCatching { super.close() }
                    runCatching { afd.close() }
                }
            }
        } catch (_: Exception) {
            runCatching { input.close() }
            runCatching { afd.close() }
            null
        }
    }

    private fun openSequential(offset: Long): InputStream {
        val input = resolver.openInputStream(uri) ?: throw IOException("无法读取所选文件")
        var left = offset
        val buf = ByteArray(64 * 1024)
        while (left > 0) {
            val n = input.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
            if (n < 0) {
                runCatching { input.close() }
                throw IOException("文件内容不完整，无法续传")
            }
            left -= n
        }
        return input
    }
}

/**
 * 上传请求体：从 [source] 的 [offset] 读 [length] 字节直接写进 socket，不落临时文件；
 * [digest] 非空时边读边更新整文件摘要。
 *
 * 为什么不是「读一块 → 算摘要 → 写一块」的串行循环：
 * 手机上行本来就只有 25 MB/s 左右，读文件（SAF/相册可能更慢）和算 SHA-256 如果和
 * socket 写串在一起，网络等 CPU、CPU 又等网络，实测会把上行再压掉一截。
 * 这里开一个读线程 + 3 块 1 MiB 环形缓冲：读/算摘要和 socket 写并行，
 * writeTo 只负责把已经准备好的块交给 OkHttp。缓冲区循环复用，不会为 3 GB 文件
 * 反复分配 1 MiB 临时数组。
 *
 * 取消令牌在读写两侧都检查；任一方向出错都会把另一侧叫醒，不会留下泄漏线程。
 */
internal class ChunkedUploadBody(
    private val source: UploadSource,
    private val offset: Long,
    private val length: Long,
    private val digest: MessageDigest? = null,
    private val token: CancelToken? = null,
    /** 每读到一个 512 KiB 块回调一次（分片上传用它汇总多连接进度）。 */
    private val onRead: ((Long) -> Unit)? = null,
) : RequestBody() {
    override fun contentType() = "application/octet-stream".toMediaType()
    override fun contentLength() = length

    /** 请求体只能消费一次：重放会把同一段字节再喂给 SHA-256，摘要就错了。
     *  连接失败由上层按服务端 offset 续传，不依赖 OkHttp 的自动重试。 */
    override fun isOneShot() = true

    private class Block(val buf: ByteArray, val len: Int)

    override fun writeTo(sink: BufferedSink) {
        val free = ArrayBlockingQueue<ByteArray>(PIPE_BLOCKS)
        repeat(PIPE_BLOCKS) { free.put(ByteArray(UPLOAD_BLOCK_BYTES)) }
        val queue = ArrayBlockingQueue<Any>(PIPE_BLOCKS)
        val failure = AtomicReference<Throwable?>()
        val aborted = AtomicBoolean(false)
        val producer = Thread({
            try {
                source.openAt(offset).use { input ->
                    var remaining = length
                    while (remaining > 0) {
                        if (aborted.get()) break
                        token?.check()
                        val buf = takeOrAbort(free, aborted) ?: break
                        val want = minOf(UPLOAD_BLOCK_BYTES.toLong(), remaining).toInt()
                        var read = 0
                        while (read < want) {
                            val n = input.read(buf, read, want - read)
                            if (n < 0) throw IOException("上传源提前结束（还差 ${want - read} 字节）")
                            read += n
                        }
                        // 摘要只有读线程在更新；writeTo 返回（收到 POISON）后才 digest()，无并发。
                        if (digest != null) digest.update(buf, 0, want)
                        onRead?.invoke(want.toLong())
                        if (!putOrAbort(queue, Block(buf, want), aborted)) {
                            free.offer(buf)
                            break
                        }
                        remaining -= want
                    }
                }
            } catch (t: Throwable) {
                failure.set(t)
            } finally {
                // 队列满时不能直接 offer 失败走人，否则消费方永远等不到结束标记。
                // 消费方还活着就等它腾出位置；消费方已退出（aborted）则不必再等。
                try {
                    while (!aborted.get() && !queue.offer(POISON, 100, TimeUnit.MILLISECONDS)) {
                        // 继续等：writeTo 可能正卡在 socket 写上
                    }
                } catch (_: InterruptedException) {
                    // 消费方取消时会 interrupt 读线程，这里静默收尾
                }
            }
        }, "hc-upload-reader")
        producer.isDaemon = true
        producer.start()
        try {
            while (true) {
                val item = queue.take()
                if (item === POISON) break
                val block = item as Block
                sink.write(block.buf, 0, block.len)
                free.offer(block.buf)
                token?.check()
            }
            failure.get()?.let { throw it }
        } finally {
            aborted.set(true)
            producer.interrupt()
        }
    }

    private companion object {
        const val PIPE_BLOCKS = 3
        const val UPLOAD_BLOCK_BYTES = 512 * 1024
        val POISON = Any()

        fun takeOrAbort(queue: ArrayBlockingQueue<ByteArray>, aborted: AtomicBoolean): ByteArray? {
            while (!aborted.get()) {
                val buf = queue.poll(100, TimeUnit.MILLISECONDS) ?: continue
                return buf
            }
            return null
        }

        fun putOrAbort(queue: ArrayBlockingQueue<Any>, item: Any, aborted: AtomicBoolean): Boolean {
            while (!aborted.get()) {
                if (queue.offer(item, 100, TimeUnit.MILLISECONDS)) return true
            }
            return false
        }
    }
}

/** 续传前把已写入的 [length] 字节补进下载摘要。 */
/** 暂停/取消是通过 Call.cancel() 打断阻塞读的，OkHttp 抛的是
 *  `java.io.IOException: socket closed`。这里统一翻译回业务异常，调用方才不会把
 *  「用户暂停」当成网络故障去弹「下载失败：socket closed」。 */
internal fun CancelToken?.throwIfStopped(e: IOException): Nothing {
    if (this?.cancelled == true) throw CancelledException()
    if (this?.paused == true) throw PausedException()
    throw e
}

private fun seedDigestFrom(file: File, length: Long, md: MessageDigest) {
    RandomAccessFile(file, "r").use { raf ->
        val buf = ByteArray(256 * 1024)
        var left = length
        while (left > 0) {
            val n = raf.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
            if (n < 0) throw IOException("续传临时文件不完整（还缺 $left 字节）")
            md.update(buf, 0, n)
            left -= n
        }
    }
}

/** 下载完成校验：want 为空就跳过（服务端没给摘要，也没要求校验）。 */
private fun checkDownloaded(file: File, md: MessageDigest?, want: String?, remote: String?) {
    if (md == null || want.isNullOrEmpty()) return
    val got = md.digest().joinToString("") { "%02x".format(it) }
    if (!want.equals(got, ignoreCase = true)) {
        runCatching { file.delete() }
        throw ChecksumException("下载校验失败：服务端 $want / 本地 $got，文件可能已损坏，请重试", remote ?: "")
    }
}

private fun String.toRequestBody(contentType: okhttp3.MediaType) = RequestBody.create(contentType, this)
private fun ByteArray.toRequestBody() = RequestBody.create(null, this)
private fun esc(s: String): String = s.replace("\\", "\\\\").replace("\"", "\\\"")
