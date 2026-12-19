package com.httpcore.app

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress

data class Found(
    val id: String,
    val name: String,
    val host: String,
    val port: Int,
    val mac: String? = null,
    /** 广播/二维码里带的 TLS 指纹；只当作线索，真正信任要等配对证明校验通过。 */
    val fp: String? = null,
)

/**
 * 双通道发现：mDNS(_httpcore._tcp) 优先，UDP 广播 48621 兜底。
 * 两条通道都只产出候选，最终由 /api/info 校验 server_id。
 */
class Discovery(private val ctx: Context) {
    private var nsd: NsdManager? = null
    private var lock: WifiManager.MulticastLock? = null
    private var udpJob: Job? = null
    /** UDP 监听 socket：stop() 必须把它关掉，否则旧协程会一直卡在 receive()，
     *  端口 48621 不释放，重扫后新的 Discovery 绑不上、还会泄漏线程。 */
    @Volatile private var udpSock: DatagramSocket? = null
    @Volatile private var stopped = false
    private val listeners = mutableSetOf<String>()
    @Volatile private var onFound: ((Found) -> Unit)? = null

    fun start(scope: CoroutineScope, cb: (Found) -> Unit) {
        stopped = false
        HLog.i("发现", "启动双通道发现（mDNS + UDP 48621）")
        onFound = cb
        startNsd()
        startUdp(scope)
    }

    private fun emit(f: Found) {
        if (stopped) return
        synchronized(listeners) {
            if (!listeners.add("${f.id}@${f.host}:${f.port}")) return
        }
        onFound?.invoke(f)
    }

    private fun startNsd() {
        runCatching {
            val m = ctx.getSystemService(Context.NSD_SERVICE) as NsdManager
            nsd = m
            val discovery = object : NsdManager.DiscoveryListener {
                override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
                    HLog.w("发现", "mDNS 启动失败：$serviceType code=$errorCode")
                }
                override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {
                    HLog.w("发现", "mDNS 停止失败：$serviceType code=$errorCode")
                }
                override fun onDiscoveryStarted(serviceType: String) {
                    HLog.i("发现", "mDNS 发现已启动：$serviceType")
                }
                override fun onDiscoveryStopped(serviceType: String) {}
                override fun onServiceLost(serviceInfo: NsdServiceInfo) {}
                override fun onServiceFound(info: NsdServiceInfo) {
                    runCatching {
                        @Suppress("DEPRECATION")
                        m.resolveService(info, object : NsdManager.ResolveListener {
                            override fun onResolveFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {}
                            override fun onServiceResolved(res: NsdServiceInfo) {
                                runCatching {
                                    val host = res.host?.hostAddress ?: return
                                    val attrs = res.attributes ?: emptyMap()
                                    fun txt(k: String) = attrs[k]?.toString(Charsets.UTF_8)
                                    val id = txt("id") ?: res.serviceName
                                    val name = txt("name") ?: res.serviceName
                                    val mac = txt("mac")
                                    val fp = txt("fp")
                                    emit(Found(id, name, host.trim('[', ']'), res.port, mac, fp))
                                }
                            }
                        })
                    }
                }
            }
            m.discoverServices("_httpcore._tcp", NsdManager.PROTOCOL_DNS_SD, discovery)
        }
    }

    private fun startUdp(scope: CoroutineScope) {
        runCatching {
            val wifi = ctx.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            lock = wifi.createMulticastLock("httpcore-mdns").apply {
                setReferenceCounted(false)
                acquire()
            }
        }
        udpJob = scope.launch(Dispatchers.IO) {
            var sock: DatagramSocket? = null
            while (isActive) {
                try {
                    if (sock == null) {
                        sock = DatagramSocket(null).apply {
                            reuseAddress = true
                            broadcast = true
                            bind(java.net.InetSocketAddress(48621))
                        }
                        udpSock = sock
                    }
                    val buf = ByteArray(4096)
                    val pkt = DatagramPacket(buf, buf.size)
                    sock.receive(pkt)
                    val text = String(pkt.data, 0, pkt.length, Charsets.UTF_8)
                    val obj = runCatching { Json.parseToJsonElement(text).jsonObject }.getOrNull() ?: continue
                    if (obj["hc"]?.jsonPrimitive?.contentOrNullSafe() != "1") continue
                    val id = obj["id"]?.jsonPrimitive?.content ?: continue
                    val name = obj["name"]?.jsonPrimitive?.content ?: "HTTPcore"
                    val port = obj["port"]?.jsonPrimitive?.content?.toIntOrNull() ?: 48620
                    val mac = obj["mac"]?.jsonPrimitive?.content
                    val fp = obj["fp"]?.jsonPrimitive?.content
                    val host = pkt.address?.hostAddress ?: continue
                    emit(Found(id, name, host, port, mac, fp))
                } catch (e: Exception) {
                    if (stopped) break
                    delay(1500)
                    runCatching { sock?.close() }
                    sock = null
                    udpSock = null
                }
            }
            runCatching { sock?.close() }
        }
        // 保底：即使广播收不到，也用 last-known host 主动探一次（由上层做）
    }

    fun stop() {
        HLog.i("发现", "停止发现")
        stopped = true
        udpJob?.cancel()
        // 先关 socket：阻塞中的 receive() 会立刻抛异常退出，端口也马上释放。
        runCatching { udpSock?.close() }
        udpSock = null
        runCatching { nsd?.stopServiceDiscovery(object : NsdManager.DiscoveryListener {
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {}
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {}
            override fun onDiscoveryStarted(serviceType: String) {}
            override fun onDiscoveryStopped(serviceType: String) {}
            override fun onServiceLost(serviceInfo: NsdServiceInfo) {}
            override fun onServiceFound(serviceInfo: NsdServiceInfo) {}
        }) }
        runCatching { lock?.release() }
    }
}

private fun kotlinx.serialization.json.JsonPrimitive.contentOrNullSafe(): String? =
    runCatching { content }.getOrNull()
