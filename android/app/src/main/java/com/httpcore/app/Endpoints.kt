package com.httpcore.app

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/**
 * 一个可以连接的 HTTPS 基地址。
 *
 * kind 约定：`lan` / `ipv4` / `ipv6` / `ddns` / `frp` / `manual` / `last`。
 * url 一定是完整基地址（例如 `https://[2408::1]:48620`），App 直接拿它当 `Api.base`。
 */
@Serializable
data class RemoteEndpoint(
    val kind: String = "remote",
    val label: String = "远程",
    val url: String = "",
)

/**
 * 持久化在手机上的远程候选：
 * - learned：服务端 `/api/info` 的 `remote_endpoints`（只含稳定的 DDNS / frp 入口）；
 * - manual：用户在设置里手填的地址。
 */
@Serializable
data class SavedEndpoints(
    @SerialName("server_id") val serverId: String = "",
    val learned: List<RemoteEndpoint> = emptyList(),
    val manual: List<RemoteEndpoint> = emptyList(),
)

fun decodeSavedEndpoints(raw: String): SavedEndpoints =
    runCatching { HcJson.decodeFromString(SavedEndpoints.serializer(), raw) }.getOrDefault(SavedEndpoints())

fun encodeSavedEndpoints(v: SavedEndpoints): String =
    HcJson.encodeToString(SavedEndpoints.serializer(), v)

/** 用 host + port 拼 HTTPS 基地址；IPv6 自动加方括号。 */
fun baseOf(host: String, port: Int): String {
    val h = host.trim().trim('[', ']')
    val p = if (port in 1..65535) port else 48620
    return if (h.contains(':')) "https://[$h]:$p" else "https://$h:$p"
}

/**
 * 解析地址里的 host / port。
 *
 * 支持：`home.example.com`、`home.example.com:6000`、`https://[2408::1]:48620`、
 * `[2408::1]:48620`、裸 IPv6（多个冒号，端口用默认值）。解析失败返回 null。
 */
fun hostPortOf(base: String, defaultPort: Int = 48620): Pair<String, Int>? {
    var s = base.trim()
    if (s.isEmpty()) return null
    s = s.removePrefix("https://").removePrefix("http://")
        .removePrefix("wss://").removePrefix("ws://")
    s = s.substringBefore('/').substringBefore('?')
    if (s.isEmpty()) return null
    if (s.startsWith("[")) {
        val end = s.indexOf(']')
        if (end <= 1) return null
        val host = s.substring(1, end)
        val port = s.substring(end + 1).removePrefix(":").toIntOrNull() ?: defaultPort
        return if (port in 1..65535) host to port else null
    }
    if (s.count { it == ':' } == 1) {
        val i = s.lastIndexOf(':')
        val host = s.substring(0, i).trim()
        val port = s.substring(i + 1).trim().toIntOrNull() ?: return null
        if (host.isEmpty() || port !in 1..65535) return null
        return host to port
    }
    // 主机名（0 个冒号）或裸 IPv6（多个冒号，没有端口）
    return s to if (defaultPort in 1..65535) defaultPort else 48620
}

/** 把手输/服务端下发的地址规范化成 https 基地址；失败返回 null。 */
fun normalizeEndpointUrl(raw: String, defaultPort: Int = 48620): String? {
    val s = raw.trim()
    if (s.isEmpty()) return null
    val hasScheme = s.startsWith("https://", ignoreCase = true) ||
        s.startsWith("http://", ignoreCase = true)
    if (hasScheme) {
        // 服务端下发的 frp 域名入口通常就是 https://domain（443），不能擅自补 48620。
        val u = runCatching { java.net.URI(s) }.getOrNull() ?: return null
        val host = u.host ?: return null
        val port = u.port
        return if (port > 0) baseOf(host, port) else "https://" + bracketHost(host)
    }
    val hp = hostPortOf(s, defaultPort) ?: return null
    if (hp.first.isBlank()) return null
    return baseOf(hp.first, hp.second)
}

/** 只拼 host（IPv6 加方括号），端口交给 https 默认 443。 */
private fun bracketHost(host: String): String {
    val h = host.trim().trim('[', ']')
    return if (h.contains(':')) "[$h]" else h
}

/**
 * 手动配对 / 异地连接：把用户填的「服务端远程地址」解析成 host + port。
 *
 * 手机端不再单独要端口，用户直接抄电脑「穿透」页里显示的完整地址：
 * - 带 `https://`：按 URL 走，没写端口就是 443（frp 域名 / 反代常见）；
 * - 不带 scheme：按「局域网 IP / 裸域名 + 默认 48620」处理，老习惯不受影响；
 * - 裸 IPv6 也可以（多个冒号，端口取默认值）。
 */
fun pairTargetOf(raw: String, defaultPort: Int = 48620): Pair<String, Int>? {
    val s = raw.trim()
    if (s.isEmpty()) return null
    val hasScheme = s.startsWith("https://", ignoreCase = true) ||
        s.startsWith("http://", ignoreCase = true)
    if (hasScheme) {
        val url = normalizeEndpointUrl(s, defaultPort) ?: return null
        return hostPortOf(url, 443)
    }
    return hostPortOf(s, defaultPort)
}

/** 自动线路的尝试顺序：局域网 → DDNS → frp → 手动（「上次地址」只做兜底）。 */
fun endpointRank(kind: String): Int = when (kind) {
    "lan" -> 0
    "ddns" -> 1
    "frp" -> 2
    "manual" -> 3
    else -> 4
}

/** 是否是 IPv6 字面量地址（含方括号或裸冒号）。自动线路一律跳过。 */
fun isIpv6Endpoint(url: String): Boolean {
    val host = hostPortOf(url)?.first ?: return false
    return host.contains(':')
}

/**
 * 生成候选列表（去重、稳定）：
 * 1) 当前局域网（mDNS/UDP 发现，或上次成功的局域网地址）；
 * 2) 服务端 `/api/info` 下发的稳定远程地址，固定 **DDNS → frp**；
 * 3) 上次成功使用的地址（如果前面没有它，兜底用）；
 * 4) 用户手动添加的地址。
 *
 * 「上次地址」以前排在 DDNS 前面：只要上一次连的是 frp，后面永远先试 frp，
 * DDNS 明明更快也轮不到。现在固定 局域网 → DDNS → frp，用户看日志也能预期。
 *
 * **自动线路不试 IPv6 直连 / 直连 IP**：IPv6 前缀和公网 IPv4 会随重拨变化，
 * 试了只会白等超时。确实要用就在「线路 → 手动」里显式选，不会被自动切走。
 */
fun orderEndpoints(
    lan: List<RemoteEndpoint>,
    lastActive: RemoteEndpoint?,
    learned: List<RemoteEndpoint>,
    manual: List<RemoteEndpoint>,
): List<RemoteEndpoint> {
    val out = ArrayList<RemoteEndpoint>()
    val seen = HashSet<String>()
    fun add(e: RemoteEndpoint) {
        val url = e.url.trim()
        // 直连 IP（IPv4 公网 IP / IPv6 裸地址）和 IPv6 字面量都不进自动线路：
        // 它们会随重拨、前缀变化失效，试了只会白等超时。要用请在手动线路里显式选。
        if (url.isEmpty() || e.kind == "ipv4" || e.kind == "ipv6") return
        if (isIpv6Endpoint(url) || !seen.add(url)) return
        out.add(e.copy(url = url))
    }
    lan.forEach(::add)
    // 稳定入口先按 DDNS → frp 排好，再拿「上次地址」兜底：
    // 上次地址放在这之前，会让上次用过的 frp 一直压着 DDNS。
    learned.sortedWith(compareBy({ endpointRank(it.kind) }, { it.label }, { it.url })).forEach(::add)
    if (lastActive != null && lastActive.url.isNotBlank()) add(lastActive)
    manual.sortedBy { it.label }.forEach(::add)
    return out
}

/** 展示用：去掉 https://，IPv6 保留方括号。 */
fun prettyEndpoint(url: String): String =
    url.trim().removePrefix("https://").removePrefix("http://")

/** 粗略判断一个 host 是不是「只可能在局域网里」的地址（私有 IPv4 / 链路本地 / ULA）。 */
fun isLanHost(host: String): Boolean {
    val h = host.trim().trim('[', ']').substringBefore('%').lowercase()
    if (h == "localhost" || h == "127.0.0.1" || h.startsWith("169.254.")) return true
    if (h.contains(':') && (h.startsWith("fe80:") || h.startsWith("fc") || h.startsWith("fd"))) return true
    if (h.startsWith("10.") || h.startsWith("192.168.")) return true
    val parts = h.split('.')
    if (parts.size == 4 && parts[0] == "172") {
        val second = parts[1].toIntOrNull() ?: return false
        return second in 16..31
    }
    return false
}

fun endpointKindLabel(kind: String): String = when (kind) {
    "lan" -> "局域网"
    "ipv4" -> "IPv4 直连"
    "ipv6" -> "IPv6 直连"
    "ddns" -> "DDNS 域名"
    "frp" -> "frp"
    "manual" -> "手动地址"
    else -> "远程"
}

/** 远程密钥展示：每 8 位一组，方便口述/手抄；实际仍是 32 位连续 hex。 */
fun groupRemoteKey(key: String): String = key.chunked(8).joinToString(" ")